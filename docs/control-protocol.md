# FigCraft control protocol

The desktop app can be driven by other programs (tests, scripts, `figcraft-cli mcp --attach`,
sibling Crafting Apps) through a loopback socket:

```sh
cargo run -p figcraft -- --control 7979 [file.figcraft|file.svg|image]
```

The app listens on `127.0.0.1:<port>` only. Each connection carries **newline-delimited JSON**:
one request object per line, one reply line per request, in order.

```text
request:  {"id": 1, "method": "engine.execute", "params": {...}, "token": "…"}
reply:    {"id": 1, "ok": true, "result": ...}
          {"id": 1, "ok": false, "error": "message"}
```

**The token.** Each launch makes a random token and writes it to a file only the user can read:
`<settings folder>/control/<port>.token` for `--control PORT` (`FIGCRAFT_CONTROL_DIR` names another
folder). `FIGCRAFT_CONTROL_TOKEN` (at least 32 characters) sets it instead, for harnesses and
sandboxes whose clients can't read the file. A connection's first request carries it as `"token"`;
later ones may. A first request without it, or with another, gets an error and the connection ends
before anything is queued; so does a connection that sends nothing for 5 s. The port is bound before
the file is written, so a second launch on a taken port leaves the running app's token alone, and an
app that can't write the file doesn't listen.

**The agents channel.** While the person lets agents use FigCraft, the window also serves the same
methods on a loopback port of the suite's agents channel (craft-libs
`craft_automation::agents::AgentLink`, the same in every Craft app). The consent is the person's
own: Preferences › Integrations › AI agents… › Let AI agents use this window (`connectAgents` in the preferences,
off by default, as PhotoCraft saves it; a saved Control Port alone is no consent). Allow Agent Control off refuses agents either way. With the Craft suite's `AI-MCP` flag, the
ArtCraft Launcher's agents switch decides instead. Only the person changes these: `pref.agents`
refuses a change from any control-channel request (the agents channel, `--control`, the in-app
agent) and from a frame applying `ui.input`, so an agent can't let itself in. The port is
any free one unless Control Port names one. The port and the token file (`<settings
folder>/agent-control.token`, kept across launches) are named in `<settings
folder>/agent-connection.json`. A connection there signs in first, within 10 s: with the challenge
handshake (`auth.challenge {clientNonce}` answered with `{serverNonce, serverProof}`, then `auth
{proof}`; the token never crosses the wire, and the client checks the window's proof before it sends
its own), or with `auth {token}`. Requests are the lines above without `"token"`, at most 1 MiB;
replies at most 8 MiB. Each request runs confined to the agent folders (see *Confining file access*);
`agent.folders {}` answers which. A window started with `--control` has no agents channel. Plain
`figcraft-cli mcp` is its client (`docs/mcp.md`).

Requests are queued and run on the UI thread at the start of the next frame, so replies reflect the
real UI state. A request that the UI doesn't answer within 60 s gets a timeout error that says what
happened to it: one the app never started (it was busy, or its window wasn't drawing) was dropped
and not applied; one it had started (a long `batch`, say) can't be stopped, so the error says it is
still running and will take effect, and to check the document before retrying; only `ui.screenshot`
and `ui.input`, which need a drawn frame, point at the window being minimised or covered. A request
that knows it will take longer (a big `batch`, say) can set its own wait with `timeoutMs` beside
`id` and `method`, in whole milliseconds, up to 600 000 (10 minutes): `{"id": 1, "method":
"engine.execute", "params": {...}, "timeoutMs": 300000}`. Anything else is ignored and the wait
stays 60 s, as it is in an app from before this. A screenshot keeps its own 60 s deadline. A line
that is not JSON gets `{"id": null, "ok": false, "error": "bad JSON: …"}` and ends the connection (so an
HTTP request a web page makes the browser send here never runs). The implementation is in
`crates/ui-egui/src/control.rs` (methods) and `apps/figcraft/src/control_server.rs` (socket).

A request line is limited to **32 MiB before the newline**, including whitespace. The reader stops
at the first excess byte, replies `{"id": null, "ok": false, "error": "message too large"}`, then
closes the connection without consuming the rest of the frame. All connections together hold at
most **64 MiB of request lines** (counted as they arrive, until each is answered): a line past
that gets `{"id": null, "ok": false, "error": "the control server holds too many large requests:
retry when they are answered"}` and its connection is closed. The server keeps at most **8
connections**. With all 8 open, a new client takes the slot of the connection that has waited
longest for its client (between requests, or in `events.poll`), which is closed; a connection
whose request the app is running keeps its slot, and with all 8 running one the new client is
closed at once. Clients that keep a connection reconnect when it closes (the attached MCP
backend does). Socket reads and writes each
have a **60 s inactivity timeout**, so idle clients and clients that stop reading release their
worker. This bounds blocked socket operations, not the total duration of a frame arriving slowly.
Clients can reconnect after an idle timeout (the attached MCP backend already does).
Replies have no size limit on the app's side. The attached MCP backend reads them up to **512 MiB
before the newline** and drops the connection on a longer one (see [MCP server](mcp.md)).

Both the socket queue and the UI queue hold at most **8 requests** each, including requests waiting
for another window's frame. A full socket queue replies with `"control request queue is full"`
instead of dispatching the new request. These limits apply to the opt-in loopback control channel;
requests still queued after the UI timeout are discarded (never run), including requests deferred to
a hidden window. A command already running is not interrupted: it takes effect when it finishes.

A minimised or covered window (the main one or another, see Windows below) draws no frames, but
still answers every method that acts on the app's state (`engine.execute`, `document.inspect`,
`node.get`, `ui.inspect`, `ui.pointer`, `ui.key`, `ui.type`, `ui.set`, `ui.render`, `window.list`,
…), in the file that window shows, so an attached agent can edit, inspect and save while the app is
out of sight. The app is not drawn meanwhile and only wakes for requests, at most ten times a
second while minimised, so a request there takes up to about 0.1 s. A request that needs a drawn
frame (`ui.screenshot`, `ui.input`) is kept queued while the window is hidden and asks it to paint
(`RequestPaintWhileHidden`; native eframe honours that). A screenshot whose window reports no
visibility at all is parked the same way with its deadline, so it cannot wait forever in the
queue. A screenshot settles on three completed, presented UI frames (a discarded sizing pass does
not count), then is issued, and expires once at its 60 s deadline if no paint arrives. `window.new`
remains an error at once (`window 0 is minimised or hidden: …`) instead of waiting for the window
to show; `ui.render` draws the document without it. Under Wayland the app can't tell that its
window is minimised, and the compositor stops asking it to draw: a window that draws no frame for
0.2 s while a request waits for it is treated as hidden, so the requests that act on the app's
state are answered without a frame (about half a second each), while `ui.screenshot` and
`ui.input` keep waiting for one. The browser's shared eframe runner does not implement
`RequestPaintWhileHidden` yet, so hidden-tab screenshots and injected input are unqualified there.

