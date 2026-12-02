#!/usr/bin/env python3
"""Native CI: isolated PostgreSQL, actual JDBC integration, and relocatable bundle.

This script never modifies an existing PostgreSQL cluster or service.
"""
import argparse
import json
import os
from pathlib import Path
import secrets
import shutil
import socket
import subprocess
import sys
import tempfile
from package_runtime import build_bundle, download, fetch_jdk, host_target, safe_extract
from verify_bundle import verify

PGJDBC_VERSION = '42.7.15'
PGJDBC_URL = f'https://repo.maven.apache.org/maven2/org/postgresql/postgresql/{PGJDBC_VERSION}/postgresql-{PGJDBC_VERSION}.jar'
PGJDBC_SHA256 = '9776fca62dfc84f312d5c1aff9791f6f3cf56d518a8eca4a3a8dca7a95ef8881'
SQLITE_VERSION = '3.54.1.0'
SQLITE_SHA256 = 'f8dce420a6016278497f4f0560f65602b9db858de141b541cf91a4644ebe4639'
ROOT = Path(__file__).resolve().parents[1]


def call(command, *, env=None, quiet=False, timeout=900):
    result = subprocess.run([str(c) for c in command], cwd=ROOT, env=env, capture_output=quiet, text=True, timeout=timeout)
    if result.returncode:
        detail = (result.stderr or result.stdout or '').strip() if quiet else ''
        if env and env.get('JDBC_TEST_PASSWORD'):
            detail = detail.replace(env['JDBC_TEST_PASSWORD'], '[REDACTED]')
        raise RuntimeError(f'{Path(str(command[0])).name} failed with exit {result.returncode}: {detail[-4000:]}')
    return result


def pg_control(pg, data, state, *arguments, timeout=45):
    # Windows descendants can inherit PIPE handles and keep communicate() blocked
    # after pg_ctl itself exits. A file has no pipe-EOF dependency.
    suffix = '.exe' if os.name == 'nt' else ''
    diagnostic = state / 'pg-control.log'
    with diagnostic.open('ab') as output:
        result = subprocess.run([str(pg / f'pg_ctl{suffix}'), '-D', str(data), *map(str, arguments)], cwd=ROOT, stdout=output, stderr=subprocess.STDOUT, timeout=timeout)
    if result.returncode:
        raise RuntimeError('pg_ctl failed: ' + diagnostic.read_text(errors='replace')[-4000:])


def pg_bin(explicit=None):
    suffix = '.exe' if os.name == 'nt' else ''
    candidates = [explicit, os.environ.get('PGBIN')]
    found = shutil.which('initdb')
    if found: candidates.append(str(Path(found).parent))
    if os.name == 'nt':
        candidates.extend(str(p) for p in sorted(Path(r'C:\Program Files\PostgreSQL').glob('*/bin'), reverse=True))
    else:
        candidates.extend(['/opt/homebrew/opt/postgresql@17/bin', '/usr/local/opt/postgresql@17/bin', '/Applications/Postgres.app/Contents/Versions/19/bin'])
    for candidate in candidates:
        if candidate and (Path(candidate) / f'initdb{suffix}').is_file(): return Path(candidate).resolve()
    raise RuntimeError('Native PostgreSQL binaries are required; install PostgreSQL 17 or set --pg-bin')


def tls_fixture(state):
    tls = state / 'tls'
    # PostgreSQL on Windows runs with a restricted token; retain workspace ACLs.
    tls.mkdir(mode=0o755 if os.name == 'nt' else 0o700)
    openssl = shutil.which('openssl')
    if not openssl: raise RuntimeError('OpenSSL is required for native TLS tests')
    # Ignore runner-global x509_extensions; some hosts duplicate -addext values.
    request_config = tls / 'request.conf'
    request_config.write_text('[req]\ndistinguished_name=dn\n[dn]\n')
    for name in ('ca', 'other-ca'):
        call([openssl, 'req', '-config', request_config, '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-sha256', '-keyout', tls / f'{name}.key', '-out', tls / f'{name}.crt', '-subj', f'/CN=JDBC CI {name}', '-addext', 'basicConstraints=critical,CA:TRUE', '-addext', 'keyUsage=critical,keyCertSign,cRLSign'], quiet=True)
    call([openssl, 'req', '-config', request_config, '-new', '-newkey', 'rsa:2048', '-nodes', '-keyout', tls / 'server.key', '-out', tls / 'server.csr', '-subj', '/CN=localhost'], quiet=True)
    extension = tls / 'server.ext'
    extension.write_text('basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost\n')
    call([openssl, 'x509', '-req', '-in', tls / 'server.csr', '-CA', tls / 'ca.crt', '-CAkey', tls / 'ca.key', '-CAcreateserial', '-out', tls / 'server.crt', '-days', '1', '-sha256', '-extfile', extension], quiet=True)
    # A certificate signed by the trusted CA but expired before every test run.
    (tls / 'index.txt').write_text('')
    (tls / 'serial').write_text('1000\n')
    ca_config = tls / 'ca.conf'
    directory = tls.as_posix()
    ca_config.write_text(f'[ca]\ndefault_ca=test_ca\n[test_ca]\ndatabase={directory}/index.txt\nnew_certs_dir={directory}\ncertificate={directory}/ca.crt\nprivate_key={directory}/ca.key\nserial={directory}/serial\ndefault_md=sha256\npolicy=policy_any\n[policy_any]\ncommonName=supplied\n')
    call([openssl, 'ca', '-batch', '-notext', '-config', ca_config, '-in', tls / 'server.csr', '-out', tls / 'expired.crt', '-startdate', '20200101000000Z', '-enddate', '20200102000000Z', '-extfile', extension], quiet=True)
    for path in tls.iterdir(): path.chmod(0o600)
    return tls


