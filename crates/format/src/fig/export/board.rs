//! A whiteboard's own objects in a `.jam` (#146): a sticky note and a shape with text are one record
//! each, of the whiteboard's own layer kinds, whose parts (the background, the note or label, the
//! author) are generated records the record carries itself, as the `.jam` import reads them
//! ([`super::super::map`]): their style in `nodeGenerationData` and their place and size in
//! `derivedImmutableFrameData`, each addressed by its template GUID. Board objects not mapped yet
//! are written as their plain layers, with a warning each.

use figcraft_doc::{BoardItem, BoardShape};

use super::{Affine, BezPath, Exporter, Fields, Kv, Node, NodeKind, WindingRule, arr, b, e, fl, guid, matrix, o, u, xy};

/// The session of the generated records' template GUIDs, and their local ids.
const TEMPLATE: u32 = 40_000_000;
const BACKGROUND: u32 = 0;
const BODY: u32 = 1;
const AUTHOR: u32 = 2;
/// The layout version of the generated records' bounds.
const BOUNDS_VERSION: u32 = 1;

/// Fields of a sticky's or shape's own record that its generated records carry instead (paints and
/// strokes, its auto layout and box settings), or that a whiteboard object doesn't have.
const NOT_ON_THE_RECORD: [&str; 33] = [
    "fillPaints",
    "strokePaints",
    "strokeWeight",
    "strokeAlign",
    "strokeJoin",
    "strokeCap",
    "dashPattern",
    "miterLimit",
    "borderStrokeWeightsIndependent",
    "borderTopWeight",
    "borderRightWeight",
    "borderBottomWeight",
    "borderLeftWeight",
    "cornerRadius",
    "cornerSmoothing",
    "rectangleCornerRadiiIndependent",
    "rectangleTopLeftCornerRadius",
    "rectangleTopRightCornerRadius",
    "rectangleBottomRightCornerRadius",
    "rectangleBottomLeftCornerRadius",
    "frameMaskDisabled",
    "stackMode",
    "stackWrap",
    "stackHorizontalPadding",
    "stackVerticalPadding",
    "stackPaddingRight",
    "stackPaddingBottom",
    "stackPrimaryAlignItems",
    "stackCounterAlignItems",
    "stackPrimarySizing",
    "stackCounterSizing",
    "minSize",
    "maxSize",
];

/// The fields of an outline the shape's background record keeps: its paints and stroke.
const BACKGROUND_FIELDS: [&str; 8] =
    ["fillPaints", "strokePaints", "strokeWeight", "strokeAlign", "strokeJoin", "strokeCap", "dashPattern", "miterLimit"];

/// FigJam's name of the kind of shape `shape` is: the one the `.jam` import reads back as it.
pub(super) fn shape_kind(shape: BoardShape) -> Option<&'static str> {
    crate::fig::map::SHAPE_KINDS.into_iter().find(|k| crate::fig::map::board_shape(k) == Some(shape))
}

/// A board object the `.jam` export doesn't map yet: what it is and what it is written as, for
/// its warning.
fn unmapped(item: &BoardItem) -> Option<(&'static str, &'static str)> {
    Some(match item {
        BoardItem::Sticky { .. } | BoardItem::Shape { .. } | BoardItem::Connector(_) | BoardItem::MindNode { .. } => return None,
        BoardItem::Ink => ("ink stroke", "a plain vector, which the eraser and the ink lasso don't take"),
        BoardItem::Label { .. } => ("connector label", "a plain frame, not attached to its connector"),
        BoardItem::Table => ("board table", "a plain frame"),
        BoardItem::CodeBlock { .. } => ("code block", "a plain frame"),
        BoardItem::Stamp { .. } => ("stamp", "a plain frame"),
        BoardItem::Sticker { .. } => ("sticker", "a plain frame"),
        BoardItem::Tape { .. } => ("washi tape", "a plain frame"),
        BoardItem::Link { .. } => ("link card", "a plain frame"),
        BoardItem::Stack { .. } => ("sticky stack", "a plain frame holding its stickies"),
        BoardItem::StackCount => ("sticky stack count", "a plain layer"),
    })
}

