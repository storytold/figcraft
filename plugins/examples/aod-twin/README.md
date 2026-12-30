# AOD twin

Makes the always-on-display twin of the selected active dial frame, as one
undo step:

1. duplicates the frame next to it (`edit.duplicate` places a top-level
   frame copy to its right);
2. deletes the copies of every immediate layer not named `time_*` or
   `date_*` — the reduced complication set the twin ships with;
3. renames the copy `S*_ACTIVE` -> `S*_AOD` (any other name gains `_AOD`).

Kept layers arrive as unchanged copies, positions included: greying them
down for the AOD face is the designer's next step in the canvas (the twin
rule in [Watch faces](../../docs/watchfaces.md) calls for a grey, reduced
set at the same layout positions).

## Limits of this first version

- The selection must be a frame; running it on an `_AOD` frame (or an
  unnamed one) refuses instead of stacking twins.
- Only immediate children are classified. A `time_*`/`date_*` group keeps
  its whole subtree; any other group is deleted with its subtree in the
  copy. Nested time/date layers inside a non-prefixed group go with it.
  In an auto-layout frame, a kept text layer whose width or height is
  fill-sized makes the run refuse before duplicating (pinning/restoring
  would resize it or fix its mode) — set it to fixed or hug size first.
- Placement is explicit (the copy goes one frame-width + 100 right of the
  source at the same page y), never a replayed duplicate offset, and the
  copy's reread bounds must match that spot — a dial nested in an
  auto-layout or rotated parent, where the host normalizes the copy
  elsewhere, is refused untouched (the run rolls back).
  In an auto-layout frame the twin's size is frozen first and the kept
  copies are marked absolute in reverse stacking order before the
  deletions, and their exact frame-relative positions are restored onto
  the kept copies afterwards, so pinning/deleting cannot drift them. The
  source frame is reread after duplication and must not have moved —
  inserting the copy can reflow a centered auto-layout parent, in which
  case the run refuses and rolls back untouched.
- Before deleting anything, the copy is reread and its children must be
  exactly the mapped duplicates; any mismatch refuses and the host rolls
  the whole run back.
- Re-running on the active frame makes another twin; delete the old
  `*_AOD` frame first if regenerating.
