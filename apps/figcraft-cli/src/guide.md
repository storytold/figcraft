# Script a FigCraft document

Save the JSON below as `cards.json` in an empty folder. A script is an array
of steps, or one complete step per line in a JSONL file. Each step names an
engine command and supplies its parameters. Use `as` to name a result once.
In later parameters, `{"$ref":"button"}` reads that result's id. A `field`
path reads another value, such as the first child's id. Indices start at zero.

## Make a reusable button and put it on a card

Start on the new document's first page. Create the label inside the button
with `children`, then expose its text as a property. Adding a page switches to
it. The card on that page can change its own label without editing the main.

```json
[
  {"command":"page.rename","params":{"name":"Components"}},
  {"command":"node.create","as":"button","params":{
    "type":"component","name":"Button","width":120,"height":40,
    "props":{"layoutMode":"horizontal","padding":8,"gap":8,"fill":"#BAE6FD"},
    "children":[{"type":"text","text":"Book","props":{"fontSize":16}}]
  }},
  {"command":"component.addProperty","params":{
    "id":{"$ref":"button"},"name":"Label","type":"text",
    "layer":{"$ref":"button","field":"children/0/id"}
  }},
  {"command":"page.add","params":{"name":"Cards"}},
  {"command":"node.create","as":"card","params":{
    "type":"frame","name":"Booking","width":200,"height":100,
    "props":{"fill":"#FFFFFF"}
  }},
  {"command":"instance.create","as":"copy","params":{
    "component":{"$ref":"button"},"parent":{"$ref":"card"},"x":40,"y":30
  }},
  {"command":"instance.setProperties","params":{
    "ids":[{"$ref":"copy"}],"properties":{"Label":"Reserve"}
  }},
  {"command":"design.audit","params":{"scope":"document"}}
]
```

## Check, build, preview and audit

Run these commands from the same folder. For this script the first run checks
the steps in memory. Omitting `--out` skips the final save. Commands that write
files themselves can still do so. A failed step rolls back document edits.
Correct the reported step (the first is step 0), then rerun.

```sh
figcraft-cli run cards.json
figcraft-cli run cards.json --out cards.figcraft
figcraft-cli export cards.figcraft --page Cards -o cards.pdf
```

PDF export puts each top-level frame on the chosen page on a separate PDF
page. To preview both design pages, loop in your shell (here, a POSIX shell).

```sh
for page in Components Cards
do
  figcraft-cli render cards.figcraft --page "$page" -o "$page.png"
done
```

Look at the PNGs and read the audit result from the run. Review `findings`
by layer path, and check `truncated` and `unchecked` for gaps in coverage.
Change the script and rebuild. To edit a saved document with new steps,
use `figcraft-cli run edits.json --in cards.figcraft --out revised.figcraft`.

## Commands to reach for

Use `figcraft-cli commands node.create node.set` for full parameter lists
or `figcraft-cli commands --filter layout` to discover related commands.

    page.list                {} to find page ids
    page.rename              name, optional id
    page.add                 name
    page.select              id or index
    node.create              type, name, x, y, width, height, props, children
    node.get                 id, depth
    node.set                 ids, props (e.g. {"layoutMode":"vertical","gap":12,"padding":16})
    select.set               ids
    edit.duplicate           ids (read the first copy with field "ids/0")
    edit.delete              ids
    component.create         ids of the layers to turn into a component
    component.addProperty    id, name, type, layer
    instance.create          component, parent, x, y
    instance.setProperties   ids, properties
    design.audit             scope ("page" or "document" to look beyond the selection)
