//! The Check designs window: the hard-coded values on the page in front that a variable or style
//! of the file or an enabled library holds, as `variable.suggest` lists them, each with the
//! variables and styles that match it, nearest first. A row's Apply binds its layer to the match
//! picked in its menu (`variable.bind`, `library.bindVariable`, `style.apply` or
//! `library.applyStyle`); Apply to all binds every row as one undo step (`command.batch`).
//!
//! The list follows the file: after an edit, an undo, a page or file switch it is asked for again
//! (once a drag or a text preview is over), so bound layers leave it. It opens from the Design
//! panel with nothing selected.

use std::sync::{Arc, Weak};

use egui::{Align2, Id, RichText, Sense, pos2, vec2};
use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, NodeId};
use serde_json::{Value, json};

use crate::FigApp;
use crate::i18n::{tr, tr_noop, trf};
use crate::theme::{Tokens, regular};
use crate::{a11y, widgets};

/// One hard-coded value: a row of `variable.suggest`.
#[derive(Clone, Debug)]
pub struct Row {
    pub node: u64,
    /// The layer's name.
    pub name: String,
    /// The property holding it (`fills/0/color`, `cornerRadius`, `textStyle`…).
    pub property: String,
    pub value: Value,
    /// The variables and styles that match, nearest first (never empty).
    pub matches: Vec<Value>,
    /// The match Apply binds: the nearest until the user picks another.
    pub picked: usize,
}

impl Row {
    fn of(v: &Value) -> Option<Row> {
        Some(Row {
            node: v.get("node")?.as_u64()?,
            name: v.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
            property: v.get("property")?.as_str()?.to_string(),
            value: v.get("value").cloned().unwrap_or(Value::Null),
            matches: v.get("matches")?.as_array().filter(|m| !m.is_empty())?.clone(),
            picked: 0,
        })
    }

    fn picked(&self) -> &Value {
        &self.matches[self.picked.min(self.matches.len() - 1)]
    }

    /// The command that binds the picked match, as a `command.batch` step: `{command, params}`.
    pub fn step(&self) -> Value {
        let m = self.picked();
        let library = m.get("library").filter(|l| !l.is_null());
        let ids = json!([self.node]);
        let (command, mut params) = if m["type"] == "style" {
            let mut p = json!({"ids": ids, "style": m["id"]});
            // A paint style goes on the list the colour is in; a text style needs no target.
            match self.property.split('/').next() {
                Some("fills") => p["target"] = json!("fill"),
                Some("strokes") => p["target"] = json!("stroke"),
                _ => {}
            }
            (if library.is_some() { "library.applyStyle" } else { "style.apply" }, p)
        } else {
            let p = json!({"ids": ids, "field": self.property, "variable": m["id"]});
            (if library.is_some() { "library.bindVariable" } else { "variable.bind" }, p)
        };
        if let Some(l) = library {
            params["library"] = l.clone();
        }
        json!({"command": command, "params": params})
    }
}

/// The window's state.
pub struct Shown {
    pub rows: Vec<Row>,
    /// The file, page and version listed: another one lists again.
    uid: u64,
    page: Option<NodeId>,
    listed: Weak<Document>,
    /// Just opened: the keyboard goes to the window.
    focus: bool,
}

/// Open the window on the page in front (it lists on its first frame).
pub fn open(app: &mut FigApp) {
    app.ui.check_designs = Some(Shown { rows: Vec::new(), uid: 0, page: None, listed: Weak::new(), focus: true });
}

