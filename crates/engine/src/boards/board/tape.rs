//! Washi tape: a see-through strip of patterned tape laid from one point to another at any
//! angle ([`BoardItem::Tape`]). It is a frame turned to run along the line, holding its zigzag-ended
//! outline and its print (vectors), so selecting, moving, rotating, deleting, undo, saving and live
//! sessions treat it like any other layer; `board.setColor` recolours it, `board.setTapePattern`
//! changes its print (a picture too), and dragging its ends lengthens it (its parts are redrawn
//! for the new length in the normalize pass, [`settle_tape`]).

use std::collections::BTreeSet;

use figcraft_color::{ImageScaleMode, PaintKind};
use figcraft_doc::{TAPE_MAX_LENGTH, TAPE_WIDTH, TapePattern, tape_outline};

use super::code::coord;
use super::items::add;
use super::{
    Affine, BoardItem, Color, Constraints, Document, Gesture, HConstraint, NodeId, NodeKind, Point, PointerEvent, Result, Session, ToolId,
    VConstraint, Value, VectorNetwork, bad, board_tool, color_param, get, json, req_string, req_targets, require, string,
};
use crate::cmd::CommandSpec;
use crate::spec;
use figcraft_color::Paint;

/// How opaque tape is: what lies under it shows through (a picture shows as it is).
pub const TAPE_OPACITY: f32 = 0.8;
/// A drag shorter than this (screen pixels) is a click.
const CLICK_PX: f64 = 4.0;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "board.tape",
            "Washi tape",
            "{x1, y1, x2, y2 (where it starts and ends on the page, 1 to 10000 apart), pattern?: stripes|dots|grid|plain|image (default the tape tool's), path?, data? (with image: the picture, a file within the read roots or base64; one of the two), color? (a board colour name or hex; default the tape tool's, pink at first)} → {id}  a see-through strip 32 wide with torn ends, turned to run from the start to the end; a picture is tiled along it, as tall as the strip is wide",
            true,
            tape_cmd
        ),
        spec!(
            "board.setTapePattern",
            "Tape pattern",
            "{ids? (default the selection), pattern: stripes|dots|grid|plain|image, path?, data? (with image: the picture, a file within the read roots or base64; one of the two)} → {ids}  the print of the washi tape among them, keeping its colour and length",
            true,
            set_pattern_cmd
        ),
        spec!(
            "tool.tape",
            "Washi tape",
            "{pattern?: stripes|dots|grid|plain, color?} (drag to lay a strip from where the drag starts to where it ends; a click lays a short piece, as long as the tape is wide, centred on it; the tool stays for the next strip)",
            false,
            |s, p| {
                // Everything is checked before the tool keeps a choice, so a refused call changes nothing.
                if matches!(s.tool.gesture, Gesture::Tape { .. }) {
                    return Err(bad("tool.tape", "a strip is being laid: let go of it first"));
                }
                let pattern = string(p, "pattern").map(|v| pattern_of("tool.tape", &v)).transpose()?;
                if pattern == Some(TapePattern::Image) {
                    return Err(bad("tool.tape", "a picture goes on with `board.tape` or `board.setTapePattern`"));
                }
                let color = color_param("tool.tape", p)?;
                let r = board_tool(s, ToolId::Tape)?;
                if let Some(t) = pattern {
                    s.tool.board.tape = t;
                }
                if let Some(c) = color {
                    s.tool.board.tape_color = c;
                }
                Ok(r)
            }
        ),
    ]
}

fn pattern_of(cmd: &str, v: &str) -> Result<TapePattern> {
    TapePattern::from_id(v).ok_or_else(|| bad(cmd, format!("unknown pattern `{v}` (stripes|dots|grid|plain|image)")))
}

/// A picture for tape: its image paint, tiled as tall as the strip is wide.
fn picture(cmd: &str, doc: &mut Document, p: &Value) -> Result<Paint> {
    let bytes = crate::cmd::create::image_bytes(cmd, p)?;
    let (hash, _, h) = crate::cmd::create::add_readable_image(doc, bytes).map_err(|e| bad(cmd, e))?;
    let mut paint = Paint::image(hash, ImageScaleMode::Tile);
    if let PaintKind::Image(img) = &mut paint.kind {
        img.scale = TAPE_WIDTH / f64::from(h.max(1));
    }
    Ok(paint)
}

/// The picture `pattern` asks for: read from `p` for an image, none otherwise.
fn picture_for(cmd: &str, doc: &mut Document, pattern: TapePattern, p: &Value) -> Result<Option<Paint>> {
    if pattern == TapePattern::Image { picture(cmd, doc, p).map(Some) } else { Ok(None) }
}

