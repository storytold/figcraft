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
  `S01_ACTIVE` and `S01_AOD` (any `S*` prefix works the same way).
- Store preview screenshots show **10:08:36** with the starter's preview
  values; keep the hands at those angles in the master file.

## Name layers for the handoff

Layer names are the bridge to decomposition into a watchface package. Prefix
every slice-candidate layer by role:

| Prefix    | Role                       | Notes |
|-----------|----------------------------|-------|
| `bg_`     | background                 | Static decoration baked into the background is *not* a separate layer (see below). |
| `time_`   | time digits                | Digit sets are reference slices; the widget itself is built from digit images. |
| `date_`   | date                       | |
| `comp_`   | complication values/rings  | e.g. `comp_steps`, `comp_hr`, `comp_battery`. |
| `hand_`   | hands                      | `hand_hour`, `hand_minute`, `hand_second`… |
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
2. **Overflow:** no non-text element's corners reach past **r=219** from the
   centre (233, 233) — the bezel-safe radius. Past the **r=205** content
   boundary is a warning, not a failure; ticks, track rings and hands reach
   r209–214 by design and are reported together, not per element. Text boxes
   warn past r=221 (box corners are not glyphs). `bg_` layers and arc/progress
   paths are exempt by construction.
3. **Rotation sanity:** rotated ticks, batons, rays and hands are expected;
   a rotated text, background, ring or unknown-pattern layer usually means a
   drag went wrong — look at it before slicing.
4. **Hands present:** at least the hour and minute hands exist (`hand_*`),
   with batons/indices (`idx_*`/`mtick_*`) if the design has them.
5. **AOD twin:** `…_AOD` exists next to every `…_ACTIVE` frame you ship.

## Export slices with a manifest

The [Dial slices](../plugins/examples/dial-slices/README.md) example plugin is
the handoff bridge (read-only; it exports no PNGs itself):

1. Select the dial frame — or select nothing to scan the page for
   `S*_ACTIVE`/`S*_AOD` frames.
2. Run **Dial slices → Export slice manifest…** and save the offered
   `MANIFEST.json`.
3. Export each listed layer from FigCraft as a tight-cropped 1× RGBA PNG
   (`contentsOnly`), named as the manifest's `file` field says
   (`A100_001_<layer>.png`, sequence continuing across frames). If bulk import
   ever rejects the suffixed names, fall back to plain `A100_xxx.png` and work
   from the manifest mapping. Include the root frame's background fill in the
   exported images for both the active and AOD faces — the starter frames
   carry it as the frame fill (`Dial/Background` on the active face, black on
   the AOD twin), so export through a path that includes that fill (for
   example by keeping a `bg_` ground layer as the rearmost layer of each
   slice, or exporting the frame itself as the background slice) rather than
   layer-only transparent crops, which lose the dial ground behind the
   ticks and hands. The tight-cropped 1× RGBA requirement is unchanged.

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
frame. For hands, `pivotCandidate` is the local-box centre; the slice-internal
Rotate Point is entered separately in Theme Studio, and (233, 233) is the
canvas centre/Position, not a copy-paste pivot. The estimate is always an
estimate, even where `placementReliable` is `true` — a sharp-mitered star, for
instance, can paint past the estimate's corners while the flag stays true —
so verify placements against the actual exports in every case, not only where
the flag is `false`.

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
