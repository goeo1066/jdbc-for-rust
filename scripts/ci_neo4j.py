#!/usr/bin/env python3
"""Native Neo4j compatibility suite against a disposable loopback-only server."""
import argparse
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import sys
import tempfile
import time
from package_runtime import download, fetch_jdk, host_target, safe_extract

ROOT = Path(__file__).resolve().parents[1]
VERSION = '5.26.0'
JDBC_VERSION = '6.15.1'
JDBC_SHA = 'ac5292a6e10341b34d2a6338a1cd36c4f8eba537303fa3b8df051ad3ec5cfadc'
SERVERS = {
    'nt': ('windows.zip', 'ea9c98111b72310dab8ae00b7ae4d43df59a1ea82a490579b886bffb3e30de8f'),
    'posix': ('unix.tar.gz', 'ad8ac3398606145502b8f489530bbd39333707ae4668156af16b6086b5b037d7'),
}

def main(args):
    target = host_target()
    cache = ROOT / 'target' / 'neo4j-cache'
    cache.mkdir(parents=True, exist_ok=True)
    jdk = Path(args.java_home).resolve() if args.java_home else fetch_jdk(ROOT / 'target' / 'toolchains')
    suffix, server_sha = SERVERS[os.name]
    archive = download(f'https://dist.neo4j.org/neo4j-community-{VERSION}-{suffix}', cache / f'neo4j-{VERSION}-{suffix}', server_sha)
    driver = download(f'https://repo.maven.apache.org/maven2/org/neo4j/neo4j-jdbc-full-bundle/{JDBC_VERSION}/neo4j-jdbc-full-bundle-{JDBC_VERSION}.jar', cache / f'jdbc-{JDBC_VERSION}.jar', JDBC_SHA)
    environment = dict(os.environ)
    environment.update(JAVA_HOME=str(jdk), PATH=str(jdk / 'bin') + os.pathsep + environment.get('PATH', ''))
    subprocess.run([sys.executable, 'scripts/build-worker.py'], cwd=ROOT, env=environment, check=True, timeout=300)
    with tempfile.TemporaryDirectory(prefix='neo4j-ci-', dir=ROOT / 'target') as temporary:
        state = Path(temporary)
        safe_extract(archive, state)
        homes = list(state.glob('neo4j-community-*'))
        if len(homes) != 1:
            raise RuntimeError('Expected exactly one verified Neo4j distribution')
        home = homes[0]
        with socket.socket() as reservation:
            reservation.bind(('127.0.0.1', 0))
            port = reservation.getsockname()[1]
        (home / 'conf' / 'neo4j.conf').write_text(f'''server.default_listen_address=127.0.0.1
server.default_advertised_address=localhost
server.bolt.enabled=true
server.bolt.listen_address=127.0.0.1:{port}
server.bolt.advertised_address=localhost:{port}
server.http.enabled=false
server.https.enabled=false
dbms.security.auth_enabled=false
server.memory.heap.initial_size=256m
server.memory.heap.max_size=512m
server.memory.pagecache.size=128m
''', encoding='utf-8')
        environment.update(NEO4J_HOME=str(home), NEO4J_CONF=str(home / 'conf'))
        command = [str(home / 'bin' / 'neo4j'), 'console']
        if os.name == 'nt':
            command = [os.environ.get('COMSPEC', 'cmd.exe'), '/d', '/c', str(home / 'bin' / 'neo4j.bat'), 'console']
        log_path = state / 'server.log'
        with log_path.open('wb') as log:
            process = subprocess.Popen(command, cwd=home, env=environment, stdout=log, stderr=subprocess.STDOUT, start_new_session=os.name != 'nt')
            try:
                deadline = time.monotonic() + 120
                while True:
                    if process.poll() is not None or time.monotonic() >= deadline:
                        raise RuntimeError('Neo4j startup failed: ' + log_path.read_text(errors='replace')[-6000:])
                    try:
                        with socket.create_connection(('127.0.0.1', port), timeout=1):
                            break
                    except OSError:
                        time.sleep(0.5)
                executable_suffix = '.exe' if os.name == 'nt' else ''
                environment.update(JDBC_TEST_JAVA=str(jdk / 'bin' / f'java{executable_suffix}'), JDBC_TEST_WORKER=str(ROOT / 'target' / 'worker' / 'jdbc-worker.jar'), JDBC_TEST_NEO4J_JAR=str(driver), JDBC_TEST_NEO4J_URL=f'jdbc:neo4j://127.0.0.1:{port}/neo4j')
                environment.pop('JDBC_TEST_NEO4J_USER', None)
                environment.pop('JDBC_TEST_NEO4J_PASSWORD', None)
                subprocess.run(['cargo', 'test', '--locked', '--test', 'neo4j', '--', '--ignored', '--test-threads=1'], cwd=ROOT, env=environment, check=True, timeout=600)
            finally:
                if process.poll() is None:
                    if os.name == 'nt':
                        subprocess.run(['taskkill', '/PID', str(process.pid), '/T', '/F'], check=True, capture_output=True, timeout=30)
                    else:
                        os.killpg(process.pid, signal.SIGTERM)
                    try:
                        process.wait(timeout=30)
                    except subprocess.TimeoutExpired:
                        if os.name != 'nt':
                            os.killpg(process.pid, signal.SIGKILL)
                        process.wait(timeout=10)
    evidence = ROOT / 'target' / 'platform-evidence'
    evidence.mkdir(parents=True, exist_ok=True)
    (evidence / f'neo4j-{target}.json').write_text(json.dumps({'target': target, 'server_version': VERSION, 'server_sha256': server_sha, 'driver_version': JDBC_VERSION, 'driver_sha256': JDBC_SHA, 'scalar_sql_translation_suite': 'pass', 'native_cypher_graph_ui': 'not_implemented', 'tls': 'not_run'}, indent=2) + '\n')
    print(f'Neo4j scalar SQL compatibility passed on {target}')

if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--java-home')
    main(parser.parse_args())
