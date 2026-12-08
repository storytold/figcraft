//! Comparing two versions of the file (`version.compare`): two saved versions, or a saved version
//! and the current file, with Dev Mode's compare pieces. The frame of the chosen (or first) changed
//! layer is shown in both versions, side by side or one over the other with a slider, its changed
//! layers outlined, next to the list of every changed layer and its property changes. The two
//! versions are picked at the bottom. Nothing is edited. Opened from a version's menu in the
//! version history panel.

use std::sync::Arc;

use egui::{Align2, CornerRadius, Id, Rect, Sense, Ui, pos2, vec2};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::devcompare::{self, ChangeKind, Comparison};

use crate::FigApp;
use crate::branch_ui::frame_of;
use crate::dev_compare::{self, BAR_H, LIST_W, Mode, Shot};
use crate::i18n::{tr, tr_noop, trf, trn};
use crate::icons::Icon;
use crate::theme::{Tokens, semibold};
use crate::widgets;

/// The open compare window. A side is a saved version's id, or `None` for the current file.
pub struct CompareView {
    pub from: Option<String>,
    pub to: Option<String>,
    pub mode: Mode,
    /// Where the overlay slider is (0 = all `to`, 1 = all `from`).
    pub split: f32,
    /// The layer whose frame the images show.
    selected: Option<NodeId>,
    hovered: Option<NodeId>,
    cache: Option<Cached>,
}

impl CompareView {
    pub fn new(from: Option<String>, to: Option<String>) -> Self {
        Self { from, to, mode: Mode::default(), split: 0.5, selected: None, hovered: None, cache: None }
    }

    /// The view `version.compare {show}` (or `ui.set`) asks for: `data` holds the `from` and `to`
    /// version ids (null: the current file).
    pub fn requested(data: &serde_json::Value) -> Self {
        let side = |k: &str| data.get(k).and_then(serde_json::Value::as_str).filter(|s| *s != "current").map(str::to_string);
        Self::new(side("from"), side("to"))
    }
}

/// What the window shows, built for one pair of versions (and one state of the current file).
struct Cached {
    from: Option<String>,
    to: Option<String>,
    /// The two documents compared; `None` when a version can't be read.
    docs: Option<[Arc<Document>; 2]>,
    cmp: Option<Comparison>,
    /// The frame the shots show, and its renderings in the `from` and `to` documents.
    shots: Option<(NodeId, Option<Shot>, Option<Shot>)>,
}

/// A saved version as the pickers list it: (id, name, when).
type VersionRow = (String, String, u64);

enum Action {
    Show(NodeId),
    From(Option<String>),
    To(Option<String>),
    Close,
}

/// Escape closes the window (before the canvas's shortcuts see it).
pub fn keys(app: &mut FigApp, ctx: &egui::Context) {
    if app.ui.version_compare.is_some() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        app.ui.version_compare = None;
    }
}

/// What the images show for changed layer `id`: the whole page when it is a page, else the
/// top-level layer it is in (in the newer document `b`, or else the older `a`).
fn subject(a: &Document, b: &Document, id: NodeId) -> Option<NodeId> {
    if [a, b].iter().any(|d| d.node(id).is_some_and(figcraft_doc::Node::is_page)) {
        return Some(id);
    }
    frame_of(b, id).or_else(|| frame_of(a, id))
}

/// Layer `id` is in `subject` (and isn't it).
fn inside(doc: &Document, id: NodeId, subject: NodeId) -> bool {
    let mut cur = id;
    for _ in 0..10_000 {
        match doc.node(cur).and_then(|n| n.parent) {
            Some(p) if p == subject => return true,
            Some(p) => cur = p,
            None => return false,
        }
    }
    false
}

/// `doc`'s rendering of `subject` (a top-level layer or a page), the layers of `cmp` in it
/// outlined: in the older document what was removed, in the newer one what was added or changed.
/// `None` when `doc` doesn't have it, or it draws nothing.
fn shot(ctx: &egui::Context, doc: &Document, subject: NodeId, cmp: &Comparison, old: bool) -> Option<Shot> {
    doc.node(subject)?;
    let marks = cmp.changes.iter().filter(|c| c.depth > 0 && (c.change == ChangeKind::Removed) == old && inside(doc, c.id, subject));
    Shot::new(ctx, doc, subject, marks.map(|c| (c.id, c.change)))
}

