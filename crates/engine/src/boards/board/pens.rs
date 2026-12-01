//! Saved pens for board ink (#2641): up to three Marker or Highlighter inks, kept with the
//! preferences, that the ink bar brings back in one click (`tool.pens`).

use figcraft_color::Color;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{INK_WEIGHTS, board_tool, require, set_ink};
use crate::params::{get, num, string};
use crate::tools::{ToolId, ToolState};
use crate::{Result, Session, bad};

/// How many pens can be saved.
pub const MAX_PENS: usize = 3;

const CMD: &str = "tool.pens";

/// A saved pen: a Marker or Highlighter ink.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct InkPen {
    pub highlighter: bool,
    pub color: Color,
    pub weight: f64,
}

impl InkPen {
    /// The tool the pen draws with.
    pub fn tool(&self) -> ToolId {
        if self.highlighter { ToolId::Highlighter } else { ToolId::Marker }
    }

    /// The ink `tool` draws with now, as a pen; `None` unless it is the Marker or Highlighter.
    fn of(state: &ToolState, tool: ToolId) -> Option<InkPen> {
        let highlighter = match tool {
            ToolId::Marker => false,
            ToolId::Highlighter => true,
            _ => return None,
        };
        let (color, weight, _) = state.board.ink_style(highlighter);
        Some(InkPen { highlighter, color, weight })
    }

    fn to_json(self, slot: usize) -> Value {
        json!({"slot": slot + 1, "tool": self.tool().id(), "color": self.color.to_css_hex(), "weight": self.weight})
    }
}

/// The saved pen that matches the tool and its ink now (index into `pens`), if any.
pub fn active_pen(pens: &[InkPen], state: &ToolState) -> Option<usize> {
    let now = InkPen::of(state, state.tool)?;
    pens.iter().position(|p| *p == now)
}

/// Reads the saved pens: unreadable entries are left out, weights clamped and at most
/// [`MAX_PENS`] kept, so a settings file edited by hand never costs the other preferences.
pub(crate) fn read<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<InkPen>, D::Error> {
    let v = Value::deserialize(d)?;
    let (lo, hi) = (*INK_WEIGHTS.start(), *INK_WEIGHTS.end());
    Ok(v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| serde_json::from_value::<InkPen>(p.clone()).ok())
        .filter(|p| p.weight.is_finite())
        .map(|p| InkPen { weight: p.weight.clamp(lo, hi), ..p })
        .take(MAX_PENS)
        .collect())
}

/// A slot parameter (1 to [`MAX_PENS`]) as an index; `None` when omitted.
fn slot(p: &Value, key: &str) -> Result<Option<usize>> {
    match get(p, key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => num(p, key)
            .filter(|n| n.fract() == 0.0 && (1.0..=MAX_PENS as f64).contains(n))
            .map(|n| Some(n as usize - 1))
            .ok_or_else(|| bad(CMD, format!("`{key}` is a pen's slot, 1 to {MAX_PENS}"))),
    }
}

/// `tool.pens`: save, use, remove or list the saved pens.
pub(super) fn pens_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    // `save` is true (the first free slot) or a slot to save over.
    let save = match get(p, "save") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some(None),
        Some(_) => Some(slot(p, "save")?),
    };
    let (used, removed) = (slot(p, "use")?, slot(p, "remove")?);
    if [save.is_some(), used.is_some(), removed.is_some()].iter().filter(|b| **b).count() > 1 {
        return Err(bad(CMD, "give one of `save`, `use` and `remove`"));
    }
    if string(p, "tool").is_some() && save.is_none() {
        return Err(bad(CMD, "`tool` names whose ink `save` keeps"));
    }
    let pens = &s.prefs.ink_pens;
    if let Some(at) = save {
        require(s, CMD)?;
        let tool = match string(p, "tool") {
            Some(t) => ToolId::from_id(&t).filter(|t| matches!(t, ToolId::Marker | ToolId::Highlighter)),
            None => Some(s.tool.tool),
        };
        let pen = tool
            .and_then(|t| InkPen::of(&s.tool, t))
            .ok_or_else(|| bad(CMD, "a pen keeps the Marker's or Highlighter's ink: choose one of them or name it in `tool`"))?;
        let pens = &mut s.prefs.ink_pens;
        let held = pens.iter().position(|p| *p == pen);
        // An explicit slot is one in use (saved over) or the next free one, and two slots never
        // keep the same ink.
        match (at, held) {
            (Some(i), _) if i > pens.len() => {
                return Err(bad(CMD, format!("slot {} is empty and slots fill in order: save in slot {}", i + 1, pens.len() + 1)));
            }
            (Some(i), Some(j)) if j != i => return Err(bad(CMD, format!("pen {} already keeps this ink", j + 1))),
            (Some(i), _) if i < pens.len() => pens[i] = pen,
            (None, Some(_)) => {}
            _ if pens.len() >= MAX_PENS => {
                return Err(bad(CMD, format!("all {MAX_PENS} pens are saved: remove one, or save over one with `save: 1` to `{MAX_PENS}`")));
            }
            _ => pens.push(pen),
        }
        s.prefs_unsaved = true;
    } else if let Some(i) = used {
        let pen = *pens.get(i).ok_or_else(|| bad(CMD, format!("no pen is saved in slot {}", i + 1)))?;
        board_tool(s, pen.tool())?;
        set_ink(s, pen.tool(), Some(Some(pen.color)), Some(pen.weight));
    } else if let Some(i) = removed {
        if i >= pens.len() {
            return Err(bad(CMD, format!("no pen is saved in slot {}", i + 1)));
        }
        s.prefs.ink_pens.remove(i);
        s.prefs_unsaved = true;
    }
    let pens = &s.prefs.ink_pens;
    Ok(json!({
        "pens": pens.iter().enumerate().map(|(i, p)| p.to_json(i)).collect::<Vec<_>>(),
        "active": active_pen(pens, &s.tool).map(|i| i + 1),
    }))
}
