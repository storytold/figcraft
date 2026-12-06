# Connecting to FigCraft

The authoritative pages are `docs/mcp.md` (MCP server), `docs/cli.md` (`figcraft-cli`) and
`docs/control-protocol.md` (the desktop app's control channel). This page is the short version an
agent needs.

## Modes

| Command | What runs |
|---|---|
| `figcraft-cli mcp --headless --automation-read-root DIR --automation-write-root DIR` | An in-process session with one untitled document, no window, CPU rendering. |
| `figcraft-cli mcp` | With the ArtCraft Launcher's *Settings › AI agents* switch naming FigCraft: the open FigCraft window (what happens while it is closed follows *When FigCraft is closed* in Preferences, or `--when-closed launch\|headless\|error`). Without the switch: headless, and both roots are required. |
| `figcraft-cli mcp --attach PORT` | Deprecated. Drives a window started with `figcraft --control PORT` over the loopback control channel. Takes no automation roots: the app's own flags confine it. `--timeout SECONDS` (1–600, default 60) bounds each request. |

All of them speak newline-delimited JSON-RPC 2.0 over stdio (MCP protocol `2025-06-18`; older
`2025-03-26` and `2024-11-05` clients are accepted).

## Automation roots

- `--automation-read-root DIR` and `--automation-write-root DIR`, each repeatable, each an
  existing folder (a missing one stops the server at startup).
- Reads must be inside a read or a write root; writes inside a write root. Anything else is a tool
  error such as `automation path rejected: … is outside the folders that may be written: …`.
  Nothing is written, and the server keeps serving.
- `initialize`'s `instructions` and the `agent_folders` tool name the folders.
- A relative path is made absolute against the working directory of the process that runs the
  command (the server's; the app's when attached), not against a root. Pass absolute paths inside
  the roots.
- `figcraft-cli info`, `diff`, `export`, `convert`, `render` and `run` take the same two flags.

## Fonts

Headless text uses FigCraft's built-in fonts plus the installed system fonts, like the app. For
renders that match on every machine (CI), add `--no-system-fonts` or set
`FIGCRAFT_NO_SYSTEM_FONTS=1`.

## OpenCode

Add the server to `opencode.json` (the project's, or `~/.config/opencode/opencode.json`), with
absolute paths for your machine:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "figcraft": {
      "type": "local",
      "command": ["/path/to/figcraft-cli", "mcp", "--headless",
                  "--automation-read-root", "/work/project",
                  "--automation-write-root", "/work/project/out"],
      "enabled": true
    }
  }
}
```

Leave out `--headless` (and, with the launcher's switch on, the roots) to reach the open app.

OpenCode finds this skill by itself in a FigCraft checkout (`.opencode/skills/figcraft/`). To use
it in other projects, copy it into your global skills folder from the checkout's root:

```sh
mkdir -p ~/.config/opencode/skills
cp -R .opencode/skills/figcraft ~/.config/opencode/skills/
```

## Other clients

`docs/mcp.md` › *Configure a client* has Claude Code and Claude Desktop entries. On Windows, write
paths with forward slashes or doubled backslashes. The Linux AppImage bundles the CLI:
`FigCraft.AppImage cli mcp …` works wherever `figcraft-cli mcp …` does.

## The control channel (attached mode)

- Listens on 127.0.0.1 only. Each connection presents the app's per-launch token first;
  `--attach` reads it from the token file the app wrote for that port (or
  `FIGCRAFT_CONTROL_TOKEN`).
- Requests run on the UI thread at the start of the next frame. One the app does not answer within
  60 s times out, and the error says whether it was dropped (not applied) or is still running
  (it will take effect).
- A minimised or covered window still answers everything that acts on the app's state. Only window
  captures and injected input wait for a drawn frame. Under Wayland, where the app can't tell it is
  minimised, a window that draws nothing for 0.2 s is treated as hidden, so each request takes
  about half a second.
- Attached calls are never replayed after a transport failure. Inspect the document before you
  retry an edit; the next call reconnects.
