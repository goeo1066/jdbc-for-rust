#!/usr/bin/env python3
"""Fail closed unless both native archives match the tagged Cargo source."""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import re
import tomllib
import zipfile

TARGETS = {'macos-aarch64', 'windows-x86_64'}


def verify(archives, tag, source_commit, version):
    if tag != 'v' + version or not re.fullmatch(r'[0-9a-f]{40}', source_commit):
        raise ValueError('Release tag/version or source commit is invalid')
    found = set()
    for archive in archives:
        with zipfile.ZipFile(archive) as bundle:
            names = bundle.namelist()
            if len(names) != len(set(names)):
                raise ValueError('Archive contains duplicate member names')
            for name in names:
                path = PurePosixPath(name)
                if path.is_absolute() or '..' in path.parts or '\\' in name:
                    raise ValueError('Archive contains an unsafe member name')
            manifests = [name for name in names if PurePosixPath(name).name == 'manifest.json']
            if len(manifests) != 1:
                raise ValueError('Archive must contain one runtime manifest')
            manifest_name = manifests[0]
            if bundle.getinfo(manifest_name).file_size > 4 * 1024 * 1024:
                raise ValueError('Manifest exceeds release metadata budget')
            manifest = json.loads(bundle.read(manifest_name))
            if (manifest.get('schema_version') != 1
                    or manifest.get('product') != 'jdbc-for-rust-worker-runtime'
                    or manifest.get('version') != version
                    or manifest.get('source_commit') != source_commit
                    or manifest.get('release_eligible_runtime') is not True):
                raise ValueError('Manifest does not match verified release source/version/runtime')
            target = manifest.get('target')
            if target not in TARGETS or target in found:
                raise ValueError('Missing, unknown, or duplicate native target')
            found.add(target)
            prefix = manifest_name[:-len('manifest.json')]
            inventory = {}
            for info in bundle.infolist():
                if info.is_dir() or info.filename == manifest_name:
                    continue
                if not info.filename.startswith(prefix):
                    raise ValueError('Unexpected file outside bundle root')
                with bundle.open(info) as stream:
                    inventory[info.filename[len(prefix):]] = hashlib.file_digest(stream, 'sha256').hexdigest()
            if inventory != manifest.get('files_sha256'):
                raise ValueError('Archive file inventory differs from manifest')
    if found != TARGETS:
        raise ValueError('Release requires exactly both native targets')
    return {'version': version, 'source_commit': source_commit, 'targets': sorted(found), 'status': 'pass'}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--tag', required=True)
    parser.add_argument('--source-commit', required=True)
    parser.add_argument('archives', nargs='+', type=Path)
    args = parser.parse_args()
    cargo = Path(__file__).resolve().parents[1] / 'Cargo.toml'
    version = tomllib.loads(cargo.read_text(encoding='utf-8'))['package']['version']
    print(json.dumps(verify(args.archives, args.tag, args.source_commit, version), indent=2))