fn tape_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.tape";
    require(s, cmd)?;
    let at = |k: &str| if get(p, k).is_none_or(Value::is_null) { Err(bad(cmd, format!("`{k}` is required"))) } else { coord(cmd, p, k, 0.0) };
    let (a, b) = (Point::new(at("x1")?, at("y1")?), Point::new(at("x2")?, at("y2")?));
    let len = (b - a).hypot();
    if !(1.0..=TAPE_MAX_LENGTH).contains(&len) {
        return Err(bad(cmd, "the start and end are 1 to 10000 apart"));
    }
    let pattern = string(p, "pattern").map_or(Ok(s.tool.board.tape), |v| pattern_of(cmd, &v))?;
    let color = color_param(cmd, p)?.unwrap_or(s.tool.board.tape_color);
    let page = s.page()?;
    let doc = s.doc_mut()?;
    let image = picture_for(cmd, doc, pattern, p)?;
    let id = make(doc, page, a, b, pattern, color, image)?;
    s.set_selection(vec![id]);
    Ok(json!({"id": id}))
}

fn set_pattern_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.setTapePattern";
    require(s, cmd)?;
    let ids = req_targets(cmd, s, p)?;
    let pattern = pattern_of(cmd, &req_string(cmd, p, "pattern")?)?;
    let fallback = s.tool.board.tape_color;
    let doc = s.doc_mut()?;
    let tapes: Vec<NodeId> = ids.into_iter().filter(|i| doc.node(*i).is_some_and(|n| matches!(n.board, Some(BoardItem::Tape { .. })))).collect();
    if tapes.is_empty() {
        return Err(bad(cmd, "select washi tape"));
    }
    let image = picture_for(cmd, doc, pattern, p)?;
    for &id in &tapes {
        let color = current_color(doc, id).unwrap_or(fallback);
        print_as(doc, id, pattern, color, image.clone())?;
    }
    Ok(json!({"ids": tapes}))
}

/// A strip of tape from `a` to `b` on `page` (they are 1 to [`TAPE_MAX_LENGTH`] apart), printed
/// with `pattern` (`image` the picture of an image pattern).
fn make(doc: &mut Document, page: NodeId, a: Point, b: Point, pattern: TapePattern, color: Color, image: Option<Paint>) -> Result<NodeId> {
    let len = (b - a).hypot();
    let angle = (b.y - a.y).atan2(b.x - a.x);
    let id = add(doc, page, NodeKind::Frame, pattern.label(), (0.0, 0.0), (len, TAPE_WIDTH), |n| {
        // The middle of its start edge at `a`, running towards `b`.
        n.transform = Affine::translate(a.to_vec2()) * Affine::rotate(angle) * Affine::translate((0.0, -TAPE_WIDTH / 2.0));
        n.fills.clear();
        n.clip = false;
    })?;
    let outline = part(doc, id, "Tape", &tape_outline(len, TAPE_WIDTH))?;
    doc.get_mut(id)?.board = Some(BoardItem::Tape { pattern: TapePattern::Plain, outline: Some(outline), print: None });
    print_as(doc, id, pattern, color, image)?;
    Ok(id)
}

/// A vector part of tape `id` drawing `path` in the strip's own space.
fn part(doc: &mut Document, id: NodeId, name: &str, path: &figcraft_geom::BezPath) -> Result<NodeId> {
    let (len, w) = doc.get(id).map(|n| (n.width, n.height))?;
    let network = VectorNetwork::from_path(path).into();
    add(doc, id, NodeKind::Vector { network }, name, (0.0, 0.0), (len, w), |n| {
        n.strokes.clear();
        // Stretched with the strip while it is resized, then redrawn for its new size.
        n.constraints = Constraints { horizontal: HConstraint::Scale, vertical: VConstraint::Scale };
    })
}

/// Tape `id`'s own part `k` (a vector inside it), if it is still there: a stale id (the part
/// deleted, or the strip copied without it) is never followed outside.
fn own(doc: &Document, id: NodeId, k: Option<NodeId>) -> Option<NodeId> {
    let n = doc.node(id)?;
    k.filter(|k| n.children.contains(k) && doc.node(*k).is_some_and(|c| matches!(c.kind, NodeKind::Vector { .. })))
}

/// Print tape `id` with `pattern` (`image` the picture of an image pattern) in `color`: its print
/// part comes, goes or is redrawn, the strip lets what is under it show unless it is a picture.
fn print_as(doc: &mut Document, id: NodeId, pattern: TapePattern, color: Color, image: Option<Paint>) -> Result<()> {
    let Some(BoardItem::Tape { outline, print, .. }) = doc.get(id)?.board else { return Ok(()) };
    let (len, w) = doc.get(id).map(|n| (n.width, n.height))?;
    let path = pattern.path(len, w);
    let print = match (own(doc, id, print), path.elements().is_empty()) {
        (Some(k), true) => {
            doc.remove(k)?;
            None
        }
        (None, false) => Some(part(doc, id, "Print", &path)?),
        (k, _) => k,
    };
    let n = doc.get_mut(id)?;
    n.board = Some(BoardItem::Tape { pattern, outline, print });
    n.opacity = if pattern == TapePattern::Image { 1.0 } else { TAPE_OPACITY };
    redraw(doc, id)?;
    paint(doc, id, color)?;
    if let (Some(k), Some(image)) = (print, image) {
        doc.get_mut(k)?.fills = vec![image];
    }
    Ok(())
}

