use super::{Align2, Context, FigApp, NodeId, RichText, Tokens, json, tr, trn, vec2};

/// One match of the last search, as `edit.findReplace` lists it.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindResult {
    pub id: NodeId,
    pub name: String,
    pub page_name: String,
    /// `text` (the layer's text matched) or `name` (only its name did).
    pub field: String,
    /// The matched text with a little context.
    pub text: String,
}

/// The Find and replace window's fields and its results list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FindUi {
    pub find: String,
    pub replace: String,
    pub results: Vec<FindResult>,
    /// The results Replace changes.
    pub picked: Vec<NodeId>,
    /// The result stepped to last.
    pub current: Option<usize>,
}

impl FindUi {
    /// The picked results whose text matched: the ones Replace (text only, like Replace all) changes.
    pub fn picked_text(&self) -> Vec<NodeId> {
        self.results.iter().filter(|r| r.field == "text" && self.picked.contains(&r.id)).map(|r| r.id).collect()
    }
}

/// Pick `id`, or unpick it when picked.
fn toggle(picked: &mut Vec<NodeId>, id: NodeId) {
    if let Some(at) = picked.iter().position(|i| *i == id) {
        picked.remove(at);
    } else {
        picked.push(id);
    }
}

/// Search again (layers and their names), keeping the picks that are still results.
pub(crate) fn search(app: &mut FigApp, f: &mut FindUi, select: bool) {
    let Some(v) = app.run("edit.findReplace", json!({"find": f.find, "layerNames": true, "select": select})) else { return };
    f.results = serde_json::from_value(v["results"].clone()).unwrap_or_default();
    f.picked.retain(|i| f.results.iter().any(|r| r.id == *i));
    f.current = None;
}

/// Select result `k` and frame it.
pub(crate) fn step_to(app: &mut FigApp, f: &mut FindUi, k: usize) {
    let Some(r) = f.results.get(k) else { return };
    app.run("select.set", json!({"ids": [r.id]}));
    app.run("view.zoomSelection", json!({}));
    f.current = Some(k);
}

/// Replace in the picked results only, in one undo step, then refresh the list.
pub(crate) fn replace_picked(app: &mut FigApp, f: &mut FindUi) {
    let picked = f.picked_text();
    if picked.is_empty() {
        return;
    }
    app.run("edit.findReplace", json!({"find": f.find, "replace": f.replace, "layerNames": false, "picked": picked}));
    search(app, f, false);
}

/// Find and replace: Find lists the matches (layer, page, matched text); Previous and Next step
/// through them, selecting and framing each; Replace changes the picked results, Replace all every
/// text match.
pub(super) fn find_dialog(app: &mut FigApp, ctx: &Context) {
    let Some(mut f) = app.ui.find.clone() else { return };
    let t = Tokens::get(ctx);
    let n = f.results.len();
    let mut open = true;
    let (mut find, mut replace_all, mut replace, mut step, mut go) = (false, false, false, 0i32, None);
    egui::Window::new(tr("Find and replace"))
        .id(egui::Id::unique("Find and replace"))
        .open(&mut open)
        .anchor(Align2::LEFT_TOP, vec2(260.0, 120.0))
        .resizable(false)
        .show(ctx, |ui| {
            ui.set_width(280.0);
            let r = ui.add(egui::TextEdit::singleline(&mut f.find).hint_text(tr("Find")).desired_width(260.0));
            crate::widgets::select_all_on_focus(ui, &r, &f.find);
            find = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let r = ui.add(egui::TextEdit::singleline(&mut f.replace).hint_text(tr("Replace with")).desired_width(260.0));
            crate::widgets::select_all_on_focus(ui, &r, &f.replace);
            ui.horizontal(|ui| {
                find |= ui.button(tr("Find")).clicked();
                replace_all = ui.button(tr("Replace all")).clicked();
            });
            if n == 0 {
                return;
            }
            ui.add_space(6.0);
            ui.label(RichText::new(trn("{n} matches", n, &[])).color(t.text_secondary));
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for (k, r) in f.results.iter().enumerate() {
                    ui.horizontal(|ui| {
                        // The box picks a text result for Replace (a name match has nothing to
                        // replace); the row steps to the result.
                        let name = crate::widgets::elide(ui, &r.name, 84.0);
                        ui.allocate_ui(vec2(110.0, crate::widgets::FIELD_H), |ui| {
                            if r.field != "text" {
                                crate::widgets::label(ui, &name, t.text_secondary);
                            } else if crate::widgets::checkbox(ui, f.picked.contains(&r.id), &name) {
                                toggle(&mut f.picked, r.id);
                            }
                        });
                        let full = format!("{} · {}", r.text, r.page_name);
                        let row = ui.selectable_label(f.current == Some(k), crate::widgets::elide(ui, &full, ui.available_width() - 12.0));
                        crate::a11y::list_item(&row, &full, f.current == Some(k));
                        if row.clicked() {
                            go = Some(k);
                        }
                    });
                }
            });
            ui.horizontal(|ui| {
                if ui.button(tr("Previous match")).clicked() {
                    step = -1;
                }
                if ui.button(tr("Next match")).clicked() {
                    step = 1;
                }
                replace = crate::widgets::button(ui, tr("Replace"), true, !f.picked_text().is_empty()).clicked();
            });
        });
    if find && !f.find.is_empty() {
        search(app, &mut f, true);
        app.toast(trn("{n} matches", f.results.len(), &[]));
    } else if replace_all && !f.find.is_empty() {
        if let Some(v) = app.run("edit.findReplace", json!({"find": f.find, "replace": f.replace, "layerNames": false})) {
            app.toast(trn("{n} matches", v["matches"].as_array().map_or(0, Vec::len), &[]));
        }
        search(app, &mut f, false);
    } else if replace {
        replace_picked(app, &mut f);
    } else if step != 0 && n > 0 {
        let k = f.current.map_or(if step > 0 { 0 } else { n - 1 }, |c| (c as i32 + step).rem_euclid(n as i32) as usize);
        step_to(app, &mut f, k);
    } else if let Some(k) = go {
        step_to(app, &mut f, k);
    }
    app.ui.find = open.then_some(f);
}