/// How a warning names board object `n`: its name (shortened) and its layer id, so each object
/// has its own warning.
pub(super) fn named(what: &str, n: &Node) -> String {
    format!("{what} \"{}\" (layer {})", crate::rest::props::clip_str(&n.name), n.id.0)
}

/// A generated record: `fields` addressed by template GUID `id`.
fn record(id: u32, mut fields: Fields) -> Kv<'static> {
    fields.push(("guidPath", o(vec![("guids", arr(vec![guid(TEMPLATE, id)]))])));
    o(fields)
}

/// Takes field `key` out of `f`.
fn take(f: &mut Fields, key: &str) -> Option<Kv<'static>> {
    let i = f.iter().position(|(k, _)| *k == key)?;
    Some(f.remove(i).1)
}

impl<'d> Exporter<'d> {
    /// On a whiteboard, layer `n` (whose parent is `parent`) as the whiteboard's own record when it
    /// is a sticky or a shape with text: its fields go in `f` and `Some(false)` says its layers are
    /// not written (its record carries them). `None`: it is written as it is (a board object the
    /// export doesn't map yet with a warning, or one whose layers aren't those of a sticky or a
    /// shape, which stays a frame).
    pub(super) fn board_record(&mut self, n: &Node, parent: Option<&Node>, f: &mut Fields) -> Option<bool> {
        let item = n.board.as_ref()?;
        if let BoardItem::Connector(c) = item {
            let written = self.connector_record(n, parent, c, f);
            if written.is_none() {
                self.warn(&format!("{} isn't a line, so it was written as its plain layer", named("board connector", n)));
            }
            return written;
        }
        if let BoardItem::MindNode { folded, kept_hidden } = item {
            self.mind_node_record(n, *folded, !kept_hidden.is_empty(), f);
            return None;
        }
        if let Some((what, written)) = unmapped(item) {
            self.warn(&format!("{} was written as {written}", named(what, n)));
            return None;
        }
        let what = if matches!(item, BoardItem::Sticky { .. }) { "sticky" } else { "shape with text" };
        let doc = self.doc;
        let kids: Vec<&'d Node> = n.children.iter().filter_map(|c| doc.node(*c)).collect();
        let text_layers: Vec<&'d Node> = kids.iter().copied().filter(|k| matches!(k.kind, NodeKind::Text(_))).collect();
        let texts = text_layers.len();
        let outlines = kids.iter().filter(|k| matches!(k.kind, NodeKind::Vector { .. })).count();
        // The record holds a sticky's note and author, or a shape's outline and label, and nothing
        // else: any other layer inside would be lost, so the object stays a frame with its layers.
        // A sticky's texts are its note, then its author's line exactly when it has an author: a
        // text that isn't the author's line would come back as the author.
        let fits = matches!(n.kind, NodeKind::Frame)
            && kids.len() == n.children.len()
            && texts + outlines == kids.len()
            && match item {
                BoardItem::Sticky { author } => {
                    outlines == 0
                        && match text_layers.as_slice() {
                            [_] => author.is_empty(),
                            [_, line] => !author.is_empty() && line.kind.text().is_some_and(|t| t.characters == *author),
                            _ => false,
                        }
                }
                _ => outlines == 1 && texts <= 1,
            };
        if !fits {
            self.warn(&format!("{} holds layers a FigJam {what} can't, so it was written as a plain frame", named(what, n)));
            return None;
        }
        let mut texts = kids.iter().copied().filter(|k| matches!(k.kind, NodeKind::Text(_)));
        match item {
            BoardItem::Sticky { .. } => {
                let note = texts.next()?;
                let author = texts.next();
                self.board_outer(n, parent, "STICKY", f);
                let bound = self.bound(n);
                let mut background = vec![("fillPaints", self.paints(&n.fills, true, &bound))];
                // The note's corners are its background's.
                let r = n.corners.radii;
                background.push(("cornerRadius", fl(r[0])));
                if r.iter().any(|x| *x != r[0]) {
                    background.extend([
                        ("rectangleCornerRadiiIndependent", b(true)),
                        ("rectangleTopLeftCornerRadius", fl(r[0])),
                        ("rectangleTopRightCornerRadius", fl(r[1])),
                        ("rectangleBottomRightCornerRadius", fl(r[2])),
                        ("rectangleBottomLeftCornerRadius", fl(r[3])),
                    ]);
                }
                let outline = figcraft_doc::geometry::shape_path(n).unwrap_or_else(|| BezPath::from_vec(Vec::new()));
                let mut parts = vec![(BACKGROUND, background, outline, None)];
                parts.push((BODY, self.board_text(note, n), BezPath::new(), Some(note)));
                if let Some(a) = author {
                    parts.push((AUTHOR, self.board_text(a, n), BezPath::new(), Some(a)));
                }
                self.generated(n, parts, f);
            }
            BoardItem::Shape { shape, .. } => {
                let Some(kind) = shape_kind(*shape) else {
                    self.warn(&format!("{} is of a kind the format has no name for, so it was written as a plain frame", named(what, n)));
                    return None;
                };
                let outline = kids.iter().copied().find(|k| matches!(k.kind, NodeKind::Vector { .. }))?;
                let label = texts.next();
                self.board_outer(n, parent, "SHAPE_WITH_TEXT", f);
                f.push(("shapeWithTextType", e(kind)));
                let mut own = Fields::new();
                let bound = self.bound(outline);
                own.push(("fillPaints", self.paints(&outline.fills, true, &bound)));
                own.push(("strokePaints", self.paints(&outline.strokes, false, &bound)));
                self.stroke(outline, &mut own);
                let background: Fields = own.into_iter().filter(|(k, _)| BACKGROUND_FIELDS.contains(k)).collect();
                let path = shape.path(n.width, n.height);
                // A shape whose label is gone still has one, empty: the import keeps it native.
                let body = match label {
                    Some(l) => self.board_text(l, n),
                    None => vec![("textData", o(vec![("characters", Kv::Str(String::new()))]))],
                };
                self.generated(n, vec![(BACKGROUND, background, path, None), (BODY, body, BezPath::new(), Some(label.unwrap_or(n)))], f);
            }
            _ => return None,
        }
        Some(false)
    }

