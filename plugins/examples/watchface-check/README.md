# Watchface check

Read-only dial audit for the selected frame(s) — or, with no selection, every
`S*_ACTIVE`/`S*_AOD` frame on the page. It reports problems; it never fixes
them (no renames, no writes).

## Checks

Per frame:

| Check | Rule |
|---|---|
| `size` | The frame's local size is exactly 466×466 (warn otherwise) — a locally 466×466 frame rotated on the canvas passes, judged by its local size rather than its axis-aligned box. |
| `aod-twin` | The `_ACTIVE` ↔ `_AOD` twin frame was among the discovered frames (warn if missing). The check is suffix-based: it applies whenever the frame name ends in `_ACTIVE` or `_AOD` (any prefix — `Promo_ACTIVE` expects `Promo_AOD`) and is skipped only when the name carries neither suffix. |
| `overflow-fail` | A visible non-text layer's farthest actual corner radius from the dial centre exceeds **r219** (the bezel-safe radius). `bg_*`, `prog_*`/`*_arc` layers are exempt, as in the production audit. Paintless containers (frames/groups with no fill, stroke or effect of their own, like the starter's `comp_stats` row) are exempt too — they paint nothing at their own box; their painted children are judged individually. When the dial centre or a visible layer's bounds are unreadable the check is `skipped`, never pass. |
| `overflow-warn` | Past the **r205** content boundary: per-layer warnings, with dial furniture (`mtick_`, `idx_`, `h24_tick_`, `hand_`, tracks) aggregated into one line. Text boxes warn past r221 (box corners are not glyphs). Same exemptions and unreadable-bounds skips as `overflow-fail`. |
| `hands` | At least one `hand_*` layer is present. |
| `batons` | At least one `idx_*` layer is present. |

Corner radii are computed from each layer's actual corners: its local box
rotated by its effective rotation (its own plus its ancestors', including the
frame's) about its centre, measured from the dial centre (the frame box's
centre in page coordinates). Inspection does not report the ancestors above
the frame itself, so their rotation is recovered from the reported boxes:
the shared ancestor rotation must keep every layer's and the frame's
axis-aligned box consistent with its local size and below-frame rotation.
Box dimensions fix neither the sign of that rotation nor a reflection
above the frame (inspection reports no flip), so several candidates can
survive together; when they would classify a layer differently, the
overflow checks are `skipped` as indeterminate instead of guessing an
orientation. Output is one log line per check plus a summary result:
`{frames: [{name, width, height, variant, aodTwin, checks: [{id, status, detail}]}], fails, warnings, truncated, skippedNonFrame}`.

## Limits

- At most 10,000 layers are examined per run and page discovery returns at
  most 10,000 FRAMEs (`truncated` in the result says when either budget was
  hit, and the notification says the manifest of results is partial).
- Corner radii come from the layer's local box at its effective rotation;
  stroke and effect reach outside that box is not counted, and sparse shapes
  (spirals, arcs) are still approximations to confirm visually — arcs/progress
  paths are exempt. A layer whose local size was not reported falls back to
  its axis-aligned box corners, which overstate rotated layers. When no
  ancestor candidate stays consistent with the reported boxes (for example
  a scaled ancestor), a layer's enclosing-box reach is reported only as a
  warning labelled an estimate — it never fails overflow-fail on its own.
  Names in details and in the report are display-bounded (512 chars,
  prefix and suffix preserved) while all matching and exemption logic runs
  on the full names; the serialized report is additionally bounded under
  the host's one-message cap. Hidden ancestors above the frame are likewise
  not reported, so effective visibility starts at the frame itself.
- `aodTwin` reflects only the frames this run discovered (selection or page
  scan); a twin outside that set reads as missing.
- This mirrors the local production audit's rules (r219 fail / r205 warn);
  text-box overlap and sub-container containment checks from that audit are
  not part of this plugin yet.
