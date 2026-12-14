//! Generate an icon or vector from a description (`vector.generate`): the model connected in the
//! Agent tab draws it as SVG, and FigCraft's own SVG importer turns that into a frame of editable
//! vector layers. Strokes stay strokes, with their weight, caps and joins; nothing is outlined.
//!
//! Without `svg` the command checks that a model can be asked and hands the description to the
//! window, with where the result goes: inside the one selected frame (its middle), else the middle
//! of the view. The window asks the model and comes back with `svg` and that place, and the
//! drawing is imported, sized and placed there as one undo step. With `svg` given (an agent's own
//! drawing) no model is asked. The importer's limits apply, and markup it can't read is refused
//! with its reason.

use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_geom::Affine;
use serde_json::{Value, json};

use crate::agent::AgentModel;
use crate::cmd::CommandSpec;
use crate::params::{get, id, num, string};
use crate::{EngineError, Result, Session, bad};

const CMD: &str = "vector.generate";
/// Most characters a description may have.
pub const MAX_PROMPT: usize = 1_000;
/// The side the result is sized to when no `size` is given, in pixels.
pub const DEFAULT_SIZE: f64 = 24.0;
/// The largest `size` and the largest `stroke`, in pixels.
pub const MAX_SIZE: f64 = 4096.0;
/// The layer is named after the description, cut to this many characters.
const MAX_NAME: usize = 60;

/// The SVG document in a model's answer: from the first `<svg` to the last `</svg>`, so code
/// fences and words around it are dropped. `None` when the answer holds none.
pub fn svg_markup(answer: &str) -> Option<&str> {
    let start = answer.find("<svg")?;
    let end = answer.rfind("</svg>")? + "</svg>".len();
    answer.get(start..end).filter(|_| end > start)
}

/// The description, trimmed: refused when it is empty or longer than [`MAX_PROMPT`] characters.
fn prompt(p: &Value) -> Result<String> {
    let prompt = string(p, "prompt").map(|s| s.trim().to_string()).unwrap_or_default();
    if prompt.is_empty() {
        return Err(bad(CMD, "`prompt` describes the icon or vector to draw, such as \"a settings gear\""));
    }
    if prompt.chars().count() > MAX_PROMPT {
        return Err(bad(CMD, format!("`prompt` is at most {MAX_PROMPT} characters")));
    }
    Ok(prompt)
}

/// The length `key` gives, from above 0 to [`MAX_SIZE`] pixels; `None` when it isn't given.
fn length(p: &Value, key: &str) -> Result<Option<f64>> {
    match get(p, key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => match num(p, key) {
            Some(v) if v.is_finite() && v > 0.0 && v <= MAX_SIZE => Ok(Some(v)),
            _ => Err(bad(CMD, format!("`{key}` is a length in pixels, above 0 and at most {MAX_SIZE}"))),
        },
    }
}

/// May the drawing go inside layer `i`: a frame or component of this file that isn't part of an
/// instance (as a paste goes into the selected frame).
fn holds_drawing(doc: &Document, i: NodeId) -> bool {
    doc.node(i).is_some_and(|n| {
        matches!(n.kind, NodeKind::Frame | NodeKind::Component { .. })
            && !n.is_board_atom()
            && !crate::components::inside_instance(doc, i)
            && !doc.is_remote(i)
    })
}

/// Where the drawing goes: `parent` (a frame), else the one selected frame, else the page; and the
/// point its middle goes to in that layer's space: `x`, `y`, else the middle of the frame, or of
/// the view on the page.
fn placement(s: &Session, p: &Value) -> Result<(NodeId, f64, f64)> {
    let page = s.page()?;
    let doc = s.doc()?;
    let parent = match id(p, "parent") {
        Some(i) if i == page => page,
        Some(i) if holds_drawing(doc, i) && doc.page_of(i) == Some(page) => i,
        Some(i) => return Err(bad(CMD, format!("`parent` {} is not a frame on the current page that can hold the drawing", i.0))),
        None => {
            let sel = s.selection();
            sel.first().copied().filter(|i| sel.len() == 1 && holds_drawing(doc, *i)).unwrap_or(page)
        }
    };
    let middle = if parent == page {
        let v = &s.ds()?.view;
        (v.cx, v.cy)
    } else {
        let n = doc.get(parent)?;
        (n.width / 2.0, n.height / 2.0)
    };
    let x = num(p, "x").filter(|v| v.is_finite()).unwrap_or(middle.0);
    let y = num(p, "y").filter(|v| v.is_finite()).unwrap_or(middle.1);
    Ok((parent, x, y))
}

/// Refused with why when the window's model can't be asked for a drawing now.
fn check_model(s: &Session) -> Result<()> {
    let why = match s.agent_model {
        AgentModel::None => "no AI model is connected: connect one in the Agent tab to generate vectors from a description",
        AgentModel::ToolsOnly => {
            "the AI model in the Agent tab is connected through a command-line agent, which runs with the tools of its own setup: connect a model with an API key to generate vectors"
        }
        AgentModel::Ready | AgentModel::Busy if s.vector_generating => "a vector is already being generated: try again when it is placed",
        AgentModel::Ready | AgentModel::Busy => return Ok(()),
    };
    Err(EngineError::Disabled(CMD.into(), why.into()))
}

