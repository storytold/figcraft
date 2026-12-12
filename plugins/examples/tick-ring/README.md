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
(`transform · (w/2, h/2)`) is the orbit point.

## Validating a generated dial

The centre formula is pinned by the crate's own tests (fake-host recordings of every
creation call, centres checked against the orbit formula):

```
cargo test --manifest-path plugins/Cargo.toml -p tick-ring
```

To check a real dial by hand, use `node.get` on a few ticks: a rotated rectangle's
centre is the centre of its `absoluteBounds` (the bounds of the rotated box), and it
must sit on the orbit — for a frame at (x, y) of size W×H with the defaults,
`mtick_0`'s bounds centre is `(x + W/2, y + H/2 - tickRadius)`, `mtick_15`'s (when
not skipped) is `(x + W/2 + tickRadius, y + H/2)`, and `idx_3`'s is
`(x + W/2 + batonRadius, y + H/2)`.

## Limits of this first version

- A **frame/section** selection gets the ticks as its children around its centre
  (the intended watchface flow). Any other selection centres the ring on that layer
  but creates the ticks on the **page** at absolute coordinates: `node.get` exposes
  no parent id, so the ticks can't be placed inside the layer's parent frame yet.
- Re-running the command adds a second ring (it does not clear or replace an
  existing one); delete the old `mtick_*`/`idx_*` layers first if regenerating.
- Colours/fills are left at the rectangle defaults; name prefixes are fixed
  (`mtick_`/`idx_`) so downstream tooling finds them by name.
