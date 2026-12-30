//! The About window's credits: every contributor (GitHub login always; display and real names only
//! with recorded consent) and the AI models that helped. The tables are baked into the binary by
//! build.rs from contributors/contributors.json; nothing is
//! read at run time.

use crate::controls::EditorUi as _;
use std::cmp::Ordering;

use egui::RichText;

use crate::i18n::{tr, tr_noop, trf};
use crate::theme::{Tokens, semibold};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contributor {
    pub login: &'static str,
    pub display_name: Option<&'static str>,
    pub real_name: Option<&'static str>,
    pub prs: u64,
    pub commits: u64,
    pub lines_added: u64,
    pub lines_deleted: u64,
    pub binary_added: u64,
    pub binary_deleted: u64,
    /// ISO 8601 UTC; empty for someone credited only through a merged PR.
    pub first_commit: &'static str,
    pub last_commit: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Model {
    pub company: &'static str,
    pub model: &'static str,
    pub version: &'static str,
    pub commits: u64,
    pub lines_added: u64,
    pub lines_deleted: u64,
}

include!(concat!(env!("OUT_DIR"), "/credits.rs"));

/// Which name to show. Display and real names fall back to the `@username` when not given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NameMode {
    #[default]
    Username,
    DisplayName,
    RealName,
}

impl NameMode {
    pub const ALL: [NameMode; 3] = [NameMode::Username, NameMode::DisplayName, NameMode::RealName];

    pub fn label(self) -> &'static str {
        match self {
            NameMode::Username => tr("Username"),
            NameMode::DisplayName => tr("Display name"),
            NameMode::RealName => tr("Real name"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Prs,
    Commits,
    LinesAdded,
    LinesDeleted,
    LinesDelta,
    BinaryAdded,
    BinaryDeleted,
    #[default]
    FirstCommit,
    LastCommit,
}

impl SortKey {
    pub const ALL: [SortKey; 10] = [
        SortKey::Name,
        SortKey::Prs,
        SortKey::Commits,
        SortKey::LinesAdded,
        SortKey::LinesDeleted,
        SortKey::LinesDelta,
        SortKey::BinaryAdded,
        SortKey::BinaryDeleted,
        SortKey::FirstCommit,
        SortKey::LastCommit,
    ];

    /// Menu label and table header.
    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            SortKey::Name => (tr("Name (A–Z)"), tr("Name")),
            SortKey::Prs => (tr("Merged PRs"), "PRs"),
            SortKey::Commits => (tr("Commits"), tr("Commits")),
            SortKey::LinesAdded => (tr("Lines added"), "+LOC"),
            SortKey::LinesDeleted => (tr("Lines deleted"), "−LOC"),
            SortKey::LinesDelta => (tr("Line delta"), "ΔLOC"),
            SortKey::BinaryAdded => (tr("Binary assets added"), "+Bin"),
            SortKey::BinaryDeleted => (tr("Binary assets removed"), "−Bin"),
            SortKey::FirstCommit => (tr("First commit"), tr("First")),
            SortKey::LastCommit => (tr("Last commit"), tr("Last")),
        }
    }

    /// Names and dates read naturally oldest/A first; counts read biggest first.
    pub fn default_ascending(self) -> bool {
        matches!(self, SortKey::Name | SortKey::FirstCommit | SortKey::LastCommit)
    }

    /// Counts line up on the right of their column; names and dates read from the left.
    fn numeric(self) -> bool {
        !self.default_ascending()
    }

    /// The table cell for `c` (the name column shows `c.name(..)` as a link instead).
    fn cell(self, c: &Contributor) -> String {
        match self {
            SortKey::Name => c.login.to_string(),
            SortKey::Prs => group(c.prs),
            SortKey::Commits => group(c.commits),
            SortKey::LinesAdded => group(c.lines_added),
            SortKey::LinesDeleted => group(c.lines_deleted),
            SortKey::LinesDelta => signed(c.lines_delta()),
            SortKey::BinaryAdded => group(c.binary_added),
            SortKey::BinaryDeleted => group(c.binary_deleted),
            SortKey::FirstCommit => day(c.first_commit).to_string(),
            SortKey::LastCommit => day(c.last_commit).to_string(),
        }
    }
}

