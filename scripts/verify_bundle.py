#!/usr/bin/env python3
"""Verify a relocated bundle using its Rust smoke binary, with no system Java."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
from package_runtime import inventory, JVM_ENV, verify_macos_bundle_permissions


def verify(source, environment=None):
    source = Path(source).resolve()
    manifest = json.loads((source / 'manifest.json').read_text(encoding='utf-8'))
    if inventory(source) != manifest['files_sha256']:
        raise RuntimeError('Bundle file inventory mismatch (missing, changed, or unexpected files)')
    permissions = verify_macos_bundle_permissions(source)
    suffix = '.exe' if os.name == 'nt' else ''
    with tempfile.TemporaryDirectory(prefix='jdbc-package-') as temporary:
        scratch = Path(temporary)
        moved = scratch / ('JDBC bundle with spaces' if os.name == 'nt' else '이동한 JDBC bundle with spaces')
        shutil.copytree(source, moved)
        cwd = scratch / 'empty working directory'
        cwd.mkdir()
        blocked = scratch / 'no-system-java'
        blocked.mkdir()
        marker = scratch / 'system-java-was-used'
        if os.name == 'nt':
            (blocked / 'java.cmd').write_text(f'@echo used>"{marker}"\n@exit /b 97\n')
        else:
            trap = blocked / 'java'
            trap.write_text(f'#!/bin/sh\nprintf used > "{marker}"\nexit 97\n')
            trap.chmod(0o700)
        env = dict(environment or os.environ)
        for name in (*JVM_ENV, 'JAVA_HOME', 'JRE_HOME', 'JDK_HOME'):
            env.pop(name, None)
        env['PATH'] = str(blocked)
        env['JDBC_TEST_JAVA'] = str(moved / 'runtime' / 'bin' / f'java{suffix}')
        env['JDBC_TEST_WORKER'] = str(moved / 'worker' / 'jdbc-worker.jar')
        for required in ('JDBC_TEST_URL', 'JDBC_TEST_USER', 'JDBC_TEST_PASSWORD', 'JDBC_TEST_DRIVER_JAR'):
            if not env.get(required):
                raise RuntimeError(f'Required integration input is absent: {required}; no skipped success')
        # Launcher-only diagnostics contain no JDBC connection data. Keep all
        # credentials out of this probe's environment and never echo smoke stderr.
        probe_env = {key: env[key] for key in ('SystemRoot', 'WINDIR', 'TEMP', 'TMP', 'HOME', 'USERPROFILE', 'LANG', 'LC_ALL', 'PATH') if key in env}
        probe = subprocess.run([env['JDBC_TEST_JAVA'], '-version'], env=probe_env, cwd=cwd, capture_output=True, text=True, timeout=30)
        if probe.returncode:
            raise RuntimeError(f'Relocated Java launcher failed before JDBC: {probe.stderr[-2000:]}')
        probe = subprocess.run([env['JDBC_TEST_JAVA'], '-jar', 'jdbc-worker.jar'], env=probe_env, cwd=moved/'worker', stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=30)
        if probe.returncode:
            raise RuntimeError(f'Relocated worker failed before JDBC: {probe.stderr[-2000:]}')
        unicode_runtime = {'status': 'pass'}
        if os.name == 'nt':
            unicode_copy = scratch / '한글 runtime installation'
            shutil.copytree(moved/'runtime', unicode_copy)
            unsupported = subprocess.run([str(unicode_copy/'bin'/'java.exe'), '-version'], env=probe_env, cwd=cwd, capture_output=True, text=True, timeout=30)
            if unsupported.returncode == 0:
                raise RuntimeError('Pinned Java Unicode launcher limitation no longer reproduces; review the support policy before changing this gate')
            unicode_runtime = {'status': 'unsupported_observed_failure', 'exit_code': unsupported.returncode, 'reason': 'Pinned Java17 launcher cannot locate its DLLs under this Unicode path', 'remedy': 'Move only the extracted application to an ASCII installation folder; keep DB, driver, and profile paths unchanged'}
        smoke = moved / 'bin' / f'jdbc-smoke{suffix}'
        if not smoke.is_file():
            raise RuntimeError('Package must contain the compiled Rust jdbc-smoke executable')
        result = subprocess.run([str(smoke)], env=env, cwd=cwd, capture_output=True, text=True, timeout=120)
        if result.returncode != 0:
            # Child diagnostics may contain a driver-supplied message. Never print them blindly.
            raise RuntimeError(f'Packaged Rust JDBC smoke failed (exit {result.returncode}); credentials/driver diagnostics withheld')
        if marker.exists():
            raise RuntimeError('Package attempted to invoke system Java')
        return {'inventory': 'pass', 'shared_install_permissions': permissions, 'relocated_path_with_spaces': 'pass', 'unicode_runtime_path': unicode_runtime, 'empty_cwd': 'pass', 'without_system_java': 'pass', 'rust_jdbc_select_one': 'pass', 'target': manifest['target'], 'version': manifest['version'], 'source_commit': manifest['source_commit'], 'java_version': manifest['java_version'], 'clean_machine_test': 'not_run', 'signing': manifest['signing']}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('bundle', type=Path)
    parser.add_argument('--report', type=Path)
    args = parser.parse_args()
    report = verify(args.bundle)
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(json.dumps(report, indent=2)+'\n', encoding='utf-8')
    print(json.dumps(report, indent=2))
