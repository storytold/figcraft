# Where FigCraft falls short of Figma

> **Last reviewed:** 2026-10-10 · **Last updated:** 2026-12-15 · **Change:** minor (gaps 35–45 from a feature-by-feature review against the reference tool's public help center and release notes up to 10 December 2026; gaps 9, 25, 30, 31 and 34 closed and 12, 22, 26, 27 and 28 narrowed by what landed 2026-12-09 and 2026-12-10; gap 24: a board shape grows taller to fit its text and shrinks back to the height it was given, or keeps a height made shorter than its text until it is fitted again; gap 15: video triggers and actions, and a video fill's autoplay, loop and mute options; gap 23: a CMYK print PDF can name the profile of its conversion as its output intent (`outputIntent`, `--output-intent`, Embed CMYK profile); gap 24: a mind map node dragged onto another node or between two siblings moves there, with the target outlined (#2226); gap 24: bend points of your own on straight board connectors; gap 10: library analytics count variable modes: setting a library collection's mode on a layer, or pasting or duplicating content that sets it, inserts it, and Show usage (`library.usage` `modes`) lists the layers and files setting each mode with its insertions; gap 18: a save from another process, such as figcraft-cli or an agent, that a tab's unsaved edits keep out is announced once per save (#2280); gap 6: a plugin shows its own icon and tile colour in the Actions palette and Manage plugins (#3091); gap 24: "+" handles on mind map nodes (#2226); gap 24: plugin widgets on boards, as in design files; gap 24: washi tape on boards (W), dragged or clicked, with patterns, pictures and colours, lengthened from its ends, and a Crop image button for images on boards; gap 18: window places restored at the next start (session restore); gap 18: saved files refresh across desktop app instances, with bounded retries, local edits kept and conflicting saves refused (#1388, #1392); gap 7: an edit inside a layer whose shadows are cast from its outline redraws the edited layer only, and such a layer needs no layer of its own when the shadows blend normally; gap 7: the browser uploads only what an edit changed of the canvas image; gap 24: code blocks from the toolbar and the `` ` `` key, a language menu and width-only edge handles (#2237); gap 7: drop shadows of opaque shapes are cast from their outline, where they show, at the resolution their blur needs; gap 7: a clipping frame that takes in the whole pixmap costs no layer, mask or copy; gap 7: a patch goes into the kept canvas image row by row; gap 7: the browser build compiles the rasteriser for speed; gap 7: a moved point redraws its vector around it only; gap 24: mind maps from the toolbar and the keyboard (#2226); gap 24: code blocks, first step (`board.codeBlock`, `board.setLanguage`, #2237); gap 10: library analytics count insertions and detachments of styles and variables; gap 6: the browser build uses team libraries and plugin directories on a server; the local variables JSON carries the file's text styles (`textStyles` in `variable.export`, read back by `variable.import` with their variable bindings re-pointed; a file's own export leaves its text styles alone) (#2173); gap 7: a pan past the canvas image shows a coarse image of the area around the view on the desktop, not the bare page colour; gap 7: the strips a pan uncovers render in parallel bands; gap 7: the desktop refines a zoom's preview once the zoom has paused; gap 1: the `.fig` export writes vector region paints (#2302); gap 13: a boolean group's corner radius (#2222); gap 24: mind maps, first step: a first node with three children on curved branches, laid out again after every edit (`board.mindMap`, `board.mindMapAdd`, #2226); gap 10: library analytics list how many layers and files use each style and variable; the Controller menu names each button as PlayStation and Switch controllers do; gap 6: widgets draw lines and SVG pictures (plugin API 6); gap 7: text reads only the fallback fonts it draws with; a board connector's path can be reshaped by dragging its path handles (#1710); gap 10: library analytics count insertions and show insertions and detachments over time; gap 6: a widget opens its plugin's panel (plugin API 5), whose callbacks redraw it; the keyboard's Menu key opens the context menu, as Shift+F10 does; gap 14: a collection of this file extends, following its edits at once; colour picker review fixes for text undo, fitted sidebars, moving controls and gradient variables; gap 6: plugin widgets have hover styles; gap 7: the browser draws a zoom's full render a band at a time; `.fig` import keeps the file's saved line breaks while the text and its box are unedited (#1236); FigJam outer shape outlines and sticky body fallback beside author text (#1341, #1397); Arabic draft catalog; gap 7: the browser refines a zoom's preview once the zoom has paused; gap 17: branches in live sessions, branch history entries, the list-merge rows brought up to date; gap 6: plugin widgets take text input and a property menu (plugin API 4); gap 24: board templates and tables; gap 24: a shared timer and voting sessions; gap 24: the board dot grid, connector ends dragged to re-attach, curved connectors; egui/eframe 0.37 verified for gap 18; known gaps from the #1311 review in gaps 4, 14, 15 and 16; gap 16: measurements kept on the canvas, a read-only layers panel in Dev Mode; gap 24: boards and their tail; Dev Mode tail: import lines in layer trees, compare with versions, an inspect-only canvas; gap 5: reviewed Turkish, Czech and Indonesian drafts, the Japanese draft completed; reviewed Russian catalog and integer plurals; `.fig` export: instance sizes, variables with modes, shared styles, variable-width strokes; sharing with a join code; text box sizes measured against documents re-saved by other software; live sessions per document; .fig export checked by opening written files in other software; experimental .fig export; keyboard shortcut parity suite and bindings; Simplified Chinese draft catalog; Latin American Spanish overlay; prototyping tail: gamepad triggers, widgets in prototypes, mode lookups; plugin directory on figcraft-server; Japanese and Korean draft catalogs and CJK UI fonts; plugin widgets and the plugin panel tail; French, German and Brazilian Portuguese draft catalogs; cursor chat and spotlight in live sessions; layers and assets panels behaviour suite and fixes; vector multi-edit and edit tail; dev resources links; extended collections tail; branch version history and finer list merges; comments and version history behaviour suite and fixes; canvas navigation, guides and grids behaviour suite and fixes; `.fig` import: editable vector networks, more layer kinds, variable prototype actions; `.fig` import, best effort: gap 1 down to its tail; Windows QA pass: everyday workflows on Windows 11, eight fixes incl. unsaved work kept after a crash or a forced quit; Display P3: gamut warning and soft-proof (true P3 blocked upstream); several windows; localization layer with a draft Spanish catalog; hosting figcraft-server: wss in the desktop app, server releases, deployment guide; plugin panels and settings; canvas fixes: boolean hit testing on the result, group drags, frame outlines and slices; code connect; stretch and scatter brushes, pen pressure; text on a path and pattern fills; team libraries on the server and swap library; branches: create, update from main, review and merge; animated GIF fills and TIFF images; Open recent, outlines for the selection and mask outlines: menu breadth 100%; extended collections, variables import/export, gradient stop and variant bindings: gap 14 down to its tail; the 2026-10-17 landings: `.fig` import fidelity, budgets for large files, the import report, a `.fig` copy from Save as and paste from another design app (gap 1); menus, the Actions palette, editor fixes, Selection colors and smart-selection spacing (gap 4); catalog counts re-measured (gap 5); bounded canvas pan overscan) · **Target:** Figma Design (desktop app 126.10.7)

Every known shortfall against Figma, one entry each, ranked by how much it stops a Figma user from
doing real work in FigCraft. Agents: pick work from the top unless the owner says otherwise. The
numbers behind the ranking are in [`target-app-parity.md`](target-app-parity.md). Hours are one
Opus 5.5 agent working sequentially, tests included, calibrated as described there. "Estimated"
everywhere unless marked measured.

## Ranked

No alpha blockers: the alpha gate in [`roadmap.md`](roadmap.md#alpha-gate) passes. Beta blockers are marked.

| # | Gap | Kind | Hours | Doc |
|---|---|---|---|---|
| 1 | `.fig` files: best-effort import with editable vector networks and stand-ins for non-design layers landed, then (2026-10-17) more fidelity on synthetic files, budgets for large files, an import report and paste from another design app; an experimental export, also as a copy from Save as (round trips through our own importer; written files opened in other software, where layers, fills, gradients, strokes, shadows, vectors, components and text draw as in FigCraft, instances keep their size and variables with modes and colour styles come across); real-file checks and the small tail left (**beta blocker** until checked on real files, gap 3) | File format | 5–10 | [file-format-parity](file-format-parity.md) |
| 2 | Multiplayer and sharing are a preview, without accounts (**beta blocker**) | Feature | 42–84 | [collaboration-parity](collaboration-parity.md) |
| 3 | No representative corpus checked against real Figma files | Fidelity | 15–30 | [target-app-parity](target-app-parity.md) |
| 4 | Interaction fidelity not compared tool by tool | UI/UX | 40–60 | [ui-parity](ui-parity.md) |
| 5 | Localization: English, reviewed Russian and Turkish, plus unreviewed Spanish (and Latin American Spanish), French, German, Brazilian Portuguese, Japanese, Korean, Simplified Chinese, Indonesian and Czech drafts; Turkish and Swedish catalogs; Arabic draft: 2,508 entries, native review and the rest of the mirroring pending (the window, Design rows and layers mirror) | Localization | 29–51 | [localization-parity](localization-parity.md) |
| 6 | Plugins: widgets without timers, a self-hosted directory but no public catalogue; Figma's plugins don't run | Ecosystem | 6–22 | [target-app-parity](target-app-parity.md) |
| 7 | CPU canvas where Figma uses the GPU | Hardware/performance | 30–60 | [hardware-parity](hardware-parity.md) |
| 8 | Platform QA: Linux and the browser left (Windows pass done 2026-10-11) | Stability/platforms | 10–20 | [hardware-parity](hardware-parity.md) |
| 9 | Figma Draw: none left (pen pressure on X11, Wayland and macOS landed 2026-12-09, #3365) | Feature | — | [target-app-parity](target-app-parity.md) |
| 10 | Team libraries: no team-wide lists or accounts | Feature | 4–8 | [components-parity](components-parity.md) |
| 11 | Spell check | Feature | 4–8 | [target-app-parity](target-app-parity.md) |
| 12 | Video fills: HEVC video, sound, the play, scrub and timestamp controls (MP4, MOV, AV1, VP9 and VP8 WebM, playback options and HEIC landed) | File format | 2–4 | [file-format-parity](file-format-parity.md) |
| 13 | Vector tail: none left (boolean hit testing on the result landed 2026-10-11) | Feature | — | [target-app-parity](target-app-parity.md) |
| 14 | Variables: extended collections checked on real libraries (the tail landed 2026-10-12) | Feature | 0–1 | [components-parity](components-parity.md) |
| 15 | Prototyping: media triggers and actions; controllers on macOS, Linux and FreeBSD (controller buttons on key/gamepad triggers, widgets in prototypes landed) | Feature | 2–5 | [prototyping-parity](prototyping-parity.md) |
| 16 | Dev Mode: renaming the file in Dev Mode to check; the editor extension is left to the MCP server (publishing mappings from the code repository landed 2026-10-30) | Feature | 1–2 | [dev-mode-parity](dev-mode-parity.md) |
| 17 | Branching: text runs merged whole, branch version history stays local (shared branches in live sessions landed 2026-11-26; live branches, export settings and guides item by item, and history entries for creation and updates landed 2026-10-24) | Feature | 1–2 | [collaboration-parity](collaboration-parity.md) |
| 18 | Display P3 on screen: blocked upstream (egui-wgpu picks an 8-bit sRGB surface); gamut warning and soft-proof sRGB landed, as did several windows | Hardware | 4–8 | [hardware-parity](hardware-parity.md) |
| 19 | AI features (with the agent and one-click tools found 2026-12-10) | AI | 36–70 | [target-app-parity](target-app-parity.md) |
| 20 | Mobile apps (view, mirror, comment, and board editing by touch) | Platforms | 24–48 | [hardware-parity](hardware-parity.md) |
| 21 | Menu items without a command: none left (landed 2026-10-11) | Feature | — | [parity-checklist](parity-checklist.md) |
| 22 | Screen readers never run with a person; the browser has no accessibility tree (every desktop window publishes one since 2026-12-10, #3455) | UI/UX | 3–6 | [ui-parity](ui-parity.md) |
| 23 | CMYK output intent for print PDFs: landed 2026-12-06 with FigCraft's own profile of its conversion; a print shop's press profile stays theirs to apply | File format | — | [file-format-parity](file-format-parity.md) |
| 24 | Boards: the whiteboard tail (templates, tables, `.jam`, sorting, CSV and PDF in, mentions…) | Feature | 32–64 | [boards-parity](boards-parity.md) |
| 25 | Checking designs against the design system: none left (`variable.suggest` and the Check designs window landed 2026-12-10, #3459, #3466) | Feature | — | [components-parity](components-parity.md) |
| 26 | Code in UIKit views (M6; Android view XML landed 2026-12-10, #3454) | Feature | 2–3 | [dev-mode-parity](dev-mode-parity.md) |
| 27 | Embedding: tried end to end in a browser across two origins (embed codes for files, frames and prototypes landed 2026-12-10, #3464) | QA | 0–1 | [collaboration-parity](collaboration-parity.md) |
| 28 | Passwords on share links (M9; expiry landed 2026-12-10, #3463) | Feature | 1–3 | [collaboration-parity](collaboration-parity.md) |
| 29 | 3D rotation of layers (M4) | Feature | 6–12 | [target-app-parity](target-app-parity.md) |
| 30 | Shaders written as code: none left (code, parameters, time and pointer in the presenter, library styles landed 2026-12-10, #3453, #3467, #3469) | Feature | — | [target-app-parity](target-app-parity.md) |
| 31 | Design-language documents: none left (Markdown document layers, links to layers and variables, agents reading them landed 2026-12-10, #3465, #3472, #3475) | Feature | — | [components-parity](components-parity.md) |
| 32 | Live code on the canvas (M6, **owner decision**) | Feature | 20–40 | [dev-mode-parity](dev-mode-parity.md) |
| 33 | Timeline audio and text animated by character, word or line (M5) | Feature | 5–10 | [prototyping-parity](prototyping-parity.md) |
| 34 | Saved animation styles: none left (styles and the picker with playing previews landed 2026-12-10, #3460, #3468) | Feature | — | [prototyping-parity](prototyping-parity.md) |
| 35 | Editing in bulk and finding: align each to its parent, match preview, paste into several frames, multi-edit text and variants, find across pages, frame "+" (M1) | Feature | 10–18 | [ui-parity](ui-parity.md) |
| 36 | Typography details: the rest of the OpenType features and font picker filters (M4) | Feature | 3–5 | [target-app-parity](target-app-parity.md) |
| 37 | Images, colour and export details: contrast category and fix, crop presets, placing several images, fills hidden from exports, Copy as native code (M4, M6) | Feature | 6–10 | [target-app-parity](target-app-parity.md) |
| 38 | Drawing tools tail: repeat transforms, custom brushes, brush direction, dynamic strokes, style pickup, split vector (M4) | Feature | 12–20 | [target-app-parity](target-app-parity.md) |
| 39 | Accessibility, preferences and the window: enhanced contrast, used shortcuts, spotlight follow, tab groups, board keyboard placement and reading order, alt text (M7, M8) | UI/UX | 10–16 | [ui-parity](ui-parity.md) |
| 40 | Libraries and components tail: per-asset updates, documentation links, slot settings, a design-system map, library guidelines, a built-in kit (M3) | Feature | 14–24 | [components-parity](components-parity.md) |
| 41 | Prototyping tail: motion variables, interactions in generated code, new device presets (M5, M6) | Feature | 6–10 | [prototyping-parity](prototyping-parity.md) |
| 42 | Comments, branches and sharing tail: attachments, branch reviews, copy restriction, prototype-only links, the embed message interface (M9) | Feature | 10–18 | [collaboration-parity](collaboration-parity.md) |
| 43 | An HTTP interface and webhooks on the server (M9) | Feature | 12–20 | [collaboration-parity](collaboration-parity.md) |
| 44 | Plugin API tail: code-generation plugins, relaunch buttons, selection events, a plugin console (M11) | Ecosystem | 8–14 | [target-app-parity](target-app-parity.md) |
| 45 | Capturing a web page as layers (M6, **owner decision**) | Feature | 10–20 | [file-format-parity](file-format-parity.md) |
| 46 | Confined file access: residual platform limits of the anchored writer (races needing kernel primitives, UNC pathname operations, Windows ACLs on recovery copies, write-only root registration) | Stability/platforms | 16–32 | [target-app-parity](target-app-parity.md) |

## Entries

### 1. `.fig` files: the import's tail
- **Landed (2026-10-11):** `.fig` files open (best effort): the zip, its deflate/zstd chunks and the kiwi schema are decoded generically and mapped by field name onto the REST importer, so pages, the layer tree, geometry, paints (styles resolved), strokes, effects, text with styled runs, vectors, auto layout (grid included), constraints, components, sets, instances (expanded from their main with overrides, derived layout and property values), styles, variables with modes and bindings, prototyping and image fills from the archive come across; anything else is a warning (`crates/format/src/fig`). Then (2026-10-11): vectors open as editable vector networks (per-point corner radius, handle mirroring, end caps; outlines when the network blob is missing or damaged), sticky notes, shapes with text, connectors, tables, code blocks, slides and similar layers import as the closest frames, text layers and vectors with a warning, and set-variable, set-variable-mode and conditional prototype actions come across. `file.open`,
  `file.import`, drag and drop, the CLI and MCP's `open_file` read `.fig`; the file is never saved
  over.
- **Landed (2026-10-12):** an experimental export: `file.export {format: "fig"}`, File ▸ Export… ▸
  .fig (experimental), `figcraft-cli export --format fig` and MCP's `export` write the whole document
  with a kiwi encoder mirroring the decoder and a schema of the fields written: the layer tree,
  geometry, paints with image bytes, strokes, effects, text with styled runs, vector networks, auto
  layout, constraints, components, sets, instances with their overrides and property values, and
  prototype interactions; shared style links, variables, comments, Dev Mode data and the rest are
  left out with a warning ([file-format-parity](file-format-parity.md#export-to-fig-experimental)).
  The import gained ellipse arcs, boolean operation types and component set descriptions. Then
  (2026-10-12): written files were checked by opening them in other software: layers, fills,
  gradients, strokes, shadows, vectors, components and text draw as in FigCraft, after the export
  learned to say that the document and its pages are visible and opaque, to number its schema as
  the format does, to write outlines, text settings, standard font style names and line height
  units. Then (2026-10-13): instances keep their own size (an override addressed by the main's id,
  derived data for their layers, a scale factor), variables with modes and bindings, shared styles
  and variable-width strokes are written and read back; checked there: resized and scaled instances keep their size and lay their layers out for it, variables with their modes and colour bindings resolve there (a frame set to another mode shows that mode's colours, also inside instances), colour, text, effect and grid styles are listed, and variable-width strokes that are the same on both sides of the path draw with their width; number, string and boolean bindings and bindings on effects, layout guides and gradient stops come across as the values they give but did not show as bound there (their entries now also name the layer field they set, not yet checked there), and strokes wider on one side of the path are written as filled outlines, no longer editable strokes there (the stroke itself is kept as plugin data and our own import puts it back; not yet checked there),
  like effects such as glass and noise, images and prototype interactions.
- **Landed (2026-10-17, community batches #727 and #728, then #745):** the import keeps an
  instance's own identity and the cached copies of library components a file carries, applies
  instance overrides by key and order, lets local text values and instance overrides win over a
  shared text style, and reads grid track sizes (fixed, content-sized and fill), slot content,
  labels of connectors saved with their drawn path (text and background, as a static snapshot:
  the ends aren't live), skip ink, paragraph options and hanging lists, list start numbers,
  vertical trim, per-point stroke joins, editable text on a path, image adjustments (the tint
  sign shared with the REST import) and images carried in the file's message; layers inside
  instances keep their own size and resizing as overrides (#731), and auto layout and text that
  record no sizing hug (#732). Large files open within budgets set from the file's own size (one
  value per compressed byte, 20M–128M values, lower ceilings on 32-bit targets; a 15.4 MB
  synthetic file with 300,000 layers opens whole). After a `.fig`, REST JSON or SVG import an
  import report lists what was left out or changed (translated where the catalog has the note;
  `file.open {data}` returns a `summary`), and imported file bytes stay out of the command
  journal. File ▸ Save as… to a `.fig` name writes an export copy and the document keeps its
  `.figcraft` path. Layers copied from another design app paste (`edit.pasteDesignLayers`, and
  Cmd/Ctrl+V when the clipboard's HTML holds a `.fig` canvas): read like a `.fig` file, with its
  warnings, size-checked (256 MB) before decoding. On desktop, the paste can restore missing
  fills from signed image links on the clipboard. A read-only token in Preferences → Clipboard
  images also supports copies with expired or absent links. The paste reports unresolved fills.
- **Fixed (2026-10-26, #1341):** generated FigJam sticky notes and shapes with text keep their
  background, text, typography, text paint and saved child bounds, including sticky author lines,
  as editable frame children. Synthetic fixtures cover generated records, missing bounds,
  unsupported versions, saved vector networks without geometry paths, outer fill/stroke outlines
  when generated geometry is damaged, outer body-text fallback beside a surviving author and
  layer budgets; the issue sample was checked locally only. Native
  board metadata and direct `.jam` opening (#1342) remain separate work.
- **Landed (2026-10-26):** `.fig` import reads vector-region fill stacks; vector editing and path
  operations retain them with their source paint coordinates. `.fig` export writes them since
  2026-11-12 (#2302); a region's kept paint frame is left out, with a warning. Evidence: `crates/format/src/fig/tail_tests.rs`, `crates/engine/src/shapebuilder_region_paints_tests.rs`.
- **Fixed (2026-11-28):** a connector label without a saved snapshot sits on a white, fully
  rounded stand-in pill (padded by half the font size across and a quarter down, sized from an
  estimate of the text's width), no longer bare on the line; at the layer budget the rest stay
  bare and the warning says so. Table cells are put back on their table's grid: offsets within
  2 px share a row or column, so a cell without a size or a pixel off its neighbour takes its
  track and no two cells overlap (fills, strokes and text kept, the text keeps its inset); a table
  whose grid can't be told (rotated or non-finite cells, two cells in one slot, over 4,096 cells or
  512 tracks) keeps its saved bounds with a warning. The grid comes from cell geometry only: no
  row or column fields of the file are read. Both are FigCraft-side passes over the mapped JSON
  (`crates/format/src/fig/map.rs`); the shared mapper in craft-libs is unchanged. Vector-region
  style and variable links were already resolved, falling back to the region's own paint
  (`tail_tests::vector_region_*`). Evidence: `tail_tests::table_cells_*`,
  `tail_tests::a_labelled_connector_without_a_snapshot_keeps_its_label`.
- **Fixed (2026-10-29, #1236):** imported text keeps the line breaks the file saved with it
  (`derivedTextData`), so a font whose advances differ slightly from the file's (another build
  of the family, a stand-in) no longer wraps a word early or splits one in a narrow box. The
  breaks hold only while the box width and everything that moves a break (characters, fonts,
  sizes, spacing, case, axes, features, lists, paragraph settings) are as saved, and are given up
  where a line would come out more than 3% (+1 px) wider than its box in the text's own installed
  font. Where the font isn't installed and a stand-in draws it, the breaks hold however wide the
  stand-in sets them, a line wider than its box condensed to fit it (#2030): before, a wider stand-in rewrapped the text into more lines, which a
  truncating box cut with an ellipsis and which moved the layers around it. Auto-size text with
  truncation on but no line limit also stays auto-size on import instead of becoming a fixed
  truncating box. The line breaker itself
  was checked and left as is: trailing spaces and the letter spacing after a line's last glyph
  already stay out of the fit test, box widths aren't rounded and the fit tolerance is 1e-6 px,
  so the differences come from the fonts' advances. Evidence:
  `crates/text/src/saved_breaks_tests.rs`, `crates/format/src/fig/text_wrap_tests.rs`; not
  checked on real files.
- **Missing:** the background of connector labels without a saved snapshot (the label is kept,
  centred on its line), table cells beyond their own layers, live region
  style/variable links, variables
  bound to fields the editor can't bind and video fills aren't read; text lays out again with
  local fonts (an unedited text keeps the file's line breaks, but glyph positions, line widths
  and heights come from the fonts at hand, and an edited one wraps by them), and the saved breaks
  were never compared with real files. Beyond the local FigJam regression check for #1341, there is no real-world corpus (gap 3): the 2026-10-17
  changes were tested on files built in code, and paste from another design app on clipboard HTML
  made from our own export, never on a real clipboard. The export was checked in other software
  on our example documents and small test files only.
- **Evidence:** fixtures generated in code (`crates/format/src/fig/tests.rs` and `tail_tests.rs`: kiwi
  round trips, every mapped feature, vector network blobs, truncation, bit flips and junk never panic); `crates/engine/src/fig_import_tests.rs`.
  2026-10-17: `crates/format/src/fig/{connector_label,slot,source_identity,text_style,text_list,text_paragraph,text_path,text_skip_ink,image_filter,auto_layout_sizing}_tests.rs`,
  `map_connector_snapshot_budget_tests.rs`, `crates/engine/src/{save_format,design_paste,instance_resizing}_tests.rs`,
  `crates/ui-egui/src/{import_report,save_as}_tests.rs`.
  Export: 60 generated documents round trip through the importer layer by layer, written files
  decode with the generic decoder and list parents first, the encoder agrees with the decoder,
  junk documents never panic (`crates/format/src/fig/export_tests.rs`,
  `crates/engine/src/fig_export_tests.rs`).
- **Impact:** existing work can be brought across, but only real files will show how much of it.
- **Estimate:** 5–10 h for the read tail (real-file fixes, table cells, connectors without a saved path); checking the export against real files a further 5–15 h (with gap 3). Unchanged on 2026-10-17: most of the read tail is real-file fixes, which nothing has measured yet.

### 2. Multiplayer and sharing are a preview, without accounts
- **Missing:** accounts, teams and projects, per-person permissions, audio,
  shared comments and version history. Comments and versions are local to the file.
- **Evidence:** the core landed in #103 (`crates/collab`: client-scoped ids, change sets, server
  ordering and validation, client reconciliation, binary messages, randomized convergence tests over
  real commands), and live sessions run over the network (`crates/collab-net`: hosting from the
  app, invite links that open the app, document sync between apps, live cursors, selections,
  text carets, avatars and follow, cursor chat and spotlight, and the browser build joins) with per-person undo, refused
  edits rolled back with a reason, reconnects that resume and send what was made offline, and
  styles, variables and comments that several people create at once all kept; sessions are per
  document (each open file has its own or none, several at once, closing a file ends only its
  own); files are shared with a short join code (online through the server in Preferences, or on
  the local network with a code that carries the host's address) and joined by typing it; the app
  remembers the files it put online and lists them on the home screen (open again as owner, stop
  and start sharing, rename, remove, forget), per computer; a standalone
  `figcraft-server` keeps many files (snapshot plus log, compacted; restarts lose nothing
  confirmed), takes files published from the app and hands out share links that let people edit
  or only view; the desktop app and the browser reach it over `wss://` through a TLS reverse
  proxy, and releases ship it with a deployment guide (`docs/server.md`); server message limits
  follow `max_file_mb`, so files above 64 MiB publish and open (#705), a damaged generation field
  no longer drops a log's flushed edits (#687), and the browser build joins from a `#join=` link
  (#712: unit-tested, not run in a browser). But there are no accounts (a link is the access)
  (`docs/collab-protocol.md`).
- **Impact:** Figma's defining feature; most teams use it every day. Solo designers can work
  without it.
- **Estimate:** 42–84 h: accounts, teams and per-person permissions, shared comments and versions
  (numbers from before the server landed; re-measured next).

### 3. No representative corpus checked against real Figma files
- **Missing:** a corpus of real documents (design systems, app screens, prototypes) imported and
  compared with Figma's own PNG/SVG/PDF exports.
- **Evidence:** every corpus in the repo is synthetic (`crates/svg/tests/corpus`, the synthetic
  design system in `crates/engine/src/content/synthetic_ds.rs`). Scores were self-graded by the agents that
  built the features.
- **Impact:** unknown fidelity in auto layout sizing, text metrics, effects and component
  resolution on real files; the numbers in this repo can't be trusted beyond "estimated" until it
  exists.
- **Local regression check (2026-10-26):** the public FigJam issue sample in #1341 was read
  locally to check its generated backgrounds, text and author lines. It is not committed and
  does not establish representative design-file fidelity.
- **Measured so far:** text box sizes and auto layout results of our own example documents,
  against the same documents re-saved by other software (which lays text out again). Three text
  rules explained every difference and are applied (whole-pixel line heights, advances on a
  1024-per-em grid, letter spacing between glyphs only): all 230 self-sizing text boxes in 7
  documents now come out to the pixel (24 of 131 before, in the design-system example), and 208 of
  its 231 other layers match in size and position (115 before). The other 23 hang on one grid
  auto layout frame whose row positions came back as written while its cells got shorter. One font
  family (Inter), left-aligned text; real files, other fonts, effects and component resolution are
  still unmeasured (`crates/text/src/metrics_tests.rs`, and a local check over such documents in
  `crates/engine/src/text_metrics_local_tests.rs`).
- **Harness (2026-11-28):** `crates/format/src/fig/fidelity.rs` compares two documents layer by
  layer (layer counts, box L∞ error, text, fill, stroke and opacity match rates, warnings) and two
  renders pixel by pixel (SSD, RMSE, PSNR, luminance SSIM, channels past a tolerance), printing
  JSON and a Markdown scorecard. A built-in corpus (components, instances, auto layout, text runs,
  vectors with regions, connectors with and without snapshots, a table with cells, generated
  documents with effects) round-trips through `.fig` with every layer matched and no new
  warnings, and a rendered scene comes back pixel for pixel (`fidelity_tests`,
  `crates/render/src/fig_round_trip_tests.rs`). `FIGCRAFT_FIG_CORPUS=<dir> cargo test -p
  figcraft-format real_fig_corpus -- --ignored --nocapture` measures a local folder of real files
  the same way; it has not been run on real files yet, so this gap stays open.
- **Estimate:** 15–30 h once `.fig` or REST import of real files is available; needs files whose
  licence allows use (owner to supply or approve; never committed if not redistributable).

### 4. Interaction fidelity not compared tool by tool
- **Missing:** a side-by-side pass of every tool and panel: cursors, modifier keys while dragging,
  hover states, popovers, menus, snapping thresholds.
- **Landed (2026-10-11):** behaviour suites written from the public documentation for auto layout,
  selection and transform, text, and canvas navigation with rulers, guides, layout grids, outline
  mode and measuring, then (2026-10-12) comments and version history, and the layers and Assets
  panels (`crates/engine/src/*_behaviour_tests.rs`, `crates/ui-egui/src/layers_behaviour_tests.rs`),
  each with its fixes; then keyboard shortcuts per platform (`shortcut_parity_tests.rs`: 129
  documented rows, now 128 bound, 1 moved off a documented conflict, none missing, 58 undocumented
  bindings pinned), with 16 rows newly bound, Control suspending snapping on macOS and shifted
  symbols on other keyboard layouts; then the everyday partials of
  [`ui-parity.md`](ui-parity.md): number fields, outline mode's options, Hide when publishing, a
  cursor for every tool and modifier, panel widths, dark pages (`field_tests`, `cursor_tests`,
  `cursors_tests`, `outline_options_tests`, `hide_publishing_tests`, `panel_width_tests`,
  `theme_pages_tests`).
- **Landed (2026-10-17, community batches #733, #735, #736 and #729):** submenus open after a
  short hover, keep their place while the pointer heads for them (a safe triangle) and reopen
  closed (`menu_aim_tests`; timings tuned by feel, not measured); the Actions palette has tabs,
  ranked search over every command, a keyboard highlight and recents (`palette_tests`); menu items
  that need a value ask for it; live font preview on hover; the colour picker opens on a new fill
  or stroke; Shift-drag on a selected layer moves the selection; a double-click near a thin stroke
  enters vector edit; points dropped on a point merge; a draggable divider between Pages and
  Layers; Paste over and Paste properties from the keyboard; then (#753) Selection colors for mixed
  selections and smart-selection spacing fields, canvas handles and reorder rings. Each was checked in the app (on
  Windows; the submenus by their author), none side by side with Figma, none on macOS.
- **Evidence:** ROADMAP item 7 ("Left: tool by tool, panel by panel against the incumbent").
- **Impact:** Figma users notice the feel within minutes; it decides whether they stay.
- **Estimate:** 40–60 h. Detail in [`ui-parity.md`](ui-parity.md).

### 5. Localization: English, reviewed Russian and Turkish, plus unreviewed drafts
- **Missing:** native reviews of the Spanish, French, German, Brazilian Portuguese, Japanese,
  Korean, Simplified Chinese, Traditional Chinese, Indonesian and Czech drafts and the Latin
  American Spanish overlay, the strings added since each catalog was drafted (1–5% of each), the
  Arabic draft's native review and the rest of its mirroring (the Assets panel, Dev Mode, the
  toolbar, the tab bar and the home screen; the window mirrors since 2026-10-31, the Design
  panel's rows and the layers since 2026-11-18), localized engine
  messages and number formatting; CJK UI text on the web without the craft-fonts CJK build.
- **Evidence (measured from source):** the layer landed 2026-10-11: catalogs in
  `crates/ui-egui/locales/` (measured 2026-11-03: 1,975 UI keys plus 641 command labels and 31
  menu wordings, 2,647 entries), Preferences ▸ Language, `pref.language`; `en.toml` is complete,
  Spanish is held to completeness by the check, and the French, German, Brazilian Portuguese,
  Japanese, Korean, Simplified Chinese and Traditional Chinese machine drafts cover 95–100%
  (the Traditional Chinese draft covers all 2,647 entries; strings added since the other drafts
  were written show English), with `es-419.toml` a Latin American overlay listing only what
  differs from Spanish. Russian (reviewed and approved by VanTan, one/few/many integer plurals)
  covers 98.8%; Indonesian and Czech drafts, a Turkish catalog whose header says a native speaker
  reviewed it, and a Swedish catalog (with its command labels since 2026-10-17) cover 98.7–99.6% ([localization-parity](localization-parity.md#languages)).
  Hindi and Vietnamese drafts exist (100%); catalogs for Italian, Dutch, Polish, Finnish, Hebrew,
  Georgian, Tamil, Bengali, Thai and Bosnian are in `crates/ui-egui/locales/` too, and the
  localization table doesn't list all of them yet. The reference tool ships English, Japanese,
  Korean, French, German, Spanish (Spain and Latin America) and Brazilian Portuguese: FigCraft has
  a catalog for each.
  CJK UI text uses an installed CJK face the desktop app loads when something on screen needs it
  (`crates/ui-egui/src/cjk.rs`). Engine error messages and Dev Mode values stay English.
- **Impact:** non-English designers get machine drafts nobody has reviewed yet, and English
  errors.
- **Estimate:** 3–7 h per language plus native review, 4–6 h for engine messages and numbers;
  29–51 h for the key languages left and the drafts' follow-ups (kept on 2026-10-17: the
  Indonesian draft takes 2–3 h off, about what bringing the drafts that slipped to 95% back to
  every string adds). Detail in
  [`localization-parity.md`](localization-parity.md); how to add one in
  [`translating.md`](translating.md).

### 6. Plugins: widgets without timers, a self-hosted directory but no public catalogue; Figma's plugins don't run
- **Landed (#101):** sandboxed WebAssembly plugins (wasmi, metered, memory cap, no WASI, also in
  the browser) acting through the command registry, one undo step per run, manifest permissions,
  Plugins menu, Run last plugin, Manage plugins, `plugin.*` commands, a Rust SDK and two examples
  ([`plugins.md`](plugins.md)). Plugin panels and settings (ABI v2, 2026-10-11): a plugin shows a
  panel of fields and buttons drawn with FigCraft's widgets and is called back for each button or
  changed value (one undo step per callback, same sandbox limits), driven headless with
  `plugin.ui` / `plugin.event` / `plugin.close`; per-plugin settings kept with the preferences.
  Widgets (plugin API 3, 2026-10-12): a plugin draws a layer of its own on the canvas (Plugins ▸
  Widgets, `widget.insert`), validated and built with locked layers inside, called back for clicks
  on the parts it names (one undo step each, a fresh metered sandbox, the state kept in the layer
  so it saves, copies, undoes, exports and syncs), `widget.click` / `widget.list` for agents, a
  Counter example; panels of several plugins side by side; the colour picker on plugin colour
  fields. A plugin directory on `figcraft-server` (2026-10-12): bundles published with the server
  key and checked in full (`figcraft-cli plugin publish`), browsed, installed after a permissions
  confirmation and updated from Plugins ▸ Manage plugins ▸ Browse, downloads checked against their
  SHA-256, `plugin.directory.*` for scripts and MCP, moderation with `figcraft-server plugins`.
  Widget fields and property menus (plugin API 4, 2026-10-24): a widget's text layer can be an
  editable field, edited on the canvas with a double-click like any text or with `widget.setText`
  (the value, cleaned and capped, goes into the widget's state and the plugin redraws; one undo
  step), and a widget can carry a property menu of actions, toggles and colour choices, shown in a
  small bar while it's selected and driven with `widget.menu`; the Counter example uses both.
  Widget hover styles (2026-10-30): a widget layer's `hover` (fill, stroke, opacity, a text's
  colour) shows while the pointer is over it on the canvas, as a live preview that is never saved
  or synced and that any command ends (`widget.hover` for agents); the Counter's buttons darken.
  Sliders (2026-10-30): a panel control or command parameter of type `slider` (a number between
  its `min` and `max`) is drawn as a slider with its value beside it; the plugin is called back
  once, when the drag ends.
  Panel images (2026-10-30): an `image` control shows a picture the plugin carries (base64, at most
  256 KB and 4,096 pixels on a side), as wide as a field at most, named by its label.
  Widgets open panels (plugin API 5, 2026-10-30): a widget's callback can show its plugin's panel,
  whose callbacks get the widget's id and state and redraw it, one undo step each.
  Lines and SVG (plugin API 6, 2026-10-31): a widget layer can be a `line` or an `svg`, whose
  picture comes in as locked layers, scaled to fit a size.
  Docked panels and shipped libraries (#2752, 2026-12-01): a panel can dock in the left sidebar,
  and a plugin can enable the `.figcraft` libraries it ships in its `assets` folder
  (`permissions.libraries`, plugin API 8), so it can place their components in any file.
  Reading the web (#1883, 2026-12-02): a plugin can read the exact hosts its manifest names
  (`permissions.network`, plugin API 9) over HTTPS with `GET` or `HEAD`, through FigCraft, after
  the user approves them on import.
  Reading images (#2944, 2026-12-03): `image.data` returns an image the document holds as its
  original bytes, so a read-only plugin can inspect or re-encode images itself.
- **Missing:** a public catalogue and Community files, publisher accounts and signatures, ratings
  and install counts, background update checks, keeping plugins installed in the browser past the
  page (the directory works there since 2026-10-31); widgets have no
  timers. Figma's own plugins are JavaScript against
  Figma's plugin API and don't run.
- **Impact:** teams that depend on specific Figma plugins (icons, content, accessibility checks)
  can't bring them. FigCraft's CLI, control channel and MCP server cover agent automation better
  than Figma does.
- **Estimate:** 6–22 h for the missing pieces of FigCraft's own API. Running Figma's plugins
  needs a JS engine and an API shim: **owner decision needed**.

### 7. CPU canvas where Figma uses the GPU
- **Missing:** GPU rendering of the canvas. FigCraft renders with tiny-skia on the CPU (banded,
  parallel, retained) and shows the image through wgpu. A new zoom can't reuse the retained
  image; when renders from scratch take a frame or more, the whole view is previewed with a
  sixteenth of the pixels first, then refined. With no measure to go by (the first render, another
  page, a zoom after quick renders), a watchdog thread previews any such render still running
  after 12 ms (desktop only; the browser renders inline).
- **Landed (2026-11-29):** an edit inside a layer whose shadows are cast from its outline redraws
  the edited layer only, and such a layer needs no layer of its own (#2734). An ancestor with a
  visible effect added its whole painted area to what an edit redraws; close up that is the view,
  so every frame of a drag inside a card with a drop shadow was a full render. A shadow cast from
  the outline doesn't change with what the children paint, so such an ancestor adds nothing; and
  when shadows that blend normally are its only effect, they go onto the pixmap and the layer
  over them, without the copy of the view it drew into (nor the shadows, where its own filled box
  takes in the pixmap, save one set to show behind the layer). A shadow with another blend mode
  keeps the layer, where #2533 groups it with the others.
  `zoomed_card_timings` (release, one thread, 4112 × 2292): a frame after an edit 113 → 19 ms
  (full → partial), 8 bands 116 → 80 ms, the slowest band 15 → 11 ms.
- **Landed (2026-11-24):** the browser's canvas uploads only what an edit changed of its image.
  Every finished render was converted to a texture image and uploaded whole: after an edit that
  redrew a part of the view, all of the view and its margin again, every frame of a drag (37 MB
  for a 4112 × 2292 view). The retained renderer says where a patched image differs from the one
  before (`Retained::patched`; nothing after a full render or a pan, which moves every pixel),
  the browser's worker numbers its images and is told which one the canvas's texture holds, and
  a render that only patches that image hands over the patches, put on the texture in place. The
  desktop's render thread hands over whole images, as before.
- **Landed (2026-11-24):** a moved point redraws its vector around it only. A point dragged in the
  vector editor changed the vector, so its whole box was drawn again; zoomed to the vector, as the
  editor does, that is most of the view, past the share a patch may cover (60%), and every frame of
  the drag was a full render. A vector that differs only in where its points and handles are now
  redraws the segments that moved and their neighbours (whose joins and rounded corners follow
  them), as far out as its stroke reaches: 41,866 of a view's 328,801 pixels for a point of a
  filled twelve-tooth zigzag that fills the view (`a_moved_point_redraws_the_vector_around_it_only`).
  Dashes, width profiles, brushes, gradients and images, effects, masks and open filled paths
  depend on the whole outline: those vectors are drawn again whole.
- **Landed (2026-11-24):** a patch goes into the kept image row by row. A re-rendered area was
  cut out of its render into a pixmap of its own and that drawn onto the kept image: two more
  passes over it, which for simple content took far longer than rendering it. A 4.7 megapixel
  patch of two flat fills (a 4112 × 2292 view, release, one thread): 16.9 → 2.8 ms a frame.
- **Landed (2026-11-24):** a clipping frame that takes in the whole pixmap costs no layer, mask
  or copy there. Close up, the view (or the band or patch of it being drawn) lies inside its
  clipping frames; each still copied the pixmap, filled a mask for it and put the copy back
  through the mask pixel by pixel, because a frame with an edge off screen on a fraction of a
  pixel never took the whole-pixel path. A clip that takes in the whole pixmap now draws its
  children as they are, edges at or past the pixmap's count as whole, and rows of a mask that are
  all in or all out are copied or kept in one piece. A view inside four nested clipping frames
  at 1,933% on a 2× display (4112 × 2292 device pixels, release, one thread): 119 → 87 ms, a band
  of it 18 → 12 ms.
- **Landed (2026-11-29):** a gradient whose stops are all opaque counts as an opaque paint for
  the entry below (#2736), so a soft shadow under a gradient-filled frame is cast from its
  outline too. `zoomed_card_timings` with the card filled with such a gradient (release, one
  thread, 4112 × 2292): 8 bands 3,950 → 130 ms, the slowest band 516 → 17 ms.
- **Landed (2026-11-24):** a drop shadow of a shape or frame with opaque paints is cast from its
  outline: drawn only where it shows on the pixmap, and a blur of 8 device pixels or more is drawn
  smaller, blurred and scaled back up, on a grid that follows the shape (bands, patches and whole
  views draw the same shadow). A frame that doesn't clip counts while its children stay inside its
  box. The shadow was blurred at full resolution from a copy of the layer that reached past the
  pixmap by the shadow's reach (1,392 pixels each way for a 16 px blur at 1,933% on a 2× display),
  once for every band of a full render: 17.4 s for one render of the mobile app template's trail
  card in the browser (0.18.1, 4112 × 2292 device pixels). `zoomed_card_timings` (release, one
  thread, that view): 8 bands 4,576 → 152 ms, the slowest band 598 → 21 ms. Layers that aren't
  their outline (see-through fills, groups, children past the box, layer blurs) cast from their
  pixels as before, and are as slow close up.
- **Landed (2026-10-29):** the browser draws a zoom's full render a band at a time (`Retained::begin`,
  `Steps`; at least a band a frame and at most eight bands, so a frame draws a part of the render
  where it drew the whole of it: 0.7–1.4 s where the render took 3.7–4.0 s in the measurement of
  #1496), so input is handled while it draws: a pan or an edit meanwhile is patched into
  the render once drawn (or it is drawn again, the first shown till then), a zoom drops it. Bands
  overlap by what background blurs read, as the desktop's parallel bands do, and the bands together
  take longer than one render (each repeats its overlap and some per-band work).
- **Landed (2026-10-30):** text reads only the fallback fonts it draws with. Each fallback family
  (`FALLBACK_FAMILIES`, for the characters a run's own font lacks) reads the face nearest the
  run's style, not every face it has; families naming the faces of one file (Noto Sans CJK SC and
  KR) share its bytes; and the faces are worked out once per style until fonts change, not for
  every text laid out. On a Linux machine with Noto Sans CJK, DejaVu Sans and Inter installed, the
  first text laid out read 41 font files (265 MiB, kept in memory) and parsed 41 faces; it now
  reads 3 files (20 MiB) and parses 4 (6 files and 8 faces with a bold run too): 150–190 ms less
  file reading there. Looking up the fallbacks for each text laid out, under the font database's
  write lock, went from about 45 µs to 0.2 µs (the lookup logic timed alone). The faces drawn are
  those drawn before, except where two are equally near the run's style (the one read already is
  kept) and for Hiragino's W3-style names (read as their weight).
- **Landed (2026-11-17):** the desktop's render thread waits the same way after a zoom's preview
  (`SETTLE_MS`, or the last full render's time when shorter) before refining it. A full render
  there can't be stopped, so one started between two steps of a held zoom made every later step
  wait for it: on a 29,000 × 12,600 page of 9,000 layers with images and shadows (M1 Pro, 2x
  display) full renders took 110–520 ms, and the preview stood in for that long. Pans and edits are
  refined at once, as before.
- **Landed (2026-11-17):** the desktop keeps a coarse image of the area around the view, three
  views wide and tall at a quarter of the pixels each way (`render_worker::Surround`, on a thread of
  its own after each refined render, built on the last one: a pan shifts it, an edit patches it).
  Where the canvas image doesn't reach, a pan past its edge before the strips are drawn or a zoom
  out, the canvas shows that, blurred, then sharp, instead of the bare page colour. On a page of
  3,600 cards with shadows panned at 60 pt a step (debug build), the canvas was 36% bare on
  average and at 77 of 80 steps; now none of it is. `ui.inspect` reports the bare share
  (`canvas.uncovered`). The browser keeps none (it renders on the page's thread).
- **Landed (2026-11-17):** the strips a pan uncovers, and the areas an edit redraws, render in
  parallel bands as full renders do (`render_part`): rows of a tall strip, columns of a wide one,
  however few pixels they have. A strip costs the layers it crosses, not its pixels (a card's
  shadow is drawn whole for a sliver of it), and was drawn on one thread: on a page of 3,600 cards
  with a drop and an inner shadow each, a 60 px pan took 33 ms right and 47 ms down where the
  whole view took 80 ms; now 9 and 11 ms (`pan_bench_tests`, release, a 32-thread desktop; bands stop at 16). In the app
  (release) a pan step on that page went from 150–170 ms to 17–27 ms. The browser renders on one
  thread and is unchanged.
- **Landed (2026-10-28):** the browser refines a zoom's preview only once no newer request has
  come for 120 ms (`SETTLE_MS`), or for as long as its last full render took when that is shorter:
  its full renders run on the UI thread, and one between every two wheel steps held the page up
  for seconds. Pans and edits (no preview) are refined at once; the desktop, with its render
  thread, is unchanged.
- **Landed (2026-10-15):** a bounded render margin is reused during panning and refilled before
  the visible view reaches its edge. The extra rendered area is capped at 1.6× visible pixels;
  this reduces blank strips without changing the CPU renderer.
- **Evidence (measured, `cargo xtask bench`):** a 50k-layer page ~8 ms zoomed out with levels of
  detail, single-layer edits at 10k layers ~0.2 ms; full 1440×900 renders 7–15 ms at 10k layers.
  Heavy effects (glass, background blur, noise) and 4K/5K canvases at 2x are where CPU time grows.
- **Impact:** large files and effect-heavy designs; battery on laptops.
- **Estimate:** 30–60 h for a GPU path (vello or wgpu shaders) held to the CPU renderer as the
  oracle.

### 8. Platform QA: Linux and the browser left
- **Missing:** regular runs on Linux and the browser; real screen readers; a repeat of the Windows
  pass on other machines (scale factors above 100%, pen tablets, file drops from Explorer).
- **Evidence:** CI tests on Linux only (`.github/workflows/ci.yml`); release builds exist for every
  platform (v0.2.0) but no issue has been filed yet. Windows: QA pass done 2026-10-11, findings in
  PR (Windows 11, the desktop app driven over the control channel, the same workflow through MCP):
  eight bugs fixed, among them unsaved changes lost when the app was killed or crashed,
  Ctrl+arrows and Ctrl+Backspace acting on the whole line in text, scrubbed fields snapping back
  and skewed linear gradients. Linux and the BSDs (2026-10-17, #693): clipboard reads run on a
  helper thread that gives up after 2 s, and images copied in other apps paste under Wayland
  through the data-control protocol; compiled in CI, not run on a Linux desktop here. Wayland
  compositors without server-side decorations (GNOME) give the window winit's Adwaita controls
  (#592: checked by its author on GNOME; KDE not run).
- **Impact:** unknown bugs on the platforms where FigCraft is most attractive (Linux has no Figma
  desktop app).
- **Estimate:** 10–20 h, partly human (hardware).

### 9. Figma Draw: none left
- **Landed (2026-12-09):** pen pressure on Linux (X11, XWayland and native Wayland) and macOS
  tablets through craft-libs' `craft-tablet` (#3365), so the Pencil and brushes follow pressure on
  every desktop, as they already did on Windows and in the browser.
- **Landed (2026-10-12):** multi-edit: several vector layers in edit mode at once (Enter or
  double-click with them selected, `vector.edit.begin {ids}`); points selected, marqueed, dragged,
  nudged, deleted, mirrored and rounded across layers in one undo step; the pen, bend, paint bucket,
  cut and eraser work in the layer last pressed (`vector_multi_behaviour_tests`).
- **Landed:** text on a path (`text.onPath`, `text.pathOptions`, `text.removeFromPath`; the
  Design panel's Typography section; canvas, PNG, SVG and PDF as outlines; SVG `<textPath>` imports
  as text on a path), pattern fills (`PaintKind::Pattern`, `fill.pattern`, the colour picker's
  Pattern tab; SVG `<pattern>`, PDF tiling patterns), stretch and scatter brushes (`stroke.brush`,
  eight presets drawn in code; canvas, PNG, SVG, PDF and outline stroke) and pen pressure for the
  Pencil (Windows pens, and in the browser pens sending pointer events with a pressure and styluses
  sending touch events with a force; recorded as the stroke's width profile, which brushes follow).
- **Impact:** illustration-flavoured work moved into Figma Draw in 2025.
- **Estimate:** — (a person trying a real tablet on macOS and Linux belongs to platform QA, gap 8).

### 10. Team libraries: no team-wide lists or accounts
- **Missing:** libraries listed for a whole team or organization (each file enables a library by
  its link), accounts and per-person library permissions (a component's instances, a style's or
  variable's layers and the layers setting a variable mode are counted, with their insertions and
  detachments week by week),
  update notices pushed by the server (apps ask every 30 seconds while the Assets panel shows).
- **Evidence:** a file's library is published to `figcraft-server` under the file and enabled in
  other files by a share link, with per-asset versions, updates with overrides kept, usage counts
  and swapping a whole library by names ([`server.md`](server.md#team-libraries),
  [`components-parity.md`](components-parity.md)).
- **Impact:** design-system teams.
- **Estimate:** 4–8 h, the accounts part after gap 2.

### 11. Spell check
- **Missing:** spelling underline and suggestions while editing text.
- **Evidence:** no spell-check code in the repo.
- **Estimate:** 4–8 h with a permissively licensed dictionary and checker (provenance per
  `ATTRIBUTION.md`).

### 12. Video fills; HEIC images
- **Landed (2026-10-11):** animated GIF fills (the file kept as is, the first frame on the canvas
  and in exports, played in the presenter and the preview) and TIFF images.
- **Landed (2026-11-24):** HEIC and HEIF images, upright, through craft-image-codecs' `heif`
  feature (craft-heif over heic-rs, pure Rust); see [file-format-parity](file-format-parity.md).
- **Landed (2026-12-01):** video fills from MP4 and MOV files with H.264 video, decoded in pure
  Rust (craft-libs' `craft-media` and `craft-video`): placed, imported, dropped or chosen in the fill
  picker, kept as the file itself, the first frame on the canvas and in exports, played muted and
  looping in the presenter and the preview (one frame decoded at a time, on the GIF clock);
  desktop only, the browser version leaves the decoder out to stay under its wasm size gate (#2720).
- **Landed (2026-12-02):** a shape filled with a video shows a video mark (a frame with a play triangle) in the layers panel.
- **Landed (2026-12-07):** `.fig` video fills (#856): a video paint comes in as a video fill of the
  file's video (from `images/` or embedded in the message), keeping its scale mode, so it shows on
  the canvas and plays in the presenter; a video the file doesn't carry or that can't play here
  shows the still frame the file keeps with it, with a note.
- **Landed (2026-12-09):** per-fill Autoplay, Loop and Mute options (#3364); WebM video fills with
  AV1 (#3402) and VP9 (#3438) video; video triggers and actions read from REST JSON and written in the
  `.fig` export (#3362, #3380).
- **Landed (2026-12-13):** WebM video fills with VP8 video, through craft-video's VP8 decoder;
  a WebM cut short or damaged is still refused, saying why.
- **Missing:** HEVC video; sound; the fill's
  play, scrub and timestamp controls; the playback options a `.fig` file stores.
- **Estimate:** 2–4 h.

### 13. Vector tail: none left
- **Landed (2026-11-10):** a boolean group takes a corner radius (and smoothing) that rounds every sharp
  corner of its result, convex and concave, with the children's own radii kept and a radius larger
  than the edges allow shrinking to fit (#2222; `crates/pathops/src/round_tests.rs`).
- **Landed (2026-10-22):** the transform box around points selected in several layers at once, in
  the page's axes: its corners and edges scale them, outside a corner rotates them and inside drags
  them, each in its own layer and one undo step for all (`transform_tests`).
- **Landed (2026-10-12):** several Bezier handles selected with Shift-click and dragged together,
  sharp points beside curved segments rounded, a stroke cap and join per point (canvas, PNG, SVG,
  PDF, outline stroke), the Pen outside edit mode connecting to its own points and continuing a
  selected open path. Left: per-point caps and joins on dashed, variable-width and brush
  strokes.
- **Landed (2026-10-11):** boolean groups are clicked where their result is (a click in a
  subtracted hole reaches what's behind; with the group or an operand selected its operands are
  hit, so each can still be picked; "Select layer" lists the group only where its result is), live
  boolean editing (operands selected by double-click or Cmd/Ctrl-click;
  moving, resizing or editing an operand's points redraws the result during the drag, with every
  operand outlined; per-operand operations from the boolean controls and `node.set`; a drag frame
  recombines only the operands from the edited one up), Design panel Arc fields (Start, Sweep,
  Ratio; Mixed across ellipses; bindable), the shape builder on strokes and open paths (strokes take
  part as their outlined areas), one-sided variable widths (Alt-drag a width handle; canvas, PNG,
  SVG, PDF and outline stroke).
- **Estimate:** none left (vector QA with real files is part of gap 3).

### 14. Variables: extended collections on real libraries
- **Landed:** extended collections (`library.extendCollection`: a library collection's modes and
  variables in a collection of this file, values overridden per mode with reset, following library
  updates, variables of its own), variables import/export (`variable.export` / `variable.import`:
  the REST local variables JSON, merged by name, with the file's text styles under `textStyles`; DTCG design tokens, #1687; CSS custom properties), gradient stops and variant
  properties bound to variables.
- **Landed (2026-10-12):** variables a library adds to a collection this file extends are a library
  update of their own (`library.updates` lists them by name, without an `id` until they have a
  copy) and arrive inheriting when accepted; a library collection that is itself an extended
  collection (a brand theme extending a core one) can be extended again, its values flowing down
  the chain as each file accepts updates, every level's overrides kept.
- **Landed (2026-10-30):** a collection of this file extends too, as the help center shows (Extend
  collection on its row in the Variables editor, `variable.extendCollection`), following its edits
  at once; an extended collection of this file extends again.
- **Missing:** checked with synthetic files only. A paint style's color offers variables scoped to
  any fill or stroke: FigCraft's own rule, since the help center doesn't say which scopes it takes.
  The help center says an extended collection takes no variables or modes of its own; FigCraft's
  takes variables of its own (modes are refused), kept for now.
- **Estimate:** 0–1 h.

### 15. Prototyping: media triggers and actions, controllers off Windows
- **Landed (2026-10-12):** key/gamepad triggers take controller buttons (`Gamepad A` … `Gamepad
  Home`, the standard layout's 17 buttons; a Controller menu beside the key field; REST files'
  controller triggers import); the player reads controllers on Windows and in the browser (Gamepad
  API) and takes `ui.input {gamepad}` on the control channel; widgets react to clicks in a
  presented prototype, on the prototype's own copy; `proto.evaluate` computes expressions (mode
  lookups included) where a layer's interaction would run (`crates/engine/src/proto_tail_tests.rs`,
  `crates/ui-egui/src/present/tail_tests.rs`, `crates/format/src/rest/gamepad_tests.rs`).
- **Landed (2026-12-06):** video triggers and actions: a video fill's Autoplay, Loop and Mute
  (saved, on by default; `proto.videoPlayback`, the Prototype tab's Video playback section);
  After video ends and Video reaches a time triggers; play/pause, play, pause, mute/unmute, mute,
  unmute, skip forward, skip backward and skip to a time actions, run on the presenter's copy
  (`crates/engine/src/proto_media_tests.rs`, `crates/ui-egui/src/present/media_tests.rs`).
- **Missing:** sound (videos play silent; Mute is state only, as the panel and command say); `.fig`
  and Penpot export leave video triggers and actions out with a warning; one set of options per
  layer (a layer with several video fills gets them all); controllers on macOS, Linux and FreeBSD
  (the usual Rust controller library links libudev on Linux; a pure-Rust reader per platform, or an
  owner decision on that dependency).
- **Estimate:** 1–3 h (controllers).

### 16. Dev Mode: the tail after dev resources
- **Landed (2026-10-11):** code connect: a component or set links to its code component per
  language (React, Leptos, Vue, SwiftUI, Compose, ArkUI, Flutter): an import path, the name and a template whose `{property}`
  and `{property ? "a" : "b"}` placeholders take the instance's values, escaped per language and
  never executed. `inspect.code`, `inspect.componentCode` and the Inspect panel show that snippet
  instead of generated code (inside generated layer trees too); the panel's Connect to code edits
  it with a live preview. Links are stored on the component (saved, synced, undoable) and travel
  as `figcraft.connect.json` (`codeConnect.export` / `codeConnect.import`, validated and capped)
  so code owners can version them. Plugins whose manifest asks only to read run from the Inspect
  tab.
- **Landed (2026-10-12):** dev resources: links for developers (a URL and a name) on any layer
  (`devResource.add` / `edit` / `remove` / `list`, undoable, saved and synced). An instance also
  lists its main component's links (and its set's) read-only with where they come from; layers
  inside an instance show their main layer's. URLs are checked as web links (http or https, a
  host, no spaces, capped) and never fetched: a link added without a name is named after its URL,
  and a link opens only when clicked. The Inspect tab lists, adds, edits and removes them;
  `get_node` / `inspect_document` return them as `devResources`.
- **Landed (2026-10-15):** generated layer trees (React, Leptos, SwiftUI, Compose) start with the
  import lines of the connected components they call, once each, also those in a component's
  definition, in the slots an instance fills and placed by a connected template's instance swaps.
  Compare changes takes any saved version as the before (`dev.compare {version}`; the view's
  Compare with menu), for any top-level frame or section. A Dev Mode behaviour suite: the canvas
  only inspects (presses select, pan and comment; no moving, resizing, drawing, text or vector
  editing), the menus, shortcuts, nudges, opacity keys and paste refuse design edits with a note
  while Dev Mode's own edits still run, drawing tools from the toolbar return to the design; the
  ready list filters and badges Changed items (`inspect.readyForDev {status: changed}`); statuses
  are refused on layers inside frames. Read-only plugins run from the Inspect tab show their
  panels.
- **Landed (2026-10-24):** measurements kept on the canvas: between two layers, along one side of
  a layer or to the layer around it (`devMode.addMeasurement` / `removeMeasurement` /
  `measurements`), stored on the layer they start from (saved, synced, undoable; old files open
  without them), drawn in Dev Mode as labelled redlines that follow the layers, and listed, placed
  and removed in the Inspect tab. The layers panel is read-only in Dev Mode (rows select and
  expand; no renaming, reordering, hiding or locking).
- **Landed (2026-10-24):** files dropped on the canvas, the Pages list and the Assets panel no
  longer edit the design in Dev Mode (a dropped document still opens as a file of its own, and
  the Pages list only opens pages).
- **Landed (2026-11-14):** Uno Platform C# Markup for layers: `inspect.code {language: uno}` writes frames with horizontal, vertical or
  grid auto layout (`AutoLayout`, `Grid`; sizing per axis, absolute children, first-on-top order), frames without auto layout
  (`Border` with a `Canvas`, one warning per view), groups, rectangles, ellipses, text (also mixed styles, with the half-leading of
  explicit line heights), vectors and booleans as `Path` data, and PNG assets for what a path cannot draw. Children are added with
  `Children.Add` / `Child =`. Still to do: wrapping layouts (`FlexPanel`, needs Uno Toolkit 10), layer code that reads the
  variables' theme resources (#2169), a folder export that writes the asset files.
- **Landed (2026-12-02):** Uno components, variants and code connect (#2171): a component is a `UserControl` whose constructor
  takes its properties as optional named parameters (variant properties as enums), instances construct it with the values they
  change, and `codeConnect.set` takes `uno` with a `using` line.
- **Landed (2026-12-02):** variables export as Uno theme resources (`variable.export {format: "uno"}`, #2170): one C#
  `ResourceDictionary` class with Light and Dark theme dictionaries, keys from variable names unique per file.
- **Landed (2026-10-30):** `figcraft-cli connect publish <file.figcraft> [--mappings
  figcraft.connect.json] [--dry-run]` publishes a code repository's mappings to a design file, so
  code owners keep them with the code and publish them from CI ([cli.md](cli.md)).
- **Missing:** the file name field in the left panel still renames the file in Dev Mode
  (`file.rename`); whether Figma allows that in Dev Mode needs checking before it changes. An
  editor extension is out of scope: the MCP server already serves design data, code and the
  connected snippets to agents and editors.
- **Estimate:** 1–2 h.

### 17. Branching and merging
- **Landed (2026-10-11):** branches of a file (`branch.*`): File ▸ Create branch… (or the Branches
  list in version history) copies the file into a branch tab that remembers the file as it was (its
  base) and makes its ids in its own id space; edits on the branch are saved with the main file.
  Review and merge (the banner on a branch tab) shows the main file and the branch side by side or
  as an overlay, what changed on each side since the base (layers with their property changes as
  Inspect shows them; styles, variables, comments) and the conflicts: the same property changed on
  both sides, or a layer deleted on one side while the other edited it or what's inside it. Each
  conflict is resolved for the branch or main; nothing conflicting merges until it is. Merging is
  one undo step on the main file and archives the branch; Update from main brings main's changes
  into the branch the same way; branches can be archived without merging. Three-way merge over the
  collaboration change sets (`figcraft_collab::merge`), fuzz-tested with random real commands.
- **Landed (2026-10-12):** a branch's own version history: versions saved on a branch tab (by hand
  or autosaved) go into the branch, not the main file, and are viewed, restored (one undo step on
  the branch), renamed, deleted and duplicated there; they are saved in the file with the branch.
  Merging adds a version to the main file's history (Merged "name"); the merged or archived
  branch keeps its own history and opens with it. Fills, strokes and effects merge item by item:
  different items changed on each side, or items added at the end on one side, merge without a
  conflict; only the same item changed both ways, an item removed on one side, or different items
  added on both sides conflict (as the whole list).
- **Landed (2026-10-18, #798):** layout grids, export settings, guides, prototype interactions,
  accessibility annotations and Dev Mode resources merge item by item like fills (code links merge
  whole: one per language).
- **Landed (2026-10-24):** branches of a file in a live session: creating, editing, reviewing,
  updating from main and merging work while the file is in a session. A branch stays with the
  person who made it; merging it is one edit of the session document that everyone gets, and one
  step of its author's own undo history. A branch made in the session makes its ids in its author's
  own client space, 2^24 above every id made there on the main file, so the session server takes
  the layers it adds; others' edits on main while it is open are main's changes against the
  branch's own base, and conflicts with them resolve as offline (a layer a peer deleted comes back
  with its id when the branch's edits win). A view link still refuses merging, and merging a branch
  made outside the session that adds layers, styles, variables or comments (ids in another space)
  was refused with a reason (since 2026-12-09 it merges, below). A branch's history gets
  entries for its creation and each update from main. Engine tests through a session server with
  several people, a fuzz test with random real commands (export settings and guides included,
  offline and live) and a junk-parameter sweep of the branch commands in a session.
- **Landed (2026-11-26):** shared branches in live sessions: branch creation, edits, updates from
  main, and merge/archive state sync across everyone in a session (capability-gated on `branches`,
  capped at 64 branches, persisted in `figcraft-server` snapshots and logs with fallback decoding
  for existing snapshots). Any editor can open, co-edit, review, archive and merge a peer's branch;
  remote merges and archives close open branch tabs on peers; view and comment links cannot mutate
  shared branches; older clients and servers fall back to local-only branches.
- **Landed (2026-12-09):** a branch made outside a session (offline, or in an earlier session) that
  adds layers, styles, variables, collections or comments merges in a live session: what it adds
  gets new ids in the merging person's own client space, starting where a branch made in the
  session would (2^24 above every id made there on the main file, and above anything an earlier
  merge brought in), and every reference follows (parents, instances' mains, variable bindings and
  aliases, style links, modes, prototype destinations, comment pins, list order). The merge is one
  edit everyone gets and one step of the author's undo history; view and comment links still
  refuse it. A layer the main file deleted after such a branch was made, brought back by the merge
  (a conflict resolved for the branch), comes back under a new id in that space too. Engine tests
  through a session server (an offline branch adding layers, a component and instance, a
  collection and variable bound to a layer, a style, a prototype link and a pinned comment; peers
  converge; undo takes it back), and the live fuzz test merges branches made outside the session
  by whoever brings them.
- **Missing:** text runs still conflict as a whole (runs are character ranges into the text, so
  lining them up item by item would need a text diff, not positions); a branch's own version history
  stays local.
- **Estimate:** 1–2 h.

### 18. Display P3 on screen (several windows landed)
- **Follow-up (2026-12-07, #2280):** a file that figcraft-cli or an agent saves while its tab is open and clean reloads in place within about a second; when the tab has unsaved edits, the app says once per such save that the file changed on disk and wasn't reloaded (`file.refresh` lists it in `conflicts`), instead of only refusing the next save.
- **Review follow-up (2026-10-26, #1392):** failed automatic refreshes retry after 30 s without requiring another metadata change, while explicit refresh retries immediately; a file/replacement warning is shown once until recovery or a new stamp.
- **Fixed (2026-10-26, #1388):** saved native files refresh in other desktop app instances when their tabs have no local edits or active previews. Conflicting saves refuse on every native save path, path aliases reuse an open tab and Save as cannot overwrite another open tab's file. Independent processes still need a live session to share unsaved edits.
- **Landed (2026-10-11):** several windows: File ▸ New window, a tab's Open in new window or a tab
  dragged off the strip; each window has its own tabs, panels and canvas and draws only when it
  needs to; closing one asks about unsaved changes; `window.new`, `window.list`, `window.focus` and
  `window` on any control request.
- **Missing:** wide-gamut colour on the canvas (egui draws sRGB, so P3 colours outside sRGB clip on
  screen; exports keep them).
- **Landed (2026-12-10):** every window, the presentation's and the popped-out preview's included,
  publishes its own screen-reader tree (the pinned eframe fork gives each window its own AccessKit
  adapter), so files, presentations and the preview no longer stay in the main window while a
  screen reader runs.
- **Landed (2026-12-04, #173):** window places, sizes, states and screens are restored at the next
  start with their tabs and panels (session restore).
- **Estimate:** 4–8 h.

### 19. AI features
- **Landed (2026-10-27, narrow slice without a model):** MCP agent feedback — comments as the task
  queue (`comment.prompt`, **Copy for AI**, `fix_comments` / `watch_comments`,
  `figcraft://comments`), a bounded in-memory event log, `events.poll` and `wait_for_changes` for
  live feedback. Any MCP client can drive a headless file or an attached app; no in-app model and no
  network dependency.
- **Landed since:** an in-app agent (the Agent tab, `crates/agent`, [harness.md](harness.md)) that
  edits the open file through the MCP tools with a model the person connects (OpenAI- or
  Anthropic-style endpoints), with suggestions for the selection (rewrite, translate, layout).
- **Missing:** the one-click tools of the reference tool's AI: first draft from a prompt as a
  dedicated flow, rename layers from their content in one step, image tools (remove background,
  boost resolution, erase an object, expand an image, generate one), visual search of files and
  libraries by a sketch or image, and generating a working prototype from a prompt (out of scope
  as a separate product). From the releases of June to December 2026 also: several image options
  from one prompt and several image edits running at once, selecting an object in an image to
  isolate or erase it, plugins and shaders generated from a description, editable vectors and icons
  generated with strokes, the assistant in the handoff mode (comparing versions, code snippets,
  downloading assets in bulk), and videos attached to a request (the in-app agent takes images
  only).
- **Missing (found 2026-12-10):** one-click Add interactions (flows between the selected frames,
  back and next buttons, links from a navigation menu); a tone dial for text (formal to casual,
  concise to expanded) beside the free-text Rewrite; for the Agent tab, chats shared with
  collaborators or kept private, a prompt box on the canvas at the selection, several prompts
  running at once, the panel in a window of its own, searching the web, and @-mentioning library
  components, styles and variables (it offers layers and pages only).
- **Estimate:** 30–60 h with openly licensed local models. **Owner decision needed.**

### 20. Mobile apps
- **Missing:** Figma's iOS and Android apps view and comment on files and mirror prototypes.
  FigCraft's web build runs in mobile browsers but is not designed for touch; only the
  presenter takes touch as touch (a tap clicks, a swipe scrolls or drags, a pinch does nothing; #2540).
- **Missing (found 2026-12-10):** editing boards on tablets and phones by touch: stickies, stamps
  and emotes, as the reference tool's mobile apps allow.
- **Estimate:** 20–40 h for a touch-first viewer and mirror.

### 21. Menu items without a command (measured): none left
- **Landed (2026-10-11):** `file.openRecent` (File ▸ Open recent: recent files kept in the
  preferences, at most 20, greyed when the file is gone and dropped when picked, Clear recent),
  `view.outlinesSelection` (outline mode for the selected layers only) and `view.maskOutlines`;
  the plugin pair landed in #101. Every item in the menu catalog has a command
  ([`parity-checklist.md`](parity-checklist.md)).
- **Estimate:** none left.

### 22. Screen readers never run with a person; the browser has no accessibility tree
- **Landed (2026-12-10):** every desktop window (presentations, the preview and other windows, not
  only the main one) publishes its own screen-reader tree with the same names, roles and states
  (#3455).
- **Evidence:** AccessKit names and keyboard navigation landed (#96), checked by tests only;
  eframe's web backend doesn't send the tree yet.
- **Estimate:** 3–6 h plus human QA with VoiceOver, NVDA, Narrator and Orca.

### 23. CMYK output intent for print PDFs
- **Landed (2026-12-06):** a CMYK print PDF can name a CMYK profile as its output intent
  (`outputIntent` on `file.export`, `file.exportLayers`, `file.exportFramesPdf`, `export.add` /
  `export.update` and MCP `export`; `figcraft-cli export --output-intent`; Embed CMYK profile in
  the PDF print options). No third-party profile ships: FigCraft generates an ICC v4 output
  profile of its own naive conversion (`figcraft_color::cmyk::icc_profile`), so viewers and print
  software know which colours the DeviceCMYK values stand for and can convert them to a press.
  It describes the arithmetic, not a press or paper. Tests: `cmyk_tests` (read back with an
  independent colour engine), `pdf_print_tests::output_intent_rides_on_cmyk`.
- **Left:** none in this gap; colour-managed conversion to a press profile is not planned.

### 24. Boards: the whiteboard tail
- **Landed (2026-10-24, M12):** board files (`file.newBoard`) with sticky notes, shapes with text,
  connectors that re-route when what they join moves, marker, highlighter and eraser, stamps, text
  and sections; a board toolbar and a contextual bar; live sessions sync it all. Then (also M12) a
  timer everyone on the board sees and voting sessions with per-person caps, hidden votes and
  ranked results (`board.timer`, `board.vote`), and five built-in templates (retrospective,
  brainstorm, weekly planner, flow chart, kanban board) from a toolbar picker or `board.template`,
  and tables (`board.table`, `board.tableEdit`, up to 50 × 20) made of auto layout frames.
- **Landed (2026-10-24, M12):** a dot grid on board pages, under the layers; a selected
  connector's ends drag onto another object or empty canvas (`board.reattach`); curved connectors;
  elbows that go around the objects they join.
- **Landed (2026-12-06, M12):** washi tape (`board.tape`, `board.setTapePattern`, the toolbar's
  Washi tape flyout on W, end handles, a picture tiled along it)
  and a Crop image button in the bar over an image on a board.
- **Landed (2026-12-06, M12):** a shape with text grows taller to fit its text (both ways for
  round and diamond-like outlines) and shrinks back, never below the height it was last given;
  one made shorter than its text keeps that height, its text cut off, until it is fitted again.
- **Landed (2026-12-06, M12):** plugin widgets work on boards as in design files.
- **Landed (2026-12-06, M12):** a "+" handle beside a selected mind map node, on each side its
  children grow on, adds a child there and types in it (`board.mindMapAdd {side}`, #2226); a
  sibling handle under a node other than the first (right of it in an org chart) adds its next
  sibling and types in it.
- **Landed (2026-12-06, M12):** bend points of your own on straight connectors (`board.reshape`,
  `board.removeBend`).
- **Landed (2026-12-06, M12):** the stamp wheel (hold Y over a board: the stamps, placed through
  `board.stamp`, and five emotes) and emotes (`board.emote`: a short burst everyone in a live
  session sees, kept nowhere).
- **Landed (2026-12-08 to 2026-12-10, M12):** folding mind map branches (#3292), topics from a
  pasted list and images on nodes (#3303), stickers from the Stamp flyout (#3394), sticky stacks
  that form on a drop (#3252), `.jam` export of stickies, shapes and connectors (#3431, #3440);
  quick-create handles (`board.addConnected`, #1631, 2026-10-30).
- **Missing:** timer music, saving your own templates, table row and column
  grabbers, the mind maps' import, audio and huddles, `.jam` mind maps and the other board objects
  in `.jam` export ([`boards-parity.md`](boards-parity.md)).
- **Missing (found 2026-12-10):** sorting the selected stickies by colour, author or stamps into a
  new section; CSV in (as a table) and out (stickies and tables); a PDF placed on a board as pages,
  which is how boards from other whiteboard tools come in; a Mermaid diagram given to the MCP server
  turning into an editable board; @mentions inside stickies, shapes, text and connector labels;
  stamps of a person's own picture, to assign something to them; emotes that keep streaming from
  the pointer while it is held (FigCraft plays one burst).
- **User impact:** boards cover a brainstorm, a retrospective, a flow sketch and a timed, voted
  workshop round.
- **Estimate:** 20–44 h, plus 12–20 h for the items found 2026-12-10.

### 25. Checking designs against the design system: none left
- **Landed (2026-12-10):** the read-only `variable.suggest {scope?, ids?}` command lists hard-coded
  values on layers (colours, numbers, auto layout gaps and padding, radii, type) that a variable or
  style of the file or an enabled library could stand for (#3459), and the Check designs window lists
  them with Apply and Apply to all, through the bind commands (#3466). CLI, control channel and MCP
  reach the command.

### 26. Code in UIKit views
- **Landed (2026-12-10):** Android view XML in Developer Mode (#3454): auto layout as `LinearLayout`,
  layouts it can't express as `ConstraintLayout`, lengths in dp and text in sp.
- **Missing:** UIKit (Swift building `UIView`s), the last native target a handoff tool offers;
  Developer Mode writes CSS, Tailwind, HTML, React, Vue, Leptos, SwiftUI, Compose, Android XML, ArkUI,
  Flutter and Uno.
- **Build:** one more `CodeLang` beside SwiftUI in `crates/engine/src/dev/codegen`: `UIView`s with their
  frames or `UIStackView`s for auto layout, colours, corner radii, shadows and text attributes, with a
  bound variable named by its code syntax as the other languages do.
- **Done when:** UIKit shows in the Inspect panel's language menu and `inspect.code`, an auto layout
  frame comes out as a stack with its gap and padding, and the output parses (`swiftc -parse` where
  available).
- **Estimate:** 2–3 h. M6.

### 27. Embedding: the browser check across two origins
- **Landed (2026-12-10):** embed codes for files shared on a server (#3464): a live, read-only view of
  a file, a frame or a prototype from its starting point, without the editing UI, framed only on embed
  routes; edit and comment links can't be embedded.
- **Left:** the embed in a real browser frame on another origin, tried end to end, and the server
  header checks in `packaging/server/caddy-test.sh` run against Caddy.
- **Estimate:** 0–1 h. M9.

### 28. Passwords on share links
- **Landed (2026-12-10):** an optional expiry per share link on `figcraft-server` (#3463): an expired
  link, the join code that resolves to it and library access are refused like a revoked link, and the
  person joining is told when it expired.
- **Missing:** a password on a link. FigCraft has no accounts yet (gap 2), but a password needs none.
- **Build:** an optional password per link (stored as a salted hash), set in the Share popover and the
  server commands; the join and the browser ask for it, with the per-address limits the server already
  has for failures.
- **Done when:** a link with a password refuses a join without it and with a wrong one, opens with the
  right one, and the password never shows in a log or reply.
- **Estimate:** 1–3 h. M9. Touches authentication, so it needs a security review.

### 29. 3D rotation of layers
- **Missing:** a layer turns only in the plane of the page. The reference tool (since June 2026,
  with canvas handles since November) turns a layer around its x and y axes too, in perspective,
  and the handoff mode gives the CSS for it.
- **Build:** `rotationX`, `rotationY` and a perspective distance on a layer in `crates/doc`, set
  through `node.set` and fields under Rotation in the Design panel, with handles on the canvas; the
  renderer draws the layer's own image through a projective warp (tiny-skia draws affine transforms
  only, so the warp is a mesh or a per-pixel inverse map in `crates/render`); PNG, PDF and SVG
  exports embed that render; Inspect writes `transform: perspective(...) rotateX(...) rotateY(...)`;
  Motion can key the two angles; the `.fig` export leaves them out with a note.
- **Done when:** a rectangle turned 60° around y looks narrower on its far side than its near
  side on the canvas and in a PNG export, its hit area follows the drawn shape, 0° draws as before,
  Inspect shows the CSS, and one undo puts it back.
- **Estimate:** 6–12 h. M4; builds on nothing else.

### 30. Shaders written as code: none left
- **Landed (2026-12-10):** a per-pixel shader language with named parameters and a step budget, so an
  untrusted file can't stall the canvas (#3453); a code field with its errors and the parameters as
  fields in the Design panel (#3469); `time` and `pointer` played in the presenter, and shaders kept in
  effect styles so libraries carry them (#3467). The editing canvas and exports draw a shader still, at
  time 0 with the pointer at the layer's centre. Making one from a prompt stays with the AI tools
  (gap 19).

### 31. Design-language documents: none left
- **Landed (2026-12-10):** a Markdown document layer drawn on the canvas and exported as Markdown
  (#3465); links in it that select layers and components and open variables, struck through when
  their target is gone (#3475); MCP clients read the documents through a `design_documents` tool and
  `figcraft://markdown/{id}` resources, and the Agent tab attaches them (#3472).

### 32. Live code on the canvas
- **Missing:** the reference tool (beta since October 2026) turns a layer into interactive code
  that runs on the canvas, is edited beside the design, and turns back into layers; coded screens
  can also be brought onto the canvas with their variables.
- **Owner decision needed:** running such code needs a runtime. FigCraft is Rust only with no
  webview (the repository's `AGENTS.md`); the candidates are the sandboxed WASM plugin runtime
  (`crates/plugin`) running a Rust UI component compiled to WASM, or leaving it out.
- **Build, once decided:** a code layer in `crates/doc` holding its source and a compiled module,
  drawn through the plugin runtime's drawing calls and receiving clicks and keys while the
  presenter runs; generated from a frame by the existing code generators (Leptos is the nearest);
  turned back into layers from its last drawing.
- **Done when:** a frame turned into a code layer looks the same, takes clicks in the presenter,
  an edit to its source redraws it, and it turns back into layers.
- **Estimate:** 20–40 h after the decision. M6.

### 33. Timeline audio and text animation
- **Present:** the Motion timeline keys position, scale, rotation, width, height, opacity and corner radius; a text layer's font size, line height and letter spacing; the first fill's colour and gradient (stops, handles, width); stroke colour and weight; shadow offset, blur and colour; and blur radius (`AnimProperty` in
  `crates/doc/src/anim/motion/value.rs`), so a text layer's size and spacing already animate as a
  whole.
- **Missing:** the reference tool's timeline (30 September 2026) also takes audio tracks, trimmed
  and moved against the keyframes and exported with the video, and animates a text layer's
  characters, words or lines one after another while the text stays editable. FigCraft animates a
  text layer only as one block.
- **Build:** in `figcraft_doc::anim::motion`, an audio track per page (the file kept as is, with
  start, trim in and out, and volume) and a text clip whose unit is character, word or line, with
  a stagger and the existing clip kinds (slide, fade, scale, rotate) applied to each unit; edited
  through new `motion.*` commands; the units taken from the text engine's laid-out glyph clusters
  in `crates/text`, so editing the text keeps the animation; audio decoded through craft-libs'
  `craft-media` and played with the timeline preview where the desktop build has sound.
- **Done when:** a text clip by word moves each word in turn, by the stagger, in the timeline
  preview; the text can still be edited and the animation follows the new words; an audio file
  dropped on the timeline shows as a track, can be trimmed and moved, and plays with the preview
  on the desktop; a build or platform without sound shows the track and says it is silent there.
- **Estimate:** 5–10 h. M5; audio export waits on the timeline's export (tracked in
  [prototyping-parity](prototyping-parity.md)).

### 34. Saved animation styles: none left
- **Landed (2026-12-10):** animation styles for Motion clips (kind, duration, delay and easing, a
  spring's mass included), made from a clip and applied to others through `style.*` (#3460), and a
  picker in the clip window with playing previews of local and library styles (#3468).

### 35. Editing in bulk and finding
- **Missing:** Shift with the align buttons aligns each selected layer to its own parent frame
  (FigCraft aligns one layer to its parent and several to their combined bounds); holding Shift
  lights up the layers that match the selection before Select matching; pasting into several
  selected frames puts a copy in each (several copied layers spread over the frames in order;
  `edit.paste` treats the selection as a target only when it holds one frame); typing into several
  selected text layers at once (`TextEdit` holds one layer); Find and replace across all pages, filtered by
  layer type, with a results list to step through and Replace on the picked results
  (`edit.findReplace` walks the current page, and the window has Find and Replace all only); a "+"
  beside a hovered frame that adds a copy next to it and pushes its neighbours aside, or an empty
  frame of the same size with Alt (boards have these handles, design frames don't).
- **Build:** a per-parent mode for `arrange.align`; a match preview drawn by the canvas from the
  same matcher as `select.matching`; `edit.paste {targets}`; a multi-layer text edit session in
  `doc_state` that applies each keystroke to every layer; a page scope, type filter and results
  list for `edit.findReplace`; the frame "+" as a canvas handle running `edit.duplicate` with a push.
- **Done when:** each of these works from the canvas and through its command, one undo step each.
- **Landed (#3633):** matching layers across variants. Editing them together is
  `component.multiEditVariants` (Alt+Shift+Cmd/Ctrl+M). Selecting them is
  `select.matchingVariants` (Q in design files; on boards Q stays the sticky tool), with a layer
  inside a variant selected: the layer of the same type at the same name path in each other
  variant, or for a text named by its characters, the text of the same text style it pairs with by
  x and y in the same parent. Select matching layers (`select.matching`) stays page-wide.
- **Sources:** the reference tool's help center articles on alignment (360039956914), matching
  objects (21523793229463), copy and paste (4409078832791), editing in bulk (21635177948567), find
  and replace (9141292269847) and frames (360041539473).
- **Estimate:** 10–18 h. M1.

### 36. Typography details in the panel
- **Missing:** the Details list of Type settings offers 12 OpenType features (`FEATURES` in
  `panels/typography.rs`). Not offered: capital spacing, all small caps, old-style and lining
  figures, proportional figures, stylistic sets 6–20, character variants, discretionary ligatures,
  swashes, ordinals and turning kerning off. The model already takes any tag (`text.setFeatures`).
  The font picker has no filters (fonts in this file, variable fonts, fonts you installed, fonts to
  download).
- **Build:** the rest of the features in the Details list, offered only when the font has them; the
  filters as a dropdown above the font list.
- **Done when:** a font with old-style figures shows the option and the text changes; the picker
  filtered to variable fonts lists only those.
- **Sources:** help center articles on text properties (360039956634) and fonts (360041308034).
- **Estimate:** 3–5 h. M4.

### 37. Images, colour and export details
- **Missing:** the contrast check's category picked by hand (large text, normal text, graphics)
  and a click on a failing result moving the colour to the nearest one that passes; crop mode's
  aspect-ratio presets, crop slider and Resize to fit; placing several images at once, each by a
  click or a drag in turn, onto shapes as fills, or all at once; a frame fill left out of exports
  ("show in exports" off); Copy as code for SwiftUI and Compose from the right-click Copy as menu
  (the code exists in Developer Mode only).
- **Build:** a category control and a nearest-passing-colour step in `design/contrast.rs` and the
  picker's contrast row; crop presets and a slider in the crop mode; a placement queue in
  `file.import`; `Paint.show_in_export` honoured by the exporters only; Copy as entries running
  `inspect.code` with the chosen language.
- **Done when:** each control changes what it names, and an export of a frame with its fill hidden
  from exports is transparent there.
- **Sources:** help center articles on the colour picker (360041003774), cropping (360040675194),
  adding images in bulk (360041089973), exporting (360040028114), copy and paste (4409078832791).
- **Estimate:** 6–10 h. M4 and M6.

### 38. Drawing tools: the tail
- **Missing:** repeat transforms (a group repeating its layers around a circle or along a line,
  with a count and spacing, kept editable, and an Apply that makes real layers); brushes made from
  a closed vector layer and kept in the file (only the eight built-in presets exist); a brush's
  direction along its path; a dynamic stroke that wobbles like a hand-drawn line (frequency, wiggle,
  smoothing); Cmd/Ctrl-click with the Pencil or a brush to pick up an existing stroke's colour,
  weight and brush; Split vector, which separates a network's loose parts and branches into paths
  so variable width applies; Alt-hover measuring from a selected point in vector edit mode.
- **Build:** a repeat modifier on a group in `crates/doc` drawn by the renderer and flattened by an
  apply command; a `Brush::Custom` holding the outline; `Brush.reversed`; a dynamic stroke pass in
  `crates/pathops`; the pickup in the pencil's pointer handler; `vector.split`; measuring in the
  vector edit pointer.
- **Done when:** each feature draws the same on the canvas and in PNG, SVG and PDF, and survives a
  save and reopen.
- **Sources:** help center articles on patterns with transforms (31440427042839), illustration
  tools (31440438150935), stroke properties (360049283914), vector layers (360039957634) and
  measuring (360039956974).
- **Estimate:** 12–20 h. M4.

### 39. Accessibility, preferences and the window
- **Missing:** an enhanced-contrast interface for both themes (stronger control and divider
  contrast; themes are Light, Dark and System only); the keyboard shortcuts panel marking the
  shortcuts the person has already used; a preference not to follow someone who starts a spotlight
  (a spotlight always takes everyone along); tab groups in the desktop app (group tabs, colour and
  fold groups; tabs only move); placing stickies, connector ends, stamps, votes and washi tape by
  keyboard (`tool.place` takes the shape tools only); a board's contents in the screen-reader order
  (stickies, shapes and text read out, sections as regions); alt text on images and GIFs, read by
  screen readers.
- **Build:** a third token set per theme in `theme::Tokens` behind a preference; a used-shortcut
  record in the preferences; `prefs.follow_spotlight`; tab groups in the tab bar's state; the
  crosshair placement extended to board tools; board objects as AccessKit nodes; an `alt` field on
  image paints shown in the Design panel and published to the tree.
- **Done when:** each works by keyboard, is announced, and keeps 4.5:1 text contrast in the new
  theme.
- **Sources:** the reference tool's accessibility announcement
  (figma.com/blog/introducing-screenreader-and-accessibility-features), help center articles
  35063862380311, 14477051168791, 15300412458647 and 360040328653, and its tab-groups release note
  (15 June 2026).
- **Estimate:** 10–16 h. M8 and M7.

### 40. Libraries and components: the tail
- **Missing:** accepting library updates one asset at a time, with old and new side by side and a
  filter to the current page (`library.acceptUpdates` takes whole libraries); a documentation link
  on a component, set or variant, shown on its instances, in the Assets panel and in Developer
  Mode; the slot settings (minimum and maximum item count, only preferred components allowed,
  empty slots shown by default, items filling the slot by default; `PropDef::Slot` holds the
  preferred list only); a design-system view that maps which components use which and flags
  components missing a description or other information; guideline documents published with a
  library, so agents in files using it read them (`design_documents` reads the open file only); a
  ready-made UI kit in the Assets panel with nothing to enable (ours would be our own work, not a
  third party's kit).
- **Build:** per-asset ids for `library.acceptUpdates` and an update preview in the Assets panel;
  `docs_url` on components shown where descriptions are; the slot settings on `PropDef::Slot`,
  enforced when a layer is dropped in; a dependency graph over `assets::components` with a check
  list; library document layers carried by `library.publish` and read by `design_documents`; a kit
  file made in FigCraft, published as a built-in library.
- **Done when:** each is reachable from the panel and its command, and a slot refusing a
  non-preferred layer says why.
- **Sources:** help center articles on library updates (360039234193), UI kits (24037724065943),
  component documentation (7938814091287), slot settings (38231200344599); its release notes of 1 June
  2026 (slot settings) and coverage of its October 2026 conference (the design-system manager).
- **Estimate:** 14–24 h. M3.

### 41. Prototyping: the tail
- **Missing:** variables for an interaction's duration, easing and delay ("motion" variables, 10
  December 2026; `Interaction` holds plain values, and no variable type holds an easing); a
  prototype's interactions written into the code Developer Mode and MCP generate (only the HTML
  prototype export carries them); the iPhone 18 and iPhone Duo frame and device presets (the newest
  are iPhone 17 and Air), once their sizes are public.
- **Build:** variable bindings on `Interaction.duration_ms`, `delay_ms` and `easing`, with an
  easing variable type; event handlers in the React, SwiftUI and Compose code generators for click
  and navigate interactions; the presets in `cmd/create.rs` and `proto.rs`.
- **Done when:** changing a bound variable's mode changes the animation in the presenter, and the
  React code for a button with a click interaction carries an `onClick`.
- **Sources:** the reference tool's release notes of 10 December 2026 ("prototype with more
  creative control") and 23 October 2026 (device presets).
- **Estimate:** 6–10 h. M5 and M6.

### 42. Comments, branches and sharing: the tail
- **Missing:** images and GIFs attached to a comment or reply; branch review requests (named people
  asked to review a branch, approving or asking for changes before the merge; needs identities,
  gap 2); a file setting that stops view-only people copying, duplicating or exporting; a link that
  opens only the prototype (the prototype embed carries the file's view link); a message interface
  between an embedded prototype and its page (events when the frame changes, commands for next,
  back and restart) and link previews in documentation tools (oEmbed).
- **Build:** attachments on `comments::Message`, kept as images in the file; a review state on
  branches with reviewers by display name until accounts exist; a `restrict_copy` flag the server
  and the app honour for view links; a prototype access level on share links; `postMessage`
  events and commands in the embed entry, and an oEmbed endpoint on `figcraft-server`.
- **Done when:** each works across a live session, and a view-only person in a restricted file
  can't copy a layer or export.
- **Sources:** help center articles on comments (360041068574), branch reviews (5693123873687),
  sharing (360040045574), prototype links (360040531773), and the public embed API documentation.
- **Estimate:** 10–18 h. M9.

### 43. An HTTP interface and webhooks on the server
- **Missing:** `figcraft-server` answers WebSocket sessions and `/healthz` only. The reference tool
  offers an HTTP interface (a file's layers as JSON, layers rendered to images, comments read and
  posted, versions, components, styles and variables listed) and webhooks that call a URL when a
  file changes, a comment is posted, a library is published, a version is saved or a Developer
  Mode status changes. FigCraft covers the same ground on one computer through the CLI, the
  control channel and MCP.
- **Build:** read-only HTTP routes on the server behind the share-link keys, reusing the engine's
  `doc.*`, `export.*` and `comment.*` commands headlessly; webhooks registered per file with a
  signing secret and retries.
- **Done when:** a script with a view key reads a file and renders a frame over HTTP, and a comment
  posted in a session reaches a registered webhook signed.
- **Sources:** the reference tool's public REST and webhooks documentation.
- **Estimate:** 12–20 h. M9. Touches authentication, so it needs a security review.

### 44. Plugin API: the tail
- **Missing:** code-generation plugins (a plugin adds a language to Developer Mode's code menu and
  is asked for code as the selection changes); relaunch buttons a plugin pins on a layer to run it
  again; events telling an open plugin panel that the selection, the page or the document changed
  (panel callbacks fire only on its buttons and fields); Plugins ▸ Development ▸ New plugin (from a
  template) and a console showing a plugin's log (the `log` call goes to the app's log only).
- **Build:** a `codegen` manifest section and a host call in `crates/plugin`; relaunch data on
  nodes shown in the Design panel; selection, page and document events queued to panels; the two
  menu items and a console panel.
- **Done when:** the SDK's examples cover each, and a code-generation plugin's language shows in
  the code menu.
- **Sources:** the reference tool's public plugin documentation (codegen plugins, relaunch data,
  the plugin quickstart).
- **Estimate:** 8–14 h. M11.

### 45. Capturing a web page as layers
- **Missing:** the reference tool's browser extension (11 June 2026, beta) captures a live web page
  as editable layers. FigCraft imports no HTML.
- **Owner decision needed:** the repository's rules allow no JavaScript, extensions or webviews in
  apps, and a capture needs a browser to lay out the page. A Rust HTML and CSS layout engine reading
  a saved page is the alternative.
- **Estimate:** 10–20 h once decided. M6.

### 46. Confined file access: residual platform limits of the anchored writer
- **Missing (recorded 2026-12-15 from the confined-writer reviews, #3559/#3575/#3627):** the
  anchored writer (`crates/engine/src/automation/file_access.rs`) verifies pathnames and
  identities at every step std/cap-std allows, and four residuals remain, each blocked on a
  platform primitive rather than on more checks:
  - point-in-time verification vs retained handles, in two distinct parts: a folder renamed
    mid-write can still receive staging bytes or a created subfolder before the next pathname
    check refuses — no rename primitive changes this, because a retained handle follows the
    moved folder by design (the pathname check is a tripwire, not a lock); and, separately,
    publication races (a rejected commit displacing a newer file, rollback replacing a
    concurrent export): `renameat2`-style no-replace would make first publication atomic
    (it checks existence, not identity), and exchange would preserve both entries on
    rollback (it swaps whichever are present, again without checking identity) — narrowing,
    not closing, those windows. No-replace first publication exists on Windows too
    (`FILE_RENAME_INFO` without replace, and SMB2's equivalent), but neither std nor cap-std
    exposes it, exchange-style rollback has no Windows equivalent, and on Linux it needs a
    direct `rustix` dependency; UNC directory-relative operations remain upstream-blocked
    (cap-std#453), SMB2's separate restrictions aside;
  - UNC pathname operations (backup, publication, commit, restore resolve absolute paths
    independently of the verified parent handle): upstream cap-std#453;
  - copied recovery backups on Windows inherit the parent folder's ACL (std carries only the
    read-only bit; presets on Unix can leave inherited named ACL entries): matching the
    source ACL needs Win32 security APIs through unsafe FFI, which the workspace forbids;
  - write-only automation roots: registration retains a directory handle opened by the pinned
    cap-primitives opener, which requests read access (macOS has no `O_PATH` equivalent there,
    Windows additionally omits delete sharing), so a drop folder granting write+search without
    read/list can be refused at startup where the previous writer accepted it.
- **Estimate:** 16–32 h, mostly blocked on the upstream items and the decisions above.

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-12-15 | minor | Gap 46 added: residual platform limits of the confined anchored writer (kernel-primitive races, UNC pathname operations under cap-std#453, Windows ACLs on copied recovery backups, write-only root registration under the pinned cap-primitives opener), recorded from the #3559 writer reviews. Numbers elsewhere unchanged |
| 2026-12-11 | minor | A feature-by-feature review against the reference tool's public help center, release notes (up to 10 December 2026) and developer documentation adds gaps 35–45 and new items to gaps 19, 20 and 24; gaps 9, 25, 30, 31 and 34 are marked landed and 12, 22, 26, 27 and 28 narrowed to what is left (#3365, #3402, #3438, #3453–#3475); gap 5 lists the Hindi, Vietnamese and other catalogs that exist. |
| 2026-12-10 | minor | Gap 33 names the timeline's existing text, fill, stroke, shadow and blur tracks and keeps only animation by character, word or line and audio as missing; gap 34 (saved animation styles with previews). Numbers unchanged. |
| 2026-12-10 | minor | Gap 33 (timeline audio and text animation, from the 30 September 2026 release); gap 19 lists the AI releases of June to December 2026. Numbers unchanged. |
| 2026-12-10 | minor | Gaps 29–32 added from the reference tool's public release notes of 23 June to 4 December 2026: 3D rotation of layers, shaders written as code, design-language documents and live code on the canvas (owner decision). Numbers unchanged. |
| 2026-12-09 | minor | Gaps 25–28 added from a review of the reference tool's current features against the code: checking designs against the design system, UIKit and Android view code, embeds, and passwords and expiry on share links (replacing a missing font, `font.replace`, and choosing which nested instances expose their properties, `component.exposeInstance`, were checked and already exist). Gap 19 brought up to date with the in-app agent. Numbers unchanged. |
| 2026-12-07 | minor | Gap 24: straight board connectors take bend points of your own (added by dragging a run's middle, dragged, double-clicked away; `board.reshape`, `board.removeBend`), kept as either end moves. Estimate unchanged. Test: `board_bend_tests` |
| 2026-12-07 | minor | Gap 18, #2280: a save from another process (figcraft-cli, an agent) that a tab's unsaved edits keep out is announced once per save and listed in `file.refresh`'s `conflicts`; clean tabs already reload in place. No parity or estimate changes. Tests: `save_disk_changes_tests::refresh_tells_once_when_local_edits_keep_another_apps_save_out` |
| 2026-12-06 | minor | Gap 24: a board shape with text grows taller (downwards, or both ways for the ellipse, diamond, hexagon, octagon, summing junction and or; width kept) to fit its text and shrinks back as text goes to the box it was given, never below the height it was last given (kept in its `fit`); one made shorter than its text keeps that height with its text cut off with an ellipsis until a button on its bottom edge or `board.fitShape` fits it again; in the normalize pass, so typing, commands, text sizes, shape types, paste and live sessions agree. Estimate unchanged. Tests: `board_shape_fit_tests` |
| 2026-12-06 | minor | Gap 24: the stamp wheel (hold Y on a board; stamps through `board.stamp`, emotes through `board.emote`) and emotes, short bursts at a point that live sessions carry as signals and nothing keeps; stickers stay missing. Estimate unchanged. Tests: `board_emote_tests`, `stamp_wheel_tests` |
| 2026-12-06 | minor | Gap 15: video triggers (after video ends, video reaches a time) and actions (play/pause, play, pause, mute/unmute, mute, unmute, skip forward, skip backward, skip to a time), a video fill's Autoplay, Loop and Mute options (`proto.videoPlayback`); no sound is played. Gap 15 2–5 h → 1–3 h; totals unchanged here |
| 2026-12-06 | minor | Gap 24, #1808: a `.jam` file's code blocks (in their language), stamps (stuck to what they sit on) and tables (rows and cells) come in as native board items, a section as a section; what FigCraft can't hold keeps its layers with a note. Mind maps and `.jam` export are what is left of `.jam` files; estimate unchanged. Tests: `fig::tests::board_items`, `board_imported_code_tests` |
| 2026-12-06 | minor | Gap 10: library analytics count variable modes: setting a library collection's mode on a layer, or pasting or duplicating content that sets it, inserts it, and Show usage (`library.usage` `modes`) lists the layers and files setting each mode with its insertions; modes leave the missing list. Estimate unchanged. Tests: `library_mode_counts_tests`, `library_modes_tests` |
| 2026-12-06 | minor | Gap 24: a mind map node dragged on the canvas follows the pointer with everything under it; let go on a node of its map it becomes its last child, between two siblings it goes there (a line marks the gap), anywhere else it goes back (`board.mindMapMove`, #2226); drag to re-parent leaves the missing list. Estimate unchanged. Tests: `board_mindmap_drag_tests` |
| 2026-12-06 | minor | Gap 23 landed: a CMYK print PDF can name the profile of its conversion as its output intent (`outputIntent`, `--output-intent`, Embed CMYK profile); the profile is FigCraft's own, generated from its conversion. Tests: `cmyk_tests`, `pdf_print_tests::output_intent_rides_on_cmyk` |
| 2026-12-06 | minor | Gap 6, #3091: a plugin shows its own icon: the manifest's optional `icon` (an `.svg` or `.png` of its `assets` folder, 256 KB at most) is drawn in its tile in the Actions palette (Plugins & widgets, Recents) and Manage plugins, and `color` (`#RRGGBB`) fills the tile behind the letter or a transparent icon. Plugins without them keep the letter tile; a bundle must ship the icon it names; `plugin.list` reports both. Estimate unchanged. Tests: `plugin_icon_tests`, `bundle_tests::an_icon_must_be_one_of_the_assets` |
| 2026-12-06 | minor | Gap 24: "+" handles on mind map nodes add a child on the side they show (`board.mindMapAdd {side}`, #2226), and a sibling handle adds the next sibling; estimate unchanged. Tests: `mind_map_handle_tests`, `mind_map_handle_ui_tests` |
| 2026-12-06 | minor | Gap 24: washi tape on boards (`board.tape`, a toolbar flyout of four patterns on W, a short piece on a click, end handles that lengthen it, its pattern or a picture changed from the bar over it with `board.setTapePattern`, colours from that bar) and a Crop image button for an image on a board (a double-click already cropped there); washi tape leaves the missing list. Estimate unchanged |
| 2026-12-06 | minor | Gap 24: plugin widgets on boards, as in design files: inserted from the board toolbar's Actions palette, Plugins ▸ Widgets or `widget.insert`, clicked, typed in, saved and synced; estimate unchanged. Tests: `board_widgets_tests` |
| 2026-12-04 | minor | Gap 18: window places are restored at the next start (session restore, #173); what is left is wide-gamut colour on screen and the screen-reader tree in other windows, both blocked upstream; estimate and ranking unchanged |
| 2026-12-03 | minor | Gap 6, #2944: plugins can read the images a document holds: `image.data {image}` or `{ids?, target?, index?}` → `{image, format, width, height, bytes, data}` (base64 of the original file), allowed with read access and bounded by the 16 MB message limit; also through MCP `run_command`. Estimate unchanged. Tests: `image_data_tests`, `refusal_tests::read_only_plugin_can_read_image_bytes` |
| 2026-12-02 | minor | Gap 6, #1883: a plugin can read the web hosts its manifest names: `permissions.network` (plugin API 9) lists exact hosts and `GET`/`HEAD`, and `http_request` asks FigCraft for an `https://` address on one of them (no redirects followed, no credentials sent, 8 requests per run, 4 MB per response). Importing such a plugin needs the user's approval (`plugin.import` `confirm: true`, `check: true` to look first); Manage plugins lists the hosts; plugin directories refuse such plugins until an entry can show them; confined sessions make no requests. Estimate unchanged. Tests: `network_tests`, `plugin_network_tests` |
| 2026-12-01 | minor | Gap 24: M12, #1736: as the help describes, dragging the border between two rows of the selected board table sizes the row above it (it keeps at least that height, and still grows with its text), in one undo step through `board.tableEdit {action: resizeRow, index, size}`. A click in the selected table picks a cell (it shows an outline), and the bar's colours go on that cell, or on every cell with the table selected; `board.setColor` takes a cell's text id from `board.table`'s `cells`, or the table's id. Every cell is as tall as its row, so a colour reaches the row's line. Not built: the row and column grabbers, picking several cells, Tab between cells. Numbers unchanged. Tests: `board_table_size_tests`. |
| 2026-12-01 | minor | Gap 18, #1392: bounded automatic retries recover same-stamp read failures; warnings are deduplicated per file and failed replacement, clearing on recovery or a new stamp. No parity or estimate changes |
| 2026-12-01 | minor | Gap 18: saved files refresh across desktop app instances (#1388), retaining clean tabs' identity and view; local edits and busy tabs stay intact and conflicting saves are refused. Path aliases reuse a tab and Save as cannot overwrite another open tab's file. No parity or estimate changes |
| 2026-12-01 | minor | Gap 6, #2752 (part 2): a plugin can enable the libraries it ships: `permissions.libraries` (plugin API 8, write access) names `.figcraft` files of its `assets` folder, and `library.add {path: "<name>"}` from the plugin enables that file and nothing else (any other name, a path or a plugin imported without its folder is refused; the plugin gets no path back). Manage plugins lists them, the install confirmation mentions them for API 8 plugins, a bundle must ship each one it names. Estimate unchanged. Tests: `libraries_tests`, `plugin_libraries_tests` |
| 2026-12-01 | minor | Gap 6, part of #2752: a plugin panel can dock in the left sidebar: `"placement": "sidebar"` in its spec shows it under a Plugins tab on the rail (there only while such a panel is open; a newly docked panel opens it), several plugins' panels stacked, each with a close button that ends its session, its fields as wide as the sidebar allows. `floating` stays the default; `plugin.ui` reports the placement. Letting a plugin enable the libraries it ships with is not done yet. Estimate unchanged. Tests: `placement_tests`, `docked_panel_tests` |
| 2026-11-29 | minor | Gap 7: an edit inside a layer whose shadows are cast from its outline redraws the edited layer only (a frame after an edit close up 113 → 19 ms), and a layer whose only effect is such shadows, blended normally, draws without a layer of its own (#2734). Numbers unchanged |
| 2026-11-28 | minor | Gap 1: connector labels without a saved snapshot get a stand-in background pill; table cells snap to their table's grid. Gap 3: a `.fig` fidelity and pixel-diff harness with a built-in round-trip corpus and a local real-file runner (not yet run on real files). Estimates unchanged |
| 2026-11-28 | minor | Gap 24: code blocks from the toolbar's Text tools flyout and the `` ` `` key (`tool.codeBlock`), a language menu in the bar over a selected block, and handles on a block's left and right edges only (#2237, step 2); highlighting landed earlier the same day, so the line numbers and `.jam` import are what is missing. |
| 2026-11-24 | minor | Gap 7: after an edit the browser converts and uploads only the redrawn areas of the canvas image to its texture, not all of it. Numbers unchanged |
| 2026-11-24 | minor | Gap 7: a point moved in the vector editor redraws the segments that moved and their neighbours, not the vector's whole box (a full render of the view when the vector fills it). Numbers unchanged |
| 2026-11-24 | minor | Gap 7: the browser build compiles tiny-skia, tiny-skia-path and figcraft-render at opt-level 3 (the rest stays at "z" for the size gate): a full render of a close-up view took 117 ms where it took 296 ms in a 0.18.1 build; the bundle grows by about 0.2 MB. Numbers unchanged |
| 2026-11-24 | minor | Gap 7: a re-rendered area is copied into the kept canvas image row by row, not cut out and drawn (16.9 → 2.8 ms a frame for a 4.7 megapixel patch of flat fills, one thread). Numbers unchanged |
| 2026-11-24 | minor | Gap 7: a clipping frame that takes in the whole pixmap draws its children without a layer, a mask or a copy back; frame edges past the pixmap count as on whole pixels (119 → 87 ms for a view inside four nested clipping frames close up, one thread). Numbers unchanged |
| 2026-11-24 | minor | Gap 7: a drop shadow of a shape or frame with opaque paints is cast from its outline, drawn where it shows and blurred at the resolution its radius needs (`zoomed_card_timings`: 4,576 → 152 ms for a card close up, 8 bands, one thread). Numbers unchanged |
| 2026-11-19 | minor | Gap 24: code blocks, first step (`board.codeBlock`, `board.setLanguage`; a block is as tall as its lines and keeps its text plain code, #2237); the toolbar entry, language menu, highlighting, line numbers and `.jam` import are missing. |
| 2026-11-18 | minor | Gap 10: library analytics count insertions and detachments of styles and variables; modes stay on the missing list. |
| 2026-11-18 | minor | Gap 6: the plugin directory works in the browser build, so that item leaves the missing list; what's installed there lasts as long as the page. Team libraries on a server work there too. |
| 2026-11-10 | minor | Gap 24: mind maps in the UI (step 2): Shapes ▸ Mind map in the toolbar, Cmd/Ctrl+Enter and Shift+Cmd/Ctrl+Enter for a child and a sibling, Tab between siblings, the bar over a node and a branch (#2226); the "+" handles, drag to re-parent and `.jam` import are what is missing of them. |
| 2026-11-17 | minor | Gap 7: a pan past the canvas image shows a coarse image of the area around the view (desktop), not the bare page colour; `canvas.uncovered` in `ui.inspect`. Numbers unchanged. Tests: `surround_tests`, `background::tests::the_image_around_the_view_fills_what_the_render_leaves_and_the_page_colour_the_rest` |
| 2026-11-17 | minor | Gap 7: the strips a pan uncovers render in parallel bands (rows of a tall strip, columns of a wide one), 3–5× quicker pans on effect-heavy pages. Numbers unchanged. Tests: `band_tests::columns_match_one_piece_rendering`, `band_tests::a_tall_or_wide_part_of_a_view_matches_one_piece_rendering`; timings: `pan_bench_tests` |
| 2026-11-17 | minor | Gap 7: the desktop refines a zoom's preview only once the zoom has paused, as the browser does, so a full render that can't be stopped no longer holds up the next steps of a held zoom. Numbers unchanged. Test: `zoom_preview_tests::the_render_thread_refines_a_zoom_only_once_it_pauses` |
| 2026-11-12 | minor | Gap 1: the `.fig` export writes vector region paints (#2302); the 2026-10-26 "Landed" bullet no longer says the export drops them |
| 2026-11-10 | minor | Gap 13: a boolean group's corner radius rounds every sharp corner of its result (#2222); the boolean clause leaves the 2026-10-12 "Left" list |
| 2026-11-10 | minor | Gap 24: mind maps, first step (`board.mindMap`, `board.mindMapAdd`; the map lays itself out again after every edit, #2226); the toolbar entry, shortcuts, drag to re-parent and `.jam` import are what is missing of them. |
| 2026-11-03 | minor | Traditional Chinese (Taiwan) (`zh-Hant`) draft catalog: 1,975 UI strings, 641 command labels and 31 menu wordings, clean-room from the English source; zh-TW, zh-HK, zh-MO and zh-Hant read it, explicit Hans stays Simplified; Noto Sans CJK TC then Taiwan system faces; no bundled font; native review pending. Numbers unchanged |
| 2026-10-31 | minor | Gap 10: library analytics list the layers and files using each style and variable; their insertions, detachments and modes stay on the missing list. |
| 2026-10-31 | minor | Gap 15: the Controller menu names buttons as PlayStation and Switch controllers do; that item leaves the missing list. Estimate unchanged. Test: `present::tail_tests`. |
| 2026-10-30 | minor | Gap 7: text reads only the fallback fonts it draws with: a face per fallback family and style, a file's bytes shared between families, the faces worked out once per style (first text laid out: 41 font files and 265 MiB read down to 3 files and 20 MiB on a Linux machine with Noto Sans CJK). Numbers unchanged |
| 2026-10-31 | minor | Gap 6: widgets draw lines and SVG pictures (plugin API 6), so that item leaves the missing list. |
| 2026-10-31 | minor | Gap 24: connector paths can be reshaped by hand (path handles and `board.reshape`), so that item leaves the missing list. Estimate unchanged. Tests: `board_reshape_tests`, `board_line_tests`. |
| 2026-10-31 | minor | Gap 10: library analytics count insertions, and insertions and detachments week by week for a year (Show usage: the past 30 days, 90 days or year; `library.usage {days}`). Styles and variables aren't counted. Estimate unchanged. Tests: `library_actions_tests`, `inserting_library_instances_counts_them` |
| 2026-10-30 | minor | Gap 6: a widget opens its plugin's panel (plugin API 5), whose callbacks get the widget and redraw it; the Counter example sets its count from a panel. The entry's duplicated Missing text is merged. Estimate unchanged |
| 2026-10-30 | minor | Gap 4: the keyboard's Menu key opens the context menu, as Shift+F10 does (at the focused layer row or below the canvas selection, with the keyboard in the menu). egui already reported the key; FigCraft's keymap had no name or binding for it. `view.contextMenu` now takes `Menu` too, and the Context menus row is done (`layers_keyboard_tests`). Stale rows corrected: smart-selection spacing has had reorder rings since the "M1: smart-selection drag reordering" landing (the row is still partial: irregular grids and several marked layers aren't covered), and gap 4 and the parity summary quoted shortcut counts from before the last bindings (now 128 bound, none missing, 57 undocumented pinned, as `shortcut_parity_tests` counts). |
| 2026-10-30 | minor | Gap 14: a collection of this file extends (Extend collection on its row, `variable.extendCollection`), following its edits at once; extensions of this file extend again. The help center's rule that an extension takes no variables of its own is noted, not applied. Estimate unchanged |
| 2026-10-30 | minor | Gap 24: stamps stick to the objects they land on and move with them; that item leaves the missing list (the stamp wheel, emotes and stickers stay). Estimate unchanged. Test: `board_tests::stamps_stick_to_what_they_land_on` |
| 2026-10-30 | minor | Gap 10: library analytics count detached instances per component and file (reported by the file that detached them, kept by the server beside its usage, shown in Show usage and `library.usage`); insertions and counts over time remain. Estimate unchanged. Tests: `library_detach_tests` (server), `codec_tests::older_library_messages_keep_their_encoding`, `assets::library::tests::add_place_and_update_keep_overrides`, `detach_report_tests` |
| 2026-10-30 | patch | Gap 15: `proto.linkNotice` (the Actions palette, the control channel, MCP) is saved with the preferences at once, as the notice's own "Don't show this again" is, instead of only when the app quits; that note leaves the missing list. Estimate unchanged. Test: `present_links_tests::skipping_the_notice_by_command_is_saved_at_once` |
| 2026-10-30 | minor | Gap 6: plugin panels show pictures: an `image` control (`data` base64, at most 256 KB and 4,096 px a side; panel specs up to 1 MB) drawn at its size up to a field's width, named by its label, which shows instead when the picture can't be decoded. "Images" leaves the missing list; estimate unchanged. Tests: `v2_tests::panels_are_validated_and_keep_entered_values`, `plugin_panel_tests::panel_images_show_named_or_fall_back_to_their_label` |
| 2026-10-30 | minor | Gap 1: labels of connectors without a saved snapshot are kept, centred on their line (without their background), instead of skipped. Not checked on real files; estimate unchanged. Test: `fig::tests::tail::a_labelled_connector_without_a_snapshot_keeps_its_label` |
| 2026-10-30 | minor | Gap 6: widget hover styles landed (a layer's `hover` fill, stroke, opacity or text colour shown while the pointer is over it, as a live preview; `widget.hover`); the entry no longer lists hover. Estimate unchanged. |
| 2026-10-30 | minor | Gap 1: elbowed and curved connectors without a saved path no longer import as straight lines; they are routed as board connectors are (the shared `figcraft_doc::route_points`). Not checked on real files; estimate unchanged. Tests: `fig::tests::tail::connectors_without_a_saved_path_follow_their_line_style` |
| 2026-10-30 | minor | Gap 6: plugin panels and command forms take a `slider` control (a number between a required `min` and `max`), drawn as a slider with its value field beside it; the plugin is called back once when a drag ends, one undo step. "Sliders" leaves the missing list; estimate unchanged. Tests: `v2_tests::panels_are_validated_and_keep_entered_values`, `plugin_panel_tests::a_slider_calls_the_plugin_back_once_when_let_go` |
| 2026-10-30 | minor | Gap 16: `figcraft-cli connect publish` publishes a repository's `figcraft.connect.json` to a design file (links by component name, warnings for links that don't fit, `--dry-run`, exit 1 when nothing links). The CLI part leaves the missing list; the Dev Mode file-rename check remains; estimate unchanged. Tests: `files::tests::connect_publish_links_components_and_saves_the_file`, the CLI argument tests |
| 2026-10-29 | minor | Colour picker review follow-up: opening the first picker preserves a text undo interaction; placement follows the rendered sidebar; opening controls track their widget ids while moving; linked selection-colour names toggle closed; gradient variable-picker presses keep the parent open. Regression tests cover each case; estimates unchanged. |
| 2026-10-29 | minor | Colour pickers dismiss on presses outside their card, including the sidebar, and open 8 pt beside the sidebar aligned to their control (lifted to fit the screen); switching targets resets a dragged position and commits pending edits. Eyedropper sampling stays open. UI regression tests cover added fills/strokes and page colours; headline estimates unchanged. |
| 2026-10-29 | minor | Gap 7: the browser draws a zoom's full render a band at a time (eight at most), so a deep zoom no longer holds the page for the whole render; pans and edits meanwhile are patched in once it is drawn. Numbers unchanged |
| 2026-10-28 | minor | Arabic draft: 1,857 UI strings, 620 command labels, 31 menu wordings; count-neutral plurals and web font gate. Native review and panel mirroring remain open; grade and estimates unchanged. Evidence: `locales/ar.toml`, i18n catalog tests and [translation notes](translating.md#arabic-draft) |
| 2026-10-28 | minor | Gap 7: the browser refines a zoom's preview only once the zoom has paused for 120 ms, so a wheel zoom no longer runs a blocking full render between every two steps. Numbers unchanged |
| 2026-10-27 | minor | M12: the MCP agent feedback workflow landed (comments as tasks, `comment.prompt`, Copy for AI, `fix_comments` / `watch_comments`, `figcraft://comments`, a bounded event log, `events.poll` and `wait_for_changes`). Figma AI features and local models are still not started, so gap 19's missing list and estimate stand |
| 2026-10-27 | minor | M6, #1397: damaged generated FigJam shape geometry falls back to usable outer fill or stroke outlines before a rectangle; a surviving sticky author no longer suppresses the outer body-text fallback. Synthetic regressions cover both outlines, missing/invalid/blank bodies, author retention and layer budgets. Numbers unchanged. |
| 2026-10-26 | minor | M6, #1397: generated FigJam backgrounds read saved vector networks before rectangle fallback; missing or invalid generated text uses the outer text without discarding successful children or exceeding the layer budget. Regression tests cover both paths. Numbers unchanged. |
| 2026-10-26 | minor | FigJam generated sticky notes and shapes with text (#1341): backgrounds, text with its typography and paints, saved bounds and sticky author lines import as editable frame children; synthetic regressions and a local check of the report sample; native board metadata and direct `.jam` opening remain outside this fix. Numbers unchanged. |
| 2026-10-25 | minor | egui/eframe 0.37 verified for gap 18: the remaining limitations are unchanged. egui-wgpu 0.37 still picks an 8-bit sRGB surface with no colour-space option, so P3 colours outside sRGB still clip on screen; eframe 0.37 still gives only the main window an AccessKit adapter, so other windows have no screen-reader tree. Numbers unchanged |
| 2026-10-25 | minor | Known gaps from the #1311 review: gap 4, the export preview follows a slice's first export setting; gap 14, the scopes a paint style's color takes are FigCraft's own rule; gap 15, `proto.linkNotice` from the palette or control channel isn't saved until the next preferences save; gap 16, the file name field still renames in Dev Mode (to check against Figma first). Ranking and hours unchanged |
| 2026-10-24 | minor | Gap 24: the dot grid on board pages, dragging a connector's end to re-attach it, curved connectors and elbows around the objects they join landed; connector waypoints placed by hand stay missing. 30–60 h → 28–56 h; the ranking is unchanged |
| 2026-10-24 | minor | Gap 16: Measurements kept on the canvas (gap 16): `devMode.addMeasurement {from?, to?, side?}` places one between two layers, along one side of a layer or (neither) to the layer around it, stored on the layer it starts from (saved in `.figcraft`, synced, undoable; old files open without them); Dev Mode draws them as labelled redlines that follow the layers, the Inspect tab lists them (those of the selected layer, or every one on the page), places and removes them; `devMode.removeMeasurement` and `devMode.measurements` remove and list them; a copy keeps those to layers copied with it. The layers panel is read-only in Dev Mode: rows select and expand, but don't rename, reorder, hide or lock. Left: publishing mappings with a CLI; 2–4 h → 1–2 h |
| 2026-10-24 | minor | Gap 24: a shared board timer and voting sessions landed (M12); 30–60 h → 26–54 h, ranking unchanged |
| 2026-10-24 | minor | Gap 24: board templates (retrospective, brainstorm, weekly planner, flow chart, kanban board; `board.template`, a toolbar picker) and tables (`board.table`, `board.tableEdit`); 30–60 h → 26–54 h, rank unchanged |
| 2026-10-24 | minor | Gap 6: plugin widgets take text input (editable fields, `widget.setText`) and a property menu (`widget.menu`, a bar over the selected widget), plugin API 4; 8–26 h → 6–22 h; ranking unchanged |
| 2026-10-24 | minor | Gap 17: branches of a file in a live session (create, edit, review, update from main and merge while the file is in a session; the branch stays with its author and makes ids in their own client space far above the main file's; merging is one synced edit and one step of the author's undo history; peers' edits merge against the branch's own base and conflicts resolve as offline; a view link still refuses merging; a branch made outside the session that adds layers is refused with a reason); a branch's history gets entries for its creation and updates from main; the list-merge wording brought up to date with #798 (export settings and guides already merged item by item); text runs still merge whole. Ranking and hours unchanged |
| 2026-10-24 | minor | Boards (M12): a file kind of its own (`file.newBoard`, saved in `.figcraft`, carried to live-session joiners) with sticky notes, shapes with text, connectors that re-route when what they join moves (an engine recompute, the same for local edits, undo and others' edits), marker, highlighter and eraser, stamps with the placer's name, a board toolbar and a contextual bar; prototyping and Dev Mode refuse on boards; design files and boards have their own marks on tabs and file rows. New gap 24 (the board tail, 30–60 h); the ranking above it is unchanged |
| 2026-10-15 | minor | Gap 5: Turkish reviewed by a native speaker (#263), Czech (#469) and Indonesian (#477) drafts, the Japanese draft caught up (#288); Indonesian is no longer missing; counts re-measured (2,177 entries) and corrected: only Spanish is held to completeness, Russian included. Estimate unchanged at this rounding |
| 2026-10-17 | minor | The 2026-10-17 landings. Gap 1: a new Landed entry (community batches #727 and #728, then #745: instance identity and cached library components, overrides by key, text style precedence, grid track sizes, slot content, labels of connectors saved with their path, skip ink, paragraph options, list start numbers, vertical trim, per-point stroke joins, text on a path, image adjustments, images in the message, instance layers' size and resizing overrides, Hug where nothing is recorded; budgets from the file's size; the import report; a `.fig` copy from Save as; paste from another design app), its Missing list cut to what is still left, and the wrong "whether other apps open its files is unknown" replaced by what was checked; all on synthetic files, so the beta blocker and hours stand. Gap 2: server limits, log recovery and web join links in the evidence. Gap 4: menus, the Actions palette and the editor fixes (#733, #735, #736, #729), then Selection colors and smart-selection spacing (#753) landed, none compared side by side. Gap 5: catalog counts re-measured (2,272 entries; drafts at 95–99%; Indonesian, Czech, Turkish and Swedish listed). Gap 8: the Linux and BSD clipboard changes and Wayland window controls, not run there by the maintainers. Ranking and hours unchanged |
| 2026-10-15 | minor | Gap 7: bounded canvas overscan for smoother panning. Estimates and ranking unchanged. |
| 2026-10-15 | minor | Gap 16: import lines inside generated layer trees, compare with any saved version, an inspect-only Dev Mode canvas (menus and shortcuts refuse design edits), Changed in the ready list, statuses only on sections and top-level frames, read-only plugins' panels from the Inspect tab. Left: measurements kept on the canvas, a read-only layers panel, publishing mappings with a CLI; 0–1 h → 2–4 h |
| 2026-10-14 | minor | Russian catalog (M9), reviewed and approved by VanTan: all 2,165 current entries, Русский in Preferences and regional ru tags. Russian integer plurals use one/few/many; contributor display name VanTan added. Existing estimates unchanged. |
| 2026-10-13 | minor | Gap 1: the experimental `.fig` export writes instance sizes (resized, filling an auto layout, scaled), variables with modes and bindings, shared styles and variable-width strokes, and the import reads them back. Checked by opening written files in other software: resized and scaled instances keep their size and lay their layers out for it, variables with their modes and colour bindings resolve there (a frame set to another mode shows that mode's colours, also inside instances), colour, text, effect and grid styles are listed, and variable-width strokes that are the same on both sides of the path draw with their width; number, string and boolean bindings and bindings on effects, layout guides and gradient stops come across as the values they give but did not show as bound there (their entries now also name the layer field they set, not yet checked there), and strokes wider on one side of the path are written as filled outlines, no longer editable strokes there (the stroke itself is kept as plugin data and our own import puts it back; not yet checked there). Hours and the ranking unchanged |
| 2026-10-12 | minor | Gap 2: your online files landed (the app records the files it put on a server with their owner tokens, Home ▸ Online lists them and opens them again as their owner, with sharing, rename, removal and forget from the list; one request per server tells which are still there; tabs mark files in a live session). What is left is unchanged: accounts, teams and per-person permissions, shared comments and versions. Hours unchanged |
| 2026-10-12 | minor | Gap 2: sharing with a join code (Share ▸ Online or Local network, one Start sharing button, a short code to give others, one join field for a code or a link; the server names links with codes and limits wrong ones) added to the landed list; usability, so the estimate and ranking are unchanged |
| 2026-10-12 | minor | Gap 3: first measured fidelity data. Text box sizes and auto layout results of our example documents were compared with the same documents re-saved by other software; three text rules (whole-pixel line heights, advances on a 1024-per-em grid, letter spacing between glyphs only) were found and applied, and all 230 self-sizing text boxes in 7 documents now match to the pixel (one font family). Real files are still unchecked: hours and the ranking unchanged |
| 2026-10-12 | minor | Gap 2: live sessions are per document (each open file has its own session or none, several run at once, the window and the `collab.*` commands follow the file in front, closing a file ends its session only) added to the landed list; a fix, so the estimate and ranking are unchanged |
| 2026-10-12 | minor | Gap 1: the experimental `.fig` export now opens elsewhere: written files were checked by opening them in other software: layers, fills, gradients, strokes, shadows, vectors, components and text draw as in FigCraft; effects such as glass and noise, images and prototype interactions are still unchecked there, and variables are not written. Hours and the ranking unchanged |
| 2026-10-12 | minor | Gap 1: an experimental `.fig` export landed (the whole document, from the same public format notes as the import; checked only by round trips through our own importer); export hours 15–30 h → 5–15 h (checks against real files); gap 1's read tail (5–10 h) and the ranking unchanged |
| 2026-10-12 | minor | Gap 4: keyboard shortcut parity suite per platform (129 documented rows: 126 bound, 1 moved, 2 missing; 48 undocumented bindings pinned) added to the landed list; estimate and ranking unchanged |
| 2026-10-12 | minor | Simplified Chinese draft catalog (gap 5): `zh-Hans.toml` translates every UI string (1,371 keys; plurals give only `other`, and `plural_one` never picks "one"), command label (524) and menu wording (29), machine-drafted in a concise UI style with full-width punctuation and marked as a draft awaiting native review; Preferences ▸ Language lists 简体中文, System maps zh, zh-CN, zh-SG and zh-Hans to it, and Traditional Chinese (zh-Hant, zh-TW, zh-HK, zh-MO) has no catalog and stays English (or the next OS language), never Simplified. A Chinese UI draws Han in a Chinese face first (Microsoft YaHei, PingFang SC, Noto Sans CJK SC), ahead of the craft-fonts build's Japanese BIZ UDPGothic, and changing the UI language lays the CJK faces out again (switching from Japanese to Chinese no longer keeps the Japanese face in front). String counts re-measured: 1,371 UI keys, 524 command labels and 29 menu wordings (1,924 entries); the French, German, Brazilian Portuguese, Japanese and Korean drafts have 1,899 of them (the 25 newer strings read English). Gap 5 31–54 h → 29–51 h, rank unchanged |
| 2026-10-12 | minor | Latin American Spanish overlay (gap 5): `es-419.toml` lists only the 87 entries (61 UI strings, 26 command labels) whose wording differs in Latin American usage (agregar for añadir, presionar for pulsar, configuración for settings, Enter for the Intro key, control for a gamepad, resorte for a spring) and reads `es.toml`, then English, for the rest (a regional catalog overlays its language's); same tú register as Spanish; a draft awaiting native review. Preferences ▸ Language lists Español (Latinoamérica); System maps es-419, es-MX, es-AR, es-CO and the other Latin American and US Spanish tags to it, es-ES and es to Spanish. Gap 5 32–55 h → 31–54 h, rank unchanged |
| 2026-10-12 | minor | Gap 15: controller buttons on key/gamepad triggers (Windows and the browser), widgets reacting in prototypes and `proto.evaluate` landed; gap 15 now media plus controllers off Windows, 3–6 h → 2–5 h; ranking unchanged |
| 2026-10-12 | minor | Plugin directory on `figcraft-server` (publish with the server key, browse, install after a permissions confirmation, hash-checked downloads, updates by version, operator moderation) added to gap 6's landed list; gap 6 10–30 h → 8–26 h; ranking unchanged |
| 2026-10-12 | minor | Japanese and Korean draft catalogs and CJK UI fonts (gap 5): `ja.toml` and `ko.toml` translate every UI string (1,351 keys; plurals give only `other`, and `plural_one` never picks "one" in either), command label (519) and menu wording (29), machine-drafted and marked as drafts awaiting native review; Preferences ▸ Language lists 日本語 and 한국어, System picks ja* and ko*. CJK UI text renders: once the UI language, the open file's names or comments, typed text or the language picker needs Japanese kana, Hangul or Han, the desktop app appends one installed face per script to egui's fallbacks (Windows Yu Gothic UI / Meiryo / Malgun Gothic / Microsoft YaHei, macOS Hiragino Sans / Apple SD Gothic Neo / PingFang SC, Linux Noto Sans CJK; the craft-fonts build's BIZ UDPGothic first), reading only that face's file and sharing its bytes with egui (English users load none: startup and memory unchanged); the web shows Japanese and Korean only when built with craft-fonts' Noto Sans CJK (`FIGCRAFT_EMBED_CJK`), else it keeps them out of the picker and System. Gap 5 40–65 h → 32–55 h, rank unchanged |
| 2026-10-12 | minor | Plugin widgets (API 3) and the panel tail (panels side by side, colour picker on plugin fields) added to gap 6's landed list; gap 6 now 10–30 h; ranking unchanged |
| 2026-10-12 | minor | French, German and Brazilian Portuguese draft catalogs (gap 5): every UI string, command label and menu wording (1,899 entries) machine-drafted in each and marked as drafts awaiting native review, falling back to English per key (new strings need only English and Spanish); 0 counts as singular in French and Brazilian Portuguese; System picks the first OS language with a catalog (pt-PT and pt read pt-BR); long translations elide with a tooltip in dropdowns, two-column labels and the home cards. Gap 5 45–75 h → 40–65 h, rank unchanged |
| 2026-10-12 | minor | Cursor chat and spotlight in live sessions (gap 2): `/` opens a chat bubble at your pointer, a spotlight makes everyone follow your view; ephemeral presence the host validates and rate-limits. Gap 2 45–90 h → 42–84 h |
| 2026-10-12 | minor | Layers and Assets panels behaviour suite and fixes added to gap 4's landed list; ranking and hours unchanged |
| 2026-10-12 | minor | Vector multi-edit and the vector edit tail, with a behaviour suite written from the public documentation (5 tests, about 30 table rows and steps, and a junk-parameter sweep of every vector command in multi-edit mode): several vector layers are edited at once (Enter, double-click or `vector.edit.begin {ids}`; a press on another layer's point, handle or segment makes it the active layer; Shift-click, marquee and lasso select across layers; dragging, the arrows, Delete, delete and heal, mirroring, smoothing, corner radius and point caps and joins reach every layer's selected points in one undo step; the pen, bend, paint bucket, cut and eraser work in the active layer); several Bezier handles are selected with Shift-click and dragged together (`vector.edit.moveHandles`); a sharp point next to a curved segment rounds (the curve is cut where the arc meets it and keeps its shape); a point can have its own stroke cap and join (`vector.edit.strokeCap`, `vector.edit.strokeJoin`, the Point section of the Design panel; canvas, PNG, SVG and PDF, outline stroke); the Pen outside edit mode connects to one of its own points and ends the path, and continues a selected open path from an end point. Left: corner smoothing beyond rectangles, the transform box around points of several layers, per-point caps and joins on dashed, variable-width and brush strokes. Gap 9 2–5 h → 1–3 h (pen pressure on macOS and Linux tablets left, blocked on winit). Shapes & vector 98%/72% → 99%/73%, 2–4 h → 1–3 h; Figma Draw extras 80%/55% → 88%/60%, 2–5 h → 1–3 h (gap 9: pen pressure on macOS and Linux tablets left). Totals recomputed by the doc's method, which rows since the last recompute had left stale: the area table's weighted breadth is 83.7% (~83%; core 94.1%, ~94%) and ready 63.1% (~63%; core 72.1%, ~72%), hours 133–284 (core 38–83); Features (depth) 61% → 63%, 46–94 h → 34–76 h; ready for real work 52.6% (~52%); mainstream weekly areas 71.0% → 72.1% (× 0.9 × 0.9 × 0.85 = 49.7%, ~49%, rounded down); essentials unchanged (~57%); full parity ~306–595 h → ~294–572 h (on top of the rows merged since: ~301–587 h → ~289–564 h; area-table totals recomputed on the merged table and rounded down: breadth ~84%, ready ~63%, core ~94%/~72%, mainstream weekly areas 72.4%, ~49%) |
| 2026-10-12 | minor | Dev resources (gap 16): links for developers (a URL and a name) on any layer: `devResource.add` / `edit` / `remove` / `list`, undoable, saved and synced; an instance also lists its main component's (and that component's set's) links read-only with where they come from, and layers inside an instance show their main layer's; URLs are checked as web links (http or https, a host, no spaces, at most 2,048 characters) and never fetched (a link added without a name is named after its URL), opened only when clicked; the Inspect tab lists, adds, edits and removes them; `get_node` and `inspect_document` return them as `devResources`. The editor extension stays out of scope (the MCP server serves agents and editors). Dev Mode breadth 93% → 96%, ready 70% → 72%, 1–3 h → 0–1 h; feature breadth (~82%) and ready for real work (~51%) unchanged at this rounding; full parity ~304–593 h → ~303–591 h |
| 2026-10-12 | minor | Extended collections' tail (gap 14): variables a library adds to a collection this file extends now count as a library update of their own (listed by name without a copy yet) and arrive inheriting when accepted, instead of waiting for the library's next other update; a library collection that is itself an extended collection can be extended again, values flowing down the chain as each file accepts updates with every level's overrides kept (checked end to end). Styles & variables breadth 94% → 95%, ready unchanged (76%), 3–5 h → 2–4 h; gap 14 1–2 h → 0–1 h (real-library checks left); feature breadth (~82%) and ready for real work (~51%) unchanged at this rounding; full parity ~305–594 h → ~304–593 h |
| 2026-10-12 | minor | A branch's own version history and finer list merges (gap 17): versions saved or autosaved on a branch tab go into the branch (viewed, restored, renamed, deleted and duplicated there, saved in the file with it); merging adds a version to the main file's history and the merged or archived branch keeps its own; fills, strokes and effects merge item by item, conflicting only when the same item changed both ways, an item was removed on one side or both sides added different items. Comments, versions, find, misc breadth 85% → 87%, ready 60% → 61%, 2–5 h → 1–4 h; gap 17 1–3 h → 1–2 h; feature breadth (~82%) and ready for real work (~51%) unchanged at this rounding; full parity ~306–595 h → ~305–594 h |
| 2026-10-12 | minor | Comments and version history behaviour suite and fixes added to gap 4's landed list (gap 17 unchanged: a branch's own version history is still left); ranking and hours unchanged |
| 2026-10-11 | minor | `.fig` import's tail (gap 1): vectors open as editable vector networks (points, curved segments, filled areas with their winding, per-point corner radius and handle mirroring, end caps from the end points), falling back to outlines when the network is missing or damaged; sticky notes, shapes with text, connectors, tables, code blocks, slides and similar layers import as the closest frames, text layers and vectors with a warning instead of being dropped; set-variable, set-variable-mode and conditional prototype actions come across. New parsers fuzzed on fixtures generated in code. File formats 55% → 58%, 8–15 h → 5–10 h; import/export breadth 80% → 82%, ready 50% → 54%; feature and area totals and ready for real work (~49%) unchanged; beta ~173–310 h → ~170–305 h; full parity ~321–618 h → ~318–613 h |
| 2026-10-11 | minor | `.fig` import, best effort (gap 1): `.fig` files open (best effort): the zip, its deflate/zstd chunks and the kiwi schema are decoded generically and mapped by field name onto the REST importer, so pages, the layer tree, geometry, paints (styles resolved), strokes, effects, text with styled runs, vectors (as outlines), auto layout (grid included), constraints, components, sets, instances (expanded from their main with overrides, derived layout and property values), styles, variables with modes and bindings, prototyping and image fills from the archive come across; anything else is a warning. Gap 1 30–60 h → 8–15 h (vector networks, other layer kinds, real-file checks; export 15–30 h on top, as before) |
| 2026-10-11 | minor | Display P3 honest minimum (gap 18): the colour picker of a Display P3 file warns when a colour is outside sRGB (Outside sRGB, with what the canvas and exports do), and View ▸ Soft-proof sRGB (`view.proofSrgb`) stripes the canvas pixels sRGB can't show. Why the canvas still shows sRGB: wgpu 30 can present Display P3 or extended-range sRGB surfaces (Metal, DX12, Vulkan, WebGPU canvases), but eframe/egui-wgpu 0.36 configure an 8-bit sRGB surface with no option for the format or colour space, and egui's renderer writes sRGB-encoded UI colours; showing P3 needs those two upstream (or a patched egui-wgpu). Hardware 13–27 h → 12–26 h; gap 18 6–12 h → 5–11 h; percentages, feature breadth (~79%) and ready for real work (~47%) unchanged at this rounding; full parity ~363–697 h → ~362–696 h |
| 2026-10-11 | minor | Several windows (gap 18): File ▸ New window, a tab's Open in new window or a tab dragged off the tab strip opens files in another window with its own tabs, panels and canvas, sharing the files, preferences, libraries and clipboard; each window draws only when it needs to (idle: ~0% CPU), closing one closes its files after asking about unsaved changes (the main window too, which takes over another window instead of quitting; the last window quits), and the control channel and MCP open, list, focus and capture windows (`window.new`, `window.list`, `window.focus`, `window` on any request); the screen-reader tree covers the main window only (eframe 0.36), so with a screen reader running files stay tabs; one window in the browser. Hardware 55% → 60%, 13–27 h → 10–21 h; gap 18 6–12 h → 4–8 h (P3 on screen left); feature breadth (~79%) and ready for real work (~47%) unchanged at this rounding; full parity ~363–697 h → ~360–691 h |
| 2026-10-11 | minor | Localization layer landed (gap 5): per-language catalogs baked in at build time with English text as keys and fallback, placeholders and plurals, command labels by id, Preferences ▸ Language (System follows the OS or the browser) applied live and `pref.language`; English catalog and a complete Spanish draft awaiting native review. Localization 10% → 20%, 60–100 h → 45–75 h; ready for real work unchanged (~47%); full parity ~363–697 h → ~348–672 h |
| 2026-10-11 | minor | Hosting `figcraft-server`: the desktop app and `figcraft-cli` open `wss://` links (rustls with Mozilla's root certificates, always verified; `FIGCRAFT_CA_FILE` adds a private authority), releases ship the server for Linux x86_64 and aarch64, it stops gracefully on SIGTERM or Ctrl+C, and `docs/server.md` has a deployment guide (systemd unit, Caddy, nginx, Docker); percentages and hours unchanged until the next re-measure |
| 2026-10-11 | minor | Plugin panels and settings landed (gap 6, ABI v2; v1 plugins unchanged): a plugin shows a panel of notes, fields (text, number, checkbox, menu, list, colour) and buttons drawn with FigCraft's widgets; a button or a changed value calls it back with every value (same limits per callback, one undo step per callback that edits, rolled back on failure), its module staying loaded while the panel is open; `plugin.ui` / `plugin.event` / `plugin.close` drive panels headless; per-plugin settings (64 KB) kept with the preferences; the Swatch grid example gained a palette panel that remembers the last palette. Plugins & widgets breadth 35% → 45%, ready 20% → 28%, 25–55 h → 15–40 h; ecosystem 20% → 28%; feature breadth (~79%) and ready for real work (~47%) unchanged at this rounding; full parity ~373–712 h → ~363–697 h |
| 2026-10-11 | minor | Canvas fixes (gap 13 closed): boolean groups are clicked where their result is (a click in a subtracted hole reaches what's behind; with the group or an operand selected its operands are hit, so each can still be picked), a layer dragged inside a group stays in the group (frames and auto layout still take other drops), View ▸ Frame outlines and View ▸ Slices draw on the canvas, and the idle tests wait for the render thread instead of counting frames. Shapes & vector 1–3 h → 1–2 h (vector QA with real files left); percentages, feature breadth (~79%), ready for real work (~47%) and full parity hours unchanged at this rounding |
| 2026-10-11 | minor | Code connect and Dev Mode plugins (gap 16): a component or set links to its code component per language (import path, name, a template with `{property}` and `{property ? "a" : "b"}` placeholders); `inspect.code`, `inspect.componentCode` and the Inspect panel show that snippet with the instance's values (also inside generated layer trees), edited in Connect to code with a live preview; links are saved, synced and undoable, and travel as `figcraft.connect.json` (`codeConnect.export` / `codeConnect.import`). Plugins that only read run from the Inspect tab. Dev Mode breadth 80% → 90%, ready 62% → 64%, 4–8 h → 1–3 h; feature breadth (~79%) and ready for real work (~47%) unchanged; full parity ~378–722 h → ~375–717 h |
| 2026-10-11 | minor | Stretch and scatter brushes and pen pressure landed (gap 9): eight brushes drawn in code (four stretched along the path, four scattered with spacing, size, rotation and scatter jitter from a seed) in the stroke settings, drawn everywhere strokes are and flattened by outline stroke; the Pencil records pen pressure as the stroke's width profile (Windows pens, browser styluses; macOS and Linux tablets report none) and can draw with a brush; Figma Draw extras breadth 45% → 65%, ready 30% → 45%, 10–18 h → 5–9 h; Strokes 2–4 h → 1–3 h; Hardware 50% → 55%, 15–30 h → 13–27 h; feature breadth (~79%) and ready for real work (~47%) unchanged at this rounding; full parity ~378–722 h → ~373–712 h |
| 2026-10-11 | minor | Text on a path and pattern fills landed (gap 9): text follows a path or shape (start, side, alignment; edited in place; canvas, PNG, SVG and PDF; SVG `<textPath>` imports as text on a path) and pattern fills tile a layer (grid or half-shifted rows or columns, scale, spacing, alignment; live as the source changes; SVG `<pattern>`, PDF tiling patterns); Figma Draw extras breadth 45% → 65%, ready 30% → 45%, 10–18 h → 5–10 h; Text 8–14 h → 7–13 h; feature breadth (~79%) and ready for real work (~47%) unchanged at this rounding; full parity ~380–725 h → ~375–715 h |
| 2026-10-11 | minor | Team libraries on `figcraft-server` landed (gap 10): a file's library is published to the server under the file and enabled in other files by a share link (per-asset versions; updates noticed in the background and accepted with overrides kept), the server counts which files use which components, and a whole library can be swapped for another by names; Team libraries breadth 40% → 70%, ready 25% → 40%, 10–20 h → 4–8 h; collaboration 12% → 13%, 55–110 h → 49–98 h; feature breadth (~79%) and ready for real work (~47%) unchanged; full parity ~380–725 h → ~375–715 h |
| 2026-10-11 | minor | Branches landed (gap 17): File ▸ Create branch… copies the file into a branch tab that remembers its base; Review and merge shows both sides' changes (layers with Inspect-style property changes, styles, variables, comments) and the conflicts (the same property changed on both sides, or a layer deleted on one side and edited on the other), each resolved for the branch or main; merging is one undo step and archives the branch; Update from main; branches are saved in the `.figcraft` file. Comments, versions, find, misc breadth 80% → 85%, ready 58% → 60%, 4–8 h → 2–5 h; collaboration 12% → 13%; menu breadth 204/204 (the catalog gained File ▸ Create branch…); feature breadth (~79%) and ready for real work (~47%) unchanged at this rounding; full parity ~380–725 h → ~378–722 h |
| 2026-10-11 | minor | Animated GIF fills and TIFF images (gap 12, without video and HEIC): GIF fills keep the original file, show the first frame on the canvas and in exports and play in the presenter and the preview (frames decoded on first play, at most 500 frames and 128 MB; always looping; the window wakes only for a GIF's next frame); TIFF images open, import, place and paste. Paint breadth 85% → 87%, 5–9 h → 4–7 h; gap 12 6–12 h → 5–10 h (video playback and HEIC left, both needing non-Rust decoders); feature breadth (~79%), ready for real work (~47%) and full parity hours unchanged at this rounding |
| 2026-10-11 | minor | The last three catalogued menu items got commands (gap 21): File ▸ Open recent (recent files kept in the preferences, at most 20, a file that's gone greyed in the menu and dropped when picked, Clear recent), View ▸ Outlines ▸ Show outlines for selection and View ▸ Mask outlines: menu breadth 98.5% → 100% (203/203); Canvas & navigation breadth 95% → 97%, 3–6 h → 2–5 h; feature breadth (~79%), ready for real work (~47%) and full parity hours unchanged at this rounding |
| 2026-10-11 | minor | Extended collections, variables import/export and gradient stop and variant property bindings landed (gap 14): Styles & variables breadth 85% → 92%, ready 70% → 72%, 4–8 h → 1–2 h; feature breadth unchanged (~79%); ready for real work unchanged (~47%); full parity ~385–730 h → ~380–725 h |
| 2026-10-11 | minor | Collaboration wording after the standalone server: `figcraft-server` keeps many files, persisted as a snapshot plus a log of what changed (compacted, checksummed, damaged files skipped and reported), restarts lose nothing confirmed and apps resume where they were; the app publishes its file to it; share links per file let people edit or only view (the server refuses a viewer's edits), are revocable and stored as hashes; TLS comes from a reverse proxy (the desktop app has none of its own yet); percentages and hours unchanged until the next re-measure |
| 2026-10-11 | minor | Live boolean editing, Design panel arc fields, the shape builder on strokes and open paths and one-sided variable widths landed (gap 13): Shapes & vector breadth 92% → 97%, ready 66% → 68%, 8–14 h → 1–3 h; feature breadth ~78% → ~79%; ready for real work unchanged (~47%); full parity ~390–745 h → ~385–730 h |
| 2026-10-11 | minor | Collaboration wording after the collaboration polish: styles, variables, collections, modes and comments created in a live session take ids from their creator's id space (concurrent creations no longer overwrite each other; the server checks it), others' text carets and selections show on the canvas, and typing in a layer someone else is typing in says so; percentages unchanged |
| 2026-10-11 | minor | Wording only: live sessions (#104), then the browser joining them and `figcraft://` invite links opening the desktop app; percentages and hours unchanged until the next re-measure |
| 2026-10-10 | minor | Merged main after #101–#103: WASM plugins (plugins area 0% → 35% breadth, 20% ready; ecosystem 5% → 20%) and the multiplayer core without networking (multiplayer 5% → 15% breadth, 5% ready; collaboration 8% → 12%); menu breadth 97.5% → 98.5% (200/203); ready for real work ~46% → ~47%; full parity 420–790 h → 390–745 h; beta 210–380 h → 200–365 h. Fixed the stated weight sums (areas 1–16 sum to 94, total 113; percentages were already computed with those) |
| 2026-10-10 | minor | Marked beta blockers; no alpha blockers (the alpha gate passes) |
| 2026-10-10 | major | Created from the 2026-10-10 re-measure against Figma desktop 126.10.7 (replaces the gap list that lived in ROADMAP.md) |
