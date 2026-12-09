#!/usr/bin/env bash
# App-specific checks retained alongside shared packaging lint.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

bash packaging/server/install-test.sh
if grep -rniE 'photoshop|psd|photocraft|vectorcraft|illustrator|adobe|figma' packaging/ .github/ \
    --exclude=packaging-lint.yml --exclude=check-app-specific.sh; then
  echo "::error::package metadata mentions another product (see above)" >&2
  exit 1
fi

# The Linux MIME package claims FigCraft's types only, never every zip on the system: its <magic>
# rules are evaluated directly (string matches, nested ones as "and"), no update-mime-database.
python3 -I - <<'PYEOF'
import io
import xml.etree.ElementTree as ET
import zipfile

NS = {"m": "http://www.freedesktop.org/standards/shared-mime-info"}
TYPES = ET.parse("packaging/linux/ai.storyteller.figcraft.mime.xml").getroot().findall("m:mime-type", NS)
ZIP_SIGNATURE = b"PK\x03\x04"

def value_of(match):
    # The C-style escapes (\ooo, \xhh, \n) a string match may use.
    return match.get("value").encode("utf-8").decode("unicode_escape").encode("latin-1")

def hits(match, data):
    assert match.get("type") == "string", "unexpected match type; extend this check"
    value = value_of(match)
    start, _, end = match.get("offset").partition(":")
    found = any(data[at:at + len(value)] == value for at in range(int(start), int(end or start) + 1))
    children = match.findall("m:match", NS)
    return found and (not children or any(hits(child, data) for child in children))

def claimed_by(data):
    return {mime.get("type") for mime in TYPES for match in mime.findall("m:magic/m:match", NS)
            if hits(match, data)}

def zip_of(*names):
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        for name in names:
            archive.writestr(name, b"data")
    return buffer.getvalue()

for label, data in (
    ("empty-entry zip", ZIP_SIGNATURE + b"\0" * 64),
    ("plain zip", zip_of("readme.txt")),
    ("docx", zip_of("[Content_Types].xml", "word/document.xml")),
    ("xlsx", zip_of("[Content_Types].xml", "xl/workbook.xml")),
    ("jar", zip_of("META-INF/MANIFEST.MF", "Main.class")),
    ("apk", zip_of("AndroidManifest.xml", "classes.dex")),
    ("xfig drawing", b"#FIG 3.2  Produced by xfig\n"),
):
    assert not claimed_by(data), f"the MIME package claims a {label}: {claimed_by(data)}"
assert claimed_by(b"fig-kiwi\x0f\0\0\0rest") == {"application/x-fig-design"}
assert claimed_by(b"fig-jam.\x0f\0\0\0rest") == {"application/x-jam-board"}
for mime in TYPES:
    for match in mime.findall("m:magic/m:match", NS):
        assert value_of(match) != ZIP_SIGNATURE or match.findall("m:match", NS), \
            f"{mime.get('type')} matches the bare zip signature"
# A zip-based .fig, .jam or .sketch is claimed by its extension; being a sub-class of
# application/zip keeps that answer when content sniffing finds a zip.
parents = {mime.get("type"): {sub.get("type") for sub in mime.findall("m:sub-class-of", NS)}
           for mime in TYPES}
for name in ("application/x-fig-design", "application/x-jam-board", "application/x-sketch"):
    assert "application/zip" in parents[name], f"{name} is not a sub-class of application/zip"
print("FigCraft MIME package ok")
PYEOF

# The Nightly's app-side synthetic suites: the icon containers and provenance, the macOS metadata
# and signing scripts against stand-in Apple tools, the caller contracts, and the Arch tarball. No
# app build, no signing material and no network.
python3 -I packaging/nightly-tests.py
bash packaging/linux/nightly-launch-test.sh
bash packaging/linux/nightly-arch-tar-test.sh
# Every Nightly shell script must parse: a quoting slip breaks bash -n, and nothing else would
# catch it until a runner started the script for real.
for script in packaging/nightly-common.sh packaging/linux/nightly.sh packaging/linux/nightly-launch.sh \
  packaging/linux/nightly-package-launch.sh \
  packaging/linux/nightly-launch-test.sh \
  packaging/linux/nightly-arch-tar.sh packaging/macos/nightly-lib.sh packaging/macos/nightly.sh \
  packaging/macos/nightly-sign.sh packaging/macos/nightly-verify.sh; do
  bash -n "$script"
done

python3 - <<'PYEOF'
import yaml
manifests = []
for name in ("ai.storyteller.figcraft.yml", "ai.storyteller.figcraft.bundle.yml"):
    with open("packaging/linux/flatpak/" + name) as source:
        manifest = yaml.safe_load(source)
    assert manifest["id"] == "ai.storyteller.figcraft" and manifest["command"] == "figcraft", name
    manifests.append(manifest)
for key in ("runtime", "runtime-version", "sdk", "finish-args"):
    assert manifests[0][key] == manifests[1][key], f"Flatpak manifests disagree on {key}"
print("FigCraft package identity ok")
PYEOF
