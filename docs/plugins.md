# FigCraft plugins

A FigCraft plugin is a WebAssembly module with a small JSON manifest. It acts on the document only
through FigCraft's commands, the same ones the menus, the CLI, the control channel and the MCP
server run (`figcraft-cli commands` lists them), so a plugin can do what a script can do, within the
permissions its manifest asks for, and nothing more.

- **Sandboxed.** Plugins run in [wasmi](https://github.com/wasmi-labs/wasmi), a pure-Rust
  WebAssembly interpreter (no JIT), in the desktop app and in the browser build alike. There is no
  WASI: no file system, network, clock or randomness (since API 7 the host hands each call its
  time instead, and since API 9 FigCraft can make web requests for it to the hosts its manifest
  names, see below). A run has an instruction budget (fuel) and a
  memory cap, so an endless loop or a runaway allocation fails that run, not the app.
- **One undo step.** Everything a run does is one step in the undo history, named after the plugin;
  so is everything one callback from its panel does. When a run or a callback fails (the plugin
  returns an error, traps, panics or runs out of fuel or memory), the document, selection and page
  are put back as they were.
- **Panels and settings (API 2).** A plugin can show a small panel of its own while it runs: FigCraft
  draws its fields and buttons with its own widgets and calls the plugin back when one is used
  (since API 10 a named picture in it too). A plugin can also keep settings from one run to the next.
- **Widgets (API 3).** A plugin can put a layer of its own on the canvas: it describes the layer
  (frames with auto layout, text, shapes, images), FigCraft builds it, and a click on one of its
  parts calls the plugin back to redraw it from its state, which is kept in the document. Since
  API 4 a widget can also have editable text fields and a small property menu, since API 5 it
  can open its plugin's panel, whose buttons and fields redraw it, since API 6 it can draw
  lines and SVG pictures, since API 13 it can ask to be called back once after a delay (a
  timer), and since API 14 its fields can have a placeholder, a length limit and a single line.
- **Permissions.** The manifest says whether the plugin only reads the document or may edit it, and
  can narrow the commands it may call. FigCraft enforces both. Since API 8 it can also name
  libraries it ships, which it may then enable in the open file, since API 9 web hosts it may
  read from, and since API 11 team libraries on a server it may enable.
- **Distribution.** A team's own `figcraft-server` can keep a plugin directory: plugins are
  published to it with the server's key, browsed and installed from Plugins ▸ Manage plugins, and
  updated when a newer version is published (see [Plugin directories](#plugin-directories)). No
  third-party service is involved.

## Logging limits

Logs have separate limits from the plugin's WebAssembly memory and general message limits. By
default, each run or panel/widget callback may log at most:

| Limit | Default |
|---|---|
| UTF-8 bytes per log line | 8 KiB |
| Total UTF-8 log bytes | 1 MiB |
| Log lines (including empty lines) | 1,000 |

The sandbox checks these limits before copying a line from plugin memory or forwarding it to the
application logger. Accepted lines are kept in the run's `logs` result and forwarded once; the
same byte and count budgets apply to both. The byte budget counts the strings' contents, excluding
their container overhead. The general message limit also applies to log lines.

Exceeding a log limit fails the run with a limit error and rolls back its document edits, selection
and page, just like other sandbox failures. Earlier accepted lines may already have reached the
application log. Each callback starts with fresh budgets. Keep log messages short and summarize
large data instead of logging it in full.

## Using plugins

- **Plugins ▸ Development ▸ Import plugin from manifest…** picks a `figcraft-plugin.json`. The
  plugin is kept in the preferences and its module is read again on every run, so a rebuilt
  development plugin runs its new code without importing it again.
- The desktop app saves the preferences the moment a plugin is imported, installed, updated or
  removed, or changes its settings (a temporary file renamed over the old one), so a crash or a
  killed app never loses them; it doesn't wait until it quits.
- The installed plugins head the **Plugins** menu: a plugin with one command is an item, one with
  several a submenu. A command with parameters (an ellipsis after its name) first opens a small form
  with a field per parameter, drawn with FigCraft's own widgets; **Run** runs it.
- **Plugins ▸ Run last plugin** (⌥⌘P on macOS, Ctrl+Alt+Shift+P on Windows and Linux, where
  Ctrl+Alt+P is Pixel preview) runs the last plugin command again with the same parameters.
- **Plugins ▸ Manage plugins…** has two tabs. **Installed** lists the installed plugins (version,
  access, where each comes from: its manifest path or the server it was installed from) with a
  Remove button for each, and an Import button. **Browse** shows a server's plugin directory, with
  Install, Update and Remove, each plugin's rating, and Rate for those installed (see [Plugin directories](#plugin-directories)).
- **Plugins ▸ Widgets** lists the installed widget plugins; picking one puts its widget in the
  middle of the view.

A message the plugin shows (`notify`) appears as a toast; so does a text result.

**Plugin panels.** A plugin written for API 2 can show a panel while it runs: a floating window,
first placed beside the properties panel (drag its title bar to move it), with the plugin's notes,
pictures, fields (text, number, slider, checkbox, menu, list, colour) and buttons, drawn with FigCraft's own widgets
and named for screen readers. A colour field's swatch opens FigCraft's colour picker (the plugin hears
of the colour when a drag in the picker ends); its hex can also be typed. Pressing a button or
changing a field calls the plugin back with every field's value; what that callback does is one
undo step (none when it changes nothing), and the plugin can update the panel or close it. In a
plugin written for API 10, a picture the plugin named works like a button: click it, or Tab to it
and press Enter or Space (screen readers call it a button, by its label); other pictures only show. The
module stays loaded while its panel is open, so the plugin keeps its state between callbacks.
Closing the window ends the plugin's session. Each plugin has at most one panel, and the panels of
different plugins open side by side (leftwards from the first, three to a row);
running a plugin again replaces its own panel. An open panel costs nothing while nobody uses it (no
frames are drawn).

**Docked panels.** A panel whose spec says `"placement": "sidebar"` shows in the left sidebar
instead, under a Plugins tab on the rail beside File and Assets (the tab is there only while such a
panel is open). A newly docked panel opens the sidebar on that tab; the panels of several plugins
stack there, each under its title with a close button that ends its plugin's session, and their
fields take the sidebar's width. Everything else is as for a floating panel. `"floating"` is the
default; an older FigCraft ignores `placement` and floats the panel.

**Libraries a plugin ships (API 8).** A plugin can bring libraries with it (icon sets, logos, a
design system's components) as `.figcraft` library files in its `assets` folder, and name them in
`permissions.libraries`. It may then enable one of them in the open file with
`library.add {path: "<its file name>"}`, as Assets ▸ Libraries ▸ Add does, and use it with
`library.place`, `library.applyStyle` and the other `library.*` commands; adding it is part of the
run's undo step. FigCraft reads the file from the plugin's own `assets` folder (past automation
roots for a plugin installed from a directory, as its module is): any other name, a path, a server
link, a link in that folder or a plugin without the permission is refused, and the plugin gets the
library's id, name and assets but not where the file is (a file that can't be read fails with a
fixed message). A plugin imported without its folder
(`plugin.import {manifest, wasm}`, the browser) has no files to enable. It needs `write` access,
since enabling a library changes the file; the libraries named allow `library.add` even when
`permissions.commands` leaves it out. Manage plugins lists them under the plugin, the install
confirmation says an API 8 plugin may enable libraries that come with it, and publishing to a
directory refuses a plugin whose `assets` folder lacks one it names.

```json
"permissions": {"access": "write", "commands": ["library.place", "library.list"], "libraries": ["icons.figcraft"]}
```

**Reading the web (API 9).** A plugin that needs fresh data (an icon or token catalogue, a
translation table, a template list) can name the hosts it reads from in `permissions.network`, and
then ask FigCraft for an address on one of them with `http_request`. Nothing else reaches the
network: there are no sockets, and the commands that do (`collab.*`, plugin directories, and team
libraries other than those [a plugin may enable](#using-plugins)) stay closed to plugins.

```json
"permissions": {"access": "write", "network": {"allowedDomains": ["catalogue.example.org"], "methods": ["GET"]}}
```

- Hosts are exact names (up to 16): no wildcards, ports, schemes or paths. Methods are `GET` and
  `HEAD` (`GET` when none is given).
- Only `https://` addresses on exactly those hosts, on the default port and without user info, are
  requested; any other is refused before anything is sent.
- FigCraft sends the request itself, with no cookies, sign-ins or other credentials of yours, and
  follows no redirects: the plugin gets the redirect (`status` and `location`) and may ask for the
  new address, which is checked again.
- No proxy is used, and an address that resolves to this computer or the local network is refused
  when it connects (a host name, not an IP address, goes in the manifest).
- A run (and each panel or widget callback) makes 8 requests at most. Each waits 10 seconds at
  most, and the app waits with it. A response over 4 MB fails.
- The plugin gets `{status, url, contentType, location?, body}`, with `bodyBase64` instead of `body`
  when the response isn't text.
- Importing such a plugin asks first: Plugins ▸ Import plugin from manifest shows the hosts and
  **Import** installs it if the manifest still asks for exactly those hosts (`plugin.import` needs
  `confirm: true`, or the `approval` that `check: true` reported, which for hosts alone is their
  `permissions.network`; `check: true` reports what a manifest asks for without installing it).
  Manage plugins lists the hosts under the plugin. Installing one from a
  [plugin directory](#plugin-directories) asks the same way: the directory lists its hosts, and the
  install confirmation shows them before anything is downloaded.
- A session confined to automation roots (`figcraft-cli mcp`) makes no requests, as it reaches no
  server. The browser build runs no plugins.

**Sending data to the web (API 12).** A plugin that saves to a service (a translation memory, a
ticket tracker, a design token store) can also ask for `POST`, `PUT`, `PATCH` and `DELETE`, and
give its requests headers and a body of its own:

```json
"api": 12,
"permissions": {"access": "write", "network": {"allowedDomains": ["tokens.example.org"], "methods": ["GET", "POST"]}}
```

```json
{"url": "https://tokens.example.org/sets", "method": "POST",
 "headers": {"Content-Type": "application/json", "X-Api-Key": "…"}, "body": "{\"name\": \"Brand\"}"}
```

- Methods that send data need `"api": 12` and `write` access: a read-only plugin, the kind that
  also runs from Developer Mode's Inspect tab, stays with `GET` and `HEAD`. An older manifest that
  names them is refused.
- `body` is text; `bodyBase64` carries bytes instead. A body goes only with a method that sends
  data, and is 1 MB at most. FigCraft sets no `Content-Type`: name it in `headers`.
- `headers` is an object of text values, 16 at most; a name is up to 64 letters, digits and
  `-` (an HTTP token), a value up to 1024 bytes on one line. FigCraft sets the headers that route,
  frame or sign the request itself, so a plugin can't set `Host`, `Cookie`, `Cookie2`,
  `Authorization`, `Content-Length`, `Transfer-Encoding`, `Connection`, `Keep-Alive`, `TE`,
  `Trailer`, `Upgrade`, `Expect`, `Accept-Encoding`, any `Proxy-*` or any `Sec-*`; a name given
  twice (in any case) is refused too. An API key goes in a header of the service's own (such as
  `X-Api-Key`).
- Everything else is as for reading: HTTPS to the exact hosts only, on the default port, without
  user info, never to this computer or the local network, 8 requests a run, and a response over
  4 MB fails. A plugin written for API 9–11 sends neither headers nor a body, whatever its request
  says.
- The import confirmation says that the plugin can send data to its hosts and names its methods;
  Manage plugins lists them under the plugin. A plugin directory's entries list hosts but not
  methods, so such a plugin is neither published to nor installed from one ("it sends data to the
  web, which a plugin directory can't show yet"): import it from its manifest.

**Team libraries (API 11).** A plugin that sets up a file with a team's design system (a starter
kit, a page template, a component checker) can enable that team's library from its
`figcraft-server`, as Assets ▸ Libraries ▸ Add does with a share link. It names the libraries in
`permissions.teamLibraries`, each by a share link of the library's file or by the server's address
alone, which lets it enable any library on that server:

```json
"permissions": {"access": "write", "commands": ["library.place", "library.list"],
                "teamLibraries": ["figcraft://join?host=design.example.org:47900&file=7f3c9a1e&team=1", "wss://libraries.example.org/figcraft"]}
```

- The plugin calls `library.add {path: "<a share link>"}`, the command a user's Add runs, and uses
  the library with `library.place`, `library.applyStyle` and the other `library.*` commands; adding
  it is part of the run's undo step. The link must reach a server the manifest names (the same
  scheme, host, port, path and certificate pin) and, for a link entry, that file; any of the file's
  links will do (a view link, its team-list link). Any other link, a server address alone or a
  link that can be read two ways (`%` escapes, a key given twice, user info) is refused before the
  server is asked.
- Links are kept in the document as a user's are; the plugin gets the library's id, name and
  assets, but not the link, and a failure (the server can't be reached, the file holds no published
  library) is a fixed message, since a server's reason may quote the link's token.
- Importing such a plugin asks first, as for web hosts: Plugins ▸ Import plugin from manifest lists
  the libraries and servers (links without their tokens), and **Import** installs it if the
  manifest still names exactly those. `plugin.import` needs `confirm: true` or the `approval` that
  `check: true` reported (`{teamLibraries, network?}`), so importing an update that names other
  libraries asks again. Manage plugins lists them under the plugin. A
  [plugin directory](#plugin-directories) lists them too, and installing from it asks the same way.
- Enabling one needs `write` access, since it changes the file; the names allow `library.add`
  even when `permissions.commands` leaves it out. Up to 16 entries.
- The plugin can also have them checked for updates with `library.check {library?}`, as Assets ▸
  Libraries does, and gets the same `{checking}` back; `library.updates` then lists what changed.
  It checks only enabled team libraries its manifest names, by the same rule as `library.add`: with
  `library` (an enabled library's id, name or link) one that the manifest doesn't name is refused
  with the reason, and without it the others are left out (`checking` counts the ones asked). It
  asks no other library's server, not even one the user checked before, and an unknown parameter
  is refused before anything is asked. Like a user's check, the libraries it checked are asked from
  then on by themselves. A read-only plugin (one Dev
  Mode runs) may name team libraries too, to check them; enabling them or accepting their updates
  (`library.acceptUpdates`) edits the file and is refused. The names allow `library.check` even
  when `permissions.commands` leaves it out.
- A session that reaches no server refuses with the reason: one confined to automation roots
  (`figcraft-cli mcp`) says commands don't reach the network, and one without a network link
  (`figcraft-cli run`, the browser build without a server) says team libraries need the desktop app
  or the MCP server.

**Widgets.** A widget is a frame on the canvas that belongs to its plugin. It moves, copies,
deletes, exports and undoes like any layer, as one layer: the layers inside it are locked. Clicking
one of its parts that the plugin made clickable (with the Move tool; the pointer turns into a hand
over them) calls the plugin back, which redraws the widget; that click is one undo step. Dragging
moves the widget instead, and Shift- or Cmd-clicks only select. Each widget keeps its plugin's id
and its state (a small JSON object) in its own layer data, so a saved file, a copy, an undo step or
a live session carries the widget as it is, and a copy is a widget of its own. A widget whose
plugin isn't installed stays as it was drawn; clicking it says the plugin is missing. Widgets work
the same on boards, placed from the board toolbar's Actions palette or Plugins ▸ Widgets.

**Panels from widgets (API 5).** As a Figma widget's click handler can show a plugin window, a
widget's callback (a click, a field edit or a menu item) can show its plugin's panel with `ui_show`.
The module then stays loaded while the panel is open, like any panel's, and each of the panel's
callbacks gets the widget too (`widget`: its id and current state, no `event` of its own), so the
plugin can redraw the widget with `widget_render`: the callback and the redraw are one undo step. A
widget removed meanwhile isn't redrawn (the callback fails and rolls back; the panel stays open), and
`ui_close` from either side closes the panel. A plugin written for an older API that calls `ui_show`
from a widget still opens nothing, as before. In a presented prototype, where widgets react on the
prototype's own copy, no panel opens.

**Fields and menus (API 4).** A text layer of a widget can be an editable field: double-click it
with the Move tool and it is edited like any text (all of it selected first). When editing ends
(Escape, or a click elsewhere), the typing is put back and the new value goes to the widget
instead: it is cleaned (line breaks kept, tabs become spaces, other control characters dropped),
refused when longer than 1,000 characters, written into the widget's state under the field's
name and into the field's text, and the plugin is called back to redraw, all as one undo step
(none when the text didn't change). The value lives in the state, so it syncs and saves like the
rest of it. A widget can also carry a property menu: while it is the only layer selected, a
small bar over it shows its actions and toggles as buttons and its colour choices as swatches;
using one calls the plugin back, one undo step. The labels are the plugin's own text.

**Field settings (API 14).** A field can have three settings of its own. A **placeholder** is shown
in the field's colours at half their opacity while the field is empty, typing into it included; it
is never the field's value (the state keeps an empty value), and the caret starts before it. A
**maximum length** stops typing and pasting at that many characters (a paste is cut
short), and `widget.setText` refuses a longer value. A **single-line** field takes Enter as the end
of the edit, which hands the value to the widget, and turns line breaks in pasted text, and in
`widget.setText` values, into spaces. A field without them behaves as it did in API 4. Layers
that show the same field share its length and single line. The settings live with the widget's
layers, so they are the same on the canvas, on boards and in a presented prototype.

In a presented prototype (the presenter or the preview pane) clicks on a widget's clickable parts
call its plugin back the same way, with the same limits, but on the prototype's own copy of the
file: the widget changes in the prototype only, the file and its undo history stay as they are,
and restarting the prototype starts the widget over. An interaction on the clicked layer wins over
the widget. A click on a widget's field there opens a box over it, with the field's placeholder,
length and single line; Enter in a single-line field, a click elsewhere, or the prototype moving
to a screen without the field hands the value to the plugin on the prototype's copy (before
anything that click does to the widget), and Escape or restarting the prototype drops it.

If a callback fails, it is rolled back and its message shown; a plugin that returned an error
keeps its panel, one that crashed or ran out of fuel or memory loses it.

From scripts, the CLI and MCP the same commands apply, panels included:

```jsonl
{"command": "plugin.import", "params": {"path": "plugins/tidy-names"}}
{"command": "select.all", "params": {}}
{"command": "plugin.run", "params": {"id": "org.figcraft.examples.tidy-names", "command": "tidy", "params": {"case": "Title Case"}}}
{"command": "plugin.import", "params": {"path": "target/plugins/dist/swatch-grid"}}
{"command": "plugin.run", "params": {"id": "org.figcraft.examples.swatch-grid", "command": "panel"}}
{"command": "plugin.event", "params": {"id": "org.figcraft.examples.swatch-grid", "control": "palette", "value": "Ocean"}}
{"command": "plugin.event", "params": {"id": "org.figcraft.examples.swatch-grid", "control": "generate"}}
{"command": "plugin.close", "params": {"id": "org.figcraft.examples.swatch-grid"}}
{"command": "plugin.import", "params": {"path": "target/plugins/dist/counter"}}
{"command": "widget.insert", "params": {"plugin": "org.figcraft.examples.counter", "x": 0, "y": 0}}
{"command": "widget.list", "params": {}}
{"command": "widget.click", "params": {"id": 12, "target": "increment"}}
{"command": "widget.setText", "params": {"id": 12, "field": "label", "value": "Votes"}}
{"command": "widget.menu", "params": {"id": 12, "item": "color", "value": "#14AE5C"}}
{"command": "widget.menu", "params": {"id": 12, "item": "auto", "value": true}}
{"command": "widget.fireTimers", "params": {"all": true}}
```

`figcraft-cli run script.jsonl --in design.figcraft --out tidy.figcraft` runs that headless; over
MCP, `run_command` takes the same ids. A session started by the CLI or the MCP server starts with no
plugins: import them in the script.

| Command | Params | Does |
|---|---|---|
| `plugin.list` | `{}` | `{plugins: [{id, name, version, description, main, api, permissions, commands, path, loaded}], last: {id, command}}` |
| `plugin.import` | `{path}` or `{manifest, wasm}` | `path` is a `figcraft-plugin.json` or its folder. Without files (the browser, tests), pass the manifest (an object or JSON text) and the module as base64 `wasm`; such a plugin lasts for the session only. A plugin with the same id is replaced. The module is checked first. |
| `plugin.remove` | `{id}` | Uninstalls it. |
| `plugin.run` | `{id, command?, params?, fuel?}` | Runs a command (default: the first) with its parameters checked against the manifest and the missing ones filled with their defaults; `fuel` lowers the instruction budget (for the panel's callbacks too). Returns `{plugin, command, output, logs, calls, fuel, panel}`; `output` is the plugin's result, parsed as JSON when it is JSON; `panel` is the plugin's open panel (as `plugin.ui` returns it) or null. |
| `plugin.ui` | `{id?}` | Plugin `id`'s open panel: `{plugin, command, title, placement, controls, values}` (`values`: every field's current value by name), or null. Without `id`, the panel opened last. |
| `plugin.event` | `{id, changes: true}` | Delivers pending editor changes to an API 16 panel. Returns null when nothing is pending or a gesture is in progress. |
| `plugin.event` | `{id, control, value?}` | Uses a control of plugin `id`'s open panel, as a click would: a button (no `value`), or a field set to `value` (checked like a parameter: a number is clamped, a list or menu value must be one of its options, a colour must be hex). The plugin is called back; returns like `plugin.run`. |
| `plugin.close` | `{id}` | Closes plugin `id`'s panel and ends its session. `{closed}` says whether one was open. |
| `plugins.runLast` | `{}` | Runs the last plugin command again. |
| `plugins.manage` | `{}` | Opens the Plugins window; returns the list like `plugin.list`. |
| `widget.insert` | `{plugin, x?, y?, fuel?}` | Puts widget plugin `plugin`'s widget on the current page, its top-left at `x`, `y` (default: centred in the view), and selects it; the plugin draws it. One undo step. Returns `{id, plugin, state, targets, fields, menu, output, logs, calls, fuel}`: `targets` are the names of its clickable parts, `fields` of its editable fields, `menu` its property menu items. |
| `widget.click` | `{id, target, fuel?}` | Clicks part `target` of widget `id` (or of the widget a layer `id` is in), as a click on the canvas would: the plugin is called back and redraws it. One undo step; returns like `widget.insert`. |
| `widget.setText` | `{id, field, value, fuel?}` | Sets editable field `field` of widget `id` (or of the widget a layer `id` is in) to the text `value`, as editing it on the canvas would: the value (at most 1,000 characters or the field's `maxLength`, cleaned; in a single-line field line breaks become spaces) goes into the state under the field's name and into the field's text, and the plugin is called back. One undo step; returns like `widget.insert`. |
| `widget.menu` | `{id, item, value?, fuel?}` | Uses item `item` of widget `id`'s property menu, as its bar would: an action takes no `value`; a toggle takes `true` or `false` (default: the opposite of now); a colour takes one of its options (hex, any case). The plugin is called back. One undo step; returns like `widget.insert`. |
| `widget.hover` | `{ids?}` | Shows the hover styles of widget layers `ids`, as the canvas does while the pointer is over them: a live preview with no undo step, which the next command (or no `ids`) ends. Returns `{hovering}`. |
| `widget.list` | `{}` | `{widgets: [{id, plugin, name, page, state, targets, fields, menu, timers}]}`: every widget in the file; `timers` are its pending timers, `[{id, timer, dueInMs, whilePresenting}]`, soonest first. |
| `widget.fireTimers` | `{id?, all?, presenting?, fuel?}` | Calls widgets back for their timers that are due, as the app does on its own (see [Widget timers](#widget-timers)), so a script or a test needs no waiting: `all: true` fires every pending timer now, `presenting: true` only those that fire during a presentation, and `id` (a widget or a layer in one) only that widget's. Each call back is one undo step when it edits. Returns `{fired: [{id, timer, state, output, logs} \| {id, timer, error}], pending, held}`: `pending` like `widget.list`'s `timers`, `held` why the file holds its timers now (read-only, an edit in progress), or null. |
| `plugin.directory.list` | `{server?, query?}` | The plugin directory at `server` (`ws://host:port/`; default: the one browsed last): `{server, plugins: [{id, name, version, description, author, api, access, commands, widget, bytes, sha256, published, versions, hosts, teamLibraries, installs, installed, update, rating}], ratings}`, the latest version of each plugin whose id, name, description or author contains `query`. `hosts` are those it reads from the web (empty when it doesn't, and from a server too old to list them); `teamLibraries` the team libraries it may enable, each `{server, file}` (`file` null: any library on that server; empty when it enables none, and from a server too old to list them). `installs` is how many times the plugin was installed from the directory, all versions together and at most once a day per address (null from a server too old to count them). `installed` is the installed version (or null), `update` whether the listed one is newer. `rating` is `{average, count}` (`average` null while nobody rated it), or null from a server too old to keep ratings, when `ratings` is false. |
| `plugin.directory.install` | `{id, version?, confirm, server?, sha256?, hosts?, teamLibraries?}` | Downloads version `version` (default: the latest) and installs it, or updates the installed one. `confirm` must be `true` (installing runs the plugin's code: show its permissions and the hosts it reads from the web first); without it nothing is downloaded. The download must match the SHA-256 the directory lists (and `sha256`, the one shown, when given), and its manifest must ask for exactly the hosts and team libraries the directory lists. A plugin that reads from the web also needs `hosts`, the hosts shown to the user, which approves them (as `confirm` does for an import), and one that enables team libraries `teamLibraries`, the libraries shown (as listed, or as share links); only an update with `samePermissions: true` whose permissions stay as installed goes without. Returns `{installed, name, version, permissions, sha256, teamLibraries, path, source, installs, replaced}`, `installs` being the directory's count with this download in it (null when the server doesn't count). |
| `plugin.directory.updates` | `{}` | Asks the directories the installed plugins came from (no other server) for newer versions: `{checked: [servers], failed: [{server, reason}], updates: [{id, name, installed, version, server, hosts, teamLibraries, permissionsChanged}]}`. A server that can't be reached is in `failed`, and what it offered before stays. Update with `plugin.directory.install {id, version, server, confirm: true}` (with `hosts` once shown, for a plugin that reads from the web, and `teamLibraries`, for one that enables team libraries); pass `samePermissions: true` to have it refused when the permissions changed. |
| `plugin.directory.rate` | `{plugin, stars, server?}` | Rates an installed plugin 1–5 `stars` (a whole number) in the directory it was installed from (for one imported, `server` or the directory browsed last), as this app's rater id (kept with the preferences, made at the first rating); a later rating replaces the earlier one. Returns `{plugin, stars, server, rating: {average, count}}`. Refused with the reason when `stars` is outside 1–5, the plugin isn't installed, the directory doesn't hold it, or the server is too old to keep ratings. |
| `plugin.directory.publish` | `{path \| plugin, server}` | Publishes a plugin folder (or its `figcraft-plugin.json`), or an installed plugin, as a new version. `server` carries the server's key: `ws://host:port/?key=…`. Returns `{published, server}`. |
| `plugin.directory.unpublish` | `{id, version?, server}` | Removes one version (default: every version) from the directory; needs the key. Returns `{id, removed}`. |

## Plugin directories

A `figcraft-server` ([`server.md`](server.md#plugin-directory)) can keep a directory of plugins for a
team. Anyone who can reach the server may browse it and install from it; only whoever has the
server's key may publish to it or unpublish from it. There are no accounts: the server's operator
decides who gets the key and moderates what's there.

**Installing.** In **Plugins ▸ Manage plugins… ▸ Browse**, type the server's address
(`ws://host:47900/`, or `wss://…` behind TLS) and press **Browse**: nothing is fetched before that.
The list shows each plugin's latest version, author (as the publisher typed it), how many times it
was installed ("12 installs"; a server that doesn't count installs shows none), size, the
access it asks for, for a plugin that [reads the web](#using-plugins) the hosts it reads
from, and for one that [enables team libraries](#using-plugins) each library's server and file
("any library on" a server its manifest names alone); the search filters it. The server counts a
download of a plugin as an install once it is complete (the server sent all of it and the app says
all of it arrived), any version and updates included, at most once a day from one address, so
reinstalling or refreshing doesn't add to it; after an install, the row shows the new count.
**Install** opens a confirmation that lists what the plugin asks
permission to do (read or edit the document, the commands it may call, whether it draws a widget,
the hosts it may read from the web, the team libraries it may enable), the server it comes from
and its SHA-256; only its **Install** button downloads and installs it. A plugin whose manifest
asks for other hosts or team libraries than the directory showed is refused
(`plugin.directory.install` installs a plugin that reads from the web only with the hosts shown
passed as `hosts`, and one that enables team libraries only with the libraries shown passed as
`teamLibraries`, and refuses one that asks for others). A directory lists a library by its server
and file, never by a link's token. The app never waits for the server: while the listing or the download is on its way,
Browse shows "Fetching from the server…" and the confirmation "Installing…", each with **Cancel**,
and the rest of the app keeps working (closing the window cancels too). The window is drawn again
only when the answer arrives. Scripts, the CLI, the control channel and the MCP server get their
answer from the same commands as before, waiting for it. The download must match the SHA-256 the directory lists, and the bundle is then
checked like an imported plugin (manifest, plugin API version, the module compiled but not run,
asset names) before anything is written. A plugin installed this way runs in the same sandbox,
with the same limits and its manifest's permissions, as any other.

The desktop app keeps such plugins per user, beside its settings (`Plugins/` in FigCraft's settings
folder: `%APPDATA%\FigCraft` on Windows, `~/Library/Application Support/FigCraft` on macOS,
`~/.config/FigCraft` elsewhere; `config/` beside the executable in a portable copy), each in a folder of its own named by a hash of its id, with its
module and its assets. The CLI and the MCP server install for the session only.

**Updating.** When the directory has a newer version than the one installed, the plugin's row
offers **Update**, with the same confirmation (the permissions may have changed). **Remove**
uninstalls it and deletes its folder.

**Rating.** Each plugin's row shows its rating: one to five stars filled to its average, then the
average and how many rated it ("4.2 (12 ratings)"), or "No ratings yet". A plugin you installed
from that directory (or imported yourself) also offers **Rate**, which shows five stars: click one
to rate it. There are no accounts, so the app rates as a random id it makes at your first rating and
keeps with its settings (every window of the desktop app rates as that one id): the directory
counts one rating per app, and rating again replaces yours.
Scripts and MCP rate with `plugin.directory.rate {plugin, stars}`. A rating outside 1–5, or for a
plugin the directory no longer holds, is refused with the reason. A server older than ratings
still lists its plugins; Browse then says "Ratings aren't available: this server is older than
this app." and offers no Rate (`plugin.directory.list` returns `ratings: false`, and
`plugin.directory.rate` says the directory doesn't keep ratings). Rating counts in the server's
budget of changes per address, and the operator can clear a plugin's ratings
([`server.md`](server.md#plugin-directory)).

FigCraft also looks for updates by itself: when it starts and then every hour, it asks the
directories your installed plugins came from (only those servers, and only when some plugin came
from one) for newer versions, without waiting for them. A plugin with a newer version says so in
**Plugins ▸ Manage plugins… ▸ Installed** ("Version 1.2.0 is available.") and its row offers
**Update**. When the new version asks for the same permissions, Update installs it at once;
when they differ (a web host or a team library added or changed counts), the row says so ("It
enables other team libraries." when the libraries change) and Update first shows the
confirmation with the new permissions. A server that can't be reached is skipped until the next check, and nothing is
downloaded until you press Update. Scripts and MCP run the same check with
`plugin.directory.updates`.

**Publishing.** A plugin folder holds `figcraft-plugin.json`, the module its `main` names and, if
you like, an `assets/` folder of up to 32 plain files (an icon, a licence) that are installed with
it. Publish it with the server's key:

```sh
FIGCRAFT_SERVER_KEY=<key> figcraft-cli plugin publish target/plugins/dist/counter --server ws://host:47900/
```

(the key may also be in the address, `?key=…`, but the environment keeps it out of your shell
history), or `plugin.directory.publish {path, server}` from a script or MCP. The server checks the
whole bundle before keeping it, refuses a version that isn't newer than the one it has, and lists
the new version at once. A plugin that reads the web is listed with its hosts; a server older
than that can't show them, so the app doesn't publish such a plugin there, and installing one
from it is refused ("it asks for network access, which a plugin directory can't show yet").
A plugin that enables team libraries is listed with them, each entry of its
`permissions.teamLibraries` checked when it is published (a share link of a library's file or a
server's address, read as the app reads it; anything else refuses the plugin). Anyone who can
reach the directory can download the plugin with its manifest, so an entry that carries a link's
token (or any key beyond the server, file, certificate pin and `team=1`) is refused too, by the
app before it sends anything and by the server: name a library by its team-list link
(`figcraft://join?…&file=…&team=1`) or as `ws://host:port/?file=…`, which enables the same file,
and let the plugin pass the link it is given to `library.add`. A server older than
that can't show them, so the app doesn't publish such a plugin there either, and installing one
from it is refused ("it enables team libraries, which this server's plugin directory can't show").
`plugin.directory.unpublish` (or the operator's `figcraft-server plugins
remove`) takes a version, or the whole plugin, down; installed copies keep working.

**In the browser** Manage plugins browses a directory and installs from it as the desktop app
does, but there is no folder to keep a plugin in, so it lasts as long as the page. Scripts through
`window.figcraft` can't reach a directory (commands there don't wait for the server, and
`plugin.directory.*` says so): import plugins with `plugin.import {manifest, wasm}` there.

## The manifest: `figcraft-plugin.json`

```json
{
  "id": "org.figcraft.examples.swatch-grid",
  "name": "Swatch grid",
  "version": "1.0.0",
  "description": "Makes a grid of colour swatches from a palette of hex colours.",
  "main": "swatch_grid.wasm",
  "api": 1,
  "permissions": {
    "access": "write",
    "commands": ["view.get", "shape.rectangle", "text.create", "select.set"]
  },
  "commands": [
    {
      "id": "grid",
      "label": "Swatch grid…",
      "params": [
        { "name": "palette", "label": "Palette", "type": "text", "default": "#FF5A5F, #00A699" },
        { "name": "columns", "label": "Columns", "type": "number", "default": 3, "min": 1, "max": 24 },
        { "name": "labels", "label": "Label each swatch", "type": "boolean", "default": true }
      ]
    }
  ]
}
```

| Field | |
|---|---|
| `id` | Required. 1–128 letters, digits, `.`, `-`, `_`; a reverse domain name is a good choice. |
| `name` | Required. Shown in the Plugins menu (64 characters at most). |
| `version`, `description` | Optional text. A plugin published to a [directory](#plugin-directories) needs a `version` of one to four numbers (`1.2.0`), each version newer than the last. |
| `author` | Optional: who made it, as you type it (64 characters at most); plugin directories show it. |
| `main` | Required. The module, a `.wasm` path relative to the manifest, inside its folder. |
| `icon` | Optional: an `.svg` or `.png` file in the plugin's `assets` folder (`"icon.svg"`; `"assets/icon.svg"` reads the same), 256 KB at most, drawn in the plugin's 18 pt tile in the Actions palette (Plugins & widgets, Recents) and Manage plugins, fitted and with rounded corners. Without one, or when it can't be read or drawn, the tile shows the name's first letter. A plugin published to a directory must ship the icon it names, within 256 KB. The browser build keeps no plugin folder, so there a plugin's tile always shows the letter (on its `color`). |
| `color` | Optional: the tile's background, `#RRGGBB`. It shows behind the letter (in black or white, whichever reads better) and behind a transparent icon. |
| `api` | The plugin API version the plugin was written for: `1` (the default), `2` (panels and settings), `3` (widgets), `4` (saving files, widget fields and property menus), `5` (panels from widgets), `6` (widget lines and SVG), `7` (the time), `8` (libraries it ships), `9` (reading the web), `10` (clickable panel images), `11` (team libraries), `12` (sending data to the web), `13` (widget timers), `14` (widget field settings), `15` (code generators) or `16` (editor changes in panels). A manifest asking for a newer one than FigCraft runs is refused, so a plugin that needs panels, widgets, `saveFile`, `libraries`, `network` or `teamLibraries` fails clearly on an older FigCraft. |
| `permissions.saveFile` | API 4: `true` lets the plugin offer a file to save (an exporter's output). FigCraft asks the user where it goes with its own Save dialog (a download in the browser); the plugin never gets a path. Manage plugins lists it ("can save files"). A plugin directory's entries don't carry it (their wire format stays as it is), so installing any API 4 plugin from one says it may offer files to save. |
| `codegen` | API 15. Declares the language label and file extension for a [code generator](#code-generators-api-15). |
| `widget` | API 3: `true` when the plugin draws a widget (it's listed in Plugins ▸ Widgets). |
| `permissions.access` | `read` (the default): commands that leave the document as it is; such plugins also run from Developer Mode's Inspect tab. `write`: edits too. |
| `permissions.commands` | Optional allowlist: exact command ids or prefixes ending in `*` (`node.*`). Empty: any command the access allows. |
| `permissions.libraries` | API 8, with `write` access: up to 32 `.figcraft` file names in the plugin's `assets` folder (plain names, no folders) that it may enable with `library.add` (see [Libraries a plugin ships](#using-plugins)). |
| `permissions.network` | API 9: `{allowedDomains, methods?}`, the exact hosts (1–16) the plugin may read from over HTTPS and the methods it uses (`GET`, `HEAD`; `GET` by default; from API 12 with `write` access also `POST`, `PUT`, `PATCH`, `DELETE`, see [Sending data to the web](#using-plugins)). Importing it, or installing it from a [directory](#plugin-directories), needs the user's approval (see [Reading the web](#using-plugins)). |
| `permissions.teamLibraries` | API 11: up to 16 team libraries the plugin may enable with `library.add` (with `write` access) and check for updates with `library.check`, each a share link of the library's file on a `figcraft-server` or the server's address alone (`host:port`, `ws://…`, `wss://…`: any library there). Importing it, or installing it from a [directory](#plugin-directories), needs the user's approval (see [Team libraries](#using-plugins)). |
| `commands` | The menu commands, each `{id, label, params?}`. Without any, the plugin has one, `run`, unless it declares a widget or a code generator. |
| `params[]` | `{name, label?, type, default?, options?, min?, max?}`; `type` is `text`, `number` (clamped to `min`/`max`), `boolean`, `select` (one of `options`, a menu), `list` (one of `options`, shown as a list), `slider` (a number between `min` and `max`, both required, shown as a slider with its value beside it) or `color` (hex, `#RRGGBB` or `#RRGGBBAA`). A default that doesn't fit is dropped. |

## Reading a layer without its children

`node.get {id}` lists the layer's children one level down, each with the same `fields`, so a frame
with many long-named children can answer with more than the largest reply (16 MB). To read only the
layer itself, pass `depth: 0`: the reply has the layer's own fields and `childCount` in place of
`children`. Fetch the child ids on their own (`node.get {id, fields: ["children"]}`) only when you
go on into them. `depth` goes up to 64.

## Reading images

A plugin can't read files, but it can read the images the document holds: `image.data {image}` (the
key a paint's `image` names in `node.get`) or `image.data {ids: [id], target?, index?}` (a layer's
top image paint, or the one at `index`) returns `{image, format, width, height, bytes, data}`, where
`data` is base64 of the original file, never re-encoded. It needs only read access. An image over
about 12 MB (16 MB once encoded, the largest reply) is refused before it is read. `image.replace` with `data` puts an image
back, keeping the paint's fill mode, crop and adjustments.

## Layer identity (`guid`)

Layer ids are reused: undoing a creation rewinds the id counter, so the next layer made can take
the id of the layer that was undone away. `node.get` therefore also reports a layer's `guid` — a
generation token as 32 hex digits, requestable by name through `fields: ["guid"]` like any other
field. A layer keeps its token for its whole life (undoing its deletion brings the same token
back with it); a copy, a paste and a recreated layer get a new one. Holding (id, guid) together
tells the layer you meant apart from a later layer that reused its id.

Layers from files saved before tokens existed have none: their `node.get` output simply has no
`guid` key. Treat a missing guid as unknown identity, never as a match: two layers that both lack
one are not thereby the same layer, and matching ids alone do not establish identity either. If
you must compare by id alone when a token is missing, treat the result as unverified — and say so
in anything you report — rather than as a match. Compare tokens only when both sides have one.

The same applies across `version.restore`: a restored layer carries the token it had when the
version was saved, which is the current layer's token only if it is the same layer since. When
either side has no guid (a version saved by an older FigCraft, or a layer that predates tokens),
the identity is unknown — the ids matching is not an identity match. If you compare by id alone
in that case, treat the result as unverified: say so in anything you report, and prefer a
token-bearing read (`node.get` with `fields: ["guid"]`) on both sides before claiming two layers
are the same.

## Data in the document

A plugin can keep its own data in the document, as string keys and values, in two places:

- On a layer (pages included): `node.set {ids, props: {pluginData: {key: value}}}` (a `null` value
  removes a key); `node.get` reports `pluginData: {key: value}` (values as strings) when a layer
  has any.
- On the document itself, apart from any layer:

| Command | Params | Does |
|---|---|---|
| `document.pluginData` | `{key?}` | The plugin's own document data: `{plugin, data: {key: value}}`, or with `key` `{plugin, key, value}` (`value` null when the key isn't set). Needs only read access. |
| `document.setPluginData` | `{key, value}` | Sets `key` to `value` (a string; `null` removes the key) as one undo step, and returns `{plugin, key, value}`. Writing the value a key already has, or removing a key that isn't there, changes nothing. Needs `write` access. |

Each plugin's document data is its own: FigCraft fills in the plugin's id, and a call that names
another plugin's (`plugin`) is refused, so no plugin reads or overwrites another's. Keys and plugin
ids are 1–128 characters without control characters, a value is at most 64 KB, and one plugin
keeps at most 256 KB (keys and values) in a document, for at most 256 plugins; a call past these,
or with a value that isn't a string, is refused and changes nothing. The data is saved in the
`.figcraft` file (a file from an older FigCraft opens without any, and an older FigCraft opens the
file without it), goes back with undo, and in a live session reaches everyone in the file key by
key, so two people writing different keys both keep their write (people on an older FigCraft don't
get it). A read-only document (a view link, a version preview) refuses the writes and still
answers the reads.

Outside plugins (the command line, the control channel, MCP), both commands take the plugin's id
as `plugin`: `document.pluginData {plugin, key?}`, `document.setPluginData {plugin, key, value}`.

## What a plugin can't do

Whatever its manifest says, FigCraft refuses these calls (the plugin gets the refusal as an error
it can handle):

- read or write files: a plugin never gets a path or the disk. With `permissions.saveFile` it can
  only hand FigCraft a file (one per run, 16 MB at most, a plain file name) for the user to save
  through FigCraft's own dialog; the user can cancel it;
- files and the app: `file.*`, `app.*`, `pref.*`, `help.*`, `library.add` (except the libraries its
  `permissions.libraries` names, from its own folder, and the team libraries its
  `permissions.teamLibraries` names), `library.check` (except for those team libraries),
  `library.publishToServer` (it uploads the document), `libraries.*`,
  `image.place` with a `path` (pass the image as base64 `data` instead), `variable.export`,
  `codeConnect.export` and `component.playground` with a `path` (leave it out to get the result
  back), `codeConnect.import` with a `path` and `variable.import` with a file path instead of JSON,
  `window.*` (new windows open files), `view.theme*`;
- live sessions and online files: `collab.*`;
- the network, except `https://` requests through `http_request` to the hosts and with the methods
  its `permissions.network` names;
- other documents and the version history: `doc.*` and `version.*` (except `doc.list`, which gives a
  plugin the open files' names but not their paths, and `version.list`);
- the undo history and nesting: `edit.undo`, `edit.redo`, `edit.repeat`, `command.batch` (a run is
  already one undo step), `plugin.*` / `plugins.*` (no plugin runs another) and `widget.*`;
- writing layer data whose key starts with `figcraft.widget` (a widget's own data: no plugin can
  forge a widget or change another one's state);
- commands that open a dialog or panel (for example `object.rename` without a `name`, which would
  start renaming in the layers panel): the call is undone and refused;
- for a `read` plugin, any command that changes the document (checked before the call for commands
  that make an undo step, and after it for the rest: a change is undone and refused).

Limits per run, and again per panel callback: 1,000,000,000 fuel (about a second or two of plain
WebAssembly in a debug build, far less in a release build), 64 MB of memory, 100,000 host calls
(each also costs 10,000 fuel, including `reply_len`, `reply_read` and `set_output`), 16 MB per string either way, 1,000 log lines, and modules up to
16 MB. A panel spec is at most 1 MB with 64 controls, each image at most 256 KB; settings are at most 64 KB per plugin (keys
and JSON values), keys 1–128 characters. A widget callback gets the same limits; its description is
at most 4 MB with 256 layers nested 16 deep and 100,000 objects, lists and values in all (each
`{`, `[` and `,` outside a quoted string counts as one), its state at most 16 KB (keys 1–128 characters), and
its images 1 MB each, 2 MB together and 4096 pixels on a side. A property menu has at most 8
items (labels up to 32 characters), a colour item 1–8 colours; a field's value is at most 1,000
characters.

Copying a byte across the guest-memory boundary costs one additional fuel, reserved before the
allocation or copy. This also applies when the configured per-call overhead is zero. A reply
read is charged for the bytes actually returned, not the requested buffer size. `calls` counts
every ABI import, including calls which only query the reply length.

## ABI (version 16)

Version 2 adds panels and settings to version 1, version 3 adds widgets, version 4 adds
`save_file` and widget fields and property menus (new keys in the widget description and new
widget events), version 5 lets a widget open its plugin's panel (no new imports), and version 6 adds lines and SVG to the widget description, version 9 adds `http_request`, version 10 makes a panel's named images call the plugin back (no new imports or keys), version 11 lets `library.add` take a team library's link (no new imports), version 12 lets `http_request` send headers and a body (no new imports), version 13 adds `widget_timer` and the timer event, version 14 adds a field's `placeholder`, `maxLength` and `singleLine` to the widget description, version 15 adds a code generation callback using the same entry point, and version 16 adds editor changes to panel callbacks (no new imports). A module written for an older version runs unchanged and gets the input it always
got. A widget description with a field or a menu from a plugin whose manifest says `3` is refused, as
is one with a line or an SVG from a manifest that says less than `6`, and one with a field setting from a manifest that says less than `14`,
and a FigCraft that runs an older API refuses a manifest that asks for `4` when it's imported. Strings are UTF-8 `(ptr, len)` pairs in the plugin's linear memory; all values
are `i32`.

The module **exports** `memory` and `figcraft_run(input_len) -> status`. When `figcraft_run` starts,
the reply buffer holds the input JSON, `input_len` bytes:

```json
{"api": 1, "command": "grid", "params": {"palette": "#FF5A5F", "columns": 3, "labels": true}, "selection": [12, 15]}
```

`api` is the manifest's. When the plugin's panel calls it back, `figcraft_run` runs again in the
same instance (its memory as the last call left it) with the event and every field's value added:

```json
{"api": 2, "command": "panel", "params": {}, "selection": [], "event": {"control": "generate", "value": null}, "values": {"palette": "Ocean", "columns": 3, "labels": true}}
```

**Editor changes (API 16).** While a panel is open, the editor calls it back automatically when
the selection, current page or document changes in its window. Closing the tab that opened the
panel, or deleting the widget that opened it, ends its session. A tab that a change handler
switches to (opening a branch, say) is not a change for the panels that had caught up with the tab
it left, until you leave that tab yourself (a panel button that switches tabs counts, and so does
picking another tab of that window from the branch menu): coming back to it later is a change
again. Switching tabs in another window keeps it quiet. A panel a widget opened redraws that
widget, so its change callback may not open, create, update, merge or archive branches: those
calls are refused, and so is any other call that would switch tabs, even for a visit: going to a
component's main in a library file, or returning to an instance in another file, is refused
before it runs, and anything else that switches tabs is undone and returns an error. The
panel shows, and its controls answer, only while the widget's own file is the active tab: a branch
can hold a copy of the widget. Changes since the last delivery arrive together
in `event.changes`, an array containing any of `"selection"`, `"page"` and `"document"`. A drag
settles before delivery, and temporary previews defer delivery until editing resumes. A panel that
edits from a change handler receives the next user edit, but undo, redo and another handler finishing
the same notification cycle do not replay its edit. Callbacks that observe undo, redo or edits
received from collaborators can refresh the panel, including panels that have edited the document before.
The read-only restriction follows the affected file across tab switches and still applies when
selection or page changes join its batch. The plugin host enforces read access for these callbacks,
including branch commands. A server acknowledgement of identical content does not trigger a document
event. Read `selection` and `values` from the input as in a control callback.
For example, renaming the selected layer sends `{"changes":["document"]}` even though its selection
ID stays the same. Older manifests receive only their existing callbacks.

When its widget is inserted or clicked, `figcraft_run` runs in a fresh instance (nothing is kept
from one call to the next: a widget's state is all it remembers, so the same state and click
always give the same widget) with `widget` added: the widget's layer id, its state (an empty object
for a new widget) and what was clicked (`event` is null when it's inserted):

```json
{"api": 3, "command": "widget", "params": {}, "selection": [], "widget": {"id": 12, "state": {"count": 2}, "event": {"target": "increment"}}}
```

With API 4 the event can also be an edited field (its value is already in `state` under the
field's name) or a property menu item (`value`: null for an action, the new `true`/`false` for a
toggle, the colour picked for a colour item):

```json
{"api": 4, "command": "widget", "params": {}, "selection": [], "widget": {"id": 12, "state": {"count": 2, "label": "Votes"}, "event": {"field": "label", "value": "Votes"}}}
{"api": 4, "command": "widget", "params": {}, "selection": [], "widget": {"id": 12, "state": {"count": 2}, "event": {"menu": "color", "value": "#14AE5C"}}}
```

With API 5, a callback of a panel a widget opened has the panel's `event` and `values` and the
widget's id and state:

```json
{"api": 5, "command": "widget", "params": {}, "selection": [], "event": {"control": "set", "value": null}, "values": {"count": 42}, "widget": {"id": 12, "state": {"count": 2}}}
```

With API 13, the event of a widget's timer that came due names the timer (see
[Widget timers](#widget-timers)):

```json
{"api": 13, "command": "widget", "params": {}, "selection": [], "widget": {"id": 12, "state": {"count": 2, "auto": true}, "event": {"timer": "tick"}}}
```

With API 7, every call's input also has the time FigCraft made the call, `nowMs` (Unix
milliseconds, UTC), and the user's offset from UTC at that time, `utcOffsetMin` (minutes east:
`-180` in Brasília, `540` in Tokyo), so a plugin can show a local date. The sandbox still has no
clock: within a call the time doesn't move, and a widget that draws it is no longer the same for
the same state and click.

```json
{"api": 7, "command": "grid", "params": {}, "selection": [], "nowMs": 1795948800000, "utcOffsetMin": 540}
```

It returns `0` for success; anything else fails the run (and rolls it back), with the text passed
to `set_output` as the error message.

The module may **import** these functions from the module `figcraft` (anything else, WASI
included, is refused when the plugin is imported):

| Import | Signature | Does |
|---|---|---|
| `call` | `(cmd_ptr, cmd_len, params_ptr, params_len) -> status` | Runs a command with JSON params (empty: `{}`). `0`: done, the reply holds its result JSON. `1`: refused or failed, the reply holds the message. |
| `selection` | `() -> len` | The reply becomes the selected layer ids, a JSON array. |
| `reply_len` | `() -> len` | The reply's length in bytes. |
| `reply_read` | `(ptr, len) -> copied` | Copies up to `len` bytes of the reply to `ptr`. |
| `log` | `(ptr, len)` | A line of the run's log (returned in `logs`, and written to FigCraft's log). |
| `notify` | `(ptr, len)` | A short message for the user (a toast in the app). |
| `set_output` | `(ptr, len)` | The run's result (JSON or text), or its error message when it fails. |
| `ui_show` | `(ptr, len) -> status` | API 2. Shows the plugin's panel, or replaces the one showing (the panel spec below, as JSON); from a widget's callback, API 5. `1`: the spec is invalid, the reply says why. |
| `ui_close` | `()` | API 2. Closes the panel when the call returns. |
| `setting_get` | `(key_ptr, key_len) -> status` | API 2. `0`: the reply holds the setting's JSON. `1`: there is none. |
| `setting_set` | `(key_ptr, key_len, value_ptr, value_len) -> status` | API 2. Stores JSON under the key, for this plugin only, kept with the preferences. `1`: refused (not JSON, a bad key, over 64 KB), the reply says why. |
| `setting_delete` | `(key_ptr, key_len)` | API 2. Forgets a setting. |
| `save_file` | `(name_ptr, name_len, mime_ptr, mime_len, data_ptr, data_len) -> status` | API 4, needs `permissions.saveFile`. Offers a file to save; FigCraft asks the user where it goes once the run succeeds. `1`: refused (no permission, a bad file name, over 16 MB, a second file in one run), the reply says why. |
| `http_request` | `(ptr, len) -> status` | API 9, needs `permissions.network`. Requests a web address: `{"url", "method"?}` as JSON (`GET` by default), and from API 12 `headers?` (`{name: text}`) and `body?` (text) or `bodyBase64?`. `0`: the reply holds `{status, url, contentType, location?, body \| bodyBase64}`; `1`: refused (no permission, another host or method, not HTTPS, a header it may not set, a body on a read or over 1 MB, a ninth request in one run, a confined session) or failed (unreachable, over 4 MB), the reply says why. |
| `widget_render` | `(ptr, len) -> status` | API 3. Draws the widget being inserted or clicked, or (API 5) the widget whose panel called back (the widget description below, as JSON). `1`: the description is invalid, the reply says why. A widget call that doesn't draw keeps the widget as it was (inserting one must draw it). |
| `widget_timer` | `(ptr, len) -> status` | API 13. Asks for the widget being called back (or whose panel called back) to be called back once more later: `{"name"?, "afterMs", "whilePresenting"?}` as JSON (see [Widget timers](#widget-timers)). `1`: refused (a bad name or delay, more than 8 in one call), the reply says why. |

A pointer or length outside the plugin's memory traps, which fails the run. Host functions can only
be called while `figcraft_run` runs (not from a start function). Settings are forgotten when the
plugin is removed.

### Panel button cards

A button-only [panel](#panel-spec) can add a `view` to lay out the buttons as cards. Older hosts ignore
the view and show the buttons. Both use the same `plugin.event` and button callback.
For example, this panel puts two cards side by side when there is room.

```json
{"title": "Materials", "controls": [
  {"type": "button", "name": "oak", "label": "Oak"},
  {"type": "button", "name": "pine", "label": "Pine"}
], "view": {"type": "frame", "layout": "horizontal", "gap": 8, "children": [
  {"type": "frame", "target": "oak", "width": 120, "children": [
    {"type": "text", "text": "Dark grain", "color": "secondary"}]},
  {"type": "frame", "target": "pine", "width": 120, "children": [
    {"type": "text", "text": "Pale grain", "bold": true}]}
]}}
```

The root frame holds one card per button. Each card's `target` names a different button.
The button label heads the card and names it for screen readers. Click anywhere on the
card, or use Tab and Enter or Space. The whole tree can have up to 256 layers, including at most 64 images.

- The root stacks cards vertically by default. With `horizontal`, equal columns fill the
  available width and wrap according to the largest preferred card `width` (80–320,
  default 120). A single column can shrink further. Both kinds of frame accept `gap` (0–24).
- Cards stack their contents vertically. They accept `padding` and `radius` (0–16) and
  the theme's `field` (default) or `panel` as `fill`.
- Text accepts `text` (1–1,000 characters), `bold` and a theme `color` of `text` or
  `secondary`. Images take the same `data` as panel pictures and require a descriptive
  `name` (up to 80 characters) as alternate text. Optional `width` and `height` (1–320)
  limit the preview without stretching it. Other widget properties are unsupported.

### Panel spec

```json
{"title": "Swatch grid", "placement": "floating", "controls": [
  {"type": "list", "name": "palette", "label": "Palette", "options": ["Sunset", "Ocean"], "value": "Ocean"},
  {"type": "note", "label": "#0A2463, #1E5AA8, #3E92CC"},
  {"type": "number", "name": "columns", "label": "Columns", "min": 1, "max": 24, "value": 3},
  {"type": "boolean", "name": "labels", "label": "Label each swatch", "value": true},
  {"type": "color", "name": "accent", "label": "Accent", "value": "#FF5A5F"},
  {"type": "button", "name": "generate", "label": "Generate"},
  {"type": "button", "name": "close", "label": "Close"}
]}
```

`title` defaults to the plugin's name. `placement` is `floating` (the default, a window over the
canvas) or `sidebar` (docked in the left sidebar's Plugins tab). Controls are the manifest's parameter types (`text`,
`number`, `boolean`, `select`, `list`, `slider`, `color`) plus `button`, `note` (text in `label`, up to
1,000 characters, no `name` needed) and `image` (`data`: a PNG, JPEG, WebP, GIF, BMP or TIFF file as
base64, at most 256 KB and 4,096 pixels on a side; `label` is what screen readers say, and what
shows if the picture can't be; no `name` needed), in order, each `name` unique. A field shows its `value`; a
field without one keeps what the user entered before the panel was updated, so a plugin can update
a note without resetting the other fields. Buttons next to each other share a row; the first button
is the primary one. FigCraft checks the whole spec (sizes, kinds, options, bounds) and drops values
that don't fit their field.

With API 10 an image that has a `name` is pressed like a button: a click on it (on its label when
the picture can't be shown), or Enter or Space while it has the keyboard (Tab reaches it), calls
the plugin back with `{"control": name, "value": null}` as the event, and `plugin.event` presses it
the same way. Screen readers call it a button, named by its `label` (by its `name` without one).
An image without a name, or in a plugin written for an older API, only shows.

```json
{"type": "image", "name": "pick-sunset", "label": "Sunset palette", "data": "iVBORw0KGgo…"}
```

### Widget description

```json
{"state": {"count": 2}, "root": {"type": "frame", "layout": "horizontal", "gap": 12, "padding": 12, "radius": 12, "fill": "#FFFFFF", "stroke": "#D9D9D9", "children": [
  {"type": "frame", "target": "decrement", "layout": "horizontal", "justify": "center", "width": 32, "height": 32, "radius": 8, "fill": "#F0F0F0",
   "children": [{"type": "text", "text": "−", "size": 16, "bold": true}]},
  {"type": "text", "name": "Count", "text": "2", "size": 24, "bold": true, "color": "#1E1E1E"},
  {"type": "image", "data": "iVBORw0KGgo…", "width": 24, "height": 24}
]}}
```

`state` is the widget's new state, a JSON object (left out: it keeps the one it has). `root` is the
widget itself, a frame; FigCraft replaces everything inside it with the layers described and keeps
the widget where it is (and its size, unless the description gives one). Every layer has a `type`
(`frame`, `text`, `rectangle`, `ellipse`, `image`, and with API 6 `line` and `svg`) and may have a `name`, a `target` (clicking it
calls the plugin back with that name: letters, digits, `.`, `-`, `_`), `x` and `y` (in its frame,
ignored in auto layout), `width` and `height`, `fill` and `stroke` (hex colours), `strokeWeight`,
`radius` (frames, rectangles, images) and `opacity`. A frame may have `layout` (`horizontal` or
`vertical`), `gap`, `padding`, `justify` and `align` (`min`, `center`, `max`: along and across the
layout) and `children`;
with auto layout it hugs its contents on an axis without a size. A text has `text`, `size`,
`color` and `bold` (with a `width` it wraps), and with API 4 may have a `field` (a name like a
target's): the text is then an editable field showing its current value. With API 14 a field may
also have a `placeholder` (text shown, dimmer, while the field is empty: give `text` as `""`), a
`maxLength` (1 to 1,000 characters) and `singleLine` (`true`: no line breaks); its `text` must fit
them, layers showing the same field must give the same `maxLength` and `singleLine`, and anything
other than a field takes none of them. An image has `data`, the image's bytes (PNG, JPEG…)
as base64, usually carried in the module itself; without a size it takes the image's.
With API 6, a line is `width` long (100 without one), with `stroke` (black without one) and
`strokeWeight` (1); it has no height, so a click needs a clickable frame around it. An SVG has `src`,
the picture as SVG text (at most 1 MB, counted with the images), which comes in as layers of a frame
of the picture's size and takes neither `fill` nor `stroke`. A `width` or `height` scales it to fit,
keeping its proportions, and its layers count towards the widget's 256. Both may have `rotation`,
degrees from -180 to 180 around the top-left corner, positive counter-clockwise. A line's `hover`
takes no `fill` and an SVG's only `opacity`.
Any layer, the widget itself too, may have a `hover`: how it looks while the pointer is over
it on the canvas, with `fill` (a text: `color`), `stroke` and `opacity` replacing its own,
for example `"hover": {"fill": "#E0E0E0"}` on a button. It is shown as a live preview, never
saved or sent to a live session, and needs no new API (a FigCraft that doesn't know it draws the
layer as it is).
FigCraft checks the whole description (kinds, sizes, numbers, colours, lengths, counts, depth,
image sizes) and refuses it if anything is off.

With API 4, `menu` beside `root` is the widget's property menu (left out: none), for example:

```json
"menu": [{"item": "reset", "label": "Reset"},
         {"item": "big", "label": "Steps of 10", "type": "toggle", "checked": true},
         {"item": "color", "label": "Colour", "type": "color", "options": ["#1E1E1E", "#0D99FF"], "value": "#0D99FF"}]
```

Each item has an `item` name (like a target's, each once), a `label` (default: the name) and a
`type`: `action` (the default), `toggle` (with `checked`) or `color` (with `options`, 1–8 hex
colours, and optionally `value`, one of them: the current one). Every redraw replaces the menu.

### Widget timers

With API 13, any callback of a widget (inserting it, a click, an edit, a menu item, a timer, or a
callback of a panel it opened) can call `widget_timer` with

```json
{"name": "tick", "afterMs": 1000, "whilePresenting": false}
```

to be called back once, `afterMs` milliseconds from now, with `"event": {"timer": "tick"}`. That
call back works like a click: it runs in a fresh sandbox with the same fuel and memory limits, may
redraw the widget and ask for the next timer, and is one undo step when it edits (rolled back with
its timers when it fails; in the app its error shows as a message). For a timer that repeats, ask
again from each call back.

- `name` (default `timer`) is like a target's; asking again for a name the widget has pending
  replaces that timer, so a widget can restart a countdown.
- `afterMs` is 100 ms (the shortest interval) to a day.
- A widget has at most 8 timers pending; a callback that would leave more fails and is rolled
  back.
- Timers last for the session only: they end when the widget is deleted (undoing the delete doesn't
  bring them back), when its file closes, and when the plugin is removed or replaced. A saved
  file, a copy and a live session don't carry them.
- A timer that comes due while its file is read-only (a live session you only view, an earlier
  version shown, Dev Mode) or in the middle of an edit waits until it no longer is. While a
  prototype plays (presented, or in the preview pane over the canvas or in its own window), only
  timers with `"whilePresenting": true` fire; the others wait for it to end.
- A widget clicked in a playing prototype changes the prototype's own copy of the file, not the
  file. The timers its callback asks for belong to that copy too: those with
  `"whilePresenting": true` fire on the copy while it plays, and the others are dropped. All of
  them end with the presentation.
- When a command that failed is rolled back (a `command.batch` whose step fails, say), the
  timers go back to how they were before it: the ones it fired or cancelled are pending again,
  and the ones it asked for are gone. An undo, though, never brings back a cancelled timer.
- A widget callback that asks for a timer when its manifest says less than `13` fails. A timer
  asked for outside a widget's callback (a command, a panel no widget opened) is ignored, with a
  line in the run's log.

`widget.fireTimers` fires them without waiting, for scripts and tests.

## Writing a plugin in Rust

`plugins/` in the repository is a workspace of its own: `plugins/sdk` (the crate
`figcraft-plugin-sdk`, `no_std` with `alloc`) wraps the ABI with serde_json, and
`plugins/examples` has nine plugins:

- **Tidy names** (`tidy-names`): cleans up the selected layers' names (extra spaces, the "copy" left
  by duplicating) and optionally their letter case, inside the selection too. Two commands: one
  with a form (case, include layers inside), and a quick one without.
- **Swatch grid** (`swatch-grid`, API 2): a grid of colour swatches, centred in the view, named after
  their colours and optionally labelled. **Palettes…** opens a panel with a list of built-in
  palettes (picking one shows its colours), columns, labels and their colour, and a Generate
  button; the palette
  picked last is remembered as a setting for next time. **From hex colours…** takes a palette of
  hex colours in the parameters form.
- **Selection name** (`selection-name`, API 16) opens a read-only panel showing the selected layer's
  name. Selecting another layer or renaming the selected layer updates the panel.
- **Counter** (`counter`, API 14): a widget, a count between − and + buttons under a label; each
  click changes the count kept in the widget's state, a double-click on the label edits it (one
  line of at most 40 characters, "Add a label" while it's empty), and its
  menu resets the count, counts in tens or colours it; its **Set count…** opens a panel whose Set
  button redraws the widget with the count entered, and **Count by itself** adds a step every
  second with a timer while it's on. It only reads the document.
- **Export names** (`export-names`, API 15) offers **Rust** in Developer Mode and saves the names of the selected layers (optionally the
  layers inside them too) as `layer-names.txt`. It reads the document and offers the file with
  `save_file`; FigCraft asks where it goes.
- **Dial slices** (`dial-slices`, API 4): writes a slice manifest (`MANIFEST.json`) for the selected
  watch-dial frame(s) — or every `S*_ACTIVE`/`S*_AOD` frame on the page when nothing is selected —
  listing each layer's intended slice file, its Theme Studio role by naming prefix, frame-relative
  bounds, centre offset and a pivot candidate for hands. Read-only: it exports no PNGs and renames
  nothing; the manifest is the handoff document the slice PNGs are exported by hand from. See
  [Watch faces](watchfaces.md) for the full dial flow (starter, naming, checks, AOD twin).
- **Tick ring** (`tick-ring`, API 2): makes a radial tick ring around the selected frame (or
  centred on the selected layer): 60 minute ticks (`mtick_0..59`, majors every fifth) and 12 hour
  batons (`idx_1..12`, the 12 o'clock baton as an offset pair), created rotated in place in one
  undo step, with radii and sizes in the parameters form.
- **Watchface layer names** (`theme-names`, API 2): checks the selected layers' names (or the
  whole page's) against our team's naming convention for a Theme Studio handoff — the
  `bg_`/`time_`/`date_`/`comp_`/`hand_`/`aod_`/`label_` prefixes. Check logs the findings and
  remembers the checked scope with each layer's name for this panel/session only; the panel's
  Fix button (there is no standalone Fix command) applies to the last Check in this
  panel/session and renames only the suggested layers in that scope still carrying that name,
  in one undo step. Where a layer's guid token was recorded at the Check, Fix renames it only
  if today's token is the same one — a missing or different token counts as changed, so a
  recreated layer reusing the id cannot rename. A layer recorded *without* a token on a
  token-capable engine (a layer from a file saved before tokens existed) is skipped and
  reported separately as tokenless — nothing about it changed, but its identity was never
  established, so Fix cannot verify it; rename those manually (Check and Fix say how many).
  Only on an engine without the `guid` field at all is the token gate off, with the
  name/type/geometry/membership checks deciding exactly as before. If the file is refreshed
  from another path after the Check (the document name and the checked roots both changed),
  the remembered scope is invalidated and Fix asks for a fresh Check. The `guid` field is a
  string hex value; a reply of any other type is
  treated as no token, which fails closed (a recorded token then counts as changed). The
  legacy retry is tied to the engine's exact `unknown field \`guid\`` error format: if that
  format ever changes, the plugin does not silently degrade — Check fails and Fix counts the
  affected layers unreadable, so nothing is wrongly renamed. At most 200 findings are logged and returned in
  detail (the rest are counted as omitted, in the log and the result); Fix can still rename
  omitted ones — narrow the scope and Check again to see the rest. A single finding whose own details exceed the
  256 KiB byte budget stays omitted even then — narrowing the scope cannot display it, only
  the counts still show it.
- **Watchface check** (`watchface-check`, API 4): read-only dial audit for the selected frame(s) — or
  every `S*_ACTIVE`/`S*_AOD` frame on the page: 466×466 size, AOD twin presence, layers reaching past the r219
  bezel-safe radius (fail) or r205 content boundary (warn) from the dial centre, and `hand_*`/`idx_*`
  presence. See [Watch faces](watchfaces.md) for the full dial flow (starter, naming, checks, AOD twin).
- **Dial power** (`dial-power`, API 4): read-only power estimate for the selected dial frame —
  nonblack share, RRMS bright share, linear APL and worst 200×200 density, sampled over the dial
  circle from solid fills (no PNG export; gradients/images report as an unknown share). An
  in-canvas ranking signal for active vs AOD variants; confirm near-gate numbers through the
  export pipeline.
- **AOD twin** (`aod-twin`, API 4): duplicates the selected active dial frame next to it,
  deletes the copies of every layer not named `time_*` or `date_*`, and renames the copy
  `S*_ACTIVE` -> `S*_AOD` (appending `_AOD` otherwise), as one undo step. Kept layers are
  unchanged copies; greying them down is the designer's next step.

`cargo xtask plugins` (part of `cargo xtask wasm` and `cargo xtask ci`; it needs the
`wasm32-unknown-unknown` target: `rustup target add wasm32-unknown-unknown`) checks, tests and
builds them, and leaves each example's manifest and module side by side in
`target/plugins/dist/<example>/`, ready to import. With `CARGO_TARGET_DIR` set, that location is
`$CARGO_TARGET_DIR/plugins/dist/<example>/`. Plugin compilation and host tests use the caller's
same Cargo target directory; wasm modules are built under its `wasm32-unknown-unknown/release/`
directory. The plugin workspace keeps its own lockfile and release profile.

### Code generators (API 15)

Add `"codegen": {"language": "Rust", "extension": "rs"}` to the manifest. The language
is the menu label. Give the extension without a dot. A generator can also declare menu commands.
Import the Export names example, select a layer, and choose **Rust** in the Inspect tab's
Code menu. The snippet declares a string constant containing the layer name. Select another
layer to see the value change.

The host calls the usual entry point with `command: "codegen"`, one id in `selection`, and a
shallow layer object in `params.layer`. A layer with children includes `childCount`. The callback
omits the `children` array and its child records. Return the snippet as a JSON string (in the Rust SDK,
`Ok(json!(text))`). Each callback starts with fresh memory and an instruction budget. The
generator can read its input and return text. Engine commands, settings, files and network
requests are unavailable during generation. The panel shows a generation error if the call fails. Long snippets end with an ellipsis in the preview. Copy and `inspect.code` return the full snippet.

For automation, `inspect.code {"listLanguages": true}` returns language ids and labels, including
each generator's extension. Pass its id as `language`, for example
`{"language": "plugin:org.figcraft.examples.export-names"}`. A unique language label also works unless it names a built-in language or begins with `plugin:`. For either case, use the generator’s listed ID. Supply `id` to inspect a specific layer.

### Writing your own plugin

```toml
# Cargo.toml
[package]
name = "my-plugin"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
figcraft-plugin-sdk = { path = "../figcraft/plugins/sdk" }

[profile.release]
opt-level = "z"
lto = true
panic = "abort"
strip = true
```

```rust
// src/lib.rs
use figcraft_plugin_sdk::{Input, Result, Value, call, entry, json, notify};

fn run(input: Input) -> Result<Value> {
    if input.selection.is_empty() {
        return Err("Select some layers first".into());
    }
    for id in &input.selection {
        let layer = call("node.get", &json!({"id": id}))?;
        let name = layer["name"].as_str().unwrap_or_default().to_uppercase();
        call("object.rename", &json!({"ids": [id], "name": name}))?;
    }
    notify(&format!("Renamed {} layers", input.selection.len()));
    Ok(json!({"renamed": input.selection.len()}))
}

entry!(run);
```

Build it with `cargo build --release --target wasm32-unknown-unknown`, put
`target/wasm32-unknown-unknown/release/my_plugin.wasm` next to a `figcraft-plugin.json` whose `main`
names it, and import the manifest. The SDK gives `call`, `selection`, `log`, `notify` and the
`Input` (`command`, `params` with `str`/`f64`/`bool` helpers, `selection`, and `event` when the
panel calls back, with field `values` and either the `control` and its `value` or the API 16 `changes` list); returning `Err` fails the run and
rolls it back. With `"api": 2` in the manifest: `show_ui(&json!({...}))` and `close_ui()` for the
panel, `setting(key)`, `set_setting(key, &value)` and `delete_setting(key)` for settings. With
`"api": 3` and `"widget": true`: `input.widget` (`id`, `state`, `target`) when the widget is
inserted or clicked, and `render_widget(&json!({"state": ..., "root": ...}))` to draw it. With
`"api": 4`, `input.widget` also has `field` or `menu` and the `value` that came with it, and the
description may have fields and a `menu`; with `"permissions": {"saveFile": true}` too,
`save_file(name, mime, &bytes)` offers a file; FigCraft asks the user where it goes and the plugin
never learns a path. With `"api": 7`, `input.now_ms` and `input.utc_offset_min`. With `"api": 8`
and `"permissions": {"libraries": [...]}`, `call("library.add", &json!({"path": "icons.figcraft"}))`
enables a library from its `assets` folder. With `"api": 9` and `"permissions": {"network": {...}}`,
`http_request("GET", "https://catalogue.example.org/icons.json")` reads it. With `"api": 11` and
`"permissions": {"teamLibraries": [...]}`, `call("library.add", &json!({"path": link}))` enables a
team library by a share link the manifest names, and `call("library.check", &json!({}))` has those
checked for updates. With `"api": 13`, a widget's callback can call
`widget_timer("tick", 1000.0, false)`, and the call back comes with `input.widget.timer` set.
`TextField` describes a field (`TextField::new("label", &value).to_value()`), and with `"api": 14`
its settings: `.placeholder("Add a label")`, `.max_length(40)`, `.single_line()`. Outside
WebAssembly every host call fails, so the plugin's own logic can be unit-tested with `cargo test`.

Any language that compiles to WebAssembly works the same way: export `memory` and `figcraft_run`,
import what you need from `figcraft`.

## Not yet

- Distribution: directories live on your own `figcraft-server`; there is no public catalogue,
  no publisher accounts or signatures (the server's key is the publisher), no ratings, reviews or
  install counts, and an update is offered in Manage plugins, never installed without you. The browser build
  keeps what it installs only as long as the page.
- Plugins written for other apps (JavaScript plugins) don't run.
- Widgets: clicks, field edits, menu items and one-shot timers are their only events, a field
  is plain text (no formatting), and their layers are frames, text, rectangles, ellipses and images only (no
  vectors, components or variables).
- Panels: no free layout inside a panel.
- Libraries: a plugin enables library files it ships and the team libraries its manifest names, and
  has those team libraries checked for updates; it can't publish a library
  (`library.publishToServer` stays closed) or check team libraries its manifest doesn't name.
- The web: one request at a time while the app waits, with no streaming either way; a plugin
  can't set credentials headers such as `Authorization` or `Cookie`; and a plugin that sends data
  (API 12) can't be listed in or installed from a plugin directory.
