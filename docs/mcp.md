# FigCraft MCP server

FigCraft ships a [Model Context Protocol](https://modelcontextprotocol.io) server so AI agents can
design with it: create and edit layers, run any menu command, inspect the result as JSON and look at
it as a PNG. It speaks newline-delimited JSON-RPC 2.0 over stdio (MCP protocol `2025-06-18`;
`2025-03-26` and `2024-11-05` clients are accepted too).

## Set up

Build the CLI with `cargo build --release -p figcraft-cli` (the binary is
`target/release/figcraft-cli`, `figcraft-cli.exe` on Windows), then register it with your agent tool
as a stdio MCP server by its absolute path (the build does not put it on `PATH`). There are two
setups: the agent works in the open FigCraft window, where you watch it, or in a session of its own
without a window.

### In the open FigCraft window

1. In FigCraft, open **Preferences › Integrations › AI agents…** and tick **Let AI agents use this window** (off
   by default; **Allow Agent Control** stays on). With the Craft suite's `AI-MCP` flag on, that
   page has no such checkbox: turn on the ArtCraft Launcher's *Settings › AI agents* switch for
   FigCraft instead (see below). FigCraft starts listening at once, no restart: on
   a free loopback port (or the **Control Port** you set), with a token kept in an owner-only file
   in its settings folder, and it publishes where in `agent-connection.json` there. Unticking it,
   or turning Allow Agent Control off, stops it and removes the file. Only you can tick it: an
   agent's request can't change these settings, over any channel.
2. Register `figcraft-cli mcp` with both automation roots and no `--headless`. Like every agent
   entry point it refuses to start without them. Every call carries them, and the window runs it
   only while the folders it confines that call to lie inside them, checked with the very folders
   the call then runs under: the agent folders (Preferences › Integrations › AI agents…; `Documents/ArtCraft/Agents/FigCraft` unless you picked your
   own), or the roots FigCraft was started with. Otherwise the call says so and nothing reaches the
   window. Giving the agent folder itself as both roots is enough. It picks its route when it
   starts: if agents were still off then, it runs headless in those folders, so restart the MCP
   server, or the agent tool, after turning agents on:

```sh
/path/to/target/release/figcraft-cli mcp --automation-read-root /path/to/Documents/ArtCraft/Agents/FigCraft --automation-write-root /path/to/Documents/ArtCraft/Agents/FigCraft
```

```json
{"mcpServers": {"figcraft": {"command": "/path/to/target/release/figcraft-cli",
  "args": ["mcp", "--automation-read-root", "/path/to/Documents/ArtCraft/Agents/FigCraft", "--automation-write-root", "/path/to/Documents/ArtCraft/Agents/FigCraft"]}}}
```

Before every call the CLI reads `agent-connection.json` and signs in with the challenge handshake
(the window proves it holds the token first, and the token never crosses the wire), so the client's
configuration holds no port and no token, and FigCraft may start, quit or restart while the client
stays connected. What agents ask the window to read or write is confined to the agent folder,
`Documents/ArtCraft/Agents/FigCraft` (made when missing), or to the folders set on the AI agents
page (shown with the `AI-MCP` flag; once set, they apply without it too), unless the app was started
with automation roots of its own, which apply instead; agents can't change these settings
(`pref.agents` refuses every request from an agent or the control channel), and the
`agent_folders` tool tells an agent where it may work.

Connecting a client and listing tools, prompts or resources leaves a closed app closed.
A tool call or explicit resource read that finds FigCraft closed follows
*When FigCraft is closed* (on the same page with the `AI-MCP` flag; start it by default): `launch`
starts it and waits for it, `headless` serves a session without a window instead (in the agent
folders, or the automation roots given to `mcp`), and `error` answers with an error that asks to
open FigCraft. `--when-closed launch|headless|error` overrides the saved setting. The channel takes requests of
up to 1 MiB and answers with up to 8 MiB: put large images in a file in the agent folder and open it
rather than sending them inline. A Nightly never listens, and neither does a window started with
`--control` (that channel stays the script's, see below).

This is the same agent link every Craft app has (craft-libs `craft_automation::agents::AgentLink`).
With the Craft suite's `AI-MCP` flag on, the ArtCraft Launcher's *Settings › AI agents › Let AI agents
use Craft apps* decides instead of the checkbox, and the page adds the folders agents may open
from and save to, *When FigCraft is closed*, and *Servers agents can reach* (none by default: each
entry is a `ws://` or `wss://` address with no query or key that agents may join and publish to, as
`--automation-allow-server` allows below).

The older way still works for now: start FigCraft with `figcraft --control 7979` and register
`figcraft-cli mcp --attach 7979` (deprecated, see the table below).

### Without a window (headless)

```sh
/path/to/target/release/figcraft-cli mcp --headless --automation-read-root /work/project --automation-write-root /work/project/out
```

A generic MCP client configuration:

```json
{"mcpServers": {"figcraft": {"command": "/path/to/target/release/figcraft-cli",
  "args": ["mcp", "--headless", "--automation-read-root", "/work/project", "--automation-write-root", "/work/project/out"]}}}
```

The server runs its own engine session with one untitled document, no window. Both roots are
required and must be existing folders: every file a call reads must lie inside a read root or a
write root, and every file it writes inside a write root; anything else is refused. FigCraft's own
folders, which no call names (such as the icons folder), are not confined (see
[Confining file access](#confining-file-access)). `--headless` keeps every call in that session.

Incoming lines are limited to **32 MiB before the newline**, including whitespace. The limit is
enforced while reading: an oversized or unterminated frame stops at the first excess byte, returns
JSON-RPC error `-32600` (`message too large`, null id), and closes the stdio session without reading
the rest or dispatching later requests. Lines within the limit keep the same JSON-RPC behavior.

The server lives in `crates/mcp` (`figcraft-mcp`) and is started by the CLI:

| Command | Backend |
|---|---|
| `figcraft-cli mcp` (both roots) | **The open app**: chosen when the server starts. If agents may use FigCraft then (Preferences › Integrations › AI agents, or the ArtCraft Launcher's switch with the `AI-MCP` flag, see [Set up](#in-the-open-figcraft-window)), each call goes to the open FigCraft window while they still may, which runs it only while its agent folders lie inside the roots (otherwise the call fails and says why, with no fallback to headless); while it is closed, the saved *When FigCraft is closed* setting decides (start it by default), or `--when-closed launch\|headless\|error` instead. Otherwise the server is headless in the roots for its whole run: restart it after turning agents on. |
| `figcraft-cli mcp --headless` | **Headless**: an in-process engine session with one untitled document. No window; renders with the CPU renderer. |
| `figcraft-cli mcp --attach <port>` | **Attached** (deprecated, goes in a future release; it prints a line saying so): drives a running FigCraft app through its control channel (`figcraft --control <port>`). The user sees every change live. |

`--attach` (deprecated) also takes `host:port`. The control channel only listens on 127.0.0.1, and every
connection shows the app's per-launch token first: `--attach` reads it from the token file the app
wrote for that port (or `FIGCRAFT_CONTROL_TOKEN`; see [control-protocol.md](control-protocol.md)). The app takes up
to 60 s over each request; `--timeout SECONDS` (1–600) raises that for a client that sends big
batches: `figcraft-cli mcp --attach 7979 --timeout 300`. Headless has no such limit.

`save_file` in the open window or an attached app can take longer than that. A `.figcraft` save
is written on the app's worker thread, so when its reply is lost or comes too late while the file
is still being written, `save_file` keeps asking the app how that save went (`save.status`, see
[control-protocol.md](control-protocol.md)) for up to 10 more minutes, then returns its real
outcome. Allow for that wait when you set your own deadline for the call. If the app still can't
say by then, `save_file` fails and asks you to check the file before saving again. A save that was
refused, failed while writing, or never started fails at once.

While an attached agent works, the app shows where, as it shows a person in a live session: its
avatar, in a colour of its own and named as its comments are signed ("Claude (agent)", see
Comments), joins the people row at the top of the right panel, and the canvas outlines the layers
its last edit changed, or that it last selected, with its name. Both go 8 seconds after its last
command, and only the file it works in shows them. This is display only: no undo step, nothing
saved, nothing sent to a live session's other people, and nothing changes in what the agent may
do. The avatar's menu offers **Follow agent** (`agent.follow {on?}`, `on` omitted toggles; it
answers `{following, agent?}`): the view goes to the page of the layers the agent works on and
fits them when they aren't all in view, after each of its commands, while a frame around the
canvas says so; when the agent goes to another page itself, the view stays there with it, and
starting to follow with none of its layers to show goes to the page it last worked on. The view
follows one at a time: following the agent stops following a person in a live session
(`collab.follow`), and following a person, or their spotlight, stops following the agent.
**Stop following**, Escape, moving the view yourself or putting another tab in front stops it
(a request that only names another file's `document` doesn't), and it ends when the avatar goes
or another agent starts working in the file; with no agent at work in the open file
`agent.follow` is refused.

An attached agent's copies stay inside FigCraft: `edit.copy` and `edit.cut` fill the app's own
clipboard, which the agent's `edit.paste` uses, but never the system clipboard, so nothing the
agent does replaces what the user copied (or reads it: the agent's paste never takes what another
app put there). The Copy as commands (`edit.copyAsText`, `edit.copyAsCss`, `edit.copyAsSvg`,
`edit.copyAsPng`, `edit.copyLink`) write only the system clipboard, so for an agent they put
nothing anywhere: read the CSS with `inspect.code` (`language: "css"`) and write SVG or PNG with
`file.exportSvg` or `file.export`. To hand layers to another app, export them or let the user
copy them in the window.

Attached calls are never automatically replayed after a transport failure: the app may have
applied the request before its reply was lost. The error reports that the operation may have
completed; inspect the document before retrying an edit. The next explicit call reconnects.
If that connection cannot be established, the error says the request was not sent.
A reply from the app is read up to **512 MiB before the newline** (the largest window capture is
256 MiB as base64). The backend stops reading a longer reply at the first byte past the limit and
treats it like a lost reply: the connection is closed, the operation may have completed, and the
next call reconnects. For larger exports, give `export` a `path` or lower the scale.
A connection the app closed while it sat idle is noticed before the next request is written and
replaced then, so a pause between calls is not an error.

The app keeps answering while its window is minimised or covered by other windows (see
`docs/control-protocol.md`): edits, inspection (`inspect_ui` too), pointer, key and text input and
renders work as usual (minimised, each request to the app takes up to about 0.1 s; under Wayland,
which can't report a minimised window, about half a second). Only a capture
of the window itself (`screenshot` with `window`) needs it on screen: it is then an error at once;
`screenshot` without `window` renders the document instead.

### A file open in a window and in a headless session

A headless session (`--headless`, or a call made with no window) edits its own copy of the file in
memory: the window sees nothing until the agent calls `save_file`. The open window notices that save
by itself and reloads the tab in place (`file.refresh`, see [Control protocol](control-protocol.md)),
keeping the tab, its view and the selection that still exists. Close and reopen are not needed. A
tab with unsaved changes of its own is not reloaded: the app says once for each such save that the
file changed on disk, and *Revert to saved* loads the agent's version (or *Save as* keeps both). A save still being
written, or one the app can't read, leaves the tab as it was and is tried again later. Through the
ArtCraft Launcher, with the window open, the agent edits the window's own document and every change
shows at once, with no save needed.

### Confining file access

The roots below confine the session `figcraft-cli mcp` runs itself, with no window. On the open
window's route the window confines each call to its agent folders (or the roots it was started
with); every call carries the roots and the window runs it only while those folders lie inside
them, checked with the folders the call then runs under. A server attached with `--attach` runs the commands inside
the app instead, so the app confines them — from the flags it was started with, not from anything
passed to the CLI.

```sh
figcraft-cli mcp --headless --automation-read-root /work/project --automation-write-root /work/project/out
```

```json
{"mcpServers": {"figcraft": {"command": "/path/to/figcraft-cli",
  "args": ["mcp", "--headless", "--automation-read-root", "/work/project", "--automation-write-root", "/work/project/out"]}}}
```

The two flags (the other Craft apps take the same ones) keep an agent to the folders you give it.
Each may be given more than once, as `--flag DIR` or `--flag=DIR`:

- Every file a tool call reads must lie inside a **read root or a write root**; every file it writes
  inside a **write root**. Anything else is refused with an ordinary tool error the agent can read
  and correct, for example `automation path rejected: /etc/x.png is outside the folders that may be
  written: /work/project/out`. Nothing is written and the server keeps serving.
- Read and write authority are separate. With only `--automation-read-root` nothing can be written
  to disk (`export` and the export commands without a `path` still return the bytes). `mcp`
  refuses to start unless both `--automation-read-root` and `--automation-write-root` are supplied,
  headless or for the open window. Attached MCP takes neither flag; the attached app's roots govern
  its file access.
- The roots must be existing folders: a missing one, or a file, stops the server at startup.
  `initialize`'s `instructions` name the folders, so the agent knows where it may work.
- **What is covered:** everything a call does, because the engine reaches the file system through
  one module (`crates/engine/src/automation/file_access.rs`), and `crates/engine/clippy.toml` refuses `std::fs`
  anywhere else in the engine, so a command added later is covered too. That is `open_file` (and the
  `variables` file it may name), `save_file`, `export {path}`, and through `run_command` / `batch`
  every command that names a file: `file.open`, `file.openRecent` (recent files outside the roots
  are never listed, opened, removed or named: `index` counts the files listed), `file.reopenClosed`
  (closed files outside the roots are passed over, never opened or named), `file.import`,
  `file.placeImage`, `image.place`, `file.save`, `file.saveAs`, `file.revert`, `file.recover`,
  `file.export`, `file.exportSvg`, `file.exportLayers` (and the folders it makes), `file.exportFramesPdf`, `file.exportPrototypeHtml`, the images and variables JSON read next to an imported REST API
  file, `library.add` and the library files open documents link to, `variable.import` /
  `variable.export`, `codeConnect.import` / `codeConnect.export`, `component.playground {path}`,
  `plugin.import {path}`, a development plugin's module read again from disk,
  `plugin.directory.publish {path}` and its assets, `collab.recoverFile {path}`, and the headless
  `ui.render` / `ui.screenshot` with a `path`.
- **How paths are resolved:** a relative path is made absolute against the working directory of
  the process that runs the command (the attached app's, not the server's, when attached; a
  refusal says what the path was taken as), then its links are followed: the real path is what is compared and what is opened. For
  a file that doesn't exist yet, its nearest existing folder is resolved and the rest must be plain
  names, so `..` below a folder that doesn't exist is refused, and so is a link that leads nowhere
  (writing through it would create its target, wherever that is). A path outside the roots gets
  the same refusal whatever exists there, so a refusal doesn't tell what is outside. Folders are
  compared by whole names: `/work2/x` is not inside `/work`. On Windows the case comes from the disk (`C:\WORK\x` is
  inside `C:\work`), `\\?\C:\…` paths are resolved like drive-letter ones, and
  new names that are devices (`CON`, `NUL`, `COM1`…) or streams (`a.png:x`) are refused.
  A path on another computer (`\\server\share\…`, `\\?\UNC\…`, WebDAV's `\\host@SSL\share\…`) or a device
  path (`\\.\pipe\…`, `\\?\GLOBALROOT\…`) is refused by its spelling before anything looks it up, since looking
  it up would contact that host, unless a root is on the same share; a link whose target is one of those is
  refused too. A local volume's `\\?\Volume{…}\` path is let through. A link whose text is a native NT name
  (`\Device\…`, `\??\…`, `\GLOBAL??\…`) is refused as a device path, and so is a name that ends in a period or a space, in a
  path or as a link's target, since Windows trims it where it looks a name up.
- **The network:** confined calls cannot reach a FigCraft or plugin server, except for
  `collab.join`, `collab.publish` and `collab.share` to a server explicitly allowed with
  `--automation-allow-server` (below), and `collab.reconnect` of a session on such a server. Hosting a file (`collab.host`, `collab.share {via: "local"}` or `{via: "private"}`), letting
  people into a private session the window already hosts (`collab.invite`, `collab.admit`, `collab.decline`, `collab.outside`), team
  libraries on a server (`library.check` refuses, and `library.updates` / `library.list` report the
  refusal for each instead of the last version fetched), plugin directories and plugins' web requests remain refused with
  `automation roots are set: commands don't reach the network …`. The app started with the flags
  confines its own window too, so its sharing is off as well, except on the servers its own
  `--automation-allow-server` flags name. One exception: a root on a network
  share (a UNC path such as `\\server\share\…`, or a mounted network drive) is still a root, so
  reading and writing inside it reaches that file server, and saving there sends the document to
  it. Give only roots you would let the agent's files go to.
- **Joining and publishing on one approved server:** add one or more
  `--automation-allow-server wss://figcraft.example.com/` flags. Each URL must be a `ws://` or
  `wss://` server address with no query or key, except the certificate pin below. A join link, or the server address of
  `collab.publish {server}` and `collab.share {via: "online", server?}`, is accepted only when its
  parsed scheme, host and port match an allowed server and its path is within that server's path
  prefix. These are the only newly permitted network operations. A server that takes files only
  with its key gets it in the publish address (`wss://figcraft.example.com/?key=…`) or in `key`,
  never in the allowlist. Hosting on this computer or the local network, team libraries and plugin
  directories remain blocked. Without this flag the network remains blocked, as before.

  A session an app hosts with its own certificate (a private session, `collab.host` on the network)
  has `cert=…` in its invite link. Allow it with that pin:
  `--automation-allow-server "wss://192.168.1.20:47900/?cert=<the link's cert>"`. Only that one
  certificate is then allowed there, and it is new each time the app starts sharing, so the flag
  changes with it. An address without the pin never allows such a link.

  A confined session publishes the document it has open, which it can only have opened from inside
  its read roots: `open_file`, then `collab.publish {server: "wss://figcraft.example.com/?key=…"}`,
  and `collab.peers` has the new file's edit and view links once the upload is done.

  It also lets an agent join a file that was published once from the desktop app, or on the
  server's machine with `figcraft-server files add design.figcraft` ([server.md](server.md)). Give headless MCP
  the file's **edit link**, then call `collab.join` with it. The server-hosted document is the shared
  source of truth: the agent's edits sync to the server and other clients in the live session, and
  the server keeps confirmed edits after everyone disconnects. A later headless MCP process can
  join again with the same link. The desktop app does not need to stay open on the publishing
  machine. A local `.figcraft` file is not automatically kept in sync; use `file.saveAs` to save a
  separate local snapshot inside a write root when needed.

  For example:

  ```sh
  figcraft-cli mcp --headless --automation-read-root /work/designs --automation-write-root /work/designs \
    --automation-allow-server wss://figcraft.example.com/
  ```

  The edit link is a file-specific secret; give it only to the agent and clients you trust. Use an
  edit link, not a view link, when the agent must change the file.

  The desktop app takes the same flag, for one window an agent drives through `--control` and a
  person also publishes from or joins live sessions in: `figcraft --control 7979
  --automation-read-root DIR --automation-write-root DIR --automation-allow-server
  wss://figcraft.example.com/` lets the window, its control channel and `figcraft-cli mcp --attach`
  reach that server, with the same matching rules. The app refuses to start when an allowed server
  isn't a `ws://` or `wss://` address without a query, or when it is given without a root.
- Not confined: the app's own folders, which no tool names (preferences, Data Recovery copies,
  plugins installed from a plugin directory, the system fonts, and the icons folder: `icons.search`
  lists its icon names and `icons.insert` reads an icon's SVG from it, also in a headless session).
- `--attach` with either flag is a usage error: the app runs the commands, so only the app can
  confine them. Start it with the same flags, `figcraft --control 7979 --automation-read-root DIR
  --automation-write-root DIR` (see [Control protocol](control-protocol.md#confining-file-access)),
  then attach as usual. The attached `screenshot` gets its PNGs from the app as data, so no
  temporary file is written anywhere.
- A path is checked, then opened: another program that swaps a folder for a link in between can
  still win that race. The roots keep an agent to the files it was given, not other software on the
  computer; if that matters, run the server as a user that can't change the roots' folders.

### Fonts

The headless server lays text out with the same fonts as the app: the fonts built into FigCraft
plus the installed system fonts, indexed once, the first time text is laid out (a session that
never touches text never pays for it). So text sizes, auto layout and exports match what users see
in the app. For renders that come out the same on every machine (CI), add `--no-system-fonts`
(`figcraft-cli mcp --headless --automation-read-root DIR --automation-write-root DIR
--no-system-fonts`) or set `FIGCRAFT_NO_SYSTEM_FONTS=1`: text then uses only the
built-in fonts. Attached, the app's own fonts apply. The browser build has no system fonts.

## Configure a client

Build the CLI first (`cargo build --release -p figcraft-cli`) and use the absolute path to
`target/release/figcraft-cli`.

The Linux AppImage bundles the CLI: `FigCraft.AppImage cli <args>` runs `figcraft-cli <args>`, so
`/path/to/FigCraft.AppImage cli mcp` works wherever `/path/to/figcraft-cli mcp` appears below.

### Claude Code

```sh
# the open FigCraft window (turn on agents in Preferences › Integrations › AI agents… first)
claude mcp add figcraft-window -- /path/to/figcraft-cli mcp --automation-read-root AGENT_FOLDER --automation-write-root AGENT_FOLDER
# headless, confined to two folders
claude mcp add figcraft -- /path/to/figcraft-cli mcp --headless --automation-read-root DIR --automation-write-root DIR
# drive the running app (start it with: figcraft --control 7979); deprecated
claude mcp add figcraft-app -- /path/to/figcraft-cli mcp --attach 7979
```

Or in a project's `.mcp.json`:

```json
{
  "mcpServers": {
    "figcraft": { "command": "/path/to/figcraft-cli", "args": ["mcp", "--headless", "--automation-read-root", "/work/project", "--automation-write-root", "/work/project/out"] }
  }
}
```

### Claude Desktop

`claude_desktop_config.json` (Settings > Developer > Edit Config):

```json
{
  "mcpServers": {
    "figcraft": { "command": "/path/to/figcraft-cli", "args": ["mcp", "--headless", "--automation-read-root", "/work/project", "--automation-write-root", "/work/project/out"] },
    "figcraft-app": { "command": "/path/to/figcraft-cli", "args": ["mcp", "--attach", "7979"] }
  }
}
```

On Windows, write the paths with doubled backslashes (`"C:\\Users\\me\\FigCraft\\figcraft-cli.exe"`)
or forward slashes. A configuration that passes only `["mcp"]` stops at start (Claude Desktop says
it failed to connect, and its log for the server reads `mcp requires both --automation-read-root
and --automation-write-root`). Add both roots: around FigCraft's agent folder for the open window
([Set up](#in-the-open-figcraft-window)), or with `--headless` for a session without a window
whatever FigCraft's settings say, as above.

## Conventions agents must know

- Coordinates are **page units** (1 unit = 1 px at 100% zoom), x right, **y down**.
- A layer id is its number (`12`), the `0:12` form, or the layer's link as Copy link to selection
  (Cmd/Ctrl+L, also in the layer's right-click menu under Copy as) copies it: `figcraft://node/12`.
  A user can paste that link into a prompt and it works as any tool's `id`/`ids`, and as the
  layer's resource (#2295). It names the layer in the file in front (or the `document` given).
  It works the other way too: an id or link a tool returned, typed or pasted into the Actions
  palette (Cmd/Ctrl+K), offers that layer first, and Enter selects it (opening its page) and
  zooms to it; a page's id opens the page (#3628).
- `create_node` and `set_properties` take `x`/`y` **relative to the parent frame** (the page when
  there is none, so they are page coordinates then). Groups and boolean groups have no coordinate
  space of their own: a layer in a group is placed in the frame (or on the page) the group is in.
  `rotation` is the layer's angle to its parent (Figma's plugin API `rotation` is the same); `absoluteRotation` sets its rotation on the page, what the Design panel's field shows; a call takes one of the two.
  `inspect_document` reports `x`/`y` the same way, plus `absoluteBounds` in page coordinates.
  In `props`, `fill` and `stroke` also accept `"none"` (either case) or `null` as no paint, the
  same as an empty `fills`/`strokes` list, so an outline-only shape can be made in one call.
  `wordBreak` (`normal` | `keepAll`, also on `text.wordBreak`; `keep-all` accepted as input,
  output always `keepAll`) wraps Korean word by word instead of between syllables; a word wider
  than the box still breaks. Chinese and Japanese text in the same layer keeps breaking between
  its characters, so HTML/CSS code export writes `word-break: keep-all` only for layers without
  it (CSS would hold those runs whole too).
- Frames, groups, sections and masks: drawing a frame or section with the `pointer` tool around
  layers puts those fully inside it in it; sections go only on the page or in sections (moves,
  drags, pastes and new sections elsewhere are refused or land on the page); resizing a section
  leaves its contents where they are, and so does resizing a frame with `cmd` held (constraints
  ignored); a layer a mask hides can't be clicked there, and a mask group's box and exports are
  the mask's (plus any layers under the mask).
- Repeated UI (buttons, inputs, cards, list rows, tab bars, icons) is a component and its copies
  are instances: make it once with `component.create` (or `create_node` type `component`) and place
  each other copy with `instance.create {component, parent?, x?, y?}` rather than duplicating the
  layers, so every copy follows the main. States and sizes are variants of one set: name the mains
  `Property=value` (`State=Default`, `State=Hover`) and run `component.combineVariants` on them;
  `component.addVariant {id}` adds one more. What changes per copy is a component property:
  `component.addProperty {id, name, type: text|boolean|instanceSwap, layer}` on the component, or
  on the set once its variants are combined, then `component.bindProperty {layer, property}` for
  each other variant's layer (a property added to one variant before combining stays that
  variant's, so an instance switched to another variant loses it); `instance.setProperties {ids,
  properties}` sets it on each copy. The server's `initialize` instructions say this too, since
  agents otherwise tend to copy layers.
- Children of an auto-layout frame are positioned by the layout: set `layout`, `gap`, `padding`,
  `mainAlign`, `crossAlign`, `sizingH`/`sizingV` instead of x/y. In one call, `layout` applies
  before the keys that tune it, so `{"layout": {"mode": "vertical"}, "gap": 8}` keeps the gap;
  auto layout keys beside a `layout` of `null` or `"none"` are refused. More auto layout props:
  - `sizingH` / `sizingV`: `fixed`, `hug` (auto layout frames and text) or `fill` (children in an
    auto layout flow). A child can't fill the axis its parent hugs along the flow: setting `fill`
    turns the parent `fixed` on that axis (the session notice reads "Width set to Fixed for <name>"),
    and a parent set to `hug` turns the children that filled it `fixed`. Across the flow the parent keeps
    hugging and the child takes the line's cross size (the largest sibling that doesn't fill, its min
    counted, padding outside); the parent turns `fixed` ("Height set to Fixed for <name>") only when no
    such sibling is left, and `fill` across a wrapping row that hugs that axis is refused. `node.set`
    lists each layer it turned `fixed` this way in `warnings` (such as `2 “Root” (frame): sizingV Hug → Fixed,
    because a layer in it now fills it`), and names a variant it leaves reaching past its
    component set when the set clips and has no auto layout (the set keeps its size, so the part
    outside is hidden; `layout.add` on the set makes it grow with its variants). A
    layer moved out of auto layout (or whose frame loses it) keeps its size as `fixed`. Fill
    children share the space like CSS flexbox, within their min/max.
  - `minWidth` / `maxWidth` / `minHeight` / `maxHeight` (px, `null` removes) bound Hug, Fill and
    Fixed sizes; a hugging text wider than its max width wraps.
  - `absolute: true` takes a child out of the flow (it stays where it is and follows its
    `constraints` when the frame resizes; Fill becomes Fixed).
  - `mainAlign` takes `min`, `center`, `max` or an auto gap: `spaceBetween` (no space at the
    edges), `spaceEvenly` (the same space in every gap and at the edges) or `spaceAround` (gaps
    twice the edge space). An auto gap never goes below 0.
  - `padding` never lets a frame get smaller than it: a fixed or hugging frame (or one with a
    smaller max size) sizes up to its padding.
  - `strokesIncluded` (default `true` for new auto layout): the frame's own inside stroke takes up
    space like padding (per side with `strokeSides`); center and outside strokes never do.
  - `reverseZ` (canvas stacking): `true` paints and hits the first child on top, `false` (default)
    the last. The layer order doesn't change.
  - `crossAlign: "baseline"` lines up the first text baselines in horizontal layouts (other layers
    align to the top; nested auto layout frames use their first child's baseline).
  - `wrap` with `crossGap` (alias `rowGap`) for the gap between wrapped rows (horizontal) or
    columns (vertical layouts wrap top to bottom into new columns).
  - `object.convertToGroup` / `object.convertToFrame` turn a frame into a group or back in place
    (layers stay put; a group has no auto layout, fill, stroke, corner radius, clipping or grids).
  - `object.convertToSection` turns a frame on the page or in a section into a section in place, and
    `object.convertToFrame` turns a section back into a frame (keeping its fill, not clipping).
  - `contentAlign` (wrapping layouts): `auto` (default) packs the lines `crossGap` apart at the
    start, centre or end `crossAlign` names (lines of nothing but fill children stretch instead);
    `spaceBetween` puts the free space between the lines (one line, or no free space: like `auto`).
  - Grid (`layout: "grid"`): `gridColumns`, `gridRows` (minimum; rows grow), `columnGap` /
    `rowGap`, track sizes `columnTracks` / `rowTracks` as `[120, "1fr", "auto"]` (px fixed, `fr`
    fill share, `auto` hug) or the `layout.setTrack {axis, index, sizing, value?}` command; on a
    child, `gridColumn` / `gridRow` (0-based anchor cell, `null` = placed automatically) and
    `gridColumnSpan` / `gridRowSpan`, and `gridAlignH` / `gridAlignV` (`min`, `center`, `max`;
    `auto` or `null` uses the frame's alignment) to align it in its cell. `fr` tracks behave like
    the CSS `fr` unit: a track never gets less than its content (a fixed-size child bigger than
    its share keeps it; the other `fr` tracks share the rest). `inspect` reports a grid child's
    resolved `gridCell`.
  - Tidy sweep (one undo step; a second run changes nothing; instance contents are skipped):
    `layout.fixSweep {ids?}` rounds the gap, the gap between lines and the padding of the auto
    layout frames in the layers (and inside them) to whole pixels, unless a variable sets them,
    then runs `layout.detachAbsolutes {ids?}`, which takes visible absolute layers back into the
    flow when the flow would leave them where they are (within half a pixel). Both return
    `{rounded, detached}` (the frame and layer ids they changed).
- Layer order: `node.reparent {ids?, parent, index?}` moves layers into `parent` (keeping their place
  on the canvas, or taking their place in its auto layout flow) and `node.reorder {id, index}` moves
  one within its parent. `index` counts the parent's children bottom first (in auto layout, the
  first in the flow) and is where the (first) moved layer ends up after the move, in the same parent
  or a new one; several layers land together in their stacking order. No `index`, or one past the
  end, puts them on top (last in the flow).
- **Every menu action is a command** (`list_commands`), and most commands act on `ids` when given,
  else on the selection. New layers become the selection.
- Colours are `"#RRGGBB"` or `"#RRGGBBAA"`. Inside fills and strokes, `color` may also be a hex
  string and gradients can be written `{"type": "linearGradient", "stops": ["#7048E8", "#1098AD"]}`;
  the engine reads them as its paint JSON, so `run_command`, `figcraft-cli run` and the control
  channel take them too. Effects passed through the MCP tools may use hex `color` strings as well.
- **Blend modes**: `blend` on a layer (`node.set`) or a paint (`fill.set` / `stroke.set`) is a
  menu label or CSS keyword (`"Normal"`, `"pass through"`, `"multiply"`, `"plusDarker"`, ...;
  `normal` is Normal). Every layer starts as pass-through: a shape's or text's blended paints blend
  with what is behind the layer, and a group's or frame's children with what is behind it, through
  clipping too (SVG exports put a clipping frame's clip on what it holds, since a clipped group
  would isolate it); Normal blends the paints and children among themselves first (SVG
  `isolation:isolate`, a PDF isolated group). Plus darker is exact in renders and pixel exports;
  PDF has no such mode (multiply) and SVG writes the CSS `plus-darker` keyword. Inspecting a layer
  reports a paint's `blend` when it isn't normal.
- **Fills hidden from exports**: a fill with `showInExport: false` (`fill.set {index,
  showInExport}`, also on a vector's `regions`, or in a paint passed to `node.set {fills}` or a
  text's `textFills`) still draws on the canvas, but the PNG, JPG, WebP, SVG, PDF and Vector
  Drawable exports, the Export panel's preview and Copy as PNG leave it out, so an export of a
  frame is transparent where that fill was (white in a JPG). Screenshots (`screenshot`), the
  component playground's preview and an offline prototype (`file.exportPrototypeHtml`) show it,
  as the canvas does. Each fill row, and the Fill row of a selected text range, has a "Hide from
  exports" toggle button for it. Inspecting a layer reports the flag on such a fill, so a fill read
  and written back keeps it. A Penpot export keeps it for a frame whose fills are all hidden from
  exports, through Penpot's frame setting, and a Penpot import reads that setting back. `.fig` files
  have no such setting, and Penpot has none for other layers or for some of a frame's fills: those
  exports write the fill as an ordinary one and say so in their `warnings`.
- **Drop shadows** hide behind what their layer covers, its fills (translucent and 0% ones too)
  and strokes, unless the effect has `showBehind: true`; groups, and layers whose pixels a layer
  blur or texture moves, hide them behind their pixels instead. SVG exports cut them out the same
  way, with filter regions as large as the effects reach.
- **Colour profile**: colour values are in the file's profile, sRGB (default) or Display P3
  (`inspect_document` reports `colorProfile`). `file.colorProfile {profile: srgb|displayP3,
  convert?}` changes it: `convert` (default true) converts every colour value so colours keep their
  appearance (a colour calculation's mix keeps its ends exact; its colours in between move
  slightly); `false` keeps the values and reinterprets them. Images are converted from their own colour
  profile into the file's space: an embedded ICC profile (PNG, JPG, WebP, TIFF; RGB or grey), a PNG's
  `sRGB` / `gAMA` / `cHRM` chunks, else sRGB (also for CMYK or damaged profiles); `image.place` reports
  the profile's name as `imageProfile` (`null`: none usable, taken as sRGB). PNG exports are tagged (`sRGB` chunk, or a Display P3 ICC profile plus
  `cICP`), JPG embeds the ICC profile for sRGB and for Display P3, WebP embeds it for Display P3 only (sRGB WebP is untagged), and SVG and RGB PDF export Display P3 files
  converted to sRGB (out-of-gamut colours clip). PDF with `cmyk` converts them to sRGB the same way and then to DeviceCMYK (with `outputIntent`, tagged by FigCraft's CMYK profile of that conversion). The app's canvas shows sRGB (P3 colours outside sRGB clip on screen):
  `view.proofSrgb {on?}` (View ▸ Soft-proof sRGB) stripes those pixels so `screenshot {window:
  true}` shows where they are (after the next canvas render), and the colour picker says Outside
  sRGB for such a colour.
- **Image adjustments**: image paints carry `filters` (exposure, contrast, saturation, temperature,
  tint, highlights, shadows; each -1..1). `image.adjust {ids?, target?: fill|stroke, index?,
  preset?, filters?}` applies a built-in preset (`vivid`, `muted`, `warm`, `cool`, `blackAndWhite`,
  `fade`, `reset`) or one saved in the file, with any `filters` values on top.
  In the image picker, double-click a slider's track or thumb with the left mouse button to reset that adjustment to zero.
  `image.replace {ids?, target?: fill|stroke, index?, data | path}` puts another image in a paint
  (by default each layer's top image paint), keeping its fill mode, crop, position and adjustments;
  a paint at `index` that isn't an image becomes one, filling the layer. In place of `ids`, pass
  `style` (a colour style's id or name, with `index?`) to put it in the style's paint, or `slots`
  (`[{id, fills, index, range: [start, end] | null}]`, the paint slots `selection.colors` lists, a
  text range's fill among them) to put it in each slot's paint.
  `image.data {image | ids?, target?, index?}` reads an image the file holds, by its key (a paint's
  `image`) or a layer's paint, as `{image, format, width, height, bytes, data}`: `data` is base64 of
  the original file, never re-encoded. Plugins with read access may call it.
  `image.savePreset {name, filters?}` saves the current (or given) adjustments in the file,
  `image.deletePreset {name}` removes one and `image.presets` lists both kinds.
  `image.altText {ids?, index?, alt?}` sets the alt text of the layers' image fills (every one, or
  fill `index`; GIFs and videos included), trimmed, at most 1000 characters; `""` removes it. Without
  `alt` it reads the first one's, as `{alt}`. A text's fills are the ones its characters show, as the
  Fill section lists them. A presented prototype names each image fill that shows (not hidden, not
  fully transparent, not a mask that only masks, not cut away by a clipping frame or the edge of
  the player; on a text, the fills its characters show) by its alt text for screen readers, one node
  per fill; a layer whose shown images have none is one image named by its layer name (an unnamed
  layer by its kind). A board, which isn't presented, reads its images in view on its canvas by
  their alt text only: one without any is decoration and isn't read. The Design panel
  shows it as the Alt text field under an image fill's row.
  `image.crop {ids?, index?}` (one layer) switches its top visible image fill (or fill `index`) to
  Crop, keeping the picture where it was, and returns `{id, index}`; the app also enters crop mode
  on the canvas. The crop itself is the paint's `crop` transform (`fill.set`). Crop mode's bar runs
  three more, each one undo step that keeps the picture where it is on the page:
  `image.cropRatio {ids?, index?, ratio}` (`original`, `"w:h"` such as `"16:9"`, or a number) gives
  the layer's box that aspect ratio at about its area, centred and kept on the image;
  `image.cropZoom {ids?, index?, zoom}` (1–5, 1 is the image just covering the box) scales the image
  about the middle of the box; `image.resizeToFit {ids?, index?}` sizes the layer to the image's
  whole rectangle. The ratio and Resize to fit return `{width, height}`, the size the layer took;
  like a resize they set a fixed size and let go of a size bound to a variable. They refuse a text
  layer (its box follows its text), a box its auto layout won't let it take (a minimum or maximum
  size) and a ratio too far out to draw, and then change nothing.
  `image.vectorize {ids?, colors? (1–32, default 8), detail? (0–1, default 0.5), keepOriginal?}`
  traces each layer's visible image fills, as they draw in its box, into a group of filled vector
  layers in its place, one per colour, the largest area at the bottom and each reaching under the
  ones above it; transparent areas get none, and colours of under half a percent of the pixels (the
  blend along an edge) go to the nearest one kept. `detail` traces more pixels, keeps smaller
  specks and holds outlines closer to them. The layer is replaced, or hidden under the result with
  `keepOriginal`; one undo step. Returns `{ids}` (the groups), which become the selection.
  `image.editInPhotoCraft {ids? (one layer), index?, path?}` (Edit in PhotoCraft) writes the
  layer's top image fill (or fill `index`) as its original file to `path` (default a new file in
  a `FigCraft image edits` folder only this user can reach: the temporary folder, or on Linux and the BSDs the runtime folder (`XDG_RUNTIME_DIR`) or `~/.cache`, which the write root must allow) and links the file to that fill;
  it returns `{path, image, format}`. Linking the same fill again reopens its file. The desktop app opens the file in PhotoCraft; over MCP the
  agent edits the file itself. `image.syncEdits` then puts every linked file saved since into its
  fill, one undo step, keeping the fill's mode, crop and adjustments, and returns
  `{updated: [{id, path}], errors}`. A missing file keeps its link until it is saved again; a
  removed fill unlinks its file; fills have no identity, so when another fill of the layer shows the
  image and the layer's fills changed since, no fill is guessed: the save waits until its fill can be
  told apart again (an undo that brings the fills back puts it in) or is linked again. Linking without a
  different `path` reopens the file when it is the layer's only link of that image that lost its
  fill; with several, none is guessed: the fill gets a new file and the waiting saves stay in theirs.
  A different `path` links the fill to that file instead, and the waiting save is no longer taken
  in. A file holding a save not taken in yet is never written over: such a `path` is refused. A file written by a batch that fails is not
  taken in as a save. A file that can't be decoded yet is read again at its next save. The desktop app runs it when it notices the save.
- Text props (`fontFamily`, `fontStyle`, `fontSize`, `lineHeight`, `letterSpacing`, `textDecoration`,
  `textCase`, `textFills`, `fontVariations`…) apply to the whole layer, or to chars `start`..`end`
  when given (`text.style {id, start, end, …}` does the same). Styled ranges come back as
  `styledRuns`. Variable fonts: `fontVariations` (alias `variationSettings`) sets axis values in
  user units, e.g. `{"wght": 550, "wdth": 85}` (`null` = back to what the style name implies);
  `text.setVariations {variations, replace?}` merges axis values. During text editing it targets the selected
  characters or the style run at the caret. `text.fonts {family, style?, axes: true}`
  lists a font's axes and named instances (named instances are also valid `fontStyle` values).
  `text.calculate {ids?}` replaces each text layer whose text is an expression (`12 * 4 + 3`,
  `spacing * 2` with variables read in the layer's modes, `"Total: " + 3 * 5`) with its value, one
  undo step; it returns `{calculated: [{id, text}], skipped: [{id, reason}]}` and is refused when
  none of the text is an expression.
  `text.missingFonts` lists the families the document names that aren't installed
  (`{families: [{family, layers, source, shownIn}]}`); their text draws in a fallback font, the
  families `shownIn` names in the styles the text is set in (a close stand-in such as Inter for
  SF Pro, else the default face's; usually one).
  `text.standIn {"family": "SF Pro", "use": ["Pretendard", "Inter"]}` draws a missing family in
  the first installed family of `use` (best first), ahead of the built-in stand-ins and the default
  face, for the rest of the session; it replaces what was set for that family, and auto-sizing text
  in it fits the new face in every open document (`refitted` lists the active one's layers), and
  in the states their undo and redo go back to (`{family, use, drawsWith, from, notInstalled,
  refitted}`). A stand-in is a setting of the session, not an edit: it is no undo step, and undo
  doesn't take it back (`text.clearStandIn` does). In a batch or script the text fits as soon as
  the step succeeds, so later steps (an export) see it as it draws; a batch or script that fails
  puts the stand-ins it set or cleared back with its documents. A live file you may only view
  keeps the text boxes its session has. Only what
  draws changes: the family stays in `text.missingFonts` and the Missing fonts window (`shownIn`
  names the stand-in) and the layers keep its name. It is refused when `family` is installed, when
  none of `use` is, for an empty or overlong name, or when `family` is among `use`.
  `text.standIns` lists what is set (`{standIns: [{family, use, drawsWith, from: environment|command}],
  notes}`: `drawsWith` is null when none of `use` is installed, so the built-in stand-in or the
  default face draws, and `notes` says why entries of the environment variable were ignored, and
  which of them name no installed family). The Missing fonts window follows a stand-in change.
  `text.clearStandIn {family}` or `{all: true}` drops them again (`{cleared, refitted}`).
  `FIGCRAFT_FONT_STAND_INS="SF Pro=Pretendard,Inter;Menlo=JetBrains Mono"` sets stand-ins when
  fonts are first indexed ([cli.md](cli.md) has its format); `text.clearStandIn` clears those too.
  `font.replace {"from": {"family": "Helvetica Neue"}, "to": {"family": "Inter"}}` sets every text
  layer (instance layers included), styled range and text style in `from` in the installed family
  `to`, in one undo step (`edit.undo` takes it all back); auto-sizing text then fits the new font.
  `from` and `to` also take a family name on its own. Each keeps its style name when `to` has it,
  else takes the style of `to` with the same slant and nearest weight; `to.style` sets one for all,
  and `from.style` replaces only that style. Font family variables holding `from` hold `to` instead
  (an inherited mode changes in the variable it inherits from), so bound layers follow and keep
  their bindings; a style or weight variable keeps setting the style, and those whose style `to`
  lacks are listed under `styleFromVariable`. Read-only library copies (library components' layers,
  library styles and variables) keep `from` and are listed under `kept` with the reason. It is
  refused when `to` isn't installed or lacks `to.style`, or when nothing that can change uses `from`
  (`{family, layers, styles, variables, kept?, styleFromVariable?}`).
  `text.usedFonts` lists each family and style the text is set in (a layer or text style
  bound to font family, style or weight variables in each of their modes), with what the file recorded
  about it, as the file was when it was opened (`recorded: {postscript, version, source}`), the face here (`here`,
  null when this computer lacks that style) and how they compare (`match`: `exact` when every
  field the file recorded is the same here, `otherVersion` when one differs or can't be read here, `installed` when the file recorded nothing to compare, or `missing`). Saving
  writes a new record to the file for every font the text uses (the open document keeps the one
  it was opened with); a font this computer lacks keeps what the file had (#1025). `complete` is
  false when a layer or text style's font variables have more than 4,096 mode combinations: only
  that many are tried, so the list may be short; saving then keeps the file's other records and
  its result carries a `warnings` entry saying the font record may be incomplete. On the desktop,
  `font.download {family}` installs a family whose `source` isn't null (Google Fonts, Noto) from
  the font store, in the background: pinned, checksum-verified files into the Craft apps' shared
  font folder. It works only while the user has allowed downloading fonts, which only the user can
  do, in the app's Missing fonts window; otherwise it is refused. Call it again for its progress
  (`{state: downloading, done, total}`); once installed, the call fits the open document's text to
  the font (`{state: installed, refitted}`). `font.downloads` lists the downloads and whether
  downloading is allowed (`{allowed, downloads: [{family, state, error?}]}`), and
  `text.fonts {downloadable: true, query?}` the font store's families that aren't installed, with
  `query` in their name (the font menu's search lists them too). Fonts are indexed once
  per process: after installing one, `text.rescanFonts` picks it up (`{added: [families]}`), and
  `text.loadFont {path | data (base64)}` adds a font file without installing it (`{families}`).
  Text boxes keep the size they were measured at: both refit the open document's auto-sizing text
  in the new families (`refitted: [ids]`), and `text.refit {ids?}` does it for any text, e.g. a
  file saved while its fonts were missing.
  OpenType features: `features {"liga": false, "tnum": true}`.
  Decorations: `textDecorationStyle` (`solid`, `dotted`, `wavy`), `textDecorationThickness` and
  `textDecorationOffset` (`auto`, px, or `"10%"` of the font size; the offset runs from the baseline
  down to an underline's top edge), `textDecorationSkipInk` (underlines break around descenders) and
  `textDecorationColor` (a colour, or `auto` for the text's) are character props too.
  `textPosition` (`none`, `superscript`, `subscript`) is one as well, so `text.style` with
  `start`/`end` raises or lowers only those chars; it wins over the layer's `sups` / `subs`
  features, which move onto the chars the first time a position is set.
- **Icon libraries** (desktop): `icons.libraries` lists the openly licensed icon sets FigCraft
  can download (Phosphor Icons, Bootstrap Icons, Hugeicons Free and Tabler Icons under MIT,
  plus Lucide under ISC and MIT), whether each is downloaded, and
  whether downloading them is allowed (`{allowed, libraries: [{id, name, licence, variants,
  installed, state?}]}`). `icons.download {library}` downloads one in the background: a pinned npm
  archive, checked against its size and sha256, unpacked into FigCraft's icons folder. Like
  `font.download`, it works only after the user allowed it with Download in the Icons tab, which
  no command can do. Call it again or call `icons.libraries` for progress. `icons.search {query?,
  library?, variant?, limit?}` finds icons by name (`{icons: [{library, variant, name}], total}`),
  and `icons.insert {library, name, variant?, size?, color?, x?, y?}` places one as a frame of
  vector layers centred on the point (default: the middle of the view), `size` px wide (default
  24) and drawn in `color` (default black), and selects it (`{id}`). Variants: Phosphor
  `regular`, `thin`, `light`, `bold`, `fill`, `duotone`; Bootstrap `regular`, `fill`; Hugeicons Free
  `regular` (Stroke Rounded). Tabler (`tabler`) offers `regular` for outlines and `fill` for filled icons.
  Lucide (`lucide`) has `regular`. For example, after `icons.download {"library":"hugeicons"}` finishes,
  `icons.search {"library":"hugeicons","query":"home"}` lists matching names and
  `icons.insert {"library":"hugeicons","name":"home-01"}` places one. FigCraft reads the SVG
  shapes from the free package without running its code and stores its MIT licence beside the icons.
  `icons.sketch {strokes, query?, library?, variant?, limit?}` finds icons by drawing: `strokes` is
  a list of strokes, each a list of points `[x, y]` or `{x, y}` (any units, y down, at most 20000
  points), and the answer is the icons ranked by how like the drawing their shape is
  (`{icons: [{library, variant, name, score}], total}`, `score` from 0 to 1, default limit 50).
  Where and how big the drawing is doesn't matter; it is compared on a 32 × 32 grid with each
  icon's outline, so a drawn outline also finds a filled icon. It matches shape only: a rotated or
  mirrored drawing doesn't find the upright icon, and stroke order and direction are ignored. An
  empty drawing or a single dot is refused. The first sketch search of a library's variant renders
  each of its icons once (a second or so); later ones reuse that.
- **Wrap style** (`auto`, `balance`, `pretty`) works at three levels: `wrapStyle` on `node.set`
  sets the layer (every paragraph); with `start`/`end` it sets the paragraphs those chars touch,
  and a paragraph's own style beats the layer's. `text.wrapStyle` sets the selected paragraphs while
  text is edited. `get_node` reports one `wrapStyle`, or `lineWrapStyles` per paragraph when they
  differ.
- **Lists** are per paragraph: `listStyle` (`none`, `bulleted`, `numbered`) and `indentation` (the
  nesting level, 0–8) apply to the paragraphs chars `start`..`end` touch (all of them without a
  range); `get_node` reports one `listStyle` for the layer, or `lineTypes` and `lineIndentations`
  per paragraph, plus `listStartOffsets` when a numbered list starts past 1 (from a `.fig` file;
  1 shows "2."). `text.bulletList`, `text.numberList` and `text.listStyle` act on the selected
  paragraphs while text is edited. Layer props: `listSpacing` (px between list items, in place of
  `paragraphSpacing`), `hangingList` (markers outside the box) and `hangingPunctuation`. While
  editing, `key` Tab / Shift+Tab nest an item or move it out, Enter on an empty item and Backspace
  at an item's start step out of the list, and typing `- `, `* ` or `1. ` at a paragraph's start
  starts one.
- **Text styles** link chars, not just layers: `style.apply {style, ids?, start?, end?}` with a text
  style links chars `start`..`end`. Without an explicit range, it uses the selected characters
  or the style run at the caret in mixed text. Outside text editing it applies to whole layers.
  `style.detach {which: "text", start?, end?}` unlinks the same characters and keeps their values. A layer's `styles.text` is
  the style all its chars share (none when they differ); `get_node` lists the linked chars as
  `textStyleRanges` (`[start, end, style id]`). Editing linked chars keeps them linked: what they set
  unlike their style is a local change (`textStyleChanges` on `get_node`: field names such as
  `fontStyle`, `decoration`), a `style.update` moves the rest, and `style.apply` again resets them.
  A text style also carries paragraph spacing and indent, the list style, the wrap style and the
  OpenType features (`paragraph` beside `style` in `style.list`; a `value` takes `wrapStyle`):
  applying it sets them (on a range, the list and wrap style go to the paragraphs touched; the rest
  is the layer's), `style.update` moves them too, and a `.fig` file keeps them with the style
  (not the wrap style yet).
  Changing what a text style sets (font, size, line height, letter spacing, decoration, case, axis
  values; at the paragraph level the spacing, indent, list and features) on linked chars unlinks
  them; `style.update` moves every linked char. `style.create {type: "text", name}` takes the
  selected characters or the caret's style run while editing. A `value` may use the `node.set` spellings (`{"fontSize": 32,
  "lineHeight": "120%", "letterSpacing": "2%", "paragraphSpacing": 12, "listStyle": "bulleted",
  "features": {"liga": false}}`).
- **Styles stay true to their layers**: editing a styled fill, stroke, effect or layout grid list
  (`node.set`, `fill.set`, `fill.add`, a bound variable…) unlinks that style (`styles.fill` etc. go
  `null`), so a later `style.update` doesn't overwrite the edit; `style.apply` replaces variables
  bound to what the style sets; a text style goes on text layers only. In one call, a style link
  (`fillStyle`, `textStyle`…) wins over values it sets; set a deviation in a later call, which
  unlinks it. Names are trimmed per `/` folder part. A `fill` or `stroke` can also bind a variable:
  `node.create {type: "rectangle", props: {fill: {"$var": "Theme/surface"}}}` creates and binds in
  one undo step, and `node.set` takes the same wrapper. `$var` takes an exact variable id first,
  else an unambiguous exact name or `Collection/name` (names can contain `/`); unknown or ambiguous
  names are errors. The wrapper is applied after literal values and style links, and clears that
  paint's style link even when the colour is unchanged. Only `fill` and `stroke` take variables in
  props; use `variable.bind` for other fields. `style.move {styles, before?, folder?}`
  reorders (and with `folder`, renames into it), `style.duplicate {style}` adds "<name> copy" right
  below, `style.renameFolder {folder, name, type?}` (with `type`, only styles of that type).
- **Animation styles** save a Motion clip's kind, duration, delay and easing (springs with their
  mass) under a name: `style.create {type: "animation", name, from, clip?}` makes one from a
  layer's clip (its first without `clip`) and links that clip, or takes a `value` such as
  `{"kind": "Scale", "duration_ms": 400, "delay_ms": 0, "easing": "EaseOut"}`.
  `style.apply {style, ids?, clip?}` puts it on that clip or on every clip of the layers,
  `motion.clip {style}` starts a clip from it, and `motion.clipUpdate {node, id, style}` links an
  existing clip (`style: null` unlinks and keeps the values). A clip that changes kind this way
  starts from the new kind's own direction and amount. Linked clips (`style` on the clip) follow
  `style.update`; editing a linked clip's kind, timing or easing unlinks it, and
  `style.detach {which: "animation", clip?}` unlinks without changing it. Libraries publish
  animation styles like other styles: `library.applyStyle {library, style, ids?, clip?}` copies
  one in, and accepting the library's updates moves the clips using it. A `.fig` file has no
  animation styles: saving to one leaves them out and says so. In the app, the clip window's
  Style menu lists this file's and the enabled libraries' animation styles, each playing on a
  small sample, and picks one through the same commands.
- **Animation export**: `run_command` `motion.export {page?, node?, format?, path?, scale?, fps?, loop?}`
  writes a page's Motion timeline as an animated GIF (`format` is `gif`, the default; `css` is
  below): the page's first visible top-level frame (not one in a hidden section) that holds
  animation that plays (tracks and clips switched off, and animation on hidden layers, don't
  count), or `node` (a page whose animation is in no such frame asks for `node`),
  rendered like a PNG export (fills hidden from exports left out) at every 1/fps up to the
  duration, looping forever when `loop` is true and playing once when it is false (without it, as
  the timeline does; the timeline's own setting stays as it is, and a `loop` that isn't true or
  false is refused). It returns `path`
  and `bytes` (or base64 `data` without `path`), `frames`, `fps`, `width`, `height` and
  `warnings`. GIF times frames in hundredths of a second: each frame starts where its time rounds
  to and the last lasts until the timeline ends, so the GIF lasts as long as the timeline. GIF
  frames last at least 1/50 s, so a timeline faster than 50 fps (such as the default 60 fps) is
  refused unless `fps` (1 to 50) picks the GIF's rate; a rate that isn't a multiple of the
  timeline's (lower, or 30 for 24) leaves frames of the timeline between the GIF's out, named in
  `warnings`, and an `fps` that isn't a number is refused. A last frame too short for GIF to play
  joins the one before it, and when it is a frame of the timeline `warnings` says so too. GIF pixels are opaque or clear: semi-transparent
  ones (soft edges, a layer fading over nothing) lose their transparency, named in `warnings`. A
  page without animation, more than 1000 GIF frames, more than 256 megapixels over all frames, or
  more than 16,384 px per side is refused with the reason. In the window, an agent's GIF export,
  like a video's, is drawn on a worker, so the window stays responsive. File ▸ Export animation as
  GIF… and the timeline's Export button ask whether the GIF plays once or loops (at first as the
  timeline does), which frame when more than one visible frame is animated, and for the lower rate when the timeline is faster than 50 fps, then where to save;
  they draw the GIF on a worker too, and in the browser make it a frame at a time before
  downloading it, so the editor keeps answering.
- **Motion as CSS**: `motion.export {format: "css", page?, node?, path?}` writes the page's
  timeline (or one layer's) as one `@keyframes` rule and one class rule per animated layer, named
  as the layer's class in the HTML code of its page (`inspect.code {language: "html"}` on the
  page), so it lines up with that code's rules and stays unique even where layers in one frame or
  in several share a name. The class rule plays it
  for the timeline's duration, `infinite` times when the timeline loops, with
  `animation-fill-mode: both`. Position, scale and rotation become `transform`; opacity, width,
  height, corner radius (`border-radius`), the first solid fill (`background-color`, `color` on
  text), font size, line height, letter spacing, the first drop shadow (`box-shadow`) and the layer
  blur (`filter: blur()`) keep their CSS names. A stop sits at every keyframe and at both ends of
  every clip cycle, plus one just before a repeating clip starts a cycle over, so each cycle plays
  to its end; a segment eases by `cubic-bezier()`, a spring by `linear()`, a hold by `steps()`,
  and a segment whose properties ease differently is sampled into linear stops. Gradient and
  stroke tracks are left out, each named in `warnings`; when nothing else is animated, `layers` is
  0 and nothing is written. Without `path` the CSS comes back as `text`.
- **Motion as WebM video**: `motion.export {format: "webm", page?, node?, scale? | size?,
  contentsOnly?, includeBoundingBox?, fps?, quality?, path?}` (or the `export` tool with `format: "webm"` or a
  `path` ending in `.webm`, or Motion timeline as WebM video in File ▸ Export…) draws the same
  frames as the MP4 (see Motion as video below), refused for the same reasons, and writes them as
  a VP9 video in a WebM file, BT.709, each frame lasting 1/fps and the last ending with the
  timeline (cut short when the timeline ends between frames), so the file lasts as long as the
  timeline. The page's audio tracks are mixed in as the MP4's are, as Opus (48 kHz stereo); a
  track left out is named in `warnings`. Picture and sound end together.
  A frame is drawn as a PNG export with `contentsOnly` and `includeBoundingBox` draws it, at
  `scale` (default 1), or at `size` (`2x`, `512w`, `512h`, taken over `scale` as `file.export`
  takes it, the width or height being the whole video's). Returns
  `{format, frames, fps, width, height, warnings}` (the size encoded: an odd side is one pixel
  larger than the render, its edge repeated), with `path` and `bytes`, or the file as base64
  `data` without `path`. As the MP4 does, in the desktop window it runs on a background thread
  (the dialog's export, after asking for frame rate and quality, with its toast counting the frames drawn,
  then what was left out).
- **Motion as JSON**: `motion.export {format: "json", page?, node?, path?}` writes the page's
  timeline (or one layer's) as a JSON file for developers to rebuild the animation in code. In the
  app, File ▸ Export… lists it as Motion timeline as JSON when the page has an animation. It
  returns `{format: "json", layers}` with the file as `text`, or `path` and `bytes` when written.
  A page (or `node`) with no keyframe track or clip is refused,
  saying so. The file, version 1:

  ```json
  {
    "format": "figcraft.motion",
    "version": 1,
    "page": {"id": 1, "name": "Page 1"},
    "timeline": {"duration_ms": 3000, "fps": 60, "loop": false},
    "layers": [{
      "id": 2, "name": "Card",
      "tracks": [{
        "property": "Opacity", "visible": true,
        "keyframes": [
          {"time_ms": 0, "value": 0, "easing": {"type": "bezier", "name": "Ease out", "points": [0, 0, 0.58, 1]}},
          {"time_ms": 400, "value": 1}
        ]
      }],
      "clips": [{
        "id": 0, "kind": "Position", "mode": "in", "from": {"x": 0, "y": 100}, "to": {"x": 0, "y": 0},
        "delay_ms": 100, "duration_ms": 500, "repeat": 1, "yoyo": false, "visible": true,
        "easing": {"type": "spring", "name": "Bouncy", "mass": 1, "stiffness": 572.99585, "damping": 14.3624, "elasticity": 0.7}
      }]
    }]
  }
  ```

  - `version` goes up only when a reader of an older version would misread the file; new keys
    may appear without it. Layers come in layer order (parents before children), with
    all their tracks and clips. Each track and clip has `visible`: a hidden one (its eye turned
    off in the timeline) is kept with `false` and plays nothing.
  - `property` is the timeline row's name, as the `motion.*` commands take it (`Position`,
    `Corner radius`, `Stop 1 color`…). `Line height` and `Letter spacing` tracks add `unit`
    (`px` or `%`).
  - `value` is a number, `{x, y}` (position and size in px, scale as a factor, gradient handles in
    the layer's unit box) or a colour `{r, g, b, a}` with components from 0 to 1. Rotation is in
    degrees, counter-clockwise positive; opacity runs from 0 to 1.
  - A keyframe's `easing` shapes the segment from it to the next keyframe, so the last keyframe
    has none. `type` is `bezier` (`points` are the CSS `cubic-bezier()` control points
    `[x1, y1, x2, y2]`; linear is `[0, 0, 1, 1]`), `spring` or `hold` (the value jumps at the next
    keyframe). `name` is the preset's name, or Custom bezier or Custom spring.
  - A spring's `mass`, `stiffness` and `damping` take the segment's length as the unit of time:
    the value follows the spring's step response from 0 to 1 over the segment, settled to 0.1% at
    its end (and nudged onto the next value there). For a segment of `d` seconds, a simulation
    in seconds takes the same mass, `stiffness / d²` and `damping / d`. `elasticity` is the
    single setting they come from.
  - A clip plays from `from` to `to` over `duration_ms`, starting `delay_ms` into the timeline,
    `repeat` times (a number, or `"infinite"` until the timeline ends); with `yoyo`, every
    second cycle plays backwards. Its easing applies to each cycle, with a spring's time unit the
    cycle. A clip changes the layer as it is, or as its tracks animate it: Position adds `{x, y}`
    in px, Scale and Size multiply (a factor per axis), Rotation adds degrees and Opacity
    multiplies the opacity (`from` and `to` are numbers for those two). `mode` (`in`, `out`,
    `custom`) says how the clip was set up: in ends at the layer as it is, out starts there.
- **Motion as video**: `motion.export {format: "mp4", page?, node?, path?, scale?, fps?, quality?, contentsOnly?, includeBoundingBox?, nodeBox?}` renders the
  page's timeline as an H.264 MP4: one frame every 1/fps for its duration (a looping timeline
  plays once), every track and clip evaluated at that frame's time. `fps` (a whole number from 1
  to 240) picks the video's frame rate, else it is the timeline's; the document's timeline keeps
  its own, so a 2-second timeline at 30 fps exported at 15 fps is 30 frames over the same 2
  seconds.
  `quality` (MP4 and WebM) is a whole number from 1 to 100, default 80: a lower one compresses
  more, for a smaller file with the same size, length and frames; anything else is refused.
  Each frame is drawn as a PNG export at `scale` (default 1, up to 64) draws the page's top-level
  layers, or `node`, in sRGB over white (a video has no transparency), over one area that holds
  every frame, so a layer that moves stays in the picture (with `includeBoundingBox`, the area its
  own box covers over the timeline). With `nodeBox` (and `node` a layer, not a page; in a WebM
  too) the area is instead `node`'s own box as designed, upright at its width and height however
  it is turned on the canvas, and held still: every frame is drawn in that layer's design space,
  so the timeline moves, turns and scales it there, and what goes past the box, the layer itself
  included, is cut off. The
  page's audio tracks (`motion.audio`)
  are mixed into the video as AAC (48 kHz stereo) the way the preview plays them: each track's kept
  part (`trimIn` to `trimOut`) from its `start`, at its `volume`, over the timeline's duration and
  cut at its end. Each file is decoded as the timeline reaches its track, so any number of tracks
  of any length fit. A track whose file is missing or can't be read is left out, one whose file
  stops being readable partway, or ends before its trim does, stops there, and one whose trim starts past its file's end is
  silent; each is named in `warnings`. A page without audio has no sound track. It
  answers `{format, frames, fps, duration (ms), width, height}` (and `warnings` when a track was
  left out or cut) with `path` and `bytes`, or base64 `data` without `path`. Refused with the reason, before anything is drawn: when `fps` isn't a whole number from 1 to 240, when nothing there is
  animated, past 3600 frames, past 2 billion pixels over all frames, with a side past 8192 pixels,
  and in the browser version, which has no video encoder. In the desktop window the export runs
  on a background thread, so the window stays responsive and the call answers when the file is
  done. File ▸ Export animation as MP4… first asks for frame rate (initially the timeline's) and quality (initially 80),
  then exports the current page the same way on a background thread, its toast counting the frames drawn, and `figcraft-cli export --format mp4` does too (`docs/cli.md`).
  With one animated top-level frame selected, File ▸ Export… also offers Selected frame as MP4
  video and Selected frame as WebM video, which ask for frame rate and quality the same way: that frame alone
  (`node`) at its designed size (`nodeBox`), at 1×, saved under the frame's name (characters a
  file name can't hold, such as `/`, become `_`). Both video codecs need even sides, so an odd
  width or height is encoded one pixel larger, its edge repeated: a 321 × 180 frame gives a
  322 × 180 video.
- **Variables**: `variable.bind` refuses a variable of a type the field doesn't take (a colour on
  `width`); scopes only filter pickers. `variable.delete` / `variable.deleteCollection` unbind the
  layers using them (they keep their last value) and give aliases to them their values. An
  explicit edit that changes a bound field's value (`node.set`, `transform.resize`,
  `object.opacityKeys`, `text.style`, `text.set`, the text size, weight and
  tracking shortcuts, a canvas drag) detaches that field's variable; fields the edit
  left as they were stay bound.
  `variable.addMode {from}` duplicates a mode, `variable.moveMode {collection, mode, to}` reorders
  (index 0 is the default mode, which layers on Auto follow). `variable.move {variables, before?}`
  reorders variables within their collection (the order the Variables window and the pickers list),
  `variable.sort {collection, group?, descending?}` sorts them by name, numbers by value (50 before
  100), `variable.sortCollections {descending?}` sorts the file's collections the same way (their
  variables keep their order, and copies of library collections their places), and
  `variable.moveCollection {collection, before?}` puts one of them before another (by default last; copies of library collections keep their places). `variable.update {codeSyntax: {WEB?,
  iOS?, ANDROID?}}` sets code names (`""` clears); generated CSS uses the Web one, SwiftUI the iOS one and
  Compose the Android one (a variable without one keeps its value there).
- **Live previews**: `text.preview {command, params}` shows what `style.apply`,
  `library.applyStyle`, `selection.applyColorStyle`, `variable.bind`, `library.bindVariable`,
  `selection.bindColorVariable`, `text.setVariations` or `text.style` (among others) would do on the canvas without an undo
  step (in place of an earlier preview); `text.endPreview` puts the document back. Any other command
  ends the preview first, so running the command for real commits it as one undo step.
- Every mutation is one undo step (`batch` makes several one step). A failing command leaves the
  document as it was.
- The `undo` and `redo` tools work on the file's whole history, on whichever page a step was
  made; in a file of your own they show that page, in a live session the page shown stays
  (unless it is gone or became a divider). The commands `edit.undo` / `edit.redo`, which Cmd/Ctrl+Z and the Edit
  menu run, work on the page shown by default and stay on it. They take back the newest step
  that changed layers on that page, on its own when steps on other pages came after it (those
  stay). A layer moved to another page counts on both pages, and a page's motion timeline
  (`motion.timeline`) belongs to that page. What a step changes in the file besides its layers
  (an image placed on a page) is part of that page's step; a step whose pages are gone (a page deleted from the pages list, the
  opening page too) belongs to the page shown when it was made, or, when that was the page
  deleted, to the page shown right after it; a step that only changed the
  file (a style, a variable, a setting, the page it opens on) belongs to every page. A step that changed styles, variables or settings goes back
  only after the later steps and comes back before the earlier ones, in a live session too, and a main component goes back only after
  the later steps that made or changed its instances. With nothing to take back they return
  `{undone: false, elsewhere: {id, name, after}}` (`redone` for redo): the page the file's next
  step is on, or with `after: true` the page of a later step that has to be undone (or redone)
  first. Every image a layer uses stays in the file, whichever steps are undone or redone in
  which order. In a live session the same goes
  for your own steps, and the page shown never becomes a divider.
  `scope: "file"` gives them the file's history, as the `undo` and `redo` tools have it.
- Programmatic calls never open dialogs.
- Verify your work: `inspect_document` / `get_node` for numbers, `screenshot` for pixels.

To find layers without changing the selection, use `run_command` with `node.find`, for example
`{"command": "node.find", "params": {"root": 12, "type": "TEXT", "text": "hello", "limit": 20}}`.
It searches strict descendants of `root`, or the current page without one, in stored child order
(depth-first, parent before children), including hidden and locked layers and instance children.
`name`, `text` (text layers only) and `component` (instances by their main component's name) are
case-insensitive literal substrings; `type` is a canonical layer type, case-insensitive. All
filters must match. The result is `{"ids": [...], "total": N}`: at most `limit` ids (default 100,
0 to 10000), with every match counted in `total`; `limit: 0` counts only. Without a root the
result also has `page: {id, name, otherPages}`: the page searched and how many pages were not, so a
layer elsewhere isn't taken for missing. A root on another page works without switching pages. Unknown roots or types and invalid limits are errors. In a batch,
a later step can use `{"$step": 0, "field": "ids/0"}` to target the first match.

## Tools

| Tool | What it does |
|---|---|
| `list_commands {filter?, brief?}` | Every command: id, label, menu, shortcut, undoable, params doc. `brief: true` leaves the params docs out (a fraction of the size, for scanning all commands) and matches `filter` against the id, label and menu only; one command's params come from `figcraft://command/{id}` (#2534). |
| `run_command {command, params}` | Run any command (e.g. `align.left`, `layout.add`, `component.create`, `instance.place` (drop an instance at a page point into the frame or auto layout slot under it), `component.exposeInstance` / `instance.exposed` (nested instance properties on instances), `component.makeSlot` / `instance.slotInsert` / `instance.resetSlot` / `instance.clearSlot` (slots, below), `inspect.code` (CSS, HTML + CSS for a whole frame, React, Leptos, Vue, SwiftUI, Jetpack Compose, Android layout XML (`android`), ArkUI or Flutter for a layer; components take their properties as parameters and instances are calls, see Developer Mode below), `inspect.properties` (layout, auto layout, typography, fills, strokes and effects with their style and variable names; `colorFormat`: hex, rgb, css, hsl or hsb), `inspect.assets` (layers under the selection with export settings, icons and images, each with its `kind`), `inspect.code` takes `unit: rem` and `rootFontSize` for CSS, HTML, React, Leptos and Vue, `style.create`, `variable.bind`, `variable.update` (rename, describe, scope), `variable.set` with `{alias}` or a colour calculation (`{alpha}`, `{mix}`), `variable.renameMode` / `variable.removeMode`, `variable.deleteCollection`, `proto.interaction.add`, `codeConnect.set` (components linked to real code, see Developer Mode below)). |
| `batch {commands: [{command, params}], label?}` | Several commands as one undo step (`command.batch`), which keeps one copy of the document however many steps there are (an `edit.undo` step undoes the batch's edits so far together); all-or-nothing for open documents and their document state. Failed inner commands are removed from the journal; preferences, clipboard, tool state and UI requests are not rolled back. A step can use what an earlier step returned: name it with `"as": "card"` and `{"$ref": "card"}` anywhere in a later step's params becomes the `id` in its result (`{"$step": n}` does the same by zero-based position); `"field"` takes another key or a slash path such as `ids/0` (see Step references below). |
| `create_node {type, x, y, width, height, parent, index, name, text, path, props, fields?, outline?}` | Create a frame, rectangle, ellipse, polygon, star, line, arrow, text, vector, section, component or slice; returns `{id, node}`. `warnings` reports a fontFamily that isn't installed (with where to get it) or a fontStyle that draws in another face. `fields` / `outline` shrink `node` as they do for `get_node`; a bad option is an error and creates nothing. |
| `mermaid_to_board {source, x?, y?}` | A Mermaid flowchart as editable board objects on the open board: shapes with text joined by connectors that follow them, laid out along the diagram's direction, in one undo step (`board.mermaid`, below under Boards). Returns `{direction, ids, nodes, connectors}`; what a board can't draw is refused with the reason. |
| `set_properties {ids, props, fields?, outline?}` | `node.set` on layers (geometry, fills, strokes, effects, corner radius, auto layout, sizing, constraints, masks (`isMask`, `maskType: alpha\|vector\|luminance`, `showMask`: the mask also draws as a layer under what it masks), a group's repeat (`repeat: {kind: radial\|horizontal\|vertical, count, offset}` or `null`: its layers drawn `count` times around a circle `offset` below its centre or in a row or column `offset` apart; repeats inside repeats draw at most 10,000 copies together, and an edit that would take one past that (a new repeat, a move into a repeated group, a main component edit its instances would multiply) is refused, while one a file brings in stays as it is through edits, Undo and Redo; a group inside an instance takes its repeat from the main component; `get_node` shows `repeat.drawn: false` when the copy cap keeps a repeat from drawing (repeats around it already multiply past 10,000), and `true` otherwise, a repeat reopened from a file included; `run_command` `object.applyRepeat` makes the copies real layers, the copies of several layers each in a group of their own, outer repeats before the ones in them (refused when holding the copies would change the box of a group a pattern tiles, auto layout included), and `object.ungroup`, `vector.flatten`, `component.create` (and its multiple and set forms) on the group itself, and `bool.subtractEach` / `bool.intersectEach` on layers in it refuse a repeated group until then; SVG and PDF export write the copies of the layers they export as those layers), handoff status (`devStatus: none\|readyForDev\|completed`; marking again clears "Changed"), a section's `sectionContentsHidden`, text…); returns the updated layers (up to 20) and `warnings` (a fontFamily that isn't installed, with where to get it; a fontStyle that draws in another face), which `fields` / `outline` shrink as they do for `get_node`; a bad option is an error and sets nothing. |
| `create_node {type, x, y, width, height, parent, index, name, text, path, props, children}` | Create a frame, rectangle, ellipse, polygon, star, line, arrow, text, vector, section, component or slice; returns `{id, node}`. `warnings` reports a fontFamily that isn't installed (with where to get it) or a fontStyle that draws in another face. `children` makes the layers inside it in the same call and undo step: each takes the same keys but `parent`, its own `children` included, and the result's `children` mirrors the tree (`[{id, children?}, …]`), so a batch step names any of them with a `field` path such as `children/1/id`. A refused child is named by its place (`children[1].children[0]: …`) and nothing is made (#2185). |
| `set_properties {ids, props}` | `node.set` on layers (geometry, fills, strokes, effects, corner radius, auto layout, sizing, constraints, masks (`isMask`, `maskType: alpha\|vector\|luminance`, `showMask`: the mask also draws as a layer under what it masks), a group's repeat (`repeat: {kind: radial\|horizontal\|vertical, count, offset}` or `null`: its layers drawn `count` times around a circle `offset` below its centre or in a row or column `offset` apart; repeats inside repeats draw at most 10,000 copies together, and an edit that would take one past that (a new repeat, a move into a repeated group, a main component edit its instances would multiply) is refused, while one a file brings in stays as it is through edits, Undo and Redo; a group inside an instance takes its repeat from the main component; `get_node` shows `repeat.drawn: false` when the copy cap keeps a repeat from drawing (repeats around it already multiply past 10,000), and `true` otherwise, a repeat reopened from a file included; `run_command` `object.applyRepeat` makes the copies real layers, the copies of several layers each in a group of their own, outer repeats before the ones in them (refused when holding the copies would change the box of a group a pattern tiles, auto layout included), and `object.ungroup`, `vector.flatten`, `component.create` (and its multiple and set forms) on the group itself, and `bool.subtractEach` / `bool.intersectEach` on layers in it refuse a repeated group until then; SVG and PDF export write the copies of the layers they export as those layers), handoff status (`devStatus: none\|readyForDev\|completed`; marking again clears "Changed"), a section's `sectionContentsHidden`, text…); returns the updated layers. |
| `inspect_document {depth, allPages, fields?, outline?}` | The document as JSON (its `id`, layer tree, styles, selection, history); `fields` selects layer properties, `outline: true` gives a compact tree (below). The tools that act on a document also take `document` (see Naming the document below). |
| `get_node {id, depth, fields?, outline?}` | One layer as JSON; takes the same `fields` and `outline` options; `pluginData` (`{key: value}`, values as strings) when the layer or page has layer data written with `set_properties {props: {pluginData}}`. |
| `design_documents {id?}` | The file's design-language documents: every Markdown document layer on every page, nested ones included, as `{documents: [{id, name, page, markdown}]}` with each source whole, however deeply nested; the guideline documents of enabled libraries follow as `{library, name, markdown}`; `id` reads one of the file's as `{documents: [{id, name, markdown}]}` (an error when it is no document). See [Markdown documents](#markdown-documents). |
| `design_context {ids?, scope?, depth?, maxNodes?, maxBytes?}` | Everything needed to build a design in one read: see [Design context](#design-context). |
| `export_assets {ids?, dir?, dryRun?, fallback?}` | Write the selection's images and vectors into `dir` as files named by their content: see [Asset handoff](#asset-handoff). |
| `compare_design {image, id?, density?, tolerance?}` | Compare a capture of the built page with a frame, on this computer: see [Visual verification](#visual-verification). |
| `component_mappings {ids?, unmapped?, root?}` | Which code component each design component is: `import`, `name`, `source` (and `sourceFound` under `root`, default the server's folder), a ready `snippet`, `properties` with variants, and `values` that need translating. |
| `sync_mappings {direction, path?}` | Apply a code repository's `figcraft.connect.json` to the open design (`import`) or write the design's mappings to it (`export`); `path` defaults to that file in the server's folder. |
| `select {ids}` | Replace the selection (`[]` deselects). |
| `export {ids, format, scale \| size, path?, bleed?, cropMarks?, bleedMarks?, cmyk?, pdfQuality?, contentsOnly?, includeBoundingBox?, svgOutlineText?, svgIdAttribute?, svgSimplifyStroke?, vdCompat?, colorProfile?, quality?}` | png, jpg, svg, webp, pdf, xml (an Android Vector Drawable: `svgIdAttribute` writes `android:name`, `vdCompat` is `bestEffort` (default: approximated with a warning), `exact` (left out with a warning) or `ignore` (no warnings: overlapping layer opacity dropped, even-odd fills kept as `fillType="evenOdd"`, diamond gradients left out), and the result lists `warnings` for what was changed or left out), or `fig`: the whole file as `.fig`, experimental (see Exporting `.fig` files below), or `webm`: the page's Motion timeline as a video (`motion.export`, see Motion as WebM video; one layer in `ids`, else the whole current page); `size` is `2x`, `512w` or `512h`; `quality` is the JPG quality, 1 to 100 (default 90), and the WebM's (default 80). The image covers what the layers paint (shadows towards their offset, strokes, unclipped children, a mask group's mask; hidden layers take no room; a slice is its area with everything under it, or only the frame or group it sits in while `contentsOnly` is on); `contentsOnly: false` also draws every other layer showing in that area, `includeBoundingBox` exports the layers' own boxes; SVG: `svgOutlineText: false` keeps `<text>`, `svgIdAttribute` writes unique ids from layer names, `svgSimplifyStroke: false` writes every stroke as an outline; png, jpg and webp: `colorProfile` is `sameAsFile` (default: the document's profile), `srgb` or `displayP3`, the pixels converted (out-of-gamut colors clip) and the file tagged for it (PNG: `sRGB` chunk, or ICC and `cICP` for Display P3; JPG: ICC profile; WebP: ICC profile for Display P3, none for sRGB) (SVG, XML and RGB PDF output are always sRGB; PDF with `cmyk` is DeviceCMYK). The same options go in export settings (`export.add` / `export.update`). PDF: frames one page each (sized in points), anything else together on one page; print options: `bleed` (points or a length like `"3mm"`, `"0.125in"`), crop and bleed marks, CMYK colour and `outputIntent` (see Exports below), also taken by `file.export`, `file.exportLayers`, `file.exportFramesPdf` and stored per export setting by `export.add` / `export.update`; `pdfQuality` is `low`, `medium` (default) or `high`: how much the PDF's images are compressed (opaque RGB images as JPEG, at full size or else with fewer pixels, only when that makes the file smaller; CMYK and transparent ones with fewer pixels, drawn at the same size; `high` keeps them as they are), with page size the same, and text and vectors too, except those a layer effect (such as a blur) draws into one image with a picture, compressed with it, also taken by `file.export` and stored per export setting (`file.exportFramesPdf` always keeps images as they are); `run_command` `file.exportFramesPdf {page?, path?}` writes every top-level frame of a page. Without `path`, images come back as MCP image content, SVG as text, XML as text followed by `{format, bytes, warnings}`. Layers' own export settings: `run_command` with `export.add` / `export.update {index, size?, suffix?, format?}` / `export.remove` and `file.exportLayers {ids?, dir?, assets?}` (every layer once per setting, named `<layer><suffix>.<format>`, a slash in a layer name making a folder; `assets: true` exports the Inspect tab's assets instead: icons as SVG, images as PNG; `layout: "flutter" | "ios" | "android"` exports the layers as PNGs in that app project's folders instead: `2.0x/` and `3.0x/` folders, an `.imageset` with `@2x`, `@3x` and `Contents.json`, or `drawable-mdpi` … `drawable-xxxhdpi`, names in lower snake case). |
| `screenshot {ids?, scale?, maxSize?, window?}` | PNG of the page (with background) or of layers, scaled to fit `maxSize` (default 1600). `window: true` captures the app window in front when attached, a window id (see Windows below) that window. |
| `open_file {path, variables?, reload?}` / `save_file {path?}` | Open `.figcraft`, `.json` (FigCraft JSON or REST API file JSON with its variables, see below), `.fig` or FigJam `.jam` (best effort, see below), `.sketch` (Sketch 48 and newer, best effort), `.xd` (Adobe XD, best effort, with `warnings`), `.svg` (see Importing SVG below) or an image; save as `.figcraft`. `open_file` returns `opened` (for a file opened anew, a `summary` of `name`, `pages`, `layers` and `images`, and `warnings` or `repairs`; a file that was already open gives its `index`, with `stale: true` when the file changed on disk since that tab read or saved it; `reload: true` reads it again into the tab, refused while the tab has unsaved changes) and the document's `document` outline. `save_file` refuses to write over the open file when it changed on disk since the tab read or saved it (another session or app wrote to it), with or without `path`: a `path` naming the open file, or another spelling of it, gets the same check as a save without one. Through `run_command`, `file.revert` loads those changes (dropping the tab's unsaved edits) and `file.save {overwrite: true}` replaces them. |
| `undo` / `redo` | Step through history. |
| `pointer {kind, x, y, to?, steps?, tool?, shift, alt, cmd, space, pressure?, pressureTo?}` | Mouse gestures in page coordinates with the current tool: `click`, `double`, `drag`, `down`, `move`, `up`, `hover`. A dragged layer drops into the frame or auto layout slot under the pointer, except one inside a group, a boolean group or an instance (outside its slots), which only moves; with `space` (Space held) a dragged layer keeps its parent and only moves. `pressure` (0–1) is pen pressure; a drag goes from `pressure` to `pressureTo` (see Brushes and pen pressure). |
| `key {key, shift, alt, cmd}` | A shortcut or key as if typed on the canvas (every default shortcut, tool keys, Escape, Delete, arrows, number keys for opacity, arrows that pan the view when nothing is selected; while editing text, the text shortcuts and then text editing keys). Keys are names like `A`, `0`, `Enter`, `ArrowLeft`, `=`, `/`, or egui's (`Plus`, `Questionmark`); `cmd` is Cmd on macOS and Ctrl elsewhere. |
| `type_text {text, id?}` | Type into the text being edited, or replace the contents of text layer `id`. |
| `inspect_ui {}` | Tool, view and status (and panels, timings and the app's `windows` when attached). |
| `wait_for_changes {after?, timeoutMs?, topics?, limit?}` | Wait for new comment events in the attached app; returns pending events at once, else waits up to `timeoutMs` (default 20 s, max 25 s). Pass the returned `cursor` back to keep watching. Through the window's agent folders only events of saved documents in folders the agent may read are returned (see [Comments](#comments)). Headless returns immediately. |
| `agent_folders {}` | Where FigCraft opens and saves files for agents: `{read_folder, write_folder, confined, roots}`, the folders this session's file access is confined to (the window's answer while it is open, otherwise the headless session's); `null` for a direction it may not use, `confined: false` (and `roots: null`) for a window attached with `--attach` that has no roots. `roots` is `{read, write, allowedServers}`: every folder that may be read and written, as confinement applies them now. |

### Design context

`design_context` (the command `inspect.designContext`) reads the selection, or `ids`, or `scope`
(`selection`, `page`, `document`; with nothing selected, the page). The result is one JSON object:

| Key | What it holds |
|---|---|
| `version` | The format's version; fields can be added without changing it |
| `document` | `name`, `page`, `colorProfile` |
| `target` | `source` (`selection`, `ids`, `page`, `document`), `ids`, `layers` in the tree |
| `nodes` | The tree, below |
| `variables` | By id: `name`, `collection`, `type`, `codeSyntax`, and `modes` with each `mode`'s stored `value` and `resolved` value. The tree's layers and shared styles bind them, or another one reads them as an alias or in a colour calculation |
| `styles` | By id: the shared styles the tree uses |
| `components` | By id: `name`, `type`, `properties` with variants, `codeLinks` |
| `fonts` | `family`, `styles`, and whether it's `installed` |
| `assets` | What `inspect.assets` lists, for the layers in the tree |
| `responsive` | What the designer stated about other screen sizes, as `responsive.list` gives it for the target: `explicit`, `versions`, `rules`. Nothing is inferred from names or sizes |
| `missing` | `{what, why}`: what the design doesn't specify. Says that the file stores no breakpoints unless `responsive` is `explicit` |
| `truncated` | When `depth` or `maxNodes` cut the tree, or `maxBytes` made the tool ask for fewer layers: `layersLeftOut`, `assetsLeftOut`, `depth`, `maxNodes`; and `variables` when aliases went deeper than the 10,000 variables followed |

Each layer in `nodes` has `id`, `name`, `type` and:

- `explicit`: what the designer set, with the keys of `get_node`.
- `derived`: what the file worked out: `absoluteBounds`, `rotation`, `gridCell`, a position in an auto
  layout flow, and a size that Hug, Fill or auto-sizing text decides.
- `tokens`: bound variables by field, and shared styles as `style.fill`, `style.text[0..5]` and so on,
  with the `name` of each. `explicit` holds the value they resolved to.
- `unsupported`: `{property, why}` for what has no direct CSS equivalent. The value stays in `explicit`.
- `code`: for a component or instance connected to code, per language, `{language, importPath, name,
  source?, notes?, code}`, with the instance's own values in `code`. A connected instance stops there: `childCount`
  says what it holds, and `get_node` reads it.
- `children`, or `childCount` where the tree stops.

Values are the file's own. Nothing is converted to CSS or guessed. Hidden layers are in the tree, with
`visible: false` in `explicit`.

### Asset handoff

`export_assets` (the command `file.exportAssets`) hands a design's assets to a code project. It writes
to `dir`, absolute or relative to where the MCP server runs, and only lists them with `dryRun`. The
files the call writes are confined like any other (see Confining file access).

- **Images** are the bytes the file holds, never re-encoded: `source: "original"`.
- **Vectors** go through the SVG export: `source: "vector"`.
- **Layers with export settings** go through those settings: `source: "rendered"`, or `vector` for
  SVG. Their images are listed as originals too.
- **Layers without export settings** can also be rendered whole when explicitly named in `ids`.
  Pass `"fallback": {"format": "png", "scale": 2}` for a 2× PNG alongside their discovered assets.
  An empty fallback object defaults to PNG at 1×. Discovered assets and fallback roots share the
  200-layer limit. With a fallback, explicitly requested layers take priority over their descendants.

Each file is named `<first 16 hex digits of its SHA-256>.<extension>`, so one asset has one file, used
by every layer in `layers`. A layer entry includes `warnings` when its exporter omits or approximates
content, including image fills omitted from XML. Exporting again rewrites nothing unless the file there differs
(`written`, `reused`). `adjustments` lists what a layer does that isn't in the image's bytes (filters,
crop, rotation, opacity), which code has to apply. `skipped` says why an asset couldn't be handed over,
and hidden layers stay out. It reads what `inspect.assets` finds, up to 200 layers per call
(`truncated` says so).

Fonts are never exported. The file holds only family and style names, and `design_context` lists them
under `fonts`. Their licences are for the project to check.

### Visual verification

`compare_design` (the command `inspect.compare {id?, path | data}`) checks a built page against the
frame it was built from (a frame, a component or an instance; any other layer, given or selected, is
refused, since its result would look like a real answer), one at a time, on this computer, with a
capture the agent's own browser tools made. FigCraft doesn't drive a browser, and no image leaves the
computer through it.

1. Read the frame's size from `design_context` (or `get_node`): its width and height are the
   browser's viewport in CSS pixels. Each result repeats it as `viewport`.
2. Size the browser to it and capture the page to a file, for example with Playwright:
   `await page.setViewportSize({width: 1440, height: 900}); await page.screenshot({path: "shot.png"})`.
3. Call `compare_design {id: <the frame's id>, image: "shot.png"}` (absolute or relative to where the MCP server runs; the
   file is read like any other, inside the automation roots when they are set).
4. Fix the layers in `differences` and repeat from step 2.

| Key | Meaning |
|---|---|
| `differences` | The layers that differ, largest first and at most 100, each on the deepest layer it belongs to: `id`, `name`, `type`, `kind`, `percent` (of the layer's own area), `expected` and `actual` mean colours, `offset` and `note` |
| `kind` | `position` with `offset` in CSS pixels, `color`, or `content` for anything else |
| `note` | On text: check the font, size and line height first. Text is held to twice the tolerance, since fonts and antialiasing differ between renderers |
| `total` | How many layers differ, listed or not |
| `capture` | `width`, `height`, `density` (device pixels per CSS pixel, from the widths unless given), `sameSize`, `cssWidth`, `cssHeight`. A page that isn't the frame's size is the first thing to fix |
| `changedPercent` | How much of the frame differs, to one decimal. Not a score: fonts and antialiasing always differ a little |
| `truncated` | `maxLayers` when the frame has more than 5,000 visible layers: those past it weren't looked at. `matchedByBox`: how many layers were matched by their whole box, not the shape they draw (past 300 drawn), so a see-through part of one may hide a difference of a layer under it |

`tolerance` (default 24 of 255) is how different a pixel must be to count. A layer is listed only
when at least 2% of the pixels it owns (those no layer above it claims) differ by more than that, so
a smaller difference, such as a few stray pixels or a thin line on a large background, isn't listed,
and `changedPercent`, rounded to one decimal, can read 0 for it. Moves of more than 16 compared
pixels show as `content`. Only the area both images have is compared, so content scrolled out of the
capture needs a full-page capture. A clean result (`total` 0) says only that no layer looked at
differs by that 2% in the area compared; it doesn't verify the rest of the frame (see
`capture.sameSize` and `truncated`), and it isn't proof the pages are identical.
Images are compared at up to 2,000 pixels a side, the larger of the frame and the capture setting
the scale. Each layer claims the pixels it draws on, so a see-through part of a shape leaves a
difference to the layer under it.

### Building from a design

The `implement_design` prompt takes an agent through building the selected design in a codebase with
these tools: `design_context` for what the designer set, `component_mappings` and `sync_mappings` to
reuse connected components, `export_assets` for the files, the annotations and `responsive` for what
the design states beyond its size, and `compare_design` to check the result. It tells the agent to
ask when nothing is selected and before changing the design, and to report what it approximated,
assumed or couldn't check instead of presenting it as done.

### Compact layer trees

`inspect_document` and `get_node` accept `fields`, an array of exact, case-sensitive top-level node
keys, applied to every layer and page. For example, `fields: ["name", "type", "width", "height"]`
leaves out paints and text properties; `fields: []` keeps only ids and structure. `id`, `children`,
depth-boundary `childCount` and the transport's `truncated` marker are always kept (`truncated` is
not a selectable field). An unknown key is an error that lists the valid keys; a `fields` that is
not an array of strings, or an `outline` that is not a boolean, is an error too. Document metadata
stays unchanged.

`outline: true` selects `id`, `name`, `type`, `characters`, `mainComponentName` and `visible`, plus
structure. `characters` is cut after 120 characters (Unicode scalars), with ASCII `...` appended
only when longer. Selecting `visible`, explicitly or through outline, reports a boolean even for
visible layers and pages;
without these options the output stays sparse. `outline: true` cannot be combined with `fields`;
`outline: false` can. Both options keep the existing depth and response-size limits.

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"inspect_document","arguments":{"depth":6,"outline":true}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_node","arguments":{"id":3,"depth":2,"fields":["name","width","height"]}}}
```

### Starter templates

An agent can start from a template instead of an empty page. `run_command {command: "template.list"}`
returns the starter templates, each `{id, name, description, kind, size}` (`kind`: `app`, `website`,
`kit` or `media`): `mobile-app`, `landing-page`, `dashboard`, `design-system`, `wireframe-kit`,
`social-posts`, `slides`, `icon-set` and `watch-face`. `run_command {command: "file.newFromTemplate", params:
{template, name?}}` builds one as a new, unsaved document, makes it the active one and returns
`{index, template}`; open documents are left alone. The templates are built in code from the same
commands an agent uses (frames with auto layout, components and instances, colour and text styles,
variables with Light and Dark modes, prototype links), so everything in them is editable; their
content is synthetic. Building one takes from about 10 ms to about 190 ms. Without `template` the
command returns `{templates}` (in the app it also shows the home screen's Templates tab).
`help.gettingStarted {show?}` shows (or with `show: false` closes) the home screen's Getting started
tips; headless, it only sets the preference.

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"file.newFromTemplate","params":{"template":"dashboard"}}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"export","arguments":{"format":"png","path":"dashboard.png"}}}
```

### Filling copies with data

`data.fill {id, rows, gap?, formats?, dir?, format?, scale?}` repeats a frame once per row (a carousel, a set
of posts, a card per item) in one undo step: each key of a row names layers in the copy, and a
string (or number) sets their text, `{text?, fill?, visible?}` sets more; `name` names the copy
(default "<frame> <n>"). Copies go in a row to the right, `gap` apart (default 100). With `dir`, each
copy is exported there as `<name>.<format>` (png by default) after the edits land. Returns `{ids,
missing (keys no layer is named), files?, errors?}`. `errors` lists the exports that failed as
`[{id, path, error}]`; the copies stay, and the files that were written are in `files`.

Copy that changes length per row can size itself: `{"Headline": {"text": "…", "fit": {"maxLines": 2}}}` runs
`text.fit` on those layers after the text is set.

`formats: [{name?, width, height}]` makes every row once per size: the copy is resized so its auto layout
reflows, named `<name>-<format name>` (default `<width>x<height>`), and placed under the row's previous
format. Text `fit` runs after the resize. Use case: one call turns a 1080×1350 post into feed, story
(1080×1920) and square (1080×1080) files for each slide of a carousel; the frame must be auto layout (fixed-
position children keep their place).

`text.fit {ids?, maxLines?, minSize?, orphans?}` gives a text layer with a fixed width (auto height or fixed size)
the largest font size, down to `minSize` (default 60% of the current), at which it stays within `maxLines` lines
and its box's height. Every style run scales by the same factor. A one-word last line (an orphan) is avoided by
shrinking up to 8% more, else by keeping the last two words together with a no-break space. A one-word paragraph after a hard line break is not an orphan. Text never
grows, text that already fits keeps its exact size, and sizes round to a tenth without going below `minSize`.
Returns `{fitted: [{id, fontSize, lines, fits, orphan}]}`. Use case: a carousel slide "Lighthouse 100. Loads in under
1s." at 96px broke into three lines with "1s." alone; with `fit: {maxLines: 3}` it is two balanced lines.

```json
{"command": "data.fill", "params": {"id": 80, "dir": "out/carousel", "scale": 1, "rows": [
  {"name": "01-cover", "Headline": "Your website and AI chat assistant in 7 days", "Badge": {"visible": true}},
  {"name": "02-proof", "Headline": "Lighthouse 100, loads in under a second", "Badge": {"visible": false}}
]}}
```

### Boards

A board is a file of its own kind for thinking together: `file.newBoard {name?}` opens one (its
page is light; `inspect_document` says `kind: "board"`). Board objects are ordinary layers with a
`board` entry `get_node` shows (`{type: sticky|shape|connector|label|stamp|sticker|ink|mindNode|codeBlock|stack, …}`; a connector may say
`branch: true`), so the usual
commands move, resize, recolour, copy, delete and undo them. On a design file the board commands
refuse; on a board `proto.*`, `dev.*`, `view.prototype` and `view.devMode` refuse. Each of these is
one undo step and returns the ids it made:

- `board.sticky {x, y, text?, color?, author?, parent?}` → `{id, text}`: a sticky note (a square
  frame whose height grows with its note; its text size shrinks as the note gets longer). `color`
  is a board colour (`yellow orange red pink violet blue green gray`) or a hex colour; `author`
  defaults to your name (`pref.userName`, or the one a live session gave you; `false` for none).
- `board.nextSticky {id?, side?: right|below|left|above, edit?}` → `{id, text}`: a sticky of the
  same colour beside the selected (or edited) one; with `edit: true` the app goes on typing in it
  (`Shift+Cmd/Ctrl+Enter` in the app does both). On a shape it does what `board.addConnected` does:
  the next shape, joined to it by a connector (`{id, text, connector}`). On a mind map node it is
  the node's next sibling, as `board.mindMapAdd {relation: sibling}`.
  On a code block it makes the next code block 128 units beside it (`side`, default right), as wide and
  in the same language, not joined (`{id, text, language}`).
- `board.addConnected {id?, side?: right|below|left|above, at?, shape?, edit?}` → `{id, text, connector}`: the
  next sticky or shape of the same kind, size and colour on that side of the selected (or edited)
  one, 80 units away, joined to it by a connector the way the Connector tool makes one; one undo
  step. With `edit: true` the app goes on typing in it (the "+" beside a selected sticky or shape
  in the app does both). `at: [x, y]` (a point of the page) centres it there instead. `shape`
  (`sticky` or a `board.shape` kind) makes that kind instead: a shape after a shape keeps its
  size, a shape after a sticky is a new shape's size (the app's picker on a "+" let go on empty
  board).
- `board.sort {by: color|author|stamps, ids?}` → `{id}` moves two or more stickies on the current
  board page into a new section to their right. Each colour, author or attached stamp count
  (including zero) gets a labelled group; a colour is the one a sticky shows. Omit `ids` to sort
  the selection (stamps and stickers on the selected stickies may be selected too; they go with
  their stickies), or use **Sort** in the bar above the selected stickies. Given `ids` must all be
  stickies. One undo restores their original positions.
- `board.stack {ids?}` → `{id, count, stickies}`: the stickies and sticky stacks given (or
  selected) as one stack (`{type: stack, layout?: fan}`) where the first one is: a frame holding the
  stickies, bottom first, piled 6 units below and right of each other, with a badge counting them
  on top. The stack is picked and moved as one. A stack named first takes the others in; a stack
  left with fewer than two stickies goes. Dropping a sticky so its middle lands on another sticky
  or on a stack (a drag, a nudge or `transform.move`) stacks it the same way; one moved off its
  stack leaves it.
- `board.stackLayout {id?, layout: pile|fan}` → `{id, layout, count}`: a stack (or the stack of a
  sticky in it) piled up, or fanned out side by side in a row, 24 apart, so every note reads; it
  stays one stack.
- `board.spreadStack {id?, columns?}` → `{ids, columns}`: a stack's stickies laid out loose in a
  grid from its top-left corner, 24 apart (`columns` 1 to 500; default about as many as rows); the
  stack goes and its stickies are selected.
- `board.mindMap {x?, y?, text?, children?, parent?, edit?}` → `{id, text, children: [{id, text, connector}]}`:
  a mind map: a first node (`mindNode`, bold 24, no box; `text` defaults to `Topic`, `x`/`y` to the
  view's centre, in the parent's coordinates) with up to 20 `children` (texts; default `Idea 1`, `Idea 2`, `Idea 3`)
  on its right, each joined to it by a curved branch (a connector with `branch: true`: stroke 4,
  `#757575`, round caps). The map lays itself out: children stand in one column 88 units right of
  the widest node of their parent's column, 48 apart, centred on their parent; a node is its text,
  sized to it. One undo step. A map's shape is read from its branches alone: the parent of a node
  is the layer a branch arrives from. After every edit (a command, typing, a gesture, undo, a live
  session's change) a touched map is laid out again from its first node, so moving the first node
  moves the map, a child moved by hand goes back (or swaps with the sibling whose middle it
  passed), and a deleted node's children stay where they are, without their branch.
- `board.mindMapAdd {id?, relation?: child|sibling, side?: right|left|down, text?, edit?}` → `{id, text, connector}`: a node
  of the map that the given (or selected, or edited) one belongs to: a child below its other
  children, or a sibling right after it (the first node has none); the map lays itself out again.
  One undo step. With `edit: true` the app goes on typing in it. A child of the first node goes on
  the side its map grows on (on both sides, the side with fewer children; the right on a tie).
  `side` picks a child's way, as the "+" handles beside a node do: a node's own way, a first node's
  right or left unless its map is an org chart, any way for a first node with no children; another
  way, a `side` that isn't one of those strings, or `side` with `relation: sibling`, is refused.
  `relation: sibling` is what a node's sibling handle runs (under it; right of it in an org chart).
- `board.mindMapLayout {id?, layout: right|left|both|down}` → `{id, layout}`: the sides of its first
  node the map of the given (or selected, or edited) node grows on, or `down` from it as an org chart
  (`id` in the result: the first node). An org chart has a row per level under its parent and
  right-angled lines; turning between columns and rows keeps every node's place among its siblings.
  On both sides the first half of the first node's children (right ones, then left ones, top to
  bottom) go right and the rest left; every node keeps its parent, deeper nodes follow their side,
  and the map lays itself out again. One undo step. The bar over a selected node has it as its
  Layout menu (#2642).
- `board.mindMapOutline {id?}` → `{rows: [{id, depth, text}]}`: the map of the given (or selected,
  or edited) node as an indented list, its first node at depth 0, then every node under it depth
  first, siblings in the map's order (the right side top to bottom, then the left side, then an org
  chart's row left to right). The Outline section of a board's side panel shows it (#2642).
- `board.mindMapMove {id, parent?, index?}` → `{id, parent, index}`: the node (not a first one) and
  everything under it hang from `parent` (a node of the same map, not under it; default its own)
  at `index` among that parent's other children in outline order (a whole number from 0 to their
  count; default the end), growing the way of the sibling it lands next to; the map lays itself out
  in that order at once. Another map's node, a node under it and an index out of range are refused.
  One undo step. The outline's Tab, Shift+Tab, Alt+Up, Alt+Down and row drags run it, and so does
  a node dragged onto another node or between two siblings on the canvas.
- `board.mindMapFold {id?, folded?}` → `{id, folded, count}`: folds the branches of the given (or
  selected, or edited) node, which must have nodes under it, or unfolds them with `folded: false`
  (no `folded`: the other way). Folded, the branches leaving the node and every node and branch
  under them, with the branches' labels, are hidden, and the map lays itself out without them; `count` is how many nodes hang
  under it. Unfolded, they show again where the layout puts them, and a fold made further down
  stays. The flag is the node's own (`mindNode` with `folded: true`), so it is saved with the board
  and synced in live sessions. A layer already hidden by hand when a fold reaches it is recorded on
  the folded node (`keptHidden`) and stays hidden when it unfolds. A folded-away layer shown or
  hidden while folded (`object.toggleVisible`, `object.hideOthers`, `node.set {visible}`) stays
  hidden until the fold opens, then shows or stays hidden as asked. Deleting a folded node shows
  what hung under it, except what was hidden by hand. A folded node left with nothing under it (its
  last branch deleted) unfolds, and what it hid shows. The outline still lists folded nodes and moves them. A child added
  under a folded node, or a node in sight moved there, unfolds it; a selection inside what folds
  away moves to the node. One undo step. With the Move tool a selected node with nodes under it
  shows a fold toggle at the edge its branches leave from, and a folded node shows its count there,
  which unfolds it.
- `board.mindMapPaste {id?, text, relation?}` → `{ids, more}`: one topic per non-empty line of
  `text`, in order, added through `board.mindMapAdd` to the given (or selected, or edited) node: as
  its last children (`relation: child`, the default for a selected node and always for a first
  node) or right after it (`relation: sibling`, the default while typing in it). A line indented
  further than the line above it (a tab or two spaces a step) hangs under that line; leading `-`,
  `*`, `•`, `1.` and `1)` markers and blank lines are dropped. Text with fewer than two topics is
  refused (it pastes as text), and so is a list that would nest deeper than 64 levels below the
  map's first node or with a line longer than the 500 characters a topic holds (nothing is cut
  short); at most 200 topics are added, `more` saying the rest was left out. On a first node with
  children on both sides, all the top-level topics go on its left after the children there, so
  they come last in outline order, in order.
  The new topics are selected. One undo step. Pasting a list while a mind map node is selected or
  being typed in runs it.
- `board.mindMapImage {id?, data | path | image}` → `{id, image, hash, width, height}`: the given (or
  selected, or edited) node shows a picture above its text, both centred, 8 apart, the picture's
  corners rounded 8: `data` (base64) or `path` of an image file, or `image`, the hash of an image the
  file already holds. Its longest side is at most 240 (a smaller picture keeps its size). It takes
  the place of a picture the node had (`image` is the picture's layer, a rectangle filled with it).
  The node grows to hold the picture (keeping its middle where the map grows sideways, so its
  siblings keep their order), and the map lays itself out around it in every layout. One undo step. Pasting an image while a node is selected or being typed in, or
  letting an image file go on the selected node, runs it; so does the node bar's Layout ▸ Image….
- `board.mindMapRemoveImage {id?}` → `{id, removed}`: the node's picture goes and the node is its text
  alone again (keeping its middle where the map grows sideways); the map lays itself out again. A node with no picture is refused.
  One undo step (the node bar's Layout ▸ Remove image).
- `board.codeBlock {x?, y?, language?, text?, width?, parent?, edit?}` → `{id, text, language}`: a code
  block (`codeBlock` with its `language`): a dark panel holding monospace text (Liberation Mono 16 on a
  24 line where it is embedded or installed). `language` is `bash cpp css go graphql html javascript json
  kotlin plainText python ruby rust sql swift typescript` (default `typescript`); `width` is 210 to 100000
  (default 576); `x`/`y` are its top-left corner, by default the view's centre less half the width and less 64 (half the
  smallest height, 128), so a block of more lines reaches further down. Its height is its lines: 32 + 24 a visual line,
  never under four lines, so only its width can be changed (a set or dragged height is not kept). In its
  text Tab types two spaces, Enter keeps the line's indent, and lists, links and styled ranges do not stick.
  One undo step.
- `board.setLanguage {id?, ids?, language}` → `{ids}`: the language of the given (or selected, or edited)
  code blocks, by id or name (`cpp` or `C++`).
- `board.link {url, x?, y?, parent?}` → `{id, url}`: a link card (`link` with its `url`, one `http` or
  `https` address): a white card holding the address as its title and the site under it, 320 wide,
  centred in the view by default. One undo step.
- `board.linkPreview {id?}` → `{id, title, description, site, picture}`: reads the card's page and shows the title,
  description, site name and picture its head names (its sharing tags, else its `<title>` and its
  `description` meta tag), the picture above the title and the description as one line under it,
  ending in an ellipsis when it is longer (`description` is `null` when the page has none). Run again
  (Refresh preview in the bar over one card) it updates the card to what the page says now, and takes
  the description line out when the page no longer has one. One undo step. Only the desktop app reads pages (10 seconds at most, 4 MB at most, no cookies); the browser
  build, scripts without the network and a server with automation roots refuse with a reason and leave the card as it was.
- `board.openLink {id?}` → `{id, url}`: asks the app to open the card's page in the browser.
- `board.shape {shape, x, y, width?, height?, text?, color?, parent?}` → `{id, text}`: a shape with centred,
  wrapping text: `rectangle roundedRectangle ellipse diamond triangle triangleDown parallelogramRight parallelogramLeft trapezoid pentagon hexagon octagon star plus arrowLeft arrowRight chevron speechBubble database queue document multipleDocuments file folder predefinedProcess manualInput internalStorage shield summingJunction or`
  (the toolbar's shapes), and the More shapes sets' `server cloud user firewall browser mobileDevice action state finalNode sendSignal receiveSignal page pageGroup milestone`.
  It grows taller to fit its text (downwards; both ways about its centre for `ellipse diamond hexagon octagon summingJunction or cloud finalNode`)
  and shrinks back to the height it was given. A height given shorter than the text is kept, the text
  cut off with an ellipsis, and typing doesn't grow it. Text set to
  truncate (`textAutoResize`) is left as it is.
- `board.shapes {query?}` → `[{set, name, shapes: [{id, name}]}]`: the sets of shapes with text, in order:
  `basic`, `flowchart`, `architecture` (architecture and network: server, database, cloud, user, queue, firewall,
  browser window, mobile device), `uml` (UML activity and state: action, decision diamond, state, final node, send
  and receive signal) and `journey` (journey and site map: user, web page, page group, milestone, chevron, speech
  bubble, arrow). A shape can be in more than one set. `query` keeps the shapes whose English name, other words for
  them (`data` finds the database, `person` the user) or the name of the set being listed hold every word of it, any
  case (a set's name finds only the shapes under it), and leaves out sets with none; every `id` is a kind
  `board.shape` takes.
- `board.moreShapes {}` → `{}`: opens the More shapes panel beside the board in the app; boards only. A minimized
  interface (`view.minimize`) shows its sidebars again, so the panel shows. The panel searches the same sets; a click on a shape places it in the middle of the view, and a drag places it
  where it is let go.
- `board.fitShape {ids?}` → `{ids}`: shapes with text (default the selection) made shorter than their
  text fit it again and go on growing as they are typed in; anything that isn't a shape with text refuses.
- `board.connector {from, to, fromSide?, toSide?, fromAt?, toAt?, style?: straight|elbow|curved, startCap?, endCap?, label?}`
  → `{id, label?}`: `from`/`to` are layer ids or `{x, y}` page points; sides are `auto` (the side
  facing the other end) or `top right bottom left`; `fromAt`/`toAt` are `[x, y]` fractions of the
  layer's box that put the end on that part of it (it leaves by `side`); caps are stroke caps (default an arrow at the
  end). An elbow goes around the objects it joins when the short way would cross them; a curved
  one leaves and arrives along the sides. The connector re-routes itself whenever what it joins
  moves or resizes, also when someone else in a live session moves it; a deleted end stays where it
  was as a point. `board.label {id, text}` sets its label (empty removes it).
- `board.mention {name, id?}` → `{id, text, name}`: an @mention of `name` (a leading `@` is fine; 1
  to 80 characters on one line), bold and blue, kept in the text as a run that names the person, so
  it saves, undoes and syncs in a live session with the text. While typing in board text it goes in
  place of the selection or the `@` typed before the caret, then a space, as picking a name from the
  `@` picker does in the app; otherwise at the end of the text of `id` (a sticky, shape, text, mind
  map node or connector; default the selection), and a connector without a label gets one. Typing
  beside a mention leaves it as it is; a mention edited to read anything else is plain text again.
  Code blocks take none. `board.mentions {page?}` (a page id, or `"all"`; default the current page)
  → `{mentions: [{id, text, page, name, start, end}]}` lists them: the object holding each (a
  label's connector), its text layer and its chars. `board.people` → `{people, you}` gives the names
  the `@` picker offers: the people of the live session, everyone in the comments and every name
  already @mentioned in comments or board text, once each in any case.
- `board.reattach {id?, end: from|to, target, side?, at?}` → `{id}`: moves one end of a connector
  (default the selected one; its label stands for it) onto `target`, a layer id or an `{x, y}`
  page point where the end stays free. Refused when both ends would be on one layer or the target
  is a connector. Dragging a selected connector's end handle in the app does the same; with Cmd/Ctrl
  held the end goes where the pointer is on the object (`at`, as in `board.connector`). A path
  reshaped by hand goes back to routing itself.
- `board.reshape {id?, portion, x, y}` → `{id}`: moves one portion of a connector's path to that
  page point, as dragging a path handle in the app does: run `portion` of an elbow (a first or last
  run gains an extra run to stay on its end), or a curve's middle (`portion` 0). The sides its ends
  leave by are kept from then on, and the shape travels with what it joins. On a straight connector
  an even `portion` 2k is the middle of run k and adds a bend of its own there, and 2k+1 moves bend
  k; its ends stay free to face the bends next to them, and the bends travel with what it joins and
  stay when an end is re-attached. Refused for a portion it doesn't have, a point beyond 1e9 and a
  path of more than 64 runs. `board.setStyle {style}`
  keeps the bend in another style: a curve bends through the point halfway along the elbow, an
  elbow runs through the curve's middle, and a straight line keeps it unused until the style bends
  again.
- `board.removeBend {id?, bend?}` → `{id, bends}`: removes bend `bend` (0 is the first) of a
  straight connector, or every bend without one, as a double-click on a bend does in the app; the
  line runs straight there again, and `bends` is how many are left. Refused for a connector with no
  bends of its own and a bend it doesn't have.
- `board.stamp {x, y, stamp: thumbsUp|heart|plusOne|star|question|check}` → `{id}`: a round badge
  centred there, with your name on it for hover.
- `board.sticker {name, x?, y?}` → `{id, name}`: a sticker (a small picture on a white backing,
  100 across) centred at `x, y` on the page, or the middle of the view. `name` is an id from
  `board.stickers` (`[{id, name}]`: sun, smile, idea, rocket, rainbow, coffee) or its name. Like a
  stamp it sticks to the object under its centre and moves with it, and dragged elsewhere it
  sticks to what it lands on; it resizes, its picture with it, and turns like any layer. One undo
  step. `tool.stamp {sticker}` makes clicks place that sticker; `tool.stamp {stamp}` goes back to
  stamps.
- Library stickers: a library file marks what it offers as stickers with
  `library.setStickers {library?, pages?, stickers?}` → `{library, pages}` (one undo step):
  `library: true` makes it a sticker library, every published component a sticker; `pages` (page
  ids) are marked, or unmarked with `stickers: false`, and their published components are
  stickers. The marks are saved with the file and published with the library (republish after a
  change). In the app, a page's menu in the Pages list has "Offer as board stickers", and the
  publish form "Offer every component as a board sticker". `board.stickers {query?, recents?}`
  lists the built-in stickers, then each library's as `{component, name, library, libraryName}`;
  `query` keeps those whose name holds it (any case), and `recents: true` lists the stickers placed
  last instead (newest first, at most eight, kept with the preferences; a library sticker only
  while its library is enabled). `board.sticker {component, library?, x?, y?}` →
  `{id, name, component, library}` places one: the component is copied in and an instance of it,
  at its own size, centred there, sticks to the object under it and moves with it as a built-in
  sticker does. It counts as one insertion in the library's usage, and is one undo step.
  `component` is the id or name from `board.stickers`; `library` (id, name or path) is needed only
  when two enabled libraries have it. `tool.stamp {component, library?}` makes clicks place it.
  In the Stamp flyout a sticker is picked with a click; one in the Recents row or a library's group
  can also be dragged onto the board and is placed where it is let go (the six built-in cells below
  them take clicks only). Only team libraries you added or checked (`library.check`) are asked
  for their stickers; another is listed once it has been fetched. A recent library sticker's menu has "Show in its library", which scrolls to its
  library's group.
- `board.tape {x1, y1, x2, y2, pattern?: stripes|dots|grid|plain|image, path? | data?, color?}` →
  `{id}`: a see-through strip of washi tape 32 wide with torn ends, from the first point to the
  second at any angle (1 to 10000 apart); `board.setColor` recolours it. With `pattern: image`, a
  picture (`path` within the read roots, or base64 `data`) is tiled along it, as tall as the strip
  is wide. `board.setTapePattern {ids?, pattern, path? | data?}` → `{ids}` changes the print of
  placed strips (the selection by default), keeping their colour and length; anything else
  selected is left, and a selection without tape is refused. `tool.tape {pattern?, color?}` (`W`)
  lays strips along drags, a short piece on a click, and stays until Escape.
- `board.emote {kind: heart|thumbsUp|laugh|fire|clap, x, y}` → `{kind, x, y, shared, played}`: a
  reaction that floats up and fades at that point of the page for about 1.5 s. It is not an edit
  (nothing in the file, no undo step); in a live session it goes to the others as a signal
  (`shared: true` says it was sent; a host older than this version drops it). Within 0.15 s of your
  last emote nothing plays, `played` is false and `retryIn` gives the seconds until one would, so
  a stream can't flood a live session.
- `board.ink {path | points, highlighter?, color?, select? (default true)}` → `{id}`: a marker (or
  wide, see-through highlighter) stroke.
- `board.setColor {ids?, color}`: stickies and shapes take it as their fill, connectors and ink as
  their line, mind map nodes as their text colour (a board colour in its deeper shade).
  `board.setStyle {ids?, shape?, fontSize?, style?: straight|elbow|curved, startCap?,
  endCap?}`: a shape's outline and text size, a connector's routing and arrowheads.
- `board.templates` → `[{id, name, builtIn, description?, width, height, warning?}]` lists the
  built-in templates (`retrospective brainstorm weeklyPlanner flowChart kanban`), then your own
  (`builtIn: false`; one that can't be read has a `warning` and no size, and one without a name is
  listed under the id `#n`, its place in the list). `board.template {name, x?,
  y?}` → `{name, ids}` places one (its top-left at `x`, `y`; centred in the view without them) as
  ordinary sections, stickies, shapes, connectors and text, selected, in one undo step; your own
  are placed as a paste places a copy, connectors joined to the copies.
- `board.saveTemplate {name, ids?, replace?}` → `{name, layers, kept, warnings?}` saves the
  selection (or `ids`) as your own template, kept with the preferences: a name of 1–80 characters
  that isn't a built-in template's or of the form `#n`, `replace: true` to save over one of yours
  with that name (in any case), at most 2,000 layers and 2 MB saved (images included), and at most
  32 MB for all your templates together. A headless session and the browser don't keep the
  preferences: their templates last while they run, and the result says `kept: "session"` (the
  desktop app's says `"preferences"`, and checks the name and size against the templates kept
  now, another window's included). An image that can't be read, or that the file doesn't have,
  is left out and named in `warnings`. `board.deleteTemplate {name}` → `{name}` removes one of
  yours, by its name or its `#n` id.
- `board.mermaid {source, x?, y?}` → `{direction, ids, nodes: {diagram id: layer id}, connectors}`
  (the `mermaid_to_board` tool): a Mermaid flowchart (`flowchart` or `graph`, then `TD`, `TB`, `BT`,
  `LR` or `RL`) placed as shapes with text joined by connectors, ranked along its direction (top-left
  at `x`, `y`; centred in the view without them), selected, in one undo step. A node's brackets give
  its shape: `[ ]` rectangle, `( )` and `([ ])` rounded rectangle, `(( ))` ellipse, `{ }` diamond,
  `{{ }}` hexagon, `[( )]` database, `[[ ]]` predefined process, `[/ /]` and `[\ \]`
  parallelograms, `[/ \]` trapezoid (wider at the bottom); a node without them is a rectangle
  showing its id. Links: `-->`, `---`, `<-->`, `--o` (filled circle end), dotted `-.->` (dashed
  connector), thick `==>` (heavier line), with text as `-->|text|`, `-- text -->`, `-. text .->` or
  `== text ==>`; `A & B --> C` and chains such as `A --> B --> C` work. An `o` or `x` straight after
  a link's dashes is its end (`A---oB` links to `B`); a node whose id starts with one is set apart by
  a space (`A --- oB`). A link's text ends within its statement: one left open before a `;` is
  refused, not closed by the next statement's link; open text links close with three or more
  (`-- text ---`, `== text ===`), so `-- text --` is refused. The space between two ranks fits the
  labels of the links crossing it; a labelled link that skips ranks gets that room spread over the
  spaces it crosses; when its two ends share a line it runs straight along it, through a channel
  kept clear in each rank it skips (other skipping links route around shapes as any elbow does).
  Links joining the same two shapes leave and arrive by their own sides: with two, one on each
  side; with three, the middle one between the facing sides. The two shapes are made wide enough
  for those links' labels side by side. They route around objects like any elbow connector, and a
  label that a shape or another of those links' labels covers slides along its route to a clear
  place (and back when that place is free again), so their labels stay apart and off other shapes
  when the shapes move, even when a detour puts two of them on one run; more than
  three links between two shapes are refused. `<br>` breaks a line, `%%` comments and front
  matter are skipped. Other diagram kinds, subgraphs, `classDef`/`class`/`style`/`:::`,
  `linkStyle`, `click`, outlines a board has no shape for (double circle `((( )))`, upside-down
  trapezoid `[\ /]`, flag `>…]`), shapes given as data (`@{…}`), crossed ends (`--x`) and a node
  linked to itself are refused with the line and the reason, and nothing is placed; so are more
  than 500 nodes or 1000 links. A loop's link back doesn't push its target down a rank.
- `board.table {rows?, columns?, cells?, x?, y?}` → `{id, rows, columns, cells}`: a table (default
  3 × 3, at most 50 × 20; `cells` is `[["Name", "Role"], …]` row by row and sets the size when
  `rows`/`columns` are left out). It is an auto layout frame of row frames holding cell frames, each
  with one text layer; `cells` in the answer holds those text layers' ids row by row, so
  `node.set {id, props: {characters}}` changes a cell. A cell's row grows with its text. `board.tableEdit {id?, action: addRow|addColumn|removeRow|removeColumn|resizeColumn|resizeRow,
  index?, size?}` → the same answer: `index` is where the new row or column goes, which one goes or
  which column `resizeColumn` sizes to `size` wide (default the last; the table grows or shrinks
  with it, and each column keeps at least 40), or which row `resizeRow` makes at least `size` tall (the line under it included; it still grows with its text, and keeps at least 41); `id` may be the table or any layer in it. `board.setColor {ids, color}` colours a cell through its text id from `cells`, several cells at once (in one undo step) through several of those ids, or every cell through the table's id. On the canvas, with the table selected, a click picks a cell, a Shift-click the rectangle of cells from the anchor cell (the one last clicked or Cmd/Ctrl-clicked into the pick; further Shift-clicks grow or shrink the rectangle from it, and when a Cmd/Ctrl-click takes it out, the cell picked last of those left becomes the anchor) to it, and a Cmd/Ctrl-click adds a cell or takes it out (also with `pointer {kind: click, shift}` or `{cmd}`); every picked cell is outlined, the bar's colours go on all of them, and Escape lets them go before it deselects the table.
- Tools for `pointer`: `tool.sticky {color?}`, `tool.shape {shape?}`, `tool.connector {style?: straight|elbow|curved}`
  (drag from one object to another), `tool.marker {color?}`, `tool.highlighter {color?}`,
  `tool.pens {save?, tool?, use?, remove?}` (up to three saved Marker or Highlighter inks, kept with the preferences: `save: true` keeps the ink in hand in the next free slot, `save: 1`–`3` into that slot (one in use, which it replaces, or the next free one; the ink another pen keeps is refused), `tool` naming whose ink; `use: n` takes up that pen's tool and ink; `remove: n`; returns `{pens: [{slot, tool, color, weight}], active?}`), `tool.inkLasso` (draw a loop around marker and highlighter strokes to select them, Shift adding to the selection; the Move tool then takes over), `tool.eraser {mode?, size?}` (drag over strokes: `mode: stroke`, the default, takes each stroke it touches whole; `mode: point` cuts only the part under it, `size` small, medium or large; the mode and size stay for the session; returns `{tool, mode, size}`), `tool.stamp {stamp? | sticker? | component?, library?}`, `tool.mindMap` (a click places a mind map, the first node's text starting
  there, and types in it), `tool.codeBlock` (a click places a code block centred there and types in
  it); Text and Section are the usual tools.

```json
{"command": "file.newBoard", "params": {"name": "Retro"}}
{"command": "board.sticky", "params": {"x": 0, "y": 0, "text": "Went well", "color": "green"}}
{"command": "board.sticky", "params": {"x": 240, "y": 0, "text": "To improve", "color": "pink"}}
{"command": "board.connector", "params": {"from": 2, "to": 4, "style": "elbow", "label": "leads to"}}
{"command": "board.stamp", "params": {"x": 200, "y": 0, "stamp": "plusOne"}}
```

`from` and `to` are the `id`s the two `board.sticky` calls returned (here `{"id": 2, "text": 3}` and
`{"id": 4, "text": 5}` in a new board without an author name; a sticky with its author's name takes
one more id). In a `batch`, step references (`{"from": {"$step": 1}, "to": {"$step": 2}}`, the `id`s steps 1 and 2 returned) avoid counting.

Running a session on a board: a countdown and votes. Both are part of the board, so everyone in a
live session sees the same, and neither is an undo step (undo leaves them as they are). On a
design file they refuse.

- `board.timer {action: start|pause|resume|add|stop, minutes?}` → `{state, left, text, ends}`: one
  countdown per board. `start` takes `minutes` (default 5) and `add` adds them (default 1), from
  one second up to 1440 minutes in all; `pause` keeps the time left, `resume` counts it down again.
  The timer keeps its end time (milliseconds since 1970) or, paused, the time left, and each
  client counts down on its own clock. `board.timerState {}` reads it: `state` is `off`,
  `running`, `paused` or `done` (it ran out: 0:00 until someone stops it), `left` milliseconds,
  `text` as `m:ss` (or `h:mm:ss`).
- `board.timerMusic {track?: calm|focus|upbeat, volume?, muted?, reset?}` → `{track, volume, muted,
  tracks: [{id, name}]}`: the loop this computer plays while a board's timer runs, kept with your
  preferences rather than in the file (omit everything to read it). `volume` is 0–1 (a number over
  1 or a `%` string is a percentage); muted, or at volume 0, nothing plays. The loops are made by
  FigCraft from a few notes each. Each client plays its own music as the shared timer runs: it
  starts with the timer, stops on pause, stop or 0:00, and goes on through a minute more; nothing
  about it goes over the network. The desktop app plays it on the default sound output (PulseAudio
  or PipeWire on Linux and the BSDs), and the browser through Web Audio once the page has had a
  click or a key; with no sound output the timer stays silent and the timer's popover says so.
- `board.vote {action: start|cast|retract|end|clear|delete, …}` → the vote as `board.voteResults` gives
  it. One vote at a time: `start {votes? (per person, 1–99, default 3), on?: all|stickies|selection
  (default all), ids? (with selection; default the selected layers), prompt? (the question it asks:
  kept as one line, control characters dropped, at most 200 characters; blank is none)}` (a vote
  that ended may be replaced; one still running is refused), `cast {id}` puts one of your votes on an object (several
  on the same object are fine; once yours are used up it refuses), `retract {id}` takes one back,
  `end` shows everyone's votes and keeps the results in the file (the last 20 votes'), `clear` takes the vote and its
  results off the board (kept results stay), `delete {index}` removes kept results (0 the oldest). `voter` (any action)
  votes as someone else, for scripts and tests; by default you are your live-session client, or
  your name (`pref.userName`) when the file isn't shared. In the app a click on an object votes
  while a vote runs, and a click on your badge (or an Alt-click) takes the vote back.
- `board.voteResults {voter?}` → `{state: off|running|ended, votesPerPerson, on, by, prompt, left, mine:
  [{id, votes}], voters, results?, sessions}` (off: `{state, sessions}`; `prompt` is `null` for a vote
  without one, as in files from before prompts): everyone sees the prompt; while it runs you see your own votes only (`mine`, `left`) and
  how many have voted; once it ends `results` lists `[{id, name, votes, rank, voters}]`, most votes
  first (ties share a rank), with `name` the sticky's text or the layer's name and `voters` who
  voted for it: `[{voter, name, votes}]`, `voter` as the ballots key it (a live-session client as
  `peer <id>`, else a name) and `name` what they go by (`null` for someone no longer in the live
  session). `sessions` lists every ended vote's results, newest first:
  `[{index (in the kept results, 0 the oldest; null for a vote that ended before results were kept), onBoard, ended (ms
  since 1970), votesPerPerson, on, by, prompt, results}]`. Votes on deleted objects don't count.

```json
{"command": "board.timer", "params": {"action": "start", "minutes": 10}}
{"command": "board.timerMusic", "params": {"track": "focus", "volume": 0.3}}
{"command": "board.vote", "params": {"action": "start", "votes": 2, "on": "stickies"}}
{"command": "board.vote", "params": {"action": "cast", "id": 2}}
{"command": "board.vote", "params": {"action": "end"}}
{"command": "board.voteResults", "params": {}}
```

### Markdown documents

A document is a white frame holding Markdown source (`markdown` in `get_node`), 640 wide, as tall
as its content. Its layers are built from the source and follow every change to it:

- `#` to `######` headings (and underlined `===`/`---` headings) are bold text, largest first;
  paragraphs are text; `-`, `*`, `+` and `1.` lists are text lists, nested by indent;
  ```` ``` ```` and `~~~` fences are code blocks highlighted by their language (`js`, `py`, `rust`…).
- In a line, `**strong**`, `*emphasis*`, `` `code` `` and `[links](https://…)` are styled.
  Quotes, tables and rules are shown as written.
- A link can point into the file: `[Button](figcraft://node/12)` names a layer or a component by its
  id (the link Copy link to selection gives), `[Spacing](figcraft://variable/VariableID:3)` names a
  variable of this file by its id. Ids match exactly. A click on such a link on the canvas selects the
  layer on its page and zooms to it, or opens the variable in the Variables window; a web or mail link
  opens in the browser. A link whose layer or variable was deleted is drawn struck through in red and
  only says so when clicked; it is whole again when the layer or variable comes back.
- Its layers are rebuilt from the source, so they are changed only through it: a layer moved,
  created or pasted into a document is refused (a plain paste with a layer of it selected goes on the
  page instead). A generated layer that is deleted comes back. The document is picked and moved whole.
  Asking for its source shows the Design panel, a hidden interface and a narrow window's included.

Commands:

- `node.create {type: "document", x?, y?, width?, markdown?}`: a document (`markdown` up to 200,000
  characters; only a document takes it). `tool.document` is the toolbar's Document tool: a click places one
  and opens its source in the Design panel's Markdown field; a double-click on a document opens it again.
- `node.set {id, props: {markdown}}`: replaces the source. One undo step.
- `file.exportMarkdown {id?, path?}` → `{id, path, bytes}`, or `{id, format: "md", data}` (base64) without
  a path: the document's source, byte for byte. `id` (or the one selected layer) may be the document or a layer in it.
- `document.followLink {url}` → `{layer}`, `{variable}` or `{url}`: follows a document's link as a click
  does. Without a window a variable's link only reports the variable. A broken link is refused and
  changes nothing.

Documents are where a team writes the rules for its design (voice, spacing, which component to use
when), so agents read them whole: the `design_documents` tool, and a `figcraft://markdown/{id}`
resource per document in `resources/list`. The in-app agent is sent them with every conversation
([harness](harness.md)).

A library carries its file's documents as guidelines: `library.publish` takes every document with
text along (but those whose name starts with `.` or `_`), and an edit of one alone is a change to
publish. In a file that enables the library, `design_documents` lists them after the file's own,
each as `{library, name, markdown}` with the library's name, and `unavailable: [{library, error}]`
names a library whose guidelines couldn't be read. `library.list {documents: true}` gives each
enabled library's `documents: [{name, markdown}]`; when a team library's server can't be asked
(confined to automation roots, offline) they come from the version the file already has. The
Assets panel's publish form lists the documents that go along under Guidelines.

### Sections, handoff and arrow keys

`run_command` with `object.wrapInSection {ids?, name?}` (Wrap in new section: layers on the page or
in a section, with some room around them), `section.toggleContents {ids?, hidden?}` (a section
hiding its contents shows only its name and outline; its layers aren't drawn or hit, and the layers
panel dims them), `object.resizeToFit`. A frame or section marked `devStatus: readyForDev` or `completed`
turns "Changed" (`devChanged: true` in `get_node`) when a layer in it is edited, added or removed;
`dev.resolveChange {ids?, reason?}` clears the change, keeps its status and keeps the reason (`devNote`).
Frames in sections are top-level frames (flows can start there; `proto.flow.add`); a "Navigate to"
whose destination is a section shows the frame of it shown last in the presentation, else its
first.

`transform.nudge {dx, dy}` (arrow keys) moves auto layout children one place instead of nudging:
along the flow, to the previous/next row of a wrapping layout, to the neighbouring grid cell, and,
at the end of a flow or across a row's axis, into the neighbouring nested auto layout frame when the
frame around flows that way (a list of rows: Down moves an item into the row below).

### Keyboard shortcuts

The default shortcuts live in one table (`figcraft_engine::keymap`), grouped like the public shortcut
reference (Essential, Tools, View, Zoom, Text, Shape, Selection, Edit, Transform, Arrange,
Components, Prototype) with the macOS keys and, where they differ, the Windows/Linux keys (for
example Use as mask is ⌃⌘M on macOS and Ctrl+Alt+M elsewhere; Bring to front ⌥⌘] and
Ctrl+Shift+]). `list_commands` reports each command's first key for the platform the server runs
on; `key` resolves keys the way the canvas does. Commands behind keys:

- `object.opacityKeys {digits, ids?}`: the opacity number keys. One digit is tens of percent (`"0"`
  is 100%); two digits are the exact percentage (`"45"` is 45%, `"05"` is 5%), what typing two
  digits in quick succession does on the canvas.
- `view.zoomAt {x, y, out?, width?, height?}`: the zoom tool (hold Z on the canvas; Alt zooms out).
  A point zooms one step in (or out) keeping that page point in place; an area fills the view.
- `view.designPrototype` (`Shift+E`), `view.devMode` (`Shift+D`) and `view.leftSidebar`
  (`Shift+Cmd+\`) switch the right panel's tab or hide the left sidebar in the app (no-ops headless).
- `doc.nextTab` / `doc.previousTab` (`Ctrl+Tab` / `Ctrl+Shift+Tab`): the next or previous open file.
- Board tools (boards only): `tool.sticky` (`Q`), `tool.shape` (`B`), `tool.connector` (`X`),
  `tool.marker` (`M`), `tool.highlighter` (`U`), `tool.eraser` (`E`), `tool.tape` (`W`), `tool.stamp` (no key), `tool.codeBlock` (`` ` ``), and
  `board.nextSticky` (`Shift+Cmd/Ctrl+Enter`, also while typing in a sticky; on a mind map node it
  makes the node's next sibling) and `board.mindMapAdd` (`Cmd/Ctrl+Enter` on a mind map node, also
  while typing in one). Keys no design-file shortcut uses; on a design file they refuse. Holding `Y`
  over a board opens the stamp wheel in the app (`board.stamp` and `board.emote` do the same
  headless). Pressing an emote on the wheel and keeping the button down plays it again and again at
  the pointer, following it, until you let go.
- `view.pan {dx, dy, big?}`: the arrow keys with nothing selected (`key ArrowRight` does the same)
  pan the view by 64 screen pixels a step, 320 with `big` (Shift).
- `view.multiplayerCursors {on?}` (`Alt+Cmd+\`): show or hide others' cursors in a live session.
- `view.outlinesHiddenLayers {on?}` and `view.outlinesObjectBounds {on?}`: what outline mode
  (`view.outlines`, `view.outlinesSelection`) draws besides the shapes: hidden layers, and the box
  of every layer whose outline isn't its box (groups, text, ellipses, vectors). What they draw can
  be clicked (`pointer`) in outline mode. View settings of the file: no undo step.
- `view.panelWidths {left?, right?}`: the app's side panel widths in pixels (kept within their
  limits; without either, both go back to the default). A no-op headless.
- `view.autoHideNavBar {on?}` → `{on}`: the app's icon bar at the window's edge hides, and shows
  over the layers panel while the pointer is at that edge. A preference, kept for the next start;
  headless it only sets the preference.
- `component.hideWhenPublishing {ids?, on?}`: keep components or sets (those `ids`, or the layers
  given, are or are in; default the selection) out of the library the file publishes, or let them
  back in (`on: false`; without `on` it toggles). The sign of it is the name: hiding puts a `.`
  before it, showing takes the leading `.` and `_` away. Returns `{ids, hidden}`; one undo step.
- `component.multiEditVariants {on?}` → `{on}` (Alt+Shift+Cmd/Ctrl+M): edit matching layers in
  all variants. While on, an edit to a layer inside a variant also goes to the layer at the same
  name path in every other variant of its set: the same names from the variant down, and the same
  place among layers of the same name beside it. Variants without one are left alone. Only the
  fields the edit changed go over (a stroke weight leaves the stroke's alignment and dashes alone, a
  font size the letter spacing, a variable bound to one field the other bindings), and only those
  the matching layer has, whatever its type (auto layout only to frames, corner radii only where
  corners round, a corner style and one corner's radius only to rectangular layers; a radius rounds
  a vector's points; the radius field sets every corner, one corner's field or canvas handle leaves the others). A
  colour goes over whole, and so does a fill or stroke changed into another kind (a colour into a
  gradient); a fill or stroke list unlike the edited layer's (another length, a gradient where a
  colour was edited) takes the edited layer's list. A fill set this way takes the matching layer's
  fill off its variable and reaches every one of its characters. A variable bound or unbound goes
  to the same field, whichever name the matching layer binds it by, and each paint keeps its own
  opacity (a text's own character fills included). A variable bound again goes over too, though
  the edited layer had it already, and so does an unbinding where it had none; a binding goes only
  from the layers the command named, not from layers a new layer's `props` or a resize touched. A
  style applied to whole layers (`style.apply`, `library.applyStyle`, or a style property such as
  `fillStyle` set with `node.set`, `null` unlinking) is applied to each matching layer, its paints
  and what it unbinds included; a text style goes only from the text layers that took it whole, not
  from other layers in the selection. Styling characters or paragraphs stays in its variant: a
  `start`/`end` range (`text.style`, `style.apply`, `style.detach`, `node.set`), the selected
  characters of the text being edited (even all of them), or the paragraphs a list, direction or
  wrap command edits while editing; a text style applied so stays whole, paragraph spacing
  included, as do the variables such styling lets go of, and other commands' layer-wide fields
  still go over. Of text edited on the canvas or through `text.edit.*` only the typing goes over,
  into each matching text's own styled text: each changed span is replaced on its own, the new
  characters styled as where they land, and the characters both keep keep their styling and
  variables (only a variable bound to the text itself lets go). A library's style or variable
  counts once per layer that takes it, and a library variable unbound counts once per layer it
  leaves. A move or turn goes to each
  layer from where it is, along the parent's axes; a new size resizes each layer as the W and H
  fields do (an auto-width text or a hugging frame becomes fixed, a vector's path scales, children
  move by their constraints). Size and place that follow from something else stay each layer's
  own: new text, a vector's points edited (vector edit mode, path commands, a new `path`), a
  parent's resize,
  hugging or filling. The Scale tool and `transform.scale` don't copy fields: they scale each
  matching layer, with all that is in it, by the same factor, as they would if it was selected
  (its own size, text sizes, strokes, radii, effects, spacing and tiles, whatever the scaled layer
  has), and move it as the scaled layer moved (when it matches several selected layers, as the one
  in the first variant of the set). A layer that is selected and also in a match scales once and
  goes where the selection's pivot puts it. In an instance, a match and the selected layers in it
  keep their place, and a grid keeps its fixed tracks unless the instance scales. A match that is
  or holds an instance whose scale would leave 0.001 to 1000 stays as it is, and scaling a variant
  itself leaves the others as they are. It is the same undo step as the edit, for commands, canvas
  drags and resizes, and text typed on the
  canvas (the other variants take the text when the edit ends). A layer inside an instance takes
  only what an instance overrides (its fill, not its place). What changes the tree stays in its
  variant: adding, removing or reordering layers, detaching or swapping an instance, changing a
  layer's type, a vector's path, and file, version, branch, live-session and library commands
  (applying a library's style or variable to a layer, `library.applyStyle` and
  `library.bindVariable`, is an edit like any other and goes over). A
  mode of the file's window, never saved; without `on` it toggles.
- New files and pages: `file.new` gives its page the colour `#F5F5F5`. Only the app with its dark
  theme showing makes it `#1E1E1E`; headless sessions (the CLI, this server) have no theme.
  `page.add` gives the new page the current page's colour, wherever it runs. Text made with `text.create` or `node.create` is black whatever the page here; in the
  app (the control channel, `--attach`) it is white on a dark page unless `props` name a `fill`,
  as the Text tool (`pointer` with `tool.text`) makes it everywhere.
- `transform.rotationOrigin {on?}` (`Alt+R`): show or hide the selection's rotation origin handle
  (toggles without `on`); `transform.setRotationOrigin {x, y}` moves the origin (page coordinates),
  `{reset: true}` puts it back at the centre. Both return `{editing, moved, x, y}`. The corner
  rotation handles, a `rotation` set through `node.set` on the selection, Rotate 90°/180° and
  `transform.rotate` without `cx`/`cy` turn about it. It belongs to the selection, follows the layers
  as they move and turn, and is dropped when the selection changes; it isn't saved.
- `tool.place {tool?, x?, y?}`: what Enter does with a shape or frame tool chosen (`key Enter` does
  the same): makes what a click with the tool makes (100×100; lines 100 long; sections 400×300)
  centred on `x`, `y` (default the middle of the view), selects it and returns `{ids}`. One undo step.
- `text.listIndent` / `text.listOutdent` (`Cmd+]` / `Cmd+[` while editing text): the selected list
  items a level deeper or out, like Tab and Shift+Tab.
- `view.nextRegion` / `view.previousRegion` (`F6` / `Shift+F6`, live while editing text too): move
  the keyboard between the app's regions (toolbar, layers, canvas, properties). In the app, Tab and
  Shift+Tab then move between the region's controls, Enter or Space activate one, the arrows move
  along the toolbar and through the layer rows, and Escape returns to the canvas (no-ops headless).
- `object.rename {ids?}` without a `name` (`Cmd+R`, or `F2`): rename the layer inline in the app's
  layers panel, also from a layer row that has the keyboard; when the rename ends the row gets the
  keyboard back (Escape cancels it there). With several layers it opens the Rename layers dialog.
  Headless it changes nothing and leaves no undo step.
- `object.batchRename {ids?, find?, regex?, replace?, name?, start?}`: rename several layers in one
  step. `find` (plain text, or a regular expression with `regex: true`) has each match replaced by
  `replace`; `name` renames the whole name. Both take codes: `$&` the current name (the match when
  matching), `` $` `` and `$'` the text before and after the match, `$1`…`$9` groups, `$n` a number
  counting up from `start` (default 1), `$N` one counting down to it, `$nnn` padded to three digits,
  `$$` a dollar sign. Layers are numbered in stacking order, bottom first. Returns `{names}`.
- Pages: `page.add {name?}` (a name starting with `-` adds a divider: an empty page shown as a line
  in the pages list, never opened and holding no layers), `page.list` (each page's `divider`),
  `page.rename`, `page.move {id, index}`, `page.duplicate` ("Copy of …", after its source, with its colour,
  flows (starting at the copied frames), prototype settings and guides),
  `page.delete` (the last page that isn't a divider stays), `page.setOpening {id?}` (the page the
  file opens on for everyone who opens or joins it, the current page when none is named, a divider
  refused: a document change, so it syncs in a live session and undoes, #1817; the choice is saved
  with the file and opens it for everyone, whichever page the saver was on).
- `component.list`: each component's `folder` (the Assets panel's folders: its page, the frames
  holding it, then its name's slash parts) and `label` (the name on its tile).
- `component.map`: the design-system map. Each component not in a set and each component set (a
  variant counts as its set, so a variant nesting another of its set makes the set use itself),
  library copies included, sorted by name, with `uses` (the components and sets whose instances
  its layers hold, not counting layers of those nested instances unless swapped there),
  `usedBy`, and `missing` (`"description"`, `"docsUrl"`: the documentation it lacks; empty for
  library copies, which the file can't document). `designSystem.open` shows the same map in the
  Assets panel.
- `view.contextMenu` (`Shift+F10`): the selection's context menu, at its layer row when the layers
  panel has the keyboard (after F6 or a click on a row), else on the canvas below the selection; the
  menu takes the keyboard and gives it back when it closes (no-op headless).
- `select.area {x, y, width, height, add?, deep?}`: select what a marquee from `x, y` over that box
  (page units) would: the top-level layers it touches (a rotated shape by its outline); an empty
  frame on touch; any other frame or section only when the box covers it, otherwise the layers in it
  the box touches, except that once the box takes a frame whole, a partly covered frame comes whole
  too, and the frame the box starts in is selected only then (when the box also takes another
  top-level frame); `add` toggles like a Shift marquee, `deep` takes the layers
  wholly inside the box, nested ones too, like Cmd/Ctrl. Returns `{selection}`. Without a box (`F8` in the app) it draws one for the
  keyboard around the selection (or in the middle of the view): the arrows move it, Shift+arrows
  move its far corner (10 screen pixels a press), Enter selects (Shift+Enter adds, Cmd/Ctrl+Enter
  nested layers), Escape or a click drops it.
- `pref.wheelStepsFields {on?}`: the scroll wheel over the number field that has the keyboard steps
  its value as the arrow keys do (up adds, Shift the big step; a trackpad steps every 24 points);
  off by default, when the wheel only scrolls the panels. A field without the keyboard never takes
  the wheel (#286).
- `pref.importAssetsAsGroups {on?}` toggles importing SVG artwork as groups. It defaults to off.
- `pref.importAssetsAtZoom {on?}`: images and SVGs added with `file.import` (dropped, pasted or
  placed with a click in the window) and SVGs pasted to replace a layer take their own size on the screen at the current zoom (for a drop, the zoom when it was dropped) instead
  of on the canvas: a 200 px image is 400 px wide on the canvas at 50%. One that would take more than
  two thirds of the view's width or height is scaled down to that. One that `file.import` puts near the edge
  of the view is scaled down further so that all of it shows, but not below a tenth of the view. With `room: [w, h]`
  in canvas units, `file.import` fits such a file in that box instead of the room around its point; two thirds of
  the view stays the most. A given `width`, `drag` or
  `target` wins, and `image.place` never scales. Off by default (#4286).
- `pref.showNewMasks {on?}` makes new masks start with **Show mask** enabled. Defaults to off.
- `pref.shapeColorFromSelection {on?}`: New shapes use the selected layer's color (off by
  default). On, rectangles, ellipses, polygons and stars drawn or clicked with their tools take the
  top visible solid fill of the selected layer, over the default properties; with nothing selected,
  or no solid fill on the selection, they keep the default fill (grey, or the one Edit ▸ Set
  default properties set). The selected colour replaces the default fill's style link and variable
  bindings too. Shapes made by commands
  (`shape.rectangle`…) are unchanged (#3476). Returns `{on}`.
- `pref.liveDrag {on?}`: Redraw layers while dragging (on by default; Shift+Cmd/Ctrl+D in the
  app). Off, a move leaves the layers where they were on the canvas and moves only their selection
  outline, asking for no render until the release, when they are drawn at their new place; the
  document itself moves as before, so `node.get` and the result of a scripted drag are unchanged
  (#1569). Returns `{on}`.
- `pref.reduceMotion {on?}`: reduced motion (the interface's own animations off; the system's
  accessibility setting turns it on too). Prototype transitions still play.
- `pref.uiScale {scale?}`: how large the whole interface is drawn, relative to the system's display
  scale: 1 (the default) is the system's own size on every screen, 1.25 means 125 %, not 125; from
  0.75 to 3 (outside the range it stops at the nearest end; `"auto"` is 1). Omit `scale` to read it.
  The canvas zoom is separate. A window too small for a size above 100 % draws a smaller one until
  it is larger; the choice is kept. In the browser the interface always follows the browser's zoom.
- `pref.accentColor {color?}`: the interface's accent colour (selection outlines and handles,
  focus rings, active tools and toggles, primary buttons, selected rows and text selection; also
  Preferences ▸ Appearance ▸ Accent color). `color` is a preset name (`green`, the default, `blue`, `purple`,
  `orange`), `default`, or a hex colour (`#0D99FF`, `#08F`, with or without `#`); anything else is
  refused and the accent stays. The light and dark themes each derive readable shades of it.
  Collaborators' colours do not change. Kept in the preferences as `accent` (`#RRGGBB`; not saved
  for the default). Attached to an open window, this changes the desktop app's accent and it is
  saved with its preferences; a `--headless` server changes only its own session, and the choice
  is gone when that process exits. Omit `color` to read it. Returns `{color, preset}` (`preset` is null for a
  custom colour).
- `pref.toolForeground {color?}` reads or sets the Share label and active tool glyph colour.
  Supply `auto` for automatic contrast (the default), or an RGB hex colour in the same format as
  `pref.accentColor`. Returns `{color}` with `auto` or the normalized hex value.
- `pref.shortcut {id, keys?, reset?, replace?}`: a command's own keys (#2036), kept in the
  preferences: `keys` (`["Shift+Cmd+L"]`, the keymap's notation, Cmd being Ctrl on Windows and
  Linux; at most 4; `[]` for none) replace its default keys on every platform, and a command with
  no default key can get one; `reset: true` gives back the defaults. A key another command has is
  refused, the error naming that command, unless `replace: true` takes it from it. Escape, Tab, and
  the arrows, Space, Enter and digits without Cmd, Ctrl or Alt stay with the canvas and the panels.
  Returns `{id, keys, shown, default, custom}`; with neither `keys` nor `reset` it just reads them.
  Menus, tooltips, the Actions palette, the canvas, the control channel's `key` and MCP `key` use the
  new keys at once. `pref.shortcutsReset {}` puts every command's defaults back (`{reset}`: how many
  had their own).
- `pref.shortcutsExport {path?}`: the keys the user chose as a shortcuts file (#3182):
  `{format: "figcraft.shortcuts", version: 1, shortcuts: {<command id>: [keys]}}`, keys in
  `pref.shortcut`'s notation, `[]` for a command whose keys were taken away. Returns
  `{text, shortcuts}` (how many commands), or `{path, shortcuts}` when written to `path`.
- `pref.shortcutsImport {path | shortcuts}`: a shortcuts file (read from `path`, or the file itself
  as an object or JSON text; at most 1 MiB whichever way it comes) in place of the user's own keys: commands it doesn't
  name go back to their defaults, and a default key it gives another command is taken from the
  command that had it. Unknown commands, keys that don't parse or that the canvas keeps, a key two
  of its commands share (the first keeps it) and keys past the fourth are left out, each named in
  `warnings`; a command all of whose keys were left out keeps its defaults. A file that isn't a
  shortcuts file, or is of a later version, is refused and changes nothing. Returns
  `{shortcuts, warnings}`.
- `pref.autoSave {on?}`: files that have a path save themselves a few seconds after they change
  (off by default; the desktop app's timer does it, so scripts still call `file.save`).
- `pref.startOnHome {on?}`: the desktop app starts on the Home screen instead of reopening the
  windows and tabs open when it last quit (off by default; with nothing to reopen it starts on the
  Home screen too; files named on the command line still open, and with nothing open `--control`
  starts in a new file, so control callers have a document). The Home screen then offers Restore
  last session.
- `pref.keepUnsaved {on?}`: quitting the desktop app doesn't ask about unsaved changes: the files
  that have them are kept as recovery copies and open again, still unsaved, at the next start (off
  by default; a file that has a path comes back as that file, in its own tab, and saving writes
  there; when another app wrote to the file since the document last read or saved it, the save
  refuses to replace that until asked, as it would have before the quit). The copies are written first: when one can't be (a full disk, a folder it can't
  write to) the quit asks as usual, so nothing is lost without an answer. Closing a window that
  isn't the last still asks, and so does a quit when the app can't keep recovery copies
  (Preferences then says so). The message at the next start says the files are from the app's
  last run, whether it quit or stopped unexpectedly.
- `pref.followSpotlight {on?}`: someone starting a spotlight in a live session takes your view and
  page along (on by default). Off, your view and page stay where they are; the spotlight still
  shows (`spotlight` in `collab.peers`, the canvas banner) and `collab.follow {client}` or the
  banner's Follow follows it by hand (that follow ends with the spotlight, or when someone else's
  spotlight takes over); a follow of the presenter you had before their spotlight started outlasts
  it. A value of `on` that isn't on or off is refused and changes nothing. The
  browser keeps the setting across reloads.
- `session.restore {session?}`: opens the windows and tabs the desktop app was left with again. Without
  `session` it restores the last run's session when this run started without it (else the one kept
  with the preferences); with one, `{windows: [{tabs: [{path, branch?} | {server, file}, page?,
  view?: [cx, cy, zoom]], front?, rect?, scale?, maximized?, fullscreen?}]}` (`rect` in the
  points of the window's screen, `scale` that screen's pixels a point), those tabs open in that order
  with their page and view. Returns `{windows, opened, joining (your online files on their way from
  their servers), missing (names of files that are gone)}`; a file open already is used as it is.
  Headless there are no windows and no preferences file, so pass `session`: every window's tabs open
  in the one session, and the first window's front tab is the active document. Attached,
  `inspect_ui` reports the kept session as `session.saved`.
- `pref.language {language: system|en|bs|cs|ru|es|es-419|fr|de|pt-BR|ja|ka|ko|sv|vi|zh-Hans|zh-Hant|…}`: the app's interface language, applied live ("system":
  the OS or browser language; a language without a catalog shows English). Command ids, labels and
  every result stay English.

### Editing vectors

`vector.create {path | points}` makes the layer's box from the geometry; `width`/`height` scale
the geometry to the size asked for (with both, each side independently; with one, the other keeps
its proportion). A path or point set that draws nothing is refused instead of making an invisible
0×0 layer, as is a size on an axis the geometry has none of (except 0, such as a horizontal line's
height) and a size of 0 or less on an axis it has, which would flatten it.

`node.set {path}` (or `set_properties`) replaces a vector's geometry with new SVG path data and
keeps the layer: its id, name, place in the layer list, paints, effects, styles, variable bindings
and constraints. The path is read as `vector.create` reads it, and `width`/`height` in the same call
scale it the same way. The path's own box goes at the layer's current x/y (rotation and flips
stay); with `x`/`y` in the same call it goes at `x` + its left edge and `y` + its top, as
`vector.create` places it. Points' own settings (per-point corner radius, caps, joins) go with the
old geometry. On several layers, layers that aren't vectors are skipped with a warning; on a
single one, or when none is a vector, the call is refused (convert shapes with
`vector.edit.begin` or Flatten first). A layer inside an instance is refused too: its geometry
comes from its main component, so edit that or detach the instance. Undo brings the old path back.

Vector edit mode is driven with `run_command` (or `pointer`/`key` for gestures):
`vector.edit.begin {id? | ids?}` (default the selection; converts shapes to vectors; several layers
are edited at once, the first active; `key` Enter with shapes selected does the same),
`vector.edit.state` (page-space overlay of the active layer, its local network, each point's handle
mirroring, the width points, `layers` (every edited layer, the active first), `others` (the other
layers' selected points and segments) and `handles` (the selected Bezier handles as
`[segment, start]`)), `vector.edit.tool {tool: move|pen|bend|paint|lasso|cut|eraser|width}`,
`vector.edit.select {vertices?, segments?, handles?: [[segment, start], ...], id? (an edited layer,
made active), add?}`, `vector.edit.selectIsland` (every point connected to a selected point or segment),
`vector.edit.selectAll` (every edited layer's points), `vector.edit.moveVertices`,
`vector.edit.nudge`, `vector.edit.position {x?, y?}`, `vector.edit.setHandle`, `vector.edit.mirroring
{mode: none|angle|angleAndLength}`, `vector.edit.smooth {smooth?}`, `vector.edit.bend`,
`vector.edit.addVertex`, `vector.edit.connect {a, b}`, `vector.edit.pen {x, y, dx?, dy?}` (continues
from the pen's open end; clicking a point connects or branches), `vector.edit.penEnd`,
`vector.edit.paint {x, y} | {points}` (paint bucket: fills or unfills the closed area under a page
point; with `points`, the areas under the rest go the way the first went, like a drag), `fill.set`,
`fill.add`, `fill.remove`, `fill.move` and `fill.paste` on the edited layer while regions are
selected (`vector.edit.select {regions}`), which edit those regions' own fills and leave the
layer's (`regions: [index, ...]` names them on any vector layer; `fill.copy` copies the selected
regions' paint),
`vector.edit.cut {segment, t} | {vertex} | {from: [x, y], to: [x, y]}` (the last cuts every path the
page line crosses; parts that come apart move to layers of their own above, listed in `layers`),
`vector.edit.erase {points, radius?}` (the eraser),
`vector.edit.lasso {points}`, `vector.edit.delete`,
`vector.deleteHeal`, `vector.join` / `vector.smoothJoin` (join the selected points while editing),
`vector.edit.cornerRadius` (rounds the selected sharp points, next to straight or curved segments: a
curve is cut where the arc meets it and keeps the rest of its shape; drawn and exported;
`node.set {cornerRadius}` on a vector rounds every point, and on a boolean group every sharp corner of its result, while its layers keep their own radius), `vector.edit.strokeCap {cap, vertices?}`
and `vector.edit.strokeJoin {join, vertices?}` (the stroke's cap where it ends at these points and
its join where it turns there, `null` for the layer's; drawn, exported and outlined, on
variable-width strokes too, scaled to the width at the point; dashed and brush strokes keep the
layer's),
`vector.edit.moveHandles {dx, dy, handles?}` (moves the selected handles by a page offset),
`vector.edit.end`. Point indices refer to `network.vertices` in `vector.edit.state`; local
coordinates are the layer's own.

Several layers at once: with more than one layer in edit mode, a press on another layer's point,
handle or segment makes it the active layer; Shift-click and marquee or lasso select points in any of
them; dragging a selected point, the arrows, Delete, `vector.edit.nudge`, `vector.edit.moveVertices`,
`vector.edit.delete`, `vector.deleteHeal`, `vector.edit.mirroring`, `vector.edit.smooth`,
`vector.edit.cornerRadius`, `vector.edit.strokeCap` and `vector.edit.strokeJoin` reach every layer's
selected points in one undo step (a `vertices` list names points of the active layer only). The pen,
bend, paint bucket, cut, eraser, join, position and the transform box work in the active layer; the
box hides while points are selected in more than one layer. Shift-click Bezier handles to select
several; dragging one drags them all.

The Pen tool outside edit mode: clicking the path's first point closes it; clicking another of its
own points (not the last) connects there and ends the path; with an open vector selected, a click on
one of its end points continues that path in edit mode.
`vector.deleteHeal` fits the healed curve through where the deleted point was, keeping the
neighbours' tangents. With `pointer`, the Paint bucket and Cut tools also drag (across areas to
paint, across paths to divide), one undo step each; `shift` on a selected point at a corner of the
points' box takes it out of the selection on a click and scales in proportion on a drag.

The selected points' transform box: `vector.edit.bounds` (`{x, y, width, height, corners,
points}`: the box in the vector's axes, `x`/`y` in the parent's coordinates like the Position
fields), `vector.edit.resize {width?, height?, center?}` (keeps the top-left unless `center`),
`vector.edit.rotate {angle, cx?, cy?}` (degrees counter-clockwise about the box centre or a page
pivot), `vector.edit.transform {matrix: [a, b, c, d, e, f], vertices?}` (any page-space affine).
While points are selected, `object.flipH` / `object.flipV` and the 90°/180° rotations act on them.
On the canvas (`pointer`), dragging points, handles and pen clicks snap to other points and segment
midpoints (this vector's and other vectors'), the usual layer targets and the pixel grid; `cmd`
held while dragging turns the object snapping off.

Dash caps: `node.set {dashCap}` takes `none`, `round` or `square` for both ends of every dash of a
dashed stroke, and `null` clears it (dashes then take `startCap` and `endCap`, the default).
Points' own caps and joins (`vector.edit.strokeCap`, `vector.edit.strokeJoin`) apply to dashed
strokes too: a dash running through a point draws that point's join there, and a dash at the start
or end of an open path takes that point's cap; every other dash end keeps the dash cap.

Variable width strokes: `stroke.widthProfile {ids?, preset?: uniform|wedge|taper|eye|rounded|pinch,
points?: [[t, scale], ...]}` (also `node.set {widthProfile}`; `t` runs 0–1 along each subpath by
length, `scale` multiplies the stroke weight, widths in between are interpolated smoothly; no
preset or points = uniform). While editing, the Variable width tool (`width`, ⇧W) drags width
points: `vector.edit.widthPoint {t, width? (px) | scale?}` adds one, `{index, t?, width? | scale?}`
moves or resizes it, `{action: "remove", index}` deletes it. Rendering, PNG/SVG/PDF export and
`vector.outlineStroke` follow the profile.

One-sided widths: a width point can be wider on one side of the path than the other (left and
right looking along the path, y down). Points are `[t, left, right]` (or `{t, left, right}`) where
each side's scale is what `scale` would be with both sides that wide, so `[t, s]` equals
`[t, s, s]`; `get_node` reports one-sided points that way. `vector.edit.widthPoint {index, side:
left|right, width? | scale?}` changes one side (`width`: the distance from the centre line to that
edge; with `t` it adds a point keeping the other side as it is); a width without `side` makes the
point symmetric again. With `pointer`, `alt: true` while dragging a handle (or the path) changes
that side only; `vector.edit.state` lists `widthPoints` with both handle positions (`sides`:
right, left) and `oneSided`.

### Prototypes

A Navigate destination is a node ID anywhere in the open document. Use `page.list` and
`get_node` to distinguish equally named frames. In a CLI script or through MCP's
`run_command`, use the same IDs even if the editor is showing a different page.

- Add a click from layer 12 to frame 37 with `proto.interaction.add {"id":12,"dest":37}`.
  Keep the returned `index` (0 in this example).
- Inspect `interactions[0].actions[0].dest` on the source with `get_node` or `node.get {"id":12}`.
- Retarget just that action with `proto.action.set {"id":12,"index":0,"path":[0],"action":{"type":"navigate","dest":45}}`.
- Remove the interaction with `proto.interaction.remove {"id":12,"index":0}`.

The player keeps the starting page's device, background and responsive sizing across pages.
Back follows the same history. Preview only moves the editor along with playback when Follow
is enabled. To reveal a destination explicitly, run `page.select` with its page ID,
`select.set` with the frame in `ids`, then `view.zoomSelection`.

Interactions are `proto.interaction.add` / `set` / `remove` / `clear` (a navigate action can keep
the scroll position with `preserveScroll: true`; `{type: "scrollTo", dest, offset?: [x, y]}` stops
the layer that far from the top-left of the innermost frame scrolling it, e.g. below a fixed
header; `delayMs` makes a mouse enter, leave, down or up trigger wait before it acts;
`{type: "openOverlay", dest, position: "manual", offset?: [x, y]}` puts the overlay that far from
the top-left of the layer that opens it, and right below that layer without an offset;
`anchor: "triggerInside" | "triggerOutside"` measures any other position on the layer that opens
the overlay instead of the screen, so `{position: "bottomLeft", anchor: "triggerOutside"}` opens a
dropdown right under its button, left edges lined up; Figma has no such setting, and `.fig` export
writes it as a manual offset). A key trigger takes a key or a combination (`{type: "keyPress", key: "Shift+K"}`; Ctrl,
Alt, Shift and Cmd, all held and no others) or a controller button (`key: "Gamepad A"`; `Gamepad`
followed by `A`, `B`, `X`, `Y`, `LB`, `RB`, `LT`, `RT`, `View`, `Menu`, `LS`, `RS`, `Up`, `Down`,
`Left`, `Right` or `Home`: the standard layout, face buttons by position), which the player reads
from controllers on Windows and in the browser and which the control channel presses with
`ui.input {events: [{gamepad: "A"}]}`. `{type: "keyRelease", key}` takes the same keys and fires
as the key or button comes back up. On either, `delayMs` is a hold time (up to 600000): a press
fires once the key has been held that long (letting go sooner cancels it) and a release only when
it was held at least that long; without one, a press fires as the key goes down and a release
whenever it comes up. `ui.input` holds a key or button down with `pressed: true` and lets it go
with `pressed: false` (`{gamepad: "A", pressed: true}`). Widgets react to clicks in the player, on its own copy of
the file (see [plugins.md](plugins.md)). In the player, an "on drag" trigger with a move, push
or slide animation starts only for a drag that way, and the animation follows the pointer until it
lets go; spring easings play until they settle (their duration follows from the spring, not
`durationMs`); an overlay's after-delay timer starts when it opens; instances of a component play
the interactions on the variant they show unless they have their own for that trigger; fixed
layers draw above the content scrolling under them. Variable actions: `{type: "setVariable",
variable, value}` sets a value, or with `expr` an expression computed when it runs;
`{type: "setVariableMode", collection, mode}` switches a collection's mode for the prototype (ids or
names; modes chosen on layers inside the screen still win); `{type: "conditional", blocks:
[{condition?, actions}]}` runs the first block whose condition holds (a block without one is the
"else"). Videos: `{type: "video", dest, op, secs?}` plays the video of layer `dest` (`op`: `playPause`,
`play`, `pause`, `muteUnmute`, `mute`, `unmute`, `skipForward`, `skipBackward` or `skipTo`; `secs`,
0–86400, is how far a skip goes or where `skipTo` goes), and the triggers `{type: "afterVideoEnds"}`
and `{type: "videoTime", secs}` fire on a layer with a video fill as its video comes round (each
time round when it loops). `proto.videoPlayback {ids?, index?, autoplay?, loop?, mute?}` sets a video
fill's playback (all on by default) and answers `{autoplay, loop, mute, sound: false, note}`:
FigCraft plays videos without sound, so mute is state only. Without `index` it sets every video
fill of the layers and reads the first; `index`, the fill's place among the layer's fills as the
`fill.*` commands count it, sets or reads only that fill and is refused when it isn't a video fill.
The presenter's `ui.inspect` lists the video fills on screen under `videos` (`id`, `fill`, `time`,
`playing`, `muted`). A page's Motion timeline (keyframes and clips, `motion.*`) plays in the
presenter and the preview pane on the player's copy, from when a screen shows (an overlay's from
when it opens), stepping at the timeline's fps and starting over when it loops (else holding its
end); showing another screen leaves it, and the file never changes. `ui.inspect` lists them under
`timelines` (`root`, `timeMs`, `loop`). Expressions are `{value: {type: number|string|boolean|color|alias, value}}` (`alias` reads
a variable) or `{op: {op, args}}` with `add` (text joins when a string is involved), `subtract`,
`multiply`, `divide`, `equals`, `notEqual`, `less`, `lessOrEqual`, `greater`, `greaterOrEqual`,
`and`, `or`, `not` and `negate`; `{inMode: {variable, mode}}` reads a variable's value in one mode
of its collection whichever mode is chosen, and `{mode: {collection}}` gives the name of the mode a
collection is in where the interaction runs (as text; it follows set variable mode actions).
Variables, collections and modes may be given by name; they are stored by id.
An interaction's timing can come from variables: `proto.interaction.bind {id?, index, field, variable}`
binds `duration` or `delay` (the delay or hold time) to a number variable, in milliseconds, or
`easing` to an easing variable (`variable.create {type: "easing"}`, values written as an
interaction's `easing`); `variable: null` unbinds. The interaction takes the variable's value in the
modes of the layer that holds it, an instance's inherited interactions in the instance's, so a mode
chosen on a frame or switched by a set variable mode action re-times the animation the player plays.
A duration, delay or easing given to `proto.interaction.set` replaces its variable, and deleting or
unbinding a variable keeps the value it gave. In the app, the interaction editor's easing menu,
duration and delay fields take a variable from the variable button that shows on hover; the bound
variable's chip stands in for the field (click it to pick another or detach it). `.fig`, Penpot and
HTML prototype exports write the values of the current modes and say so (Penpot names, per field,
whether it was written, approximated or left out); `variable.export` leaves easing variables out in
every format and names each in `warnings`.
`proto.evaluate {expression | expr, id?}` computes an expression without changing anything, with
variables in the modes where layer `id`'s interaction would run (default: the default modes) →
`{value, type, text}`; it fails with what's wrong, like the interaction commands. Expressions can also
be written as text: `expression: "count + 1"`
on a set variable action, or `expression: "count >= 3 and not done"` on a conditional block, in
place of `expr` / `condition` (variables by name, `{name}` for any name; numbers, `"text"`,
`true` / `false`, `#RRGGBB`; `or` / `||`, `and` / `&&`, `not` / `!`, `==` (or `=`), `!=`, `<`,
`<=`, `>`, `>=`, `+` (joins text), `-`, `*`, `/` and brackets; `accent[Dark]` for a variable's
value in a mode, `mode(Theme) == "Dark"` for a collection's current mode, names with brackets or
spaces at their ends in quotes). Text expressions are checked: a
condition must give true or false and a set variable's expression a value the variable can hold,
otherwise the command fails with what's wrong (`Something is missing at the end`, `No variable
\`x\``, `Can't compare a number with text`). Single actions, also inside conditionals, are edited
with `proto.action.add {id?, index, path?, action}` (→ `{path}`), `proto.action.set {index, path,
action}`, `proto.action.remove {index, path}` and `proto.action.move {index, path, to}`, where
`index` is the interaction and `path` the action: `[i]` the interaction's action `i`, `[i, b, j]`
action `j` of block `b` of the conditional action `i`, and so on (for `add`, where it goes:
`[i, b, n]` appends to a block with `n` actions; default: after the last action). A conditional's
blocks: `proto.conditional.addBlock {index, path, else?, expression? | condition?}` adds an else if
(before the else; by default the first boolean variable equal to its value) or with `else: true`
the else, `proto.conditional.setCondition {index, path, block, expression | condition}` and
`proto.conditional.removeBlock {index, path, block}` (removing the if when only an else is left
removes the whole conditional). Every one is an undo step and applies to all `ids` given (layers
with the same interactions). The first wire between two screens of a page that are in no prototype
yet (no flow starts at either and no wire leads to or from either) starts a flow at the source
screen, named `Flow N`, in the same undo step; it comes from any interaction or action edit that
makes that wire, and `proto.interaction.add` answers it as `flow {name, start}`. `proto.flow.add`
keeps a flow that already starts at its frame, name and all, so to name that flow add it before
wiring (`proto.flow.add {start: A, name: "Main flow"}`, then wire A to B) or rename the automatic
start afterwards (`proto.flow.rename {start: A, name: "Main flow"}`); the page's flows are in
`inspect_document` under `flows`. Flows `proto.flow.add` / `rename` / `remove`,
and the device, its rotation and the background `proto.settings {page?, device?, background?,
rotation?, color?, width?, height?, responsive?}` (`page`: another page of the file by id, changed
without the page on screen or the selection moving; default the page on screen; `None`, `iPhone 16`, `iPhone 16 Pro Max`,
`Android Compact`, `iPad mini`, `MacBook Air`, `Desktop` or `Custom size`, in any case; another
name is an error that lists the devices, and nothing changes; `rotation` `portrait` or
`landscape`, which turns phones and tablets; `color` one of the device's colours by name, e.g.
`Black`, `White`, `Pink`, `Teal`, `Blue` for the iPhone 16 (an error lists them), `""` for the
default; `width` / `height` set the custom size's screen, 1–10000 points, and pick `Custom size`,
which is a bare screen without a body). Every call answers the page's settings as they are after
it, so `proto.settings {}` reads them: `{device, background, rotation, color (the colour shown, null
without a body), screen ({width, height} as presented, null without a device), customSize,
responsive}`. On a device the presented frame is sized to the device's
screen: a frame bigger than the screen scrolls through its whole size whatever its `overflow`, content
past the frame's own edges scrolls only as its `overflow` allows (else it's clipped), and `fixed`
layers stay on screen (pinned to the edges their constraints name). With `responsive: true` (saved
in the file) the presented frame is instead resized to the device's screen, or without a device to
the presenter's window at 100%, and its constraints and auto layout respond as when it is resized
in the editor (an axis it hugs keeps hugging its content); the file's frames don't change. `proto.present {start?, link?, window?}` plays the prototype full-window (`link`: a prototype link, `figcraft://present/<frame id>`, as `proto.link {start?}` gives it and Cmd/Ctrl+L in the presenter, or over the preview pane or in its own window, copies it for the frame on screen; `window: true`, or Options ▸ Open in new window in a presentation tab, plays it in an OS window of its own beside the editor, which stays usable: the window keeps the presenter's bar, navigation, device and input, follows edits to its file and `proto.presentOptions`, saves a device or size picked in it to its own file whichever file is in front, and comments on its own file with a thread and draft of its own, apart from the editor's; controller buttons go to whichever window has the focus; closing it, Close, Escape or closing its file ends the presentation; `ui.inspect` reports its player as `presentWindow`; the browser build presents in a tab instead and says so) and `proto.preview
{start?, window?, follow?}` in a resizable pane over the canvas that follows edits live (`follow: true`,
off by default, has the editor select and show each screen the prototype reaches; `window: true`, or
the pane's pop-out button, shows it in an OS window of its own that can go on another screen;
closing that window puts it back over the canvas; the browser build keeps it in the page); `proto.closePreview` closes
it. `proto.presentOptions {scale?, deviceFrame?, hotspotHints?, inspect?, hideUi?}` sets how the
full-window presenter sizes the prototype (`fit` scales it down to fit, `fitWidth` fills the width,
`fill` covers the window, `actual` shows it at 100%; what overflows pans), whether it draws the
device, whether a click where nothing reacts briefly flashes the screen's hotspots (the layers with
interactions, on by default; also in the presenter's Options menu) and whether its Inspect panel
shows the size, colours and typography of the layer under the pointer (also the Inspect button in
its bar); the options are kept for later presentations (in the presenter Z cycles them and R
restarts). An Open link to an `http` or `https` address first shows a notice that the link leaves
the prototype, with Open link, Cancel and "Don't show this again" (an `openUrl` action with
`openInNewTab: false` then opens in the web build's own tab, leaving the prototype; the desktop app
opens the browser either way); `proto.linkNotice {show?}`
turns the notice on (the default) or off, kept with the desktop app's preferences (the web build
keeps it until the page reloads). The player's state is
in `inspect_ui` (`presenter`, `preview`: screen, scroll, `scale`, `zoom`, `pan`, the screen's
`hotspots` and whether they are flashing, the `inspected` layer) when attached, and
`ui.set {presentScroll: [x, y]}` scrolls its screen (see [control-protocol.md](control-protocol.md)).
The presenter's Options menu offers Responsive next to the size options (without a device) or
Responsive / Fixed size (on one), the same `proto.settings {responsive}`; its flow picker lists each
flow with its description. A description marked formatted (`proto.flow.rename {formatted: true}`,
the Prototype panel's Format description box; a new flow starts formatted, and editing the
description keeps its mode) is Markdown: its
`**bold**`, `*italics*`, numbered and bulleted lists and `[links](https://…)` show formatted in the
picker, and only an `https` link to a host opens (through the same notice as a prototype's own
links). Any other description, such as one from an older file, shows exactly as written.

### Motion audio

Each page's Motion timeline can carry sound. Drop a sound file (WAV, AIFF, MP3, AAC or ALAC in
M4A, Opus, Ogg Vorbis; at most 10 minutes) on the open timeline and it becomes an audio track
starting where it was let go. Its row, below the layers, shows the file's name, its volume (a
percentage field) and its waveform: drag the middle of the bar to move the track in time, drag an
end to trim the part of the file that plays, and press Delete with the track picked to remove it.
Each edit is one undo step, and a duplicated page keeps its tracks. The file is kept in the document
exactly as it was given and goes with the last track that uses it.

The tracks play with the preview in the desktop app on Windows and macOS, and the sound keeps the
playhead with it. Elsewhere they keep their place and timing but are silent, and the row says so:
"Silent in this build" (Linux and FreeBSD), "Silent in the browser" (the web build, which can't
add sound files either) or "Silent: no sound output" (no output device, or it stopped). A file
that can't be decoded says "Can't be played", as does one that doesn't fit in the memory the preview
keeps for decoded sound (256 MiB, about 11 minutes of 48 kHz sound across a page's tracks); it
plays once deleting other tracks makes room. The MP4 and WebM exports carry the tracks' sound,
mixed the same way (see Motion as video and Motion as WebM video above); the desktop builds only.

`motion.audio {path | data, name?, page?, start?}` adds a track (`data` is base64; `page` is the
current page when left out; `start` in ms), `motion.audioUpdate {id, page?, start?, trimIn?,
trimOut?, volume?}` edits one (times in ms of the timeline and of the file, `volume` 0–1; values
are kept inside the file), and `motion.audioDelete {id, page?}` removes one. Each returns the track
as it now is (or `removed`). A track that ends past the timeline lengthens it to the track's end,
up to the longest timeline (10 minutes), and one moved further starts early enough to end there.
`id` is a whole number; anything else is refused.

### Local libraries

A `.figcraft` file can be published as a library and used from other files (library files here;
libraries kept on a `figcraft-server` for a team: [Team libraries](#team-libraries); the browser
build has no file system, so there the commands that read library files return an error).

- **Publish** (in the library file): `library.publish {description?, include?, exclude?}` publishes
  the file's components, component sets, styles and variable collections as a new version (by
  default everything except names starting with `.` or `_`, or what the last publish offered;
  `include`/`exclude` take component ids and style or collection ids or names). An `include` that
  leaves out an asset the last version offered is refused, naming it, unless `exclude` names it too:
  `exclude` is how an asset stops being offered. A collection comes
  with its variables (values per mode, aliases, scopes), except those hidden from publishing
  (`variable.update {variable, hiddenFromPublishing: true}`). Components, styles and variables that
  published assets use (a component's bound variables, a variable's alias targets) come along,
  unoffered. Each asset keeps the version it last changed in; publishing with no changes is refused.
  To publish branch edits, merge them with `branch.merge`, then run `library.publish` from the main
  tab. Save the file (`file.save`) so other files see the new version.
- **Enable**: `library.add {path}` / `library.remove {id}` (id, name or path) / `library.list
  {assets?}` (versions, pending updates, errors; with `assets: true` each library's components,
  styles, variable collections (with their modes) and variables, and what this file can publish). Libraries are read read-only with size limits, and read
  again when the file changes.
- **Use**: `library.place {library, component, x?, y?}` (a component, set or variant by id or name;
  page point, default the view's centre) copies the component, with the components and styles it
  uses, into the file as a read-only main component and places an instance; `library.import
  {library, component}` only copies it (then `instance.create`, `instance.swap`…);
  `library.swapAt {library, component, x, y, nested?}` copies it and swaps the instance at that page point to
  it (as `instance.swapAt`, below).
  `library.applyStyle {library, style, ids?, target?}` copies a style in (linked, read-only) and
  applies it. Instances of library components behave like any instance: overrides, properties,
  variants, swap, reset, detach. Library components keep their variable bindings and explicit modes
  (bound to copies of the library's variables).
- **Library variables**: `library.bindVariable {library, variable, field, ids?}` copies a published
  variable in (linked, read-only, with the variables it aliases and its collection) and binds it
  like `variable.bind`; `library.aliasVariable {library, alias, variable, mode?}` makes a local
  variable's value an alias of a library variable; `library.setVariableMode {library, collection,
  mode, ids?}` sets a library collection's mode on frames (the page when no ids are given; the
Design panel's Variable modes section lists enabled libraries' collections under the library's
name and sets them this way);
  `library.importVariable {library, variable}` only copies it (then `variable.bind`, `variable.set
  {value: {alias}}`). The copies render without the library file. Editing the copies (library
  components, styles, variables or collections) is refused; edit the library file and publish.
- **Extended collections**: `library.extendCollection {library, collection, name?}` → `{id}` makes
  a collection of this file (default name "<name> (extended)") with the library collection's modes
  and one inheriting variable per variable of it. `variable.set` on an inheriting variable
  overrides its value in that mode (the variable lists it in `overrides`);
  `variable.resetOverride {variable, mode?}` goes back to the inherited value (every mode when
  `mode` is left out). Variables of its own come from `variable.create`. Modes, and the names,
  descriptions and scopes of inheriting variables, come from the library collection (editing,
  adding or deleting them is refused); accepting library updates brings new values (overrides
  stay), renames and new variables. A variable the library adds to the extended collection is an update of its own
  (`library.updates` lists it without an `id`, it has no copy yet). A library collection that is
  itself an extended collection can be extended again: the chain follows as each file accepts
  its library's updates. A collection of this file extends too:
  `variable.extendCollection {collection, name?}` → `{id}` does the same with a collection of this
  file (an extended one included), and the extension follows its edits at once (values, new
  variables and modes, renames). The Variables editor offers Extend collection on a collection's
  row (this file's or a library's) and marks overridden values, with a reset button.
- **Update**: `library.updates` lists pending components, styles, variable collections and variables
  under each library's name, version and release `description`. Reading it leaves the updates pending.
  Pass each row’s opaque `release` token to `library.acceptUpdates` as `{"ids":{"library-id":"<release>"}}`.
  A stale token leaves all updates pending, even after a same-version republish.
  A numeric value checks only the version. An array of ids accepts the latest
  revisions of those libraries. Omitting `ids` accepts updates from all enabled libraries.
  Instance overrides are kept, and bound layers, aliases and explicit modes follow the updated values.
- **Paste between files**: instances copied from another open file (`edit.copy` there, `edit.paste`
  here) follow their mains: library components join (or bring along) this file's copies of the
  same library, components the other file publishes as a library are used from it (and that
  library is enabled when the other file is saved), and other mains stay behind: the instance shows
  a missing main (`component.restoreMain` makes it a main here).
  A main component copied from a file that publishes it as a library pastes as an instance of
  it from that library (enabled the same way); a main that library doesn't offer pastes as a copy.

### Team libraries

A file kept on a `figcraft-server` ([`server.md`](server.md#team-libraries)) can hold a library that
other files use through one of its share links. Each call waits for the server (a few seconds at
most when it can't be reached).

- `library.publishToServer {server?, key?, description?, include?, exclude?}` refuses requests from
  a branch tab before uploading anything. Merge the edits with `branch.merge`, then publish from
  the main tab. This publishes the next library version the server keeps under the file (selection and
  per-asset versions as `library.publish`, following the server's version): `server` is an edit
  link of the file, or omit it while the document is in a live session on a server with edit
  access; with the server's address and key (`ws://host:47900/?key=…`, or `key`) the document is
  kept there as a new file first and the result has its `file`, `edit` and `view` links. A view
  link is refused. The document itself doesn't change (nothing to undo).
- `library.add {path: <share link>}` enables it (a view link is enough; the file's team-list link,
  `figcraft://join?…&file=…&team=1`, works too: the server is asked for the file's link each time,
  so the document keeps no token, #2434); then `library.place`,
  `library.applyStyle`, `library.bindVariable`… work as for library files. `library.list` and
  `library.updates` ask the server for a newer version first (`"server": true` in the listing);
  `library.acceptUpdates` takes it, overrides kept. The app's own background checks ask only about
  team libraries added (`library.add`) or checked (`library.check {library?}`) on this computer,
  so opening a file that names another one contacts nothing (#1097).
- `library.usage {library?, days?}` → `{id, name, assetsKnown, assetActionsKnown, styles [{id, name, type, layers, files, insertions, detachments}], variables [{id, name, collection, layers, files, insertions, detachments}], instances, detached, detachesKnown, days,
  insertions, detachments, actionsKnown, weeks: [{week, insertions, detachments}], files: [{name,
  updated, instances, detached}], components: [{id, name, instances, files, detached, insertions,
  detachments}]}`: what the files using it reported (each fetch reports the asking document's name
  and its instances per component; then its detached and inserted instances per component;
  `detached` adds up every detach, `detachesKnown` is false from a server that doesn't keep them).
  `insertions` and `detachments` count the weeks that overlap the last `days` (1–365, default 30;
  `week` is the week's Monday, seconds since 1970 UTC, and a week is listed only when something
  happened in it). Placing, pasting or duplicating an instance counts once for its component.
  Swapping credits the replacement component. Adding content to an instance slot credits the
  components added there. Instances nested inside another instance count with their parent.
  `actionsKnown` is false from a server that doesn't keep weeks. Every published component,
  style and variable is listed, one nobody reported using with zeros; from a server that keeps
  no style and variable reports (`assetsKnown` false) their `layers` and `files` are
  `null`, unknown rather than zero. `library` is an
  enabled team library; omit it for the active document's own library on its server.
- `library.swap {from, to}` (any two enabled libraries, files or team; `from` may also be the id of
  a removed library listed under `missing` in `library.list`). The Assets panel's Libraries view
  groups retained copies by missing library ID and offers enabled replacements. The list includes
  unused copies awaiting cleanup. When recovering a missing source, unmatched instances and their
  mains keep their original style and variable links. The command re-points each matching instance,
  style and variable copied from `from` to the published asset of the same name in `to` (variants
  by name in their set, styles by name and type, variables by collection, name and type, modes by
  name), keeping overrides; one undo step → `{components, styles, variables, unmatched: [names
  still from `from`, including this file's collections that extend one of its collections],
  dropped: [`from`'s copies nothing used before the swap, which it removed rather than moved: a
  component imported but not placed, or whose instances were deleted; a variable imported but not
  bound], removed (nothing of `from` was left, so it was removed)}`.
- `library.relink {library? (an enabled library; all of them when omitted)}` links the frames a REST
  import made of instances of library components: each keeps its component's library key, and
  becomes an instance of the component with that key in the library (published from a REST import
  of the library file, which keeps its mains' keys), copied in. The importer keeps the main
  layer id within each keyed component. Relinking uses it to match renamed text and swapped
  icons before comparing values. Files imported without these ids still use layer names. The
  instance's text and boolean properties come from the frame's layers, so an edit made after
  import stays. One undo step → `{linked, unlinked,
  skipped: [{id, name, error}] (libraries that couldn't be read)}`; `unlinked` counts the frames
  still waiting once the libraries it ran on are done, so with one library named it includes frames
  another enabled library has. Refused while no library is enabled. A build pipeline does it in one step:
  `figcraft-cli run relink.json --in screen.json --out screen.figcraft`, the script holding a
  `library.add {path}` step and a `library.relink` step.

### Overrides and variants

- **What an instance overrides** (`node.set` / `text.set` on its layers; `get_node` lists
  `overrides`): fills, strokes, effects, opacity, visibility, layer names, corner radius, text
  content and text properties (font, size, spacing, resizing, lists…), auto layout padding, gap and
  alignment, layout grids, export settings and prototype interactions; nested instances swap
  (`component`) and take property values (`props`). Each stays when the main changes that property
  and goes with `component.resetOverride {id, group}` or `component.resetInstance`.
  An imported vector's edge strokes (`segmentStrokes`) reset separately from the layer stroke
  (`strokes`). They follow the main's points and handles while the edges still match.
- **What it doesn't**: moving, rotating, resizing or re-constraining a layer inside an instance,
  its resizing (hug / fill / min / max), the auto layout direction and other auto layout settings,
  and adding, removing or reordering layers (outside slots) are refused (nothing changes); resize
  the instance itself (its layers follow the main's constraints) or edit the main.
- **Variants**: `instance.setProperties {ids?, properties}` switching variants keeps an override
  where the layer's name path matches and both variants had the same value for that property;
  text layers keep all theirs, and a text layer the other variant nests elsewhere is matched by
  its name when one layer on each side has it. The default variant (`instance.create` with a set, the Assets
  thumbnail) is the one in the set's top-left corner; `component.editProperty {name, default}`
  moves the chosen variant there, `{name, index}` reorders variant properties (the variants'
  names follow). The same `{name, index}` moves a boolean, text, instance swap or slot
  property: `index` is its zero-based place among those properties only (variant properties stay
  listed first), every variant of a set and every instance take the new order, and an `index`
  alone changes nothing but the order. When a variant property has the same name, `name` means
  the variant one unless `shared: true` is given. `component.properties` on a set reports `conflicts`: variants sharing one
  combination of values, and `malformed`: variants whose name isn't a list of `Property=Value`
  pairs (such as `Busy`) or that names a property twice, whose values can't be chosen until they
  are renamed. Deleting the last variant property names every variant `Default`. A set with
  those names reports no malformed variants.
- **Boolean properties**: on the main component, a boolean property's value is the visibility of
  the layers bound to it. `component.addProperty {type: "boolean", default, layer}`,
  `component.bindProperty {field: "visible"}` and `component.editProperty {name, default}` show or
  hide the main's bound layers to match the default (without `default`, `addProperty` takes the
  bound layer's visibility). Showing or hiding a bound layer on the main sets the default, and the
  property's other bound layers (in every variant of a set) follow. New instances start from the
  default; existing instances keep the values they have. Files open as saved: a main whose bound
  layer disagrees with the default stays that way until one of them is edited.
- **Text and instance swap properties**: on the main component, the value is the text of the bound
  layer, or the component its bound nested instance shows. A new instance starts from what its
  main shows (for a variant, that variant's own layer; text a variable sets starts from the
  default). Editing that text (`node.set {characters}`, typing) or swapping that instance
  (`instance.swap`) on a lone main sets the default. In a set, the variants share the default but
  each can show its own value, so editing one variant changes neither the default nor the other
  variants. `component.editProperty {name, default}` puts the new default in the main's bound
  layers: every one on a lone main, and in a set those that showed the old default. Existing
  instances keep the values they have; an edit inside an instance is that instance's value.
- `component.pushChanges {id?}` copies the instance's overrides into its main (from a layer of a
  nested instance too: always into the outer instance's main).

### Swapping instances

- `instance.swap {ids?, component}` shows another component in the instances (overrides on layers
  with matching names stay; property values with the same names too). Nested instances can be
  swapped on their own (an override of the instance they're in); a swapped nested instance keeps
  what its outer main overrode on matching layers as its own, so later edits of those in the main
  don't reach it.
- `instance.swapAt {component, x, y, nested?}` swaps the instance at a page point: of the instances under
  it (innermost first), the first showing a variant of the same component set, else the innermost
  (never one inside the dropped component); with `nested: true`, the innermost one. Only text
  layers keep their overrides. The Assets panel does this when a component is dropped onto an
  instance with Alt (Option) held, highlighting that instance while dragging; with Alt+Ctrl
  (Option+Command) held, it targets the innermost (nested) instance.
- Instance swap properties offer **preferred values**: `component.addProperty {type:
  "instanceSwap", default, preferred? [component or set ids]}` and `component.editProperty {name,
  preferred}`; `component.properties` lists them, and the Design panel's swap menus show them first.

### Slots

A slot is a frame inside a main component whose instances take any content of their own (add,
remove and reorder layers there, unlike the rest of an instance). It is a component property of type
`slot` (`component.properties` lists it: on a main with its `layers`, on an instance with
`value: {layer, edited, layers}`).

- **Define** (on the main): `component.makeSlot {id (a frame inside a main component), name?,
  preferred? [component or set ids]}` (the property is named after the frame by default; a new
  property goes last, as `component.properties` lists them in the order they were made, a rename
  keeping the place);
  `component.editProperty {name, preferred}`; `component.removeSlot {id}` (instances lose their own
  content in it). `component.addProperty {type: "slot", layer}` and `component.bindProperty {field:
  "slot"}` work too (one frame per component for a slot).
- **Fill** (on an instance): `instance.slotInsert {id (the slot layer, or the instance with `slot`
  (property name)), component, index?, replace?}` places an instance of a component in it; any
  structure command (`shape.*`, `node.reparent`, `edit.paste` with the slot selected, `edit.delete`,
  `node.reorder`, `instance.place` or a drag onto it) works inside it. The main's default content
  shows (and follows the main) until the slot is first edited; then the slot's layers are the
  instance's own (override group `slot`): kept across main updates, variant switches, copy/paste and
  detach, and instances placed there stand alone (their own overrides, properties and detach).
- **Reset**: `instance.resetSlot {id}` (or `component.resetOverride {id, group: "slot"}`, or
  `component.resetInstance`) brings back the main's default content.
- **Clear**: `instance.clearSlot {id (the slot layer, or the instance with `slot`)}` → `{id, changed}`
  empties it in one step, on purpose: the empty slot is the instance's own content (kept when the
  file is reopened, and refused below `minItems`), other instances and the main keep the default,
  and Reset brings it back. The slot's fill menu offers it as Clear slot.
- **Settings** (on the main): `component.editProperty {name, minItems?, maxItems?, preferredOnly?,
  showEmpty?, fillItems?}`; `component.properties` reports the same keys. In an instance's slot, an
  edit that adds a layer past `maxItems`, removes one below `minItems`, or (with `preferredOnly`)
  puts in or swaps in anything but an instance of a preferred component or of a variant of a
  preferred set (with none picked, anything) is refused and rolled back, with the reason (insert,
  paste, drag, drawing, reparent and swap alike). A limit of 0 or `null` is none, and the minimum can't exceed the maximum. The
  main's own slot (its default content) isn't limited, and an instance still showing that content
  follows it. `showEmpty` outlines the empty slots of instances on the canvas without a selection;
  `fillItems` gives layers put into a slot with auto layout Fill across its direction (the width in a
  column, the height in a row; nothing in a grid).

`get_node` shows `"slot": "<property>"` on slot layers.

### Boolean groups

`bool.union` / `bool.subtract` / `bool.intersect` / `bool.exclude {ids?}` wrap layers in a new
boolean group, except: with one boolean group selected they set its operation (every operand follows
it again), and with layers inside boolean groups they set those operands' own operation. Each
operand above the bottom one combines with the result of the operands below it by its own
operation, or the group's (`node.set {operandOperation: union|subtract|intersect|exclude | null}`
on any operand, or `booleanOperation` on an operand that isn't itself a boolean group; on a group
`booleanOperation` is the group's). `get_node` shows `operandOperation` on operands that have one.
Operands stay editable layers: `select.children` (Enter) or a double-click selects them, `cmd: true`
clicks reach them directly, and moving, resizing or editing an operand's points (`vector.edit.*`)
updates the group's result on every pointer move, one undo step per gesture; a dragged operand
stays in its group. Clicks and `select.layersAt` hit a boolean group where its result is (a click in
a subtracted hole reaches what's behind it); while the group or one of its operands is selected, its
operands are hit instead, so each can be picked. `bool.flatten` bakes the result. Only the operands from the edited one up are
recombined during a drag (`figcraft_render::boolean`; timed by `cargo xtask bench`).

`bool.subtractEach` / `bool.intersectEach {ids?}` take two or more layers, none inside another, and
let the topmost cut each of the others in a new boolean group of its own (a copy of it for all but
the layer right beneath it), in that layer's place (its frame or group and stacking order, its mask
role, auto layout sizing and constraints) and painted like it (fills, or the default shape fill
when it has none, strokes, effects, opacity and blend; in an outer boolean group it keeps how the
layer combined there). A plain group is cut layer by layer, so its layers keep their colours; its
hidden layers stay as they are. One undo step; the new groups are returned as `ids` and, when on
the current page, selected. Fewer than two layers (after dropping layers inside other selected ones)
are refused.

### Shape builder

The selected shapes' outlines split the canvas into regions (areas covered by the same shapes).
`shapeBuilder.regions {ids?}` lists them: an SVG `path` in page coordinates, the `sources` covering
each one (top-most first), the `parts` covering it (`{id, stroke}`: a shape's fill, or its stroke's
outlined area; top-most first), `bounds` and a `point` inside. Visible strokes take part as their
outlined areas, so stroked lines and open paths split the regions they cross and a stroke's band is a
region of its own. `shapeBuilder.merge {ids?, regions?, points?}` makes one vector from the regions
(by index, or the regions under page points), styled like the top-most fill or stroke over the first
one (a stroke's region is filled with the stroke's paints); `shapeBuilder.remove {ids?, regions?,
points?}` deletes them. Either way every shape covering a picked region loses that area (it becomes
a vector, or goes when nothing is left); the strokes of the shapes involved become outlined vectors
just above them (`outlines` in the result; an open path is replaced by its outline), and each call
is one undo step. The tool is `tool.shapeBuilder` (Shift+M):
click or drag across regions with `pointer` to merge, add `alt` to remove; `shapeBuilder.mode
{mode: merge|remove}` swaps what a plain click does.

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"shapeBuilder.regions","params":{"ids":[2,3]}}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"shapeBuilder.merge","params":{"ids":[2,3],"points":[[120,80],[160,80]]}}}}
```

### Text on a path and pattern fills

- **Text on a path**: `text.onPath {text?, path?, start?, flip?}` (default: the selected text layer
  and the other selected layer) puts a text layer on a vector's or shape's path: the text takes the
  path layer's place, transform and box, and the path layer is removed (`edit.undo` brings it back).
  The text also takes the path layer's effects when it has any, and its fills when text in them
  shows where it goes: the fills it draws (a fill at no opacity, or a gradient whose stops are all
  clear, draws nothing), laid bottom to top over what the canvas draws behind the path layer at 32
  places along the way the text runs from `start` (the other way with `flip`; centred or
  right-aligned text from half or all of its width before it; only as far as the text reaches when
  a font lays it out), each sampled a quarter and half a
  font size above the path on the side the glyphs stand, come out at least
  0.15 away from it in OKLab at each of four places within the first two font sizes and at nine in
  ten of them all. A
  gradient or image is judged by the colour it paints at each of those places, as it would on the
  text, which takes the path layer's box; a fill in a blend mode other than normal never counts. The fills go with their style and variable bindings; otherwise the text keeps its own.
  The baseline follows the path from `start` (0..1 of its length); the text's horizontal alignment
  places it there (left starts, centre centres, right ends at it); `flip` runs it on the other side
  the other way. Glyphs past an open path's end are hidden; a closed path (ellipse, rectangle) wraps
  them around; only the first subpath is followed. `text.pathOptions {start?, flip?, ids?}` changes
  them, `text.removeFromPath {ids?}` makes it plain auto-width text again. Resizing the layer
  scales the path. The text stays editable (`text.edit.*`, `type_text`); `get_node` shows
  `textPath {d (SVG path data in the layer's space), start, flip}`. Exports draw it as outlines
  (PDF too: not selectable); underline and strikethrough aren't drawn on a path. With the tool
  `tool.textOnPath`, a `pointer` press within 6 screen pixels of a shape's or vector's first
  subpath puts a new, empty text layer on it, starting at the press, and starts typing: the text
  also takes the path layer's constraints and effects, and its fills by the same rule (else the
  usual text fill: black, or white where most of what is drawn behind the first glyphs is dark). Ending
  the edit with nothing typed puts the path layer back with no undo step. Locked layers and layers
  inside instances are skipped.
- **Pattern fills**: `fill.pattern {source (layer id), ids?, index?, tile? (grid|horizontalHex|
  verticalHex), scale?, spacing? [x, y], align? (start|center|end), opacity?}` makes the fill at
  `index` (default the top one) the source layer repeated, at `scale` × its own size with `spacing`
  between tiles; hex tiles shift every other row (column) by half a tile; `align` puts a tile in the
  box's top-left corner, centre or bottom-right corner. The fill is `{type: "pattern", source,
  tile, scale, spacing, align}` and can also be set with `fill.set {paint}`. It updates as the
  source changes; a layer can't tile itself or a layer containing it (a pattern nested more than
  two deep draws nothing). Copies made together with their source tile the copied source. Exports:
  SVG `<pattern>` and PDF tiling patterns of the source's vectors (a source with effects as an image
  of the tile); the canvas draws one tile at the zoom it shows (at most 2048 px a side) and repeats it.

### Importing a CSV onto a board

Drop a UTF-8 `.csv` file onto a board, choose Import, or run `file.import {"path":"table.csv"}`.
The command also accepts `data` (base64) with a CSV file name. The editable table starts at the
drop point or the supplied `x`, `y`, and defaults to the centre of the view. Quoted fields keep
commas and line breaks, using the editor's usual LF for each line break. Two quotes inside a quoted
field become one literal quote. If the file exceeds 50 rows or 20 columns, the import report and
the command's `warnings` list say that the remaining cells were omitted. A CSV file larger than
4 MiB, or with a cell longer than 10,000 characters, is refused with an error before any table
is made.

### Exporting stickies or a table as CSV

On a board, File ▸ Export ▸ Stickies or table as CSV, or `file.export {"format":"csv",
"path":"out.csv"}` (`ids` defaults to the selection; without `path` the file comes back as base64
`data`), writes a UTF-8 CSV file. When the selection is a table, or a layer inside one, each of
its rows becomes a line of its cells. When the selection holds stickies (also inside selected
sections, stacks, groups and frames), the file has a `Text,Color,Author,Stamps` header line and
then one line per sticky, in layer order: its text, its colour (a board colour's name such as
`blue`, otherwise `#RRGGBB`), its author and how many stamps sit on it. Fields holding a comma, a
quote or a line break are quoted, with quotes doubled, and lines end in CRLF (RFC 4180), so the
file imports back as the same table. A selection with both a table and stickies, more than one
table, or neither is refused, as is an `ids` that isn't a list of layer ids; a sticky named more
than once (or with a group it is in) gives one line. The result gives the file's `rows`, and
`warnings` lists each CSV import limit the file passes (more than 50 lines, the header line
included, or 20 columns; a cell over 10,000 characters; a file over 4 MiB). The file itself keeps
everything; File ▸ Export says so in a toast and lists the limits in the export report.

### Creating layers from HTML

`run_command {command: "node.createFromHtml", params: {html | path, width?, height?, x?, y?, parent?,
name?, select?}}` turns HTML with CSS into editable layers, in one undo step:

```json
{"command": "node.createFromHtml", "params": {"width": 360, "html": "<style>.card {padding: 24px; border-radius: 12px; background: #fff; box-shadow: 0 4px 12px rgba(0,0,0,.15)} h2 {margin: 0 0 8px; font-size: 20px} p {margin: 0}</style><div class=\"card\" id=\"card\"><h2 id=\"title\">Harbour tours</h2><p>Every day at <strong>ten</strong> from the old pier.</p></div>"}}
```

It returns `{id, ids, layers, width, height, warnings?}`. `ids` maps each HTML `id` to its layer, so
later steps of a script can refer to `{"$ref": "card", "field": "ids/title"}` when this one has
`as: "card"`. An inline element (`<em id>` in a paragraph) shares the paragraph's text layer. Pass `html`, or the `path` of an HTML file. A page is laid out
`width` px wide (1280 without one); `height` is the height of the view, for `vh` and percentages. A
fragment of one element becomes that element's layer; several elements, or a page with a `<body>`,
become a frame around them.

- Elements become frames with auto layout: block flow (margins collapse as in a browser) and `flex`
  (direction, `gap`, `justify-content`, `align-items`, `align-self`, wrap, `flex-grow`) as vertical
  or horizontal auto layout, `grid` with `px`, `fr` and `repeat()` columns as a grid. Parts with
  `position: absolute` ignore auto layout and are placed by `top`, `right`, `bottom`, `left` and `inset`.
- Text becomes text layers. A paragraph with `<strong>`, `<em>`, `<a>` or `<span>` in it stays one
  layer with styled runs. List items are text layers with bullets or numbers.
- `<img>` and `background-image` become image fills (`object-fit`, `background-size`), inline `<svg>`
  vector layers.
- Sizes, `min-`/`max-` sizes, `margin`, `padding`, colours, linear gradients, `border`,
  `border-radius`, `box-shadow`, `opacity`, `overflow: hidden`, `z-index`, simple transforms and the
  type properties are read, in `px`, `%`, `mm`, `cm`, `in`, `pt`, `em`, `rem`, `vw` and `vh`.
- CSS comes from `<style>` elements and `style` attributes: element, class, id, descendant, child
  and sibling selectors, `:first-child`, `:last-child` and `:nth-child()`, and variables (`var()`).

`warnings` names what was left out, each kind once with examples: `calc()`, `float`, media queries,
pseudo-elements, form controls, videos, linked style sheets and any other property or selector it
doesn't know. Read it before you trust the result, and look at a render: this imports a layout and
is not a browser, so lines can break at other words.

No script runs and nothing is loaded from the network. Images are data URIs or local files, relative
ones from the HTML file's folder, and every file read obeys the
[read folders](#confining-file-access). An image that can't be read leaves a grey placeholder and a
warning. HTML with more than 5,000 elements or more than 64 levels is refused, and so are
styles that take more than 64 MB when counted for every element they reach.

### Importing SVG

`open_file {path}` opens an SVG as a new document; `run_command {command: "file.import", params:
{path | data + name, x?, y?, center?}}` adds it to the current page as a frame by default. The SVG viewport
has its top-left at `x, y`, or is centred there with `center: true`. Without `x` and `y` it is centred in the view, as
pasting does; images follow the same rules. With `pref.importAssetsAsGroups`
on, the returned layer is a group fitted to the imported artwork, and the group is what is placed. An SVG with no imported layers
keeps its frame. It comes in editable: groups named from
their `id`, transforms baked into the layers, `<rect>`/`<circle>`/`<ellipse>`/`<line>` (and paths
tracing those outlines) as rectangles with their corner radius, ellipses and lines, everything else
as vectors; strokes with their width, dashes, caps, joins and miter limit; linear and radial
gradients with their exact handles (`gradientTransform`, `reflect`/`repeat` unrolled, a focal
point as the centre); patterns as image fills (fill, fit, crop or tile); clip paths as vector masks
and masks as luminance or alpha masks; shadow and blur filters (`feDropShadow`, the offset / blur /
flood / composite chains, colour-matrix shadows, inner shadows, `feMorphology` spread) as drop
shadows, inner shadows and layer blurs; opacity and `mix-blend-mode`; text as text layers (fonts
the SVG names when installed, anchors, letter spacing, styled `<tspan>` runs, stacked lines as one
layer; text on one `<textPath>` as text on a path, with its start offset and anchor); images as
image fills, and SVG images imported in place. CSS, `<use>`/`<symbol>`, units
and `viewBox`/`preserveAspectRatio` are resolved. The result's `warnings` list what was left out
(filters that aren't shadows or blurs, rotated repeating patterns, a clip path's own clip path).
Linked files are never read, only data URIs; documents nested more than 256 elements deep
(references followed) are refused.

### Importing `.fig` files

`open_file {path}` (a new, untitled document; the file is never saved over) and `file.import`
(pages appended) read `.fig` files, best effort. Each file carries the schema its data is encoded
with, so the data is decoded generically and mapped by field name onto the REST import below: the
same layers, paints, text, auto layout, components, styles, variables and prototyping come across,
with image fills from the file's own `images/` folder. Instances are rebuilt from their main
component with the overrides and property values the file records. Vectors come in as editable
vector networks (their outlines when the network is missing or damaged); sticky notes, shapes with
text, connectors, tables and similar layers come in as the closest frames, text layers and
vectors; set-variable, set-variable-mode and conditional actions come across; video fills are
skipped. The result's `opened.warnings` list what was approximated or skipped.

### Exporting `.fig` files (experimental)

`export {format: "fig", path?}` (or `run_command` `file.export {format: "fig"}`, or any `path`
ending in `.fig`) writes the whole document as a `.fig` file, from the same public format notes the
import uses: the layer tree, geometry, paints with image bytes, strokes, effects, text with styled
runs, vector networks, auto layout, constraints, components, sets, instances with their overrides
and property values, variable collections with their modes, variables and bindings, shared styles
with their layer links, and prototype interactions. `warnings` lists what was left out (comments,
Developer Mode data, some bindings and settings and the like). Round trips through FigCraft's own
importer are tested, and the example documents and small test files were opened in other software
(`docs/file-format-parity.md` says what was checked); other apps may not open every file. Without
`path` the file comes back as base64 `data`. Check one by opening it again:

```text
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"export","arguments":{"format":"fig","path":"/tmp/handoff.fig"}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"open_file","arguments":{"path":"/tmp/handoff.fig"}}}
```

### Importing REST API file JSON

The JSON returned by the public REST API's file endpoint (`GET /v1/files/:key`, best with
`geometry=paths` so vectors carry their outlines) and its nodes endpoint opens like any document:
`open_file {path}` (a new, untitled document; the JSON is never saved over) or
`run_command {command: "file.import", params: {path}}` (pages appended to the current document,
with their flows, prototype settings and variables).
The result's `warnings` list what was skipped or approximated (unsupported layer, paint and effect
types, video triggers, controller triggers on more than one button, expression functions other than a variable mode lookup over a
variable and one of its modes, bindings to library
variables, instances of components outside the file, which come in as frames). Pages, the layer
tree, geometry, paints, strokes, effects, corners, constraints, auto layout, layout grids, exports,
text with styled runs, vectors, components, component sets, instances and component properties are
mapped, and so is prototyping: `interactions` (on click, hover, press, drag, after delay, mouse
enter/leave/down/up and key triggers, controller triggers as controller buttons; navigate, overlays, back, scroll to, change to, open link,
set variable (values, variable references and expressions), set variable mode and conditional
(if / else if / else over expressions) actions; dissolve, smart animate, move, push and slide transitions with their easing,
custom bezier and spring curves included), flow starting points, scroll overflow and fixed/sticky
layers, and the prototype device. Image fills keep their `imageRef` and show a grey
placeholder unless the image files sit in an `images` folder next to the JSON, named by `imageRef`
(`images/<imageRef>.png`); nothing is fetched from the network.

Variables come from the local variables response (`GET /v1/files/:key/variables/local`):
collections with their modes (the default mode first), values per mode, aliases and scopes. Pass it
as `variables` (a path, or the JSON object or text) to `open_file`, `file.open` or `file.import`,
put it next to the file as `<name>.variables.json` or `variables.json`, or embed its `meta` in the
file JSON. Layers' `boundVariables` (sizes, gaps and padding, corner radii, opacity, stroke weight and
per-side stroke weights, visibility, text, font properties, single solid fills and strokes) and `explicitVariableModes` then
link to them, so switching a mode with `variable.setMode` restyles the layers (`mode: null` sets a
frame back to Auto, inheriting its parent's mode).

The same JSON carries variables between FigCraft files: `variable.export {collections?, format?,
path?}` writes this file's collections (default: all but library copies) as a local variables
response (`format: "json"`, the default; colour calculations as the colour they show in each mode,
other collections in their default modes) or as CSS custom properties (`format: "css"`: the default
mode on `:root`, each other mode on `[data-<collection>="<mode>"]`, aliases as `var(--name)`, colour
calculations as the colour they show in that mode (other collections in their default modes), numbers
in px unless the layers bound to them, their scopes or the variables aliasing them make them an
opacity or a font weight, so `border-radius: var(--radius)` reads `12px`) or as
Dart constants for Flutter (`format: "dart"`: an `abstract final class` per collection and mode, the
default mode's named after the collection and the others after the collection and the mode, with a
`static const` `Color`, `double`, `String` or `bool` per variable; names become camelCase Dart
identifiers kept apart, aliases are resolved to their value in that mode) or as Uno Platform theme
resources (`format: "uno"`: one C# file, a `VariableResources` class deriving from `ResourceDictionary`
for `Resources.MergedDictionaries`; a collection of two or more modes fills the `Light` and `Dark`
theme dictionaries, each with the mode of its name, else the first mode the other theme doesn't take; other modes left out with a
warning, and a collection of one mode the dictionary itself, except a variable whose value differs
by theme (an alias into a themed collection), which goes in both themes; colours as `SolidColorBrush`, numbers
that measure corner radii as `CornerRadius` and other numbers as `double`, strings and `bool`s; keys
are the variable names in PascalCase, unique per file whatever `collections` exports; aliases and
colour calculations are resolved in each theme, every collection in its mode for that theme;
`warnings` names a variable that resolves to no value, left out, and a string cut at 10,000
characters) or as DTCG design tokens
(`format: "dtcg"`, format 2025.10: a group per collection, a token per variable nested by the `/`
parts of its name, colours as `colorSpace`/`components` objects, numbers as px dimensions or plain
numbers, aliases as `{group.token}`; strings, booleans, every mode's value and scopes under
`$extensions.ai.storyteller.figcraft`; `mode` names the mode written as `$value`, else the default;
`warnings` lists what was left out), and
returns `{text}` (or writes `path` and returns `{path}`). The JSON format also carries a top-level `textStyles` array beside `meta`, a FigCraft extension (the REST `styles` metadata has no values): each entry is what `style.list {type: "text"}` returns (`name`, `style`, `paragraph`, and `bound` holding the ids `meta.variables` is keyed by, which it holds only for the variables of the exported local collections, so a file's own export with `collections` left out of it names variables its `meta` lacks, and an import keeps such a binding on the style it replaces; an entry's `style` keys are snake_case and its `bound` keys camelCase, `bound.fontSize` binding `style.font_size`); CSS, Tailwind and Dart are variables only. `variable.import {variables}` (an object,
JSON text or a path to a regular file of at most 256 MiB;
`variableCollections` and `variables` under `meta` or at the top level) reads
one back: a collection joins this file's collection of the same name
(values matched by mode name, new modes and variables added, a same-named variable of another type
skipped with a warning; this name-based merge excludes library copies and extended collections), others are
added; aliases are checked for loops; a `textStyles` array is read too (a style joins this file's text style of the same name, others are added; bindings follow the imported variables; one to a variable the JSON lacks (unless the style it replaces already holds that id), to a field the style lacks or to a variable of another type is dropped with a warning; at most 10,000 styles and 32 bindings each are read); it returns `{collections, variables, updated, styles: {added, updated}, warnings}`,
with a warning when the JSON holds no variables (`no variables found: expected meta.variables …`)
or fewer than its collections list in `variableIds`. A file holding a `$value` reads as DTCG design
tokens instead: each top-level group a collection (top-level tokens one named Tokens), each token a
variable named by its path, types handed down from groups; `color`, `dimension` (px, rem at 16 px),
`number`, `fontWeight`, `duration` (ms), `fontFamily`, strings, booleans and aliases come in, with the
modes the export listed, else into the default mode of this file's collection of that name; composite
tokens are skipped and counted in `warnings`. The
Variables editor's Import… and Export… buttons do the same through file dialogs.

To import into one mode, open its column header menu in the Variables editor (right-click or
focus it and press Shift+F10) and choose **Import into this mode…**. The equivalent command is
`variable.import {variables, collection, mode}`. Supply both the collection and its mode by
name or ID. Each source collection contributes values from its mode of the same name, or its
first mode if there is no match. Variables match by name, and new names create variables.
If multiple source variables would map to the same name, the command rejects the import.
This form skips text styles and accepts local extended collections. For an inherited variable,
a different value creates an override in the selected mode. Importing the parent's value clears
that override. Resetting the override restores the parent's value. Existing sibling modes keep
their values.

Strokes take colour styles and variables like fills: `style.apply {style, target: "stroke"}` links
a colour style to the strokes (`styles.stroke`; edits of the style follow, `style.detach {which:
"stroke"}` keeps the colour), and `variable.bind` binds `strokeWeight` and each side's weight on its
own (`strokeTopWeight`, `strokeRightWeight`, `strokeBottomWeight`, `strokeLeftWeight`; binding or
setting one side with `node.set` turns on individual strokes, the other sides at the weight) to
number variables scoped for stroke weights.

`variable.bind` also binds gradient stops (`fills/<i>/stops/<j>/color`, `strokes/<i>/stops/<j>/color`;
the binding follows its stop when an earlier stop is removed and its paint when the list is
reordered) and variant properties of instances (`componentProperties/<property>` with a string,
number or boolean variable: the instance shows the variant its value names, a number or boolean
as it reads, such as `2` or `true`; a value naming no variant changes nothing). The colour picker binds the selected stop; the Design panel's variant dropdowns take a
string, number or boolean variable.

### Comments

Comment threads live in the file, pinned to a page point or to a layer (`anchor`: a node id, or
`true` for the innermost frame under the point) so they move with it; when the layer is deleted the
pin stays where it was, on the nearest surviving parent. Driven with `run_command`:
`comment.add {x, y, text, page?, anchor?, width?, height?}` (returns `{id, link}`; with `width` and
`height`, both positive and given together, an area comment on the page rectangle from `x, y`, its
top-left corner and where the pin sits, that size; `anchor: true` then pins it to the innermost frame
under the rectangle's middle, and the rectangle keeps its place and shape on the page whatever that
frame's rotation or scale), `comment.reply {id, text}`,
`comment.edit {id, text, reply?}` and `comment.delete {id, reply?}` (a message is the thread's
first one, or `reply`: an index into its replies; deleting the first message deletes the thread),
`comment.react {id, emoji, reply?, on?}` (toggles your reaction), `comment.resolve {id, resolved?}`,
`comment.move {id, x, y, anchor?}` (pins it to the frame under the new point unless `anchor: false`;
an area comment's rectangle moves along with its pin, unchanged on the page).
An agent comments under its own name, never the user's: every command an MCP client runs acts as
that client's name from `initialize` (`clientInfo.title`, else `clientInfo.name`) with " (agent)"
after it, e.g. "Claude (agent)", or "AI agent" when the client gave none. Its messages, reactions
and read state are its own, it can edit and delete only its own messages, and its messages carry
`"agent": true` in `comment.list` (the app shows an **Agent** label by the name); the user's name in
Preferences is unchanged. It is set once per connection, so no command needs `author`; an `author`
param still wins. In the app, comments act as the name from Preferences (`pref.userName {name}`,
default "You"); only a message's author can edit or delete it. A first desktop start takes the
operating system account's name into that preference instead of "You"; the CLI, this server and a
`--control` run never ask the account (a `--control` run keeps a name already saved in Preferences),
so what an agent signs is the same on every machine. Threads signed or `@You`-mentioned from before a profile took a real
name stay in that person's Mine filter (and `@You` reports `you`); a file can't say which "You"
wrote a message, so editing, deleting, reacting and read marks still go by the name a message was
signed with. `@Name` in a
message mentions someone (`comment.people` lists the names used in the file: everyone who wrote or
reacted, and every name a message @mentions, once each in any case; and, as `you`, who is acting).

Read state is kept per name: a new message is unread for everyone but its author;
`comment.markRead {id? | link?, read?}` marks one thread (or, without `id`, all of them) read or
unread (not an undo step). `comment.list {page? | "all", filter? (all|open|resolved|mine|unread),
sort? (date|page), query?, frame?, mentions?}` returns the threads with their position, `area`
(an area comment's `{width, height, corners}`: its side lengths and its four corners from the pin's,
page units; null for a comment on a point), `frame`/`frameName`,
`pageName`, `unread`, `link` and replies (with `edited` times and `reactions`). Each message, the
first and every reply, has `mentions`: the names it @mentions by the rule the app highlights them
with, `{name, known, you}` each. `known` means the file's people (`comment.people`, or you) have
the name, spelt as they spell it; `you` means it names you (or `author`). `@Name` counts at the
start of the text or after a character that isn't a letter or digit, so `a@b.com` mentions nobody;
an unknown name is the letters and digits after the `@`. `mentions: "<name>"` (any case; a leading
`@` is fine) lists only the threads where a message, the first or a reply, mentions that name as
those `mentions` report it, combined with the other filters: `{"mentions": "Claude", "filter":
"unread"}` is the unread threads that tag Claude. `@Ada Lovelace` mentions "Ada Lovelace", not
"Ada", when the file knows Ada Lovelace; a name nobody in the file has can still be several words
(`"Zoe Smith"` finds `@Zoe Smith`). Links are
`figcraft://comment/<id>`: `comment.link {id}` returns one, `comment.open {id | link, view?}` goes
to its page, zooms to its frame (`fit`, the default, takes an area comment's whole region in too;
`center` keeps the zoom, centring an area comment's region and zooming out only when it doesn't
fit; `keep` doesn't move)
and opens it in the app, and `comment.next {id?, dir?, …list params}` (`mentions` too) steps to the
next or previous thread of a list the same way. Both return the thread as `comment.list` lists it,
with each message's `mentions`. `comment.zoom {ids}` zooms in on a group of pins (their pins only, not an area comment's region). Comment ids made in
a live session are large numbers (their creator's id space): pass them back as given.

An agent can read every open thread as one resource (`figcraft://comments`) or call
`comment.list`; `comment.prompt {ids?, page? (default "all"), filter? (default open), sort?,
query?, includeResolved?}` returns `{count, truncated, text, comments}`, where `text` is a Markdown
task brief with the document, each thread's page, frame, anchor, point, messages, replies and link,
and the instructions to fix, reply and resolve. `comments` is bounded metadata for at most 200 of
the selected threads (id, page, frame, anchor, status, link, author, preview, reply count and
`mentions`: the names the whole thread @mentions, as `comment.list` reports them per message, at most
32 with names cut to 80 characters), not the full threads: use `comment.list` for those. The Comments panel's **Copy for AI** action uses
it. The `fix_comments` prompt runs the review loop: inspect the anchored layer, make the
smallest change (one `batch` per thread), reply with what changed, verify with a screenshot, then
resolve. Reply before resolving: `comment.reply` reopens a thread, so resolving first and replying
after leaves it open again. `auto_resolve: "no"` makes the agent reply and leave the thread for the
user. Comments are the feedback queue for any MCP client.

While attached, `wait_for_changes` long-polls the app's event log: `comment.added`, `comment.replied`,
`comment.edited`, `comment.reacted`, `comment.resolved`, `comment.moved` and `comment.deleted` carry
`{command, commentId, reply}`. Read the thread with `comment.list` after an event. A `batch` that
rolls back reports none of its steps' events. The log keeps the newest 1024 events; `reset: true`
means the cursor is ahead (the app restarted), and `dropped` counts events older than the retained
window. An agent attached through the window's agent folders sees only events of documents saved
in, or opened from, a folder it may read, as checked against the file the document came from: events
of unsaved documents, of documents elsewhere, and of a document whose path has since come to lead to
another file are left out. Headless returns immediately; the control method behind it is `events.poll` (see
[control-protocol.md](control-protocol.md)).

### Version history

Named snapshots of the document, kept in the `.figcraft` file (they persist once the file is saved;
a new, renamed or deleted version marks the file as changed). Driven with `run_command`:
`file.saveVersion {name?, description?}` (returns `{id, index, name, description, time}`; untitled
versions are named "Version N"), `version.list {layer?}` (oldest first; `time` is Unix seconds),
`version.restore {id | index}` (replaces the design with the version as one undo step; the file
name and the comments stay, comments on layers the version lacks staying where they were, and the
design it replaces is first kept as an autosave unless a version of it was just saved or restored),
`version.rename {id | index, name, description?}` (a titled autosave becomes a named version),
`version.delete {id | index}`, `version.delete {auto: true, olderThan?}` (deletes every autosave
when the age is omitted, or those at least `olderThan` days old when given a nonnegative number; named versions stay;
returns `{deleted}`) and
`version.duplicate {id | index}` (opens the version's design as a new document tab, without its comment threads).

To list a layer's history, pass `{"command":"version.list","params":{"layer":42}}` to
`run_command`, using the layer's ID. The result keeps the first saved version as a baseline
and subsequent revisions that affect the layer or its descendants. Indices refer to the full
history. For example, if revision 1 changes only a sibling and revision 2 edits a child,
the focused list returns indices 0 and 2.

`version.compare {from, to?, show?}` compares two versions without editing anything: each side is a
version id or index, or `"current"` (the default for `to`: the file as it is now, also while
another version is shown). It returns `{name, from, to, changed, added, removed, modified,
truncated, changes}`, where `from` and `to` are the versions as `version.list` lists them (`null`
for the current file) and each change is a layer added, removed or changed, page by page (`depth`
0 is a page), with its property changes as Inspect formats them (`width 120 → 136`), like
`dev.compare`. `show: true` opens the compare window in the app, side by side or overlaid.
`version.preview {id | index}` shows a version in place of the document, read-only: edits, undo and
gestures are refused until `version.restore` keeps it or `version.exitPreview` goes back. Saving,
closing or saving a version ends the preview first, and `version.list` marks the shown version
`previewing`. Indexes are validated
(a negative or out-of-range index is an error). A file keeps at most 100 versions: a full history
drops its oldest autosave to take a new version, and refuses one only when all 100 are named
(a shared branch's history refuses it when full; see Branches).
`version.autosave` saves an automatic checkpoint (`auto: true`, named "Autosave") when the document
has unsaved changes since its last version; the app runs it every 30 minutes for each open document,
and a file keeps the newest 20 autosaves (user versions are never dropped for them). Merging a
branch keeps the current main design in history, reusing its checkpoint when available, and adds
`Merged “<branch>”`. If both designs cannot fit, the merge is refused and any active version preview
stays open. `file.versionHistory` returns the same list and opens the panel in the app.
The main file's version history and private branch histories stay local. On servers that
synchronize branch histories, everyone in the session can see a shared branch's versions.

### Branches

A branch is a copy of the file to try changes in, reviewed against the main file and merged back.
Branches are kept in the main `.figcraft` file (saving either tab saves the main file with its
branches). Driven with `run_command`:

- `branch.create {name?}` copies the file into a new branch tab and returns `{id, name, index}`.
  The branch remembers the file as it is now (its base) and makes new ids in its own id space, so
  layers, styles and comments made on both sides never clash. Its history starts with a `Branch
  created` version.
- `branch.list` lists the branches of the file shown (or of the file a branch tab belongs to):
  `[{id, name, time, state: active|merged|archived, index?}]` (`index`: its open tab).
- `branch.open {id}` opens a branch in a tab (or switches to it). Edit it like any document.
- `branch.review {id?}` (default: the branch tab shown) returns what changed on each side since the
  base and the conflicts: `{branch: {layers, document, truncated}, main: {…}, conflicts: [{key, id?,
  name, property, branch, main, deletedBy?}]}`. `layers` are the changed layers with their property
  changes formatted like Inspect (`fill #2563EB → #DC2626`); `document` lists styles, variables,
  comments and file settings. A conflict is the same property changed on both sides to different
  values (key `<layer id>/<property>`, e.g. `4/fills`; fills, strokes, effects, layout grids,
  export settings, guides, prototype interactions, annotations and Developer Mode resources compare item
  by item, so changing different items of one list on each side, or adding items at its end on one
  side, merges without a conflict; other lists, such as code links, compare whole; a layer's parent
  and position are one property, `parent`; auto layout settings, `layout` and `childLayout`, compare
  field by field, each field changed both ways its own conflict, `<layer id>/layout.padding`; sizes and
  places auto layout works out, and values a layer in an instance takes from its main, are never
  conflicts: the merged file works them out again), a layer deleted on one side while the other edited it or what's inside it
  (`<layer id>/layer`, with `deletedBy`), or a document-level entry or setting changed on both sides
  (`style/<id>`, `variable/<id>`, `comment/<id>`, `doc/<property>`…).
- `branch.merge {id?, resolutions?}` merges the branch into the main file as one undo step,
  archives it (`state: merged`), closes its tab and shows the main file; the main file's version
  history gets a version for the merge (`Merged “<name>”`, after an autosave of main as it was when it had changed). `resolutions` maps every
  conflict key to `"branch"` or `"main"`; the merge is refused while a conflict has none, so
  neither side's work is dropped without a choice.
- `branch.updateFromMain {id?, resolutions?}` brings the main file's changes since the base into the
  branch the same way (the new base is the main file as it is now) and adds an `Updated from main`
  version to the branch's history. It is not undoable: the branch tab's undo history starts over.
- `branch.archive {id?}` sets a branch aside without merging (it stays in the file and can still be
  opened, but not merged).

Each branch keeps its own version history: on a branch tab, `file.saveVersion`, `version.autosave`
and the `version.*` commands (list, preview, restore, rename, delete, duplicate) act on the
branch's versions, which are saved in the file with the branch and stay with it when it is merged
or archived. On a branch shared in a live session, deleting a version deletes it for everyone,
including a version someone else named after your copy of the history was last updated. To avoid
deleting such a version, that history refuses `version.delete {auto: true}`, so delete autosaves
by `id` or `index`. When the history is full, `file.saveVersion` is refused rather than dropping
an autosave. Both restrictions also apply while reconnecting and when a merged or archived
shared branch is reopened.

In a live session, other participants can open shared branches. Private branches stay with the
person who made them. A branch made in the session makes its ids in your own client space, far above
the ids the main file makes, so the session server takes them. Everyone's edits on main while the
branch is open are main's changes in the review (against the branch's own base), and conflicts
with them are resolved as offline. `branch.merge` is one edit of the session document: everyone
gets it, and it is one step of your own undo history. It is refused on a view or comment link. A
branch made outside the session (or in an earlier one) merges too: the layers, styles, variables,
collections and comments it adds lie in another id space, so they take new ids in your own client
space as they merge (where a branch made in the session would make them), and everything that
names them follows: parents, instances' mains, variable bindings, style links, prototype
destinations and comment pins. A layer the main file deleted after such a branch was made, which
the merge brings back (a conflict resolved for the branch), comes back under a new id in your space
too. `branch.review` shows such a branch with those new ids, and `branch.updateFromMain` in the
session gives them to it for good: from then on the branch makes its ids in your space like one
made in the session. While a session is still starting, branch commands that need your
client id wait for it.

### Collaboration changes

`collab.diff {against? (undo: the last undoable action, the default | saved: since the last
save)}` returns `{changes, count, bytes}`: the change batch a live session would send for that edit
(per-property `create` / `set` / `delete` and document-level changes, see
`docs/collab-protocol.md`) and its binary size. It changes nothing. In a live session, where undo
is per user (`edit.undo` / `edit.redo` take back only your own steps, see
`docs/collab-protocol.md`), only `saved` applies.

### Windows

The attached desktop app can show files in several windows, each with its own tabs; the files,
preferences, libraries and clipboard are shared. `run_command` with `window.new {path?, index?}`
opens one (a new file, the file at `path`, or open file `index` moved out of its window) and
`window.focus {id}` brings one to the front; `inspect_ui` lists them as `windows` (`id`, `main`,
`title`, `files`, `active`, `focused`). Tools act on the window in front (the last one opened, focused or clicked):
focus a window before working on its files, and pass its id to `screenshot {window}` to see it.
Headless (one session, no windows) and in the browser the two commands do nothing.

### Naming the document

Tools act on the file in front, so with an attached app a tab the user clicks mid-task would
change where the next edit lands. `run_command`, `batch`, `create_node`, `set_properties`,
`inspect_document`, `get_node`, `select`, `export`, `screenshot`, `save_file`, `undo` and `redo`
take an optional `document`: the file's `id` (in `run_command {command: "doc.list"}`, and the `id`
of the `document` outline `open_file` and `inspect_document` return), the file's link
(`figcraft://file/12`) or the path of an open file.
A user can hand an agent a file open in the app: Copy file ID in its tab's right-click menu
(Shift+F10 or the Menu key on a focused tab), or in File and the Actions palette for the file in
front, copies its link, `figcraft://file/12`. Passed as
`document`, the link names that file only, never a path, so a file saved under a name like `12`
can't be taken for it. It lasts while the file stays open in that run of the app.
The call acts on that file and ordinary reads and edits keep the tab in front. Explicit file/tab
commands (`file.open`, `file.new`, `doc.switch`, `doc.nextTab`, `doc.previousTab`) and player commands
(`proto.present`, `proto.preview`) keep the requested file in front, including successful commands
inside a batch. Failed groups discard their UI requests and explicit selection. A
file that isn't open is an error. `doc.list` gives an agent each open file's `id`, name and state, not
where it is on disk (#1117). `screenshot {window}` captures what the window shows, so it
needs the file in front. Over the control channel, `engine.execute`, `document.inspect`,
`node.get` and `ui.render` take the same `document`; other methods refuse one naming a file behind
the tab in front. Headless sessions take it too.

### Live sessions

People (and agents) edit one file together and see each other's cursors, selections and
viewports. Both the headless session and the attached app can host and join (the web build can
join but not host); each call takes in what happened since the last one and sends your edits (a
joined file opens as a new document).

Sessions are per document: every open document has its own session or none, and several run at
once (host one document, join another, publish a third). They keep syncing while another document
is active; there your presence is empty (no cursor, selection or view). An attached agent's own
presence in the app (above) is never part of a live session's presence. The `collab.*` commands
and `collab.peers` are about the **active document's** session (`doc.switch {index}` changes which
one that is), and `sessions` in `collab.peers` lists them all. Closing a document ends its session
only: a host stops hosting it, a guest leaves it.

- `collab.share {via?, access?, server?, name?, expires?, port?, bind?}` shares the active document with a
  **join code**, the short way to do what `collab.publish` and `collab.host` do. `via: "online"`
  (the default) publishes it to the server in Preferences (`pref.publishServer {url?}`: the
  FigCraft server unless changed; `{url: ""}` turns online sharing off, `{}` goes back to the
  built-in one; `server` names another for this call, with `?key=…` when it needs its key) and
  returns `status: "connecting"`; once `collab.peers` says `"live"`, `code` is the code to give
  others (`K7M-2QX-9TD`) and `share` is `{via, access, shared, editCode, viewCode, commentCode, editLink,
  viewLink, commentLink, expires}`: links and codes made for others (`published.edit` / `published.view` and `link` are
  your own way in; keep them). `expires` (online, seconds since 1970, later than now) makes those
  links and codes stop opening then: joining with them afterwards is refused with the date they
  expired; without it they open until sharing stops, and links already given keep theirs. `access: "view"` (or calling again with it while shared) makes
  `code` the view-only one, and `access: "comment"` the one for viewing and commenting (whoever
  joins with it adds, replies to, reacts to and resolves comments but can't change the design;
  `commentCode` is null from a server older than comment links, and asking for it then fails). A server older than join codes leaves `code` null: give
  `share.editLink` / `share.viewLink` instead. `via: "local"`
  hosts the document for people on the same network and returns at once with a longer `code`
  (20 symbols, carrying this machine's IPv4 address, the port and the session's secret; `bind:
  "local"` keeps it to this machine); it has an edit code, a view-only code and a comment code
  (`share` lists all three, each with its link), and `access` picks which one `code`, `link` and
  `url` are, as online. `port` and `bind` say where this app hosts the document: without
  `via: "local"` (or `"private"`, below) it would go online, so they are refused. **Calling it publishes the
  document to a server other people run: do it only when asked to share.** `collab.stop {}` stops
  the sharing. Local: the session ends for everyone (`{ended: true}`). Online: `{ended: false,
  shared: false}`: the others' links and codes are revoked and they are disconnected at once (with
  their copy), while you stay in the file, which stays on the server, open only to you
  (`share.shared` is false, `code` null); `collab.share {}` then shares the same file again with
  new codes, `collab.leave {}` leaves it there, and `collab.manageFile {file, action: "remove"}`
  takes it off the server (the file is recorded with your online files: see `collab.files`
  below).
- `collab.host {port?, bind?}` starts hosting the active document (a session that document was in
  ends; other documents' sessions go on): `bind` is `"local"` (this
  machine, the default), `"lan"` (the local network) or an interface address; the port is 47900,
  or any free one when it's taken, as it is for a second hosted document (`port` picks one, 0
  any). Returns the session as
  `collab.peers` does, with `link` (`figcraft://join?host=…&file=…&token=…`) and `url`
  (`ws://…/?file=…&token=…`); bound to any address but this machine's, the session serves TLS
  with its own certificate and they pin it (`figcraft://join?server=wss://…&cert=…&file=…&token=…`,
  `wss://…/?cert=…&file=…&token=…`; see `docs/collab-protocol.md`): both carry the session's secret, so share them only with people you
  invite. `collab.stop {}` ends the active document's session.
- `collab.join {code}` or `collab.join {link}` (a join code of either kind: spaces, dashes and
  case don't matter, `O` reads as `0` and `I` or `L` as `1`; or a link in any form: an app's
  invite, a `figcraft-server` share link, or the `ws(s)://…?file=…&token=…` URL; either parameter
  takes either; either may end with `&node=<layer id>`, which the server never sees: once the file
  is ready it opens on that layer's page with the layer selected and zoomed to, or on that page
  for a page's id, and an id that isn't there opens the file as usual) returns at once with the new session (`session`, `status:
  "connecting"`) and touches no other document's session. Its file opens as a new document, which
  becomes the active one: poll
  `collab.peers` until `status` is `"live"`. Until then the join shows on the document it was
  started from when that one isn't in a session itself, and in `sessions` either way, where it
  becomes `"failed"` with a `reason` when it can't be joined ("No session with that code", "That
  code has expired or its sharing was stopped", "Couldn't reach the server (…)", too many wrong
  codes from your address, a wrong token, a full
  session, a revoked link, an unreachable host, a `wss://` server whose certificate isn't trusted:
  see `FIGCRAFT_CA_FILE` in [`server.md`](server.md#behind-a-reverse-proxy-tls)). `collab.leave {}`
  leaves the active document's session (or ends a join started from it that is still on its way
  or failed), and `collab.leave {session}` the session with that id (from `sessions`), whichever
  document is active; the synced document stays open as your copy. `collab.reconnect {}` acts on
  the active document's lost session: a reconnect that is waiting tries now, and a session you
  joined that couldn't go on is joined again in its tab. A dropped connection keeps reconnecting
  until you leave (see *Reconnect* in [`collab-protocol.md`](collab-protocol.md)).
- `collab.publish {server, name?, key?}` puts the active document on a `figcraft-server`
  ([`server.md`](server.md)) and syncs it from there (as that document's session; others go on): `server` is the address
  `figcraft-server key` prints (`ws://host:47900/?key=…`; or give `key` separately), `name` the
  file's name (default: the document's). It returns at once with `status: "connecting"`; the
  document is read-only until the upload is done, then `collab.peers` has `published: {server,
  file, name, edit, view}` with the file's first edit link and view link (they carry their
  tokens: share them like passwords). Someone joining with the view link gets `access: "view"`:
  every edit on the synced document is refused with "View only: …" (the server refuses them too).
  With a comment link (`access: "comment"`) the comment commands work and sync, and every other edit
  is refused with "Can comment: …".
  On a server open to the public ([`server.md`](server.md#running-a-public-server)) `server` needs no
  key (`wss://figcraft.example.com/`): `published` then also has `owner` (the owner token, shown this
  once: keep it) and `expires` (when the server deletes the file unless someone opens it, seconds
  since 1970), and `hosting` says who runs the server. So does a server that keeps a workspace for
  its team ([`server.md`](server.md#a-workspace-for-the-team), `team_publish`), with `expires` null:
  the file is on its team list (`collab.files {refresh: true}`, `team`) for everyone at once. A
  server that isn't open answers that it takes files only with its key (`reason` in `collab.peers`).
- `collab.serverInfo {server}` → `{open, operator, terms, idleDays, maxFileMb, expires}`: what a
  server says about its hosting, before publishing (`open`: no key needed; `idleDays`: how long
  files published without the key are kept unopened, null when they are kept). A server older
  than open hosting is reported as taking files only with its key.
- `collab.embedCode {target?, id?}` → `{code, url}`: an `<iframe>` that shows the open file
  read-only and live in another page, for a file shared online (`collab.share`) or published.
  `target`: `file` (default), `frame` (layer `id`, default the one selected, zoomed to) or
  `prototype` (played from frame `id`, default where Present starts). `url` is the server's
  browser build (its `web_url`) at `embed`, with the file's view link in the fragment. Refused
  when the file has no view link on a server, the server names no browser build, or is older
  than embed codes ([`server.md`](server.md#embedding-a-file-in-another-page)).
- `collab.files {refresh?}` → `{files: [{server, host, file, name, created, opened, shared, code,
  viewCode, state, expires, session, document, hasOwnerToken}], problems: [{server, host, state,
  reason}], max}`: **your online files**, the files this session (or, attached, the app with its
  saved preferences) put on a server without the server's key, most recently opened first. `file`
  is the id the other commands take; `shared` says whether others get in now, with `code` /
  `viewCode` to hand out; `session` and `document` name the session and open document a file is
  in, or are null. Without `refresh` nothing is asked of any server and `state` is what was last
  heard (`"unknown"` until asked). `refresh: true` asks each server once what became of its files:
  `"online"`, or `"gone"` (removed, or expired unopened); a name changed elsewhere and links
  revoked elsewhere are taken over. A server that can't be reached, or is older than the request,
  is listed in `problems` (`state: "offline"` with the `reason`, or `"unsupported"`) and its
  files stay as they were. **Owner tokens and your own links are never in the result**
  (`hasOwnerToken: true` stands for the token); they are kept with the preferences. The headless
  session keeps its list only while it runs: note `published.owner` from `collab.peers` if a file
  must be managed after it ends.
- `collab.openFile {file, server?}` joins one of your online files again as its owner →
  `{session, status: "connecting", document, alreadyOpen, file, server, name}`; it opens as a new
  document (poll `collab.peers` until `"live"`), where `collab.stop {}` and `collab.share {}` stop
  and start its sharing. A file that is open already becomes the active document instead
  (`alreadyOpen: true`, `document` its index). `server` is needed only when files on several
  servers share an id. A file whose `state` is `"gone"` is refused.
- `collab.forgetFile {file, server?}` → `{forgotten, file, server, onServer}` drops a file from
  the list **on this computer only**: the file stays on its server (`onServer`) until it expires,
  and can't be managed from here again. To take it off the server use `collab.manageFile {file,
  action: "remove"}` instead.
- `collab.recoverFile {path, file, server?, session, client, seq}` is what the desktop app's crash
  recovery runs for the copy of an online file (the last three come from the note beside the
  copy): it joins the file as its owner and keeps the copy until the file arrives, then discards
  it (the server has everything), applies its unconfirmed changes on top as one synced edit, or
  opens it beside the file as "<name> (recovered copy)"; a file that can't be joined opens the
  copy as an unsaved document. Returns `{session, status: "connecting"}`.
- `collab.manageFile {file, action, server?, owner?, …}` manages a file published without the key,
  with its owner token. `server` and `owner` default to what is recorded for one of your online
  files (`collab.files`); give both for a file that isn't recorded here. `links` → `{links: [{id,
  access, label, created, expires}]}`; `createLink {access?: view|edit, label?, expires?}` → `{id,
  access, link, expires}` (a new share link, shown once); `revoke {link}` (whoever joined with it
  is disconnected); `share {expires?}` → `{shared: true, code, viewCode, editLink, viewLink,
  expires}` (new links and join codes for others; the same ones when it is shared already) and `unshare` → `{shared: false, …}` (the recorded links
  and codes are revoked and whoever joined with them is disconnected; the file stays yours on the
  server); `rename {name}` (its name on the server and in your list) and `remove` (the file is
  deleted from the server, whoever is in it is disconnected, it leaves your list and a session
  open on it here ends, its document staying open as a copy) → `{done}`. A wrong token, or
  another file's, is refused. With the server's key instead of an owner token (`key`, or
  `?key=…` in `server`) it manages any file on that server as its operator, those published with
  the key included.
- `collab.serverFiles {server, key?}` lists every file a server keeps, asked with its key (`key`, or
  `?key=…` in `server`) → `{files: [{file, name, created, updated, people, bytes}]}`; each `file`
  goes to `collab.manageFile` with the same server and key. Home ▸ Online ▸ Files on a server… is
  the same in the app.
- `collab.report {reason}` (at most 500 characters) reports the file you joined on a server to its
  operator → `{sent}`; the session's message says when the server kept it, or why not (ten an hour
  per address). Servers older than this version don't take reports (`hosting` is null).
- `collab.peers {}` → the active document's session: `{available, canHost (false in the web
  build), session (its id; null when the document isn't in a session: then `status` is `"off"`
  and the rest is null or empty), status
  (off|connecting|live|reconnecting|failed), reason?,
  attempt?, role (host|guest), me, name, color, fileName, pages, link, url, address, network,
  access (edit|view|comment), readOnly (the active document can't be edited now: view only,
  comment only, or being published), published (a file you published: {server, file, name, edit, view, owner, expires}),
  code (the join code to give others when the document was shared with `collab.share`, else
  null), share ({via: online|local|private, access, shared, editCode, viewCode, commentCode, editLink, viewLink,
  commentLink}, or
  null; `shared: false`: your file on a server, not shared now),
  hosting (what the server of the file you're in says: {open, operator, terms, idleDays, maxFileMb,
  expires}, or null),
  follow, signals (the host passes cursor chat and spotlights on), chat (your cursor chat),
  spotlight (who spotlights, or null), spotlighting (you do), syncing (the document arrived),
  document (the index of the synced open document),
  editing (the text layer you are typing in: {node, layer, caret, selection}, or null), peers: [{id,
  name, color, editing (the text layer they are typing in, same shape, or null), chat (their open
  cursor chat message, or null), presence: {cursor:
  [page, x, y], selection: [ids], viewport: [page, x, y, w, h], editing_text: {node, caret,
  selection?}}}], sessions: [{session, document (the index of its open document; null for a join
  on its way), status, reason, role, fileName, link, peers (how many others are in it)}]}`.
  `sessions` is every session of the app, whichever document is active. Carets and selections
  count characters; someone's typing syncs when they
  finish, so their caret may be past the end of your copy until then. Starting `text.edit.begin`
  in a layer someone else is typing in sets the message "<name> is editing this text too: the
  version finished last is kept" (both edits sync as whole values when each person finishes; the
  last one wins).
- `collab.cursor {x, y}` puts your cursor at a page position (omit both to hide it): an agent's
  pointer. Your selection, page and view go out by themselves when they change.
- `collab.follow {client}` follows that person's viewport; `collab.follow {}` stops (so does any
  pan or zoom of your own, or Escape).
- `collab.share {via: "private", access?, port?, bind?}` hosts the active document privately: always
  encrypted, no server, no join code, and nobody gets in until you let them. `collab.peers` then has
  `private: {waiting: [{id, name, address, access, code, showsCode}], invites: [{id, access, link,
  url, near}]}` (the invites nobody has used), and `link` is the latest of them, with
  its access in `share.access` (both null once every invite is used). While automation roots confine
  the app, `waiting`, `invites`, `link` and `url` are null: an invite is a secret for one person.
  `collab.invite {access?: "edit" | "comment" | "view"}` makes another → `{invite, access, link, url, near}`: each is
  for one person and works once. `near` is null, or while other networks can join (`collab.outside`)
  `{link, url}`: the same invite with this computer's own address, for someone on its network.
  `collab.admit {request}` lets in who waits as `request` (an `id` in
  `waiting`), `collab.decline {request}` turns them away and ends their invite; both return
  `{request, name, admitted}`. `collab.admit` fails, and says why, when they didn't get in: they
  stopped waiting, someone at their address was removed, or the session is full. `collab.decline`
  fails when the session knew they had stopped waiting (nothing is turned away then, and their invite
  stays valid). It learns that only at its next word to them, some seconds after they hung up:
  declined before that, their invite ends as if they still waited, so make another
  (`collab.invite`). Either fails when the session doesn't answer within two seconds, and then nothing is done, now or
  later: whoever waits still does. So does `collab.invite`. An option given as `null`, a list or an object is refused in the commands that share (`collab.share`, `collab.host`,
  `collab.publish`, `collab.invite`, `collab.outside`), and nothing is shared: leave an option out for its default. So are parameters that aren't an object, except
  `params: null` in `run_command` and `batch`, which is the same as leaving `params` out: the
  defaults, so `collab.share` goes online. A name is whatever
  was typed, without the characters that can't be seen: have the person read out the code their app shows and compare it with `code`. Theirs is
  `sessionCode` in their `collab.peers` while they join: always read it from `sessions[]`, in the
  entry whose `session` is the id `collab.join` returned. The top-level `sessionCode` is the open
  file's session, which may be another one (a session the file was in already, or a later join).
  `showsCode` false: their app is from before private sessions and shows none. FigCraft 0.19.0 and
  later can join. `collab.outside {on?}` (default true) asks the home router to let people on other
  networks reach the session, which opens that port to the internet while it is on; `private.outside`
  then is `{status: "off" | "asking" | "open" | "failed" | "kept", address?, reason?, port?, router?}`, and the invites not
  used yet name the open address (`kept`: the router at `router`, its address on your network, didn't
  remove outside port `port`, so remove the FigCraft entry for that port in its settings; it stays
  `kept` until a private session of this app, this one or another, opens that same port on that
  router). Turned off, or closed by the router, it turns away whoever came that way and still waits
  (their invite stays valid); people already let in stay. A `collab.outside` request that
  is refused changes nothing, so what was open stays open: `{"on": "false"}` (`on` must be `true` or
  `false`), no private session, or automation roots that confine the app. An attempt to open that
  fails is different: it leaves other networks closed, also when they were open before, with status
  `failed` (or `kept`, when the router still has a port of an earlier attempt). So don't take an error for closed: to let
  nobody else in that way, send `{"on": false}` and read `private.outside.status` in `collab.peers`. `off` and `failed`: closed. `asking` and `open`: not
  closed. `kept`: the session lets nobody in that way any more, but the router may still have the
  port open. After `{"on": false}` the status is `off` at once, and becomes `kept` a moment later if
  the router didn't remove the port (within some 10 seconds, longer if it was still busy with an earlier request). Quitting the app waits for
  the router to close the port, at most 8.5 seconds; a port it kept, or gave no word on by then, is told at the next start. The router
  leads people to one of ports 47901 to 47916, on which the session listens only while this is on; `port`
  can't name one of them for a session on the network. While
  automation roots confine the app, `collab.invite`, `collab.admit`, `collab.decline` and
  `collab.outside` are refused, whatever servers are allowed.
- `collab.removePerson {client}` removes that person from the session: they are told the session
  is over for them (they keep their copy and don't reconnect), and their address can't join the
  file again while the session runs. Only the person hosting, or the owner of a
  file on a server (with its owner token), can; a server older than this request says it can't.
  Returns `{removed, name}`.
- `collab.cursorChat {text}` shows `text` next to your cursor for everyone in the session (put the
  cursor somewhere first with `collab.cursor`): at most 100 characters, control characters become
  spaces, `""` closes it. Others see it fade 5 seconds after its last change, so send it again to
  keep it up. Without `text` it opens the chat box in the app (`/` on the canvas), which a
  programmatic call never does: it returns `{open}`. Others' messages are each peer's `chat` in
  `collab.peers`.
- `collab.spotlight {on?}` (no `on`: switch) asks everyone in the session to follow your view and
  page; people who join later follow too, and anyone who pans or zooms stops following (the
  spotlight goes on; they can follow again). People with `pref.followSpotlight` off stay where they
  are and can follow by hand. Someone else's spotlight takes over yours. Returns
  `{spotlighting}`. Both commands need a live session whose host is this version or newer (`signals`
  in `collab.peers`); otherwise they say why.
- `collab.highFive {peer}` → `{peer, name, answers}` raises your hand at your cursor to `peer`
  (a client id from `collab.peers`), for everyone in the session to see. `answers` is true when
  their hand is up for you here, so yours answers it. The host decides, on its own clock,
  whether the two hands met within 4 seconds and tells everyone, you included, a moment later:
  then both cursors play a high-five (`clapped` on both hands in `collab.peers`). Otherwise your
  hand waits 4 seconds for theirs, then fades. At most one a second (sooner
  is refused, and the host drops it too); never in the file or the undo history. `collab.peers`
  gives each hand that is up as `highFive: {to, clapped}` (yours at the top level, others' on
  each peer). It needs a live session whose host takes high-fives (`highFives` in
  `collab.peers`); a host that reads signals but is older than high-fives is refused with the
  reason, and nothing is sent. In the app, waving the pointer itself quickly side to side next
  to someone's cursor does the same (not the view panning under it, and not while dragging).
- `collab.emote {kind: heart|thumbsUp|laugh|fire|clap, x?, y?}` → `{kind, x, y, shared, played}` plays a
  reaction in the open file's live session, a design file or a board: a few copies float up and
  fade over about 1.5 s at that page point, for you and everyone in the session, shown with your
  name. Without `x` and `y` it plays at your cursor in the session (`collab.cursor`). It is not an
  edit: nothing goes into the file or the undo history. It needs a live session whose host reads
  signals, and the file in front must be the session's file; otherwise it says why. The host passes
  emotes on within its signal rate limit, dropping the excess, and a host older than emotes drops
  them (`shared: true` says it was sent, not that it arrived). Within 0.15 s of your last emote
  nothing plays, `played` is false and `retryIn` gives the seconds until one would. In the app, holding Y over the canvas of a design file in a
  live session opens a wheel of the five emotes at the pointer; an emote clicked there goes on
  playing at the pointer while the button stays down.
- Styles, variables, collections, modes and comments you create on the session's document take
  ids from your own id space (`S:<n>`, `VariableID:<n>`, … with large numbers), so two people
  creating them at once never overwrite each other's; outside a session ids look as before (`S:1`,
  `VariableID:1`…).
- On the session's document every command (or `batch`, or gesture) is one step of your own undo
  history: `edit.undo` / `edit.redo` take back only your steps and leave what others changed since.
  An edit the host refuses (someone deleted the layer) is rolled back and the reason is the
  session's message. While the connection is reconnecting, editing goes on; the edits go out when
  it is back (the same client, catching up with what it missed).
- `collab.registerLinks {on?}` → `{on, registered}` makes the desktop app the opener of
  `figcraft://` invite links, or stops (no `on`: switch). Only where the app registers them itself
  (Windows, per user); elsewhere it reports the command unavailable. It also sets the
  Preferences checkbox. Starting the app with an invite link (`figcraft "figcraft://join?…"`)
  joins that session.

### Plugins

Sandboxed WebAssembly plugins act through the same commands (see [`plugins.md`](plugins.md) for the
manifest, the ABI and the Rust SDK). Driven with `run_command`: `plugin.import {path}` (a
`figcraft-plugin.json` or its folder) or `plugin.import {manifest, wasm}` (the manifest as an
object or JSON text and the module as base64, for this session only), `plugin.list`,
`plugin.remove {id}`, and `plugin.run {id, command?, params?, fuel?}`, which returns
`{plugin, command, output, logs, calls, fuel, panel}`. A run is one undo step and is rolled back when it
fails; a plugin only reads the document unless its manifest asks for `write`, may be limited to
some commands, and can never touch files, other documents, the undo history, dialogs or other
plugins. A headless MCP session starts with no plugins: import them first. `plugins.runLast` runs
the last plugin command again.

A plugin that shows a panel (API 2) can be used headless too: `plugin.ui {id?}` returns plugin
`id`'s open panel, or without `id` the one opened last (`{plugin, command, title, controls,
values}`, or null; several plugins can have panels open at once), `plugin.event {id, control, value?}`
presses a button (with API 10, a named image too) or sets a field as a click would (the plugin is called back; one undo step;
returns like `plugin.run`, with the updated `panel`), and `plugin.close {id}` ends the session.
Plugin settings are kept per plugin with the preferences (in a headless session, for the session).

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"plugin.run","params":{"id":"org.figcraft.examples.swatch-grid","command":"panel"}}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"plugin.event","params":{"id":"org.figcraft.examples.swatch-grid","control":"palette","value":"Forest"}}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"plugin.event","params":{"id":"org.figcraft.examples.swatch-grid","control":"generate"}}}}
```

Widgets (API 3 and 4, layers on the canvas a plugin draws) are driven the same way: `widget.insert
{plugin, x?, y?}` puts one on the page (centred in the view without a position) and returns `{id,
plugin, state, targets, output, logs, calls, fuel}`; `widget.click {id, target}` clicks one of its
`targets` as a click on the canvas would (the plugin redraws it; one undo step; returns the same);
`widget.list` lists every widget in the file with its plugin, page, state and targets. With plugin
API 4 a widget can have editable text fields and a property menu (both listed with it, as `fields`
and `menu`): `widget.setText {id, field, value}` sets a field as typing in it would (the value,
at most 1,000 characters, goes into the state under the field's name and the plugin redraws; one
undo step), and `widget.menu {id, item, value?}` uses a menu item (a toggle's `value` is `true` or
`false`, by default the opposite of now; a colour's is one of its options). With API 5 a widget's
callback can open its plugin's panel: `plugin.ui` shows it (`command` is `widget`) and
`plugin.event` uses it, the plugin redrawing the widget in the same undo step. A widget's state is
layer data, so it is saved, undone and synced with the file.

```json
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"widget.insert","params":{"plugin":"org.figcraft.examples.counter"}}}}
{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"widget.click","params":{"id":12,"target":"increment"}}}}
{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"widget.list","params":{}}}}
{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"widget.setText","params":{"id":12,"field":"label","value":"Votes"}}}}
{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"widget.menu","params":{"id":12,"item":"big"}}}}
```

Plugins from a `figcraft-server`'s plugin directory ([`plugins.md`](plugins.md#plugin-directories)):
`plugin.directory.list {server?, query?}` lists the latest version of each plugin with the
permissions it asks for (`access`, `commands`), its size and SHA-256, and `installed` / `update`;
`plugin.directory.install {id, version?, confirm: true, sha256?}` downloads it, checks the SHA-256 and
installs it for the session (an agent must pass `confirm: true`, after showing its user the
permissions: without it nothing is downloaded); `plugin.directory.updates {}` asks the directories the
installed plugins came from for newer versions (`updates`, with `permissionsChanged` for those that
ask for other permissions); `plugin.directory.publish {path | plugin, server}` and
`plugin.directory.unpublish {id, version?, server}` need the server's key in `server`
(`ws://host:port/?key=…`).

```json
{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"plugin.directory.list","params":{"server":"ws://127.0.0.1:47900/"}}}}
{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"plugin.directory.install","params":{"id":"org.figcraft.examples.swatch-grid","confirm":true}}}}
```

### Developer Mode

- **Pages as React + Tailwind:** `inspect.code {id, language: "tailwind"}` writes a layer tree as a
  React function component styled with Tailwind CSS v4 utilities and no stylesheet. Auto layout
  becomes `flex`/`flex-col`/`gap-*`/`p-*` on the 4px spacing scale, fixed-width auto layout frames
  and text become fluid (`w-full max-w-[960px]`; as wide as the frame: `w-full`) and a frame's
  fixed height a minimum, per-side strokes become `border-b` and the like, and instances are
  inlined with their overrides (component code is `language: react`), except instances whose component
  is connected to code (`codeConnect.set`/`codeConnect.import`, React): those are their snippet, e.g.
  `<Button variant="outline">{"See examples"}</Button>`, with each import once at the top. A design
  system mapped to shadcn/ui this way exports pages that use the project's own components. Bound variables become theme
  utilities (`bg-accent`, `rounded-card`, `text-muted`) that `variable.export {format: "tailwind"}`
  declares: `@import "tailwindcss";` and an `@theme static` block (every token is emitted, also those only read through `var()`) named by namespace (`--color-*`,
  `--radius-*`, `--text-*`, `--spacing-*`, `--font-*`; a number's namespace and unit come from what
  layers bind it to), other modes on `[data-<collection>="<mode>"]`. With `mobile: <frame id>` (the
  same layer names, mobile layout) the code is mobile first: the mobile frame's classes, the
  desktop frame's that differ behind `lg:` (a mobile `max-width` is dropped as the phone's own width,
  unless desktop has the same cap: a fixed-size layer such as a badge keeps `max-w-[48px]` at every
  width), and layers only on desktop `hidden` plus `lg:flex`
  (auto layout frames) or `lg:block` (other layers).
- **Component code:** `inspect.code {id, language: react|leptos|vue|swiftui|compose|arkui|flutter|uno}` on a component,
  a component set or a variant writes the component as a reusable unit: React (TSX) with a props
  interface, Leptos with a `#[component]` function (`#[prop]` defaults, `view!` markup), Vue as a
  single-file component (`<template>`, a `<script setup>` with `defineProps` and its defaults, a
  `<style scoped>`; a slot layer is Vue's own `<slot>`, so it takes no prop), SwiftUI
  with a `View` struct, Compose with a `@Composable` function, ArkUI with a `@Component` ArkTS
  struct (`@Prop` parameters, `@BuilderParam` for swaps and slots), Flutter with a `StatelessWidget`. Its component properties are the
  parameters, with their defaults: variant properties become string unions (React, Vue) or enums,
  booleans become flags around the layers they show, text properties strings, instance swaps views
  (`React.ReactNode`, Leptos `ViewFn`, `AnyView`, a composable lambda, an ArkUI builder, a `Widget`) and slots
  optional content.
  Every variant of a set shares one definition; in React, Vue and Leptos the other variants'
  differences become CSS rules on `data-*` attributes. A Vue template holds no arbitrary
  expressions, so what React writes as a braced expression has its own spelling there: text is
  `{{ prop }}`, a boolean property's layer carries `v-if="prop"`, and a binding is
  `:prop="value"`. On an instance (or a layer tree containing
  instances) each instance is a call passing only the values it changes, e.g. `<Button
  state="Hover" label="Buy" />`, `<Button state=ButtonState::Hover label="Buy" />`,
  `<Button state="Hover" />`, `Button(state:
  .hover, label: "Buy")`, `Button(state = ButtonState.Hover, label = "Buy")`, `Button({ state:
  ButtonState.Hover, label: "Buy" })`, `Button(state: ButtonState.hover, label: "Buy")`. Names are escaped and
  unique (keywords get a suffix, `default` → `defaultValue`, Rust's `type` → `type_`; Leptos names
  are snake_case, Dart enum members lowerCamel; names that would shadow framework types get one too, `Text` → `TextComponent`). `inspect.componentCode
  {id?, language?}` returns the parts: `{component, name, set, properties: [{name, param, type,
  default, value? (instances)}], definition, usage? (instances)}`.
- **Uno C# Markup:** `inspect.code {id, language: uno}` (aliases `csharp-markup`, `cs-markup`) writes the layer and its subtree as a
  `UserControl` class (file-scoped `namespace MyApp;`, the class named after the layer plus `View`, internal) whose constructor builds the
  tree with Uno C# Markup (`Uno.Extensions.Markup`) and ends with `Content = root;`. Each element is a local with fluent property setters;
  its children are added with `parent.Children.Add(child)` or `parent.Child = child`, never the fluent `.Children(…)` / `.Child(…)`,
  whose load time doubles with every level of nesting. A frame with horizontal or vertical auto layout is a Toolkit `AutoLayout` that takes
  the box itself (`Background`, `BorderBrush`, `BorderThickness`, `CornerRadius`, `Opacity`) with `Orientation`, `Spacing`, `Padding` (less
  the stroke weight unless the layout includes strokes; where a side would go negative the border sits behind the layout in a `Grid`),
  `PrimaryAxisAlignment`, `CounterAxisAlignment` and `Justify`; space around and evenly are written as space between, baseline alignment
  is a `// not mapped: …` note. A wrapping layout is a Toolkit `FlexPanel` (Uno Toolkit 10 or later; `using Uno.Toolkit.UI;`) with
  `Direction`, `Wrap(FlexWrap.Wrap)`, the gap as `ColumnGap` in a row (`RowGap` in a column) and the cross gap between lines as the other
  one (left out where space between makes the gaps), `Padding`, `JustifyContent` (`FlexJustify`), `AlignItems` and `AlignContent`
  (`FlexAlign`: the cross alignment, or space between when the lines are spread; left out at the default `FlexStart`); the panel has only a
  `Background`, so a frame with a stroke or rounded corners puts a `Border` with its box behind the panel in a `Grid`. A filling child is
  `.FlexPanel(grow: 1, alignSelf: FlexAlign.Stretch)`. The children
  that ignore the layout take no place in its lines and keep their paint order: each goes with the child in the lines that paints just
  under it (below them all, the lowest), which becomes a `Grid` in its place in the line (taking its attached calls) holding that child
  and a `Canvas` over it (under it for the lowest) with the other at `.Canvas(left:, top:)`, its offset from that child; a `LayoutUpdated` handler on the `Grid` keeps it where its
  constraints put it in the frame as sized now (right, bottom and centre move it, left-and-right, top-and-bottom and scale also size it;
  a text keeps its half-leading), less where the `Grid` sits in the panel, when the lines reflow. With no child in
  the lines they go in a `Canvas` over the panel, both in a `Grid`, each with a handler of its own that keeps it to its constraints against that canvas (in slot content too). Slot content passed in is placed the same way; a wrapping slot always
  has the `Canvas` over its panel, and content placed on a canvas (`Canvas.Left` set) goes there instead of in the lines. Children are sized per axis: fixed writes `Width` /
  `Height`, hug writes none, fill stretches with `.AutoLayout(primaryAlignment:, counterAlignment:)`, `MinWidth` / `MaxWidth` / `MinHeight`
  / `MaxHeight` go on the child; a child that ignores the layout is `.AutoLayout(isIndependentLayout: true)` at its offset as a `Margin`
  (a hugging parent with one is written at its current size), and "first on top" is a descending `.Canvas(zIndex: n)`. A grid is a `Grid`
  with `ColumnDefinitions` / `RowDefinitions` (pixels, `Auto`, whole-number stars: fractional shares are scaled up to a factor of 100 or
  rounded with a note; at most 64 tracks per axis), `ColumnSpacing` (the layout's gap) and `RowSpacing` (its cross gap), and each child in
  its cell with `.Grid(row:, column:, rowSpan:, columnSpan:)` and its alignment in the cell. A frame without auto layout, a group or a
  rectangle is a `Border` holding a `Canvas` whose children carry `.Canvas(left:, top:)`, with a stroke and children a `Grid` with the
  border behind; one `// warning:` comment above the root counts such frames. Text is a `TextBlock` (`FontFamily`, `FontSize`,
  `FontWeight`, `FontStyle`, `Foreground`, `LineHeight`, `CharacterSpacing` in thousandths of an em, `TextAlignment`, `TextWrapping`,
  `TextTrimming`, `MaxLines`, `TextDecorations`; case is applied at run time; style runs are `Inlines` of `Run`s); an explicit line height
  moves it down by the half-leading `(L - (ascent + descent) / upem * size) / 2` of the face FigCraft draws with (a top padding and a
  negative bottom margin in a panel, the offset in a `Canvas`), so the code depends on the fonts installed where `inspect.code` runs;
  with the family missing it is a note; a line height below the font's natural height keeps `LineHeight` and adds `LineStackingStrategy.BlockLineHeight`, with no shift. Vectors, booleans and shapes are a
  `Microsoft.UI.Xaml.Shapes.Path` with `Data("F1 M …")` (`F1` non-zero, `F0` even-odd; at most 5,000 elements), one solid `Fill` and one
  solid `Stroke`; gradients, several fills or strokes, effects and bigger outlines are an `Image` on `ms-appx:///Assets/<name>.png` with a
  comment to export it. Image fills are an `ImageBrush` on `<name>.png` (names lowercase ASCII starting with a letter, unique in the
  snippet, never a Windows device name such as `con`; `inspect.code` doesn't write the files, `inspect.exportUno` below does). Shadows, blurs, blend modes, masks, gradients beyond the first stop, pattern fills, stroke alignment other than inside,
  corner smoothing and arcs are `// not mapped: …` comments. A component (or set) is a `public sealed partial class Card :
  UserControl` whose constructor takes its properties as optional named parameters: text `string`, boolean `bool`, a variant
  property a `public enum CardSize { Small, Large }` (component and property name), an instance swap a `FrameworkElement?` that
  defaults to its component (`icon ??= new HeartIcon();`), a slot a `Func<IEnumerable<FrameworkElement>>?` whose elements replace
  the slot layer's own children (`if (content is not null) … else …`). Bound layers read the parameter: `.Text(title)`,
  `.Visibility(showDot ? Visibility.Visible : Visibility.Collapsed)`, and the swapped element in place of the nested instance.
  An instance is `new Card(title: "Buy")`, passing only the values it changes (slot content as a lambda that builds the elements
  and returns them, `() => { …; return [badge]; }`); in a layer tree it is placed like any element and its layers are not spelled
  out. A parameter that is a C# keyword is written verbatim (`@event`), a class that would hide a WinUI type the code uses takes
  `Component` (`GridComponent`), and locals never take a parameter's name. `inspect.componentCode {language: uno}` returns the
  same parts as for the other languages; `inspect.code` on an instance writes its call as a comment above the namespace, since
  no statement may come before a file-scoped namespace.
- **Uno code as a folder:** `inspect.exportUno {id?, dir?, zip?}` writes the layer's Uno code (the same text `inspect.code
  {language: uno}` returns) as `<Class>.cs` into `dir`, with every PNG it refers to at the path it uses: `ms-appx:///Assets/<name>.png`
  is `Assets/<name>.png` in the folder. Asset names are unique across the whole file (also between the view, slot content and a
  component's definition). An image fill's picture is the file's own PNG byte for byte, or re-encoded as PNG when the file holds
  another format; a layer a path can't draw is rendered by itself at 2x in its own coordinates (the frames around it don't turn or
  clip it), visible even when hidden (a component property may show it), and without its own opacity and rotation, which the code
  sets on the `Image`. Files already there are replaced. Without `dir`, each file comes back as base64 `data`, or with `zip: true` all of them as
  one base64 zip. → `{files: [{path, bytes, source: code|original|converted|rendered, id, file? | data?}], skipped: [{path, id, why}],
  dir?, data?}`; an asset that can't be made (the file doesn't hold the image) is listed in `skipped` and its path stays missing. The
  Inspect tab's Code section offers the same as **Export to folder…** under Uno code (a zip download in the browser).
- **Code connect:** link a component (a variant links its set) to the code component it is built
  as, per language (`react`, `leptos`, `vue`, `swiftui`, `compose`, `arkui`, `flutter`, `uno`, `raw`; Uno's import path is a C#
  namespace, `importPath: "Acme.Ui"` giving `using Acme.Ui;`, its default template `new AcmeCard(title: {title})`): `codeConnect.set {id?, language?, importPath?,
  name?, template?}` (undoable; fields left out keep their value; the defaults are the generated
  name and a call passing every property) → `{component, language, code, unknown}`. Templates are
  text, never executed: `{property}` (its name or parameter name) is the instance's value escaped
  for the language (React and Leptos keep the markup's braces, so `size={size}` gives
  `size="Large"` and `disabled={disabled}` gives `disabled={true}`; a Vue binding takes an
  expression, so `:size={size}` gives `:size="&quot;Large&quot;"` and `:disabled={disabled}` gives
  `:disabled="true"` — the string keeps its JS quotes as entities, and a static attribute
  (`size={size}`) takes plain text; a
  component swap is the component itself, `:icon={icon}` giving `:icon="Icon"`; a string that needs
  escapes keeps them inside the value, where the attribute's own quotes become `&quot;`; Leptos
  imports with `use
  <importPath>::<name>;`), `{property ? "a" : "b"}` inserts one of two
  strings, any other `{…}` stays as written (`unknown` lists placeholder names that aren't
  properties). Then `inspect.code` on an instance or the component returns the import line and the
  snippet instead of generated code (`connected: true`), connected instances inside a generated
  layer tree (also in a component's definition, in the content an instance puts in its slots, and
  the components a connected template's instance swaps place) are their snippet with their import
  lines once each at the top of the code, per language, and `inspect.componentCode` returns `connected: {importPath, name,
  template, import, code}` with the snippet as `usage`. Example: template `<Button
  variant="primary" icon="{Has icon ? "cart" : "none"}">{label}</Button>` with import path
  `@acme/ui` gives `import { Button } from "@acme/ui";` then `<Button variant="primary" icon="none">{"Buy
  now"}</Button>`. `raw` is for template languages used without an import, such as Blade,
  Django, ERB or Twig: no import line (`importPath` is refused), and each value goes into the
  template as plain text, with nothing escaped or quoted. `<livewire:card title="{Title}" />` gives
  `<livewire:card title="Buy now" />`. A new raw link's template is `<Name prop="{prop}" … />`. In
  `inspect.code {language: raw}`, a layer that isn't connected in raw comes back as HTML + CSS, and
  `inspect.componentCode` doesn't take `raw` (a template has no component definition).
  `codeConnect.remove {id?, language?}` (no language: all). `codeConnect.export
  {path?}` → `{text, links}` (or writes the file): `{version: 1, links: [{component, language,
  importPath, name, template, source?, values?, notes?}]}`, sorted, meant to live in the code
  repository as `figcraft.connect.json` (writing a file that's there keeps its other top-level keys
  and the links of components this design doesn't have, so several designs can share one file; a
  file there that isn't a connect file it can read is left alone and the export refused); `codeConnect.import {json | path}` → `{linked, warnings}` links each
  entry to every component or set with that name (one undo step; at most 5,000 links and 4 MB;
  templates up to 4,000 characters, names 100, import paths 300; invalid entries, a malformed `values`
  among them, are skipped with a warning). A link can also say where the code component lives (`source`, a path inside the
  repository), what a property's design values are called in code (`values`:
  `{"Variant": {"Primary": "primary"}}`, so `{Variant}` renders `primary`; a value without an entry
  keeps its design name; `{Variant ? "a" : "b"}` still reads the design's value) and `notes`, through `codeConnect.set`, the file and the Inspect tab.
  `codeConnect.list {ids?, unmapped?, root?}` → `{components: [{id, name, type, mapped, properties,
  links: [{language, importPath, import, name, template, snippet, source?, sourceFound?, values?,
  notes?}]}], mapped, unmapped}` answers which code component each design component is; with `root`
  it says whether each `source` exists there. `get_node` lists a component's links as `codeLinks`. In the app, the Inspect tab's
  Connect to code section edits them in the Code section's language, with a live preview and a
  Connected badge. An editor extension isn't needed: agents and editors read the same snippets
  through this server. Plugins whose manifest asks only for `read` also run from the Inspect tab,
  with their panels (`plugin.ui`); their callbacks can only read.
- **Dev resources:** links for developers (docs, code, tickets) on any layer, each a URL and a
  name. `devResource.add {id?, url, name?}` → `{id, index}` (no name: the URL without its scheme,
  `www.` and a trailing slash; no page title is looked up), `devResource.edit {id?, index, url?,
  name?}`, `devResource.remove {id?, index?}` (no index: all of the layer's own), all undoable, and
  `devResource.list {id?}` → `[{name, url, index? (its own), from? (the layer it comes from)}]`: an
  instance lists its own, then its main component's and that component's set's (read-only); a
  layer inside an instance shows its main layer's and takes none of its own. URLs must be `http://`
  or `https://` with a host, without spaces or control characters, at most 2,048 characters; names
  are clipped to 200 characters; a layer holds at most 32 links. Links are data: never fetched or
  opened by the engine (the app opens one when it is clicked). `get_node` and `inspect_document`
  list them as `devResources`; the Inspect tab lists, adds, edits and removes them.
- **Measurements kept on the canvas:** distances a developer leaves on the canvas for everyone.
  `devMode.addMeasurement {from? (default the first selected layer), to?, side?}` → `{from, index,
  lines}` places one between `from` and `to` (a layer on the same page), along one side of `from`
  (`side`: `top`, `right`, `bottom` or `left`: that side's length) or, with neither, to the layer
  around `from`; `devMode.removeMeasurement {from?, index?}` → `{removed}` (no index: every one
  starting from the layer); both undoable. `devMode.measurements {page?, id?}` → `[{from, fromName,
  index, to?, toName?, side?, labels, lines: [{x0, y0, x1, y1, label, dashed}]}]` lists those on a
  page (default the current one; `id`: only those from or to that layer), with their lines in page
  space measured from the layers' current bounds, so they follow the layers. A measurement is
  stored on the layer it starts from (`get_node` lists them as `measurements: [{to} | {side}]`),
  saved with the file and synced; the same two layers are measured once (either way round), a
  layer starts at most 64. One whose other layer was deleted or moved to another page isn't listed
  or drawn (an undo brings it back); a copy keeps the side measurements and those to layers copied
  with it. In the app, Developer Mode draws them with the hover redlines, and the Inspect tab lists them
  (with nothing selected, every one on the page), selects a measurement's layer on a click, removes
  one with −, and places new ones from its Add measurement menu.
- **Annotations:** notes for developers on any layer, each with optional pinned properties that
  Developer Mode shows with their current values (and the style or variable behind them).
  `annotation.add {id?, label?, properties?}` (a note, pinned properties or both; returns `{id,
  index}`), `annotation.edit {id?, index, label?, properties?}` (`properties` replaces the list),
  `annotation.remove {id?, index?}` (no index: all of the layer's), all undoable, and
  `annotation.list {ids? | id? | page? ("all")}` → `{annotations: [{id, name, index, label,
  properties: [{property, label, value, token?, color?}]}]}` (`value` is null when the layer doesn't
  have that property). Pinnable ids: `width`, `height`, `top`, `left`, `rotation`, `opacity`,
  `cornerRadius`, `direction`, `gap`, `padding`, `alignment`, `fontFamily`, `fontStyle`,
  `fontSize`, `lineHeight`, `letterSpacing`, `textAlign`, `fill`, `stroke`, `strokeWeight`,
  `effects`. A layer holds at most 64 annotations; notes are capped at 5,000 characters. They are
  saved with the file (`get_node` lists them as `annotations`); instances don't inherit their
  main's annotations and keep their own across main edits. In the app the Inspect tab draws them
  as callouts beside their layers and edits them in its Annotations section.
- **Annotation categories:** every annotation can have a category, drawn as the colour of its
  callout: the defaults are Development, Interaction, Accessibility and Content, and a file can add
  its own. `annotation.add` / `annotation.edit` take `category` (an id or name; `null` clears it)
  and `annotation.list` returns `category: {id, name, color}` and filters with `{category: id |
  name | "none"}`. `annotation.categories {}` → `{categories: [{id, name, color, count}]}`;
  undoable `annotation.addCategory {name, color?}` → `{id}` (a new one takes the first unused
  colour), `annotation.editCategory {id, name?, color?}` (rename, recolour; ids stay) and
  `annotation.removeCategory {id}` (its annotations stay, uncategorised). Names are unique (ignoring
  case), up to 64 characters; at most 64 categories. Files keep the list only once it differs from
  the defaults (old files open with the defaults). In the app, with nothing selected, the Inspect
  tab filters the callouts by category and edits the categories (colour, name, delete, add); each
  note has a category menu.
- **Screen sizes:** a file has no breakpoints, so the designer states what happens at other sizes and
  agents read that rather than guess. Undoable `responsive.set {ids?, viewport, group?}` marks frames
  or sections as the `mobile`, `tablet` or `desktop` version of a design (`null` clears the mark;
  `group` names the design, and `null` goes back to each frame's name). Undoable `responsive.rule {id?,
  text}` adds a note to the **Responsive** annotation category, making the category if the file lacks
  it; the note keeps to `annotation.add`'s limits, and pages are refused. Developer Mode makes both
  edits, as it does annotations. `responsive.list {}` → `{versions: [{group, frames: [{id, name, viewport,
  width, height, page}]}]}`, narrowest first; with `ids` or `id`, what is stated about those layers,
  the layers above them and those inside them: `{explicit, versions, rules: [{id, layer, text}],
  truncated?}` (`truncated`: too many layers to read every rule). Nothing is inferred from names or
  sizes, and stored values that aren't one of the three versions are ignored. `design_context` gives
  the same for its target under `responsive`. Marks are layer data (`figcraft.viewport`, `figcraft.viewportGroup`), so they save and sync
  with no change to the file format. In the app, a frame's or section's Inspect tab has a **Screen sizes** section.
- **Ready for dev:** frames at the top of a page or section, and sections, carry a handoff status
  (`node.set {devStatus: none|readyForDev|completed}`; other layers are refused a status).
  `inspect.readyForDev {status?: readyForDev|changed|completed|any, page?}` lists them across pages
  (or on one page) in page and layer order: `{items: [{id, name, page, status, changed}]}`
  (`changed`: ready for dev or completed, and edited since). The Inspect tab sets the status of the selected
  frames and, with nothing selected, lists them with a status filter (Ready for dev, Changed (either
  status), Completed, Any status; changed ones carry a Changed or Completed, changed badge; click one to go to it, or its focus
  button to open it in the focus view). In the app's Developer Mode the canvas only inspects: presses
  select (and pan, and comment), never move, resize, draw or edit text and vectors, and the menus
  and shortcuts refuse commands that edit the design (Developer Mode's own annotations, statuses, dev
  resources, measurements, code connections and comments still work); choosing a drawing tool in
  the toolbar goes back to the design, and the layers panel only selects and expands. Commands sent over MCP or the control channel aren't affected.
- **Compare changes:** when a layer marked Ready for dev or Completed first changes (it turns "Changed"), the
  file keeps a copy of it and everything in it as it was just before that edit (saved in the
  `.figcraft` file only while there is a change; resolving the change, marking it again, another
  status or deleting it drops the copy, so the next change compares with that state).
  `dev.compare {id?, version?, show?}` → `{id, name, changed, snapshot, added, removed, modified,
  truncated, version: {id, name, time} | null, changes: [{id, name, type, change: added|removed|changed, depth, layers, properties?: [{section,
  property, before, after, text}]}]}`: layers matched by id, added and removed ones listed as a
  whole (`layers` counts what's inside), changed ones with their properties formatted like Inspect
  (`width 120 → 136`, `fill #FF0000 → #E03030`, `text “Welcome” → “Hello”`, `parent Badge → Screen`,
  `order 3 → 1`, `component Card → Card 2`, auto layout, typography, strokes, effects, corner radius,
  opacity, visibility, name), nested layers and instance contents included. `snapshot: false` means
  the frame changed before copies were kept (an older file). `show: true` opens the compare view in
  the app: before and now side by side (or overlaid with a slider), changed layers outlined (added
  green, changed orange, removed red), the list of changes and Resolve change. With `version` (an id
  from `version.list`) any top-level frame or section, with a status or not, is compared with that
  saved version instead (a layer the version doesn't have was added as a whole); without it a
  ready-for-dev or completed layer is compared with its copy. The compare view picks it at the
  bottom (Compare with: When marked ready or When marked completed, or a version; a frame without a
  status compares with the newest version), and `ui.set {devCompareVersion}` sets it.
- **Focus view:** `dev.focus {id? | direction: next|previous}` → `{id, name, page, index, count}`
  shows one top-level frame or section alone on the canvas (fitted, selected, other layers neither
  drawn nor hit), switching page when needed; `direction` steps through the ready-for-dev frames
  across pages, wrapping around. `dev.unfocus {}` ends it, as do Escape (once the frame or nothing
  is selected), leaving the page or deleting the frame. `dev.unfocus`, Escape and the bar's exit
  control return to the page, centre and zoom where focus began, even after stepping to other pages
  (the current view stays when that page was deleted); going to another page by hand (the Pages
  list, selecting a layer there such as a Ready for dev row, opening a comment, undo) ends focus where it is,
  and the next focus starts from the view then. Viewing a saved version suspends focus view
  (`dev.focus` is refused and `dev.unfocus` leaves it be). Switching saved versions keeps the preview's
  centre and zoom. Back to current version restores the focused frame on its pre-preview page, at its
  pre-preview centre and zoom. The app shows a bar with the frame's name
  and status, Compare changes, previous / next and exit; `inspect_ui` reports `devFocus`.

### Effects

`component.playground {id?, properties? {name: value}, language?, path?, scale?}` tries a component
with other variant, boolean, text (and instance-swap) property values on a copy and returns its
properties with their values, its code and, with `path`, a PNG of it. A slot takes the id of a
component or component set in the file to fill it with one instance of it (a set's default variant),
or `null` (or `""`) to leave it empty; a slot left out shows the main's default content, and an id
that isn't a component is refused. The document doesn't change.

`style.bind {style, field, variable?}` binds a variable inside a shared style (no `variable`:
unbinds): `fill` or `fills/<i>/color` and `fills/<i>/stops/<j>/color` on a paint style,
`effects/<i>/<color|radius|spread|offsetX|offsetY|startRadius>` on an effect style,
`layoutGrids/<i>/<size|count|gutter|offset>` on a grid style, `fontSize`, `lineHeight`,
`letterSpacing`, `fontWeight` (numbers; a weight picks the family's face nearest it and sets the
`wght` axis of a variable font), `fontFamily`, `fontStyle` (strings; a bound weight and a bound style
name replace each other) on a text style. Each layer using the style shows the
field in its own modes and stays linked; `style.list` gives a style's `bound` map. With `library`
(an enabled library), `variable` is one that library publishes: it is copied in as a linked,
read-only copy and the style binds that copy, in one step.

`effect.add {ids?, type? | effect?}` adds an effect (`dropShadow`, `innerShadow`, `layerBlur`,
`backgroundBlur`, `noise`, `texture`, `glass`, `shader`) with its defaults, or the full `effect` object;
`effect.set {ids?, index, effect}` replaces one. A layer paints its drop shadows first, then its
fills, inner shadows, children and strokes (strokes draw over inner shadows), with layer blur,
noise, texture and shader over the result. A group has no outline of its own: its inner shadows are cast
from around what its layers draw together, over them, and its background blur and glass show
through the outlines of its layers.

- **Blurs** (`layerBlur`, `backgroundBlur`) are uniform (`{"radius": 8}`) or progressive:
  `{"type": "layerBlur", "blurType": "progressive", "startRadius": 0, "radius": 24, "startOffset":
  [0.5, 0], "endOffset": [0.5, 1]}` ramps the radius linearly from `startRadius` at `startOffset` to
  `radius` at `endOffset`, points in the layer's unit box (0–1 across and down, like a gradient's
  handles; before the start and past the end the radius stays). Radii above 10,000 draw as
  10,000. In the app, the Design panel's blur row picks Uniform or Progressive, and while a
  progressive blur's settings are open its start and end points are handles on the canvas.
  Generated CSS leaves progressive blurs out (CSS blurs are uniform); Inspect lists the ramp.
- **Shader** (`shader`) draws a generated pattern over the layer's pixels, from `color` to
  `secondary` (each with its opacity) with the shader's `blend` mode, within the layer's own
  coverage (it changes colours, not opacity: a translucent fill or a soft edge stays as it was): `pattern` is `waves`
  (parallel bands), `rings` (around the layer's centre), `swirl` (three arms turning round the
  centre) or `plasma` (overlapping waves); `scale` is one period in document units (0.5–10,000)
  and `angle` turns the pattern clockwise in degrees. The pattern is in the layer's own
  coordinates: it moves, turns and scales with the layer, and scaling the layer scales `scale`.
  For example `{"type": "shader", "pattern": "rings", "scale": 24, "color": "#3366FF80",
  "secondary": "#FF5A9980"}`. Over a background blur or glass in the same layer it recolours them
  too; PDF and SVG then embed the layer with them in it, as one image. Generated CSS and `.fig`
  export leave it out with a note.
  - **Shader code:** `pattern` `code` draws the value its `source` works out at every point, from
    0 (`color`) to 1 (`secondary`), clamped; `params` are named numbers the source reads
    (`[{"name": "speed", "value": 2}]`). The source is one expression, after any number of
    `let name = value;` lines; `//` starts a comment. Inputs: `x` and `y` (the point about the
    layer's centre, turned by `angle`, in periods of `scale`), `time` (seconds) and `pointer.x`,
    `pointer.y` (in the same units as `x` and `y`). In the prototype player `time` counts the
    seconds since the screen or overlay showed and `pointer` follows the pointer over it, and with
    the Motion timeline open `time` is the playhead and `pointer` the pointer over the canvas: the
    layer redraws each frame they change, through Smart Animate transitions too. A pattern fill's
    cells play their source's `time` and read `pointer` at its centre. The editing canvas, a still drawing and every export use
    `time` 0 and the pointer at the centre. Constants `pi` and `tau`; operators `+ - * / %` and unary `-`,
    with brackets; functions `sin cos tan asin acos atan atan2(y, x) sqrt exp ln pow(a, b) abs
    sign floor ceil round fract min(a, b) max(a, b) clamp(v, lo, hi) mix(a, b, t) step(edge, v)
    smoothstep(lo, hi, v) length(x, y)`. There are no loops: a source is refused when it would
    take more than 256 steps a pixel or nest more than 32 values deep, when it is longer than
    4,000 characters, or when the shader has more than 32 `params`. A source with an error, or
    one refused, is kept but draws nothing (the layer looks and exports as without the effect);
    `effect.add`, `effect.set` and `node.set` with `effects` still succeed and say why in
    `warnings`, with the character where it went wrong; opening a file that holds one says so too
    (the layer and the reason, among the open's `repairs`), and keeps the code as written. The four built-in patterns written this
    way draw the same pixels, for example rings: `0.5 + 0.5 * sin(tau * length(x, y))`, and
    swirl: `0.5 + 0.5 * sin(tau * (length(x, y) + 3 * atan2(y, x) / tau))`.
  - **In the Design panel:** a code shader's settings show its source in a code field, saved
    when the field loses focus (Tab, or a click elsewhere) as one undo step; code left unfinished
    when another layer is selected is dropped. Why the code can't be drawn shows under the field,
    with its line, and the field stays editable. Each name the code reads that the language
    doesn't define (not an input, constant, function or `let` name) becomes a parameter with a
    number field of its own: a new one starts at 1, one still read keeps its value, and one no
    longer read goes. Each parameter edit is one undo step. Through `effect.set`, `source` and
    `params` are set as given, without this.
- **Exports:** PNG, PDF and SVG draw the same pixels as the canvas. PDF and SVG keep layers vector
  and embed images for what vectors can't show: background blur and glass (from what lies under
  the layer: on the page in PDF, among the exported layers in SVG), layer blur, noise, texture and shader
  in PDF; noise grains (an image over the vector layer), texture, shader and progressive layer blur (the
  layer whole) in SVG, where uniform layer blur and shadows stay SVG filters.
- **PDF for print:** a bleed grows each page by that much on every side and shows what lies past
  the frame there (the frame's fills reach out to the bleed edge with gradients and images in
  place, its children are clipped to the bleed instead of the frame, nothing is drawn past it);
  a page of one frame is trimmed to the frame's box (its shadows go into the bleed). Crop marks
  (at the trim's corners) and bleed marks (at the bleed's) are 0.25 pt hairlines 18 pt long,
  starting 3 pt outside the bleed, in registration colour. MediaBox is the sheet, BleedBox the
  trim grown by the bleed, TrimBox the frame. CMYK converts every colour (fills, strokes, text,
  gradient stops, images and rasterised effects) from sRGB with `K = 1 − max(R, G, B)`,
  `C = (1 − R − K) / (1 − K)` (M and Y alike), deterministic: the file is DeviceCMYK.
  `outputIntent: true` (turns `cmyk` on; with `cmyk: false` it is refused) also names an ICC
  profile FigCraft generates from that conversion as the file's output intent (`GTS_PDFX`,
  condition `Custom`), so viewers and print software know which colours the CMYK stands for; the
  profile describes the arithmetic, not a press. Soft masks stay RGB (they aren't printed) and transparency groups blend in
  RGB, as the PDF writer declares them.

### Brushes and pen pressure

- `stroke.brush {ids?, preset, spacing?, sizeJitter?, rotationJitter?, scatter?, seed?, reversed?}` draws a
  layer's stroke with a brush (`preset: null` back to a plain stroke; a layer without a stroke gets
  a black one); `node.set {brush}` takes the same (a preset id, an object or `null`) and `get_node`
  shows `brush`. Stretch brushes bend one shape along each subpath: `taper`, `ink`, `ribbon`,
  `bristle`. Scatter brushes drop copies along it every `spacing` stroke weights (default 1.5; at
  most 5,000 copies a path): `dots`, `stars`, `confetti`, `leaves`, varied by `sizeJitter` (0–1),
  `rotationJitter` (0–1, up to half a turn) and `scatter` (0–4 weights off the path), repeatably
  from `seed`. `reversed: true` draws the brush from the path's end to its start: a stretch shape
  turned end for end, scatter copies laid from the end and pointing back (the stroke panel's
  direction button next to the brush). The stroke weight sets the brush's size and a width profile
  scales it along the path, staying with the path when the brush is reversed. Brushes draw on the canvas, in PNG, SVG and PDF (as filled outlines) and `vector.outlineStroke`
  flattens them; dashes don't apply to brushes. The layer's caps and joins don't change a brush,
  but a point's own (`vector.edit.strokeCap`, `vector.edit.strokeJoin`) do: a stretch brush draws a
  point's join on the outside of a bend there, on each strand of the brush and as far out as the
  brush is wide there, and a point's cap where an open path starts or ends on it, as wide as the
  brush is at that end (a pointed end, as the taper's, stays pointed). A scatter brush draws no joins,
  and a point's cap as a whole disc or square a weight wide, centred on the path's end. A point's own arrow cap puts an arrowhead there.
- **Dynamic strokes**: `node.set {dynamicStroke: {frequency?, wiggle?, smoothing?}}` draws a
  layer's stroke along its path wobbled from side to side like a hand-drawn line (`true` takes the
  defaults, `null` or `false` follows the path again; `get_node` shows `dynamicStroke`). Keys left
  out keep the layer's own values (the defaults on a layer without one), so one setting can be
  changed on several layers at once. `frequency` is how often it turns, per 100 px of path (0.1–100,
  default 10; at most 5,000 turns a subpath, fewer on paths too long to measure otherwise), `wiggle`
  how far it strays at most, in px (0–100, default 2; 0 turns it off), and `smoothing` how round
  its turns are (0 sharp zigzags, 1 round curves; default 0.5). Each subpath wobbles by itself, so
  every redraw and export draws the same: the canvas, PNG, SVG and PDF (as filled outlines; text a
  style at a time or whole alike), `vector.outlineStroke`, and a saved file reopened. It works with
  dashes, width profiles, brushes and individual side weights, which follow the wobbled line.
  Inside and outside strokes stay clipped to the unwobbled shape; a vector's lines across or
  outside its fill wobble on their centre, as they are stroked without the wobble. A point's own
  cap or join is not drawn on a wobbled stroke. The Design panel's advanced stroke settings have it
  on their Dynamic tab.
- **Pen pressure**: the Pencil records pressure into the stroke's width profile (up to 32 points by
  length; medium pressure, 0.5, draws the stroke weight, from a tenth of it to twice it); without
  pressure (a mouse) the stroke stays uniform. `pointer` takes `pressure` and, for drags,
  `pressureTo`. `tool.pencilBrush {preset?, …}` sets the brush new Pencil strokes get (`null`
  clears it; no `preset` reads it). A Cmd/Ctrl-click with the Pencil on a layer's stroke (`pointer`
  with `cmd`) draws nothing and picks up its style instead: its weight (kept to the Pencil's 0.1 to
  100 range), the colour of its top visible solid stroke paint (a stroke painted only with
  gradients or images leaves the Pencil's colour as it is) and its brush (none for a plain stroke)
  become the Pencil's (`tool.ink` and `tool.pencilBrush` read them back). It takes the stroke the
  canvas shows on top where it is painted (only the sides a border has, a boolean group's around
  its result, a frame's border over its layers, nothing a mask or a clipping frame's outline leaves
  out): a click inside a filled shape away from its border, or on a stroke the canvas doesn't show
  there (under an opaque fill, gradient or image, behind a mask, with no opacity), draws as usual.
  Whether a stroke shows is the renderer's answer: the canvas around the pointer (only the focused
  layer in the focus view) changes when the stroke's colours change or it is taken away. A mask
  that isn't shown never gives its stroke. The desktop app reads pressure from pen input on Windows; in the
  browser from stylus touch events that report a force; macOS and Linux tablets report none.

### Selection colors

`selection.colors {ids?}` returns `{colors: [{paint, style, variable, targets}]}` across the
selection and its descendants, deduplicating overlapping roots. Only visible solid and gradient
paints are listed; masks and boolean operands are omitted. Styles and variables distinguish
otherwise equal paints. Each target is `{id, fills, index, range}`; `range` is null for a node
paint or `[start, end]` in character offsets for an effective text-range fill.

Pass the returned target list to:

- `selection.setPaint {targets, paint}` to replace only those slots (same paint syntax as `fill.set`).
- `selection.selectColor {targets}` to select their distinct owning layers, without a document undo step.
- `selection.applyColorStyle {targets, style}` to apply a document paint style. As with `style.apply`,
  this replaces the matching node's entire fill/stroke list and links the style. Text ranges copy
  resolved paints and keep their typography, without a paint-style link.
- `selection.bindColorVariable {targets, variable}` to bind a document color variable (id or name)
  to those solid fill and stroke slots, as `variable.bind` does with `fills/<i>/color` or
  `strokes/<i>/color`. A color style on the list and an earlier binding of the slot are removed.
  Text ranges with fills of their own take the variable's value in the layer's modes, without a
  binding. Gradients and other variable types are refused; scopes only filter what the Selection
  colors row's style picker offers, as for `variable.bind`. With `library` (an enabled library's id,
  name or path) the variable is one that library publishes, copied in linked and read-only in the
  same undo step, as `selection.applyColorStyle` does with a library style.
- `selection.createColorVariable {targets, collection?, name?, description?}` to make a color
  variable of the solid color the targets share and bind it to them, as
  `selection.bindColorVariable` does, in one undo step. It goes in `collection` (a local
  collection's id or name), else the file's first local collection, else a new collection made in
  the same step; it is named `name`, else the next free `Color n` in that collection, and holds the
  color, alpha included, in every mode. It returns `{id, collection}`. Gradients and other paints,
  text ranges with fills of their own (which can't hold a binding), a name the collection already
  has, and targets that no longer share one paint are refused.
- `selection.detachColor {targets}` to unlink the color style and the color variable of those
  slots, keeping their values.

Keep the targets fixed throughout a live interaction. A color becoming equal to another color
must not add slots to the gesture. Invalid or missing targets fail atomically. Direct paint edits
detach bindings on changed paint values (opacity alone keeps the color binding); a text-range edit preserves the node bindings other
characters still inherit. Each mutating command is one undo step (an interaction can group them).

### Colour contrast

`inspect.contrast {id, at?, category?, fill?}` reads what the colour picker's contrast row shows: the WCAG 2
ratio of a layer's fills against the nearest solid colour behind it (a layer painted below it, its
frame or the page). The fills are composited by their alpha, paint opacity and layer opacity first;
`at` (a character index) reads a text range's fill and size. It returns `{ratio, color, backdrop,
text, category, needed: {AA, AAA}, passes: {AA, AAA}, nearest: {AA, AAA}}`: `ratio` rounded down to
two decimals, `color` the fill as it shows, `text` `normal`, `large` (24 px, or 18.66 px at weight
700 or more) or null for a layer that isn't text. `category` is what the ratio is judged as:
`large`, `normal` or `graphics`, by default the layer's own (its text by size, anything else
graphics), or the one passed, as the picker's category menu picks it by hand. Normal text needs
4.5:1 at AA and 7:1 at AAA, large text 3:1 and 4.5:1, graphics 3:1 at both levels. `nearest` gives,
for each level, the hex colour a fill would need to pass: with `fill` (an index), that fill of the
layer with the others kept, as the picker edits it; without, one fill in place of the layer's (or
the range's). The hex carries the fill's alpha with its paint opacity folded in, so set it with
the paint's opacity at 1. Of the same hue and alpha, it is the step nearest the current colour on
the colour area's saturation by brightness square (1% steps), what a click on a failing result in
the picker applies; the current colour when it already passes as hex, null when no colour of that
hue does or that fill isn't a visible solid colour. When there is no
single colour to compare (a gradient, image or blend mode in the fills or behind the layer, or
characters in different colours) it fails instead of guessing. It changes nothing.

### Paint, effect and layout grid lists

A layer's fills, strokes, effects and layout grids are lists kept **bottom first**: index 0 paints
first, the last one is on top (the Design panel lists them the other way round, topmost first).

- **Reorder:** `fill.move`, `stroke.move`, `effect.move` and `grid.move {ids?, from, to}` move one
  item (one undo step for every layer given; out-of-range or equal indices change nothing, negative
  or fractional ones are refused). The item keeps everything (an image fill its image, scale mode
  and adjustments, a gradient its stops and handles), and a paint, effect or grid style linked to
  the list is unlinked (the list no longer matches it). In the app, drag a row by its grip (the
  empty strip left of its fields); a line shows where it lands.
- **Variable bindings follow their items** when a list is reordered or an item removed
  (`fill.remove`, `stroke.remove`, `effect.remove`, `grid.remove`); a removed item's bindings go
  with it. Binding fields (`variable.bind {field}`): `fill` / `stroke` (the first paint's colour) or
  `fills/<i>/color` / `strokes/<i>/color`, `effects/<i>/<offsetX|offsetY|radius|startRadius|spread|color>`,
  `layoutGrids/<i>/<size|count|gutter|offset>` (number variables; count is kept to 1–1000, size and
  gutter are never negative). Moving a bound paint rewrites its key (`fill` becomes `fills/2/color`).
- **Instance properties:** `variable.bind {ids: [instance], field: "componentProperties/<name>",
  variable}` drives a boolean property from a boolean variable and a text property from a string
  variable (other types are refused); the value follows the variable's modes like any binding, the
  binding follows renames of the property, and deleting the property, resetting the instance or
  detaching it drops it. The instance's properties panel offers the same with its variable button.

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"fill.move","params":{"ids":[2],"from":0,"to":2}}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"variable.bind","params":{"ids":[5],"field":"layoutGrids/0/gutter","variable":"gutter"}}}}
```

### Ruler guides

`guide.add {vertical, offset, frame? | page?}` (returns `{index}`), `guide.move {index, offset, …}`,
`guide.remove {index, …}` and `guide.clear {…}` edit the guides of the current page, another
`page`, or a top-level `frame` (frames, components and instances on the page or in a section;
nested frames are refused). A frame's guides are in its own coordinates: they move with the frame,
span only it, are copied with it and snap the layers inside it. A frame moved into another frame
keeps its guides, but they stop showing, snapping and measuring until it's top-level again. On a
rotated frame they run along its own axes, and the layers inside it snap to them (and to their
siblings and the frame's edges) along those axes, keeping whole pixels in the frame's coordinates.

`guide.select {index, frame? | page?}` selects a guide (and deselects the layers; `{}` deselects
it), as clicking one does in the app; `guide.remove {}` without an index removes the selected one
(the context menu's Remove guide), and removing another guide keeps the selected one selected.
While a guide is selected and no layer is, Delete removes it,
the arrows across it nudge it (Shift: the big nudge) and Escape deselects it. In the app, a guide
dragged out of a ruler and dropped on a frame becomes the guide of the top-level frame there, along
the frame's axis nearer the ruler's; Alt-dragging a guide drops a copy, and holding Alt while
dragging one shows its distances to the nearest edges inside the frame it crosses (the frame
selected before the drag, else its own).

Layout grids: a columns or rows grid with a fixed width (left, centre, right) and a `count` of 0 is
Auto, as many as fit (a stretched grid shows at least one); grids don't show or snap on a frame
turned off 0°.

### Measuring, the Scale tool, arc handles and selecting

- **Measure** (what Alt/Option-hover shows): `measure.distances {ids? (default the selection), to?
  (a layer; default the selection's parent)}` returns `{lines: [{x0, y0, x1, y1, label, dashed}]}`
  in page coordinates, between bounding boxes (several layers by their union, rotated ones by
  their bounds): one box inside the other measures to each edge, boxes apart measure the gaps
  (`dashed` lines extend a gap line to a box it passes beside), overlapping boxes measure between
  matching edges. `measure.padding {id? (an auto layout frame or a child)}` returns `{frame, lines}`:
  the frame's padding and the gaps between neighbouring children (what Shift+Alt-hover shows).
  With `pointer`, `alt: true` hovers measure (add `cmd` for nested layers, `shift` for padding) and
  `alt` drags show live distances to the neighbours; `inspect_ui` reports them under
  `tool.overlay` (`guides`, and `measure_box` for the box measured to).
- **Duplicating at a spacing**: a copy Alt-dragged off a layer with `pointer` snaps to that layer
  too (its edges, centres and equal spacing). `edit.duplicate {ids?, dx?, dy?}` without `dx`/`dy`
  repeats the last duplicate's page offset while its copies are what it duplicates (and still the
  selection), measured when it runs: Alt-drag or duplicate and move a copy, then each
  `edit.duplicate` steps out the next one as far again. Copies placed by an auto layout set no
  step; explicit `dx`/`dy` always win.
- **Adding a frame beside a frame**: `frame.addBeside {id?, empty?}` → `{id}` puts a copy of a frame
  placed on the page (`edit.duplicate`) to its right and selects it. It goes in the first clear part
  of its row that holds it, before the next frame, section or layer at least half its width, at the
  spacing of the frames around (the least gap; at most 100, unless the gaps are even and
  narrower than the frame) or in the middle with less, and nothing moves. Without such a part it goes where the least moving makes room, and
  each layer in its way moves right only as far as it must: the gaps further on shrink to that
  spacing first, and to less only where a locked layer leaves no more. Up to 10 is kept beside a
  note. Notes before the copy stay, and with only notes on its right it goes past
  them. With nothing on its right it goes at the gap to its nearest neighbour on the left, else 100.
  Layers that stick out of a frame that doesn't clip count too, those of the copy included.
  Neither the copy nor what moves lands on a layer of another row, unless something would have to go
  further for it than the frame's width and the gap beside it. It is one undo step. Hidden layers
  neither set the gap nor move; a locked layer that would have to move, or a layer that stays (it
  starts left of the frame's right edge) but reaches into the new frame's place, refuses it
  (Disabled). `empty: true` makes an empty frame there instead, with the frame's size and turn. In the app, a
  "+" right of a hovered, visible, unlocked frame on the page does it with a click, and with Alt
  held the empty frame; Dev Mode shows no "+".
- **Scale tool** (`tool.scale`, K): dragging a selection handle with `pointer` scales everything by
  one factor (sizes and positions whatever the constraints, strokes, effects, corner radii, auto
  layout spacing, min/max sizes, layout grids, guides, tiled images, text), one undo step per drag,
  about the anchor point `tool.scaleAnchor {anchor?: tl|t|tr|l|c|r|bl|b|br}` (or, when the anchor
  lies on the side being dragged, the opposite handle; `alt: true` scales from the centre), with the
  factor and pivot in `tool.overlay.scale` while dragging. Without
  dragging, `transform.scale {ids?, factor, cx?, cy?}` does the same numerically.
- **Arc handles**: with the Move tool, a single selected ellipse (at least 40 px on screen, unlocked)
  shows its arc handles, listed by `inspect_ui` under `tool.arcHandles` (`{id, sweep: [x, y],
  start, ratio}` in page coordinates; `start` once there is an arc, `ratio` once there is an arc or
  a ring). Drag them with `pointer`. **Sweep** starts inside the right edge. Dragged round the
  ellipse, it opens an arc: positive up from the right edge, negative down. It closes again back at
  the start. **Start** turns the arc and keeps its sweep. **Ratio** (the centre, or the inner edge
  halfway round a ring) drags out to make a ring, and into the gap to show the other part.
  `shift: true` snaps angles to 15° steps and the ratio to 5% steps. Each drag is one undo step
  and writes `node.set`'s `arcStart` / `arcSweep` (degrees) and `arcInner` (0–0.99). The Design
  panel's Arc fields (Start °, Sweep %, Ratio %) write the same keys; number variables bound to
  `arcSweep` and `arcInner` (`variable.bind`) hold percentages, as the fields show them, and ones
  bound to `arcStart` degrees.
  `tool.overlay.arc` holds the readout while dragging (`{handle, label: "Sweep 75%", at}`), and
  `tool.overlay.arc_hover` holds the handle under the pointer.
- **Corner radius and star ratio handles**: a selected rectangle or frame (at least 48 px on screen)
  has a handle inside each corner, a polygon or star one inside its top point, and a star a ratio
  handle on its first inner point; `inspect_ui` lists them under `tool.shapeHandles`
  (`{handle: {kind: radius, corner} | {kind: ratio}, at}`). Dragging a radius handle along its
  corner's bisector sets `cornerRadius` (stopping where the corners meet); `alt: true` sets only that
  corner of a rectangle or frame (`topLeftRadius`…). Dragging the ratio handle sets `innerRadius`.
  One undo step per drag; `tool.overlay.shape` holds the readout (`{handle, value, at}`).
- **Font size handle**: with the Move tool (not in Developer Mode, nor while editing text or a
  vector), a single selected text (at least 16 px tall on screen, unlocked and visible) has a
  handle on the middle of its bottom edge, listed under `tool.shapeHandles` as `{kind: fontSize}`.
  Dragging it with `pointer` scales the text about its top-left corner so its bottom edge moves
  with the pointer, as `transform.scale` does (font size, pixel line height and letter spacing
  together), with the font size on whole pixels as far as every run stays within 1 to 5000; a
  move under 3 screen px from the press changes nothing; one undo step per drag, the size
  in `tool.overlay.shape`'s `value`. Without dragging, `transform.scale {ids, factor, cx, cy}` or
  `node.set {fontSize}` set it numerically.
  `node.set {pointCount}` keeps stars to 3–60 points; `miterAngle` (degrees, the Design panel's
  Miter angle) sets the miter limit (`limit = 1 / sin(angle / 2)`); `get_node` reports a join
  other than miter (`strokeJoin`) or a miter angle other than the default ~28.96° (`miterAngle`).
- **Select**: `select.layersAt {x, y}` lists every layer under a page point, locked ones too, front-most first with its
  depth and a `locked` flag (true when the layer or an ancestor is locked; the context menu's Select layer); `select.set`, `select.children` / `select.parent` (Enter
  / Shift+Enter), `select.next` / `select.previous` (Tab / Shift+Tab; on a board, a mind map node's next or previous sibling). With `pointer`, `cmd: true`
  clicks select the nested layer, `cmd` drags from empty canvas select the nested layers they touch,
  and `shift` drags toggle what they touch. A press on the background of a top-level frame with
  layers in it (the frame not selected) starts a marquee, as on the canvas; an empty frame
  is picked and dragged. Locked layers (selectable with `select.set`) get no handles and stay put
  when the rest of the selection is dragged. `select.all` / `select.inverse` skip hidden and locked
  layers. `select.matching` (Alt+Cmd/Ctrl+A) selects the layer at the place of the first selected
  layer in each top-level layer of its section (of its component set for a layer in a variant, of
  the page outside sections): the same name and type under ancestors of the same names, as deep
  down, whatever the top-level layers are called; among same-named siblings, the one at the same
  place in the layer order. A selected top-level layer selects the top-level layers of its name
  and type beside it. `select.matchingVariants` (Q in design files; a board's Q is
  the sticky tool) selects each selected layer inside a variant (a main component made inside a
  variant included) and its match in every other variant of its set, so one edit reaches them all:
  the layer of the same type at the same name path, or for a text layer still named by its
  characters, the such text of the same text style (link, font, size, spacing, case, axes) in the
  parent at the same name path that it pairs with by x and y (each text in one pair at most, the
  pairing that moves the texts least in all, so rows a variant shifts together keep their
  order), whatever it reads; a variant with no such text left for it adds none. It
  is refused unless the first selected layer is inside a variant.
- **Transform gestures**: with `pointer`, `shift` keeps proportions, `alt` resizes from the centre
  (both together too), dragging past the opposite edge flips (several layers mirror and flip);
  groups and several layers scale each layer along its own axes, keeping its rotation and flip;
  `cmd` while resizing a frame ignores its children's constraints (they stay where they are) and,
  as in every drag, turns snapping off. Moves snap to edges, centres and equal spacing (the gaps
  show in `tool.overlay.guides` with labels); with the pixel grid on, moves and resizes land on
  whole pixels. Frames, sections, components and instances always land on whole pixels of their
  parent, with the pixel grid off too and after a snap to a layer off the grid.

Tool failures come back as results with `isError: true` and a message; protocol problems (unknown
tool, malformed JSON, wrong parameter types) are JSON-RPC errors. Nothing crashes the server.
A name a tool or command doesn't take (`run_command {args}` for `params`, a step key other than
`command`, `params` and `as`, or a parameter its `list_commands` entry doesn't list, such as
`comment.list {filterr}`) is an error that lists the names it does take, never ignored; `ids` and
`id` are taken by every command.

## Resources

`resources/list` always advertises the document, commands and comments. It also lists Markdown
documents from an open window or an existing headless session. Listing alone never starts a
window or chooses a new headless session. List again after opening a file to see its documents.

| URI | Content |
|---|---|
| `figcraft://document` | The active document (like `inspect_document` at depth 8). |
| `figcraft://commands` | The command catalog. |
| `figcraft://comments` | Every open comment thread on every page, as JSON. |
| `figcraft://node/{id}` (template) | One layer with children to depth 2; the link Copy link to selection copies. |
| `figcraft://command/{id}` (template) | One command's docs, e.g. `figcraft://command/layout.add`. |
| `figcraft://markdown/{id}` (template) | One Markdown document layer's source, whole, as `text/markdown`; any other layer is not found. `resources/list` lists one such resource per document in the file, named after it. |

## Prompts

| Prompt | Arguments |
|---|---|
| `mobile_screen` | `screen` (required), `device` (default "iPhone 16"), `brand_color` |
| `design_system` | `name`, `primary` |
| `landing_page` | `product` (required), `width` (default 1440), `accent` |
| `design_review` | `target`: selection, page or document (default "page") |
| `prototype_flow` | `screens` (comma-separated), `transition` |
| `fix_comments` | `page` (default "all"), `auto_resolve` (default "yes"), `author` (default "AI") |
| `watch_comments` | `minutes` (default 5) |
| `implement_design` | `destination`: where it goes in the code (default: ask if it isn't clear) |

Each returns a step-by-step plan naming the exact tools and commands to use and how to verify.

## Examples

Create a card with auto layout and check it:

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"create_node","arguments":{
  "type":"frame","name":"Card","x":100,"y":100,"width":320,
  "props":{"fill":"#FFFFFF","cornerRadius":16,"layout":"vertical","padding":24,"gap":12,"sizingV":"hug",
           "effects":[{"type":"dropShadow","color":"#00000026","offset":[0,4],"radius":16}]}}}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"create_node","arguments":{
  "type":"text","parent":2,"text":"Ada Lovelace","props":{"fontSize":24,"fontStyle":"Bold"}}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_node","arguments":{"id":2,"depth":2}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"screenshot","arguments":{"ids":[2]}}}
```

A component with an instance whose text is overridden (ids are the ones earlier calls returned; read
the instance's text layer id with `get_node`):

```json
{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"component.create","params":{"ids":[2]}}}}
{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"run_command","arguments":{"command":"instance.create","params":{"component":2,"x":500,"y":100}}}}
{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"type_text","arguments":{"id":7,"text":"Grace Hopper"}}}
```

Smart-selection spacing (movable siblings in rows, columns or aligned grids):

```json
{"jsonrpc":"2.0","id":"spacing","method":"tools/call","params":{"name":"run_command","arguments":{"command":"arrange.spacing","params":{"ids":[3,4,5],"horizontal":24}}}}
```

`horizontal` and `vertical` are optional page-unit gaps (at least one is required, magnitude at
most 1,000,000). The first column/row stays fixed; subsequent tracks move without changing sizes,
parents or offsets inside each track. Nonuniform gaps become uniform. Normal auto-layout flow
children, locked/hidden layers and instance internals are excluded. An axis whose tracks don't
follow one another (a track that ends at or past where the next one ends, such as a wide layer
lined up with the first or last layer of a row) has no uniform spacing and is refused.
`between: [before, after]` with one of `horizontal` or `vertical` sets only the gap between two
neighbouring layers (`after` is the next layer past `before` in its row, or column): `after` and
the layers that follow it in that row move by the change, so the row's other gaps keep their size
and other rows stay where they are. This also works on such an axis. A layer beside several
smaller ones (a wide layer above a row) has a gap to each. The edit is refused when it would also
change a gap in another row, as with a tall layer that is the neighbour of a layer in each of two
rows, or move layers through a gap that lies wholly in another row; and when a moving layer would
run further into a layer that stays, in this row or reaching into it. Only `after` may move onto
`before` (a negative gap); the layers that follow it may not. `between` takes exactly two layer ids. Interactive callers may pass `fromGesture: true` inside an interaction to
keep using its original tracks during a scrub.

Align and distribute as one undo step:

```json
{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"batch","arguments":{"label":"Tidy","commands":[
  {"command":"align.top","params":{"ids":[3,4,5]}},
  {"command":"distribute.horizontal","params":{"ids":[3,4,5]}}]}}}
```

By default (`"onError": "abort"`) the first failure rolls back the whole batch, and success
returns the raw results in order. With `"onError": "continue"` next to `commands`, a failed step's
document edits are rolled back on their own, the later steps still run, and the result is instead
one object per step:

```json
[
  {"step": 0, "command": "text.set", "ok": true, "result": {"ok": true}},
  {"step": 1, "command": "text.set", "ok": false, "error": "invalid parameters for `text.set`: step 1: node 2 is not text"},
  {"step": 2, "command": "page.rename", "ok": true, "result": {"ok": true}}
]
```

The tool call is not an error (`isError` is false) even when some steps fail. Successful document
edits form one undo step; if every step fails, none is added. Unknown commands, bad params and bad
references fail only their step, but a malformed `commands` list, an invalid `onError` or two steps
with the same `as` still reject the whole batch before any step runs. A step that has to wait for
background work makes the whole call wait, as without `onError`. A nested batch has its own
`onError`.

### Step references

A step in a `batch` can use what an earlier step returned. Give the step a name with `"as"` (next to
`command` and `params`), and `{"$ref": "name"}` anywhere in a later step's params (a value, an item
in `ids`, a nested field) is replaced by the `id` in that step's result before the later step runs.
This builds a nested tree in one call and one undo step, without guessing ids or counting steps:

```json
{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"batch","arguments":{"label":"Card","commands":[
  {"command":"node.create","as":"card","params":{"type":"frame","name":"Card","props":{"layout":"vertical","gap":12}}},
  {"command":"node.create","params":{"type":"text","parent":{"$ref":"card"},"text":"Ada Lovelace"}},
  {"command":"node.create","as":"button","params":{"type":"frame","parent":{"$ref":"card"},"name":"Button"}},
  {"command":"node.create","params":{"type":"text","parent":{"$ref":"button"},"text":"Follow"}}]}}}
```

`{"$step": n}` refers to a step by its zero-based position instead, and works in the same places;
the two can be mixed. Names are any non-empty string and must be unique within the batch.

`"field"` takes something other than the `id`: a key of the result (`{"$ref": "card", "field":
"name"}`) or a path into it, with `/` between the parts and list items by zero-based index, the way
`variable.bind` names `fills/0/color`. `edit.duplicate` returns `{"ids": [...]}`, so its first copy is
`ids/0`:

```json
{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"batch","arguments":{"label":"Copy","commands":[
  {"command":"edit.duplicate","as":"copy","params":{"ids":[5]}},
  {"command":"node.set","params":{"ids":[{"$ref":"copy","field":"ids/0"}],"props":{"name":"Card copy"}}}]}}}
```

To edit inside a copy, pass `"map": true`: `edit.duplicate` then also returns `map`, each original
layer's id (as a string, since JSON keys are strings), descendants included, paired with its copy's
id, e.g. `{"ids": [8], "map": {"5": 8, "6": 9, "7": 10}}`. Nested frames, groups and instances (and
their sublayers) are in it; a main component's copy is an instance of it, so its sublayers pair with
the instance's. So `"field": "map/6"` is the copy of layer 6:

```json
{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"batch","arguments":{"label":"Copy","commands":[
  {"command":"edit.duplicate","as":"copy","params":{"ids":[5],"map":true}},
  {"command":"node.set","params":{"ids":[{"$ref":"copy","field":"map/6"}],"props":{"text":"Copy title"}}}]}}}
```

Without `map` the result is `{"ids": [...]}` as before.

A path may start with `/`, as in JSON Pointer (`/ids/0`). A key that itself holds `/` is matched as
written before it is read as a path. A path ends at whatever value it reaches, so `"field": "ids"` is
the whole list.

These fail the whole batch, which is rolled back, with an error naming the step: two steps with the
same `as` (before any step runs); a `$ref` to a name no step has (the error lists the names there
are) or to the same or a later step; a `$step` to the same or a later step, or that is negative or
not an integer; a `field` the result doesn't have (the error names the full path and, for a list,
how many items it has); any key next to `$ref` or `$step` other than `field`. With `"onError":
"continue"` all but the duplicate names fail only their step, and so does a reference to a step that
failed (the error names both). Steps keep their positions, and references read the raw results. Only
an object holding
a `$ref` or `$step` key is a reference: text such as `"$ref card"` is left as written. Both keys are
reserved in step params: an object holding either anywhere (in plugin data or a variable value too)
is read as a reference. A step that is itself a `command.batch` is passed on as written, so the
references in its steps are to its own steps and names, not the outer batch's; the outer batch can
reach into its result list with a path (`{"$ref": "inner", "field": "1/id"}`).

The end-to-end tests in `crates/mcp/tests/it/agent_tasks.rs` are worked examples of realistic tasks
(auto layout, a card built in one batch with step references, components and overrides, gradients
and shadows, paint styles, Light/Dark variables, align/distribute/group, boolean subtract + flatten,
export, undo/redo, drawing with tools).
