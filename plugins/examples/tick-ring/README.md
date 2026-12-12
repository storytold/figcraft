# Tick ring

Makes a radial ring of minute ticks and hour batons around the selected frame (or
centred on the selected layer), in one undo step:

- `mtick_0..59` — minute ticks every 6°, majors (every 5th) on their own radius/size.
- `idx_1..11` — hour batons every 30°.
- `idx_12_l` / `idx_12_r` — the 12 o'clock baton as a tangentially offset pair
  (`baton12Offset`, for dials that split the 12 baton around a logo/date).

Select the dial frame, run **Tick ring…**, tune the radii/sizes in the dialog if the
defaults (466px dial: ticks r204, batons r178) don't fit. `skip15` leaves `mtick_15`
(the 3 o'clock tick) out for a date window.

Placement is exact by construction: each rectangle is created at
`TL = orbit centre - (w/2, h/2)` with `props.rotation` set, and the engine rotates
about the rectangle's centre, so the stored centre
(`transform · (w/2, h/2)`) is the orbit point — the same centre
`tools/probe_rotation.py` measures. Validate a generated dial with:

```
python tools/probe_rotation.py <file>.figcraft <FRAME> --tick-r <r> --baton-r <r> [--baton12-offset <px>]
```

## Limits of this first version

- A **frame/section** selection gets the ticks as its children around its centre
  (the intended watchface flow). Any other selection centres the ring on that layer
  but creates the ticks on the **page** at absolute coordinates: `node.get` exposes
  no parent id, so the ticks can't be placed inside the layer's parent frame yet.
- Re-running the command adds a second ring (it does not clear or replace an
  existing one); delete the old `mtick_*`/`idx_*` layers first if regenerating.
- Colours/fills are left at the rectangle defaults; name prefixes are fixed
  (`mtick_`/`idx_`) so the probe and downstream tooling find them.
