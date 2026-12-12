# Watchface check

Read-only dial audit for the selected frame(s) — or, with no selection, every
`S*_ACTIVE`/`S*_AOD` frame on the page. It reports problems; it never fixes
them (no renames, no writes).

## Checks

Per frame:

| Check | Rule |
|---|---|
| `size` | The frame is exactly 466×466 (warn otherwise). |
| `aod-twin` | The `_ACTIVE` ↔ `_AOD` twin frame was among the discovered frames (warn if missing). The check is suffix-based: it applies whenever the frame name ends in `_ACTIVE` or `_AOD` (any prefix — `Promo_ACTIVE` expects `Promo_AOD`) and is skipped only when the name carries neither suffix. |
| `overflow-fail` | A visible non-text layer's farthest corner radius from the dial centre exceeds **r219** (the bezel-safe radius). `bg_*`, `prog_*`/`*_arc` layers are exempt, as in the production audit. |
| `overflow-warn` | Past the **r205** content boundary: per-layer warnings, with dial furniture (`mtick_`, `idx_`, `h24_tick_`, `hand_`, tracks) aggregated into one line. Text boxes warn past r221 (box corners are not glyphs). |
| `hands` | At least one `hand_*` layer is present. |
| `batons` | At least one `idx_*` layer is present. |

Corner radii are computed from each layer's frame-relative `absoluteBounds`
box (all four corners, so rotated layers are measured by their rotated corner
extremes). Output is one log line per check plus a summary result:
`{frames: [{name, width, height, variant, aodTwin, checks: [{id, status, detail}]}], fails, warnings, truncated, skippedNonFrame}`.

## Limits

- At most 10,000 layers are examined per run and page discovery returns at
  most 10,000 FRAMEs (`truncated` in the result says when either budget was
  hit, and the notification says the manifest of results is partial).
- `absoluteBounds` is the layer's world axis-aligned box: for rotated layers
  the corner radius is computed from that box's corners, which can overstate
  sparse shapes (spirals, arcs) — arcs/progress paths are exempt, the rest
  are approximations to confirm visually.
- `aodTwin` reflects only the frames this run discovered (selection or page
  scan); a twin outside that set reads as missing.
- This mirrors the local production audit's rules (r219 fail / r205 warn);
  text-box overlap and sub-container containment checks from that audit are
  not part of this plugin yet.
