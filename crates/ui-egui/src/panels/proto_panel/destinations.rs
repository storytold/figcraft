//! Navigation destinations. Only the node id is stored: moves and renames change the path shown.
use std::collections::HashSet;
use std::sync::{Arc, Weak};

use egui::{Id, Key, Modifiers, Response, Sense, Ui, vec2};
use figcraft_doc::{Document, NodeId, NodeKind};
use serde_json::json;

use crate::FigApp;
use crate::a11y;
use crate::controls::EditorUi as _;
use crate::i18n::{tr, trf};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular, semibold};
use crate::{combo_menu, right, widgets};

pub(super) fn destination_name(doc: &Document, dest: NodeId) -> String {
    let name = super::name_of(doc, dest);
    match doc.page_of(dest).and_then(|p| doc.node(p)) {
        Some(page) => format!("{} / {name}", page.name),
        None => name,
    }
}

/// Like the page list and Find: retain the old page's view, then fit the selected layer.
fn reveal(app: &mut FigApp, ctx: &egui::Context, dest: NodeId) {
    let Ok(ds) = app.session.ds() else { return };
    let Some(page) = ds.doc.page_of(dest).filter(|p| ds.doc.pages.contains(p)) else { return };
    let name = destination_name(&ds.doc, dest);
    let hidden = page == ds.page && ds.focused().is_some_and(|f| !ds.doc.is_ancestor(f, dest));
    if hidden && app.run("dev.unfocus", json!({})).is_none() {
        return;
    }
    // Leaving Focus view can restore the page on which it started.
    if app.session.page().ok() != Some(page) && app.run("page.select", json!({"id": page})).is_none() {
        return;
    }
    if app.run("select.set", json!({"ids": [dest]})).is_some() {
        super::open_editor(ctx, None);
        app.run("view.zoomSelection", json!({}));
        if let Some(canvas) = a11y::canvas_id(ctx) {
            ctx.memory_mut(|m| m.request_focus(canvas));
        }
        app.toast(name);
    }
}

#[derive(Clone, Default)]
struct Search {
    query: String,
    // Toggles relative to the initial expansion, reset on each new search.
    toggled: HashSet<NodeId>,
}

struct Group {
    page: NodeId,
    targets: Vec<NodeId>,
}

/// Sorting frames requires their world bounds. Only do it while open, once per document revision.
fn groups(ctx: &egui::Context, doc: &Arc<Document>, page: NodeId) -> Arc<Vec<Group>> {
    let key = Id::unique("prototype_destinations").with(page);
    if let Some((source, groups)) = ctx.data(|d| d.get_temp::<(Weak<Document>, Arc<Vec<Group>>)>(key))
        && source.as_ptr() == Arc::as_ptr(doc)
    {
        return groups;
    }
    let pages = std::iter::once(page).chain(doc.pages.iter().copied().filter(|p| *p != page));
    let groups = Arc::new(
        pages
            .filter(|p| !doc.is_divider(*p))
            .filter_map(|page| {
                let mut targets = doc.top_frames(page);
                targets.extend(doc.sections_in(page));
                (!targets.is_empty()).then_some(Group { page, targets })
            })
            .collect::<Vec<_>>(),
    );
    ctx.data_mut(|d| d.insert_temp(key, (Arc::downgrade(doc), groups.clone())));
    groups
}

#[derive(Clone, Copy)]
struct Row {
    page: NodeId,
    id: NodeId,
    expanded: Option<bool>,
}

fn rows(doc: &Document, groups: &[Group], page: NodeId, cur: Option<NodeId>, search: &Search) -> (Vec<Row>, usize) {
    let selected = cur.and_then(|d| doc.page_of(d));
    let query = search.query.trim().to_lowercase();
    let mut rows = Vec::new();
    let mut count = 0;
    for g in groups {
        let matches = |id| doc.node(id).is_some_and(|n| n.name.to_lowercase().contains(&query));
        let all = query.is_empty() || matches(g.page);
        let mut found = g.targets.iter().copied().filter(|id| all || matches(*id)).peekable();
        if found.peek().is_none() {
            continue;
        }
        let initial = !query.is_empty() || page == g.page || selected == Some(g.page);
        let open = initial != search.toggled.contains(&g.page);
        rows.push(Row { page: g.page, id: g.page, expanded: Some(open) });
        for id in found {
            count += 1;
            if open {
                rows.push(Row { page: g.page, id, expanded: None });
            }
        }
    }
    (rows, count)
}