impl Contributor {
    pub fn name(&self, mode: NameMode) -> String {
        let chosen = match mode {
            NameMode::Username => None,
            NameMode::DisplayName => self.display_name,
            NameMode::RealName => self.real_name,
        };
        chosen.map_or_else(|| format!("@{}", self.login), str::to_string)
    }

    pub fn lines_delta(&self) -> i128 {
        i128::from(self.lines_added) - i128::from(self.lines_deleted)
    }

    /// One line with everything we know, for tooltips.
    pub fn summary(&self) -> String {
        trf(
            "@{login}: {prs} PRs, {commits} commits, +{added} / −{deleted} lines (Δ {delta}), +{bin_added} / −{bin_deleted} binary assets, {first} – {last}",
            &[
                ("login", &self.login),
                ("prs", &group(self.prs)),
                ("commits", &group(self.commits)),
                ("added", &group(self.lines_added)),
                ("deleted", &group(self.lines_deleted)),
                ("delta", &signed(self.lines_delta())),
                ("bin_added", &group(self.binary_added)),
                ("bin_deleted", &group(self.binary_deleted)),
                ("first", &day(self.first_commit)),
                ("last", &day(self.last_commit)),
            ],
        )
    }
}

/// Alphabetical key: case-insensitive, ignoring the `@` of usernames.
fn name_key(name: &str) -> String {
    name.trim_start_matches('@').to_lowercase()
}

fn compare(a: &Contributor, b: &Contributor, mode: NameMode, key: SortKey) -> Ordering {
    match key {
        SortKey::Name => name_key(&a.name(mode)).cmp(&name_key(&b.name(mode))),
        SortKey::Prs => a.prs.cmp(&b.prs),
        SortKey::Commits => a.commits.cmp(&b.commits),
        SortKey::LinesAdded => a.lines_added.cmp(&b.lines_added),
        SortKey::LinesDeleted => a.lines_deleted.cmp(&b.lines_deleted),
        SortKey::LinesDelta => a.lines_delta().cmp(&b.lines_delta()),
        SortKey::BinaryAdded => a.binary_added.cmp(&b.binary_added),
        SortKey::BinaryDeleted => a.binary_deleted.cmp(&b.binary_deleted),
        // A PR-only contributor (no commit date) sorts after everyone with a date.
        SortKey::FirstCommit => dated(a.first_commit).cmp(&dated(b.first_commit)),
        SortKey::LastCommit => dated(a.last_commit).cmp(&dated(b.last_commit)),
    }
}

fn dated(d: &str) -> (bool, &str) {
    (d.is_empty(), d)
}

/// Contributors in display order. Ties fall back to the name (A–Z) so the order is stable.
pub fn sorted(list: &[Contributor], mode: NameMode, key: SortKey, ascending: bool) -> Vec<&Contributor> {
    let mut v: Vec<&Contributor> = list.iter().collect();
    v.sort_by(|a, b| {
        let o = compare(a, b, mode, key);
        let o = if ascending { o } else { o.reverse() };
        o.then_with(|| compare(a, b, mode, SortKey::Name)).then_with(|| a.login.cmp(b.login))
    });
    v
}

fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn signed(n: i128) -> String {
    let g = group(u64::try_from(n.unsigned_abs()).unwrap_or(u64::MAX));
    if n < 0 { format!("−{g}") } else { format!("+{g}") }
}

