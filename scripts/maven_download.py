"""Bounded Maven Central/mirror reads; callers MUST verify their pinned SHA256.

Google-hosted Central mirror: https://docs.cloud.google.com/docs/buildpacks/java#google_cloud_hosted_maven_central_mirror
No credentials, unsigned version resolution or unbounded retries are used.
"""
from datetime import datetime, timezone
from email.utils import parsedate_to_datetime
import time
import urllib.error
import urllib.request

CENTRAL = "https://repo.maven.apache.org/maven2/"
MIRROR = "https://maven-central.storage-download.googleapis.com/maven2/"


def download_dependency(url):
    if not url.startswith(CENTRAL):
        raise ValueError("Expected a pinned Maven Central artifact URL")
    path = url[len(CENTRAL):]
    for attempt in range(5):
        origin = MIRROR if attempt % 2 == 0 else CENTRAL
        try:
            with urllib.request.urlopen(origin + path, timeout=60) as response:
                data = response.read(256 * 1024 * 1024 + 1)
            if len(data) > 256 * 1024 * 1024:
                raise ValueError("Dependency exceeds download size budget")
            return data
        except urllib.error.HTTPError as error:
            mirror_miss = origin == MIRROR and error.code == 404
            if not (mirror_miss or error.code == 429 or 500 <= error.code <= 599) or attempt == 4:
                raise
            delay = 2 ** attempt
            retry_after = error.headers.get("Retry-After") if error.headers else None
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
            time.sleep(max(0, min(delay, 30)))
    raise AssertionError("unreachable")
