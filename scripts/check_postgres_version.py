#!/usr/bin/env python3
"""Validate one PostgreSQL installation in a new, disposable loopback cluster.

The server directory is the only database input. Existing clusters are never used.
A success report is written only after JDBC/TLS tests pass and the cluster stops.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import platform
import secrets
import socket
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True  # Keep expected-source checks free of generated import caches.

from ci_native import PGJDBC_SHA256, PGJDBC_URL, PGJDBC_VERSION, call, pg_control, tls_fixture
from package_runtime import download

ROOT = Path(__file__).resolve().parents[1]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def source_revision():
    return subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip()


def run(pg_bin, java, worker, driver, output, *, expected_source=None, expected_worker=None):
    suffix = '.exe' if os.name == 'nt' else ''
    started = datetime.now(timezone.utc).isoformat()
    clock = time.monotonic()
    source = source_revision()
    source_status = subprocess.check_output(['git', 'status', '--porcelain'], cwd=ROOT, text=True)
    if expected_source and source_status.strip():
        raise ValueError('Expected-source verification requires a clean checkout')
    worker_hash = digest(worker)
    driver_hash = digest(driver)
    if expected_source and source != expected_source:
        raise ValueError('Source revision does not match --expected-source')
    if expected_worker and worker_hash != expected_worker:
        raise ValueError('Worker checksum does not match --expected-worker-sha256')
    version = subprocess.check_output([pg_bin / f'postgres{suffix}', '--version'], text=True).strip()
    java_version = subprocess.run([java, '-version'], capture_output=True, text=True, check=True)

    # Match native CI: Windows initdb uses a restricted token, so retain inherited
    # workspace ACLs instead of Python's private user-profile temporary directory.
    temporary_root = ROOT / 'target'
    temporary_root.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='jdbc-pg-', dir=temporary_root) as temporary:
        state = Path(temporary)
        if os.name == 'nt':
            call(['icacls', state, '/inheritance:e'], quiet=True)
        data = state / 'data'
        password = secrets.token_urlsafe(36)
        if os.environ.get('GITHUB_ACTIONS') == 'true':
            print(f'::add-mask::{password}', flush=True)
        password_file = state / 'password'
        password_file.write_text(password + '\n', encoding='utf-8')
        if os.name == 'nt':
            call(['icacls', password_file, '/inheritance:e'], quiet=True)
        else:
            password_file.chmod(0o600)
        try:
            call([pg_bin / f'initdb{suffix}', '-D', data, '-U', 'jdbc_matrix',
                  '--no-locale', '--encoding=UTF8', '--auth-local=trust',
                  '--auth-host=scram-sha-256', '--pwfile', password_file], quiet=True)
        finally:
            password_file.unlink(missing_ok=True)
        tls = tls_fixture(state)
        with socket.socket() as reservation:
            reservation.bind(('127.0.0.1', 0))
            port = reservation.getsockname()[1]

        def literal(path):
            return str(path).replace('\\', '/').replace("'", "''")

        with (data / 'postgresql.conf').open('a', encoding='utf-8') as config:
            config.write(f"\nlisten_addresses='127.0.0.1'\nport={port}\nssl=on\n"
                         f"ssl_cert_file='{literal(tls / 'server.crt')}'\n"
                         f"ssl_key_file='{literal(tls / 'server.key')}'\n"
                         "log_min_error_statement=panic\n")
            if os.name != 'nt':
                config.write("unix_socket_directories=''\n")
        started_server = False
        try:
            pg_control(pg_bin, data, state, '-l', state / 'server.log', '-w', '-t', '60', 'start', timeout=75)
            started_server = True
            url = f'jdbc:postgresql://localhost:{port}/postgres'
            private = dict(os.environ)
            private.update(
                JDBC_TEST_URL=url,
                JDBC_TEST_MISMATCH_URL=url.replace('localhost', '127.0.0.1'),
                JDBC_TEST_USER='jdbc_matrix', JDBC_TEST_PASSWORD=password,
                JDBC_TEST_DRIVER_JAR=str(driver), JDBC_TEST_JAVA=str(java),
                JDBC_TEST_WORKER=str(worker), JDBC_TEST_SSLROOTCERT=str(tls / 'ca.crt'),
                JDBC_TEST_UNTRUSTED_CA=str(tls / 'other-ca.crt'))
            call(['cargo', 'test', '--locked', '--test', 'postgres', '--test', 'tls',
                  '--', '--ignored', '--test-threads=1'], env=private)
        finally:
            # postmaster.pid also covers a start command that timed out after launch.
            if started_server or (data / 'postmaster.pid').exists():
                try:
                    pg_control(pg_bin, data, state, '-m', 'fast', '-w', '-t', '60', 'stop', timeout=75)
                except (RuntimeError, subprocess.TimeoutExpired):
                    pg_control(pg_bin, data, state, '-m', 'immediate', '-w', '-t', '30', 'stop')
                    raise
    if (source_revision() != source
            or subprocess.check_output(['git', 'status', '--porcelain'], cwd=ROOT, text=True) != source_status
            or digest(worker) != worker_hash or digest(driver) != driver_hash):
        raise RuntimeError('Source or JDBC artifacts changed while the verification ran')
    report = {
        'postgres': version, 'jdbc_source': source, 'source_dirty': bool(source_status.strip()),
        'postgres_suite': 'pass', 'tls_suite': 'pass',
        'driver_sha256': driver_hash, 'worker_sha256': worker_hash,
        'java_version': (java_version.stderr + java_version.stdout).strip(),
        'host_os': platform.platform(), 'architecture': platform.machine(),
        'started_utc': started, 'elapsed_seconds': round(time.monotonic() - clock, 3),
    }
    if output:
        output.parent.mkdir(parents=True, exist_ok=True)
        output.write_text(json.dumps(report, indent=2) + '\n', encoding='utf-8')
    print(json.dumps(report))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--pg-bin', type=Path, required=True, help='PostgreSQL installation bin directory')
    parser.add_argument('--java', type=Path, required=True, help='Java executable')
    parser.add_argument('--worker', type=Path, default=ROOT / 'target/worker/jdbc-worker.jar')
    parser.add_argument('--driver', type=Path, help='Explicit driver JAR; default is the native CI pin')
    parser.add_argument('--report', type=Path)
    parser.add_argument('--expected-source', help='Required full source commit SHA')
    parser.add_argument('--expected-worker-sha256', help='Required worker JAR checksum')
    args = parser.parse_args()
    driver = args.driver or download(PGJDBC_URL, ROOT / 'target/drivers' / f'postgresql-{PGJDBC_VERSION}.jar', PGJDBC_SHA256)
    run(args.pg_bin.resolve(), args.java.resolve(), args.worker.resolve(), driver.resolve(), args.report,
        expected_source=args.expected_source, expected_worker=args.expected_worker_sha256)


if __name__ == '__main__':
    main()