/// The compare window, while open.
pub fn show(app: &mut FigApp, ctx: &egui::Context) {
    let Some(mut view) = app.ui.version_compare.take() else { return };
    let Ok(ds) = app.session.ds() else { return };
    // Newest first. A version deleted meanwhile closes the window.
    let versions: Vec<VersionRow> = ds.versions.iter().rev().map(|v| (v.id.clone(), v.name.clone(), v.time)).collect();
    let known = |side: &Option<String>| side.as_ref().is_none_or(|id| versions.iter().any(|(v, ..)| v == id));
    if !known(&view.from) || !known(&view.to) {
        return;
    }
    let current = ds.document_itself().clone();
    let stale = |c: &Cached| {
        c.from != view.from
            || c.to != view.to
            || ((view.from.is_none() || view.to.is_none()) && !c.docs.as_ref().is_some_and(|d| d.iter().any(|x| Arc::ptr_eq(x, &current))))
    };
    if view.cache.as_ref().is_none_or(stale) {
        let read = |side: &Option<String>| match side {
            Some(id) => ds.versions.iter().find(|v| v.id == *id).and_then(|v| v.document().ok()),
            None => Some(current.clone()),
        };
        let docs = read(&view.from).zip(read(&view.to)).map(|(a, b)| [a, b]);
        let cmp = docs.as_ref().map(|[a, b]| devcompare::compare_docs(a, b));
        if view.cache.as_ref().is_some_and(|c| c.from != view.from || c.to != view.to) {
            view.selected = None;
        }
        view.cache = Some(Cached { from: view.from.clone(), to: view.to.clone(), docs, cmp, shots: None });
    }
    let Some(cache) = view.cache.as_mut() else { return };
    // What to show: the chosen layer's frame (or page), else the first changed layer's, else the
    // first added or removed page.
    if let (Some([a, b]), Some(cmp)) = (&cache.docs, &cache.cmp) {
        let target = view.selected.or_else(|| cmp.changes.iter().find(|c| c.depth > 0).or(cmp.changes.first()).map(|c| c.id));
        let shown = target.and_then(|id| subject(a, b, id));
        if cache.shots.as_ref().map(|s| s.0) != shown {
            cache.shots = shown.map(|f| (f, shot(ctx, a, f, cmp, true), shot(ctx, b, f, cmp, false)));
        }
    }
    let name_of = |side: &Option<String>| match side {
        Some(id) => versions.iter().find(|(v, ..)| v == id).map(|(_, n, _)| n.clone()).unwrap_or_default(),
        None => tr("Current version").to_string(),
    };
    let (from_name, to_name) = (name_of(&view.from), name_of(&view.to));
    let file = current.name.clone();
    let t = Tokens::get(ctx);
    let screen = ctx.content_rect();
    let size = vec2(1120.0_f32.min(screen.width() - 64.0).max(560.0), 700.0_f32.min(screen.height() - 96.0).max(320.0));
    let mut open = true;
    let mut action = None;
    egui::Window::new("Compare versions")
        .id(Id::unique("version_compare_window"))
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .fixed_size(size)
        .pivot(Align2::CENTER_CENTER)
        .default_pos(screen.center())
        .frame(egui::Frame::window(&ctx.global_style()).fill(t.panel).inner_margin(egui::Margin::same(0)))
        .show(ctx, |ui| {
            ui.set_min_size(size);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let Some(cache) = view.cache.as_ref() else { return };
            dev_compare::header(ui, &t, tr("Compare versions"), &file, &mut view.mode, &mut open);
            let body_h = size.y - BAR_H * 2.0 - 2.0;
            ui.horizontal_top(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(size.x - LIST_W - 1.0, body_h), Sense::hover());
                match cache.shots.as_ref() {
                    _ if cache.cmp.is_none() => dev_compare::message(ui, &t, r, tr("This version can't be read.")),
                    // A layer or page only one version has shows beside (or under) an empty side.
                    Some((_, a, b)) if a.is_some() || b.is_some() => {
                        let shots = [(a.as_ref(), from_name.as_str()), (b.as_ref(), to_name.as_str())];
                        dev_compare::images_or_missing(ui, &t, r, shots, view.mode, &mut view.split, view.hovered);
                    }
                    // Nothing changed, or nothing that draws.
                    _ => dev_compare::message(ui, &t, r, tr("No layer changes to show.")),
                }
                let (line, _) = ui.allocate_exact_size(vec2(1.0, body_h), Sense::hover());
                ui.painter().rect_filled(line, CornerRadius::ZERO, t.border);
                ui.allocate_ui_with_layout(vec2(LIST_W, body_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                    if let Some(cmp) = &cache.cmp
                        && let Some(a) = list(ui, &t, cmp, view.selected, &mut view.hovered)
                    {
                        action = Some(a);
                    }
                });
            });
            if let Some(a) = footer(ui, &t, &versions, view.from.as_deref(), view.to.as_deref()) {
                action = Some(a);
            }
        });
    match action {
        Some(Action::Show(id)) => view.selected = Some(id),
        Some(Action::From(v)) => view.from = v,
        Some(Action::To(v)) => view.to = v,
        Some(Action::Close) => open = false,
        None => {}
    }
    if open {
        app.ui.version_compare = Some(view);
    }
}

