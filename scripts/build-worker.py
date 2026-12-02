#!/usr/bin/env python3
"""Build the Java 17 worker without Maven. Downloads only a checksum-pinned Gson."""
import argparse
import hashlib
from datetime import datetime, timezone
from email.utils import parsedate_to_datetime
import json
import os
from pathlib import Path
import shutil
import subprocess
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
VERSION = '2.15.0'
LICENSE_SHA256 = 'cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30'
SHA256 = '96d3dd843dc2911de01cdabcd50064cb9e860353102a0a78c96fd833d396fc7d'
URL = f'https://repo.maven.apache.org/maven2/com/google/code/gson/gson/{VERSION}/gson-{VERSION}.jar'


def download_dependency(url):
    """Retry only HTTP throttling/server errors; never retry integrity failures."""
    for attempt in range(5):
        try:
            with urllib.request.urlopen(url, timeout=60) as response:
                return response.read()
        except urllib.error.HTTPError as error:
            if error.code != 429 and not 500 <= error.code <= 599:
                raise
            if attempt == 4:
                raise
            delay = min(2 ** attempt, 30)
            retry_after = error.headers.get('Retry-After') if error.headers else None
            if retry_after:
                try:
                    delay = float(retry_after)
                except ValueError:
                    try:
                        date = parsedate_to_datetime(retry_after)
                        if date.tzinfo is None:
                            date = date.replace(tzinfo=timezone.utc)
                        delay = (date - datetime.now(timezone.utc)).total_seconds()
                    except (TypeError, ValueError, OverflowError):
                        pass
            # A bounded build must not wait arbitrarily long on an upstream header.
            time.sleep(max(0, min(delay, 30)))
    raise AssertionError('unreachable')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--java-home', type=Path, default=os.environ.get('JAVA_HOME'))
    parser.add_argument('--with-test-fixtures', action='store_true')
    parser.add_argument('--output', type=Path, default=ROOT / 'target' / 'worker')
    args = parser.parse_args()
    output = args.output.resolve()
    lib = output / 'lib'
    lib.mkdir(parents=True, exist_ok=True)
    gson = lib / f'gson-{VERSION}.jar'
    if not gson.exists():
        data = download_dependency(URL)
        if hashlib.sha256(data).hexdigest() != SHA256:
            raise SystemExit('Gson checksum mismatch; refusing dependency')
        gson.write_bytes(data)
    if hashlib.sha256(gson.read_bytes()).hexdigest() != SHA256:
        raise SystemExit('Cached Gson checksum mismatch; remove cache and retry')
    suffix = '.exe' if os.name == 'nt' else ''
    home = Path(args.java_home) if args.java_home else None
    javac = str(home / 'bin' / f'javac{suffix}') if home else shutil.which('javac')
    jar = str(home / 'bin' / f'jar{suffix}') if home else shutil.which('jar')
    if not javac or not jar:
        raise SystemExit('JDK 17+ required; set --java-home or JAVA_HOME')
    classes = output / 'classes'
    classes.mkdir(exist_ok=True)
    sources = sorted((ROOT / 'worker' / 'src').rglob('*.java'))
    subprocess.run([javac, '--release', '17', '-encoding', 'UTF-8', '-cp', str(gson), '-d', str(classes), *map(str, sources)], check=True)
    manifest = output / 'MANIFEST.MF'
    manifest.write_text(f'Manifest-Version: 1.0\nMain-Class: JdbcWorker\nClass-Path: lib/gson-{VERSION}.jar\n\n', encoding='utf-8')
    subprocess.run([jar, '--create', '--file', str(output / 'jdbc-worker.jar'), '--manifest', str(manifest), '-C', str(classes), '.'], check=True)
    # Preserve the exact dependency license carried by the verified artifact.
    import zipfile
    with zipfile.ZipFile(gson) as archive:
        licenses = [name for name in archive.namelist() if 'LICENSE' in name or 'NOTICE' in name]
        notices = '\n\n'.join(f'{name}\n{archive.read(name).decode("utf-8")}' for name in licenses)
    license_bytes = (ROOT / 'worker' / 'third-party' / 'GSON-LICENSE.txt').read_bytes()
    if hashlib.sha256(license_bytes).hexdigest() != LICENSE_SHA256:
        raise SystemExit('Gson license checksum mismatch')
    notices += '\n\n' + license_bytes.decode('utf-8')
    (output / 'THIRD_PARTY_NOTICES').write_text(f'Gson {VERSION}\n{URL}\nSHA-256: {SHA256}\nhttps://github.com/google/gson\nLicense: Apache-2.0\n\n{notices}', encoding='utf-8')
    (output / 'dependency-lock.json').write_text(json.dumps({'gson': {'version': VERSION, 'url': URL, 'sha256': SHA256}, 'java_release': 17}, indent=2) + '\n', encoding='utf-8')
    if args.with_test_fixtures:
        fixture = ROOT / 'target' / 'test-fixtures'
        fixture_classes = fixture / 'classes'
        fixture_classes.mkdir(parents=True, exist_ok=True)
        subprocess.run([javac, '--release', '17', '-d', str(fixture_classes), *map(str, sorted((ROOT / 'tests' / 'fixtures').glob('*.java')))], check=True)
        subprocess.run([jar, '--create', '--file', str(fixture / 'jdbc-fixtures.jar'), '-C', str(fixture_classes), '.'], check=True)
    print(f'Worker built: {output / "jdbc-worker.jar"}')

if __name__ == '__main__':
    main()
