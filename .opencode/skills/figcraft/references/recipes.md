# Recipes

Each recipe shows MCP tool calls as `tool {arguments}`. Ids in the examples are the ones a fresh
document hands out; in real work use the ids each call returns.

File paths are absolute paths inside the write root of the configuration in `connecting.md`
(`/work/project/out`); put your own write root there. Give tools **absolute paths**: a relative
path is resolved against the working directory of the process that runs the command (the MCP
server's, or the app's when attached), not against the write root, so a bare `"landing.png"`
usually lands outside the write root and is refused. `agent_folders` returns the folders to build
paths from.

More worked examples: `docs/mcp.md` › *Examples*, and the end-to-end tests in
`crates/mcp/tests/it/agent_tasks.rs`.

## A card with auto layout

```jsonc
// 1. The card: a vertical auto layout frame that hugs its content's height.
create_node {"type": "frame", "name": "Card", "x": 100, "y": 100, "width": 320,
  "props": {"fill": "#FFFFFF", "cornerRadius": 16, "layout": "vertical",
            "padding": 24, "gap": 12, "sizingV": "hug"}}
// → {"id": 2, …}

// 2. Children: no x/y, the layout places them.
create_node {"type": "text", "parent": 2, "text": "Ada Lovelace",
  "props": {"fontSize": 24, "fontStyle": "Bold"}}
create_node {"type": "text", "parent": 2, "text": "Mathematician",
  "props": {"fontSize": 16, "fill": "#555555"}}

// 3. Check: positions come from the layout, so read them back.
get_node {"id": 2, "depth": 1}      // children's absoluteBounds sit inside the card's padding
screenshot {"ids": [2]}
```

To move a child, change the layout (`gap`, `padding`, `mainAlign`, `crossAlign`) or its order
(`node.reorder {id, index}`), not its `x`/`y`.

## The same card in one undo step

```jsonc
batch {"label": "Card", "commands": [
  {"command": "node.create", "as": "card", "params": {"type": "frame", "name": "Card",
    "props": {"layout": "vertical", "padding": 24, "gap": 12}}},
  {"command": "node.create", "params": {"type": "text", "parent": {"$ref": "card"},
    "text": "Ada Lovelace"}},
  {"command": "node.create", "as": "button", "params": {"type": "frame",
    "parent": {"$ref": "card"}, "name": "Button"}},
  {"command": "node.create", "params": {"type": "text", "parent": {"$ref": "button"},
    "text": "Follow"}}]}
```

If any step fails, the whole batch is rolled back. Add `"onError": "continue"` next to `commands`
to keep going past failed steps; the result then has one `{step, ok, …}` object per step.

## A component with variants, and instances

```jsonc
// 1. Build the default button as a frame with a text layer (id 5 here), and copy the frame
//    *before* it becomes a component: `edit.duplicate` on a selected main component makes an
//    instance of it (on a variant, a new variant in its set). Its `mains` option is about main
//    components *inside* the copied layers: kept as new mains by default (`"copies"`), or made
//    instances of the originals with `mains: "instances"`.
run_command {"command": "edit.duplicate", "params": {"ids": [5]}}   // → {"ids": [8]}
set_properties {"ids": [5], "props": {"name": "State=Default"}}
set_properties {"ids": [8], "props": {"name": "State=Hover", "fill": "#3B5BDB"}}

// 2. Make each frame a main component, one call per frame
//    (several ids in one call are wrapped in a single component).
run_command {"command": "component.create", "params": {"ids": [5]}}
run_command {"command": "component.create", "params": {"ids": [8]}}

// 3. Combine them into one set. Check the parameters first:
//    list_commands {"filter": "component.combineVariants"}
run_command {"command": "component.combineVariants", "params": {"ids": [5, 8]}}
// More variants later: component.addVariant {id}

// 4. Place copies; switch or override per copy. Read the ids back with get_node first:
//    component.create may return a new id when it wraps layers.
run_command {"command": "instance.create", "params": {"component": 5, "x": 600, "y": 100}}
type_text {"id": <the instance's text layer id, from get_node>, "text": "Sign in"}
```

Things a copy should change (a label, an icon, a flag) are component properties:
`component.addProperty {id, name, type: text|boolean|instanceSwap, layer}` on the set once the
variants are combined, and `instance.setProperties {ids, properties}` on each copy. A property added
to one variant before combining stays that variant's.

## Start from a template and export it

```jsonc
run_command {"command": "template.list"}
run_command {"command": "file.newFromTemplate", "params": {"template": "landing-page"}}
select {"ids": []}                                   // export the page, not a selection
export {"format": "png", "scale": 1, "path": "/work/project/out/landing.png"}
save_file {"path": "/work/project/out/landing.figcraft"}
```

## Export with print options

```jsonc
export {"ids": [2], "format": "pdf", "path": "/work/project/out/card.pdf", "bleed": "3mm",
  "cropMarks": true}
export {"ids": [2], "format": "svg", "path": "/work/project/out/card.svg", "svgOutlineText": false}
```

## Code for a layer

```jsonc
run_command {"command": "inspect.code", "params": {"id": 2, "language": "react"}}
design_context {"ids": [2]}        // everything needed to build it, in one read
```

## The same work from a shell, without MCP

```sh
mkdir -p in out
cat > in/card.json <<'JSON'
[
  {"command": "node.create", "as": "card", "params": {"type": "frame", "name": "Card",
    "width": 320, "props": {"fill": "#FFFFFF", "cornerRadius": 12,
    "layout": "vertical", "padding": 24, "sizingV": "hug"}}},
  {"command": "node.create", "params": {"type": "text", "parent": {"$ref": "card"},
    "text": "Hello", "props": {"fontSize": 28}}}
]
JSON
figcraft-cli run in/card.json --out out/card.figcraft \
  --automation-read-root in --automation-write-root out
figcraft-cli info out/card.figcraft                       # independent read-back
figcraft-cli export out/card.figcraft -o out/card.png --node Card --scale 2 \
  --automation-read-root out --automation-write-root out
```

`figcraft-cli run` prints one JSON line per step; a failed step rolls the script back, skips the
`--out` save and exits with 1.