fn day(iso: &str) -> &str {
    if iso.is_empty() { "—" } else { iso.get(..10).unwrap_or(iso) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct View {
    names: NameMode,
    key: SortKey,
    ascending: bool,
    table: bool,
}

impl Default for View {
    fn default() -> Self {
        View { names: NameMode::Username, key: SortKey::FirstCommit, ascending: true, table: false }
    }
}

/// Height of the Contributors list (grab bag or table, header included), the same on both views so
/// switching between them doesn't resize the window. The Models table is as tall as its rows, up
/// to this.
const LIST_HEIGHT: f32 = 320.0;
const TABLE_HEADER_H: f32 = 24.0;
const TABLE_ROW_H: f32 = 22.0;
/// Room for the sort arrow in every header, so the columns don't move when the sort does.
const SORT_ARROW_W: f32 = 12.0;
/// Padding inside each cell, on each side.
const CELL_PAD: f32 = 6.0;
const NAME_MIN_W: f32 = 110.0;
/// The narrowest a credits column can be dragged.
const MIN_COLUMN: f32 = 28.0;

/// About ▸ Contributors: a name toggle, a sort, and the list as a grab bag or a table.
pub fn contributors_ui(ui: &mut egui::Ui) {
    contributors_in(ui, CONTRIBUTORS, TOTAL_COMMITS);
}

/// [`contributors_ui`] over a given list (tests pass their own).
fn contributors_in(ui: &mut egui::Ui, contributors: &[Contributor], total_commits: u64) {
    let t = Tokens::get(ui.ctx());
    let id = egui::Id::unique("credits_view");
    let mut v = ui.data_mut(|d| d.get_temp::<View>(id)).unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui.caption(RichText::new(tr("Show")).color(t.text_secondary));
        for m in NameMode::ALL {
            if ui.choice(v.names == m, m.label()).clicked() {
                v.names = m;
            }
        }
        ui.rule();
        ui.caption(RichText::new(tr("Sort")).color(t.text_secondary));
        use craft_ui::contract::{Bind, Entry, Show as _};
        let keys = SortKey::ALL.map(|k| Entry::new(k, k.label().0));
        let previous = v.key;
        craft_ui::pickers::Select::new(tr("Sort"), Bind::bound(&mut v.key), &keys).look(craft_ui::pickers::SelectLook::Fitted).show(ui);
        if v.key != previous {
            v.ascending = v.key.default_ascending();
        }
        // egui's icon font has these arrows; the UI font (Inter) may not have ▲/▼.
        if ui.action(if v.ascending { "⏶" } else { "⏷" }).on_hover_text(tr("Reverse the order")).clicked() {
            v.ascending = !v.ascending;
        }
        ui.rule();
        if ui.choice(!v.table, tr("Grab bag")).clicked() {
            v.table = false;
        }
        if ui.choice(v.table, tr("Table")).clicked() {
            v.table = true;
        }
    });
    let list = sorted(contributors, v.names, v.key, v.ascending);
    let counts = trf("Contributors: {people} · Commits: {commits}", &[("people", &group(list.len() as u64)), ("commits", &group(total_commits))]);
    ui.caption(RichText::new(counts).small().color(t.text_secondary));
    ui.rule();
    if list.is_empty() {
        ui.caption(RichText::new(tr("No contributor data was built into this copy.")).color(t.text_secondary));
    } else if v.table {
        table(ui, &list, &mut v, LIST_HEIGHT);
    } else {
        let gap = egui::vec2(14.0, 8.0);
        let row_h = ui.text_style_height(&egui::TextStyle::Body);
        let font = egui::TextStyle::Body.resolve(ui.style());
        let avail_w = (ui.available_width() - ui.spacing().scroll.allocated_width()).max(80.0);
        let rows = grab_bag_rows(ui, &list, v, avail_w, gap.x, &font);
        ui.scope(|ui| {
            // Spacing alone separates the names: a "·" between them started some lines.
            ui.spacing_mut().item_spacing = gap;
            // Each name is one unit: otherwise egui flows a link that doesn't fit onto the next
            // line as wrapped text, at the font's line height instead of the row spacing.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            // Keep rows at the text height rather than inflating the first row to interact height.
            ui.spacing_mut().interact_size.y = 0.0;
            let stride = row_h + gap.y;
            let total_rows = rows.len();
            let total_h = (stride * total_rows as f32 - gap.y).max(0.0);
            egui::ScrollArea::vertical().id_salt("credits_bag").auto_shrink([false, false]).max_height(LIST_HEIGHT).show_viewport(
                ui,
                |ui, viewport| {
                    ui.set_height(total_h);
                    let content_rect = ui.max_rect();
                    let list_id = ui.scope_id();
                    let vis_start = ((viewport.min.y / stride).floor().max(0.0) as usize).min(total_rows);
                    let vis_end = ((viewport.max.y / stride).ceil().max(0.0) as usize + 1).min(total_rows);
                    let mut focus = crate::controls::VirtualFocusPass::begin(ui, list_id.with("credits_bag_focus"));
                    for (row_idx, items) in rows.iter().enumerate() {
                        let y = content_rect.top() + row_idx as f32 * stride;
                        let row_rect = egui::Rect::from_x_y_ranges(content_rect.x_range(), y..=(y + row_h));
                        let focused = focus.focused_row();
                        let live = (vis_start..vis_end).contains(&row_idx)
                            || row_idx == 0
                            || row_idx + 1 == total_rows
                            || focused.is_some_and(|f| f < total_rows && row_idx >= f.saturating_sub(1) && row_idx <= f + 1);
                        if !live {
                            let resp = ui.interact(row_rect, list_id.with(("credits-offscreen", row_idx)), egui::Sense::hover());
                            resp.widget_info(|| {
                                let names: Vec<String> = list[items.clone()].iter().map(|c| c.name(v.names)).collect();
                                egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), names.join(", "))
                            });
                            continue;
                        }
                        let start_candidate = focus.begin_row(ui);
                        ui.scope_builder(egui::UiBuilder::new().scope_id(list_id.with(("credits-row", row_idx))).max_rect(row_rect), |ui| {
                            ui.horizontal(|ui| {
                                for c in &list[items.clone()] {
                                    let resp = link(ui, c, v.names);
                                    if resp.gained_focus() {
                                        resp.scroll_to_me(None);
                                    }
                                }
                            });
                        });
                        focus.end_row(ui, row_idx, start_candidate, row_rect);
                    }
                    focus.finish(ui);
                },
            );
        });
    }
    ui.data_mut(|d| d.insert_temp(id, v));
}