pub(crate) fn generate(s: &mut Session, p: &Value) -> Result<Value> {
    if get(p, "svg").is_none() {
        // Asked first: without a model nothing else matters (and the web app never has one).
        check_model(s)?;
    }
    let prompt = prompt(p)?;
    let size = length(p, "size")?;
    let stroke = length(p, "stroke")?;
    let (parent, x, y) = placement(s, p)?;
    if let Some(svg) = get(p, "svg") {
        let svg = svg.as_str().ok_or_else(|| bad(CMD, "`svg` is SVG markup (a string)"))?;
        let svg = svg_markup(svg).ok_or_else(|| bad(CMD, "`svg` holds no <svg> element"))?;
        return import(s, &prompt, svg, size.unwrap_or(DEFAULT_SIZE), stroke, parent, (x, y));
    }
    // The window places the drawing in the file in front when it comes back: one behind it would
    // have its request answered and the drawing thrown away.
    if s.behind_front {
        return Err(EngineError::Disabled(
            CMD.into(),
            "the model's drawing is placed in the file in front: bring this file to the front first, or give the drawing yourself with `svg`".into(),
        ));
    }
    // A file that can't be edited now isn't asked for: the drawing couldn't be placed. (Checked
    // again when it comes back, in case that changed meanwhile.)
    let ds = s.ds()?;
    if ds.preview.is_some() {
        return Err(EngineError::Disabled(CMD.into(), crate::PREVIEW_READ_ONLY.into()));
    }
    if let Some(why) = s.live_read_only(ds.uid) {
        return Err(EngineError::Disabled(CMD.into(), why.into()));
    }
    let doc = ds.uid;
    let parent = (parent != s.page()?).then_some(parent.0);
    let request = json!({"doc": doc, "prompt": prompt, "size": size.unwrap_or(DEFAULT_SIZE), "stroke": stroke, "parent": parent, "x": x, "y": y});
    s.request_ui("agent.generateVector", request);
    Ok(json!({"sent": true}))
}

/// Import `svg` under `parent` as one undo step: a frame of vector layers named after `prompt`,
/// its longer side `size`, its middle at `at`, every stroke `stroke` wide when that is given (else
/// as drawn, scaled with the drawing), and selected.
fn import(s: &mut Session, prompt: &str, svg: &str, size: f64, stroke: Option<f64>, parent: NodeId, at: (f64, f64)) -> Result<Value> {
    let name: String = prompt.lines().next().unwrap_or_default().chars().take(MAX_NAME).collect();
    let (id, notes, shapes) = s.grouped("Generate vector", |s| {
        let before = s.ds()?.doc.clone();
        let doc = s.doc_mut()?;
        let imported = figcraft_svg::import_svg_with_notes(doc, svg.as_bytes(), parent, 0.0, 0.0, &name)
            .map_err(|e| bad(CMD, format!("the SVG can't be imported: {e}")))?;
        let id = imported.frame;
        let layers = doc.subtree(id);
        // The layers that draw: paths come in as vectors, circles and rectangles as the shapes they
        // are (vector edit mode turns those into vectors when it opens on them).
        let shapes = layers.iter().filter(|i| doc.node(**i).is_some_and(|n| !n.kind.is_container())).count();
        if shapes == 0 {
            return Err(bad(CMD, "the SVG draws no shapes"));
        }
        let side = doc.get(id).map(|n| n.width.max(n.height))?;
        if side > 0.0 {
            crate::cmd::arrange::scale_node(doc, id, size / side)?;
        }
        if let Some(w) = stroke {
            for i in &layers {
                let n = doc.get_mut(*i)?;
                if !n.strokes.is_empty() {
                    n.stroke.weight = w;
                    n.stroke.sides = None;
                }
            }
        }
        let n = doc.get_mut(id)?;
        n.transform = Affine::translate(((at.0 - n.width / 2.0).round(), (at.1 - n.height / 2.0).round()));
        s.check_grouped_edit(CMD, before.clone())?;
        // An auto layout frame takes the drawing into its flow now, inside the group.
        crate::normalize(s.doc_mut()?, &before);
        Ok((id, imported.notes, shapes))
    })?;
    s.set_selection(vec![id]);
    Ok(json!({"id": id, "shapes": shapes, "notes": notes}))
}

pub(crate) fn spec() -> CommandSpec {
    crate::spec!(
        CMD,
        "Generate vector",
        "{prompt (what to draw, such as \"a settings gear\"; at most 1000 characters), size? (px of its longer side, above 0 to 4096; default 24), stroke? (px: every stroke this wide; default: as drawn, scaled with it), svg? (the drawing as SVG markup: imported as given, no model is asked), parent? (a frame on the current page to put it in; default: the one selected frame, else the page), x?, y? (its middle in the parent's space; default: the middle of the frame, else of the view)}  the AI model connected in the Agent tab draws the description as SVG; it is imported as a frame of editable vector layers (strokes stay strokes with their weight, caps and joins), sized and placed as one undo step and selected. Without svg the window asks the model and places the drawing when it answers → {sent}; refused when no model is connected, it is connected through a command-line agent (which runs with tools of its own setup) or a vector is already being drawn. With svg → {id, shapes (the drawn layers made: paths as vectors, circles and rectangles as those shapes), notes (what the importer couldn't keep)}; refused with the importer's reason when it can't read the markup or the markup is past its limits",
        false,
        generate
    )
}
