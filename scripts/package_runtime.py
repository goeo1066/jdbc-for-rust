#!/usr/bin/env python3
"""Build an architecture-native, relocatable Java 17 worker bundle.

Downloads are explicit and checksum pinned; cargo build itself never downloads Java.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
import urllib.request
import zipfile

VERSION = '17.0.21.1+2'
RELEASE = 'https://github.com/adoptium/temurin17-binaries/releases/download/jdk-17.0.21.1%2B2/'
JDKS = {
    'macos-aarch64': ('OpenJDK17U-jdk_aarch64_mac_hotspot_17.0.21.1_2.tar.gz', '2a88ccb044a8fb00957be93245da6357c11b55717511509d147cbcc5d93b2109'),
    'windows-x86_64': ('OpenJDK17U-jdk_x64_windows_hotspot_17.0.21.1_2.zip', 'eafba0944f777abdc74d5aad16049c9b5a1275b6ce99e2939ba9f7f3e6f08c87'),
}
MODULES = ['java.sql', 'java.naming', 'java.logging', 'java.management', 'java.security.jgss', 'jdk.crypto.ec', 'jdk.charsets']
JVM_ENV = ('JAVA_TOOL_OPTIONS', '_JAVA_OPTIONS', 'JDK_JAVA_OPTIONS', 'CLASSPATH')


def host_target():
    system = {'Darwin': 'macos', 'Windows': 'windows'}.get(platform.system())
    arch = {'arm64': 'aarch64', 'aarch64': 'aarch64', 'AMD64': 'x86_64', 'x86_64': 'x86_64'}.get(platform.machine())
    target = f'{system}-{arch}'
    if target not in JDKS:
        raise RuntimeError(f'No verified runtime bundle for host {platform.system()}/{platform.machine()}')
    return target


def sha256(path):
    with Path(path).open('rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def download(url, destination, checksum):
    destination = Path(destination)
    destination.parent.mkdir(parents=True, exist_ok=True)
    if destination.exists() and sha256(destination) == checksum:
        return destination
    temporary = destination.with_suffix(destination.suffix + '.partial')
    try:
        request = urllib.request.Request(url, headers={'User-Agent': 'jdbc-for-rust-build/0.1'})
        with urllib.request.urlopen(request, timeout=120) as source, temporary.open('wb') as output:
            shutil.copyfileobj(source, output)
        if sha256(temporary) != checksum:
            raise RuntimeError('Downloaded artifact does not match the pinned SHA-256')
        temporary.replace(destination)
    finally:
        temporary.unlink(missing_ok=True)
    return destination


def safe_extract(archive, destination):
    destination = Path(destination).resolve()
    if str(archive).endswith('.zip'):
        with zipfile.ZipFile(archive) as z:
            for item in z.infolist():
                resolved = (destination / item.filename).resolve()
                if not resolved.is_relative_to(destination):
                    raise RuntimeError('Archive entry escapes extraction directory')
                if (item.external_attr >> 16) & 0o170000 == 0o120000:
                    raise RuntimeError('ZIP symbolic links are not accepted')
            z.extractall(destination)
            if os.name != "nt":
                for item in z.infolist():
                    mode = (item.external_attr >> 16) & 0o777
                    if mode:
                        (destination / item.filename).chmod(mode)
    else:
        with tarfile.open(archive, 'r:gz') as t:
            t.extractall(destination, filter='data')


def fetch_jdk(cache):
    target = host_target()
    filename, checksum = JDKS[target]
    cache = Path(cache).resolve()
    archive = download(RELEASE + filename, cache / filename, checksum)
    extracted = cache / f'temurin-{VERSION}-{target}'
    marker = extracted / '.jdbc-for-rust-extracted'
    if extracted.exists() and not marker.exists():
        raise RuntimeError(f'Refusing to reuse an unowned extraction directory: {extracted}')
    if not extracted.exists():
        with tempfile.TemporaryDirectory(prefix='extract-', dir=cache) as scratch:
            safe_extract(archive, scratch)
            Path(scratch).rename(extracted)
        marker.write_text(checksum + '\n', encoding='utf-8')
    if marker.read_text(encoding='utf-8').strip() != checksum:
        raise RuntimeError('Extracted JDK marker mismatch')
    suffix = 'java.exe' if os.name == 'nt' else 'java'
    matches = list(extracted.glob(f'*/bin/{suffix}')) + list(extracted.glob(f'*/Contents/Home/bin/{suffix}'))
    if len(matches) != 1:
        raise RuntimeError('Expected one JDK home in the verified archive')
    return matches[0].parent.parent


def clean_java_env():
    return {k: v for k, v in os.environ.items() if k not in JVM_ENV}


def inventory(root):
    root = Path(root)
    return {p.relative_to(root).as_posix(): sha256(p) for p in sorted(root.rglob('*')) if p.is_file() and p.name != 'manifest.json'}


def macos_bundle_mode(relative, is_directory=False):
    """Public package permissions; private build inputs are never changed."""
    path = Path(relative).as_posix()
    executable = path.startswith('runtime/bin/') or path in ('bin/jdbc-smoke', 'runtime/lib/jspawnhelper', 'runtime/lib/jexec')
    return 0o755 if is_directory or executable else 0o644


def normalize_macos_bundle_permissions(root):
    if platform.system() != 'Darwin':
        return
    root = Path(root)
    root.chmod(0o755)
    for path in root.rglob('*'):
        if path.is_symlink():
            # jlink legal notices use internal file links. Materialize those
            # inside staging so archives/installers agree on their permissions.
            target = path.resolve()
            if not target.is_relative_to(root.resolve()) or not target.is_file():
                raise RuntimeError('Staged bundle link must target an internal regular file')
            data = target.read_bytes()
            path.unlink()
            path.write_bytes(data)
        path.chmod(macos_bundle_mode(path.relative_to(root), path.is_dir()))


def verify_macos_bundle_permissions(root):
    if platform.system() != 'Darwin':
        return 'not_applicable'
    root = Path(root)
    # The extraction destination belongs to the caller (often a private temp
    # directory). Verify every archived child, not that caller-owned directory.
    for path in root.rglob('*'):
        expected = macos_bundle_mode(path.relative_to(root), path.is_dir())
        if path.is_symlink() or path.stat().st_mode & 0o7777 != expected:
            raise RuntimeError('macOS bundle permissions differ from shared-install policy')
    return 'pass'


def build_bundle(java_home, worker_dir, output, *, allow_unverified_jdk=False, smoke_binary=None):
    java_home, worker_dir, output = (Path(p).resolve() for p in (java_home, worker_dir, output))
    target = host_target()
    suffix = '.exe' if os.name == 'nt' else ''
    if output.exists():
        raise RuntimeError('Output must be a new directory; existing packages are never overwritten')
    if not (worker_dir / 'jdbc-worker.jar').is_file() or not list((worker_dir / 'lib').glob('gson-*.jar')):
        raise RuntimeError('Build the worker first: expected jdbc-worker.jar and lib/gson-*.jar')
    release = dict(line.strip().split('=', 1) for line in (java_home / 'release').read_text().splitlines() if '=' in line)
    actual_version = release.get('JAVA_VERSION', '').strip('"')
    expected_version = VERSION.split('+')[0]
    marker = next((p / '.jdbc-for-rust-extracted' for p in java_home.parents if (p / '.jdbc-for-rust-extracted').exists()), None)
    verified = actual_version == expected_version and marker is not None and marker.read_text().strip() == JDKS[target][1]
    if not verified and not allow_unverified_jdk:
        raise RuntimeError('Release bundles require the pinned JDK from fetch-jdk; use --allow-unverified-jdk only for labelled developer experiments')
    output.mkdir(parents=True)
    try:
        subprocess.run([str(java_home / 'bin' / f'jlink{suffix}'), '--add-modules', ','.join(MODULES), '--strip-debug', '--no-header-files', '--no-man-pages', '--compress=2', '--output', str(output / 'runtime')], check=True, env=clean_java_env())
        shutil.copytree(worker_dir, output / 'worker', ignore=shutil.ignore_patterns('*.class', 'classes', '*.java'))
        if smoke_binary is not None:
            (output / 'bin').mkdir()
            shutil.copy2(Path(smoke_binary).resolve(), output / 'bin' / f'jdbc-smoke{suffix}')
        licenses = output / 'licenses'
        licenses.mkdir()
        project_license = Path(__file__).resolve().parents[1] / 'LICENSE'
        shutil.copy2(project_license, licenses / 'jdbc-for-rust-MIT.txt')
        for name in ('NOTICE', 'LICENSE'):
            if (java_home / name).is_file():
                shutil.copy2(java_home / name, licenses / f'Temurin-{name}')
        if not (output / 'runtime' / 'legal').is_dir():
            raise RuntimeError('jlink runtime legal notices are missing')
        git = subprocess.run(['git', 'rev-parse', 'HEAD'], capture_output=True, text=True, cwd=Path(__file__).resolve().parents[1])
        manifest = {
            'schema_version': 1, 'product': 'jdbc-for-rust-worker-runtime', 'target': target,
            'version': tomllib.loads((Path(__file__).resolve().parents[1] / 'Cargo.toml').read_text(encoding='utf-8'))['package']['version'],
            'source_commit': git.stdout.strip() if git.returncode == 0 else None,
            'java_version': actual_version, 'java_vendor': release.get('IMPLEMENTOR', '').strip('"'),
            'release_eligible_runtime': verified, 'java_modules': MODULES,
            'jdk_source': {'version': VERSION, 'url': RELEASE + JDKS[target][0], 'archive_sha256': JDKS[target][1], 'checksum_url': RELEASE + JDKS[target][0] + '.sha256.txt', 'source_url': 'https://github.com/adoptium/temurin17-binaries/releases/tag/jdk-17.0.21.1%2B2'},
            'signing': 'unsigned developer artifact', 'files_sha256': inventory(output),
        }
        (output / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n', encoding='utf-8')
        normalize_macos_bundle_permissions(output)
    except BaseException:
        shutil.rmtree(output)
        raise
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    fetch = commands.add_parser('fetch-jdk')
    fetch.add_argument('--cache', type=Path, default=Path('target/toolchains'))
    build = commands.add_parser('build')
    build.add_argument('--java-home', type=Path, required=True)
    build.add_argument('--worker-dir', type=Path, default=Path('target/worker'))
    build.add_argument('--output', type=Path, required=True)
    build.add_argument('--allow-unverified-jdk', action='store_true')
    build.add_argument('--smoke-binary', type=Path)
    args = parser.parse_args()
    if args.command == 'fetch-jdk':
        print(fetch_jdk(args.cache))
    else:
        print(build_bundle(args.java_home, args.worker_dir, args.output, allow_unverified_jdk=args.allow_unverified_jdk, smoke_binary=args.smoke_binary))


if __name__ == '__main__':
    main()