/// Ask `variable.suggest` again when the file in front, its page or its version changed since the
/// list was made; with no file the window goes.
fn list_when_changed(app: &mut FigApp) {
    let Some(shown) = &app.ui.check_designs else { return };
    let Ok(ds) = app.session.ds() else {
        app.ui.check_designs = None;
        return;
    };
    let page = app.session.page().ok();
    // A drag or a text preview changes the file every frame: the list waits for it to end.
    if ds.interaction.is_some()
        || ds.text_preview.is_some()
        || (shown.uid == ds.uid && shown.page == page && shown.listed.as_ptr() == Arc::as_ptr(&ds.doc))
    {
        return;
    }
    let uid = ds.uid;
    let found = app.run("variable.suggest", json!({"scope": "page"}));
    let mut rows: Vec<Row> = found.iter().flat_map(|r| r["suggestions"].as_array().into_iter().flatten()).filter_map(Row::of).collect();
    // The weak reference keeps the listed version's address from being reused.
    let listed = app.session.ds().map(|d| Arc::downgrade(&d.doc)).unwrap_or_default();
    let Some(shown) = app.ui.check_designs.as_mut() else { return };
    // A row still listed keeps the match the user picked.
    for r in &mut rows {
        let before = shown.rows.iter().find(|o| o.node == r.node && o.property == r.property).map(|o| o.picked()["id"].clone());
        if let Some(i) = before.and_then(|id| r.matches.iter().position(|m| m["id"] == id)) {
            r.picked = i;
        }
    }
    shown.rows = rows;
    (shown.uid, shown.page, shown.listed) = (uid, page, listed);
}

/// What the user did in the window this frame.
enum Act {
    None,
    Apply(usize),
    All,
    Close,
}

pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    list_when_changed(app);
    let Some(shown) = app.ui.check_designs.as_mut() else { return };
    let t = Tokens::get(ctx);
    let mut open = true;
    let mut act = Act::None;
    // Beside the properties panel, as plug-in panels open.
    let at = pos2(ctx.content_rect().right() - 252.0, 52.0);
    crate::dialogs::floating(tr("Check designs"), ctx)
        .id(Id::unique("check_designs"))
        .pivot(Align2::RIGHT_TOP)
        .default_pos(at)
        .open(&mut open)
        .show(ctx, |ui| act = body(ui, &t, shown));
    let steps: Vec<Value> = match act {
        Act::None if open => return,
        Act::None | Act::Close => {
            app.ui.check_designs = None;
            return;
        }
        Act::Apply(i) => shown.rows.get(i).map(Row::step).into_iter().collect(),
        Act::All => shown.rows.iter().map(Row::step).collect(),
    };
    apply(app, steps);
}

/// Run `steps`: one as it is, several as one undo step. The list is made again next frame.
fn apply(app: &mut FigApp, steps: Vec<Value>) {
    let n = steps.len();
    let done = match steps.as_slice() {
        [] => return,
        [one] => app.run(one["command"].as_str().unwrap_or_default(), one["params"].clone()),
        _ => app.run("command.batch", json!({"label": "Apply suggestions", "commands": steps})),
    };
    if done.is_some() {
        // Said aloud too: the row (and the focus on its Apply) goes.
        app.toast(trf("Values bound to a variable or style: {n}", &[("n", &n)]));
    }
}

fn body(ui: &mut egui::Ui, t: &Tokens, shown: &mut Shown) -> Act {
    let mut act = Act::None;
    ui.set_width(380.0);
    let focus = std::mem::take(&mut shown.focus);
    if shown.rows.is_empty() {
        ui.add(egui::Label::new(tr("Nothing found: no hard-coded value on this page matches a variable or style.")).wrap());
    } else {
        let n = shown.rows.len();
        let intro = trf("Hard-coded values that match a variable or style: {n}", &[("n", &n)]);
        ui.add(egui::Label::new(RichText::new(intro).color(t.text_secondary).font(regular(11.0))).wrap());
        ui.add_space(6.0);
        egui::ScrollArea::vertical().id_salt("check_designs").max_height(320.0).show(ui, |ui| {
            for (i, r) in shown.rows.iter_mut().enumerate() {
                if ui.push_id((r.node, i), |ui| row(ui, t, r)).inner {
                    act = Act::Apply(i);
                }
            }
        });
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let close = widgets::button(ui, tr("Close"), false, true);
        let all = widgets::button(ui, tr("Apply to all"), true, !shown.rows.is_empty());
        if focus {
            if shown.rows.is_empty() { close.request_focus() } else { all.request_focus() }
        }
        if close.clicked() {
            act = Act::Close;
        }
        if all.clicked() {
            act = Act::All;
        }
    });
    act
}