Coordinates are page units, y down. `x`/`y` in `node.set`/`node.create` are relative to the parent
frame (groups have no coordinate space of their own).
`rotation` in `node.set` is the layer's angle to its parent; `absoluteRotation` sets its rotation on the page (what the Design panel's field shows); a call takes one of the two.

**Windows.** The desktop app can show files in several windows (`window.new`). Every method takes
an optional `window` (an id from `window.list`; `0` is the main window) and then runs in that
window, with its tabs, panels and canvas: `engine.execute` acts on the file it shows,
`ui.screenshot` captures it, `ui.input` reaches it. Without `window`, a request goes to the window
last in front (the one the user clicked last, or the last `window.new` / `window.focus`). An
unknown id is an error.

**Documents.** `engine.execute`, `document.inspect`, `node.get` and `ui.render` take an optional
`document`: an open file's `id` (from `doc.list`, or `document.inspect`'s `id`) or its path. The
request acts on that file without bringing its tab to the front; the tab in front comes back
afterwards unless the command explicitly opens or switches a file (`file.new`, `file.open`,
`doc.switch`, `doc.nextTab`, `doc.previousTab`) or shows its prototype (`proto.present`,
`proto.preview`). These commands keep the requested file in front even if it was already selected
temporarily for this call; a failed command restores the previous tab. A file that isn't open is
an error, and so is a `document` naming a file behind the tab in front on any other method
(`ui.screenshot`, `ui.input`, `ui.key`… act on what the window shows). `doc.list` includes each file's
`path` only when the call names no `agent`: an AI agent's calls (MCP sets `agent`) get ids and names.

## Confining file access

```sh
figcraft --control 7979 --automation-read-root /work/project --automation-write-root /work/project/out
```

`--automation-read-root <dir>` and `--automation-write-root <dir>` (each repeatable, `--flag=<dir>`
works too; the same flags as `figcraft-cli mcp`) confine the files the app reads and writes for
whoever asks: every control request (`engine.execute`, `ui.render`, `ui.screenshot`, `window.new`,
`ui.key`, `ui.menu.invoke`…) and every frame of every window, so input injected with `ui.input`
and what a person does in the window are held to the same folders. Files are read only inside a
read or write root and written only inside a write root; anything else is an ordinary error reply
(`automation path rejected: …`), and recent files outside the roots aren't listed. Paths are
resolved as `docs/mcp.md` › Confining file access describes. A root that isn't an existing folder
stops the app before its window opens, and so does any option the app doesn't know (a mistyped
flag such as `--automation-write-roots` exits with `unknown option`, never starts unconfined).
Confined work reaches no FigCraft or plugin server either: hosting, joining, publishing and
sharing files, team libraries on a server and plugin directories are refused (`automation roots
are set: commands don't reach the network …`). `--automation-allow-server <url>` (repeatable) lets joining, publishing,
sharing and reconnecting through one named server back in: a `ws://` or `wss://` address without a query, matched
by scheme, host, port and path prefix as `docs/mcp.md` › Confining file access describes. It only
applies with a root, and a malformed one stops the app at startup. A root on a network share (a UNC path such as
`\\server\share\…`, or a mounted network drive) is the exception: files read and written inside it,
documents saved there included, go to that file server. Without the flags nothing changes. The flags arrived in FigCraft 0.7.0: 0.6.0 and earlier ignore
them and confine nothing.

Not confined: opening the files given on the command line when the app starts and the documents
the system hands over (Finder, Open With; saving them later is confined like any write), and the
app's own folders (preferences, recovery copies, plugins installed from a plugin directory). Run `figcraft-cli mcp --attach PORT` without the flags against
such an app (it refuses them: the app does the confining). `ui.screenshot` and `ui.render` without a
`path` return the PNG as data, which is how the attached MCP server takes them, so it writes no
temporary files.

## Methods

### `engine.execute {command, params?}`

Run any command (the same ids as the menus, shortcuts, Actions palette, CLI and MCP). Programmatic
calls never open dialogs: dialog requests are dropped. Returns the command's result (creation
commands return `{"id": N}`). Paints (`fills`, `strokes`, `paint`) take a colour, the full paint
JSON or the gradient shorthand `{"type":"linearGradient","stops":["#hex","#hex"],"from"?,"to"?}`
(as in `docs/mcp.md`). A parameter the command's doc (`engine.commands`) doesn't list is an error
naming it and the ones it takes, never ignored; `ids` and `id` are always taken.

`agent` (a string, next to `command`) runs the command for an AI agent of that name, as the MCP
server does with its client's name: comments it makes are signed "<agent> (agent)" ("AI agent" for
an empty name), marked `"agent": true`, and keep their own read state. Without it the command acts
as the user (the name from Preferences).

```json
{"id":1,"method":"engine.execute","params":{"command":"shape.rectangle","params":{"x":10,"y":10,"width":100,"height":50}}}
{"id":1,"ok":true,"result":{"id":2}}
{"id":2,"method":"engine.execute","params":{"command":"node.set","params":{"ids":[2],"props":{"fill":"#FF6B6B","cornerRadius":8}}}}
{"id":3,"method":"engine.execute","params":{"command":"command.batch","params":{"label":"Tidy","commands":[{"command":"align.left","params":{"ids":[2,3]}},{"command":"distribute.vertical","params":{"ids":[2,3]}}]}}}
```

With `"onError": "continue"` in its params, `command.batch` rolls back only the steps that fail,
runs the rest and returns one `{step, command, ok, result}` or `{step, command, ok, error}` object
per step; the request succeeds even when some steps fail (see [MCP server](mcp.md)).
In a live session's file, `edit.undo` and `edit.redo` are refused inside a batch: they reach
collaborators at once, so a batch that failed later could not take them back.

