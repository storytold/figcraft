#!/bin/sh
# Headless end-to-end check, confined to a temporary folder: build a card with auto layout,
# save it, read it back and export it as PNG. Touches nothing outside that folder.
#
# Usage: sh smoke-test.sh       (finds figcraft-cli on PATH)
#        FIGCRAFT_CLI=/path/to/figcraft-cli sh smoke-test.sh
set -eu

cli=${FIGCRAFT_CLI:-figcraft-cli}
if ! command -v "$cli" >/dev/null 2>&1; then
    echo "figcraft-cli not found: put it on PATH or set FIGCRAFT_CLI" >&2
    exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT INT TERM

cat > "$work/card.json" <<'JSON'
[
  {"command": "node.create", "as": "card", "params": {"type": "frame", "name": "Card",
    "width": 320, "props": {"fill": "#FFFFFF", "cornerRadius": 12,
    "layout": "vertical", "padding": 24, "gap": 12, "sizingV": "hug"}}},
  {"command": "node.create", "params": {"type": "text", "parent": {"$ref": "card"},
    "text": "Hello", "props": {"fontSize": 28}}}
]
JSON

fail() { echo "FAIL: $1" >&2; exit 1; }

"$cli" run "$work/card.json" --out "$work/card.figcraft" --automation-read-root "$work" --automation-write-root "$work" >/dev/null || fail "run"
[ -s "$work/card.figcraft" ] || fail "no .figcraft written"

info=$("$cli" info "$work/card.figcraft" --automation-read-root "$work" --automation-write-root "$work") || fail "info"
printf '%s\n' "$info" | grep -q '"Card"' || fail "info does not list the Card frame"

"$cli" export "$work/card.figcraft" -o "$work/card.png" --node Card --scale 2 --automation-read-root "$work" --automation-write-root "$work" || fail "export"
# A PNG starts with the bytes 0x89 'P' 'N' 'G'.
[ "$(head -c 4 "$work/card.png" | tail -c 3)" = "PNG" ] || fail "export did not write a PNG"

echo "OK: built, saved, read back and exported a card ($("$cli" --version))"
