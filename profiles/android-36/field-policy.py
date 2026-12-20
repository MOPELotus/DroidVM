"""Build field-policy.tsv from the Android 16 non-SDK interface list.

Source: https://dl.google.com/developers/android/baklava/non-sdk/hiddenapi-flags.csv
Run with the downloaded CSV as the sole argument. No network access at build time.
"""
import hashlib
import json
from pathlib import Path
import sys

root = Path(__file__).parent
data = Path(sys.argv[1]).read_bytes()
if hashlib.sha256(data).hexdigest() != "9102af02fe6ab68b92464bdff5e5b09f3bd62c65d1130aaf85d3296f17d38074":
    raise SystemExit("unexpected Android 16 hiddenapi-flags.csv digest")

fields = set()
for path in root.glob("*.json"):
    profile = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(profile, dict):
        continue
    for cls in profile.get("classes", []):
        if isinstance(cls, dict):
            for field in cls.get("fields", []):
                if isinstance(field, dict) and "descriptor" in field:
                    fields.add(f"L{cls['name']};->{field['name']}:{field['descriptor']}")

rows = []
for line in data.decode().splitlines():
    signature, _, flags = line.partition(",")
    if signature in fields:
        rows.append(f"{signature}\t{flags}\n")
(root / "field-policy.tsv").write_bytes("".join(sorted(rows)).encode())