/// One value: a swatch for a colour, the layer, the property and value, the match menu and Apply.
/// True when Apply was clicked.
fn row(ui: &mut egui::Ui, t: &Tokens, r: &mut Row) -> bool {
    let mut apply = false;
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
        if let Some(c) = r.value.as_str().and_then(Color::from_hex) {
            widgets::paint_swatch(ui.painter(), rect, &Paint::solid(c));
        }
        let property = property_label(&r.property);
        let value = value_text(&r.value);
        ui.vertical(|ui| {
            ui.set_width(150.0);
            ui.add(egui::Label::new(RichText::new(&r.name).color(t.text)).truncate());
            let detail = RichText::new(format!("{property} · {value}")).color(t.text_secondary).font(regular(11.0));
            ui.add(egui::Label::new(detail).truncate());
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let picked = match_label(r.picked());
            let button = widgets::button(ui, tr("Apply"), false, true);
            let name = trf("Apply {match} to {property} of {layer}", &[("match", &picked), ("property", &property), ("layer", &r.name)]);
            a11y::named_button(&button, &name);
            apply = button.clicked();
            let menu = widgets::dropdown(ui, &picked, ui.available_width().min(150.0), None);
            crate::right::menu_popup(&menu).show(|ui| {
                for (i, m) in r.matches.iter().enumerate() {
                    if crate::right::menu_item(ui, &match_label(m), "") {
                        r.picked = i;
                    }
                }
            });
        });
    });
    apply
}

/// A match as its menu shows it: its name, its library's, and a near match's value.
fn match_label(m: &Value) -> String {
    let mut s = m["name"].as_str().unwrap_or_default().to_string();
    if let Some(lib) = m.get("libraryName").and_then(Value::as_str) {
        s = format!("{s} · {lib}");
    }
    if m["exact"] == false
        && let Some(v) = m.get("value")
    {
        s = format!("{s} ({})", value_text(v));
    }
    s
}

/// A value as the panels show it: a colour's hex digits, a number, a text's font and size.
fn value_text(v: &Value) -> String {
    match v {
        Value::String(hex) => hex.trim_start_matches('#').to_uppercase(),
        Value::Number(x) => x.as_f64().map(widgets::fmt_num_local).unwrap_or_default(),
        Value::Object(o) => {
            let field = |k: &str| o.get(k).map(value_text).unwrap_or_default();
            format!("{} {} {}", field("fontFamily"), field("fontStyle"), field("fontSize")).trim().to_string()
        }
        _ => String::new(),
    }
}

/// The name of property `key` as the Design panel calls it.
fn property_label(key: &str) -> String {
    let label = match key.split('/').next().unwrap_or(key) {
        "fills" => tr_noop("Fill"),
        "strokes" => tr_noop("Stroke"),
        "gap" => tr_noop("Gap"),
        "crossGap" => tr_noop("Row gap"),
        "paddingTop" => tr_noop("Top padding"),
        "paddingRight" => tr_noop("Right padding"),
        "paddingBottom" => tr_noop("Bottom padding"),
        "paddingLeft" => tr_noop("Left padding"),
        "cornerRadius" => tr_noop("Corner radius"),
        "topLeftRadius" => tr_noop("Top left radius"),
        "topRightRadius" => tr_noop("Top right radius"),
        "bottomRightRadius" => tr_noop("Bottom right radius"),
        "bottomLeftRadius" => tr_noop("Bottom left radius"),
        "fontSize" => tr_noop("Font size"),
        "lineHeight" => tr_noop("Line height"),
        "letterSpacing" => tr_noop("Letter spacing"),
        "textStyle" => tr_noop("Text style"),
        _ => return key.to_string(),
    };
    tr(label).to_string()
}

#[cfg(test)]
#[path = "check_designs_tests.rs"]
mod tests;
