#!/bin/sh
# Report what the installed FigCraft offers: versions, the MCP tool count, the command count and
# the command namespaces, so an agent can tell whether this skill still matches the build in front of it.
#
# Usage: sh probe.sh            (finds figcraft-cli on PATH)
#        FIGCRAFT_CLI=/path/to/figcraft-cli sh probe.sh
set -eu

cli=${FIGCRAFT_CLI:-figcraft-cli}
if ! command -v "$cli" >/dev/null 2>&1; then
    echo "figcraft-cli not found: put it on PATH or set FIGCRAFT_CLI" >&2
    exit 1
fi

echo "cli:      $("$cli" --version)"
if command -v figcraft >/dev/null 2>&1; then
    echo "app:      $(figcraft --version 2>/dev/null || echo 'present, version not reported')"
else
    echo "app:      not on PATH"
fi

# shellcheck source=tool-count.sh
. "$(cd "$(dirname "$0")" && pwd)/tool-count.sh"
echo "mcp tools: $(tool_count "$cli")"

# `commands --json` pretty-prints an array of objects, one `"id": "…"` line per command.
ids=$("$cli" commands --json | sed -n 's/^    "id": "\([^"]*\)".*/\1/p')
count=$(printf '%s\n' "$ids" | grep -c .)
echo "commands: $count"
echo "namespaces (commands per namespace):"
printf '%s\n' "$ids" | cut -d. -f1 | sort | uniq -c | sort -rn | awk '{printf "  %-16s %s\n", $2, $1}'