pub(super) fn picker(app: &mut FigApp, ui: &mut Ui, doc: &Document, page: NodeId, cur: Option<NodeId>) -> Option<NodeId> {
    let text = cur.map(|id| destination_name(doc, id)).unwrap_or_else(|| tr("Mixed").into());
    let mut picked = None;
    widgets::sublabels(ui, tr("Destination"), None);
    right::row(ui, 32.0, |ui| {
        let dest = cur.filter(|id| doc.contains(*id));
        let spare = if dest.is_some() { 24.0 + ui.spacing().item_spacing.x } else { 0.0 };
        let field = widgets::start_dropdown(ui, &text, (ui.available_width() - spare).max(0.0), Some(Icon::Frame));
        a11y::combo(&field, tr("Destination"), &text, a11y::menu_open(&field));
        if let Ok(ds) = app.session.ds() {
            let id = field.id.with(("navigation", ds.uid, page));
            let result = combo_menu::Menu::new(ui, &field)
                .height(340.0)
                .style(right::menu_style)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui_with_header(|ui| header(ui, &field, id, &ds.doc, page, cur), |ui, list| tree(ui, &field, id, doc, page, cur, list));
            if let Some(chosen) = result {
                picked = chosen;
                ui.ctx().accesskit_node_builder(egui::Popup::default_response_id(&field), |n| n.set_role(egui::accesskit::Role::Group));
            }
        }
        if let Some(dest) = dest
            && widgets::icon_button(ui, Icon::FitContents, tr("Show destination on canvas"))
        {
            reveal(app, ui.ctx(), dest);
        }
    });
    picked
}

struct List {
    search: Search,
    rows: Vec<Row>,
    focus: Option<Id>,
    pick: Option<NodeId>,
}

fn header(ui: &mut Ui, field: &Response, id: Id, doc: &Arc<Document>, page: NodeId, cur: Option<NodeId>) -> List {
    ui.set_width(field.rect.width().max(256.0));
    let mut search: Search = if field.clicked() { Search::default() } else { ui.data(|d| d.get_temp(id)).unwrap_or_default() };
    let query = id.with("search");
    let before = search.query.clone();
    let pressed = |k| ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, k));
    let escape = pressed(Key::Escape);
    if escape {
        if search.query.is_empty() {
            ui.close();
            field.request_focus();
        } else {
            search.query.clear();
        }
    }
    let down = pressed(Key::ArrowDown);
    let up = pressed(Key::ArrowUp);
    let enter = ui.memory(|m| m.has_focus(query)) && pressed(Key::Enter);
    let hint = tr("Search pages and frames");
    let r = ui.add(
        egui::TextEdit::singleline(&mut search.query)
            .id(query)
            .align(if widgets::rtl(ui) { egui::Align2::RIGHT_CENTER } else { egui::Align2::LEFT_CENTER })
            .hint_text(hint)
            .desired_width(ui.available_width())
            .event_filter(egui::EventFilter { vertical_arrows: true, horizontal_arrows: true, escape: true, tab: false }),
    );
    a11y::text(&r, hint, &search.query);
    if field.clicked() || before != search.query {
        search.toggled.clear();
        r.request_focus();
    }
    let (rows, count) = rows(doc, &groups(ui.ctx(), doc, page), page, cur, &search);
    if !search.query.is_empty() || count == 0 {
        let msg = if count == 0 { tr("No matching destinations").to_owned() } else { trf("Matching destinations ({n})", &[("n", &count)]) };
        let response = ui.caption(egui::RichText::new(&msg).font(regular(11.0)).color(Tokens::get(ui.ctx()).text_secondary));
        a11y::announce(&response, &msg);
    }
    let mut focus = None;
    if down || up {
        let current = ui.memory(|m| m.focused()).and_then(|f| rows.iter().position(|r| id.with(r.id) == f));
        let index = match (current, down) {
            (Some(i), true) => Some((i + 1).min(rows.len().saturating_sub(1))),
            (Some(i), false) => i.checked_sub(1),
            (None, true) => Some(0),
            (None, false) => rows.len().checked_sub(1),
        };
        focus = Some(index.and_then(|i| rows.get(i)).map_or(query, |r| id.with(r.id)));
    }
    let pick = if enter { rows.iter().find(|r| r.expanded.is_none()).map(|r| r.id) } else { None };
    List { search, rows, focus, pick }
}

