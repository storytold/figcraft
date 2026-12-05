# 3D transform

A **3D transform** is a per-layer effect that turns a flat layer in three dimensions and projects it
back onto the canvas. It is a geometry effect, not a scene: there is no camera, no perspective and no
depth buffer. The layer keeps its kind and its contents (text stays text, vectors stay vectors,
images stay images); only where its geometry paints changes.

This page describes the implemented slice of the feature. [Known limitations](#known-limitations-of-this-slice)
lists what it does not do yet. The remaining work against the reference product is tracked in
[gaps.md](gaps.md).

## Adding the effect

- In the Design panel, open **Effects**, use **+**, and choose **3D transform**. The effect can also
  be added from an effect row's type menu.
- The new row is labelled **3D transform** and has the usual eye, remove and reorder controls. Opening
  the row's settings draws a floating **3D transform** panel over the canvas; the inline fields stay
  as a fallback when the panel is closed.
- From a script, the control channel or the MCP server, use the ordinary effect commands:

```json
{"command":"effect.add","params":{"ids":[2],"type":"transform3D"}}
```

```json
{"command":"effect.set","params":{"ids":[2],"index":0,"effect":{"type":"transform3D","rotation":[45,0,0],"depth":0,"origin":[50,50],"backface":true}}}
```

`effect.add` also accepts the name `"3D transform"`. `effect.set` replaces the whole effect, so a
parameter object that names only `depth` resets the rotations and the origin to their defaults.

## Controls

| Control | Unit | Default | What it does |
|---|---|---|---|
| **Rotation X**, **Rotation Y**, **Rotation Z** | degrees | 0° each | Euler angles composed as `R = Rx * Ry * Rz` (Z applied first, then Y, then X). Not clamped: 360° and values beyond it are accepted. |
| **Depth** | document units | 0 | Translation along the layer's local Z axis, applied before projection. |
| **Origin X**, **Origin Y** | percent of the layer's own box | 50% each | The pivot the rotation turns about. 0%/0% is the top-left corner, 50%/50% the centre, 100%/100% the bottom-right corner. Values are clamped to 0–100%. |
| **Show back face** | switch | on | With it on, a layer turned past edge-on still paints; with it off, the layer paints nothing while its back face is towards the viewer. |

With y-down screen coordinates and z towards the viewer, the sign convention is:

- positive **X** turns the top edge away from the viewer;
- positive **Y** turns the right edge away;
- positive **Z** turns the layer clockwise on screen.

**Depth** moves the plane along its own Z axis. Because the projection is orthographic, Depth changes
the layer's on-screen position only when X or Y rotation is non-zero, and it never changes the
layer's size. Among direct siblings that have 3D effects, Depth also feeds the layer-level paint
order described under [Depth order](#depth-order); it is not a per-pixel depth buffer.

**Origin** is a percentage of the layer's own box, not of its parent or the page. Changing it moves
the point the layer folds around.

At an edge-on angle (for example X = 90°) the projected face has no area and the layer paints
nothing, whatever the back face setting says. A layer turned fully over (for example X = 180°) is
back-facing; with **Show back face** on it paints mirrored by the projection, and with it off it
paints nothing.

## Projection and composition

The projection is **orthographic**: local points are rotated, translated by Depth along local Z, and
then their Z coordinate is dropped. There is no division by Z, so parallel edges stay parallel and
there is no vanishing point. On a flat layer the whole result is therefore a single 2D affine
transform, which applies equally to fills, strokes, text, images and effects.

### The affine

For a layer of width `w` and height `h`, rotation `R = Rx * Ry * Rz`, origin `(ox, oy)` in percent,
the pivot is:

```text
pivot = (w * ox / 100, h * oy / 100)
```

Let `M` be the top-left 2×2 part of `R`. A local point `q` projects to:

```text
projected = M * (q - pivot) + pivot + depth * (R[0][2], R[1][2])
```

The last term is Depth expressed in the rotated local Z direction. The projected 2×2 determinant is
zero at edge-on angles and negative when the front face is turned away.

### Local space and nesting

The effect acts in the layer's local space, after its ordinary 2D transform. How a child's effect
composes depends on the **Preserve 3D** choice of the layer that contains it:

- **Keep nested layers 3D** (the default): the parent is a 3D container. Its children's 2D and 3D
  matrices compose in the parent's space and project once:

  ```text
  screen = project(parent_3d * child_3d * local_point)
  ```

  A child tilted about Y inside a parent tilted about X therefore follows the parent's 3D space;
  two 45° tilts about the same axis compose to 90° and the child turns edge-on.

- **Turn into flat plane**: each layer projects on its own and the parent's projected plane carries
  the result, as before:

  ```text
  screen = project(parent_3d) * project(child_3d) * local_point
  ```

  The children are then a flat picture on the parent's plane.

The parent term is composed the same way up the tree. The layer tree itself does not change; no
synthetic group is inserted, and the choice is stored on the containing layer.

### Preserve 3D

A layer that contains a 3D-transformed descendant shows a **Preserve 3D** subsection under
**Effects**. It has two states:

| State | What it does |
|---|---|
| **Keep nested layers 3D** | Keeps the descendants' Z in this layer's 3D space, so their rotations and Depth compose before projection. This is the default. |
| **Turn into flat plane** | Projects the descendants onto this layer's plane, one layer at a time. |

While a layer keeps nested 3D, it may carry only 3D-space effects: **3D transform** now, and
**Perspective** when that effect lands. Choosing **Keep nested layers 3D** removes any other effects
from the layer in the same undo step. Adding, setting, pasting or applying a style with another
effect is refused, and the Effects add and type menus offer only 3D transform. Choosing **Turn into
flat plane** makes the ordinary effect list available again; effects removed when 3D was kept do not
come back on their own.

The restriction follows the 3D content: a layer with no 3D descendant is not restricted even if its
toggle says **Keep nested layers 3D**. Adding the first 3D effect to a child of such a layer removes
the parent's non-3D effects and reports them as warnings. An intermediate layer set to **Turn into
flat plane** is a boundary: the layers above it do not see the 3D below it, and it owns that 3D for
the Preserve 3D subsection.

The layer's ordinary X/Y position, width, height and 2D rotation are unchanged. Layout, constraints
and the Design panel's bounds keep using the 2D transform, while the canvas, render bounds and the
exports that draw pixels use the render transform.

## Layer types

Every layer kind the canvas draws goes through the same geometry path: rectangles and other shapes,
frames, groups, text, vectors and boolean results, images, and components and instances. The effect
does not flatten or rasterise the layer, so a text layer stays an editable text layer and a vector
stays an editable vector.

What this slice has actually exercised is narrower: the automated tests cover rectangles and a
parent frame carrying children. Text, vectors, images, booleans, components and instances were not
each tested, and text edit mode and vector edit mode with the effect on were not tried at all. Treat
those as untested rather than as known-good.

## Export

| Output | Behaviour |
|---|---|
| PNG, JPG, WebP | The rendered pixels follow the projected transform, so the 3D shape is preserved. |
| PDF | Vector geometry, text, masks and clipping use the render transform, so the projected shape is preserved. |
| SVG | SVG has no equivalent of a 3D layer transform. The layer is written with its ordinary 2D transform only, and `file.export` / `file.exportLayers` return a warning naming the layers whose 3D transform was left out (at most three names, then a count). |
| `.fig` | The effect is left out with a warning; the format has no equivalent written by this slice. |
| Penpot | The effect is left out with a warning. |
| Android Vector Drawable (`.xml`) | The effect is left out with a warning (unless `vdCompat` is `ignore`). |

Export bounds are measured from the projected shape, so a tilted layer's raster or PDF output
includes the area it covers rather than only its flat box. Whole-page renders and thumbnails frame
with `Document::page_render_bounds`, the 3D-aware page bounds; selection and view fitting keep using
the 2D `page_content_bounds`.

## File data and editing

The effect is stored with the layer as an ordinary effect:

```json
{"type":"transform3D","rotation":[45,0,0],"depth":0,"origin":[50,50],"backface":true}
```

`rotation` is `[x, y, z]` in degrees, `depth` is in document units, `origin` is `[xPercent,
yPercent]`, and `backface` means "show the back face". Missing fields take their defaults, so files
written before the effect existed open unchanged.

Adding, editing, reordering and removing the effect are ordinary undo steps. Duplicating a layer
copies the effect and its values, and copying and pasting an effect carries it to another layer.
Non-finite rotation, depth, origin or box values are replaced by safe defaults when the projection
is computed.

A layer's **Preserve 3D** choice is stored as `preserve_3d` on the layer; the default (`true`) is
left out of the file, so a file without the field keeps nested 3D as 3D.

## Floating panel

Opening a 3D effect row's settings draws a floating panel titled **3D transform** with a small
**Beta** badge, a close button, a reset button and a tall interactive cube preview. The panel
carries Rotation X/Y/Z, Depth, the 3×3 origin grid with Origin X/Y percentages, and the **Show back
face** switch. Escape closes it.

Dragging a rotation field's label sideways follows Figma's angle direction: to the right
**decreases** the angle, to the left increases it. Typing a value is unchanged.

The cube preview shows the layer as one highlighted face; the other cube faces are transparent with
edge lines, and the preview follows the current rotation. The origin dot stays at the centre of the
preview, and the layer face is positioned so the point at Origin X/Y on that face is the centre:
`0%/0%` puts the face's top-left at the centre, `50%/50%` its centre, `100%/100%` its bottom-right.
The cube therefore rotates about the origin point. At `0/0/0` the layer face is straight on as a
square; side faces only become visible as the layer turns. Dragging inside it turns the layer:
horizontal movement changes Rotation Y, vertical changes Rotation X, and Z is left alone. A drag is
one undo step, and with several layers selected the same delta is added to each layer's own
rotation.

The origin grid's nine dots set the pivot to 0/50/100 percent on each axis; `Top left` is `0%/0%`
and `Centre` is `50%/50%`. The dots are keyboard reachable and carry translated names and their
selected state.

When several selected layers carry different values, the differing fields show **Mixed** and an
edit applies only that field to each layer's own effect, leaving its other values alone. A
selection whose effect lists differ still needs the individual layer's effect row opened first;
that broader mixed-list row is a remaining gap.

## Canvas gizmo and selection

Selecting one layer with a visible 3D effect draws a 3D orientation gizmo at its projected origin:
three rings in the layer's local X, Y and Z planes, projected through the layer's current rotation.
At `0/0/0` that is the blue Z circle with the pink X vertical line and green Y horizontal line; once
the layer turns, the same rings become the tilted ellipses that show its orientation. There is no
filled sphere, only the rings. Dragging a ring rotates the layer about that ring's axis by the
projected ring curve: X ring → local X, Y ring → local Y, Z ring → local Z. The dragged ring stays
fixed while the other two turn with the layer, because the layer rotates about that ring's own axis.
At identity that changes only the matching field; once the layer is rotated the same local rotation
can change all three panel values. The drag is measured along the ring's projected tangent, so
movement across the curve contributes little or nothing; a press remembers that tangent and the
ring's screen radius, and each frame converts `distance / radius` to degrees. The ring under the
pointer, or the ring being dragged, draws thicker with a soft glow, and during the drag only that
ring is shown. Rings are otherwise uniform in colour. The drag is one undo step and consumes the
press, so it does not also start a selection drag.

The gizmo appears only while the floating 3D panel is open for the selected effect. Closing the
panel hides it and ends any drag. It is also hidden in Dev Mode, while editing text or vectors,
while measuring, while the selection is hidden, and during a selection drag.

The solid hover and selection outline follows the projected shape, including paths such as ellipses
and vectors. The dashed transform box, the corner handles and the size badge stay on the layer's 2D
box, as they do in the reference product. Marquee selection uses the projected box and outline, so
a diamond corner outside the flat box can be selected; back-face-off and edge-on layers are not
marqueed.

## Depth order

When direct children of one parent have visible 3D effects, they paint in ascending projected
centre Z (farthest first), with stable document order for ties. In a parent that keeps nested 3D,
every direct child is sorted by its centre Z composed through the preserved space, even when the
child has no 3D effect of its own: the parent's rotation can put otherwise flat siblings at
different depths. A parent set to a flat plane sorts only when a child has a visible 3D effect.
Page-level siblings and same-parent lists use the same rule. A list whose layers come from
different parents keeps the caller's order, because local Z values from different parents are not
comparable. Clicks, hover and the "Select layer" list follow the same order, so the layer painted
on top is the layer a click picks.

A visible mask run is a fixed paint unit: its content is depth-sorted inside the run, but the run
stays where it is in document order. A plain block between masks is also one unit. This means a 3D
layer cannot cross a mask run or a plain-block boundary.

The order is layer-level, not a depth buffer. It does not split intersecting planes, look into a
frame's 3D descendants, or compensate for a parent tilted past 90°; those cases keep document order
or use the centre-Z approximation. A parent's own fill and stroke are outside the child order, and
mixed-parent exports keep the caller's order.

## Known limitations of this slice

- **No perspective control yet.** The projection is orthographic only. Perspective is planned next;
  the preserved-3D effect limit already reserves its place beside 3D transform.
- **Depth order is approximate.** It sorts whole layers by their centres; intersecting planes,
  nested 3D descendants, mask-run barriers and a parent tilted past 90° can still paint in the
  wrong order. See [Depth order](#depth-order).
- **Only the first visible 3D effect on a layer is used.** A second visible 3D effect on the same
  layer is ignored, not composed with the first. Hiding the first effect reveals the next.
- **The cube preview is our own illustration.** It is draggable and follows the rotation, but it is
  not a literal render of the layer; only its layer face is filled and the other faces are
  transparent.
- **No synthetic "3D space" group.** Preserve 3D is a flag on the containing layer, so the layer
  tree is left alone. The reference product inserts a `3D space` group in some cases; FigCraft
  does not.
- **A preserved parent's clip and masks are 2D.** Children are clipped to the parent's projected
  outline, not to a clipping plane in 3D, so a child that tilts out of the parent's plane can be
  cut off earlier than it would be in a true 3D scene.
- **A hidden parent still hides its preserved 3D subtree.** A parent whose own plane is edge-on or
  turned away stops its children from painting, even though a child rotated relative to it could
  face the viewer. Per-layer visibility through a preserved space is not modelled yet.
- **The effect limit is enforced on edits, not on externally written files.** Opening a file that
  already carries a non-3D effect on a layer that keeps nested 3D is left as written until the
  layer is edited or the effect list is set again.
- **Selection handles and the size badge stay on the flat box.** Click hit testing, the solid
  outline and marquee follow the projected shape, but the dashed transform box, corner handles and
  size badge use the layer's 2D transform, as observed. Auto layout and constraints likewise keep
  using the 2D transform.
- **Text and vector edit mode with the effect on are untested.** The effect is geometry-only and the
  layer stays live, but entering edit mode in a tilted view was not tried.
- **Export parity is incomplete.** SVG, `.fig`, Penpot and Android Vector Drawable lose the effect
  (with a warning where the format has a warnings channel). There is no way to write the effect as a
  native 3D transform in those formats yet.
- **Generated CSS does not carry it.** Developer Mode lists the effect's values, but the generated
  CSS does not emit a 3D transform for it.

## Verification status

This page was written from the implementation and its tests in this branch, not from a manual
session in the running app. The automated tests are:

- `crates/geom/src/transform3d_tests.rs`: the projection, pivot, edge-on and back-face determinants,
  projected Z, Depth, non-finite inputs, `rotate_euler_local` against the observed
  `[60,60,0]` + local-X `+160.8° → [-154.86,-54.87,-29.67]` and the following `-16.35°` step, the
  4×4 effect matrix projecting like the affine, and 3D composition differing from flattening each
  layer.
- `crates/doc/src/transform3d_tests.rs`: the render transform staying separate from the 2D transform,
  2D rotation composing outside the effect, hidden back faces, render bounds, page render bounds, a
  parent carrying its children, projected hit testing and marquee selection, depth-aware
  `paint_order_3d` picking, the default-on/flat serialization of Preserve 3D, composed vs flattened
  world transforms, effect removal on the 3D-only state, and depth sorting through a preserved
  parent.
- `crates/render/src/transform3d_tests.rs`: painted area, edge-on, back face, 2D and 3D composition,
  the pivot, layer-level depth order for group and page siblings, mask content, ties and
  mixed-parent lists; a child's rotation composing inside a preserved parent, and two same-axis
  tilts turning edge-on rather than multiplying their cosines.
- `crates/engine/src/effects_tests.rs`: add, set, defaults, multi-selection, duplicate, undo/redo,
  copy/paste, rejecting unknown fields, the 3D-only effect limit, and removing a preserved parent's
  other effects when it or a child gains 3D.
- `crates/pdf/src/transform3d_tests.rs`, `crates/svg/src/transform3d_tests.rs` and
  `crates/engine/src/export_behaviour_tests.rs`: PDF keeps the projected vector shape and composes
  a preserved parent's child in 3D; SVG writes the flat layer and `file.export` warns; PNG and PDF
  do not add the SVG warning.
- `crates/format/src/fig/export_tests.rs`, `crates/format/src/penpot/export_tests.rs` and
  `crates/vectordrawable/src/transform3d_tests.rs`: the effect is left out with a warning and no
  invented field, while a plain layer gets no 3D warning.
- `crates/ui-egui/src/transform3d_ui_tests.rs`: a field edit sets the whole effect and keeps its
  other values.
- `crates/ui-egui/src/widgets/origin_grid.rs` and `crates/ui-egui/src/transform3d_panel_tests.rs`:
  the 3×3 preset mapping, click/keyboard selection, the floating panel opening and closing, reset,
  mixed values, per-layer edits, the back-face switch, the cube preview's horizontal/vertical
  drag, origin-on-face placement, identity face, taller layout, the reverse angle scrub, and the
  Preserve 3D switch keeping or flattening nested 3D and removing other effects.
- `crates/ui-egui/src/canvas/gizmo3d_tests.rs` and `crates/ui-egui/src/canvas/outline_tests.rs`:
  the three true projected rings and their identity/rotated orientations, hover/active glow and
  thickness, smooth tangential ring drags that compose a local-axis rotation while the dragged ring
  stays fixed, the observed `[60,60,0]` pink-drag result, perpendicular movement contributing
  nothing, one undo step, only the active ring during a drag, the gizmo requiring the open 3D panel,
  the gizmo staying visible through panel edits, the projected solid outline versus the 2D transform
  box, and shaped outlines such as ellipses.
- The doc marquee tests cover a projected diamond corner outside the 2D box and a back-face-off
  layer.

Not run for this page: a manual canvas session, text or vector editing with the effect on, masks
and clips on tilted layers, non-uniform parent scale, or opening the exported PNG, PDF and SVG files
in other software.
