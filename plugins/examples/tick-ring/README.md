# Tick ring

Makes a radial ring of minute ticks and hour batons around the selected frame (or
centred on the selected layer), in one undo step:

- `mtick_0..59` — minute ticks every 6°, majors (every 5th) on their own radius/size.
- `idx_1..11` — hour batons every 30°.
- `idx_12_l` / `idx_12_r` — the 12 o'clock baton as a tangentially offset pair
  (`baton12Offset`, for dials that split the 12 baton around a logo/date). At
  the default offset of 0 both layers are always created and stack on
  identical bounds — set a non-zero offset to split them apart.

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
must sit on the orbit — for a frame at (x, y) of size W×H,
`mtick_0`'s bounds centre is `(x + W/2, y + H/2 - tickMajorRadius)`, `mtick_15`'s (when
not skipped) is `(x + W/2 + tickMajorRadius, y + H/2)` — both are major ticks (every
5th), so they orbit at the major radius, which equals the ordinary tick radius only
at the defaults — and `idx_3`'s is `(x + W/2 + batonRadius, y + H/2)`. These page-coordinate
formulas assume the frame's full page transform (its own and its ancestors') is
translation-only: `absoluteBounds` are page coordinates while the plugin places ticks
in the frame's local coordinates, so on a frame under a rotated or scaled ancestor
the same correct ring will not match them either.

## Limits of this first version

- A **frame/section/component** selection gets the ticks as its children around
  its centre (the intended watchface flow; a component main receives the ring
  as its own children too). A **Markdown document** selection reports as a
  frame but generates its children from its source, so it cannot host ticks:
  the ring is created on the page centred on the document's bounds instead.
  The same page fallback applies to any parent whose first tick creation the
  host rejects (for example a frame inside a component instance, outside its
  slots, where structural edits are refused).
  Any other selection centres the ring on that layer but creates the ticks on
  the **page** at absolute coordinates: `node.get` exposes no parent id, so
  the ticks can't be placed inside the layer's parent frame yet.
- Re-running the command adds a second ring (it does not clear or replace an
  existing one); delete the old `mtick_*`/`idx_*` layers first if regenerating.
- Colours/fills are left at the rectangle defaults; name prefixes are fixed
  (`mtick_`/`idx_`) so downstream tooling finds them by name.
