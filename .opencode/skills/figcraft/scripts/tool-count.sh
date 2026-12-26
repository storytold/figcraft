# Sourced by probe.sh and dump-commands.sh: `tool_count CLI` prints how many tools the CLI's MCP
# server lists. It starts a headless session confined to an empty temporary folder, sends
# `initialize` and `tools/list`, and counts the tool definitions in the reply.
tool_count() {
    _tc_dir=$(mktemp -d)
    printf '%s\n' \
        '{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"probe","version":"1"}}}' \
        '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}' |
        "$1" mcp --headless --automation-read-root "$_tc_dir" --automation-write-root "$_tc_dir" 2>/dev/null |
        grep '"id":1' | grep -o '"inputSchema"' | grep -c . || true
    rm -rf "$_tc_dir"
}