/// How many layers changed, and how.
fn summary(cmp: &Comparison) -> String {
    if cmp.changes.is_empty() {
        return tr("No changes").to_string();
    }
    let parts: Vec<String> = [(cmp.modified, tr_noop("{n} changed")), (cmp.added, tr_noop("{n} added")), (cmp.removed, tr_noop("{n} removed"))]
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, key)| trn(key, *n, &[]))
        .collect();
    trn("{n} layers · {parts}", cmp.changes.len(), &[("parts", &parts.join(", "))])
}

/// The changed layers with their property changes; a click on a layer shows its frame.
fn list(ui: &mut Ui, t: &Tokens, cmp: &Comparison, shown: Option<NodeId>, hovered: &mut Option<NodeId>) -> Option<Action> {
    let mut out = None;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    ui.painter().text(pos2(r.min.x + 16.0, r.center().y), Align2::LEFT_CENTER, summary(cmp), semibold(11.0), t.text);
    let mut now_hovered = None;
    egui::ScrollArea::vertical().id_salt("version_compare_list").auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        for c in &cmp.changes {
            // Pages are at depth 0; their layers start one step in.
            let depth = c.depth.saturating_sub(1);
            let resp = dev_compare::change_row(ui, t, c.change, &c.name, depth, c.layers, shown == Some(c.id), tr("Show this layer"));
            if resp.hovered() {
                now_hovered = Some(c.id);
            }
            if resp.clicked() {
                out = Some(Action::Show(c.id));
            }
            dev_compare::property_lines(ui, t, depth, c.properties.iter().map(|pc| pc.text.as_str()));
        }
        if cmp.truncated {
            widgets::note(ui, &trf("Only the first {n} changed layers are listed.", &[("n", &devcompare::MAX_CHANGES)]), t.text_secondary);
        }
    });
    *hovered = now_hovered;
    out
}

/// A picker for one side: the current file or a saved version.
fn side_picker(ui: &mut Ui, versions: &[VersionRow], side: Option<&str>, salt: &str) -> Option<Option<String>> {
    let mut out = None;
    let label = side.and_then(|s| versions.iter().find(|(id, ..)| id == s)).map_or_else(|| tr("Current version").to_string(), |(_, n, _)| n.clone());
    let resp = ui.push_id(salt, |ui| widgets::dropdown(ui, &label, 220.0, Some(Icon::Clock))).inner;
    crate::right::menu_popup(&resp).show(|ui| {
        if crate::right::menu_check(ui, side.is_none(), tr("Current version"), "") {
            out = Some(None);
            ui.close();
        }
        for (id, name, time) in versions {
            if crate::right::menu_check(ui, side == Some(id.as_str()), name, &crate::comments::ago_long(*time)) {
                out = Some(Some(id.clone()));
                ui.close();
            }
        }
    });
    out
}

/// The two versions compared (from, then to), and Close.
fn footer(ui: &mut Ui, t: &Tokens, versions: &[VersionRow], from: Option<&str>, to: Option<&str>) -> Option<Action> {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), BAR_H + 1.0), Sense::hover());
    ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width(), 1.0)), CornerRadius::ZERO, t.border);
    let mut out = None;
    let inner = Rect::from_min_max(pos2(r.min.x + 16.0, r.min.y + 1.0), pos2(r.max.x - 16.0, r.max.y));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        widgets::label(ui, tr("From"), t.text_secondary);
        if let Some(v) = side_picker(ui, versions, from, "version_compare_from") {
            out = Some(Action::From(v));
        }
        ui.add_space(8.0);
        widgets::label(ui, tr("To"), t.text_secondary);
        if let Some(v) = side_picker(ui, versions, to, "version_compare_to") {
            out = Some(Action::To(v));
        }
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
        if widgets::button(ui, tr("Close"), false, true).clicked() {
            out = Some(Action::Close);
        }
    });
    out
}
