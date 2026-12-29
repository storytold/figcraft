# Watch faces

A task-oriented flow for round smartwatch faces in FigCraft: start from the
466×466 starter, name layers for the handoff, check the dial geometry, export
slices with a manifest, and ship the AOD twin with the active frame.

## Start from the Watch face starter

The home screen's Templates tab (and File ▸ New from template…) has a
**Watch face** starter: a 466×466 round face with its AOD twin frame, hands set
to the conventional 10:08:36 preview time and preview values on the
complications (7,645 steps · 97 BPM · 80% battery). Agents get the same
template with `file.newFromTemplate {template: "watch-face"}` — see
[Starter templates](mcp.md#starter-templates). Everything in the template is
ordinary editable layers, not a locked picture. The starter frames are named
`Watch face` and `Watch face AOD`: rename them to the `S*_ACTIVE`/`S*_AOD`
pattern below (e.g. `S01_ACTIVE` / `S01_AOD`) before exporting without a
selection — the page scan only discovers that pattern, so an unrenamed
starter pair is missed entirely, and exported by selection it reports
`variant: "other"` with `aodTwin: false`.

The canvas contract the rest of this page assumes:

- Frame: **466×466**, centre **(233, 233)**.
- The active face and its AOD twin are **separate frames**, named
  `S01_ACTIVE` and `S01_AOD`. The `S` prefix needs at least one more character
  before `_ACTIVE`/`_AOD` (`S01`, `SX`, … work; plain `S_ACTIVE`/`S_AOD` are
  not discovered by the page scan).
- Store preview screenshots show **10:08:36** with the starter's preview
  values; keep the hands at those angles in the master file. The hand slices
  exported for Theme Studio are a separate copy normalized to 12 o'clock —
  see the export step below.

## Name layers for the handoff

Layer names are the bridge to decomposition into a watchface package. Prefix
every slice-candidate layer by role:

| Prefix    | Role                       | Notes |
|-----------|----------------------------|-------|
| `bg_`     | background                 | Static decoration baked into the background is *not* a separate layer (see below). |
| `time_`   | time digits                | Digit sets are reference slices; the widget itself is built from digit images. |
| `date_`   | date                       | |
| `comp_`   | complication values/rings  | e.g. `comp_steps`, `comp_hr`, `comp_battery`. |
| `hand_`   | hands                      | `hand_hour`, `hand_minute`, `hand_second`… are the rotating hands; `hand_cap`/`hand_cap_aod` are the stationary centre caps — exported as drawn, with no rotation workflow (see the export step). |
| `aod_`    | AOD-only elements          | Grey, reduced set for the twin frame. |
| `label_`  | static labels              | |

Ticks and batons conventionally use `mtick_*` / `idx_*` names — note that the
dial-slices role map has no tick/baton role: `mtick_*` and `idx_*` layers list
as `unclassified` in the manifest, deliberately so (they are dial furniture,
not Theme Studio widget roles), and they stay `unclassified` after any naming
pass. Static decoration
(rings, markers, fumé) belongs *inside* the background slice, not in its own
layer: every variable element is its own slice, static ornament is baked in.
Unprefixed layers still export — they list as `unclassified` in the manifest —
but a handoff with many of them is a naming pass waiting to happen.

## Check the dial before slicing

Run through these before exporting (the same rules the production pipeline
audits with):

1. **Size:** the frame is exactly 466×466.
2. **Overflow:** no painted element's actual corners reach past **r=219** from
   the centre (233, 233) — the bezel-safe radius. Past the **r=205** content
   boundary is a warning, not a failure; ticks, track rings and hands reach
   r209–214 by design and are reported together, not per element. Text boxes
   warn past r=221 (box corners are not glyphs). `bg_` layers and arc/progress
   paths are exempt by construction. Judge painted content, not layout boxes:
   a container with no visible paint of its own — no fill, stroke **or**
   effect — paints nothing itself, so it is exempt: the starter's
   `comp_stats` row (466 px wide at y=348, its box corners about r260 from
   the centre) must not fail this rule, and its painted children are judged
   on their own instead. A fill-free frame that still draws a visible stroke
   or effect is **not** exempt — it is judged on its own box like any other
   painted element. For a rotated element, use its actual
   (rotated) corners, not the corners of its axis-aligned bounding box, which
   overstates the reach.
3. **Rotation sanity:** rotated ticks, batons, rays and hands are expected;
   a rotated text, background, ring or unknown-pattern layer usually means a
   drag went wrong — look at it before slicing.
4. **Hands present:** at least the hour and minute hands exist (`hand_*`),
   with batons/indices (`idx_*`/`mtick_*`) if the design has them.
5. **AOD twin:** `…_AOD` exists next to every `…_ACTIVE` frame you ship. The
   [AOD twin](../plugins/examples/aod-twin/README.md) example plugin makes it from the
   selected active frame (duplicate, strip everything but `time_*`/`date_*`, rename).

## Export slices with a manifest

The [Dial slices](../plugins/examples/dial-slices/README.md) example plugin is
the handoff bridge (read-only; it exports no PNGs itself):

1. Select the dial frame — or select nothing to scan the page for
   `S*_ACTIVE`/`S*_AOD` frames.
2. Run **Dial slices → Export slice manifest…** and save the offered
   `MANIFEST.json`.
3. Export each listed layer from FigCraft as a tight-cropped 1× RGBA PNG
   (`contentsOnly`), except the entries baked into the frame background (see
   below), named as the manifest's `file` field says
   (`A100_001_<layer>.png`, sequence continuing across frames). If bulk import
   ever rejects the suffixed names, fall back to plain `A100_xxx.png` and work
   from the manifest mapping. Hands are the one kind of slice **not** exported
   as drawn: Theme Studio expects a rotating hand image to start at
   12 o'clock and rotates it from there about its pivot (see Huawei's
   [watch face production guide](https://developer.huawei.com/consumer/en/doc/content/production-example-0000001530293740/)),
   so export each rotating hand — `hand_hour`, `hand_minute`, `hand_second`
   and their `_aod` variants — from a copy rotated back to 12 o'clock and keep
   the master file at the preview angles for screenshots. Making that copy
   takes two steps, because entering 0 in the Rotation field alone preserves
   the layer's box centre (the preview hand's centre sits offset from the
   dial centre, so the upright hand would keep that offset): after zeroing
   the rotation, set the copy's position so the axle lands back on the dial
   centre — box top-left at (233 − width/2, 233 − hand length) for a hand of
   the given width and length (the starter's hour hand: x=227.5, y=100). The
   starter's preview hands sit at 304.3° / 51.6° / 216° for 10:08:36.
   Exporting the preview-rotated hand as drawn would bake that angle into the
   slice and shift every shipped hand by it. The
   centre caps are the exception to the `hand_*` prefix: the starter's
   `hand_cap` and `hand_cap_aod` are stationary ellipses that never rotate,
   so export them as drawn — no rotation copy, and no Rotate Point to enter
   for them in Theme Studio. Include the root frame's
   background fill in the exported images for both the active and AOD faces — the starter frames
   carry it as the frame fill (`Dial/Background` on the active face, black on
   the AOD twin), so export through a path that includes that fill (for
   example by keeping a `bg_` ground layer as the rearmost layer of the
   background slice only, or exporting the frame itself as the background
   slice) rather than layer-only transparent crops, which lose the dial ground
   behind the ticks and hands. The tight-cropped 1× RGBA requirement is
   unchanged.

   Isolate the background before exporting the frame itself: hide every layer
   that also ships as a slice of its own — hands (`hand_*`), complications and
   their children (`comp_*`), time digits (`time_*`), date and signature
   widgets — so the frame renders only the ground and the static ornament
   (ticks, rings, fumé). Exporting the unchanged frame bakes fixed copies of
   the hands and complications into the background PNG, underneath the
   dynamic slices that repeat them; restore visibility after the export.

   Skip only the manifest entries your chosen background export actually
   baked in. Exporting the (isolated) frame itself bakes in the starter's
   `bg_dial` ground and its `mtick_*`/`idx_*` ticks and rings, so those entries
   ship only through that PNG, never as their own files — otherwise the same
   pixels ship twice, overlapping. If a separate `bg_` ground layer is your
   background export instead, only that layer's own artwork is in the PNG:
   the `mtick_*`/`idx_*` ticks and rings beside it are **not** baked in, so
   export those entries separately (or fold them into the background slice
   before exporting it) — skipping them there would lose the dial furniture.

   Give the frame background export its own mapping, since the manifest lists
   the frame's descendants and not the frame itself: the frame PNG therefore
   has no `file` or placement entry, and must not reuse a child layer's.
   Continue the manifest's sequence with the frame's name in the layer slot
   (`A100_<n>_S01_ACTIVE.png`, `A100_<n>_S01_AOD.png`). Its placement is the
   frame origin, not a tight-bounds estimate — provided the actual export
   bounds match the frame: the slice covers the full 466×466 canvas with its
   top-left at (0, 0), so `offsetFromCenter` is (0, 0) and
   `tightBoundsEstimate` is the whole frame box, not the ornament's content
   bounds. Verify the exported PNG really is 466×466: a frame shadow or blur
   reaching outside the frame makes the export larger and start outside the
   frame origin, and placing that PNG at (0, 0) would shift the background
   against every slice. When the bounds differ, derive the placement from the
   actual exported bounds instead — top-left at the frame origin plus
   (export minimum − frame minimum), `offsetFromCenter` the exported centre
   minus the dial centre (233, 233) — and record those values.

   Keep the ground layer in the background slice only. Hand and complication
   slices stay transparent: a dial-sized ground placed behind a hand slice
   rotates with that hand and covers the other slices.

Containers and their children both appear in the manifest (the starter's
`comp_stats` row is listed beside `comp_steps`/`comp_hr`/`comp_battery`).
Export only one level per slice: for separate complication widgets, export
the *child* entries and skip the container entry; use the container entry
only when that whole group should ship as one combined PNG instead of its
children — never both, or the same pixels ship twice.

Placement notes (see the plugin README for the full schema): `localBounds` is
the layer's local box, `tightBoundsEstimate` grows it by outside stroke and
visible shadow/blur reach the way the exporter frames the crop, and
`offsetFromCenter` is computed from that estimate. A tight-cropped PNG does
not start at (0,0) — `tightBoundsEstimate` is its canvas position inside the
frame. For rotating hands, record the Rotate Point inside the tight crop,
measuring **both** coordinates from the export origin (the PNG's top-left as
exported at 1×, which is the top-left of the painted bounds including
effects): on the upright crop the axle lies on the hand's axis one
hand-length from the tip edge, horizontally at the axle's distance from the
crop's left edge. Do not derive either coordinate from the PNG size or the
hand's length alone. Horizontally, at 1× FigCraft rounds the starter's
2.5 px-wide second-hand crop up to a 3 px PNG while keeping the crop origin
fixed, so the axle is 1.25 px from the left edge — halving the PNG width
would give 1.5 px. Vertically the same applies: a shadow that extends the
starter hour hand's crop 8 px above its tip puts the axle 141 px below the
PNG's top edge, not 133 px. An asymmetric shadow or blur can likewise shift
the crop origin away from the tip, so read both offsets from the actual
export bounds. Measure it from the crop itself, not
from the dial centre: zeroing a preview hand's rotation preserves its box
centre, so with the starter's hour hand the dial centre minus that crop's
top-left comes to about (50.5, 109.2) — outside the 11 px-wide PNG — while
the axle in that same crop is at (5.5, 133). Do not copy the manifest's
`pivotCandidate` as the Rotate Point either: it is the local-box centre,
which coincides with the pivot only for a hand symmetric about the centre
(length equal to tail). The starter's hands are not symmetric — on their
upright crops the pivot sits, from the top edge, 133 of 157 px down for the
hour hand (box-centre candidate 78.5), 195 of 223 px for the minute hand
(candidate 111.5), and 200 of 248 px for the second hand (candidate 124),
on the hand's axis horizontally; entering the candidate instead would
rotate each hand about the wrong point even with Position set to (233, 233).
The estimate is always an
estimate, even where `placementReliable` is `true` — a sharp-mitered star, for
instance, can paint past the estimate's corners while the flag stays true —
so verify placements against the actual exports in every case, not only where
the flag is `false`.

## Export a digital watchface resource ZIP (466×466)

For a narrow digital 24-hour reference workflow, the desktop editor can
render a paired ACTIVE and AOD resource archive from native FigCraft layers.
This is separate from the manual analog slicing workflow above.

1. Prepare two separate top-level 466×466 frames on the same page of a
   small Design file, without embedded images or published library data.
   The analog starter is not an eligible pair. In **Local variables**, make
   these local variables with literal values:

   | Variable | Type | Example value(s) |
   |---|---|---|
   | Diameter | Number | 466 |
   | Radius | Number | 233 |
   | Background | Color | Day `#17233F`, Night `#08090B` |
   | Digits | Color | Day `#C8A170`, Night `#5E665D` |

   Use a single-mode collection for the two numbers, and a palette collection
   with Day and Night modes for the colors. Set the palette mode explicitly
   on each frame (Day for ACTIVE, Night for AOD); the child inherits the
   mode. A single-mode collection needs no explicit mode. Aliases, extended
   collections, overrides and missing mode values are not supported.

   Use the Design panel variable picker for each bound property below.

   - **Frame:** set both dimensions to Fixed size and bind `width` and
     `height` to Diameter. Bind the uniform `cornerRadius` to Radius (round corners,
     zero smoothing); enable Clip content. Add exactly one solid opaque
     fill and bind it to Background. Enable horizontal auto layout with
     no wrap, center alignment on both axes, zero gap and zero padding on
     all sides; leave the other layout settings at their defaults.
   - **Text:** make the frame's only direct child an ordinary text layer
     with a literal valid 24-hour time such as `08:15`. Set both dimensions
     to Hug contents and choose **Auto width** in the text settings
     (width-and-height auto-resizing). Give it one solid opaque text fill bound
     to Digits, with no other bindings (the time text itself is not bound).
     Use an installed exact font face, for example Liberation Mono Regular
     at 40 px, containing all digits and the colon. Font substitution and
     font-axis variations are refused. Use plain, unstyled text without
     mixed runs, lists or text paths.
   - The first/only paint's color binding (`fills/0/color` or the legacy
     `fill` spelling) must be the only paint binding on each node. The
     frame has exactly four bindings: width, height, uniform corner radius
     and first fill; the text has only its first fill binding. The cached
     dimensions, radius and solid paint colors must equal the resolved
     variable values. Keep both nodes visible and fully opaque with default
     blend modes and no strokes, effects, masks, rotation, scale, motion or
     interactions. The text box must stay centered entirely inside the
     circular frame at every sampled time.

   Select exactly the two finished frames.
2. Choose **File ▸ Export… ▸ Watchface resource ZIP (HWHD09)**. Assign ACTIVE
   explicitly (the second frame becomes AOD); the frame names are only hints.
3. For each mode, provide the local pixel X, Y, Width and Height of five
   distinct opaque cells: hour tens, hour ones, colon, minute tens and minute
   ones. All 40 fields must contain whole-pixel values; positions can be
   zero, sizes must be positive, and the cells must fit and be ordered
   left to right without overlap. Each field has a mode, role and coordinate
   accessibility name.

   With both tables empty and ACTIVE assigned, choose **Suggest cells**
   to derive cell bounds from the exact font and layout across all 1,440
   minutes in each mode. Review all ten suggested cells, edit any value as
   needed, and choose **Apply suggested cells** explicitly. This fills the
   setup fields; it does not build or save a ZIP. You can cancel or discard
   suggestions and enter the dimensions manually instead. Changing ACTIVE
   clears the tables. Unsupported layouts and overlapping or out-of-bounds
   proposals are refused rather than guessed.

   For the example Liberation Mono Regular 40 px design, the synthetic
   integration fixture uses five 24×76 cells at y=195 and x=172, 196, 220,
   244, 268 in each mode. These are example coordinates, not a general
   preset. Suggestions check glyph geometry, not final rendered pixel
   reconstruction: the exhaustive build in the next step remains required.
4. Choose **Build resource ZIP**. The native renderer checks all 1,440
   minutes of a day in each mode (2,880 samples). It requires the same
   static backing and exact pixel reconstruction from the collected cell
   variants at every sampled time. A mismatch or unsupported input refuses
   the build rather than approximating it. The source design is unchanged.
5. When the build is ready, save a new `.zip` in a trusted local directory
   on a filesystem supporting hard links. Existing destinations are not
   replaced; changes to the source document or export setup invalidate a
   pending result. The archive contains its reference manifest, full-frame
   static backing PNGs and the two modes' digit and colon cell PNGs.

This is a user-initiated desktop export, not a new CLI or MCP command.
It does **not** create a Huawei HWT file, animate a watch, package analog
hands or complications, implement 12-hour time or verify a device or
vendor submission. Use the separate handoff workflow for those tasks.
The existing analog starter is not an eligible digital export pair.

## The AOD twin rule

- The AOD face is a **separate frame** (`S01_AOD` next to `S01_ACTIVE`) with a
  grey, reduced complication set — fewer, dimmer elements, same layout
  positions.
- It ships **inside the same package** as the active face (the Screen-off mode
  of the same Theme Studio project); it is never exported on its own. A
  package with no AOD twin must not make AOD claims in its description.
- `dial-slices` reports `aodTwin` per frame from the frames it discovered, so
  run it with both frames selected (or nothing selected) when you need the
  twin check to be meaningful.
