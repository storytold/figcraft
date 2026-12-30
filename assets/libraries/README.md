# Built-in libraries

Libraries that ship inside FigCraft (`crates/engine/src/assets/library_builtin.rs`). Every file
lists them in the Assets panel, under **Built-in libraries**, and in `library.list` (with
`builtin: true`), without adding them; placing a component, applying a style or using a variable
from one enables it in the file. They are read from the app, never from a file, so nobody edits
them in place: their copies in a file are read-only like any library's, and an instance is
detached to change it.

## UI kit (`builtin:ui-kit`)

- `ui-kit.json`: the source, a script of FigCraft commands. It makes colour variables (light and
  dark modes) and size variables, buttons, inputs, checkboxes, toggles, cards and navigation bars
  as component sets with variants bound to those variables, text and colour styles, and publishes
  the file as a library.
- `ui-kit.figcraft`: what running it gives, embedded in the app.

Make it again after changing the script, from the repository root:

```sh
cargo run -p figcraft-cli -- run assets/libraries/ui-kit.json --out assets/libraries/ui-kit.figcraft
```

The library keeps the id `figcraft-ui-kit` whatever the file's own id is, and its components are
known by their layer ids: keep the existing steps in their order and add new ones after them
(before the closing `library.publish`), so files that used an earlier kit still find its
components. Made again from the script, the kit is version 1 again, so files that already copied
a changed component are not offered the change as an update.
