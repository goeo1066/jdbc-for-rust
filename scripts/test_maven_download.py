import io
import unittest
from unittest.mock import patch
from urllib.error import HTTPError
import maven_download as m

class MavenDownloadTests(unittest.TestCase):
    def test_throttled_mirror_switches_origin_and_caps_retry_after(self):
        error=HTTPError(m.MIRROR,429,'rate limited',{'Retry-After':'999'},None)
        with patch.object(m.urllib.request,'urlopen',side_effect=[error,io.BytesIO(b'bytes')]) as request, patch.object(m.time,'sleep') as sleep:
            self.assertEqual(m.download_dependency(m.CENTRAL+'group/artifact.jar'),b'bytes')
            self.assertTrue(request.call_args_list[0].args[0].startswith(m.MIRROR))
            self.assertTrue(request.call_args_list[1].args[0].startswith(m.CENTRAL))
            sleep.assert_called_once_with(30)
    def test_permissions_fail_immediately(self):
        with patch.object(m.urllib.request,'urlopen',side_effect=HTTPError(m.MIRROR,403,'denied',{},None)) as request:
            with self.assertRaises(HTTPError): m.download_dependency(m.CENTRAL+'a.jar')
            self.assertEqual(request.call_count,1)
    def test_only_five_attempts(self):
        with patch.object(m.urllib.request,'urlopen',side_effect=HTTPError(m.MIRROR,503,'unavailable',{},None)) as request, patch.object(m.time,'sleep'):
            with self.assertRaises(HTTPError): m.download_dependency(m.CENTRAL+'a.jar')
            self.assertEqual(request.call_count,5)

if __name__=='__main__': unittest.main()
