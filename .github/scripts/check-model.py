"""Fail early when the runner cannot reach the configured model."""
import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request

base = os.environ.get("KLEENE_BASE_URL", "").rstrip("/")
model = os.environ.get("KLEENE_MODEL", "")
url = urllib.parse.urlsplit(base)
if not base or not model:
    sys.exit("::error::Set KLEENE_BASE_URL and KLEENE_MODEL in bench environment or repository Actions variables.")
if (url.scheme not in {"http", "https"} or not url.hostname
        or url.username or url.password or url.query or url.fragment):
    sys.exit("::error::KLEENE_BASE_URL must be HTTP(S) without credentials, query or fragment. Results record this URL.")
try:
    with urllib.request.urlopen(base + "/models", timeout=15) as response:
        payload = json.load(response)
    available = {item["id"] for item in payload["data"]}
    if model not in available:
        sys.exit("::error::KLEENE_MODEL is not served by this endpoint.")
except (urllib.error.URLError, TimeoutError, ValueError, KeyError, TypeError):
    sys.exit("::error::Cannot read /models from the runner. Configure endpoint access before running a model benchmark.")
print("Model endpoint is reachable and serves the configured model.")
