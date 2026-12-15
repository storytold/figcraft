# Dial power

Estimates the selected dial frame's power draw **from its layers**, with
no PNG export: the dial circle is sampled on a 2px grid, each sample
composites the frame fill and every covering sibling layer in stacking
order, and the report carries the team's usual measures —

- `nonblackPct`: share of known samples with `max(R,G,B) > 24` (the swarm
  definition; Huawei's official AOD gate counts any non-`#000000` pixel
  instead — the two differ on faint pixels, don't mix them);
- `brightPct`: share in the RRMS bright box `R>168 ∧ G>168 ∧ B>128 ∧
  A>168` (the export-blocking "overall luminance" gate is <50%);
- `aplLinearPct`: gamma-2.2 linearized channel average (the Dong-model
  proxy — a relative ranking signal between variants, never a watt claim);
- `worst200Pct`: densest 200x200 window's nonblack share (official gate
  <60%).

## Approximations (read before quoting a number)

- **Solid fills only are priced.** Gradients, images and other paints
  count as *unknown* (reported as `unknownPct`, excluded from the other
  denominators) — tracked through the whole stack, so an opaque solid
  above one makes its samples known again and a translucent one doesn't.
  A visible stroke on an otherwise transparent layer counts as unknown
  only inside its stroke band (rectangle border / ellipse rim / the
  segment of a horizontal or vertical line, whose box has a zero
  dimension), so a
  stroke-only ring's interior still prices the layers below it; strokes
  over solid fills are ignored. Zero-opacity paint (fill, layer or
  stroke) paints nothing. Fills within a layer composite in order (layer
  opacity applies once, afterwards); the frame's `reverseZ` stacking is
  honoured at paint-run granularity (a mask and the layers above it form
  one run; `reverseZ` reverses runs), and the layers above a mask
  composite into one layer whose result is then scaled **once** by the
  mask's coverage at each sample, as the renderer applies it (in its
  8-bit mask steps, so an opaque white luminance mask is full
  coverage): a **vector** mask counts its shape (bounds, or ellipse) fully
  whatever its paint or opacity; an **alpha** mask (the default)
  scales by its painted alpha (composited fill alpha × layer opacity);
  a **luminance** mask scales by that alpha times its painted
  luminance (`0.2126R + 0.7152G + 0.0722B`) — so a black luminance
  mask, a transparent alpha mask or a leaf mask with no paint at all
  hides its content completely. Unpriceable mask paint (e.g. a
  gradient, or a group mask, whose paint comes from descendants this
  estimator does not fetch) makes the covered samples unknown. Coverage applies whether or not
  the mask is shown; a shown mask also paints beneath its content.
  The frame's own opacity applies to its
  whole assembled contents, as the renderer does it. Measurements that
  cannot be taken (no known samples, or no 200px window fits the frame)
  report `null` / "n/a", never a measured-looking 0.
- Coverage is the layer's axis-aligned `absoluteBounds` box, so rotated
  or round layers overestimate their area, and text prices its whole box
  (mostly transparent in reality) — treat the result as an upper-bound
  estimate for ranking variants, and confirm anything near a gate with
  the PNG pipeline (`tools/measure_power.py`) and Theme Studio's own
  pixel check.
- Only immediate children composite; nested groups price as their own
  fill over their whole box. Blend modes other than Normal are not
  modelled (the top solid fill wins).
- The dial is the frame's smaller side centred on the frame; samples
  outside that circle don't count.

Read-only: it changes nothing — run it on the active frame and on its
`_AOD` twin to compare the two variants before exporting.
