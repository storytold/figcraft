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

/// Collapse line breaks and other non-space whitespace to single spaces so a single-line row label
/// never wraps onto a second line and disturbs fixed-height scrolling.
fn single_line(text: &str) -> std::borrow::Cow<'_, str> {
    if text.chars().any(|c| c.is_whitespace() && c != ' ') {
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
                out.push(' ');
            } else if c.is_whitespace() {
                out.push(' ');
            } else {
                out.push(c);
            }
        }
        std::borrow::Cow::Owned(out)
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

#[cfg(test)]
std::thread_local! {
    static FIND_ELIDE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn elide_row_text(ui: &egui::Ui, s: &str, max_w: f32) -> String {
    #[cfg(test)]
    FIND_ELIDE_COUNT.with(|c| c.set(c.get() + 1));
    crate::widgets::elide(ui, s, max_w)
}

/// `text` elided to `max_w`; when it doesn't fit, the context before the match goes first, so the
/// match stays in view.
fn shown_excerpt(ui: &egui::Ui, text: &str, at: usize, max_w: f32) -> String {
    let clean = single_line(text);
    let whole = elide_row_text(ui, &clean, max_w);
    if whole == clean || at <= 1 {
        return whole;
    }
    elide_row_text(ui, &format!("…{}", clean.chars().skip(at).collect::<String>()), max_w)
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
            let count = ui.caption(RichText::new(trn("{n} matches", n, &[])).color(t.text_secondary));
            let accessible = ui.ctx().has_accesskit_node(count.id);
            let row_h = crate::widgets::FIELD_H + ui.spacing().item_spacing.y + ui.spacing().interact_size.y;
            let spacing_y = ui.spacing().item_spacing.y;
            let stride = row_h + spacing_y;
            let total_h = (stride * n as f32 - spacing_y).max(0.0);
            egui::ScrollArea::vertical().id_salt("find_results").max_height(220.0).show_viewport(ui, |ui, viewport| {
                ui.set_height(total_h);
                let content_rect = ui.max_rect();
                let list_id = ui.scope_id();
                let vis_start = ((viewport.min.y / stride).floor().max(0.0) as usize).min(n);
                let vis_end = ((viewport.max.y / stride).ceil().max(0.0) as usize + 1).min(n);
                let mut picked_set = (f.picked.len() > 8).then(|| f.picked.iter().copied().collect::<std::collections::HashSet<_>>());
                let mut focus = crate::controls::VirtualFocusPass::begin(ui, list_id.with("find_results_focus"));
                for (k, r) in f.results.iter().enumerate() {
                    let y = content_rect.top() + k as f32 * stride;
                    let row_rect = egui::Rect::from_x_y_ranges(content_rect.x_range(), y..=(y + row_h));
                    let in_view = (vis_start..vis_end).contains(&k);
                    let focused = focus.focused_row();
                    let live = accessible
                        || in_view
                        || k == 0
                        || k + 1 == n
                        || focused.is_some_and(|cur| cur < n && k >= cur.saturating_sub(1) && k <= cur + 1);
                    if !live {
                        continue;
                    }
                    let row_scope = list_id.with(("find-row", k));
                    let check_id = row_scope.with("check");
                    let action_id = row_scope.with("result");
                    let is_picked = picked_set.as_ref().map_or_else(|| f.picked.contains(&r.id), |s| s.contains(&r.id));
                    let start_candidate = focus.begin_row(ui);
                    if !in_view && !focus.needs_exact_row(k) {
                        // Keep offscreen matches live with identical IDs, states and actions
                        // without measuring or shortening text outside the viewport.
                        const PAGE_W: f32 = 90.0;
                        let name_w = (row_rect.width() - PAGE_W).max(0.0);
                        let top_rect = egui::Rect::from_min_size(row_rect.min, vec2(row_rect.width(), crate::widgets::FIELD_H));
                        let name_rect = egui::Rect::from_min_size(top_rect.min, vec2(name_w.min(200.0), crate::widgets::FIELD_H));
                        let page_rect =
                            egui::Rect::from_min_size(egui::pos2(top_rect.min.x + name_w, top_rect.min.y), vec2(PAGE_W, crate::widgets::FIELD_H));
                        let bottom_rect =
                            egui::Rect::from_min_max(egui::pos2(row_rect.min.x, (top_rect.max.y + spacing_y).min(row_rect.max.y)), row_rect.max);
                        let clean_name = single_line(&r.name);
                        if r.field != "text" {
                            let resp = ui.interact(name_rect, row_scope.with("name"), egui::Sense::hover());
                            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), clean_name.as_ref()));
                        } else {
                            let resp = ui.interact(name_rect, check_id, egui::Sense::click());
                            crate::a11y::checkbox_tri(&resp, &clean_name, Some(is_picked));
                            if resp.clicked() {
                                toggle(&mut f.picked, r.id);
                                if let Some(s) = &mut picked_set
                                    && !s.remove(&r.id)
                                {
                                    s.insert(r.id);
                                }
                            }
                        }
                        let clean_page = single_line(&r.page_name);
                        let page_resp = ui.interact(page_rect, row_scope.with("page"), egui::Sense::hover());
                        page_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), clean_page.as_ref()));
                        let full = r.describe();
                        let row = ui.interact(bottom_rect, action_id, egui::Sense::click());
                        crate::a11y::list_item(&row, &full, f.current == Some(k));
                        if row.clicked() {
                            go = Some(k);
                        }
                        focus.end_placeholder_row(ui, k, start_candidate, row_rect);
                        continue;
                    }
                    ui.scope_builder(
                        egui::UiBuilder::new().scope_id(row_scope).max_rect(row_rect).layout(egui::Layout::top_down(egui::Align::Min)),
                        |ui| {
                            ui.set_min_height(row_h);
                            // First line: the box that picks a text result for Replace (a name match has
                            // nothing to replace) with the layer name, and the page in its own space.
                            ui.horizontal(|ui| {
                                const PAGE_W: f32 = 90.0;
                                let name_w = ui.available_width() - PAGE_W;
                                let clean_name = single_line(&r.name);
                                let name = elide_row_text(ui, &clean_name, name_w - 30.0);
                                ui.allocate_ui(vec2(name_w, crate::widgets::FIELD_H), |ui| {
                                    if r.field != "text" {
                                        crate::widgets::label_with_id(ui, row_scope.with("name"), &name, t.text_secondary);
                                    } else if crate::widgets::checkbox_with_id(ui, check_id, is_picked, &name) {
                                        toggle(&mut f.picked, r.id);
                                        if let Some(s) = &mut picked_set
                                            && !s.remove(&r.id)
                                        {
                                            s.insert(r.id);
                                        }
                                    }
                                });
                                let clean_page = single_line(&r.page_name);
                                crate::widgets::label_with_id(ui, row_scope.with("page"), &elide_row_text(ui, &clean_page, PAGE_W), t.text_secondary);
                            });
                            // Second line: the matched text, which steps to the result.
                            let full = r.describe();
                            let max_w = (ui.available_width() - 2.0 * ui.spacing().button_padding.x).max(0.0);
                            let shown = shown_excerpt(ui, &r.text, r.at, max_w);
                            let row = ui
                                .add(
                                    crate::controls::Action::choice(f.current == Some(k), RichText::new(shown).font(regular(11.0)))
                                        .id(action_id)
                                        .truncate(),
                                )
                                .on_hover_text(&full);
                            crate::a11y::list_item(&row, &full, f.current == Some(k));
                            if row.clicked() {
                                go = Some(k);
                            }
                        },
                    );
                    focus.end_row(ui, k, start_candidate, row_rect);
                }
                focus.finish(ui);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_results_tab_traverse_expose_offscreen_accesskit_and_flatten_line_breaks() {
        use egui::accesskit::{Action as AkAction, ActionRequest, Role as AkRole, TreeId};

        let (mut h, _) = crate::live_tests::Harness::new();
        h.ctx.enable_accesskit();
        let doc_scope = scope(&h.app);
        let mut results = Vec::new();
        for i in 0..24u64 {
            let (name, page_name, field) = match i {
                0 => ("Header\r\nSubtitle".to_string(), "Page 1\nSecond line".to_string(), "name".to_string()),
                1 => ("Body text".to_string(), "Page 2\nWrapped".to_string(), "text".to_string()),
                _ => (format!("Layer {i}"), format!("Page {i}"), if i % 2 == 0 { "name".to_string() } else { "text".to_string() }),
            };
            results.push(FindResult { id: NodeId(100 + i), page: None, name, page_name, field, text: format!("Match excerpt {i}"), at: 0 });
        }
        let picked = &results[17];
        h.app.ui.find = Some(FindUi {
            find: "Match".into(),
            searched: "Match".into(),
            scope: doc_scope,
            results: results.clone(),
            picked: vec![picked.id],
            current: Some(17),
            ..FindUi::default()
        });

        h.frames(4);
        let out = h.frame_output(vec![]);
        let shapes = crate::live_tests::flat(&out.shapes);
        let tree = out.platform_output.accesskit_update.expect("AccessKit tree");

        // 1. Line breaks in layer and page names must flatten onto a single line without shifting rows below.
        for s in &shapes {
            if let egui::Shape::Text(t) = s {
                let text = t.galley.text();
                if text.starts_with("Header") || text.starts_with("Page 1") || text.starts_with("Page 2") {
                    assert_eq!(t.galley.rows.len(), 1, "row label {text:?} must stay single-line");
                    assert!(!text.contains('\n') && !text.contains('\r'), "row label {text:?} must not contain line breaks");
                }
            }
        }
        let row_y = |i: usize| {
            crate::live_tests::texts(&shapes)
                .into_iter()
                .find(|(t, _, _)| t == &format!("Match excerpt {i}"))
                .map(|(_, pos, _)| pos.y)
                .unwrap_or_else(|| panic!("expected visible match row {i}"))
        };
        let d01 = row_y(1) - row_y(0);
        let d12 = row_y(2) - row_y(1);
        let d23 = row_y(3) - row_y(2);
        assert!((d01 - d23).abs() < 0.5 && (d12 - d23).abs() < 0.5, "newline names must not change row pitch: {d01}, {d12}, {d23}");

        // 2. Offscreen results (well past the 220 pt viewport) must remain discoverable in AccessKit.
        for idx in [0usize, 12, 17, 18, 23] {
            let desc = results[idx].describe();
            let (_, option) =
                tree.nodes.iter().find(|(_, n)| n.role() == AkRole::ListBoxOption && n.label() == Some(desc.as_str())).expect("result option");
            assert_eq!(option.is_selected(), Some(idx == 17));
        }
        assert!(!crate::live_tests::has_text(&shapes, &picked.text));
        let (box_id, checkbox) =
            tree.nodes.iter().find(|(_, n)| n.role() == AkRole::CheckBox && n.label() == Some(picked.name.as_str())).expect("offscreen checkbox");
        assert_eq!(checkbox.toggled(), Some(egui::accesskit::Toggled::True));
        h.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
            action: AkAction::Click,
            target_tree: TreeId::ROOT,
            target_node: *box_id,
            data: None,
        })]);
        assert!(!h.app.ui.find.as_ref().unwrap().picked.contains(&picked.id), "AccessKit must unpick the offscreen result");

        // Activating an offscreen ListBoxOption via AccessKit steps to that result.
        let target_desc = results[18].describe();
        let (target_opt_id, _) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.role() == AkRole::ListBoxOption && n.label() == Some(target_desc.as_str()))
            .expect("offscreen target option");
        h.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
            action: AkAction::Click,
            target_tree: TreeId::ROOT,
            target_node: *target_opt_id,
            data: None,
        })]);
        assert_eq!(h.app.ui.find.as_ref().unwrap().current, Some(18), "AccessKit must activate the offscreen result option");

        // 3. Tab from the first result all the way to the last result's button.
        let first_desc = results[0].describe();
        let last_desc = results.last().unwrap().describe();
        let (first_id, _) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.role() == AkRole::ListBoxOption && n.label() == Some(first_desc.as_str()))
            .expect("first Find result button");
        h.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
            action: AkAction::Focus,
            target_tree: TreeId::ROOT,
            target_node: *first_id,
            data: None,
        })]);
        h.skip(0.2);
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        assert_eq!(tree.focus, *first_id);

        let tab = |shift: bool| {
            let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
            vec![
                egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers },
                egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: false, repeat: false, modifiers },
            ]
        };
        let mut visited_items = vec![first_desc.clone()];
        let mut visited_checkboxes = 0usize;
        for step in 0..80 {
            h.frame(tab(false));
            h.skip(0.1);
            let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
            let (_, node) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).expect("focused node");
            match node.role() {
                AkRole::CheckBox => visited_checkboxes += 1,
                AkRole::ListBoxOption => {
                    let label = node.label().unwrap_or_default().to_owned();
                    visited_items.push(label.clone());
                    if label == last_desc {
                        break;
                    }
                }
                other => panic!("Tab left Find results at step {step} after {} items: {other:?} {:?}", visited_items.len(), node.label()),
            }
        }
        assert_eq!(visited_items.len(), results.len(), "Tab must reach every Find result from first to last");
        assert_eq!(visited_items.last().map(String::as_str), Some(last_desc.as_str()));
        assert_eq!(visited_checkboxes, results.iter().filter(|r| r.field == "text").count(), "Tab must visit every text-result checkbox");

        // Shift+Tab all the way back to the first result.
        let mut back_items = vec![last_desc.clone()];
        for step in 0..80 {
            h.frame(tab(true));
            h.skip(0.1);
            let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
            let (_, node) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).expect("focused node");
            match node.role() {
                AkRole::CheckBox => {}
                AkRole::ListBoxOption => {
                    let label = node.label().unwrap_or_default().to_owned();
                    back_items.push(label.clone());
                    if label == first_desc {
                        break;
                    }
                }
                other => panic!("Shift+Tab left Find results at step {step} after {} items: {other:?} {:?}", back_items.len(), node.label()),
            }
        }
        back_items.reverse();
        assert_eq!(back_items, visited_items, "Shift+Tab must revisit every Find result back to the first");
    }

    #[test]
    fn find_results_virtualized_without_accesskit_tabs_every_row() {
        let (mut h, _) = crate::live_tests::Harness::new();
        let doc_scope = scope(&h.app);
        let results: Vec<FindResult> = (0..24u64)
            .map(|i| FindResult {
                id: NodeId(200 + i),
                page: None,
                name: format!("Layer {i}"),
                page_name: format!("Page {i}"),
                field: "name".into(),
                text: format!("Virtual match {i}"),
                at: 0,
            })
            .collect();
        h.app.ui.find =
            Some(FindUi { find: "Virtual".into(), searched: "Virtual".into(), scope: doc_scope, results: results.clone(), ..FindUi::default() });
        h.frames(4);

        // Confirm offscreen rows are genuinely virtualized (not painted) while AccessKit is off.
        let shapes = crate::live_tests::flat(&h.frame_output(vec![]).shapes);
        assert!(!crate::live_tests::has_text(&shapes, "Virtual match 18"));

        // Focus the first result row directly (smallest candidate at its label, not the background canvas),
        // then Tab through every row and Shift+Tab back.
        let first_pos = crate::live_tests::text_center(&shapes, "Virtual match 0");
        let candidates: Vec<egui::Id> = h.ctx.memory(|m| m.focus_candidates().iter().map(|c| c.id).collect());
        let first_id = candidates
            .into_iter()
            .filter_map(|id| h.ctx.read_response(id).filter(|r| r.rect.contains(first_pos)).map(|r| (id, r.rect.area())))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
            .expect("first Find row focus candidate");
        h.ctx.memory_mut(|m| m.request_focus(first_id));
        h.frames(1);
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(first_id));

        let tab = |shift: bool| {
            let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
            vec![
                egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers },
                egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: false, repeat: false, modifiers },
            ]
        };
        let mut forward = vec![first_id];
        for _ in 1..results.len() {
            h.frame(tab(false));
            h.skip(0.1);
            h.frames(1);
            let focused = h.ctx.memory(|m| m.focused()).expect("focused Find row");
            assert!(!forward.contains(&focused), "Tab must advance through distinct Find rows");
            forward.push(focused);
        }
        assert_eq!(forward.len(), results.len());
        // Last row is now scrolled into view and painted.
        h.skip(0.5);
        let shapes = crate::live_tests::flat(&h.frame_output(vec![]).shapes);
        assert!(
            crate::live_tests::has_text(&shapes, "Virtual match 23"),
            "last Find row must scroll into view; visible texts: {:?}",
            crate::live_tests::texts(&shapes).into_iter().map(|(t, _, _)| t).collect::<Vec<_>>()
        );

        let mut backward = vec![*forward.last().unwrap()];
        for _ in 1..results.len() {
            h.frame(tab(true));
            h.skip(0.1);
            h.frames(1);
            backward.push(h.ctx.memory(|m| m.focused()).expect("Shift+Tab focused Find row"));
        }
        backward.reverse();
        assert_eq!(backward, forward, "Shift+Tab must revisit every virtualized Find row in reverse");
    }

    #[test]
    fn long_find_result_is_shortened_once_with_a_single_tooltip() {
        for (at, prefix) in [(0usize, "A very long matched"), (35usize, "…")] {
            let (mut h, _) = crate::live_tests::Harness::new();
            let doc_scope = scope(&h.app);
            let long_text = "A very long matched paragraph inside Find and replace that overflows the dialog row width by plenty of characters and ends with a distinct tail";
            let result = FindResult {
                id: NodeId(300),
                page: None,
                name: "Headline".into(),
                page_name: "Page 1".into(),
                field: "text".into(),
                text: long_text.into(),
                at,
            };
            let full = result.describe();
            h.app.ui.find =
                Some(FindUi { find: "long".into(), searched: "long".into(), scope: doc_scope, results: vec![result], ..FindUi::default() });
            h.frames(4);

            let idle_shapes = crate::live_tests::flat(&h.frame_output(vec![]).shapes);
            let row_shape = idle_shapes
                .iter()
                .find_map(|s| match s {
                    egui::Shape::Text(t) if t.galley.text().starts_with(prefix) && t.galley.text().ends_with('…') => Some(t),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("painted Find result excerpt for at={at}"));
            let shown = row_shape.galley.text().to_owned();
            assert!(!shown.ends_with("……"), "at={at}: excerpt must only be shortened once: {shown:?}");
            assert!(!row_shape.galley.elided, "at={at}: Action must not truncate the already-shortened Find excerpt a second time: {shown:?}");

            let row_center = row_shape.pos + row_shape.galley.size() * 0.5;
            h.frame(vec![egui::Event::PointerMoved(row_center)]);
            h.skip(1.5);
            h.frames(2);
            let hovered_shapes = crate::live_tests::flat(&h.frame_output(vec![]).shapes);
            let shown_count = hovered_shapes.iter().filter(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == shown)).count();
            let full_count = hovered_shapes.iter().filter(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == full)).count();
            assert_eq!(full_count, 1, "at={at}: hovering the long Find result must show the full-text tooltip once");
            assert_eq!(shown_count, 1, "at={at}: hovering must not show a second tooltip with the shortened text");
        }
    }

    #[test]
    fn accessible_find_results_skip_offscreen_shortening_and_keep_stable_ids() {
        use egui::accesskit::{Action as AkAction, ActionRequest, Role as AkRole, TreeId};

        let make_results = |count: u64| -> Vec<FindResult> {
            (0..count)
                .map(|i| FindResult {
                    id: NodeId(500 + i),
                    page: None,
                    name: format!("Very long layer name number {i} that needs shortening when painted"),
                    page_name: format!("Design page number {i} with a long title"),
                    field: "text".into(),
                    text: format!("Matched body text number {i} with plenty of trailing words so elision would do real work"),
                    at: 12,
                })
                .collect()
        };
        let measure_elide_calls = |count: u64| -> (usize, crate::live_tests::Harness, Vec<FindResult>) {
            let (mut h, _) = crate::live_tests::Harness::new();
            h.ctx.enable_accesskit();
            let doc_scope = scope(&h.app);
            let results = make_results(count);
            h.app.ui.find =
                Some(FindUi { find: "Matched".into(), searched: "Matched".into(), scope: doc_scope, results: results.clone(), ..FindUi::default() });
            h.frames(4);
            FIND_ELIDE_COUNT.with(|c| c.set(0));
            let _ = h.frame_output(vec![]);
            let calls = FIND_ELIDE_COUNT.with(|c| c.get());
            (calls, h, results)
        };

        let (small_calls, _, _) = measure_elide_calls(40);
        let (large_calls, mut h, results) = measure_elide_calls(400);
        assert!(small_calls > 0, "visible rows must still shorten their text");
        assert_eq!(
            large_calls, small_calls,
            "offscreen Find rows must not repeat text shortening as total results grow: 40 rows={small_calls}, 400 rows={large_calls}"
        );

        // Offscreen controls keep their exact NodeId when focused and scrolled into view, and stay activatable.
        let target = &results[320];
        let target_desc = target.describe();
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let (opt_id, _) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.role() == AkRole::ListBoxOption && n.label() == Some(target_desc.as_str()))
            .expect("offscreen option 320");
        let (check_id, _) =
            tree.nodes.iter().find(|(_, n)| n.role() == AkRole::CheckBox && n.label() == Some(target.name.as_str())).expect("offscreen checkbox 320");

        h.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
            action: AkAction::Click,
            target_tree: TreeId::ROOT,
            target_node: *check_id,
            data: None,
        })]);
        assert!(h.app.ui.find.as_ref().unwrap().picked.contains(&target.id), "offscreen checkbox must remain activatable");

        h.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
            action: AkAction::Focus,
            target_tree: TreeId::ROOT,
            target_node: *opt_id,
            data: None,
        })]);
        for _ in 0..20 {
            h.skip(0.1);
            h.frames(1);
        }
        let revealed = h.frame_output(vec![]).platform_output.accesskit_update.expect("revealed tree");
        assert_eq!(revealed.focus, *opt_id, "focusing an offscreen Find row must keep the same AccessKit NodeId after scrolling into view");
    }

    #[test]
    fn find_result_labels_preserve_node_ids_and_scroll_into_view() {
        use egui::accesskit::{Action as AkAction, ActionRequest, NodeId as AkNodeId, Role as AkRole, TreeId};

        let (mut h, _) = crate::live_tests::Harness::new();
        h.ctx.enable_accesskit();
        let doc_scope = scope(&h.app);
        let results: Vec<FindResult> = (0..40u64)
            .map(|i| FindResult {
                id: NodeId(700 + i),
                page: None,
                name: format!("Layer {i}"),
                page_name: format!("Page {i}"),
                field: if i % 2 == 0 { "name".into() } else { "text".into() },
                text: format!("Excerpt {i}"),
                at: 0,
            })
            .collect();
        h.app.ui.find =
            Some(FindUi { find: "Excerpt".into(), searched: "Excerpt".into(), scope: doc_scope, results: results.clone(), ..FindUi::default() });
        h.frames(4);

        let label_id = |tree: &egui::accesskit::TreeUpdate, text: &str| -> AkNodeId {
            tree.nodes
                .iter()
                .find_map(|(id, n)| (n.role() == AkRole::Label && (n.value() == Some(text) || n.label() == Some(text))).then_some(*id))
                .unwrap_or_else(|| panic!("missing Find label {text:?}"))
        };
        let scroll = |id: AkNodeId| {
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: AkAction::ScrollIntoView,
                target_tree: TreeId::ROOT,
                target_node: id,
                data: None,
            })]
        };

        let initial_out = h.frame_output(vec![]);
        let initial_shapes = crate::live_tests::flat(&initial_out.shapes);
        assert!(!crate::live_tests::has_text(&initial_shapes, "Layer 30"), "row 30 must start offscreen");
        let initial_tree = initial_out.platform_output.accesskit_update.expect("initial Find tree");
        let row0_name_id = label_id(&initial_tree, "Layer 0");
        let row30_name_id = label_id(&initial_tree, "Layer 30");
        let row30_page_id = label_id(&initial_tree, "Page 30");

        // ScrollIntoView on row 30's offscreen layer-name label reveals row 30 with identical NodeIds.
        h.frame(scroll(row30_name_id));
        h.frames(2);
        let revealed_out = h.frame_output(vec![]);
        let revealed_shapes = crate::live_tests::flat(&revealed_out.shapes);
        assert!(crate::live_tests::has_text(&revealed_shapes, "Layer 30"), "ScrollIntoView must reveal row 30");
        assert!(crate::live_tests::has_text(&revealed_shapes, "Page 30"), "ScrollIntoView must reveal row 30's page label");
        let revealed_tree = revealed_out.platform_output.accesskit_update.expect("revealed Find tree");
        assert_eq!(label_id(&revealed_tree, "Layer 30"), row30_name_id, "onscreen Find layer label must keep its offscreen NodeId");
        assert_eq!(label_id(&revealed_tree, "Page 30"), row30_page_id, "onscreen Find page label must keep its offscreen NodeId");

        // Scroll back to row 0 so row 30 returns offscreen, and verify its label NodeIds still match.
        h.frame(scroll(row0_name_id));
        h.frames(2);
        let back_out = h.frame_output(vec![]);
        let back_shapes = crate::live_tests::flat(&back_out.shapes);
        assert!(crate::live_tests::has_text(&back_shapes, "Layer 0"), "ScrollIntoView must reveal row 0 again");
        assert!(!crate::live_tests::has_text(&back_shapes, "Layer 30"), "row 30 must return offscreen");
        let back_tree = back_out.platform_output.accesskit_update.expect("back-to-top Find tree");
        assert_eq!(label_id(&back_tree, "Layer 30"), row30_name_id, "offscreen Find layer label must keep its NodeId");
        assert_eq!(label_id(&back_tree, "Page 30"), row30_page_id, "offscreen Find page label must keep its NodeId");
    }
}
