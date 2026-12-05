//! Washi tape: a see-through strip of patterned tape laid from one point to another at any
//! angle ([`BoardItem::Tape`]). It is a frame turned to run along the line, holding its zigzag-ended
//! outline and its print (vectors), so selecting, moving, rotating, deleting, undo, saving and live
//! sessions treat it like any other layer; `board.setColor` recolours it.

use figcraft_doc::{TAPE_LENGTH, TAPE_MAX_LENGTH, TAPE_WIDTH, TapePattern, tape_outline};

use super::code::coord;
use super::items::add;
use super::{
    Affine, BoardItem, Color, Constraints, Document, Gesture, HConstraint, NodeId, NodeKind, Point, PointerEvent, Result, Session, ToolId,
    VConstraint, Value, VectorNetwork, bad, board_tool, color_param, get, json, require, string,
};
use crate::cmd::CommandSpec;
use crate::spec;
use figcraft_color::Paint;

/// How opaque tape is: what lies under it shows through.
pub const TAPE_OPACITY: f32 = 0.8;
/// A drag shorter than this (screen pixels) is a click.
const CLICK_PX: f64 = 4.0;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "board.tape",
            "Washi tape",
            "{x1, y1, x2, y2 (where it starts and ends on the page, 1 to 10000 apart), pattern?: stripes|dots|grid|plain (default the tape tool's), color? (a board colour name or hex; default the tape tool's, pink at first)} → {id}  a see-through strip 32 wide with torn ends, turned to run from the start to the end",
            true,
            tape_cmd
        ),
        spec!(
            "tool.tape",
            "Washi tape",
            "{pattern?: stripes|dots|grid|plain, color?} (drag to lay a strip from where the drag starts to where it ends; a click lays one 200 long)",
            false,
            |s, p| {
                // Everything is checked before the tool keeps a choice, so a refused call changes nothing.
                let pattern = string(p, "pattern").map(|v| pattern_of("tool.tape", &v)).transpose()?;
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
    TapePattern::from_id(v).ok_or_else(|| bad(cmd, format!("unknown pattern `{v}` (stripes|dots|grid|plain)")))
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
    let id = make(s.doc_mut()?, page, a, b, pattern, color)?;
    s.set_selection(vec![id]);
    Ok(json!({"id": id}))
}

/// A strip of tape from `a` to `b` on `page` (they are 1 to [`TAPE_MAX_LENGTH`] apart).
fn make(doc: &mut Document, page: NodeId, a: Point, b: Point, pattern: TapePattern, color: Color) -> Result<NodeId> {
    let len = (b - a).hypot();
    let angle = (b.y - a.y).atan2(b.x - a.x);
    let id = add(doc, page, NodeKind::Frame, pattern.label(), (0.0, 0.0), (len, TAPE_WIDTH), |n| {
        // The middle of its start edge at `a`, running towards `b`.
        n.transform = Affine::translate(a.to_vec2()) * Affine::rotate(angle) * Affine::translate((0.0, -TAPE_WIDTH / 2.0));
        n.fills.clear();
        n.clip = false;
        n.opacity = TAPE_OPACITY;
    })?;
    let mut part = |name: &str, path: figcraft_geom::BezPath| -> Result<Option<NodeId>> {
        if path.elements().is_empty() {
            return Ok(None);
        }
        let network = VectorNetwork::from_path(&path).into();
        add(doc, id, NodeKind::Vector { network }, name, (0.0, 0.0), (len, TAPE_WIDTH), |n| {
            n.strokes.clear();
            // A strip resized by hand stretches its print with it.
            n.constraints = Constraints { horizontal: HConstraint::Scale, vertical: VConstraint::Scale };
        })
        .map(Some)
    };
    let outline = part("Tape", tape_outline(len, TAPE_WIDTH))?;
    let print = part("Print", pattern.path(len, TAPE_WIDTH))?;
    doc.get_mut(id)?.board = Some(BoardItem::Tape { pattern, outline, print });
    paint(doc, id, color)?;
    Ok(id)
}

/// Colour tape `id`: its outline takes `color`, its print a shade of it that shows on it. Only
/// the strip's own vectors (by id, whatever they are named) are painted, never a layer put inside
/// it; false when neither is there any more.
pub(super) fn paint(doc: &mut Document, id: NodeId, color: Color) -> Result<bool> {
    let shade = if color.r + color.g + color.b > 1.2 {
        Color::new(color.r * 0.72, color.g * 0.72, color.b * 0.72, color.a)
    } else {
        Color::new(color.r + (1.0 - color.r) * 0.45, color.g + (1.0 - color.g) * 0.45, color.b + (1.0 - color.b) * 0.45, color.a)
    };
    let n = doc.get(id)?;
    let Some(BoardItem::Tape { outline, print, .. }) = n.board else { return Ok(false) };
    let children = n.children.clone();
    let mut painted = false;
    for (part, fill) in [(outline, color), (print, shade)] {
        // A stale id (the part deleted, or the strip copied without it) is never followed outside.
        let Some(k) = part.filter(|k| children.contains(k)) else { continue };
        let n = doc.get_mut(k)?;
        if matches!(n.kind, NodeKind::Vector { .. }) {
            n.fills = vec![Paint::solid(fill)];
            painted = true;
        }
    }
    Ok(painted)
}

/// Where a strip laid with the tape tool runs: from the press to the pointer, at most
/// [`TAPE_MAX_LENGTH`] long; a click (or a drag shorter than the shortest strip, at high zoom)
/// lays one [`TAPE_LENGTH`] long centred on it.
fn span(ev: &PointerEvent, start: Point) -> (Point, Point) {
    let d = ev.p() - start;
    if d.hypot() * ev.zoom.max(1e-6) < CLICK_PX || d.hypot() < 1.0 {
        let half = figcraft_geom::Vec2::new(TAPE_LENGTH / 2.0, 0.0);
        return (start - half, start + half);
    }
    (start, start + d * (TAPE_MAX_LENGTH / d.hypot()).min(1.0))
}

impl Session {
    /// The tape tool pressed: the strip shows as it will be laid while it is dragged out.
    pub(crate) fn tape_down(&mut self, ev: &PointerEvent) -> Result<()> {
        self.tool.gesture = Gesture::Tape { start: ev.p() };
        self.begin_interaction("Washi tape")?;
        self.tape_drag(ev, ev.p())
    }

    pub(crate) fn tape_drag(&mut self, ev: &PointerEvent, start: Point) -> Result<()> {
        self.tool.gesture = Gesture::Tape { start };
        let (a, b) = span(ev, start);
        let (page, pattern, color) = (self.page()?, self.tool.board.tape, self.tool.board.tape_color);
        self.preview(|d, _| make(d, page, a, b, pattern, color).map(|_| ()))
    }

    /// Let go: the preview goes and `board.tape` lays the strip, one undo step.
    pub(crate) fn tape_up(&mut self, ev: &PointerEvent, start: Point) -> Result<()> {
        self.cancel_interaction()?;
        let (a, b) = span(ev, start);
        self.execute("board.tape", &json!({"x1": a.x, "y1": a.y, "x2": b.x, "y2": b.y}))?;
        self.board_placed();
        Ok(())
    }
}
