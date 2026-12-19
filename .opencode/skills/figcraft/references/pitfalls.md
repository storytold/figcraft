# Pitfalls: calls that succeed but surprise

Each entry says what happens, why (the code that does it, so it can be checked again after an
update), and what to do instead. Paths are relative to the FigCraft repository.

## `opacity` above 1 is a percentage

`node.set` reads `opacity` with `fraction_of` (`crates/engine/src/automation/params.rs`): a number
above 1, or a string ending in `%`, is divided by 100, and the result is clamped to 0–1
(`crates/engine/src/cmd/props.rs`).

| You pass | Layer opacity |
|---|---|
| `0.5` | 50 % |
| `"50%"` | 50 % |
| `50` | 50 % |
| `2` | **2 %** |
| `-1` | 0 % |

Pass a value from 0 to 1, and read it back with `get_node`.

## `save_file` keeps the native format whatever the extension

`file.save` (`crates/engine/src/cmd/file/save.rs`) writes a native `.figcraft` archive to the path
it is given. The only exception is a `.fig` path, which writes an experimental `.fig` export copy
and keeps the document's own path. So `save_file {path: "out/card.png"}` succeeds and leaves a zip
archive named `card.png`.

- End native saves in `.figcraft`.
- `file.saveAs {path}` adds `.figcraft` only when the path has no extension at all.
- For images, PDF or SVG use `export`.

## `export`: an explicit `format` beats the path

`file.export` (`crates/engine/src/cmd/file/export.rs`) uses `format` when given and only falls back
to the path's extension when it is not. `export {format: "png", path: "out/a.jpg"}` writes PNG
bytes to `a.jpg`.

- Give a matching extension, or leave `format` out and let the path decide.
- Check the result: the reply carries the `format` actually written.

## `export` with no `ids` uses the selection

Without `ids` the export covers the selection, and the page's top-level layers only when nothing
is selected. A one-layer image where you wanted the page usually means something is still
selected: `select {ids: []}` first.

PDF: exporting frames gives one page per frame; anything else goes on one page together.

## Wrong names are refused (this one is loud)

Not a silent case, but worth knowing so an error is fixed instead of retried: a tool argument
(`unknown argument …`, `crates/mcp/src/tools.rs`), a command parameter (`unknown parameter …`) or a
layer property (`unknown properties: …`) that doesn't exist fails the call, and the message lists
the names that do. Nothing is changed. `figcraft-cli run` scripts refuse unknown step keys and
parameters the same way.

Common mix-ups: `inspect.code` takes `language` (`css` by default, `html`, `react`, `swiftui`,
`compose`, `flutter`, …), not `format`; layer properties go inside `props` in `create_node`, not
beside it.

## Auto layout sizing changes other layers

Setting a child to `fill` along a parent that hugs on that axis turns the parent `fixed` there, and
setting a parent to `hug` turns its filling children `fixed`. `node.set` lists every layer it changed
this way in `warnings`. Read the warnings, and set sizing parent first.

In one `set_properties` call `layout` applies before the keys that tune it, so
`{"layout": {"mode": "vertical"}, "gap": 8}` keeps the gap. Auto layout keys next to a `layout` of
`null` or `"none"` are refused.

## Other behaviour worth knowing

- **SVG export outlines text** unless `svgOutlineText: false`.
- **`file.close` never asks**: with unsaved changes it fails unless `force: true`.
- **`file.new` and `file.newFromTemplate` open a new document** and leave the current one open.
- **Sections** go only on a page or in a section; moves elsewhere are refused or land on the page.
- **`.fig`, FigJam `.jam` and `.sketch` import, and `.fig` export, are best effort.** Check with
  `figcraft-cli info`, which lists what wasn't imported as `note:` lines.
- **`list_commands` filters by case-insensitive substring** of the id, label, menu and parameter
  docs (with `brief: true`, the id, label and menu only). If one spelling finds nothing, try a word from the menu label (`"auto layout"`) or the id
  prefix (`"layout."`).