fn tree(ui: &mut Ui, field: &Response, id: Id, doc: &Document, page: NodeId, cur: Option<NodeId>, mut list: List) -> Option<NodeId> {
    a11y::container(ui, egui::accesskit::Role::Tree, tr("Destination"));
    ui.spacing_mut().item_spacing.y = 0.0;
    for row in list.rows {
        let key = id.with(row.id);
        let resp = draw_row(ui, doc, row, key, row.page == page, cur == Some(row.id));
        let focused = resp.has_focus();
        let arrow = |k| focused && ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, k));
        let left = arrow(Key::ArrowLeft);
        let right = arrow(Key::ArrowRight);
        if let Some(open) = row.expanded {
            if resp.clicked() || (left && open) || (right && !open) {
                if !list.search.toggled.remove(&row.page) {
                    list.search.toggled.insert(row.page);
                }
                list.focus = Some(key);
            }
        } else if left {
            list.focus = Some(id.with(row.page));
        } else if resp.clicked() {
            list.pick = Some(row.id);
        }
        if list.focus == Some(key) || resp.gained_focus() {
            resp.scroll_to_me(None);
        }
    }
    if list.pick.is_some() {
        ui.close();
        field.request_focus();
    } else if let Some(focus) = list.focus {
        ui.memory_mut(|m| m.request_focus(focus));
    }
    ui.data_mut(|d| d.insert_temp(id, list.search));
    list.pick
}

fn draw_row(ui: &mut Ui, doc: &Document, row: Row, key: Id, current: bool, selected: bool) -> Response {
    let t = Tokens::get(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    let resp = ui.interact(r, key, Sense::click());
    let mut name = super::name_of(doc, row.id);
    let (icon, indent, font, kind) = if let Some(open) = row.expanded {
        if current {
            name = trf("{page} (current page)", &[("page", &name)]);
        }
        (if open { Icon::Chevron } else { Icon::ChevronRight }, 0.0, semibold(11.0), tr("Page"))
    } else if doc.node(row.id).is_some_and(|n| matches!(n.kind, NodeKind::Section { .. })) {
        (Icon::Section, 16.0, regular(11.0), tr("Section"))
    } else {
        (Icon::Frame, 16.0, regular(11.0), tr("Frame"))
    };
    a11y::tree_item(
        &resp,
        &name,
        &a11y::RowInfo { kind, depth: usize::from(row.expanded.is_none()), selected, expanded: row.expanded, hidden: false, locked: false },
    );
    if row.expanded.is_none()
        && let Some(page) = doc.node(row.page)
    {
        a11y::describe(&resp, &page.name);
    }
    if resp.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(key, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, escape: true, tab: false })
        });
    }
    if ui.is_rect_visible(r) {
        let p = ui.painter();
        if selected || resp.hovered() || resp.has_focus() {
            p.rect_filled(r, 4.0, if selected { t.selected_row } else { t.hover });
        }
        let rtl = widgets::rtl(ui);
        let at = |x| egui::pos2(if rtl { r.right() - x } else { r.left() + x }, r.center().y);
        let glyph = |offset, icon| icons::paint(p, egui::Rect::from_center_size(at(offset), vec2(14.0, 14.0)), icon, t.icon);
        glyph(indent + 12.0, icon);
        if selected {
            glyph(r.width() - 12.0, Icon::Check);
        }
        let shown = widgets::elide_font(ui, &name, r.width() - indent - 50.0, font.clone());
        let align = if rtl { egui::Align2::RIGHT_CENTER } else { egui::Align2::LEFT_CENTER };
        p.text(at(indent + 24.0), align, &shown, font, t.text);
        if name != shown {
            return resp.on_hover_text(name);
        }
    }
    resp
}

#[cfg(test)]
mod tests {
    use egui::accesskit::Role;
    use egui::{Key, Pos2};
    use figcraft_engine::Session;
    use serde_json::json;

    use crate::RightTab;
    use crate::component_swap_default_tests::{centre, click, tree};
    use crate::component_swap_search_tests::{key, typed};
    use crate::layers_drag_tests::Ui;
    use crate::live_tests::{flat, text_center};
    use crate::present_tests::id;

    fn control(u: &mut Ui, role: Role, name: &str) -> Pos2 {
        u.frame(vec![]);
        let nodes = tree(u);
        centre(
            nodes
                .iter()
                .find(|n| n.role() == role && (n.label() == Some(name) || n.value() == Some(name)))
                .unwrap_or_else(|| panic!("missing {role:?} {name}: {:?}", nodes.iter().filter_map(|n| n.label().or(n.value())).collect::<Vec<_>>())),
        )
    }

