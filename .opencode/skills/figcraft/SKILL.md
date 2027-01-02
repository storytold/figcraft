---
name: figcraft
description: Drive FigCraft, the open-source Rust interface-design and prototyping app, through its MCP server (`figcraft-cli mcp`), the `figcraft-cli` command line or its command engine. Use when creating or editing frames, auto layout, components and variants, styles and variables, prototypes or Dev Mode code in FigCraft; when importing or exporting .figcraft, .json, .fig, SVG, PNG, JPG, WebP or PDF; or when asked to design a screen, landing page, dashboard or design system in FigCraft.
---

# FigCraft: how an agent should drive it

FigCraft is a native design app: documents with pages, frames, auto layout, components and
variants, vector networks, styles and variables, prototypes and Dev Mode. Every menu item, tool
and gesture is a **command with an id**. The UI, `figcraft-cli`, the JSON control channel and the
MCP server all run the same commands, so anything a person can click you can do too. Native files
are `.figcraft` archives.

This skill ships with FigCraft and describes the version it sits beside. Command ids, parameters
and tool names can change between releases: query them (below) instead of trusting a remembered
detail. `scripts/probe.sh` reports what the installed build offers.

## Connect

| Mode | Start | Use it for |
|---|---|---|
| Headless | `figcraft-cli mcp --headless --automation-read-root DIR --automation-write-root DIR` | No window. Building, rendering, exporting, checking files. |
| The open app | `figcraft-cli mcp` with the ArtCraft Launcher's AI agents switch naming FigCraft | Edits show live in the user's window. |
| Attached (deprecated) | `figcraft --control PORT`, then `figcraft-cli mcp --attach PORT` | Older setups that drive a window started by hand. |