/// Redraw tape `id`'s outline and print for its size (torn ends and pattern as long as the strip).
fn redraw(doc: &mut Document, id: NodeId) -> Result<()> {
    let n = doc.get(id)?;
    let Some(BoardItem::Tape { pattern, outline, print }) = n.board else { return Ok(()) };
    let (len, w) = (n.width, n.height);
    for (k, path) in [(own(doc, id, outline), tape_outline(len, w)), (own(doc, id, print), pattern.path(len, w))] {
        let Some(k) = k else { continue };
        let c = doc.get_mut(k)?;
        c.kind = NodeKind::Vector { network: VectorNetwork::from_path(&path).into() };
        (c.width, c.height, c.transform) = (len, w, Affine::IDENTITY);
    }
    Ok(())
}

/// After an edit: tape whose size changed (an end dragged, say) is redrawn for its new size
/// rather than stretched.
pub(super) fn settle_tape(doc: &mut Document, before: &Document, touched: &BTreeSet<NodeId>) {
    for &id in touched {
        let Some(n) = doc.node(id) else { continue };
        if matches!(n.board, Some(BoardItem::Tape { .. })) && before.node(id).is_none_or(|b| (b.width, b.height) != (n.width, n.height)) {
            // Only its own parts are written, and they exist (checked by `own`).
            let _ = redraw(doc, id);
        }
    }
}

/// The colour tape `id` has: its outline's.
fn current_color(doc: &Document, id: NodeId) -> Option<Color> {
    let Some(BoardItem::Tape { outline, .. }) = doc.node(id)?.board else { return None };
    doc.node(own(doc, id, outline)?)?.fills.iter().find_map(Paint::solid_color)
}

/// Colour tape `id`: its outline takes `color`, its print a shade of it that shows on it (a
/// picture keeps its own colours). Only the strip's own vectors (by id, whatever they are named)
/// are painted, never a layer put inside it; false when neither is there any more.
pub(super) fn paint(doc: &mut Document, id: NodeId, color: Color) -> Result<bool> {
    let shade = if color.r + color.g + color.b > 1.2 {
        Color::new(color.r * 0.72, color.g * 0.72, color.b * 0.72, color.a)
    } else {
        Color::new(color.r + (1.0 - color.r) * 0.45, color.g + (1.0 - color.g) * 0.45, color.b + (1.0 - color.b) * 0.45, color.a)
    };
    let Some(BoardItem::Tape { outline, print, pattern }) = doc.get(id)?.board else { return Ok(false) };
    let print = own(doc, id, print).filter(|_| pattern != TapePattern::Image);
    let mut painted = false;
    for (part, fill) in [(own(doc, id, outline), color), (print, shade)] {
        let Some(k) = part else { continue };
        doc.get_mut(k)?.fills = vec![Paint::solid(fill)];
        painted = true;
    }
    Ok(painted)
}

/// Take away the strip `shown` while the tape tool drags (if it is still there and still tape).
/// Only the strip and its own outline and print go: a layer put inside it meanwhile (a command
/// run during the drag) moves out to where the strip was, keeping its place on the page.
fn unshow(doc: &mut Document, shown: Option<NodeId>) -> Result<()> {
    let Some(id) = shown else { return Ok(()) };
    let Some(n) = doc.node(id) else { return Ok(()) };
    let Some(BoardItem::Tape { outline, print, .. }) = n.board else { return Ok(()) };
    let kept: Vec<NodeId> = n.children.iter().copied().filter(|k| Some(*k) != outline && Some(*k) != print).collect();
    if let Some(parent) = n.parent {
        let from = doc.index_in_parent(id).unwrap_or(0);
        for (at, k) in (from..).zip(kept) {
            doc.reparent(k, parent, Some(at))?;
        }
    }
    doc.remove(id)?;
    Ok(())
}

/// Where a strip laid with the tape tool runs: from the press to the pointer, at most
/// [`TAPE_MAX_LENGTH`] long; a click (or a drag shorter than the shortest strip, at high zoom)
/// lays a short piece, as long as the tape is wide, centred on it.
fn span(ev: &PointerEvent, start: Point) -> (Point, Point) {
    let d = ev.p() - start;
    if d.hypot() * ev.zoom.max(1e-6) < CLICK_PX || d.hypot() < 1.0 {
        let half = figcraft_geom::Vec2::new(TAPE_WIDTH / 2.0, 0.0);
        return (start - half, start + half);
    }
    (start, start + d * (TAPE_MAX_LENGTH / d.hypot()).min(1.0))
}