`file.refresh {automatic?}` reloads externally changed native files that have no local edits, gestures,
text/version previews, live session or open branch tabs. It keeps tab identity, view, and any
selection still present in the replacement, returning `{refreshed: [document uid], errors: [message],
conflicts: [message]}`; `conflicts` lists the files another process saved while their tab has
unsaved edits, which were left unloaded. The active tab keeps a warning until the conflict clears.
After a conflict, `file.save {overwrite: true}` accepts the external save that refresh saw.
If the file changes again before replacement, check the new version with `file.refresh` before deciding.
A recovery copy without a saved stamp can recreate a missing file. Once the original returns,
Save and auto-save leave it alone until you choose a version or save the copy under a new name.
The final metadata check and rename are separate filesystem operations.
The desktop app uses `automatic: true`: a failed replacement waits 30 seconds before another
attempt, and its deadline wakes the app even if its stamp stays unchanged. An explicit refresh
(the default, `automatic: false`) retries immediately. The UI reports each file/replacement
failure once until recovery or a new stamp.

The desktop app runs this when its file watcher notices a save from another process. Conflicting
local edits stay unsaved, and the app says so once for each such save: use Revert to saved to load the disk version, or Save as to a different
file to keep both. `file.save {overwrite: true}` explicitly chooses the local version.