/// Height of a table showing all `rows` (header included), up to [`LIST_HEIGHT`].
fn table_height(ui: &egui::Ui, rows: usize) -> f32 {
    // Each row, and the header, is followed by the row gap.
    let gap = ui.spacing().item_spacing.y;
    let body = rows as f32 * (TABLE_ROW_H + gap) + gap;
    (TABLE_HEADER_H + body).min(LIST_HEIGHT)
}

#[derive(Clone)]
struct GrabBagRowsCache {
    key: (u64, u32, u32, u32, NameMode, SortKey, bool),
    font_rev: egui::epaint::text::FontCacheRevision,
    rows: std::sync::Arc<Vec<std::ops::Range<usize>>>,
}

fn grab_bag_rows(
    ui: &egui::Ui,
    list: &[&Contributor],
    v: View,
    avail_w: f32,
    gap_x: f32,
    font: &egui::FontId,
) -> std::sync::Arc<Vec<std::ops::Range<usize>>> {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    list.len().hash(&mut h);
    for c in list {
        c.login.hash(&mut h);
    }
    let key = (h.finish(), avail_w.to_bits(), font.size.to_bits(), ui.ctx().pixels_per_point().to_bits(), v.names, v.key, v.ascending);
    let font_rev = ui.ctx().fonts_mut(|f| f.cache_revision_and_mark_used());
    let cache_id = egui::Id::unique("credits_bag_rows");
    if let Some(cached) = ui.data(|d| d.get_temp::<GrabBagRowsCache>(cache_id))
        && cached.key == key
        && cached.font_rev == font_rev
    {
        return cached.rows;
    }
    let mut rows = Vec::new();
    let mut start = 0;
    let mut x = 0.0_f32;
    for (idx, c) in list.iter().enumerate() {
        let w = text_width(ui, &c.name(v.names), font).ceil();
        if idx > start && x + gap_x + w > avail_w {
            rows.push(start..idx);
            start = idx;
            x = w;
        } else {
            x += if idx > start { gap_x } else { 0.0 } + w;
        }
    }
    if start < list.len() {
        rows.push(start..list.len());
    }
    let rows = std::sync::Arc::new(rows);
    ui.data_mut(|d| d.insert_temp(cache_id, GrabBagRowsCache { key, font_rev, rows: rows.clone() }));
    rows
}

