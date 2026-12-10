//! Stickers: small pictures drawn for FigCraft ([`Sticker`]), placed as a frame holding their parts
//! (vectors that scale with it), larger than a stamp, resized and turned like any layer. Like a
//! stamp, a sticker sticks to the object it lands on and moves with it ([`super::settle_stamps`]).

use figcraft_doc::{STICKER_SIZE, Sticker};

use super::code::coord;
use super::items::{add, soft_shadow};
use super::{
    BoardItem, Constraints, EngineError, HConstraint, NodeKind, Paint, Result, Session, VConstraint, Value, VectorNetwork, author, bad, get, json,
    require,
};
use crate::cmd::CommandSpec;
use crate::spec;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "board.sticker",
            "Sticker",
            "{name (a sticker id from board.stickers, or its name), x?, y? (its centre on the page; default the middle of the view)} → {id, name}  a picture 100 across that sticks to the object it lands on and moves with it, as a stamp does; it resizes and turns like any layer",
            true,
            sticker_cmd
        ),
        spec!("board.stickers", "List stickers", "{} → [{id, name}]", false, |_, _| {
            Ok(Value::Array(Sticker::ALL.iter().map(|k| json!({"id": k.id(), "name": k.label()})).collect()))
        }),
    ]
}

/// The sticker `v` names, or why not.
pub(super) fn sticker_of(cmd: &str, v: &str) -> Result<Sticker> {
    Sticker::from_id(v).ok_or_else(|| {
        let known: Vec<&str> = Sticker::ALL.iter().map(|k| k.id()).collect();
        bad(cmd, format!("unknown sticker `{v}` ({})", known.join("|")))
    })
}

fn sticker_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.sticker";
    require(s, cmd)?;
    let sticker = match get(p, "name") {
        Some(Value::String(v)) => sticker_of(cmd, v)?,
        _ => return Err(bad(cmd, "`name` is a sticker id from board.stickers")),
    };
    let view = &s.ds()?.view;
    let (x, y) = (coord(cmd, p, "x", view.cx)?, coord(cmd, p, "y", view.cy)?);
    let author = author(s);
    let page = s.page()?;
    let doc = s.doc_mut()?;
    let half = STICKER_SIZE / 2.0;
    // It sticks to the object it lands on (it moves with it), as a stamp does.
    let on = figcraft_doc::stamp_target(doc, page, figcraft_geom::Point::new(x, y), None);
    let id = add(doc, page, NodeKind::Frame, sticker.label(), (x - half, y - half), (STICKER_SIZE, STICKER_SIZE), |n| {
        n.fills.clear();
        n.clip = false;
        n.constrain_proportions = true;
        n.board = Some(BoardItem::Sticker { sticker, author, on });
    })?;
    for (i, part) in sticker.parts().iter().enumerate() {
        let path = figcraft_geom::BezPath::from_svg(part.d).map_err(|e| EngineError::Other(format!("sticker part: {e}")))?;
        let name = if i == 0 { "Backing" } else { "Part" };
        add(doc, id, NodeKind::Vector { network: VectorNetwork::from_path(&path).into() }, name, (0.0, 0.0), (STICKER_SIZE, STICKER_SIZE), |n| {
            n.fills = vec![Paint::solid(part.color)];
            n.strokes.clear();
            // The picture scales with the sticker as it is resized.
            n.constraints = Constraints { horizontal: HConstraint::Scale, vertical: VConstraint::Scale };
            if i == 0 {
                n.effects = vec![soft_shadow()];
            }
        })?;
    }
    s.set_selection(vec![id]);
    Ok(json!({"id": id, "name": sticker.id()}))
}

/// `tool.stamp`'s `sticker`: the sticker its clicks place instead of a stamp (`None` when it isn't
/// given). Anything but a sticker's id or name is refused.
pub(super) fn tool_sticker(p: &Value) -> Result<Option<Sticker>> {
    match get(p, "sticker") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(v)) => sticker_of("tool.stamp", v).map(Some),
        Some(_) => Err(bad("tool.stamp", "`sticker` is a sticker id from board.stickers")),
    }
}
