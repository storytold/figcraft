use super::{Align2, Context, FigApp, NodeId, RichText, Tokens, Value, json, regular, tr, tr_noop, trn, vec2};
use crate::controls::EditorUi as _;

/// Find and replace's layer types: the `edit.findReplace` `type` and its label.
const FIND_TYPES: [(&str, &str); 10] = [
    ("", tr_noop("All types")),
    ("text", tr_noop("Text")),
    ("frame", tr_noop("Frame")),
    ("group", tr_noop("Group")),
    ("section", tr_noop("Section")),
    ("component", tr_noop("Component")),
    ("instance", tr_noop("Instance")),
    ("image", tr_noop("Image")),
    ("shape", tr_noop("Shape")),
    ("vector", tr_noop("Vector")),
];

/// One match of the last search, as `edit.findReplace` lists it.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindResult {
    pub id: NodeId,
    /// The page the layer is on.
    #[serde(default)]
    pub page: Option<NodeId>,
    pub name: String,
    pub page_name: String,
    /// `text` (the layer's text matched) or `name` (only its name did).
    pub field: String,
    /// The matched text with a little context.
    pub text: String,
    /// Where the match starts in `text` (a char index).
    #[serde(default)]
    pub at: usize,
}

impl FindResult {
    /// What a screen reader and the tooltip say for the row: the matched text, the layer, the page.
    pub fn describe(&self) -> String {
        format!("{} · {} · {}", self.text, self.name, self.page_name)
    }
}

/// `text` elided to `max_w`; when it doesn't fit, the context before the match goes first, so the
/// match stays in view.
fn shown_excerpt(ui: &egui::Ui, text: &str, at: usize, max_w: f32) -> String {
    let whole = crate::widgets::elide(ui, text, max_w);
    if whole == text || at <= 1 {
        return whole;
    }
    crate::widgets::elide(ui, &format!("…{}", text.chars().skip(at).collect::<String>()), max_w)
}

/// The Find and replace window's fields and its results list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FindUi {
    pub find: String,
    /// The query `results` are for: editing Find drops them, so Replace never acts on picks made
    /// for another query.
    pub searched: String,
    /// The file (its uid) and page `results` are from: layer ids are only unique within a file, so
    /// another tab or page drops them too.
    pub scope: Option<(u64, NodeId)>,
    pub replace: String,
    pub results: Vec<FindResult>,
    /// The results Replace changes.
    pub picked: Vec<NodeId>,
    /// The result stepped to last.
    pub current: Option<usize>,
    /// Search every page of the file, not only the one in front.
    pub all_pages: bool,
    /// Match text only: layer names neither match nor get renamed (the Layer names box unticked).
    pub text_only: bool,
    /// The layer type searched (an `edit.findReplace` `type`); empty for all types.
    pub kind: &'static str,
}

impl FindUi {
    /// The `edit.findReplace` search this window runs: its query, pages, layer type and whether
    /// names match. Find and Replace all both run it, so Replace all changes what Find lists.
    fn query(&self) -> Value {
        json!({"find": self.find, "layerNames": !self.text_only, "scope": if self.all_pages { "all" } else { "page" }, "type": self.kind})
    }

    fn forget(&mut self) {
        self.results.clear();
        self.picked.clear();
        self.current = None;
    }

    /// The picked results whose text matched: the ones Replace (text only, like Replace all) changes.
    pub fn picked_text(&self) -> Vec<NodeId> {
        if self.find != self.searched {
            return Vec::new();
        }
        self.results.iter().filter(|r| r.field == "text" && self.picked.contains(&r.id)).map(|r| r.id).collect()
    }

    /// Drop the results, picks and current result when Find no longer says what they were found
    /// for, or the file or page in front (`scope`) is not the one they were found in (any page of
    /// that file, for a search of every page).
    fn forget_stale(&mut self, scope: Option<(u64, NodeId)>) {
        let moved = match (scope, self.scope) {
            (Some((file, _)), Some((was, _))) if self.all_pages => file != was,
            (now, was) => now != was,
        };
        if self.find != self.searched || moved {
            self.forget();
        }
    }
}

/// The file and page in front: where a search looks and where its result ids mean something.
fn scope(app: &FigApp) -> Option<(u64, NodeId)> {
    app.session.ds().ok().map(|d| (d.uid, d.page))
}

/// Pick `id`, or unpick it when picked.
fn toggle(picked: &mut Vec<NodeId>, id: NodeId) {
    if let Some(at) = picked.iter().position(|i| *i == id) {
        picked.remove(at);
    } else {
        picked.push(id);
    }
}

/// Search again, keeping the picks that are still results.
pub(crate) fn search(app: &mut FigApp, f: &mut FindUi, select: bool) {
    let mut p = f.query();
    p["select"] = json!(select);
    let Some(v) = app.run("edit.findReplace", p) else { return };
    f.results = serde_json::from_value(v["results"].clone()).unwrap_or_default();
    f.searched = f.find.clone();
    f.scope = scope(app);
    f.picked.retain(|i| f.results.iter().any(|r| r.id == *i));
    f.current = None;
}