Inside `command.batch`, a step can name itself with `"as"` and later steps use its result:
`{"$ref": "name"}` in a step's params stands for the `id` in that step's result, and `{"$step": n}`
for the `id` in step `n`'s result (zero-based). Either takes `"field"` for another key or a slash
path into the result, such as `ids/0` for the first copy `edit.duplicate` returned. Any object with a
`$ref` or `$step` key is read as a reference, names are unique within a batch, and a nested
`command.batch` step keeps its own references to its own steps (see [MCP: Step
references](mcp.md#step-references) for the rules and errors). So one batch can create a frame, fill
it and duplicate it:

```json
{"id":4,"method":"engine.execute","params":{"command":"command.batch","params":{"commands":[{"command":"node.create","as":"card","params":{"type":"frame","width":200,"height":100}},{"command":"node.create","params":{"type":"rectangle","parent":{"$ref":"card"},"width":20,"height":20}},{"command":"edit.duplicate","as":"copy","params":{"ids":[{"$ref":"card"}]}},{"command":"node.set","params":{"ids":[{"$ref":"copy","field":"ids/0"}],"props":{"name":"Card copy"}}}]}}}
```

### `engine.commands {}`

Every command: `[{id, label, params, menu, shortcut, undoable}]`.

### `events.poll {after?, timeoutMs?, topics?, limit?}`

Wait for live changes: the app's in-memory event log records `comment.added`, `comment.replied`,
`comment.edited`, `comment.reacted`, `comment.resolved`, `comment.moved` and `comment.deleted`
(`topics`: `comments` (default), `document`, `all`). Only comment events are emitted today;
`document` and `all` are accepted for forward compatibility. Returns pending events after `after`
at once, otherwise waits up to `timeoutMs` (default 20 000, max 25 000; 0 = no wait):

```json
{"id":1,"method":"events.poll","params":{"after":41,"timeoutMs":20000}}
{"id":1,"ok":true,"result":{"events":[{"seq":42,"kind":"comment.added","document":"Checkout","path":"…","data":{"commentId":12}}],"cursor":42,"reset":false,"dropped":0}}
```

`cursor` is the sequence to pass next; `reset: true` means `after` is ahead of the log (the app
restarted) and the caller should re-read the comments; `dropped` counts events lost because `after`
is older than the retained window (1024 events). The method is answered by the control worker
against the shared log, not by the UI thread, so it does not freeze the app, use a request slot, or
need a drawn frame: it works while the window is minimised. Other requests on the same connection
wait until the poll finishes (at most 25 s); use a separate connection to keep editing meanwhile.

### `document.inspect {depth?, allPages?, fields?, outline?}`

The active document as JSON: name, path, dirty, currentPage, selection, pages (the current page's
layer tree to `depth`, default 8; others summarised unless `allPages`), styles, variable count,
images, the colour profile (`colorProfile`: `srgb` or `displayP3`), the text being edited and the
undo history. `fields` and `outline` select layer properties at every level, pages included, without
changing document metadata (see below).

### `node.get {id, depth?, fields?, outline?}`

One layer (children to `depth`, default 1). Fields: id, name, type, x, y, width, height, rotation,
absoluteBounds, visible, locked, opacity, blend, fills, strokes, strokeWeight, effects, cornerRadius,
layout (including grid `columnTracks` / `rowTracks`), sizing, `minWidth` / `maxWidth` /
`minHeight` / `maxHeight`, `absolute`, constraints (children of plain frames and absolute
children), `gridCell` (a grid auto layout child's column, row and spans), clip, text properties,
component/instance links, overrides, `slot` (a slot layer's property name), boundVariables, interactions, exports,
`devStatus` (handoff status), `devChanged` (changed since it was marked ready for dev or completed),
`textAlignVertical`, `textCase`, `paragraphSpacing`, `paragraphIndent`, `features` (OpenType
toggles), `startCap` and `endCap` (when not none), `variableModes` (a frame's collection → mode),
`propertyReferences` (which component property controls a field), `exposedInstance`,
`annotations` (Developer Mode notes: `[{label, properties, category?}]`), `codeLinks` (a component's
links to code: `[{language, importPath, name, template}]`), `devResources` (links for developers,
its own and inherited: `[{name, url, index?, from?}]`), `measurements` (Developer Mode measurements
starting from the layer: `[{to} | {side}]`), `pluginData` (layer data written with
`node.set {props: {pluginData: {key: value}}}`, pages included: `{key: value}`, values as strings;
only when there is some). The auto layout props
that `node.set` accepts are listed in [mcp.md](mcp.md#conventions-agents-must-know).

Both inspection methods accept `fields: [string]`: exact, case-sensitive top-level node keys such
as `name`, `type`, `x`, `fills`, `characters` or `pluginData`, applied recursively to pages too.
`[]` keeps only ids and structure. `id`, `children` and depth-boundary `childCount` are always kept.
An unknown key is an error that lists the valid keys; a `fields` that is not an array of strings,
or an `outline` that is not a boolean, is an error too.

`outline: true` selects `id`, `name`, `type`, `characters`, `mainComponentName` and `visible`, plus
structure. `characters` is cut after 120 characters (Unicode scalars), with ASCII `...` appended
only when longer. When `visible` is selected (by either option), every node has an explicit
boolean; without options the output stays sparse. `outline: true` with `fields` is an error;
`outline: false` with `fields` is allowed. Document metadata is unchanged. Through
`engine.execute` (and from a plug-in), the engine command `node.get` takes the same options,
`depth` included (default 1, at most 64); a negative or fractional `depth` is an error. `depth: 0`
returns the layer alone, with `childCount` in place of its children, so a reply stays small
however many children the layer has.

```json
{"id":5,"method":"document.inspect","params":{"depth":6,"outline":true}}
{"id":6,"method":"node.get","params":{"id":3,"depth":2,"fields":["name","width","height"]}}
```

### `ui.inspect {}`

UI state: panels and tabs (`panels`: the `left` and `right` panels' widths as asked for and whether the left one is closed, `leftCollapsed`), the navigation bar (`navBar`: `autoHide`, whether it hides itself, `view.autoHideNavBar`; `out`, whether it shows over the layers panel now), the cursor the canvas shows (`cursor`: a CSS cursor name such as `default`, `crosshair`, `ew-resize`, `grab`, `copy`, `not-allowed`, `zoom-in`, or one FigCraft draws: `rotate <degrees>`, `pen`, `pen-close`, `pen-add`, `pen-bend`, `pen-delete`, `handle`, `handle-one`, `eyedropper`, `comment`; `null` while the pointer is elsewhere or over something with a cursor of its own, a ruler guide or a gradient handle; the engine's own hint is `tool.overlay.cursor`), current tool (`tool`: its id, overlay hints and, for a selected
ellipse, its arc handles `arcHandles`, for a selected rectangle, frame, polygon or star, its corner radius and ratio handles `shapeHandles` (for a selected text, its font size handle); see [mcp.md](mcp.md#measuring-the-scale-tool-arc-handles-and-selecting)), canvas rect, dialogs, view, timings (`frameMs`,
`renderMs`), frames drawn since start or the last `ui.set {resetFrameStats: true}` (`framesDrawn`;
an idle window draws none), how long building them took (`frameTimes`: `{frames, meanMs, maxMs}`, the
UI pass before it is painted) and the most frequent repaint requests behind them (`repaintCauses`:
`[{at: "file:line", count}]`, every request made in the frame before each one, delayed ones such as
the autosave deadline included; egui's `context.rs` begin-pass line means input events) and what the last canvas render had to do (`canvas.renderWork`: `full`, `partial` with
the `pixels` re-rendered after a pan or an edit, or `reused`), whether the canvas shows a coarse
zoom preview or the refined image (`canvas.quality`: `preview` or `refined`) and the time from
asking for a render to its preview and its refined image being handed to egui as the canvas
texture (`canvas.previewLatencyMs`, `canvas.refineLatencyMs`, on a monotonic clock, rendering
included in the browser too; the GPU upload and presenting the frame come after; `null` until
there was one), and the share of the canvas only the page colour covered last frame, no render
reaching it (`canvas.uncovered`, 0 to 1: past the canvas image the desktop shows a coarse image of the
area around the view). `importReport` holds the Import report window's content (`{name, pages, layers, images, appended, placed, exported, warnings, warningCount}`,
`null` while none is open). The window opens only for a file the user opened or imported in the app
(File ▸ Open or Import, Open recent, a recent file on the home screen, a drop, a paste, the system's open event).
Emulated user input counts as the user's action: `ui.input` and `ui.key` (for example a Cmd+V paste or a click
on a menu item) can open it. Commands sent through this channel with `engine.execute`, MCP, `window.new {path}`
and files named on the command line never open it.
The same window reports a `.fig` export the user saved from the app (File ▸ Export or Save as, the Export
dialog, a browser download) when the export left something out or changed it, its `warnings` listing what;
an export with no warnings opens none. `exported` is `true` for that Export report (the document stays
unchanged; `pages`, `layers` and `images` are then `null`) and `false` for an Import report.
`file.open` and `file.import` return the counts as `summary`. While a prototype plays, `presenter`
(full window) and `preview` (the preview pane) hold the player's state: the `current` frame and its
`name`, `start`, `history`, open `overlays`, how many delayed mouse triggers are `waiting`, the screen's `scroll` offset and `scrollRange`, the
`device` (and whether it is turned to `landscape`, its `deviceColor`) and the `viewport` of the frame
its screen shows, the presented frame's `frameSize` and, for a responsive prototype, the screen it
was resized to (`responsive`: `[w, h]`, else `null`), the size option (`scale`:
`fit|fitWidth|fill|actual`, `deviceFrame`), the `zoom` it shows at, how
far the view is panned (`pan`, `panRange`), whether a scroll is still coasting (`flinging`), the
active screen's `hotspots` (`[{id, rect: [x0, y0, x1, y1]}]` in window points, bottom-most first),
whether a click where nothing reacts flashes them (`hotspotHints`) and they are flashing now
(`hotspotFlash`), and whether the Inspect panel shows (`inspect`) with the layer it shows
(`inspected`), whether its bars are hidden (`hideUi`), and the link an Open link notice waits to open (`linkNotice`, else `null`) (`null`
when nothing plays). `presentOptions` holds the options the next presentation
starts with (`scale`, `deviceFrame`, `comments`, `hotspotHints`, `inspect`, `hideUi`).
`viewOnly` is set when the window only presents one file (the browser build's `#present=`): the
`file`, and the `note` that says why there is nothing to present (`null` while it presents).
`textPreview` is true while a live text preview shows on the canvas (a hovered style, colour variable or named
instance, a dragged axis slider; see `text.preview` in [mcp.md](mcp.md)).
`focus` is keyboard navigation's state: the `region` with the keyboard (`toolbar`, `layers`,
`canvas` or `properties`), whether `keyboard` mode is on (F6 or Tab moved the focus since the last
pointer press, so the focus ring shows) and the name of the `control` with the keyboard (what a
screen reader announces; empty when nothing has it). `reduceMotion` is true when the preference or
the system's accessibility setting turns the interface's animations off. `uiScale` is the interface
size: the `choice` (relative to the system's display scale, `pref.uiScale`), the `zoom` drawn
(relative too), what that is in physical pixels per point (`drawn`) and whether the window is too
small for the choice (`limited`, so `zoom` is smaller). `live` is the live
session of the window's active file as the window shows it (sessions are per file: another tab
shows its own, or `status: "off"`): `session` (its id, null when the file isn't in one),
`sessions` (how many the app has running), `status`, `role`, the number of `peers`, who you `follow`, the
peers whose cursors are drawn on the canvas (`cursorsShown`), whether the Join and Publish to
server dialogs are open (`joinDialog`, `publishDialog`; Escape closes them), the join code the
Share popover shows (`code`, with `share: {via, access}`; null when the file isn't shared with
one), what is typed in the popover's and the home screen's join field (`joinField`), whether the
popover has Local network chosen and Advanced open (`local`, `advanced`), and why the active
document can't be edited now (`readOnly`: the "View only", "Can comment" or "Publishing" reason, else null); the
session itself is `engine.execute {command: "collab.peers"}` (sharing with a join code, hosting,
joining and publishing are `collab.share`, `collab.host`, `collab.join` and `collab.publish`, opening invite links `collab.registerLinks`,
see [mcp.md](mcp.md#live-sessions)). An invite link the app was
started with (`figcraft "figcraft://join?…"`) only opens the Join dialog, and the person confirms the join. `online` is the home screen's Online section:
whether it shows (`open`), your online files as its rows read (`files: [{file, name, detail,
shared, state, hasOwnerToken}]`; never a token or a link of yours), whether the servers are being
asked (`checking`), how many couldn't say (`problems`), and the file whose removal is being
confirmed or renamed (`confirmRemove`, `rename`; Escape closes them); the list itself is
`engine.execute {command: "collab.files"}`. `tabs` lists the open files as the tab strip shows
them: `[{name, live}]`, `live` being `"shared"` (in a live session others get into), `"private"`
(a file of yours on a server, open only to you) or null.

### `ui.pointer {kind, x, y | sx, sy, to?, steps?, shift?, alt?, cmd?, ctrl?, space?, pressure?, pressureTo?}`

A mouse gesture with the current tool. `kind`: `down`, `move`, `up`, `click`, `double`, `hover`,
`drag` (needs `to: [x, y]`; `steps` intermediate moves, default 8). Position in page coordinates
(`x`, `y`) or screen pixels (`sx`, `sy`). `pressure` (0–1) is pen pressure (the Pencil records
it); a drag's pressure goes from `pressure` to `pressureTo`. `space` is Space held: layers moved
with it keep their parent instead of going into the frame under the pointer. Returns `{selection, tool}`. With the Move and Scale
tools, a press on a frame's or section's name label (as the canvas last drew it, along a rotated
frame's top edge) selects and drags that frame; a double-click there renames the frame in place in
the desktop app (the name field opens over the label).

```json
{"id":4,"method":"engine.execute","params":{"command":"tool.set","params":{"tool":"ellipse"}}}
{"id":5,"method":"ui.pointer","params":{"kind":"drag","x":200,"y":200,"to":[300,260],"shift":true}}
```

### `ui.key {key, shift?, alt?, cmd?, ctrl?}`

A key as if typed on the canvas (in vector edit mode the edit keys come first: `V` `P` `B` `Q` `X` `Shift+E` `Shift+W` tools, arrows nudge points, `Delete`/`Shift+Delete`, `Cmd+A`, `Cmd+J`; with the shape builder, `Enter` finishes): a menu shortcut (`{"key":"G","cmd":true}` groups), a tool key,
`Escape`, `Delete`/`Backspace`, `Enter`, number keys (opacity; two quick digits make an exact percentage), arrows (nudge; shift = big nudge; auto layout children move one place instead: along the flow, between wrapped rows, to the next grid cell, or into the neighbouring nested auto layout frame; with `cmd` they resize the selection). With the Comment
tool, `ArrowUp`/`ArrowDown` open the previous/next thread of the Comments panel's list instead
(returns `{"comment": id}`). While text is being edited, the text shortcuts (Bold, alignment,
size steps, Save…) run and other keys go to the text editor. Shortcuts follow the platform the app
runs on (`cmd` is Cmd on macOS and Ctrl elsewhere; on macOS `ctrl` is the separate Control key).
Returns `{"command": id}` for shortcuts.

### `ui.type {text}`

Type into the text being edited (start editing with a double-click, `text.edit.begin {id}`, or the
text tool).

### `ui.input {events}`

Raw window input for the next frame, as if from the mouse and keyboard: it reaches the panels,
popovers and fields (`ui.pointer` and `ui.key` drive the canvas tools and shortcuts instead).
`events` is a list of `{move: [x, y]}`, `{down: [x, y], button?: "secondary"}`,
`{up: [x, y], button?}`, `{touch: [x, y], phase: "start" | "move" | "end", finger?}` (a finger on
a touch screen, 0 by default; finger 0 also moves, presses and lifts the pointer, which then goes
away, as a touch screen does), `{key, shift?, alt?, cmd?, ctrl?, pressed?}` (pressed and released; egui key names
such as `ArrowLeft`, `Escape`, `A`; `pressed: true` only puts the key down and `pressed: false` only
lets it go, to hold it for a key/gamepad trigger's hold time), `{text}` (typed text), `{scroll: [dx, dy], shift?, alt?, cmd?, ctrl?}`
(a mouse wheel at the pointer: the content moves by that many points, so a negative `dy` scrolls down)
`{leave: true}` (the pointer left the window), `{hold: {alt?, shift?, cmd?, ctrl?}}` (keep those modifier
keys down for the frames that follow, e.g. Alt while dragging a component from the Assets panel onto
an instance to swap it; all false releases them) and `{gamepad: "A" | "Gamepad A" | 0, pressed?}` (a
controller button pressed and released in the prototype playing (`pressed` as for keys), the presenter's or else the preview pane's: a
short name, a key/gamepad trigger's name or a standard layout index 0–16; an error when no prototype
plays); positions are window points. As for `ui.key`, `cmd` is Cmd on macOS and Ctrl elsewhere, and
on macOS `ctrl` is the separate Control key. Events of one call
arrive in the same frame, so send a press and its release (or a double-click's two clicks) as
separate calls. Returns `{queued}`. Requests sent after a batch that a frame has already taken run
in the frame after it, so a `doc.switch` (or any other request) never sends the batch into another
file; a batch whose file changed before a frame took it is not applied, and its reply is an error.

```json
{"id":6,"method":"ui.input","params":{"events":[{"move":[1000,315]}]}}
{"id":7,"method":"ui.input","params":{"events":[{"down":[1000,315]}]}}
{"id":8,"method":"ui.input","params":{"events":[{"up":[1000,315]}]}}
```

### `ui.menu.invoke {id}`

Invoke a menu item exactly like clicking it (this may open a dialog). Returns `{ok, lastError}`.

### `ui.set {rightTab?, leftTab?, theme?, home?, homeSection?, homeSearch?, homeFolder?, homeProjectsKind?, homeProjectsFilter?, homeProjectsView?, homeRecentsView?, homeRecentsSort?, homeRecentsOrder?, palette?, mainMenu?, focusRegion?, colorPicker?, variables?, layerFilter?, collapseLayers?, exportPreview?, preview?, previewWindow?, previewFollow?, presentScroll?, colorProfileDialog?, stylePicker?, stylePickerEdit?, stylePickerView?, iconGallery?, protoEditor?, contextMenu?, contextSelectLayer?, commentOpen?, commentDraft?, commentFilter?, commentSort?, commentSearch?, commentReply?, commentEdit?, presentComments?, devCompare?, devCompareMode?, devCompareSplit?, annotationFilter?, resetFrameStats?, pluginsWindow?, pluginsTab?, pluginConfirm?, pluginForm?, devCompareVersion?, versionCompare?, versionCompareMode?, notices?}`

Switch panels and modes: `rightTab` `design|prototype|inspect`, `leftTab` `file|assets|plugins|shapes` (`shapes`: the More shapes panel of a board), `theme`,
`home` (bool), `homeSection` (`recents`, `online`, `templates`, or the project library's `projects`, `folders`, `favorites` or `folder`: which section the home screen shows, as `ui.inspect` reports it; opening
`online` asks each server once what became of your online files), `homeFolder` (a project library folder id: its page shows),
`homeProjectsKind` (`all|folders|design|board`), `homeProjectsFilter` (text: the library page's own filter) and `homeProjectsView`
(`grid|list`, kept in the preferences): the library pages, which `ui.inspect` reports under `homeProjects` (the folder shown, its
folders and files, the sidebar's favourites, the dialog open, whether the library is still to be saved, `changedElsewhere`: another window saved it and which to keep is asked, `quitUnsaved`: why a quit is waiting; confined to automation roots, no file outside them is named), `homeRecentsView` (`grid|list`), `homeRecentsSort` (`modified|name|created`) and `homeRecentsOrder` (`desc|asc`): how the home screen shows its recent files (kept in the preferences; `ui.inspect` reports them under `homeRecents` with each file and whether its picture is in), `palette` (bool: the Actions palette), `mainMenu` (bool, or a top-level menu such
as `"Plugins"` to open the main menu with it open), `homeSearch` (text, at most 256 characters: filters locally known open, recent and online files plus starter templates in Home; an empty string returns to the selected section),
`pluginsWindow` (bool: Plugins ▸ Manage
plugins…), `pluginsTab` (`installed|browse`: that window's tab), `pluginConfirm` (a plugin id of the
directory listed last: its install confirmation shows, as its Install button would; `null` closes
it), `pluginForm` (`{id, command?}`: start that plugin command like its menu item, opening
its parameters form when it has parameters; `null` closes the form), `focusRegion`
(`toolbar|layers|canvas|properties`: give that region the keyboard as F6 would, on the next frame),
`iconGallery` (bool:
every UI icon at 12, 16, 24 and 32 px over the window, for reviewing the icon set), `colorPicker`
(`{fills?, index?}`: open the colour picker on the selection's paint, which notes a Display P3 colour
outside sRGB; `null` closes it), `variables` (bool,
or a collection id or name to show, or `{library, collection?}` for an enabled library's collection: the
Variables editor), `layerFilter` (string:
open the layers search with that filter; `null` closes it), `collapseLayers` (true: collapse the
layers tree), `exportPreview` (bool: the Design panel Export section's preview), `preview` (true or a
frame id: open the prototype preview pane like `proto.preview`; false or `null` closes it),
`previewWindow` (bool: show the open preview pane in an OS window of its own, or back over the
canvas; a one-window build keeps it over the canvas; `ui.inspect`
reports it as `previewWindow`), `previewFollow` (bool: the open preview pane's following, also
`proto.preview {follow}`: the editor selects and shows each screen the prototype reaches, and
turned on, the screen on now; `ui.inspect` reports it as `preview.follow`), `presentWindow` (false or `null`: close the presentation in an OS
window of its own, which `proto.present {window: true}` opens, ending it; `ui.inspect` reports its
player as `presentWindow`, `null` without one), `presentScroll` (`[x, y]`: scroll the presented screen, the full window's else the pane's, clamped
to what it can scroll), `colorProfileDialog` (`srgb|displayP3`: open File ▸ Color profile with that
profile chosen; `null` closes it), `stylePicker` (`fill|stroke|effect|grid|text`: open the style
picker for the selection, `text` being the text style browser of the Typography section; `null`
closes it) with `stylePickerEdit` (a style id or name: open its editor), `stylePickerView`
(`list|grid`), `protoEditor` (`[layer id, interaction index]`: open that interaction's editor in the
Prototype panel; `null` closes it), `contextMenu` (`[sx, sy]`: right-click the canvas at that screen
point, selecting what is under it (with `cmd: true`, the nested layer) and opening the context menu;
`null` closes it), `contextSelectLayer` (bool: open the context menu's Select layer submenu, which
lists every layer under the click). Comments: `commentOpen` (a thread id opens its popover, `null`
closes it), `commentDraft` (`{x, y, width?, height?}`: start a new comment there; with `width` and `height`, both positive, on the page rectangle from `x, y`, its top-left corner, as a drag with the Comment tool does; `ui.inspect` reports the open draft's region as `comments.draftArea`, `[width, height]` or null), `commentFilter`
(`open|resolved|mine|unread|all`: what the Comments panel and the pins show), `commentSort`
(`date|page`), `commentSearch` (the panel's search text), `commentReply` (the open thread's reply
text, focused with the cursor at its end: an `@` there shows the mention picker), `commentEdit` (a
message index of the open thread to edit, 0 for the first; `null` stops), `presentComments` (bool:
the presenter shows the presented frame's comments, also Shift+C there). Developer Mode: `devCompare` (a
frame or section id opens the Compare changes view, like `dev.compare {id, show:
true}`; `null` closes it) with `devCompareVersion` (a version id to compare with; `null`: when it
was marked ready for dev or completed), `devCompareMode` (`sideBySide|overlay`) and `devCompareSplit` (the
overlay slider, 0–1), `annotationFilter` (`all`, `none` for uncategorised, or a category id or name:
the annotations the canvas shows). `versionCompare` (`{from?, to?}`, version ids, left out or `null` for the current file, opens the window comparing two versions, like `version.compare {from, to, show: true}`; `null` closes it) with `versionCompareMode` (`sideBySide|overlay`). `resetFrameStats` (true: start `framesDrawn`,
`frameTimes` and `repaintCauses` over). `notices` (true opens the tab bar's notifications list,
refused in a view-only window, which has no tab bar; false closes it and marks every message read,
`"clear"` empties it). Returns `ui.inspect` (which reports `stylePicker`,
`stylePickerView`, `comments`: `open`, `draft`, `filter`, `sort`, `search`, `editing` and the
`mentions` the picker offers, `devCompare` (`{id, mode, split, version}` or `null`), `devFocus` (the frame the
focus view shows, or `null`), `annotationFilter` and `notices`: `{open, unread, items}`, the
session's messages newest first, each `{text, at, read}` with `at` in Unix seconds).

### `ui.screenshot {path?}`

PNG of the whole window (`window` picks one), UI included (an idle one draws the frame to capture;
a hidden one, or one whose platform visibility is not reported, is asked to paint and the request
is parked with its deadline until it does). Returns
`{path, width, height}`, without `path` `{format: "png", width, height, data}` (base64). Requests
are bounded to four pending, 128 MiB of pixels per image and 256 MiB in flight or
completed-but-undrained. The reservation is the larger of the encoder phase (readback +
straight-RGBA copy + PNG) and the reply phase (readback + PNG + base64); the encoder copy is
dropped before base64 is built, and an oversized encoded reply is refused before base64 is
allocated. The reply carries the request's own id, and the capture belongs to the document and
window it was admitted for; cancellation, a tab switch, a resize/DPI/zoom between issuance and
arrival (retried twice, then an error), an unrepresentable current surface (fail closed), and the
60 s deadline never write late files. A hidden window whose pixels arrived is asked to paint the
pass that drains them, so a completed readback is not left to time out.

### `ui.render {path?, scale?, ids?}`

PNG of the document without UI chrome (works without a window). Without `ids` it exports the
selection, else the page's top-level layers. Returns the export result: written to `path`, or
`{format: "png", data}` (base64) without one.

### `window.new {path?, index?}`

Open a window: with open file `index` moved into it (from whichever window has it), the file at
`path`, or a new file. Returns `{window}` (its id); it comes to the front. The browser build keeps
one window: the file opens as a tab there and the reply is an error saying so. Every window has
its own accessibility tree, so a running screen reader changes nothing. The `window.new` command does the same
for menus, the Actions palette and `engine.execute`.

### `window.list {}`

Every window: `[{id, main, title, files, active, focused, rect, maximized, fullscreen, monitor}]`
(`files` are its tabs' names, `active` the one it shows, `focused` the window requests go to;
`rect` is `[x, y, width, height]` in screen points, its outer position and inner size while it is
neither maximized nor full screen, so a maximized window reports the place it goes back to;
`monitor` is the screen showing most of it, `[x, y, width, height]`, or `null` when none is known).
`ui.inspect` reports it as `windows`, plus `window` (the window it ran in).

### `window.focus {id}`

Bring a window to the front; requests without `window` go to it from now on. The `window.focus`
command does the same.

Closing a window closes its files, asking first when one has unsaved changes; the main window
closing while others are open takes over one of them, and closing the last window quits.

### `save.status {ticket}`

The desktop app writes a `file.save` to a `.figcraft` path on a worker thread, in a hidden window
too, so the window keeps answering while a large file is written. A save can still take longer than
its request waits for a reply (60 s by default); the file is saved when it finishes. A client that
sends `engine.execute {command: "file.save", params, ticket}` with a `ticket` of its own (a unique
string of up to 128 bytes) can ask how that save stands: `save.status {ticket}` answers
`{state: "saving"}`, `{state: "done", ok: true, result}`, `{state: "done", ok: false, error}`, or
`{state: "unknown"}` when no save with that ticket started on the worker (it expired in the queue
before it started, failed before writing, or finished more than 15 minutes ago). Saves to a `.fig`
copy or a file with no path run on the UI thread and are not tracked. `figcraft-cli mcp`'s
`save_file` sends a ticket and, when the reply is lost or comes too late, asks about it for up to
10 minutes.

### `agent.folders {}`

The folders this connection's requests may open files from and save them to:
`{read_folder, write_folder, confined, roots}`. On the agents channel these are the agent folders,
or the app's own automation roots when it was started with any; on `--control` the app's own
automation roots, or `confined: false` (and `null` folders and `roots`) for an app started without
any. `roots` lists every folder that may be read (`read`) and written (`write`), as the app applies
them now. `figcraft-cli mcp`'s `agent_folders` tool asks this.

On the agents channel, `figcraft-cli mcp` sends each request's parameters as
`{"automationWithin": {read, write}, "automationParams": params}`, `automationWithin` being the
roots it was given. The window takes them apart, and runs the request with `automationParams` only
while every folder the request is confined to lies inside `automationWithin` (checked with the
roots it then runs under); otherwise it answers with an error and runs nothing. Right after
signing in, before the first such request, `figcraft-cli mcp` sends `agent.within {}`, which the
agents channel answers with `{"within": true}`. A window from before this check doesn't know the
request, and `figcraft-cli mcp` sends it nothing else: the call fails and says to update FigCraft.

### `app.quit {}`

Close the app (every window, without asking about unsaved changes). Their changes are lost,
unless Preferences ▸ Files ▸ Keep unsaved files when quitting (`pref.keepUnsaved`) is on and their recovery
copies could be written: then they open again, unsaved, at the next start. With that preference
on, a copy that can't be written refuses the quit with an error and leaves the files open.

### Session restore

The desktop app keeps its windows and tabs with the preferences as they change and opens them
again at the next start (see [ui-parity.md](ui-parity.md)); `figcraft --fresh`, or holding
Shift as the app starts (Windows, macOS, X11), starts without them. `ui.inspect` reports it as `session`:

- `saved`: the session kept now, `{windows: [{rect, scale, maximized, fullscreen, monitor, tabs: [{path}
  | {server, file}, page, view: [cx, cy, zoom], group?], front, leftTab, rightTab, leftCollapsed,
  panelWidths, groups?: [{name, color, folded}]}]}`, the main window first. Tabs are saved files and your online files (their
  server and id, never a token); documents never saved aren't in it. A tab's `group` is its tab
  group's place in its window's `groups`.
  `rect` and `monitor` are in the points of the screen the window was on, and `scale` is that
  screen's pixels a point, so a window comes back at the same place and size in pixels on a
  screen of another scale than the main window's. A session kept without `scale` is read in
  the main window's points.
- `startOnHome`: the preference that starts on the Home screen instead (`pref.startOnHome {on?}`).
- `offered`: this run started without the last run's session (that preference, `--fresh`, Shift held at start, or the
  last run never got through restoring), and `session.restore` brings it back.
- `joining`: restored online files still on their way from their servers.
- `unreachable`: open tabs of restored online files whose server couldn't be reached.
- `monitors`: the screens the app knows, `[[x, y, width, height]]` in the main window's points,
  and `monitorScales`: each one's own scale (the system's pixels a point there).

`engine.execute {command: "session.restore", params: {session?}}` restores the session on offer
(else the one kept), or the saved session given: it returns `{windows, opened, joining,
unreachable, missing}` and the windows are placed at the main window's next frame (`window.list`
shows them). `unreachable` names the online files whose join was refused at once; one whose
server fails the join later becomes such a tab too.

An online file whose server can't be reached (it is down, or the computer is offline) still comes
back as a tab in its saved place: an empty document named after the file that can't be edited,
whose canvas says why, with Try again. `engine.execute {command: "session.retry", params:
{index?}}` (the tab in front by default) joins it again from its record on this computer, never
with a token kept anywhere else, and returns `{session, status}`; when the file arrives it takes
the tab's place, on the page and at the view it was left at. When the server still can't be
reached, the tab stays and says why. Closing the tab forgets it and calls off a retry on its way.
Saved files that are gone are different: they are skipped and named in `missing`, as are online
files no longer recorded on this computer or removed from their server.

### Tab groups

Tabs can be gathered in named, coloured groups that fold away behind their header in the tab bar.
A group's tabs stay side by side; a tab that closes leaves its group, and a group with no tabs left
is gone. Groups come back with the session. Tabs are named by their place among the open
documents (as `doc.list` lists them):

- `tabGroup.create {tabs, name?, color?, folded?}` → the group `{id, name, color, folded, tabs}`;
  `color` is one of gray, blue, purple, pink, red, orange, yellow and green.
- `tabGroup.add {group, tabs}`, `tabGroup.remove {tabs}` move tabs into a group and out of theirs.
- `tabGroup.set {group, name?, color?, folded?, toggleFolded?}` names, colours, folds or unfolds it.
- `tabGroup.ungroup {group}` ends the group; its tabs stay open.
- `tabGroup.list {}` → `{groups}`.
- `file.moveTab {from, to, group?}` moves a tab into a group (its id) or out of one (`null`); without
  `group` it joins the group of the tabs either side of it.

## Example session (shell)

```sh
port=7979
figcraft --control $port &
sleep 2
token=$(cat "$HOME/.config/FigCraft/control/$port.token")   # macOS: ~/Library/Application Support/FigCraft
exec 3<>/dev/tcp/127.0.0.1/$port
echo '{"id":1,"method":"engine.execute","params":{"command":"frame.create","params":{"preset":"iPhone 16","x":0,"y":0}},"token":"'$token'"}' >&3
read -r reply <&3; echo "$reply"
echo '{"id":2,"method":"ui.screenshot","params":{"path":"/tmp/figcraft.png"}}' >&3
read -r reply <&3; echo "$reply"
```

For agents, prefer the MCP server (`figcraft-cli mcp --automation-read-root DIR
--automation-write-root DIR` with agents turned on in FigCraft for the open window, or `figcraft-cli mcp --headless --automation-read-root DIR --automation-write-root
DIR` without one, see `docs/mcp.md`): it wraps these methods in documented tools and returns images inline.

## In the browser: `window.figcraft`

The web build has no TCP server (a page can't listen on a socket), so it offers the same methods to the
page itself, as promises on `window.figcraft` (`apps/figcraft-web/src/api.rs`). An agent driving FigCraft in a
browser tab, or a host app showing it in an `<iframe>`, uses the commands it would send to the desktop
app. It is opt-in: the page installs `window.figcraft` only when its URL has a `control` query entry
(`index.html?control`, which can be combined with other flags: `?webgl&control`), or when the canvas has a
`data-control` attribute (a page that runs FigCraft in its own document, `data-host="page"`, cannot always choose its URL).

| Call | |
|---|---|
| `figcraft.request(method, params)` | any control method of this document → its `result` |
| `figcraft.execute(command, params)` | `engine.execute` |
| `figcraft.commands()` | `engine.commands` |
| `figcraft.docInspect(params)` / `figcraft.uiInspect(params)` | `document.inspect` / `ui.inspect` |
| `figcraft.inspect()` | `document.inspect` (the name before `docInspect`) |
| `figcraft.screenshot(params)` | `ui.screenshot` (no `path`: the PNG comes back inline, also as `data`) |
| `figcraft.openFile(name, bytes)` | runs `file.open` with the bytes as `data` and resolves with its result |
| `figcraft.captureDownloads(on)` | while on, a save or export is kept in the page instead of downloaded |
| `figcraft.files()` / `figcraft.readFile(name)` | the kept files (`{path, size}`) / one of them as a `Uint8Array` |

A document a host page opened (`?host=parent` or `data-host="page"`, see `packaging/web/README.md`)
has no path in the browser: `file.save` with no `path` then saves it as the user's Save does, handing
it to the page as `figcraft:save` under the page's file name. It resolves with the save's `name` and
`saved` (`pending: true` while a confirmed save waits for the page), or rejects when it wasn't handed
over.

Errors reject with an `Error` carrying the method's message. Requests run on the UI's next frame, so a
hidden tab (whose frames the browser pauses) answers when it is shown again.

`request`, `execute`, `commands`, `docInspect`, `uiInspect` and `screenshot` come from [`craft-web-api`](https://github.com/storytold/craft-libs/tree/main/crates/web-api) (storytold/craft-libs#413), the same shape in every Craft app. A call the app does not answer within 30 seconds rejects, and the app drops it unrun if it had not started it. `openFile`, `captureDownloads`, `files`, `readFile` and `inspect` are FigCraft's own.
