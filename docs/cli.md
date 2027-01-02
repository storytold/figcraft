# figcraft-cli

FigCraft without a window: inspect, export, convert and render documents, run command scripts, list
commands, serve MCP, publish plugins and code connect mappings, and measure performance. Build it with
`cargo build --release -p figcraft-cli` (binary `target/release/figcraft-cli`).

Follows [RFC-0018](https://github.com/storytold/craft-contrib/blob/main/rfcs/0018-cli-conventions.md),
the command-line conventions the Craft apps share. `figcraft-cli --help` is the source of truth for
the flags; this page explains what they do.

`figcraft-cli --help` (or `-h`, `help`, `help <subcommand>`) prints help on stdout and exits with
0. So does `--help` or `-h` after a subcommand (`figcraft-cli mcp --help`), even after a mistake on
the same line. `--version` (or `-V`, also after a subcommand) prints the version. Bad arguments are usage errors, caught
before any work starts: an option the subcommand doesn't take, an option given twice (only the
automation roots and `convert --library` repeat), a missing or bad value (`--scale 0`, `--format bmp`, `--attach nope`)
and `mcp --attach` with automation roots. They print `error: …` on stderr and exit with code 2.
Failures exit with 1. The CLI never panics on input.

A value that starts with `-` is written with `=`, for example `--filter=--json`, so an option never
takes the next option as its value. Put options before `--` to pass a filename beginning with a
dash, for example `figcraft-cli info --json -- --drawing.figcraft`. Every argument after `--` is
literal, including a filename named `--no-system-fonts`.

Exit codes: 0 for success, 1 for a failure, 2 for a usage error, and 128 plus the signal number
when a signal ends the process. Output goes to stdout and diagnostics to stderr; a closed stdout
(`figcraft-cli commands | head -1`) ends the run quietly instead of with a panic.

Writing over the input is refused: `convert` and `run` with an output that is the input file
(`--out` the same file as `--in`), and `export -o` or `render -o` naming the file they read, exit
with 2 and say so, rather than replacing the document. Pass `--in-place` to `convert` or `run` to
mean it. `--in-place` with a different output file is a usage error too. `connect publish`
saves into the design file by design, as described below.

Environment variables are declared on their flags, so `--help` shows them: `--no-system-fonts`
reads `FIGCRAFT_NO_SYSTEM_FONTS` and `plugin publish --key` reads `FIGCRAFT_SERVER_KEY` (its value
is never shown in help or in errors). A blank variable counts as unset. The flag wins over the
variable. No destructive flag has an environment fallback.

Still as before, and a known gap against the RFC:
- Arguments that name files are read as text, so a file name that isn't valid Unicode is a usage
  error (exit 2) rather than reaching the command.
- There are no ast-grep checks in CI yet.

## Generating shell completions and man pages

From the workspace root, run:

```sh
cargo run -p figcraft-cli --example man-and-completions -- target/cli-docs
```

The example reuses the CLI's clap definitions without running a command, scanning fonts or opening
a window. It creates the output directory if needed and overwrites its generated files on a
second run. The output directory is its only argument. A missing or extra argument is a usage
error (exit 2); a filesystem error exits with 1.

The directory contains completions for five shells:

| Shell | File |
|---|---|
| Bash | `figcraft-cli.bash` |
| Elvish | `figcraft-cli.elv` |
| Fish | `figcraft-cli.fish` |
| PowerShell | `_figcraft-cli.ps1` |
| Zsh | `_figcraft-cli` |

