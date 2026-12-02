"""Release gate must reject mixed commits, stale versions, and modified archives."""
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'scripts'))
from verify_release import verify


class ReleaseGateTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)

    def archive(self, target, **changes):
        manifest = dict(schema_version=1, product='jdbc-for-rust-worker-runtime',
                        version='0.1.0-alpha.1', source_commit='a' * 40,
                        release_eligible_runtime=True, target=target,
                        files_sha256={'worker.jar': hashlib.sha256(b'worker').hexdigest()})
        manifest.update(changes)
        path = self.root / (target + '.zip')
        with zipfile.ZipFile(path, 'w') as bundle:
            bundle.writestr('bundle/manifest.json', json.dumps(manifest))
            bundle.writestr('bundle/worker.jar', b'worker')
        return path

    def gate(self, archives, tag='v0.1.0-alpha.1'):
        return verify(archives, tag, 'a' * 40, '0.1.0-alpha.1')

    def test_matching_pair_passes(self):
        self.assertEqual(self.gate([self.archive('macos-aarch64'), self.archive('windows-x86_64')])['status'], 'pass')

    def test_missing_platform_or_duplicate_platform_fails(self):
        mac = self.archive('macos-aarch64')
        for archives in ([mac], [mac, mac]):
            with self.subTest(archives=archives), self.assertRaises(ValueError):
                self.gate(archives)

    def test_tag_must_match_cargo_version(self):
        with self.assertRaises(ValueError):
            self.gate([], tag='v0.1.0-alpha.2')

    def test_mixed_commit_version_and_unverified_runtime_fail(self):
        for change in ({'source_commit': 'b' * 40}, {'version': '0.1.0'}, {'release_eligible_runtime': False}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.gate([self.archive('macos-aarch64'), self.archive('windows-x86_64', **change)])

    def test_changed_or_unlisted_payload_fails(self):
        for hashes in ({}, {'worker.jar': '0' * 64}):
            with self.subTest(hashes=hashes), self.assertRaises(ValueError):
                self.gate([self.archive('macos-aarch64', files_sha256=hashes), self.archive('windows-x86_64')])


if __name__ == '__main__':
    unittest.main()