def native_run(args):
    os.umask(0o077)
    target = host_target()
    report_dir = ROOT / 'target' / 'platform-evidence'
    report_dir.mkdir(parents=True, exist_ok=True)
    jdk = Path(args.java_home).resolve() if args.java_home else fetch_jdk(ROOT / 'target' / 'toolchains')
    pg = pg_bin(args.pg_bin)
    driver = download(PGJDBC_URL, ROOT / 'target' / 'drivers' / f'postgresql-{PGJDBC_VERSION}.jar', PGJDBC_SHA256)
    sqlite = download(f'https://repo.maven.apache.org/maven2/org/xerial/sqlite-jdbc/{SQLITE_VERSION}/sqlite-jdbc-{SQLITE_VERSION}.jar', ROOT / 'target' / 'drivers' / f'sqlite-jdbc-{SQLITE_VERSION}.jar', SQLITE_SHA256)
    suffix = '.exe' if os.name == 'nt' else ''
    env = dict(os.environ)
    env['JAVA_HOME'] = str(jdk)
    env['PATH'] = str(jdk / 'bin') + os.pathsep + env.get('PATH', '')
    env['JAVAC'] = str(jdk / 'bin' / f'javac{suffix}')
    # Windows initdb drops administrator privileges: use the workspace's
    # inherited ACL instead of Python 3.13's private user-profile temp ACL.
    with tempfile.TemporaryDirectory(prefix='jdbc-ci-', dir=ROOT / 'target') as temporary:
        state = Path(temporary)
        if os.name == 'nt':
            call(['icacls', state, '/inheritance:e'], quiet=True)
        data = state / 'pgdata'
        password = secrets.token_urlsafe(32)
        if os.environ.get('GITHUB_ACTIONS') == 'true':
            print(f'::add-mask::{password}', flush=True)
        # initdb treats '-' as a literal filename; a short-lived file is required.
        password_file = state / 'password'
        password_file.write_text(password + '\n')
        if os.name == 'nt':
            call(['icacls', password_file, '/inheritance:e'], quiet=True)
        else:
            password_file.chmod(0o600)
        try:
            call([pg / f'initdb{suffix}', '-D', data, '--username=jdbc_ci', '--auth-host=scram-sha-256', '--auth-local=trust', '--encoding=UTF8', '--no-locale', '--pwfile', password_file], quiet=True)
        finally:
            password_file.unlink()
        tls = tls_fixture(state)
        # Diagnose fixture/JDK/driver trust failures before connecting or handling secrets.
        probe = state / 'TlsFixtureProbe.java'
        probe.write_text('import java.util.*; public class TlsFixtureProbe { public static void main(String[] a) throws Exception { Properties p=new Properties(); p.setProperty("sslmode","verify-full"); p.setProperty("sslrootcert",a[0]); new org.postgresql.ssl.LibPQFactory(p); System.out.println("Generated CA and pgJDBC TrustManager verified"); }}', encoding='utf-8')
        call([jdk / 'bin' / f'java{suffix}', '-cp', driver, probe, tls / 'ca.crt'], env=env)
        with socket.socket() as reservation:
            reservation.bind(('127.0.0.1', 0))
            port = reservation.getsockname()[1]
        def pgpath(p): return str(p).replace('\\', '/').replace("'", "''")
        with (data / 'postgresql.conf').open('a') as config:
            config.write(f"\nlisten_addresses='127.0.0.1'\nport={port}\nssl=on\nssl_cert_file='{pgpath(tls / 'server.crt')}'\nssl_key_file='{pgpath(tls / 'server.key')}'\nssl_min_protocol_version='TLSv1.2'\nlog_min_error_statement=panic\n")
            if os.name != 'nt': config.write("unix_socket_directories=''\n")
        started = False
        try:
            try:
                pg_control(pg, data, state, '-l', state / 'postgres.log', '-w', '-t', '30', 'start')
            except RuntimeError as error:
                log = state / 'postgres.log'
                details = log.read_text(errors='replace')[-6000:] if log.exists() else 'No server log created'
                raise RuntimeError(str(error) + '\n' + details.replace(password, '[REDACTED]')) from error
            started = True
            base_url = f'jdbc:postgresql://localhost:{port}/postgres'
            # Pass TLS settings only through Properties. URL values override those
            # properties, defeating wrong-CA tests and risking path decoding differences.
            url = base_url
            env.update(JDBC_TEST_URL=url, JDBC_TEST_USER='jdbc_ci', JDBC_TEST_PASSWORD=password, JDBC_TEST_DRIVER_JAR=str(driver), JDBC_TEST_JAVA=str(jdk / 'bin' / f'java{suffix}'), JDBC_TEST_WORKER=str(ROOT / 'target' / 'worker' / 'jdbc-worker.jar'), JDBC_TEST_SSLROOTCERT=str(tls / 'ca.crt'), JDBC_TEST_WRONG_SSLROOTCERT=str(tls / 'other-ca.crt'))
            env.update(JDBC_TEST_SQLITE_JAR=str(sqlite), JDBC_TEST_FIXTURE_JAR=str(ROOT / 'target' / 'test-fixtures' / 'jdbc-fixtures.jar'), JDBC_TEST_UNTRUSTED_CA=str(tls / 'other-ca.crt'), JDBC_TEST_MISMATCH_URL=f'jdbc:postgresql://127.0.0.1:{port}/postgres')
            call([sys.executable, 'scripts/build-worker.py', '--with-test-fixtures'], env=env)
            # Remote Oracle/Neo4j suites require their own provisioned endpoints.
            call(['cargo', 'test', '--locked', '--lib', '--bins', '--examples'], env=env)
            call(['cargo', 'test', '--locked', '--test', 'postgres', '--test', 'platform_paths', '--test', 'sqlite', '--test', 'tls', '--test', 'worker_failures', '--test', 'worker_sql_errors', '--', '--include-ignored'], env=env)
            call([sys.executable, 'tests/fixtures/run_expired_tls.py', '--cert', tls / 'expired.crt', '--key', tls / 'server.key'], env=env)
            call(['cargo', 'build', '--locked', '--release', '--bin', 'jdbc-smoke'], env=env, timeout=1800)
            bundle = ROOT / 'target' / 'packages' / target
            build_bundle(jdk, ROOT / 'target' / 'worker', bundle, allow_unverified_jdk=args.allow_unverified_jdk, smoke_binary=ROOT / 'target' / 'release' / f'jdbc-smoke{suffix}')
            archive = shutil.make_archive(str(bundle.parent / f'jdbc-for-rust-{target}'), 'zip', bundle)
            with tempfile.TemporaryDirectory(prefix="jdbc-unpacked-") as unpacked:
                safe_extract(archive, unpacked)
                report = verify(unpacked, env)
            report["archive_extract"] = "pass"
            report.update(driver_version=PGJDBC_VERSION, driver_sha256=PGJDBC_SHA256, postgres_version=call([pg / f'postgres{suffix}', '--version'], quiet=True).stdout.strip(), native_integration='pass', tls_mode='verify-full', sqlite_version=SQLITE_VERSION, sqlite_sha256=SQLITE_SHA256, expired_certificate='pass', transport_fault_fixture='pass')
            (report_dir / f'{target}.json').write_text(json.dumps(report, indent=2)+'\n')
            if args.extra_command:
                subprocess.run(args.extra_command, cwd=Path.cwd(), env=env, check=True, timeout=1800)
            print(f'Native JDBC integration and relocated bundle passed: {target}')
            print(f'Artifact: {archive}')
        finally:
            if started:
                pg_control(pg, data, state, '-m', 'immediate', '-w', 'stop')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--pg-bin')
    parser.add_argument('--java-home')
    parser.add_argument('--allow-unverified-jdk', action='store_true')
    parser.add_argument('--extra-command', nargs=argparse.REMAINDER, help='Run a downstream project test command while the disposable DB is alive')
    native_run(parser.parse_args())