It also contains `figcraft-cli.1` and one man page per subcommand, including nested commands such
as `figcraft-cli-plugin-publish.1`. For example, `man target/cli-docs/figcraft-cli-export.1` shows
the export subcommand's options. Generating these files doesn't install them: the Linux packages (tar, deb, rpm) put the man pages
in `/usr/share/man/man1` and the Bash, Zsh and Fish completions in the shells' system directories
(the deb also links the Zsh one into Debian's `vendor-completions`), and the FreeBSD package
puts them under `/usr/local` (`man/man1`, `share/bash-completion`, `share/zsh/site-functions`,
`share/fish/vendor_completions.d`). Nightly builds rename the CLI and ship neither.

## Fonts

Text lays out and renders with the same fonts as the desktop app: the fonts built into FigCraft
plus the installed system fonts. The system fonts are indexed once per run, the first time text is
laid out (about 60 ms warm on a Windows machine with ~900 font files; a run without text skips it).
Every subcommand takes `--no-system-fonts` (or set `FIGCRAFT_NO_SYSTEM_FONTS=1`, which the desktop
app honours too) to use only the built-in fonts, for renders that come out the same on every
machine, e.g. in CI.

Text set in a family that isn't installed draws in a stand-in: a close installed family for
well-known UI and code families (SF Pro in Inter, Menlo in a monospaced font), else the default
face. `FIGCRAFT_FONT_STAND_INS` names stand-ins of your own, checked before the built-in ones. It
is read once, when fonts are first indexed, by the CLI, the MCP server and the desktop app alike:

```sh
FIGCRAFT_FONT_STAND_INS="SF Pro=Pretendard,Inter;Menlo=JetBrains Mono" figcraft-cli render design.fig -o out.png
```

Each `;`-separated entry is a missing family, `=`, then the installed families to draw it with, best
first, separated by `,`. Names are matched however they are spelt (case, spaces and hyphens). The
text draws in the first of them that is installed; when none is, the built-in stand-in and then
the default face apply. Only what draws changes: the family is still reported as missing (`info`
prints its `missing font` line, naming the stand-in) and the layers keep its name. Entries that
aren't `Family=A,B`, name an empty or overlong family, or name the family for itself are ignored;
`text.standIns` lists why under `notes`, and also notes an entry none of whose families is
installed (it is kept, so a family installed later draws). In a script, `text.standIn`, `text.standIns` and
`text.clearStandIn` set, list and clear them for the rest of the run
([mcp.md](mcp.md) describes them, beside `text.missingFonts`).

A character the text's own face lacks, in an installed family too, draws from the first fallback
font that has it (Latin, CJK and other script faces, then symbol fonts). The last is SF Pro, or the
macOS system font it names: Apple's symbols are private-use characters (U+100000 on) that a face
such as SF Compact may lack. They draw only where such a face is available to the process; with
`--no-system-fonts`, or on a system without it, they stay missing glyphs.

On Linux and other Unix systems except macOS, user fonts are read from
`$XDG_DATA_HOME/fonts`, or `$HOME/.local/share/fonts` when `XDG_DATA_HOME` is unset,
empty or relative. The legacy `$HOME/.fonts` directory is also scanned.

On macOS the font folders (`/System/Library/Fonts`, `/Library/Fonts`, `~/Library/Fonts` and the
system's downloadable fonts) are read, and so is every other font file Core Text lists as
available: fonts a font manager such as RightFont, FontBase or Typeface activates from its own
library, without copying them into a font folder. Fonts activated while the app runs are found by
`text.rescanFonts`, like newly installed ones.

On macOS, fonts activated through Adobe Fonts are read where Creative Cloud keeps them
(`~/Library/Application Support/Adobe/CoreSync/plugins/livetype`), so they're available while
they're active there. Files without an extension are read when they start like a font file.

The collaboration server is a binary of its own, `figcraft-server` (`cargo build --release -p
figcraft-server`): it keeps files with share links and serves their live sessions, and its
`key`, `files`, `links`, `reports`, `block-ip` and `check` subcommands manage them (a server can
be open to the public: [server.md](server.md#running-a-public-server)). See [server.md](server.md).

## Subcommands

### `info <file> [--json]`

Pages, node counts, top-level frames (id, type, name, size), style/variable/image counts. Repairs
of a damaged file and import warnings go to stderr as `note:` lines (`notes` with `--json`). Fonts the
file names that aren't installed are listed as `missing font` lines (`missingFonts: [{family,
layers, shownIn}]` with `--json`); their text renders in a fallback font (a close stand-in for well-known UI
and code families such as SF Pro or Menlo, see `docs/file-format-parity.md`), which each line names:
`missing font "SF Pro": 2 text layers (shown in Inter)`. When the styles the file uses draw in
different families (a weight installed as a family of its own), the line names each of them.

Characters an installed family lacks, which draw in a fallback font, are `note:` lines, one per
family, style, font they draw in and kind: `emoji` (what Unicode shows as emoji by default, such
as 😀 or ⌚, or asks for with the emoji selector U+FE0F or a keycap), `script` (letters of a
script the family has no letters of, such as Chinese in a Latin font) or `gaps` (the rest: single
characters such as ✓, ⅐ or a rare letter of a script it has). For example
`note: "Merriweather" Regular lacks 2 characters (gaps), drawn in Segoe UI Symbol: ✓ ⅐ (in "Label")`.
Characters no fallback font has draw as missing glyphs, as does a letter's mark that the font
drawing the letter lacks: their line says `drawn as missing glyphs` instead of the font. A character the family has is not listed, even when a colour emoji font
draws it. With `--json` they are `fallbackChars: [{family, style, drawsIn, kind, chars, count,
layers, layerCount}]` (`drawsIn` is `null` for missing glyphs; at most 40 characters and 5 layer
names each; `count` and `layerCount` are the totals), as `file.fontReport` lists them. Text
without such characters reports nothing. The check
lays out the first 20,000 text layers and keeps 256 entries at most; when it stops short,
`fallbackCharsComplete` is `false` and a last `note:` line says there may be more.

Every subcommand that reads a file also takes the public REST API file JSON (the response of
`GET /v1/files/:key` or of its nodes endpoint, written to a `.json` file): it is imported on the fly.
Image fills come from `images/<imageRef>.png` (or `.jpg`, …) next to the JSON when present, else a
missing-image placeholder (light grey with darker diagonal stripes). `.fig` files are read the same way (best effort, images from the file itself), and
so are `.sketch` files saved by Sketch 48 or newer;
`info` lists what wasn't imported as `note:` lines.

```text
$ figcraft-cli info app.figcraft
app.figcraft — App (412 nodes, 6 styles, 12 variables, 3 images)
page 1 "Screens": 380 nodes, 4 top-level
  2 FRAME "Home" 393.0×852.0
  …
```

### `diff <a> <b> [--json]`

Compares what two files hold, counted by kind: layers (and layers by type), fills, strokes,
effects, layout grids, auto layout frames, export settings, prototype interactions and flows,
variable bindings, style links, styles (and styles by kind), variables, collections, modes, images
and comments. Prints the counts that differ (`interactions: 120 → 98 (-22)`), or `same counts`;
exits 1 when a count differs, so a CI job can check a round trip:

```text
$ figcraft-cli convert design.fig roundtrip.fig
$ figcraft-cli diff design.fig roundtrip.fig
```

`--json` prints both files' counts and loader notes, `same`, and `changed: {kind: {a, b}}`. Counts
show what was dropped or added, not what changed inside a layer: equal counts don't prove the files
are identical.

### `export <file> -o <out> [--format png|jpg|svg|webp|pdf|xml|fig|jam|penpot|mp4|webm] [--scale N] [--page NAME] [--node ID|NAME] [--bleed LENGTH] [--crop-marks] [--bleed-marks] [--cmyk] [--output-intent] [--vd-compat bestEffort|exact|ignore] [--strict] [--layout flat|flutter|ios|android] [--sheet]`

- `<out>` is a directory: one file per top-level frame of the selected page, named
  after the frame (`Home.png`, `Settings.png`…); with no frames, one file per top-level layer.
  The name is kept as it is, except for the characters file systems refuse (`/ \ : * ? " < > |`
  and control characters), which become `_`, and leading or trailing spaces and dots, which are
  dropped. Reserved Windows device names such as `CON` get a leading `_`.
  Names are limited to 100 characters and 200 UTF-8 bytes. The app's export replaces the same
  characters (there a `/` makes a folder). Two layers with the same name get `Name 2`, `Name 3`…
  With `--node`, the CLI writes one file named after the selected layer, including a nested layer.
- `<out>` has an image extension: one file with the given `--node`, or the whole page composited.
- `--page` defaults to the first non-divider page: empty pages whose names start with `-` are
  skipped. If all pages are dividers, the first is used. `--page NAME` can select one explicitly.
  The `.fig`, `.jam` and `.penpot` formats export the whole document and ignore `--page`.
- `--node` takes a layer id (`12` or `0:12`) or a layer name.
- `--format fig` (or an `<out>` ending in `.fig`) writes the whole file as `.fig`, experimental:
  written from public format notes, including variables with their modes and bindings and shared
  styles with their layer links. Checked by opening it again in FigCraft and, on the example
  documents and small test files, in other software; other apps may not open every file. What was
  left out (comments, Developer Mode data, some bindings and settings…) is printed as `note:` lines;
  `docs/file-format-parity.md` lists what was checked and what is unchecked.
- `--format jam` (or an `<out>` ending in `.jam`) writes a board as a FigJam whiteboard file,
  experimental: the `.fig` archive with FigJam's header, its stickies (colour, note, author, size)
  and shapes with text (all 30 kinds, their colours, line, text and size) as FigJam's own objects,
  its connectors as FigJam connectors (each end attached to the layer it joins by its side, or a
  free point; straight, elbow or curved, with a path reshaped by hand; caps, dashes, weight, colour,
  and the label as the connector's text), its mind maps as their nodes (each a frame holding its
  text, every node but the first naming its parent and its place among its siblings, so the map
  opens again with every node and branch, and the font, emphasis, colour and links on a node's
  text; a map of one node, the side each branch grows on, an org chart and a fold, with what
  it hides and what under it was hidden by hand, are kept, and a branch with a label, or one
  hidden by hand, is written as its connector and opens as the branch, with its label, shown or
  hidden as it was; the other branches' own look and the nodes' text sizes, line heights, letter
  spacing and variable font axis values are not kept, with a `note:` line; a map with a node holding a picture, drawing a box, turned, in another frame or
  section than its first node, or more than a million units from its page's or frame's origin is
  written as frames joined by connectors, unfolded (a layer hidden by hand stays hidden), with a
  `note:` line naming the node; a second branch reaching a node, or a branch with an end moved off the map's nodes
  (onto a shape, or a free point), is written as a connector, and
  nodes in a loop of branches as frames joined by connectors, each with a `note:` line), and
  every other layer as `--format fig` writes it. Ink strokes, tables, code blocks, stamps,
  stickers, washi tape and link cards are written as their plain layers, with a `note:`
  line each naming the object, so `--strict` refuses them. A sticky or shape holding other layers
  of its own (an image or shape put inside it) keeps them as a plain frame, with a `note:` line too. A design file is refused (export it as `.fig`). Checked by
  opening the file again in FigCraft; not yet checked in FigJam.
- `--format xml` (or an `<out>` ending in `.xml`) writes an Android Vector Drawable, e.g.
  `figcraft-cli export app.figcraft --node Icon -o ic_icon.xml`. What the format can't draw is
  printed as `note:` lines; `--vd-compat` picks how it's handled: `bestEffort` (default:
  approximated), `exact` (left out) or `ignore` (no notes: overlapping layer opacity is dropped,
  even-odd fills keep `fillType="evenOdd"`, diamond gradients are left out). See
  `docs/file-format-parity.md`.