    /// The record's own fields: as a frame's, without what its generated records carry.
    fn board_outer(&mut self, n: &Node, parent: Option<&Node>, ty: &'static str, f: &mut Fields) {
        f.extend([("type", e(ty)), ("name", Kv::Str(n.name.clone()))]);
        let mut own = Fields::new();
        self.common(n, parent, &mut own);
        f.extend(own.into_iter().filter(|(k, _)| !NOT_ON_THE_RECORD.contains(k)));
    }

    /// The style fields of text layer `t` in a generated record (its place and size go in the
    /// record's bounds).
    fn board_text(&mut self, t: &Node, owner: &Node) -> Fields {
        let mut f = Fields::new();
        self.layer(t, Some(owner), &mut f, true);
        for key in ["size", "transform", "name"] {
            take(&mut f, key);
        }
        f
    }

    /// The generated records of `n`: each part's style, and its bounds (its layer's place and size,
    /// or the owner's own box, and the background's outline as fill geometry).
    fn generated(&mut self, n: &Node, parts: Vec<(u32, Fields, BezPath, Option<&Node>)>, f: &mut Fields) {
        let mut styles = Vec::new();
        let mut bounds = Vec::new();
        for (id, style, outline, layer) in parts {
            styles.push(record(id, style));
            let mut b: Fields = match layer {
                Some(l) if l.id != n.id => vec![("size", xy(l.width, l.height)), ("transform", matrix(l.transform))],
                _ => vec![("size", xy(n.width, n.height)), ("transform", matrix(Affine::IDENTITY))],
            };
            if !outline.elements().is_empty() {
                self.geometry("fillGeometry", &outline, WindingRule::NonZero, &mut b);
            }
            bounds.push(record(id, b));
        }
        f.push(("nodeGenerationData", o(vec![("overrides", arr(styles))])));
        f.push(("derivedImmutableFrameData", o(vec![("overrides", arr(bounds)), ("version", u(BOUNDS_VERSION))])));
    }
}