fn link(ui: &mut egui::Ui, c: &Contributor, names: NameMode) -> egui::Response {
    let resp = ui.web_link(c.name(names), format!("https://github.com/{}", c.login));
    let contributor = *c;
    resp.on_hover_ui(move |ui| {
        ui.caption(contributor.summary());
    })
}

fn text_width(ui: &egui::Ui, text: &str, font: &egui::FontId) -> f32 {
    ui.fonts_mut(|f| f.layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE).size().x)
}

/// A column's width: its widest cell, or its header plus the sort arrow's room, so no column
/// changes width when the sort or the rows change.
fn column_width<'a>(ui: &egui::Ui, header: &str, cells: impl Iterator<Item = &'a str>) -> f32 {
    let body = egui::TextStyle::Body.resolve(ui.style());
    let widest = cells.map(|c| text_width(ui, c, &body)).fold(0.0, f32::max);
    let head = text_width(ui, header, &semibold(body.size)) + SORT_ARROW_W;
    (widest.max(head) + 2.0 * CELL_PAD).ceil()
}

/// A credits table: columns of `widths`, the `None` one taking what the others leave (at least
/// [`NAME_MIN_W`]). The header stays put while the rows scroll, within `height` (header included). Too
/// narrow for every column, it scrolls sideways rather than clip one. Every
/// column edge can be dragged, down to [`MIN_COLUMN`] (the `None` column to [`NAME_MIN_W`]): widening
/// a column grows the table, as in a spreadsheet, and only then does it scroll sideways. When the
/// window, a column's width or `flex_text` (the width the `None` column's text needs) changes, the
/// columns go back to this fit, dropping any dragged widths.
fn credits_table(
    ui: &mut egui::Ui,
    id: &str,
    widths: &[Option<f32>],
    flex_text: f32,
    height: f32,
    header: impl FnOnce(egui_extras::TableRow<'_, '_>),
    body: impl FnOnce(egui_extras::TableBody<'_>),
) {
    // The rows' scroll bar sits beside the columns: leave it room, or it pushes the table past the
    // window and a sideways scroll bar appears under it.
    let fixed: f32 = widths.iter().flatten().sum::<f32>() + ui.spacing().scroll.allocated_width();
    // The table puts a row gap under its header.
    let body_h = (height - TABLE_HEADER_H - ui.spacing().item_spacing.y).max(TABLE_ROW_H);
    egui::ScrollArea::horizontal().id_salt((id, "h")).auto_shrink([false, true]).show(ui, |ui| {
        let flex = (ui.available_width() - fixed).max(NAME_MIN_W);
        // No gaps between cells: their padding spaces them, and the header rule runs unbroken.
        ui.spacing_mut().item_spacing.x = 0.0;
        // The table keeps its own column widths, so a change in what they were fitted to has to clear
        // them. Scrolling can nudge the available width, so this compares the clip rect, which scrolling
        // never moves.
        let fit = egui::Id::unique(("credits_fit", id));
        let measured = (widths.to_vec(), flex_text, ui.clip_rect().width());
        let refit = ui.data_mut(|d| d.get_temp::<(Vec<Option<f32>>, f32, f32)>(fit)).as_ref() != Some(&measured);
        ui.data_mut(|d| d.insert_temp(fit, measured));
        let mut b = egui_extras::TableBuilder::new(ui)
            .id_salt(id)
            .striped(true)
            .resizable(true)
            .auto_shrink([false, false])
            .min_scrolled_height(body_h)
            .max_scroll_height(body_h)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
        if refit {
            b.reset();
        }
        for w in widths {
            b = b.column(match w {
                Some(w) => egui_extras::Column::initial(*w).at_least(MIN_COLUMN).clip(true),
                None => egui_extras::Column::initial(flex).at_least(NAME_MIN_W).clip(true),
            });
        }
        b.header(TABLE_HEADER_H, header).body(body);
    });
}

/// The width of each Contributors column for `list`; the name column (`None`) takes the rest.
fn contributor_widths(ui: &egui::Ui, list: &[&Contributor]) -> Vec<Option<f32>> {
    SortKey::ALL
        .iter()
        .map(|&k| {
            let cells: Vec<String> = list.iter().map(|c| k.cell(c)).collect();
            (k != SortKey::Name).then(|| column_width(ui, k.label().1, cells.iter().map(String::as_str)))
        })
        .collect()
}

/// The Contributors table; clicking a header sorts by it (again reverses it).
fn table(ui: &mut egui::Ui, list: &[&Contributor], v: &mut View, height: f32) {
    let t = Tokens::get(ui.ctx());
    let names = v.names;
    let widths = contributor_widths(ui, list);
    let shown: Vec<String> = list.iter().map(|c| c.name(names)).collect();
    let name_text = column_width(ui, SortKey::Name.label().1, shown.iter().map(String::as_str));
    credits_table(
        ui,
        "credits_table",
        &widths,
        name_text,
        height,
        |mut header| {
            for k in SortKey::ALL {
                header.col(|ui| {
                    let sort = (v.key == k).then_some(v.ascending);
                    let (long, short) = k.label();
                    if header_cell(ui, &t, short, k.numeric(), Some(sort)).on_hover_text(long).clicked() {
                        if v.key == k {
                            v.ascending = !v.ascending;
                        } else {
                            v.key = k;
                            v.ascending = k.default_ascending();
                        }
                    }
                });
            }
        },
        |body| {
            body.rows(TABLE_ROW_H, list.len(), |mut row| {
                let Some(c) = list.get(row.index()) else { return };
                row.col(|ui| {
                    ui.add_space(CELL_PAD);
                    link(ui, c, names);
                });
                for k in SortKey::ALL.into_iter().skip(1) {
                    row.col(|ui| cell(ui, k.numeric(), &k.cell(c)));
                }
            });
        },
    );
}

fn cell(ui: &mut egui::Ui, numeric: bool, text: &str) {
    let layout = if numeric { egui::Layout::right_to_left(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
    ui.with_layout(layout, |ui| {
        ui.add_space(CELL_PAD);
        ui.add(crate::controls::Caption::new(text));
    });
}

/// One header: its label (on the right over counts, like their numbers) under a rule. A sortable
/// one (`sort` is `Some`) is a button, with the arrow on the label's inner side when it's the sort
/// (`Some(Some(ascending))`), in room every header keeps.
fn header_cell(ui: &mut egui::Ui, t: &Tokens, label: &str, numeric: bool, sort: Option<Option<bool>>) -> egui::Response {
    let rect = ui.max_rect();
    let resp = ui.allocate_rect(rect, if sort.is_some() { egui::Sense::click() } else { egui::Sense::hover() });
    let kind = if sort.is_some() { egui::Role::Button } else { egui::Role::Label };
    resp.widget_info(|| egui::WidgetInfo::labeled(kind, true, label));
    let resp = if sort.is_some() { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    let current = sort.flatten();
    let color = if sort.is_none() || current.is_some() || resp.hovered() { t.text } else { t.text_secondary };
    let size = egui::TextStyle::Body.resolve(ui.style()).size;
    let galley = ui.painter().layout_no_wrap(label.to_string(), semibold(size), color);
    let inner = rect.shrink2(egui::vec2(CELL_PAD, 0.0));
    let y = rect.center().y - galley.size().y / 2.0;
    let (text_x, arrow_x) = if numeric {
        let x = inner.right() - galley.size().x;
        (x, x - SORT_ARROW_W / 2.0)
    } else {
        (inner.left(), inner.left() + galley.size().x + SORT_ARROW_W / 2.0)
    };
    ui.painter().galley(egui::pos2(text_x, y), galley, color);
    if let Some(ascending) = current {
        let (c, h) = (egui::pos2(arrow_x, rect.center().y), 3.0);
        let pts = if ascending {
            vec![c + egui::vec2(-h, h * 0.6), c + egui::vec2(h, h * 0.6), c + egui::vec2(0.0, -h * 0.9)]
        } else {
            vec![c + egui::vec2(-h, -h * 0.6), c + egui::vec2(h, -h * 0.6), c + egui::vec2(0.0, h * 0.9)]
        };
        ui.painter().add(egui::Shape::convex_polygon(pts, crate::theme::accent_mark(t, t.panel), egui::Stroke::NONE));
    }
    let line = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 1.0), rect.max);
    ui.painter().rect_filled(line, 0.0, t.border);
    resp
}

/// About ▸ Models: AI models credited in Co-Authored-By trailers.
pub fn models_ui(ui: &mut egui::Ui) {
    models_in(ui, MODELS, TOTAL_COMMITS);
}

/// Share of all commits, whole percent; a model with any commits never reads "0%".
fn percent(commits: u64, total: u64) -> String {
    let p = 100.0 * commits as f64 / total.max(1) as f64;
    if commits > 0 && p < 0.5 { "<1%".into() } else { format!("{:.0}%", p.min(100.0)) }
}

const MODEL_HEADS: [&str; 6] =
    [tr_noop("Company"), tr_noop("Model"), tr_noop("Version"), tr_noop("Commits"), tr_noop("% of all commits"), tr_noop("Lines +/−")];

/// The Models table's cells for `m`, column by column; counts are the last three.
fn model_cells(m: &Model, total: u64) -> [String; 6] {
    [
        m.company.to_string(),
        m.model.to_string(),
        m.version.to_string(),
        group(m.commits),
        percent(m.commits, total),
        format!("+{} / −{}", group(m.lines_added), group(m.lines_deleted)),
    ]
}

/// The width of each Models column; the model name (`None`) takes the spare width.
fn model_widths(ui: &egui::Ui, rows: &[[String; 6]]) -> Vec<Option<f32>> {
    MODEL_HEADS
        .iter()
        .enumerate()
        .map(|(i, h)| (i != 1).then(|| column_width(ui, tr(h), rows.iter().filter_map(|r| r.get(i)).map(String::as_str))))
        .collect()
}

/// [`models_ui`] over a given list (tests pass their own).
fn models_in(ui: &mut egui::Ui, models: &[Model], total_commits: u64) {
    let t = Tokens::get(ui.ctx());
    if models.is_empty() {
        ui.caption(RichText::new(tr("No model credits were built into this copy.")).color(t.text_secondary));
        return;
    }
    // Counted against every commit, or the busiest model's if the total somehow trails it.
    let total = total_commits.max(models.iter().map(|m| m.commits).max().unwrap_or(0));
    let rows: Vec<[String; 6]> = models.iter().map(|m| model_cells(m, total)).collect();
    let widths = model_widths(ui, &rows);
    let model_text = column_width(ui, tr(MODEL_HEADS[1]), rows.iter().filter_map(|r| r.get(1)).map(String::as_str));
    let numeric = |i: usize| i >= 3;
    credits_table(
        ui,
        "credits_models",
        &widths,
        model_text,
        table_height(ui, rows.len()),
        |mut header| {
            for (i, h) in MODEL_HEADS.iter().enumerate() {
                header.col(|ui| {
                    header_cell(ui, &t, tr(h), numeric(i), None);
                });
            }
        },
        |body| {
            body.rows(TABLE_ROW_H, rows.len(), |mut row| {
                let Some(cells) = rows.get(row.index()) else { return };
                for (i, text) in cells.iter().enumerate() {
                    row.col(|ui| cell(ui, numeric(i), text));
                }
            });
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(
        login: &'static str,
        display: Option<&'static str>,
        real: Option<&'static str>,
        added: u64,
        deleted: u64,
        first: &'static str,
    ) -> Contributor {
        Contributor {
            login,
            display_name: display,
            real_name: real,
            prs: 0,
            commits: 1,
            lines_added: added,
            lines_deleted: deleted,
            binary_added: 0,
            binary_deleted: 0,
            first_commit: first,
            last_commit: first,
        }
    }

    fn people() -> [Contributor; 4] {
        [
            c("zed", None, None, 5, 50, "2026-01-02T00:00:00Z"),
            c("Bob", Some("Ann"), None, 10, 0, "2026-01-01T00:00:00Z"),
            c("alice", None, None, 7, 1, ""),
            c("carol", None, Some("Dana"), 1, 0, "2026-01-03T00:00:00Z"),
        ]
    }

    fn logins(v: &[&Contributor]) -> Vec<&'static str> {
        v.iter().map(|c| c.login).collect()
    }

    #[test]
    fn names_fall_back_to_the_username() {
        let p = c("bob", Some("Bobby"), None, 0, 0, "");
        assert_eq!(p.name(NameMode::Username), "@bob");
        assert_eq!(p.name(NameMode::DisplayName), "Bobby");
        assert_eq!(p.name(NameMode::RealName), "@bob");
    }

    #[test]
    fn alphabetical_ignores_at_and_case() {
        let all = people();
        let v = sorted(&all, NameMode::Username, SortKey::Name, true);
        assert_eq!(logins(&v), ["alice", "Bob", "carol", "zed"]);
        let v = sorted(&all, NameMode::DisplayName, SortKey::Name, true);
        assert_eq!(logins(&v), ["alice", "Bob", "carol", "zed"]); // "Ann" sorts with the @usernames
        let v = sorted(&all, NameMode::RealName, SortKey::Name, false);
        assert_eq!(logins(&v), ["zed", "carol", "Bob", "alice"]); // "Dana" between bob and zed
    }

    #[test]
    fn delta_and_dates() {
        let all = people();
        let v = sorted(&all, NameMode::Username, SortKey::LinesDelta, false);
        assert_eq!(logins(&v), ["Bob", "alice", "carol", "zed"]);
        let v = sorted(&all, NameMode::Username, SortKey::FirstCommit, true);
        assert_eq!(logins(&v), ["Bob", "zed", "carol", "alice"]); // undated last
    }

    #[test]
    fn formatting() {
        assert_eq!(group(1234567), "1,234,567");
        assert_eq!(group(12), "12");
        assert_eq!(signed(-1000), "−1,000");
        assert_eq!(day("2026-10-07T18:45:23Z"), "2026-10-07");
        assert_eq!(day(""), "—");
    }

    #[test]
    fn a_model_with_commits_never_reads_zero_percent() {
        assert_eq!(percent(228, 482), "47%");
        assert_eq!(percent(2, 482), "<1%");
        assert_eq!(percent(0, 482), "0%");
        assert_eq!(percent(5, 0), "100%"); // a total that trails the model's own count
        assert_eq!(percent(3, 1), "100%");
    }

    #[test]
    fn the_built_in_tables_are_consistent() {
        // The compiled-in tables (from contributors.json, or empty without it) hang together.
        for c in CONTRIBUTORS {
            assert!(!c.login.is_empty());
            assert!(c.first_commit <= c.last_commit || c.last_commit.is_empty());
        }
        // Model counts never exceed the commits they're a share of (when the total is known).
        for m in MODELS {
            assert!(TOTAL_COMMITS == 0 || m.commits <= TOTAL_COMMITS, "{m:?}");
        }
    }
}

#[cfg(test)]
mod ui_tests;