- `--format penpot` (or an `<out>` ending in `.penpot`) writes the whole file as a Penpot 2.x
  archive (`manifest.json` plus one JSON per file, page and shape) that Penpot imports into a team:
  pages, boards, groups, rectangles, ellipses, paths, booleans and text, fills, strokes, shadows and
  blurs, flex and grid layout, components and variants, design tokens and prototype interactions.
  Layers opened from a `.penpot` keep their Penpot ids, and unchanged text, layouts, interactions
  and tokens are written back from the original. What Penpot cannot represent is printed as
  `note:` lines.
- `--format mp4` (or an `<out>` ending in `.mp4`) writes the page's Motion timeline as an H.264
  video, e.g. `figcraft-cli export promo.figcraft --page Intro -o intro.mp4 --scale 2`: one frame
  per frame of the timeline at its frame rate, for its duration, drawn as a PNG export draws the
  page's top-level layers (or `--node`) over an area that holds every frame, on white. `--node`
  plays its own page's timeline (with `--page`, it must be on that page). A page with
  nothing animated, more than 3600 frames, more than 2 billion pixels in all or a side past 8192
  pixels is refused with the reason. It is `motion.export {format: "mp4"}` (see `docs/mcp.md`).
- `--format webm` (or an `<out>` ending in `.webm`) writes the same frames as a VP9 video in a
  WebM file, refused for the same reasons. It is `motion.export {format: "webm"}`.
