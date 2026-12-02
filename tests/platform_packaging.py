"""Adversarial checks for packaging boundaries; no DB credentials or network needed."""
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import zipfile

SCRIPTS = Path(__file__).resolve().parents[1] / 'scripts'
sys.path.insert(0, str(SCRIPTS))
import package_runtime as packaging
import verify_bundle


class ArchiveBoundaryTests(unittest.TestCase):
    def test_zip_traversal_rejected_before_extraction(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            archive = root / 'evil.zip'
            with zipfile.ZipFile(archive, 'w') as z:
                z.writestr('../escaped', 'bad')
            with self.assertRaisesRegex(RuntimeError, 'escapes'):
                packaging.safe_extract(archive, root / 'out')
            self.assertFalse((root / 'escaped').exists())

    def test_zip_symlink_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            archive = root / 'evil.zip'
            with zipfile.ZipFile(archive, 'w') as z:
                entry = zipfile.ZipInfo('link')
                entry.external_attr = (0o120777 << 16)
                z.writestr(entry, '../escaped')
            with self.assertRaisesRegex(RuntimeError, 'symbolic links'):
                packaging.safe_extract(archive, root / 'out')

    def test_tar_traversal_rejected(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            archive = root / 'evil.tar.gz'
            with tarfile.open(archive, 'w:gz') as t:
                entry = tarfile.TarInfo('../escaped')
                entry.size = 3
                t.addfile(entry, io.BytesIO(b'bad'))
            with self.assertRaises(tarfile.FilterError):
                packaging.safe_extract(archive, root / 'out')
            self.assertFalse((root / 'escaped').exists())

    def test_corrupt_download_does_not_replace_existing_file(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            target = root / 'cached.jar'
            target.write_bytes(b'previous')
            with patch('urllib.request.urlopen', return_value=io.BytesIO(b'corrupt')):
                with self.assertRaisesRegex(RuntimeError, 'SHA-256'):
                    packaging.download('https://example.invalid/fixture', target, hashlib.sha256(b'expected').hexdigest())
            self.assertEqual(target.read_bytes(), b'previous')
            self.assertFalse((root / 'cached.jar.partial').exists())


class BundleBoundaryTests(unittest.TestCase):
    def test_inventory_change_rejected_before_executing(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            binary = root / 'binary'
            binary.write_bytes(b'original')
            (root / 'manifest.json').write_text(json.dumps({'files_sha256': packaging.inventory(root)}))
            binary.write_bytes(b'tampered')
            with patch('subprocess.run') as execute:
                with self.assertRaisesRegex(RuntimeError, 'inventory mismatch'):
                    verify_bundle.verify(root, {})
                execute.assert_not_called()

    def test_missing_integration_environment_fails_not_skips(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / 'manifest.json').write_text(json.dumps({'files_sha256': {}}))
            with self.assertRaisesRegex(RuntimeError, 'Required integration input'):
                verify_bundle.verify(root, {'PATH': ''})

    def test_java_injection_environment_removed(self):
        with patch.dict(os.environ, {'JAVA_TOOL_OPTIONS': '-javaagent:bad.jar', '_JAVA_OPTIONS': '-Xmx1m', 'JDK_JAVA_OPTIONS': 'unsafe', 'CLASSPATH': 'bad.jar', 'NORMAL_VALUE': 'preserved'}, clear=True):
            self.assertEqual(packaging.clean_java_env(), {'NORMAL_VALUE': 'preserved'})


if __name__ == '__main__':
    unittest.main()