impl Session {
    /// The tape tool pressed: the strip shows as it will be laid while it is dragged out.
    pub(crate) fn tape_down(&mut self, ev: &PointerEvent) -> Result<()> {
        let doc = self.ds()?.uid;
        self.tool.gesture = Gesture::Tape { start: ev.p(), preview: None, doc };
        self.begin_interaction("Washi tape")?;
        self.tape_drag(ev, ev.p(), None, doc)
    }

    /// The strip shown follows the pointer. It is redrawn in the document as it is now, not in the
    /// one from before the drag, so an edit made meanwhile (a command run during the drag) stays.
    /// `shown` is the strip shown till now in document `owner` (its uid), where the drag began; a
    /// drag whose document is no longer the one shown ends there instead.
    pub(crate) fn tape_drag(&mut self, ev: &PointerEvent, start: Point, shown: Option<NodeId>, owner: u64) -> Result<()> {
        if self.ds()?.uid != owner {
            return self.tape_settle(owner, shown).map(|_| ());
        }
        self.tool.gesture = Gesture::Tape { start, preview: shown, doc: owner };
        let (a, b) = span(ev, start);
        let (page, pattern, color) = (self.page()?, self.tool.board.tape, self.tool.board.tape_color);
        let ds = self.ds_mut()?;
        if ds.interaction.is_none() {
            return Err(crate::EngineError::NoGesture);
        }
        let before = ds.doc.clone();
        let mut doc = (*before).clone();
        unshow(&mut doc, shown)?;
        let id = make(&mut doc, page, a, b, pattern, color, None)?;
        crate::derived::normalize(&mut doc, &before);
        ds.doc = std::sync::Arc::new(doc);
        ds.clean_selection();
        ds.revision += 1;
        self.tool.gesture = Gesture::Tape { start, preview: Some(id), doc: owner };
        Ok(())
    }

    /// The strip shown while it was dragged goes from document `owner` (its uid), where the drag
    /// began, whichever document is shown now; what was done meanwhile (a command run during the
    /// drag) stays, as one undo step there, and none when nothing was. False when the drag had
    /// already ended (its interaction or its document gone): nothing is to be laid.
    fn tape_settle(&mut self, owner: u64, preview: Option<NodeId>) -> Result<bool> {
        let Some(ds) = self.docs.iter_mut().find(|d| d.uid == owner) else { return Ok(false) };
        if preview.is_some_and(|id| ds.doc.node(id).is_some()) {
            unshow(ds.doc_mut(), preview)?;
            ds.clean_selection();
            ds.revision += 1;
        }
        if ds.interaction.is_none() {
            return Ok(false);
        }
        self.commit_interaction_in(owner)?;
        Ok(true)
    }

    /// The tool changes before the strip is laid: only the strip shown goes.
    pub(crate) fn tape_abandon(&mut self) -> Result<()> {
        let Gesture::Tape { preview, doc, .. } = std::mem::take(&mut self.tool.gesture) else { return Ok(()) };
        self.tape_settle(doc, preview).map(|_| ())
    }

    /// After a command: a drag whose document is no longer the one shown (another tab chosen,
    /// opened or made) ends in its own document, so nothing of it is left behind or done elsewhere.
    pub(crate) fn tape_follow_document(&mut self) {
        if let Gesture::Tape { doc, .. } = self.tool.gesture
            && self.ds().map(|d| d.uid).ok() != Some(doc)
            && let Err(e) = self.tape_abandon()
        {
            log::warn!("ending a tape drag in a document no longer shown: {e}");
        }
    }

    /// Undo or redo during a drag: the drag ends first, as with another tool, so history goes back
    /// or forward from a document without the strip shown and with edits made meanwhile recorded.
    pub(crate) fn tape_before_history(&mut self) -> Result<()> {
        if matches!(self.tool.gesture, Gesture::Tape { .. }) {
            self.tool.overlay = Default::default();
            self.tape_abandon()?;
        }
        Ok(())
    }

    /// Let go: the strip shown (`preview`) goes and `board.tape` lays the strip, one undo step.
    /// Strips go on one after another: the tool stays.
    /// A drag whose document is no longer the one shown ends there, laying nothing.
    pub(crate) fn tape_up(&mut self, ev: &PointerEvent, start: Point, preview: Option<NodeId>, owner: u64) -> Result<()> {
        let here = self.ds()?.uid == owner;
        if !self.tape_settle(owner, preview)? || !here {
            return Ok(());
        }
        let (a, b) = span(ev, start);
        self.execute("board.tape", &json!({"x1": a.x, "y1": a.y, "x2": b.x, "y2": b.y}))?;
        Ok(())
    }
}