- Both video formats carry the page's audio tracks, mixed as the timeline preview plays them
  (each track's trimmed part from its start, at its volume, cut at the end of the timeline): AAC
  in an MP4, Opus in a WebM. A track whose sound file can't be read is left out (or stops where
  it can't be read further or the file ends before its trim does, or is silent when its trim starts past the file's end) with a `note:`
  line naming it; with `--strict`, nothing is written instead.
- `--strict` (with `fig`, `jam`, `penpot`, `xml`, `mp4` or `webm`, the formats that report what they can't hold) turns
  those notes into a failure: when the export would leave out or change anything, nothing is
  written or replaced, and the command exits 1 with the reasons on one `error:` line. A folder of
  drawables is written only when none of its files leaves anything out. With another format, or
  for xml with `--vd-compat ignore` (which drops content without notes), `--strict` is a usage error.
  Only what the writer reports counts: what an import of the input left out is not checked.
- `--layout` writes the layers (the folder's usual frames or layers, or `--node`) as PNGs in the
  folders an app project reads images from, at the scales it wants, named in lower snake case
  (`Home Icon` → `home_icon`): `flutter` writes `name.png`, `2.0x/name.png` and `3.0x/name.png`;
  `ios` an image set, `name.imageset/` with `name.png`, `name@2x.png`, `name@3x.png` and its
  `Contents.json`; `android` `drawable-mdpi/` to `drawable-xxxhdpi/` at 1x, 1.5x, 2x, 3x and 4x.
  `flat` (the default) is the usual export. `<out>` must be a folder (an image, `.fig`, `.jam` or `.penpot`
  name is a usage error), and `--format` and `--scale` don't go with it. One export writes at most
  1000 files: past that, the error says how many layers were left out and the exit code is 1. It is
  `file.exportLayers {layout}` (see `docs/mcp.md`).
- The format comes from `--format`, else `<out>`'s extension, else png. `--scale` (default 1, max 64)
  applies to raster formats.
- SVG/PDF/XML exports with visible descendants more than 256 levels below an exported root fail with
  an error instead of writing an incomplete file. Select an inner layer with `--node` or reduce
  nesting. An existing destination file is kept on this failure.
- A `.pdf` `<out>` without `--node` holds the page's top-level frames, one PDF page each in reading
  order, each the frame's size in points (a page without frames goes on one page). Shapes, text
  and gradients stay vector, text is real (selectable, with subset fonts) and its links clickable;
  shadows and blurs are images.
- PDF print options: `--bleed` (points, or a length like `3mm` or `0.125in`, up to 2 in) grows each
  page by the bleed, which shows what lies past the frame's edge (its fills reach out to it, its
  children are clipped there instead); `--crop-marks` and `--bleed-marks` draw hairline marks
  outside the bleed; the page boxes are set (MediaBox the sheet, BleedBox, TrimBox the frame).
  `--cmyk` writes CMYK colour, images included, converted from sRGB with the naive formula
  `K = 1 − max(R, G, B)`, `C = (1 − R − K) / (1 − K)` (M and Y alike), as DeviceCMYK.
  `--output-intent` (implies `--cmyk`) also names FigCraft's own ICC profile of that conversion as
  the file's output intent, so viewers and print software know which colours the CMYK stands for;
  it describes the conversion, not a press, so still proof against your printer's profile.

`--sheet` with a folder also writes the contact sheets of
[`run --preview`](#--preview-dir-see-the-result-in-the-same-call) into it (`_sheet.png`, twelve frames
each) and lists the layout problems on stderr. They show the same frames with the same numbers: every
visible top-level frame of the document in reading order, also those in sections and on other pages,
which the export writes no file for. With `--page` they show that page's frames, numbered as in the
whole document. It doesn't go with `--node`, `--layout` or an output that is one file.

For `--node`, a layer ID can refer to any page. For a layer name, the CLI looks for a
case-sensitive exact match on the chosen page, then an exact match elsewhere in the document.
If neither exists, it uses the first case-insensitive substring match on the chosen page.

```sh
figcraft-cli export app.figcraft -o exports/ --scale 2
figcraft-cli export app.figcraft -o exports/ --sheet
figcraft-cli export app.figcraft -o hero.svg --node "Hero"
figcraft-cli export app.figcraft -o screens.pdf --page "Screens"
figcraft-cli export app.figcraft -o poster.pdf --node "Poster" --bleed 3mm --crop-marks --cmyk
figcraft-cli export app.figcraft -o handoff.fig
figcraft-cli export retro.figcraft -o retro.jam
```

### `convert <in> <out> [--in-place] [--strict] [--library <path>]…`

By extension. Inputs: `.figcraft`, `.json` (FigCraft or REST API file JSON), `.fig` (best effort), `.sketch` (Sketch 48 or newer, best effort),
`.xd` (Adobe XD, best effort), `.penpot` (Penpot 2.x archive, best effort), `.svg` (an editable frame: groups,
shapes, text, gradients, masks and effects; `info` lists what it left out as `note:` lines), `.png/.jpg/.webp/.gif/.tif/.bmp`
(an image layer), camera raw files (`.rw2`, `.cr2`, `.cr3`, `.nef`, `.arw`, `.raf`, `.orf`, `.dng` and the other
containers craft-raw reads: an image layer of the picture developed with the camera's as-shot white balance and a
neutral tone curve; the document keeps that picture, not the raw file). Outputs: `.figcraft`, `.json` (FigCraft JSON, pretty-printed), `.svg`,
`.png/.jpg/.webp` (the current page rendered at 1x with its background), `.pdf` (the current page's
frames, one page each), `.fig` (the whole file, experimental, as `export --format fig`), `.jam`
(a board, experimental, as `export --format jam`), `.penpot`
(the whole file as a Penpot 2.x archive, as `export --format penpot`).

When converting from a `.penpot` file, import warnings are printed to stderr as `note:` lines.
`--strict` refuses to write a `.fig`, `.jam` or `.penpot` `<out>` that would leave out or change content,
as for `export` (a `.figcraft` `<out>` keeps everything); with other outputs it is a usage error,
unless `--library` is given.

`--library <path>` (repeatable) links a REST JSON import to its libraries. A REST import brings an
instance of a library component in as a frame that keeps the component's key; for each `.figcraft`
library file given, `convert` enables it as `library.add {path}` does, then runs `library.relink`
(Link instances to library) on it, so the frames whose key the library publishes become instances of
the library's component before `<out>` is written. stderr says how many frames were linked and how
many stayed frames, for example `library: linked 12 frame(s), 1 unlinked`. A library that can't be
read (missing, not a `.figcraft` file, or not a published library) is a usage error, exit 2, and
nothing is written. With `--strict`, a frame left unlinked fails the conversion (exit 1) and nothing
is written, whatever the output format. An `<out>` that is one of the `--library` files is a usage
error, even with `--in-place`: a library other files link to is never replaced by a conversion.

```sh
figcraft-cli convert screen.json screen.figcraft --library kit.figcraft --library icons.figcraft
```

### `render <file> -o <out.png> [--scale N] [--page NAME]`

The whole page with its background, as png, jpg or webp. `--page` defaults to the first non-divider
page, as for `export`. Large pages are scaled down to fit 16384 px.

### `run <script.json|script.jsonl> [--in <file>] [--out <file>] [--in-place] [--strict] [--preview <dir>]`

Runs commands in a headless session (a new document, or `--in`), printing one JSON line per step:

```text
{"command":"frame.create","ok":true,"result":{"id":2},"step":0}
```

The script groups document edits into **one undo step**, like running the same commands through
`command.batch` (the MCP tool `batch`, the control channel, and plugins). A step key
other than `command`, `params` and `as`, or a parameter the command's doc (`figcraft-cli commands ID`)
doesn't list, fails the script with an error naming it (`ids` and `id` are always taken). A step named
with `"as"` can be used by later steps: `{"$ref": "name"}` in a step's params is the `id` in that
step's result (`{"$step": n}` does the same by zero-based position), and `"field"` takes another key
or a slash path such as `ids/0`. So a step can target a layer an earlier step of the same script
created ([Step references](mcp.md#step-references) has the rules):

```json
[
  {"command": "node.create", "as": "card", "params": {"type": "frame", "name": "Card", "width": 200, "height": 100}},
  {"command": "node.create", "params": {"type": "text", "parent": {"$ref": "card"}, "text": "Hi"}},
  {"command": "edit.duplicate", "as": "copy", "params": {"ids": [{"$ref": "card"}]}},
  {"command": "node.set", "params": {"ids": [{"$ref": "copy", "field": "ids/0"}], "props": {"name": "Card copy"}}}
]
```

The result lines are printed once the script is through, so none of them reports work a later step
took back. Then each character the document's text draws in another font than its installed family
and style is a `warning:` line on stderr, as `info` describes it (none when the script closed the
last document). `--strict` (with `--out` ending in `.fig`, `.penpot` or `.figcraft`) refuses to save a
result that would leave out or change content, as for `export`: the result lines are printed, the
file is not written, and the command exits 1.

To keep going past a failed command, make a step a `command.batch` with `"onError": "continue"`
([MCP server](mcp.md) has the rules). If a later top-level step fails, FigCraft rolls back that
batch's document edits along with the script's other document edits.

If a top-level step fails during execution, the CLI prints one JSON line with `"ok": false`, the
error and `"rolledBack": true`, skips the final `--out` save, and exits with code 1. Files written
by earlier steps, such as a `file.saveAs` step with a path, remain on disk.

```text
{"step":1,"command":"node.set","ok":false,"error":"no such node 99999","rolledBack":true}
```

`--out` saves the result by extension like `convert`.

#### `--preview <dir>`: see the result in the same call

Once the script is through and `--out` is saved, `--preview` draws what it made into a folder
(created if needed) and lists the layout problems, so one call replaces `run`, `export` and opening
the pages one by one. It writes:

- a picture of every visible top-level frame on every page, numbered in reading order
  (`01-Cover.png`, `02-Prices.png`…), at 1x or smaller so no side passes 2576 px. A page without
  frames is one picture;
- contact sheets, `_sheet.png` and for more than twelve frames `_sheet-2.png`, `_sheet-3.png`…: the
  frames small, each with its number and name. Frames with layout problems have a red edge and a
  count.

A sheet is at most 1568 px on its long side and about 1.2 megapixels. That is the most the smaller
vision models read; they scale down anything larger, which would blur the small text. Twelve frames
fit on that with headings still readable (a 40 px heading on a 1440 × 900 screen, 24 px on an A4
page); smaller text needs the frame's own picture.

```text
$ figcraft-cli run build.json --out shop.figcraft --preview look
…
wrote shop.figcraft
wrote 12 page picture(s) to look
wrote look/_sheet.png (1540×708, pages 1-12)
layout problems on 2 of 12 checked page(s)
  4 "Prices", "Plan / Title": Text runs out of the frame "Plan": 38px past the right edge
  9 "Contact", "Hours": Overlaps the text "Address" by 120×14px
```

The list, on stderr, names the page's number and name, the layer inside it and the problem, 40 at
most. It holds what the `layout.*` rules of `design.audit` find (text cut off, outside its frame or on
other text, clipped layers; rules the file turned off stay off) and characters that draw with an empty box because no font has them. Problems
don't change the exit code. The check stops after 10 seconds and a `note:` line says which pages it
didn't reach; other `note:` lines name what no picture shows (layers outside every frame, frames
past the first 200).

A script that fails writes no preview. When the folder can't be written, the command exits 1; a file
saved with `--out` stays. Files of an earlier preview are replaced only where the names are the same,
so give a changed set of pages a fresh folder. A picture never replaces the script, the
`--in` or `--out` file or a file a step read or wrote: the preview is then refused. With automation roots, the folder must be in a write
root. In a script or over MCP, `design.sheet` returns a sheet as data, and the MCP tool
`screenshot {sheet: true}` returns it as an image.

Script formats: a JSON array of `{"command": id, "params": {...}}`, an object
`{"commands": [...]}`, or JSON lines (one step per line; blank lines and `//` lines are skipped).

```json
[
  {"command": "frame.create", "params": {"preset": "iPhone 16", "x": 0, "y": 0, "name": "Home"}},
  {"command": "node.create", "params": {"type": "text", "parent": 2, "x": 24, "y": 64, "text": "Welcome", "props": {"fontSize": 32}}},
  {"command": "layout.add", "params": {"ids": [2], "direction": "vertical"}}
]
```

Ids are assigned in order (a new document's first page is 1, so the first layer is 2), which lets a
script refer to layers it created.

A script can start from a starter template instead of an empty document: `template.list` names
them and `file.newFromTemplate` opens one as the document the following steps (and `--out`) act on.

```sh
echo '[{"command": "file.newFromTemplate", "params": {"template": "dashboard"}}]' > start.json
figcraft-cli run start.json --out dashboard.figcraft
figcraft-cli export dashboard.figcraft -o dashboard.png
```

A step can export too. This writes the first page's Motion timeline as JSON for developers (the
format is under Motion as JSON in [MCP server](mcp.md)):

```sh
echo '[{"command": "motion.export", "params": {"format": "json", "path": "motion.json"}}]' > export-motion.json
figcraft-cli run export-motion.json --in app.figcraft
```

### Confining a run: `--automation-read-root DIR` / `--automation-write-root DIR`

`info`, `diff`, `export`, `convert`, `render` and `run` take these two flags, with the same meaning they
have on [`mcp`](#mcp---attach-port---automation-read-root-dir---automation-write-root-dir): each is
repeatable, each folder must exist, and together they confine every file that subcommand touches.
Reads are allowed inside a read or write root, writes only inside a write root, and everything else
is refused — so a run given only a read root cannot write at all. Without either flag a subcommand
reads and writes as the user who started it.

```sh
# Renders in/doc.figcraft to out/ok.png and can touch nothing else.
figcraft-cli render in/doc.figcraft -o out/ok.png \
  --automation-read-root in --automation-write-root out

figcraft-cli render in/doc.figcraft -o ./escaped.png \
  --automation-read-root in --automation-write-root out
# error: automation path rejected: . is outside the folders that may be written: …/out
```

This is for driving the CLI from a script or an agent that should not reach the rest of the disk;
the flags leave the output identical when nothing strays outside the roots.

### `commands [ID]... [--all] [--json] [--filter TEXT]`

Without arguments, an overview short enough to read whole: every command id, one line per prefix
(`node: create (Create layer), …`), with its label unless every word of the label is already in the id (`branch: merge` for Merge
branch, but `select: next (Select next sibling)`).
`commands node.create node.set` shows those commands with their label, shortcut, undoable flag
(`*`) and parameter docs; an unknown id exits 1 and names the ids it may have meant.
`--filter TEXT` finds the commands whose id or label contains the text, or else whose parameter docs
do: up to 10 matches are shown with their parameters, more as one line each (id and label).
`--all` shows every command with its parameters, and `--json` the same for machines (both filter by
id, label and parameter docs).

### `mcp [--headless | --attach PORT | --when-closed launch|headless|error] [--automation-read-root DIR]… [--automation-write-root DIR]… [--automation-allow-server URL]…`

Serve MCP on stdio, in one of two setups ([mcp.md › Set up](mcp.md#set-up)). In the open window:
turn on agents for FigCraft (Preferences › Integrations › AI agents… › Let AI agents use this window; with the
Craft suite's `AI-MCP` flag, the ArtCraft Launcher's *Settings › AI agents* switch instead) and
register `figcraft-cli mcp --automation-read-root DIR --automation-write-root DIR`, with roots that
hold FigCraft's agent folders (a call reaches the window only while they do), which finds the window
through the `agent-connection.json` it publishes in its settings folder; while FigCraft is closed it follows the saved *When FigCraft is
closed* setting (start it by default), which `--when-closed` overrides. Without a window:
`figcraft-cli mcp --headless --automation-read-root DIR --automation-write-root DIR`, a session
confined to those folders; `mcp` without `--headless` runs this way too when agents are off as it
starts (it picks its route once, at start). Every route but `--attach` refuses to start without both
roots. `--attach` (deprecated, still works for now) drives a running app
started with `figcraft --control PORT`, reading that port's token file. The automation roots (each repeatable; existing
folders) confine the files the agent's calls read (inside a read or write root) and write (inside a
write root); everything else is refused ([mcp.md › Confining file access](mcp.md#confining-file-access)).
Headless MCP requires both
`--automation-read-root` and `--automation-write-root`; `--attach` uses the attached app's roots
instead.
They apply to the headless session only, and that is why `--attach` refuses them: an attached server
is confined by the app it attaches to, from the flags that app was started with. With `--attach`,
`--timeout SECONDS` (1–600, default 60) is how long the app may take over each request. The headless
session can join a shared file on an explicitly allowed server with `--automation-allow-server
wss://host/` (the agent needs the file's edit link; for a session an app hosts with its own certificate,
`wss://host:port/?cert=PIN` with the pin from its link), and publish or share its open file there
(`collab.publish`, `collab.share`; the server key, if one is needed, goes in the publish address, not
the flag). That flag only permits those commands, to the named server. Other network commands remain disabled; without
the flag, all network commands remain disabled as well. See [Confining file access](mcp.md#confining-file-access).
The one-shot `run` has no network link.

The desktop app's own command line is `figcraft [--control PORT] [--fresh] [files…]
[figcraft://join?…]`: files and an invite link open in front of the windows and tabs from last
time, which open again by themselves (unless Preferences ▸ General ▸ Start on the Home screen); `--fresh`
starts without them once (`session.restore` still brings them back in that run). Holding Shift
while the app starts does the same as `--fresh`: the Home screen opens, with Restore last session
on offer. The key is read on Windows, macOS and X11; on Wayland the app can't tell whether it is
held and starts as usual.

### `plugin publish <folder> --server ws://host:port/[?key=KEY] [--key KEY]`

Publishes a plugin folder (`figcraft-plugin.json`, the module its `main` names, an optional `assets/`
folder) to a `figcraft-server`'s plugin directory as a new version, and prints its name, version,
size and SHA-256. The server's key comes from the address, from `--key` or, better, from the
`FIGCRAFT_SERVER_KEY` environment variable (it then stays out of the shell history and process
lists); it is never printed. The bundle is checked before it is sent and again by the server. See
[plugins.md](plugins.md#plugin-directories).

### `connect publish <file.figcraft> [--mappings FILE] [--dry-run]`

Publishes a code repository's component mappings to a design file: each link in the mappings file
(default `figcraft.connect.json` in the current folder, the file Developer Mode's **Export code
connections** and `codeConnect.export` write) connects every component or component set of that
name to its code component for a language, replacing its link for that language, and the file is
saved in place, written whole or not at all, with its version history. Links that don't fit (no
component of that name, a bad template or language) are printed as warnings and skipped; if nothing
is linked, nothing is saved and the exit code is 1. `--dry-run` reports what would be linked
without saving. Run it from the repository, for example in CI after the mappings change:

```sh
figcraft-cli connect publish ../design/ui.figcraft --mappings figcraft.connect.json
```

It takes the automation roots like the other file subcommands. See
[dev-mode-parity.md](dev-mode-parity.md) for code connect itself.

### `perf [--layers N[,N...]] [--instances N[,N...]]`

Builds synthetic documents of each size (default `1000,10000` layers: screens with an auto layout
header, a card group, button instances and a grid of shapes and text) and prints a Markdown table of
the hot paths: build + normalise, save/load, 1440×900 renders at 100% and zoomed to fit, hit testing
and hover, single-layer edits through the engine (fill, move, text in auto layout, a main component
with all its instances), undo/redo, a drag preview frame, `normalize` after a one-node edit,
`document.inspect` and select-all + move. Use a release build for meaningful numbers;
`cargo xtask bench` runs it at 1k/10k/50k layers together with the UI frame benchmarks.

`--layers` picks the document sizes (each value is clamped to 10 to 2,000,000 layers). `--instances`
picks the component workloads (default `2000`): for each count the command builds a synthetic design
system (about 300 components, variables and styles, nested four deep) with that many instances that
carry overrides at every level, in one file and as a library in another. It then prints a second
table with the build time and edits of a deep main component (icon colour, glyph size, an added
layer) and of the 72 button mains, where all copies follow. Zeros are dropped and counts above
100,000 are capped to 100,000; `--instances 0` skips this table.
