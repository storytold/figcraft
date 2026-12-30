# Dial slices

Writes the handoff slice manifest (`MANIFEST.json`, through the host's Save
dialog) for watch dial frames: the selected frame(s), or — with no selection —
every `S*_ACTIVE` / `S*_AOD` frame on the current page. Read-only: it exports
no PNGs and renames nothing. The PNG slices themselves are exported from
FigCraft by hand, following this manifest (production pipeline Step 4).

## Usage

1. Select the 466×466 dial frame (or leave the selection empty to scan the page
   for `S*_ACTIVE`/`S*_AOD` frames).
2. Run **Dial slices → Export slice manifest…** ("Include layers inside" lists
   the layers inside the frame).
3. Save the offered `MANIFEST.json` next to your slice exports, then export
   each listed layer as a tight-cropped 1× RGBA PNG named as in the manifest.

## Manifest schema

```jsonc
{
  "plugin": "dial-slices",
  "truncated": false,            // incomplete: layer budget (10,000) hit, or the FRAME-filtered discovery total exceeded the returned ids
  "frames": [
    {
      "name": "S01_ACTIVE",      // frame layer name
      "width": 466,              // frame size (absoluteBounds; null if unknown)
      "height": 466,
      "variant": "active",       // active | aod | other (from the name suffix)
      "aodTwin": false,          // the _ACTIVE<->_AOD twin was among the discovered frames
      "layers": [
        {
          "file": "A100_001_bg_dial.png",   // intended slice file (sequence, then layer name)
          "layer": "bg_dial",
          "type": "FRAME",
          "role": "background",  // bg_->background time_->time date_->date comp_->complication
                                 // hand_->hand aod_->aod label_->label, else "unclassified"
          "localBounds": { "x": 8, "y": 8, "width": 450, "height": 451 },  // frame-relative local box; null if unknown
          "tightBoundsEstimate": { "x": 8, "y": 8, "width": 450, "height": 451 },  // local box grown by outside stroke + visible drop-shadow/layer-blur reach; null if unknown
          "placementReliable": true,   // false when an effect/stroke input could not be accounted for
          "offsetFromCenter": { "dx": 0, "dy": 0.5 },             // tightBoundsEstimate centre vs frame centre; null is unknown
          "pivotCandidate": null // hand_* only: localBounds centre in frame coordinates
        }
      ]
    }
  ]
}
```

Notes on the mapping:

- Slice files follow the pipeline naming (`A100_001_<layer>.png`, sequence
  continuing across frames). If bulk import ever rejects the suffixed names,
  fall back to plain `A100_xxx.png` and work from the manifest mapping — the
  `file` field is the only place the name lives.
- The manifest keeps the full original name in `layer`. It shortens long
  names only in the ASCII filename so each filename fits in 255 bytes.
  The sequence keeps filenames unique even when shortened names match.
  The full path may still exceed your system's path limit.
- `localBounds` is the layer's local box (the host exposes no tight/export
  bounds to plugins). `tightBoundsEstimate` mirrors the exporter's own
  framing (`grow_by_export_effects`): the local box grown by the outside
  stroke (full weight outside, half at centre alignment), then the combined
  layer-blur/texture reach (blurs at 1.5×radius, quadrature), then unioned
  with each visible drop shadow grown by 1.0×radius + spread around the
  blurred box and translated by its offset. It is still an estimate — sharp
  mitered stroke corners, width profiles and unknown effect kinds can paint
  past it, which `placementReliable: false` flags for the last of those — and
  `offsetFromCenter` is computed from the estimate, while `pivotCandidate`
  stays at the local-box centre. Verify placements against the actual
  exports; tight-crop placement cannot be derived exactly from this data
  alone (text glyphs and corner mitres are the known gaps).
- `pivotCandidate` is the local-bounds centre only. The slice-internal Rotate
  Point is entered separately in Theme Studio (it cannot be derived here); the
  (233,233) canvas centre is a Position value, not a copy-paste pivot.
- Container `tightBoundsEstimate` values are built bottom-up like the
  exporter's painted-bounds walk: visible children's estimates are unioned
  per paint run (a visible mask plus the siblings above it), each run's union
  is intersected once with the mask's tight area (a shown mask contributes
  itself instead), invisible and paintless children contribute nothing, and
  the container's own effects grow the result. `placementReliable: false`
  also flags non-rectangular mask geometry (rectangle intersection is then
  only an approximation) and containers whose traversal was cut short by a
  layer cap.

## Limits

- At most 10,000 layers are listed per run, and page discovery returns at most
  10,000 FRAMEs (`truncated` says when either budget was hit, so the manifest
  never claims completeness it did not earn); each layer is read with one
  targeted `node.get`, never one whole-frame read. Root discovery reads are
  light (name/type/bounds only, no paint fields), so a wide frame's immediate
  children cannot inflate the discovery reply. One residual: a very wide
  container's *own* targeted read still serializes its immediate children's
  requested fields at depth 1 — an extremely wide, paint-heavy container can
  hit the host's 16 MiB reply limit and abort the run with a host error (no
  manifest is saved) even under the layer cap.
- Local bounds are frame-relative by world-coordinate difference and describe
  the local box, not the painted area (see the mapping note above); rotated
  layers report their world axis-aligned bounds, so offsets for rotated pieces
  are approximations to confirm in Theme Studio.
- `aodTwin` reflects only the frames this run discovered (selection or page
  scan) — a twin that was neither selected nor on the scanned page reads
  `false`.
- Mask runs are intersected as rectangles (the mask's tight AABB): exact only
  for axis-aligned rectangular masks — rotated masks are AABB approximations,
  and non-rectangular mask geometry is flagged `placementReliable: false`.
- The manifest records intent, not the exported PNGs: file sizes, tight-crop
  and set-uniformity gates are checked on the actual exports (pipeline Step 4).