/// Select result `k` and frame it, going to its page first.
pub(crate) fn step_to(app: &mut FigApp, f: &mut FindUi, k: usize) {
    f.forget_stale(scope(app));
    let Some(r) = f.results.get(k) else { return };
    if let Some(page) = r.page.filter(|p| scope(app).is_some_and(|(_, shown)| shown != *p)) {
        app.run("page.select", json!({"id": page}));
    }
    app.run("select.set", json!({"ids": [r.id]}));
    app.run("view.zoomSelection", json!({}));
    f.current = Some(k);
}

/// Replace in the picked results only, in one undo step, then refresh the list.
pub(crate) fn replace_picked(app: &mut FigApp, f: &mut FindUi) {
    f.forget_stale(scope(app));
    let picked = f.picked_text();
    if picked.is_empty() {
        return;
    }
    // Picked results are text matches: their text changes, their names stay.
    let mut p = f.query();
    p["layerNames"] = json!(false);
    p["replace"] = json!(f.replace);
    p["picked"] = json!(picked);
    app.run("edit.findReplace", p);
    search(app, f, false);
}

/// Find and replace: Find lists the matches (layer, page, matched text); Previous and Next step
/// through them, selecting and framing each; Replace changes the picked results, Replace all every
/// match Find lists. All pages, Layer names and the layer type say what is searched.
pub(super) fn find_dialog(app: &mut FigApp, ctx: &Context) {
    let Some(mut f) = app.ui.find.clone() else { return };
    f.forget_stale(scope(app));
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
            // Another page scope, layer type or name setting is another search: its results go.
            ui.horizontal(|ui| {
                if crate::widgets::checkbox(ui, f.all_pages, tr("All pages")) {
                    f.all_pages = !f.all_pages;
                    f.forget();
                }
                if crate::widgets::checkbox(ui, !f.text_only, tr("Layer names")) {
                    f.text_only = !f.text_only;
                    f.forget();
                }
            });
            ui.horizontal(|ui| {
                let shown = tr(FIND_TYPES.iter().find(|(id, _)| *id == f.kind).map_or("All types", |(_, label)| label));
                let resp = crate::widgets::dropdown(ui, shown, 120.0, None);
                crate::a11y::combo(&resp, tr("Layer type"), shown, crate::a11y::menu_open(&resp));
                crate::right::menu_popup(&resp).show(|ui| {
                    for (id, label) in FIND_TYPES {
                        if crate::right::menu_check(ui, f.kind == id, tr(label), "") {
                            if f.kind != id {
                                f.kind = id;
                                f.forget();
                            }
                            ui.close();
                        }
                    }
                });
            });
            ui.horizontal(|ui| {
                find |= ui.action(tr("Find")).clicked();
                replace_all = ui.action(tr("Replace all")).clicked();
            });
            if n == 0 {
                return;
            }
            ui.add_space(6.0);
            ui.caption(RichText::new(trn("{n} matches", n, &[])).color(t.text_secondary));
            let row_h = crate::widgets::FIELD_H + ui.spacing().item_spacing.y + ui.spacing().interact_size.y;
            egui::ScrollArea::vertical().max_height(220.0).show_rows(ui, row_h, n, |ui, range| {
                for k in range {
                    let Some(r) = f.results.get(k) else { continue };
                    ui.push_id(k, |ui| {
                        ui.allocate_ui_with_layout(vec2(ui.available_width(), row_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.set_min_height(row_h);
                            // First line: the box that picks a text result for Replace (a name match has
                            // nothing to replace) with the layer name, and the page in its own space.
                            ui.horizontal(|ui| {
                                const PAGE_W: f32 = 90.0;
                                let name_w = ui.available_width() - PAGE_W;
                                let name = crate::widgets::elide(ui, &r.name, name_w - 30.0);
                                ui.allocate_ui(vec2(name_w, crate::widgets::FIELD_H), |ui| {
                                    if r.field != "text" {
                                        crate::widgets::label(ui, &name, t.text_secondary);
                                    } else if crate::widgets::checkbox(ui, f.picked.contains(&r.id), &name) {
                                        toggle(&mut f.picked, r.id);
                                    }
                                });
                                crate::widgets::label(ui, &crate::widgets::elide(ui, &r.page_name, PAGE_W), t.text_secondary);
                            });
                            // Second line: the matched text, which steps to the result.
                            let full = r.describe();
                            let shown = shown_excerpt(ui, &r.text, r.at, ui.available_width() - 12.0);
                            let row = ui.choice(f.current == Some(k), RichText::new(shown).font(regular(11.0))).on_hover_text(&full);
                            crate::a11y::list_item(&row, &full, f.current == Some(k));
                            if row.clicked() {
                                go = Some(k);
                            }
                        });
                    });
                }
            });
            ui.horizontal(|ui| {
                if crate::widgets::button(ui, tr("Previous match"), false, true).clicked() {
                    step = -1;
                }
                if crate::widgets::button(ui, tr("Next match"), false, true).clicked() {
                    step = 1;
                }
                replace = crate::widgets::button(ui, tr("Replace"), true, !f.picked_text().is_empty()).clicked();
            });
        });
    // Typed into Find this frame: the old results go before anything acts on them.
    f.forget_stale(scope(app));
    let n = f.results.len();
    if find && !f.find.is_empty() {
        search(app, &mut f, true);
        app.toast(trn("{n} matches", f.results.len(), &[]));
    } else if replace_all && !f.find.is_empty() {
        let mut p = f.query();
        p["replace"] = json!(f.replace);
        if let Some(v) = app.run("edit.findReplace", p) {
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
