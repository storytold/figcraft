//! A whiteboard's own objects in a `.jam` (#146): a sticky note and a shape with text are one record
//! each, of the whiteboard's own layer kinds, whose parts (the background, the note or label, the
//! author) are generated records the record carries itself, as the `.jam` import reads them
//! ([`super::super::map`]): their style in `nodeGenerationData` and their place and size in
//! `derivedImmutableFrameData`, each addressed by its template GUID. Board objects not mapped yet
//! are written as their plain layers, with a warning each.

use figcraft_doc::{BoardItem, BoardShape};

use super::{Affine, BezPath, Exporter, Fields, Kv, Node, NodeKind, WindingRule, arr, e, guid, matrix, o, u, xy};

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

/// What a board object the `.jam` export doesn't map yet is written as, for its warning.
fn unmapped(item: &BoardItem) -> Option<&'static str> {
    Some(match item {
        BoardItem::Sticky { .. } | BoardItem::Shape { .. } | BoardItem::Ink => return None,
        BoardItem::Connector(_) | BoardItem::Label { .. } => {
            "board connectors were written as plain lines and frames, not attached to what they join"
        }
        BoardItem::Table => "board tables were written as plain frames",
        BoardItem::CodeBlock { .. } => "code blocks were written as plain frames",
        BoardItem::Stamp { .. } | BoardItem::Sticker { .. } => "stamps and stickers were written as plain frames",
        BoardItem::MindNode { .. } => "mind maps were written as plain frames and lines",
        BoardItem::Tape { .. } => "washi tape was written as plain frames",
        BoardItem::Link { .. } => "link cards were written as plain frames",
    })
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
        if let Some(warning) = unmapped(item) {
            self.warn(warning);
            return None;
        }
        if !matches!(n.kind, NodeKind::Frame) {
            return None;
        }
        let doc = self.doc;
        let kids: Vec<&'d Node> = n.children.iter().filter_map(|c| doc.node(*c)).collect();
        let mut texts = kids.iter().copied().filter(|k| matches!(k.kind, NodeKind::Text(_)));
        match item {
            BoardItem::Sticky { .. } => {
                let Some(note) = texts.next() else {
                    self.warn("stickies without a note were written as plain frames");
                    return None;
                };
                let author = texts.next();
                self.board_outer(n, parent, "STICKY", f);
                let bound = self.bound(n);
                let background = vec![("fillPaints", self.paints(&n.fills, true, &bound))];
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
                    self.warn("shapes with text of a kind the format has no name for were written as plain frames");
                    return None;
                };
                let Some(outline) = kids.iter().copied().find(|k| matches!(k.kind, NodeKind::Vector { .. })) else {
                    self.warn("shapes with text without an outline were written as plain frames");
                    return None;
                };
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