    #[test]
    fn reveal_shows_a_same_page_destination_outside_the_focus_view() {
        let mut s = Session::new();
        let source = id(&s.execute("frame.create", &json!({"name":"Source"})).unwrap());
        let dest = id(&s.execute("frame.create", &json!({"name":"Target","x":800})).unwrap());
        s.execute("proto.interaction.add", &json!({"id":source,"dest":dest})).unwrap();
        s.execute("dev.focus", &json!({"id":source})).unwrap();
        let mut u = Ui::new(s);
        u.ctx.enable_accesskit();
        u.app.ui.right_tab = RightTab::Prototype;
        crate::proto_panel::open_editor(&u.ctx, Some((source, 0)));
        let reveal = control(&mut u, Role::Button, "Show destination on canvas");
        click(&mut u, reveal);
        let ds = u.app.session.ds().unwrap();
        assert_eq!(ds.selection, [dest]);
        assert!(ds.focused().is_none_or(|f| f == dest), "Focus view still hides the destination");
    }

    #[test]
    fn cross_page_search_selects_the_matching_frame_by_keyboard_and_reveals_it() {
        let mut s = Session::new();
        let remote = s.page().unwrap();
        s.execute("page.rename", &json!({"name":"Locations"})).unwrap();
        let dest = id(&s.execute("frame.create", &json!({"name":"List"})).unwrap());
        let here = id(&s.execute("page.add", &json!({"name":"Materials"})).unwrap());
        let local = id(&s.execute("frame.create", &json!({"name":"List"})).unwrap());
        let source = id(&s.execute("frame.create", &json!({"name":"Details", "x":400})).unwrap());
        s.execute("proto.interaction.add", &json!({"id":source, "action":{"type":"navigate","dest":local,"preserveScroll":true}})).unwrap();
        s.set_selection(vec![source]);
        let mut u = Ui::new(s);
        u.ctx.enable_accesskit();
        u.app.ui.right_tab = RightTab::Prototype;
        crate::proto_panel::open_editor(&u.ctx, Some((source, 0)));
        u.frame(vec![]);
        let combo = control(&mut u, Role::ComboBox, "Materials / List");
        click(&mut u, combo);
        let pages = |u: &mut Ui| {
            tree(u).into_iter().filter(|n| n.role() == Role::TreeItem && n.level() == Some(1) && n.is_expanded().is_some()).collect::<Vec<_>>()
        };
        let mut groups = pages(&mut u);
        groups.sort_by(|a, b| centre(a).y.total_cmp(&centre(b).y));
        assert_eq!(groups.iter().map(|n| n.label()).collect::<Vec<_>>(), [Some("Materials (current page)"), Some("Locations")]);
        assert_eq!(groups[1].is_expanded(), Some(false));
        let check_search_text = |u: &mut Ui, text| {
            let out = u.frame_output(vec![]);
            let ax = out.platform_output.accesskit_update.unwrap();
            let (_, field) = ax.nodes.iter().find(|(_, n)| n.role() == Role::TextInput && n.label() == Some("Search pages and frames")).unwrap();
            let y = text_center(&flat(&out.shapes), text).y;
            assert!((y - centre(field).y).abs() <= 1.0, "{text} should be vertically centred in the search field");
        };
        check_search_text(&mut u, "Search pages and frames");
        typed(&mut u, "liST");
        check_search_text(&mut u, "liST");
        assert!(pages(&mut u).iter().all(|n| n.is_expanded() == Some(true)));
        key(&mut u, Key::Escape);
        typed(&mut u, "locaTions");
        assert_eq!(pages(&mut u).len(), 1);
        key(&mut u, Key::ArrowDown);
        key(&mut u, Key::ArrowLeft);
        assert_eq!(pages(&mut u)[0].is_expanded(), Some(false));
        key(&mut u, Key::ArrowRight);
        key(&mut u, Key::ArrowDown);
        let update = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
        assert!(update.nodes.iter().any(|(id, n)| *id == update.focus && n.role() == Role::TreeItem && n.label() == Some("List")));
        key(&mut u, Key::Enter);
        let action = &u.app.session.doc().unwrap().node(source).unwrap().interactions[0].actions[0];
        assert_eq!(action, &figcraft_doc::proto::Action::Navigate { dest, preserve_scroll: true });
        assert_eq!(u.app.session.page().unwrap(), here);
        control(&mut u, Role::ComboBox, "Locations / List");
        u.app.session.execute("edit.delete", &json!({"ids": [dest]})).unwrap();
        u.app.session.set_selection(vec![source]);
        control(&mut u, Role::ComboBox, "Missing layer");
        assert!(!tree(&mut u).iter().any(|n| n.label() == Some("Show destination on canvas")));
        u.app.session.undo().unwrap();
        let reveal = control(&mut u, Role::Button, "Show destination on canvas");
        click(&mut u, reveal);
        assert_eq!(u.app.session.page().unwrap(), remote);
        assert_eq!(u.app.session.selection(), [dest]);
        assert!(crate::proto_panel::editor(&u.ctx).is_none());
    }
}
