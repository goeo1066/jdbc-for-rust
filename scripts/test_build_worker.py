"""Dependency HTTP policy tests; no network access or real waiting."""
import importlib.util
from pathlib import Path
import unittest
from unittest.mock import MagicMock, patch
from urllib.error import HTTPError

spec = importlib.util.spec_from_file_location("build_worker", Path(__file__).with_name("build-worker.py"))
worker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(worker)


class DownloadPolicy(unittest.TestCase):
    def error(self, status, retry=None):
        return HTTPError("https://example.invalid/artifact", status, "failure",
                         {} if retry is None else {"Retry-After": retry}, None)

    def test_throttle_honors_bounded_header_then_success(self):
        response = MagicMock()
        response.__enter__.return_value.read.return_value = b"verified elsewhere"
        with patch.object(worker.urllib.request, "urlopen", side_effect=[self.error(429, "999"), response]) as request, patch.object(worker.time, "sleep") as sleep:
            self.assertEqual(worker.download_dependency("unused"), b"verified elsewhere")
            sleep.assert_called_once_with(30)
            self.assertEqual(request.call_count, 2)

    def test_server_errors_stop_after_five_attempts(self):
        with patch.object(worker.urllib.request, "urlopen", side_effect=self.error(503)) as request, patch.object(worker.time, "sleep") as sleep:
            with self.assertRaises(HTTPError): worker.download_dependency("unused")
            self.assertEqual(request.call_count, 5)
            self.assertEqual([call.args[0] for call in sleep.call_args_list], [1, 2, 4, 8])

    def test_permission_and_missing_artifacts_fail_immediately(self):
        for status in (401, 403, 404):
            with patch.object(worker.urllib.request, "urlopen", side_effect=self.error(status)) as request, patch.object(worker.time, "sleep") as sleep:
                with self.assertRaises(HTTPError): worker.download_dependency("unused")
                request.assert_called_once()
                sleep.assert_not_called()

    def test_http_date_and_invalid_header(self):
        for header, expected in (("Wed, 21 Oct 2015 07:28:00 GMT", 0), ("not a date", 1)):
            response = MagicMock()
            with patch.object(worker.urllib.request, "urlopen", side_effect=[self.error(429, header), response]), patch.object(worker.time, "sleep") as sleep:
                worker.download_dependency("unused")
                sleep.assert_called_once_with(expected)


if __name__ == "__main__": unittest.main()