Headless MCP **refuses to start without both automation roots**, and every file a call reads or
writes must lie inside them (reads: a read or write root; writes: a write root). A path outside is
an ordinary tool error naming the allowed folders: correct the path, don't retry it. The
`agent_folders` tool says which folders this session may use. **Pass absolute paths**: a relative
path is resolved against the working directory of the process running the command (the server's,
or the app's when attached), not against a root, so a bare `"out.png"` is usually refused. Client setup, OpenCode included, is
in `references/connecting.md`.

## Mental model

- A **document** has **pages**; pages hold layers. A new document's first page is id `1`, so its
  first layer is usually `2`. Use the ids the calls return; never guess them.
- **Coordinates are page units** (1 unit = 1 px at 100% zoom), x right, **y down**.
- `x`/`y` in `create_node` / `set_properties` are **relative to the parent frame** (the page when
  there is none). **Groups and boolean groups have no coordinate space of their own**: a layer in a
  group is placed in the frame the group sits in. `get_node` and `inspect_document` report `x`/`y`
  the same way, plus `absoluteBounds` in page coordinates.
- **Auto layout owns its children's positions.** In an auto layout frame set `layout`, `gap`,
  `padding`, `mainAlign`, `crossAlign`, `sizingH` / `sizingV` (`fixed` | `hug` | `fill`) and the
  min/max sizes, not `x`/`y`. `absolute: true` takes one child out of the flow. Grids use
  `layout: "grid"` with `gridColumns`, `columnTracks`, and `gridColumn` / `gridRow` on children.
- **Repeated UI is a component.** Make it once (`component.create`), place copies with
  `instance.create`, and express states as variants (`Property=value` names, then
  `component.combineVariants`). Don't duplicate layers to get copies.
- A command is `{"command": id, "params": {…}}`. Most act on `ids` when given, else on the
  selection; new layers become the selection.
- Every edit is **one undo step**, and a failing command leaves the document unchanged. `batch`
  is all-or-nothing by default, and is one undo step however many commands it holds.

## Tools you will use most

| Tool | Purpose |
|---|---|
| `list_commands {filter?, brief?}` | Find command ids and their parameter docs. |
| `run_command {command, params}` | Run any command (`layout.add`, `component.create`, `inspect.code`, …). |
| `batch {commands, label?, onError?}` | Many commands, one undo step; `"as"` + `{"$ref": name}` or `{"$step": n}` reuse an earlier step's id. |
| `create_node {type, x?, y?, width?, height?, parent?, name?, text?, props?}` | Frame, rectangle, ellipse, text, component, section, … |
| `set_properties {ids, props}` | Change layers (`node.set`). |
| `get_node {id, depth?}` / `inspect_document {depth?, outline?}` | Read layers back. |
| `design_context {ids?}` | Everything needed to build a design in code, in one read. |
| `export {ids?, format, scale?, path?}` / `screenshot {ids?}` | Look at the pixels. |
| `open_file {path}` / `save_file {path?}` | Open and save. |
| `undo` / `redo` | Step through history. |

The full tool list, resources (`figcraft://document`, `figcraft://command/{id}`, …) and prompts
(`mobile_screen`, `landing_page`, `design_system`, `design_review`, `prototype_flow`, …) are in the
server's `tools/list`, `resources/list` and `prompts/list`, and in `docs/mcp.md`.

## Default workflow

1. **Probe.** `inspect_document {outline: true}` for the current state; `agent_folders` for where
   files may go; `list_commands {filter: "…", brief: true}` before guessing a command id.
2. **Look up parameters** with `figcraft://command/{id}` or `list_commands {filter: id}` instead
   of guessing them: a wrong name is refused, and the docs also say what a value means.
3. **Start from a template** for a whole screen or site:
   `run_command {command: "file.newFromTemplate", params: {template: "dashboard"}}`
   (`template.list` names them). It opens a new document and leaves open ones alone.
4. **Build with `batch`** and step references: one undo step, all or nothing.
5. **Read back** what matters (`get_node`) before styling further. Check numbers, not the success
   reply.
6. **Check pixels**: `screenshot {ids: [id]}`, or `export` to a PNG and look at it.
7. **Save** with an absolute `.figcraft` path inside the write root, and confirm it with
   `figcraft-cli info <file>`.
8. Only then touch the user's own files, and never overwrite one without being asked.

`references/recipes.md` has worked sequences: a card with auto layout, a component with variants
and instances, a template export, and the same work as a `figcraft-cli run` script.

## Pitfalls: things that succeed but don't do what you meant

Details and the code behind each are in `references/pitfalls.md`.

- **`opacity` above 1 is read as a percentage**: `50` is 50 %, and `2` is **2 %**, not 200 %.
  Values are then clamped to 0–1, so `-1` becomes 0. Pass 0–1, or a string such as `"50%"`.
- **`save_file` writes a native FigCraft file whatever the extension** (only a `.fig` path is
  handled differently: it writes an experimental `.fig` export copy). `save_file {path:
  "x.png"}` gives a `.figcraft` archive named `x.png`. End native saves in `.figcraft`; use
  `export` for images.
- **`export` writes the `format` you ask for, not the one the path suggests.** `format: "png"`
  with `path: "x.jpg"` writes PNG bytes to `x.jpg`. Give a matching extension, or leave `format`
  out and the path's extension decides.
- **`export` with no `ids` exports the selection**, and the page only when nothing is selected.
  `select {ids: []}` first to export a whole page.
- **A wrong name is an error, not a no-op**: tool arguments, command parameters and layer
  properties you misspell are refused with a list of the ones that exist. Read that list and fix
  the call (for example `inspect.code` takes `language`, not `format`) rather than retrying it.
- **Auto layout sizing changes the parent too**: making a child `fill` along a hugging parent's
  flow turns the parent `fixed` on that axis. `node.set` lists these in `warnings`; read them.
- **SVG export outlines text** unless you pass `svgOutlineText: false`.
- **`file.close` refuses unsaved changes** unless `force: true`; it never asks.
- **Sections** go only on a page or inside another section, never inside a frame.
- **`.fig` import and export are best effort**: check what came back with `figcraft-cli info`.

## Attached mode and a hidden window

The app keeps answering while its window is minimised or covered: edits, inspection, pointer and
key input all still work. Only a capture of the window itself (`screenshot {window: true}`) and
injected input that needs a drawn frame wait for the window to be shown. Under Wayland the app
can't tell it is minimised, so each request then takes about half a second.

A request the app doesn't answer within 60 s comes back as a timeout that says whether it was
dropped (never applied) or is still running (it will take effect). Attached calls are **never
replayed** after a lost reply. To recover:

1. Don't resend the edit. Read the document (`inspect_document`, `get_node`) to see whether it was
   applied.
2. If you need the window itself, ask the user to bring FigCraft to the front, or use `screenshot`
   without `window`, which renders the document and needs no window.
3. For a long batch, start the server with `--timeout SECONDS` (up to 600) instead of splitting
   blindly.
4. The next call reconnects by itself. If it can't connect, the error says the request was not
   sent. Restart only a FigCraft you started yourself.

## Verify your work

- Numbers: `get_node`, `inspect_document` (`absoluteBounds` for page positions).
- Pixels: `screenshot`, or `export` and open the file.
- Saved files: `figcraft-cli info <file> --json`; `figcraft-cli diff a.figcraft b.figcraft`.
- The installed build: `bash scripts/probe.sh`; an end-to-end check: `bash scripts/smoke-test.sh`.

## Reference files

- `references/connecting.md`: modes, automation roots, client configuration (OpenCode included).
- `references/recipes.md`: step-by-step task recipes.
- `references/pitfalls.md`: the silent reinterpretations above, with the code that causes them.
- `references/commands.md`: the generated command catalog (every id, label, shortcut and
  parameter docs by namespace), with the version and MCP tool count it was taken from. Search it
  for an id; the running build's `figcraft://command/{id}` wins where they differ.
- `scripts/probe.sh`: version, MCP tool count, command count and namespaces of the installed build.
- `scripts/dump-commands.sh`: regenerates `references/commands.md` from the installed build.
- `scripts/smoke-test.sh`: a confined headless build, save, read-back and export.

## Maintenance

The catalog is a snapshot, refreshed at each release (`docs/releasing.md`):

```sh
FIGCRAFT_CLI=target/release/figcraft-cli sh .opencode/skills/figcraft/scripts/dump-commands.sh
git diff .opencode/skills/figcraft/references/commands.md   # what was added, removed or changed
```

If `probe.sh` reports a different version than the catalog's header, trust the running build:
query `list_commands` and `figcraft://command/{id}`.
