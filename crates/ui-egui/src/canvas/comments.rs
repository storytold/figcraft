//! Comments: pins on the canvas (gathered into clusters when they crowd together; yours can be
//! dragged to another spot or frame), the thread popover (edit and delete your messages, emoji
//! reactions, @mentions, read state, copy link), the new-comment composer, the Comments panel shown
//! in place of the Design panel while the Comment tool is active (search, filter, sort, keyboard
//! navigation) and pins on a presented frame. Every change goes through a `comment.*` command.
//! A new message can carry images and GIFs (picked, pasted or dropped on its composer); a thread
//! shows them as thumbnails that open larger.

use std::collections::BTreeMap;

use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use egui::{Align2, Color32, CornerRadius, Id, Key, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use figcraft_color::{ColorProfile, ImageFilters};
use figcraft_doc::{Attachment, Comment, ImageData, Message, NodeId, mention_ranges};
use figcraft_engine::ToolId;
use figcraft_engine::cmd::comment::{self as cc, Filter, Query, Sort};
use serde_json::{Value, json};

use crate::FigApp;
use crate::i18n::{tr, trf, trn};
use crate::icons::{self, Icon};
use crate::theme::{ACCENT, Tokens, regular, semibold};

const PIN: f32 = 28.0;
const POPOVER_W: f32 = 300.0;
/// Pins whose centres come closer than this (screen points) gather into a cluster.
pub const CLUSTER_R: f32 = 24.0;
/// A press on your pin that moves further than this drags it.
const DRAG_SLOP: f32 = 3.0;
/// The reactions on offer (text emoji).
pub const REACTIONS: [&str; 8] = ["👍", "❤", "😂", "🎉", "👀", "🙏", "🔥", "✅"];
/// Names the @mention picker lists at most.
const MENTION_ROWS: usize = 6;
/// A speech bubble: round on three corners, pointed at its spot.
const BUBBLE: CornerRadius = CornerRadius { nw: 14, ne: 14, se: 14, sw: 0 };

/// Comment UI state.
pub struct CommentUi {
    /// The open thread.
    pub open: Option<u64>,
    /// A new comment being written at a page point.
    pub draft: Option<(f64, f64, String)>,
    /// The draft is about a region: its width and height from the draft's point.
    pub draft_area: Option<[f64; 2]>,
    pub reply: String,
    /// What the panel (and the pins) show, and in what order.
    pub filter: Filter,
    pub sort: Sort,
    pub search: String,
    /// A message being edited: (thread, message index, text).
    pub editing: Option<(u64, usize, String)>,
    pub mention: MentionPick,
    drag: Option<PinDrag>,
    /// Scroll the panel to the open thread (after keyboard navigation).
    scroll_to_open: bool,
    /// The thread whose row the pointer is over in the Comments panel (its area shows).
    pub(crate) panel_hover: Option<u64>,
    /// Images going with the message being written (the draft's, or the open thread's reply).
    pub pending: Vec<Pending>,
    /// The attachment shown larger: its image key and name.
    pub viewing: Option<(String, String)>,
    /// The file (tab) and page the draft or the open thread belongs to ([`follow`](Self::follow));
    /// a thread opened by id is bound on the first frame that shows it.
    place: Option<(u64, NodeId)>,
    /// Counts the composers opened: an image read that finishes later goes only to the one it was
    /// started from, not to a thread elsewhere that has the same id.
    composer: u64,
    /// Images pasted into a composer that the browser is still reading: each paste's number, its
    /// composer, and its size, held from the message's room until the read ends.
    reading: Vec<(u64, Composing, u64)>,
    /// The composer a file pick or drop was started from, and the number of its dialog: it is being
    /// read while that dialog is pending, and is done once it isn't (picked, cancelled or closed).
    picking: Option<(Composing, u64)>,
    /// The number the next such paste gets.
    next_paste: u64,
}

/// A composer as an image read that finishes later checks it: the active file and page, and
/// [`CommentUi::composing`].
type Composing = (Option<(u64, NodeId)>, (u64, Option<u64>, Option<(u64, u64)>));

/// An image pasted into a comment composer's field that the browser is still reading
/// ([`FigApp::image_paste_started`]): it goes back with its read to that composer only
/// ([`FigApp::comment_paste_arrived`]).
#[derive(Debug, PartialEq)]
pub struct CommentPaste {
    id: u64,
    to: Composing,
}

/// An image or GIF waiting to go with the message being written, checked as it was attached
/// ([`cc::attachment_image`]).
#[derive(Clone)]
pub struct Pending {
    pub name: String,
    key: String,
    data: ImageData,
    profile: ColorProfile,
}

impl Default for CommentUi {
    fn default() -> Self {
        Self {
            open: None,
            draft: None,
            draft_area: None,
            reply: String::new(),
            filter: Filter::Open,
            sort: Sort::Date,
            search: String::new(),
            editing: None,
            mention: MentionPick::default(),
            drag: None,
            scroll_to_open: false,
            panel_hover: None,
            pending: Vec::new(),
            viewing: None,
            place: None,
            composer: 0,
            reading: Vec::new(),
            next_paste: 0,
            picking: None,
        }
    }
}

impl CommentUi {
    /// A pin is being pressed or dragged.
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Show a thread (a pin click, a link, the panel, keyboard navigation).
    pub fn show(&mut self, id: u64) {
        if self.open != Some(id) {
            self.reply.clear();
            self.pending.clear();
            self.viewing = None;
            self.place = None;
            self.composer += 1;
        }
        self.open = Some(id);
        self.draft = None;
        self.editing = None;
        self.mention = MentionPick::default();
    }

    /// Close the open thread and the draft.
    pub fn close(&mut self) {
        self.open = None;
        self.draft = None;
        self.editing = None;
        self.mention = MentionPick::default();
        self.pending.clear();
        self.viewing = None;
        self.place = None;
        self.composer += 1;
    }

    /// Keep the draft and the open thread, with the reply and images going with them, on the file
    /// and page they were started on (`here`: the active tab's id and page): elsewhere they are put
    /// away, so nothing is posted to another file or to a thread there that has the same id.
    pub fn follow(&mut self, here: Option<(u64, NodeId)>) {
        if self.open.is_none() && self.draft.is_none() {
            return;
        }
        match self.place {
            None => self.place = here,
            Some(p) if Some(p) != here => self.close(),
            Some(_) => {}
        }
    }

    /// The reply went: the field starts empty, as a new composer (an image still on its way was
    /// for the reply that went, not the next one).
    pub fn replied(&mut self) {
        self.reply.clear();
        self.pending.clear();
        self.composer += 1;
    }

    /// Drop the draft (with the images attached to it), if there is one.
    pub fn discard_draft(&mut self) {
        if self.draft.take().is_some() {
            self.pending.clear();
        }
    }

    /// Which composer the attached images go with: the open thread's reply, or the draft at its point.
    fn composing(&self) -> (u64, Option<u64>, Option<(u64, u64)>) {
        (self.composer, self.open, self.draft.as_ref().map(|(x, y, _)| (x.to_bits(), y.to_bits())))
    }
}

/// The @mention picker: the names it offers for the `@query` being typed in one text field.
#[derive(Clone, Debug, Default)]
pub struct MentionPick {
    field: Option<Id>,
    /// The `@query`'s byte range in the field's text.
    range: (usize, usize),
    names: Vec<String>,
    pub sel: usize,
    /// Dismissed with Escape: (field, where its `@` is).
    dismissed: Option<(Id, usize)>,
}

impl MentionPick {
    /// It offers names (in some field).
    pub fn active(&self) -> bool {
        self.field.is_some() && !self.names.is_empty()
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }
}

/// A pin being pressed: dragged when it's yours and the pointer moves.
#[derive(Clone, Copy, Debug)]
struct PinDrag {
    id: u64,
    from: Pos2,
    /// The pointer's offset from the pin's spot.
    grab: Vec2,
    /// Where the pin's spot is now (screen).
    at: Pos2,
    mine: bool,
    moved: bool,
}

// ---------------------------------------------------------------------------------------------
// Pure helpers (tested in `comments_tests.rs`).

/// The `@query` being typed just before the cursor (`cursor` in chars): its byte range, from the
/// `@` to the cursor. None when the cursor isn't in one (a mention starts the text or follows a
/// non-alphanumeric character, stays on one line and doesn't end in a space).
pub fn mention_query(text: &str, cursor: usize) -> Option<(usize, usize)> {
    let end = text.char_indices().nth(cursor).map_or(text.len(), |(b, _)| b);
    let before = text.get(..end)?;
    let at = before.rfind('@')?;
    let q = before.get(at + 1..)?;
    if q.contains('\n') || q.chars().count() > 40 || q.ends_with(char::is_whitespace) {
        return None;
    }
    let starts = before.get(..at)?.chars().next_back().is_none_or(|c| !c.is_alphanumeric());
    starts.then_some((at, end))
}

/// The people (not `me`) whose name, or a word in it, starts with `query` (any case).
pub fn mention_matches(people: &[String], query: &str, me: &str) -> Vec<String> {
    let q = query.to_lowercase();
    people
        .iter()
        .filter(|n| n.as_str() != me)
        .filter(|n| {
            let l = n.to_lowercase();
            l.starts_with(&q) || l.split_whitespace().any(|w| w.starts_with(&q))
        })
        .take(MENTION_ROWS)
        .cloned()
        .collect()
}

/// Replace the `@query` at `range` with `@name ` and return the cursor after it (chars).
pub fn insert_mention(text: &mut String, range: (usize, usize), name: &str) -> usize {
    let (a, b) = range;
    if a > b || b > text.len() || !text.is_char_boundary(a) || !text.is_char_boundary(b) {
        return text.chars().count();
    }
    let ins = format!("@{name} ");
    text.replace_range(a..b, &ins);
    text.get(..a).map_or(0, |t| t.chars().count()) + ins.chars().count()
}

/// Group points closer than `r` to a group's centre (in order: each joins the first group near
/// enough, else starts one). Returns the groups as indexes.
pub fn cluster(points: &[Pos2], r: f32) -> Vec<Vec<usize>> {
    let mut groups: Vec<(Vec<usize>, Vec2)> = Vec::new();
    for (i, p) in points.iter().enumerate() {
        let near = groups.iter_mut().find(|(g, sum)| (*sum / g.len() as f32).to_pos2().distance(*p) < r);
        match near {
            Some((g, sum)) => {
                g.push(i);
                *sum += p.to_vec2();
            }
            None => groups.push((vec![i], p.to_vec2())),
        }
    }
    groups.into_iter().map(|(g, _)| g).collect()
}

/// A message's text with its @mentions of `people` picked out, wrapped at `width`.
pub fn rich_text(text: &str, people: &[&str], color: Color32, mention_color: Color32, width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let plain = TextFormat { font_id: regular(12.0), color, ..Default::default() };
    let mention = TextFormat { font_id: semibold(12.0), color: mention_color, ..Default::default() };
    let mut at = 0;
    for r in mention_ranges(text, people) {
        job.append(text.get(at..r.start).unwrap_or(""), 0.0, plain.clone());
        job.append(text.get(r.clone()).unwrap_or(""), 0.0, mention.clone());
        at = r.end;
    }
    job.append(text.get(at..).unwrap_or(""), 0.0, plain);
    job.wrap.max_width = width;
    job
}

// ---------------------------------------------------------------------------------------------
// Pins.

/// The user's name (comments are signed with it).
fn me(app: &FigApp) -> String {
    cc::user_name(&app.session)
}

/// Pins are visible with the Comment tool, or when View › Comments is on (Shift+C).
fn visible(app: &FigApp) -> bool {
    app.session.tool.tool == ToolId::Comment
        || app.session.ds().is_ok_and(|ds| ds.view.comments)
        || app.ui.comments.open.is_some()
        || app.ui.comments.draft.is_some()
}

/// A pin: its spot is the bubble's bottom-left corner (screen).
#[derive(Clone, Debug)]
struct Pin {
    id: u64,
    author: String,
    resolved: bool,
    unread: bool,
    mine: bool,
    at: Pos2,
    /// An area comment's region (screen corners, the first at the pin's spot).
    area: Option<[Pos2; 4]>,
}

impl Pin {
    fn of(c: &Comment, me: &str, legacy_user: Option<&str>, at: Pos2) -> Self {
        Pin {
            id: c.id,
            author: c.first.author.clone(),
            resolved: c.resolved,
            unread: c.is_unread(me),
            mine: figcraft_doc::is_user(&c.first.author, me, legacy_user),
            at,
            area: None,
        }
    }
}

/// The current page's pins (those the panel's filter keeps, and the open thread's) in drawing
/// order: oldest first, the open one on top; a dragged pin sits under the pointer.
fn pins(app: &FigApp) -> Vec<Pin> {
    let Ok(ds) = app.session.ds() else { return Vec::new() };
    let me = me(app);
    let legacy = cc::legacy_default(&app.session, &me);
    let cu = &app.ui.comments;
    let q = Query { page: Some(ds.page), filter: cu.filter, ..Query::default() };
    let mut list = cc::query(&ds.doc, &q, &me, legacy);
    list.reverse();
    if let Some(c) = cu.open.and_then(|o| ds.doc.comment(o)).filter(|c| c.page == ds.page && !list.iter().any(|x| x.id == c.id)) {
        list.push(c);
    }
    list.sort_by_key(|c| cu.open == Some(c.id));
    let drag = cu.drag.filter(|d| d.moved);
    list.into_iter()
        .map(|c| {
            let (x, y) = c.position(&ds.doc);
            let spot = app.to_screen(x, y);
            let at = match drag {
                Some(d) if d.id == c.id => d.at,
                _ => spot,
            };
            // A dragged pin takes its area along.
            let area = c.area_corners(&ds.doc).map(|q| q.map(|p| app.to_screen(p.x, p.y) + (at - spot)));
            Pin { area, ..Pin::of(c, &me, legacy, at) }
        })
        .collect()
}

/// What the canvas shows: single pins, and clusters of crowded ones (their threads, spot).
enum Spot {
    One(Pin),
    Many(Vec<u64>, Pos2),
}

/// Pins, crowded ones gathered into clusters (the open and the dragged pin always stand alone, on
/// top).
fn spots(app: &FigApp) -> Vec<Spot> {
    let cu = &app.ui.comments;
    let alone = |p: &Pin| cu.open == Some(p.id) || cu.drag.is_some_and(|d| d.id == p.id);
    let (solo, rest): (Vec<Pin>, Vec<Pin>) = pins(app).into_iter().partition(alone);
    let centres: Vec<Pos2> = rest.iter().map(|p| pin_rect(p.at).center()).collect();
    let mut out: Vec<Spot> = Vec::new();
    for g in cluster(&centres, CLUSTER_R) {
        let members: Vec<&Pin> = g.iter().filter_map(|i| rest.get(*i)).collect();
        match members.as_slice() {
            [one] => out.push(Spot::One((*one).clone())),
            many => {
                let sum = many.iter().fold(Vec2::ZERO, |s, p| s + p.at.to_vec2());
                out.push(Spot::Many(many.iter().map(|p| p.id).collect(), (sum / many.len().max(1) as f32).to_pos2()));
            }
        }
    }
    out.extend(solo.into_iter().map(Spot::One));
    out
}

fn pin_rect(at: Pos2) -> Rect {
    Rect::from_min_max(pos2(at.x, at.y - PIN), pos2(at.x + PIN, at.y))
}

/// A cluster's bubble: wide enough for its count.
fn cluster_rect(at: Pos2, n: usize) -> Rect {
    let digits = n.to_string().len() as f32;
    Rect::from_min_max(pos2(at.x, at.y - PIN), pos2(at.x + PIN + 7.0 * (digits - 1.0), at.y))
}

/// A stable colour per author.
pub fn author_color(name: &str) -> Color32 {
    let h = name.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
    crate::live::people(h as usize)
}

fn avatar(painter: &egui::Painter, center: Pos2, r: f32, name: &str) {
    crate::live::avatar(painter, center, r, name, author_color(name));
}

/// Seconds since `t` (Unix seconds); `None` for unknown or future times.
fn age(t: u64) -> Option<u64> {
    let now = cc::now_secs();
    (t != 0 && now >= t).then(|| now - t)
}

/// "now", "5m", "3h", "2d", or a week count.
pub fn ago(created: u64) -> String {
    let Some(d) = age(created) else { return String::new() };
    match d {
        0..60 => tr("now").into(),
        60..3600 => trf("{n}m", &[("n", &(d / 60))]),
        3600..86_400 => trf("{n}h", &[("n", &(d / 3600))]),
        86_400..604_800 => trf("{n}d", &[("n", &(d / 86_400))]),
        _ => trf("{n}w", &[("n", &(d / 604_800))]),
    }
}

/// "Just now", "5 minutes ago", "Yesterday", "3 weeks ago"…
pub fn ago_long(t: u64) -> String {
    let Some(d) = age(t) else { return String::new() };
    let n = |div: u64| usize::try_from(d / div).unwrap_or(usize::MAX);
    match d {
        0..60 => tr("Just now").into(),
        60..3600 => trn("{n} minutes ago", n(60), &[]),
        3600..86_400 => trn("{n} hours ago", n(3600), &[]),
        86_400..172_800 => tr("Yesterday").into(),
        172_800..604_800 => trn("{n} days ago", n(86_400), &[]),
        604_800..2_592_000 => trn("{n} weeks ago", n(604_800), &[]),
        2_592_000..31_536_000 => trn("{n} months ago", n(2_592_000), &[]),
        _ => trn("{n} years ago", n(31_536_000), &[]),
    }
}

/// One pin: the author's avatar in a bubble (accent when `hot`), a dot when unread, a check when
/// resolved.
fn paint_pin(painter: &egui::Painter, r: Rect, p: &Pin, hot: bool) {
    painter.rect_filled(r.translate(vec2(0.0, 1.0)), BUBBLE, Color32::from_black_alpha(40));
    painter.rect_filled(r, BUBBLE, if hot { ACCENT } else { Color32::WHITE });
    painter.rect_stroke(r, BUBBLE, Stroke::new(1.0, Color32::from_black_alpha(30)), StrokeKind::Inside);
    let fill = if p.resolved { Color32::from_gray(150) } else { author_color(&p.author) };
    painter.circle_filled(r.center(), 11.0, fill);
    painter.text(r.center(), Align2::CENTER_CENTER, figcraft_engine::live::initials(&p.author), semibold(9.0), Color32::WHITE);
    if p.unread {
        let c = r.right_top() + vec2(-2.0, 2.0);
        painter.circle_filled(c, 4.5, Color32::WHITE);
        painter.circle_filled(c, 3.5, ACCENT);
    }
    if p.resolved {
        icons::paint(painter, Rect::from_center_size(r.right_bottom() + vec2(-3.0, -3.0), vec2(10.0, 10.0)), Icon::Check, ACCENT);
    }
}

/// A cluster: a stack of bubbles with the number of threads in it.
fn paint_cluster(painter: &egui::Painter, at: Pos2, n: usize, hot: bool) {
    let r = cluster_rect(at, n);
    let back = r.translate(vec2(3.0, -3.0));
    let edge = Stroke::new(1.0, Color32::from_black_alpha(30));
    painter.rect_filled(back, BUBBLE, Color32::WHITE);
    painter.rect_stroke(back, BUBBLE, edge, StrokeKind::Inside);
    painter.rect_filled(r.translate(vec2(0.0, 1.0)), BUBBLE, Color32::from_black_alpha(40));
    painter.rect_filled(r, BUBBLE, if hot { ACCENT } else { Color32::WHITE });
    painter.rect_stroke(r, BUBBLE, edge, StrokeKind::Inside);
    let inner = r.shrink(3.0);
    painter.rect_filled(inner, CornerRadius::same(11), Color32::from_gray(44));
    painter.text(inner.center(), Align2::CENTER_CENTER, n.to_string(), semibold(11.0), Color32::WHITE);
}

/// An area comment's region (screen corners): a light wash with an accent outline.
fn paint_area(painter: &egui::Painter, corners: [Pos2; 4]) {
    painter.add(egui::Shape::convex_polygon(corners.to_vec(), ACCENT.gamma_multiply(0.08), Stroke::new(1.5, ACCENT)));
}

/// A page box (x0, y0, x1, y1) as screen corners, clockwise from the top-left.
fn box_corners(app: &FigApp, [x0, y0, x1, y1]: [f64; 4]) -> [Pos2; 4] {
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| app.to_screen(x, y))
}

/// The regions that show now (screen corners), with the pointer at `hover`: the one a Comment tool
/// drag is marking out, the draft's, and those of the open thread, the pin under the pointer and
/// the thread under the pointer in the Comments panel (also when its pin is in a cluster).
#[cfg(test)]
pub(crate) fn shown_areas(app: &FigApp, hover: Option<Pos2>) -> Vec<[Pos2; 4]> {
    areas_with(app, &spots(app), hover)
}

/// [`shown_areas`] for the `spots` the canvas draws.
fn areas_with(app: &FigApp, spots: &[Spot], hover: Option<Pos2>) -> Vec<[Pos2; 4]> {
    let cu = &app.ui.comments;
    let mut out = Vec::new();
    if let Some(b) = app.session.tool.overlay.comment_area {
        out.push(box_corners(app, b));
    }
    if let (Some((x, y, _)), Some([w, h])) = (&cu.draft, cu.draft_area) {
        out.push(box_corners(app, [*x, *y, x + w, y + h]));
    }
    let mut shown = Vec::new();
    for spot in spots {
        if let Spot::One(p) = spot
            && let Some(q) = p.area
            && (cu.open == Some(p.id) || hover.is_some_and(|h| pin_rect(p.at).contains(h)))
        {
            out.push(q);
            shown.push(p.id);
        }
    }
    // The panel's row is the thread itself, wherever its pin is drawn.
    if let Some(id) = cu.panel_hover.filter(|i| app.session.tool.tool == ToolId::Comment && !shown.contains(i))
        && let Ok(ds) = app.session.ds()
        && let Some(q) = ds.doc.comment(id).filter(|c| c.page == ds.page).and_then(|c| c.area_corners(&ds.doc))
    {
        out.push(q.map(|p| app.to_screen(p.x, p.y)));
    }
    out
}

/// Draw the pins, clusters and the draft pin.
pub fn draw(app: &FigApp, painter: &egui::Painter) {
    if !visible(app) {
        return;
    }
    let hover = painter.ctx().input(|i| i.pointer.hover_pos());
    let hot = |r: Rect| hover.is_some_and(|h| r.contains(h));
    let spots = spots(app);
    for q in areas_with(app, &spots, hover) {
        paint_area(painter, q);
    }
    for spot in spots {
        match spot {
            Spot::One(p) => {
                let r = pin_rect(p.at);
                paint_pin(painter, r, &p, app.ui.comments.open == Some(p.id) || hot(r));
            }
            Spot::Many(ids, at) => paint_cluster(painter, at, ids.len(), hot(cluster_rect(at, ids.len()))),
        }
    }
    if let Some((x, y, _)) = &app.ui.comments.draft {
        let r = pin_rect(app.to_screen(*x, *y));
        painter.rect_filled(r, BUBBLE, ACCENT);
        painter.circle_filled(r.center(), 3.0, crate::theme::ACCENT_ON);
    }
}

/// Open a thread, or close it when it's the open one.
fn toggle(app: &mut FigApp, id: u64) {
    if app.ui.comments.open == Some(id) {
        app.ui.comments.close();
    } else {
        app.ui.comments.show(id);
    }
}

/// Pointer handling: a pin click opens its thread, dragging your pin moves it (onto the frame
/// under it), a cluster click zooms in until its pins come apart. Returns true when the comments
/// own the pointer.
pub fn input(app: &mut FigApp, ctx: &egui::Context, pos: Pos2) -> bool {
    if !visible(app) {
        app.ui.comments.drag = None;
        return false;
    }
    let (pressed, down) = ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down()));
    if let Some(mut d) = app.ui.comments.drag.take() {
        if down {
            d.moved |= d.mine && (pos - d.from).length() > DRAG_SLOP;
            if d.moved {
                d.at = pos - d.grab;
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            app.ui.comments.drag = Some(d);
        } else if d.moved {
            let p = app.to_page(d.at);
            app.run("comment.move", json!({"id": d.id, "x": p.x, "y": p.y}));
        } else {
            toggle(app, d.id);
        }
        return true;
    }
    for spot in spots(app).iter().rev() {
        match spot {
            Spot::One(p) if pin_rect(p.at).contains(pos) => {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                if pressed {
                    app.ui.comments.drag = Some(PinDrag { id: p.id, from: pos, grab: pos - p.at, at: p.at, mine: p.mine, moved: false });
                }
                return true;
            }
            Spot::Many(ids, at) if cluster_rect(*at, ids.len()).contains(pos) => {
                ctx.set_cursor_icon(egui::CursorIcon::ZoomIn);
                if pressed {
                    app.run("comment.zoom", json!({"ids": ids}));
                }
                return true;
            }
            _ => {}
        }
    }
    // A click elsewhere on the canvas closes an open thread (the Comment tool then starts a draft).
    if pressed && app.ui.comments.open.is_some() {
        app.ui.comments.close();
        return app.session.tool.tool != ToolId::Comment;
    }
    false
}

/// Start a new comment at a page point (the Comment tool's click).
pub fn start_draft(app: &mut FigApp, x: f64, y: f64) {
    start_draft_on(app, x, y, None);
}

/// Start a new comment at a page point, or with `area` (width, height) on the region from that
/// point (the Comment tool's drag).
pub fn start_draft_on(app: &mut FigApp, x: f64, y: f64, area: Option<[f64; 2]>) {
    app.ui.comments.close();
    app.ui.comments.draft = Some((x, y, String::new()));
    app.ui.comments.draft_area = area.filter(|[w, h]| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0);
    app.ui.comments.place = here(app);
}

// ---------------------------------------------------------------------------------------------
// Composer and thread popover.

/// The reply field's id for a thread.
fn reply_id(thread: u64) -> Id {
    Id::unique(("comment_reply", thread))
}

fn set_cursor(ctx: &egui::Context, id: Id, at: usize) {
    let mut st = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    st.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(at))));
    egui::TextEdit::store_state(ctx, id, st);
}

/// Focus a thread's reply field with the cursor at `at` (chars).
pub fn focus_reply(ctx: &egui::Context, thread: u64, at: usize) {
    set_cursor(ctx, reply_id(thread), at);
    ctx.memory_mut(|m| m.request_focus(reply_id(thread)));
}

/// What a composer was asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    Nothing,
    Post,
    /// Pick an image file to attach.
    Attach,
}

/// A text field with a send button: Enter posts (Shift+Enter starts a new line); typing `@` offers
/// the names in `people` (arrows choose, Enter or Tab or a click inserts, Escape dismisses). With
/// `pending` (a new message), the images going with it show above the field, each with a button
/// that takes it off, and an image button asks to attach another; such a message may post with
/// images and no text. While an image for it is still `loading`, it says so and doesn't post.
fn composer(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    hint: &str,
    people: &[String],
    me: &str,
    pick: &mut MentionPick,
    existing_images: bool,
    mut pending: Option<&mut Vec<Pending>>,
    loading: bool,
) -> Ask {
    let t = Tokens::get(ui.ctx());
    let ctx = ui.ctx().clone();
    let mut submit = false;
    let mut attach = false;
    if let Some(list) = pending.as_deref_mut().filter(|l| !l.is_empty()) {
        pending_row(ui, &t, list);
        ui.add_space(6.0);
    }
    if loading {
        ui.label(egui::RichText::new(tr("Loading image…")).font(regular(11.0)).color(t.text_secondary));
        ui.add_space(4.0);
    }
    let has_images = existing_images || pending.as_deref().is_some_and(|l| !l.is_empty());
    // The picker's keys and Enter, before the text field sees them.
    if ui.memory(|m| m.has_focus(id)) {
        if pick.field == Some(id) && pick.active() {
            let n = pick.names.len();
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) {
                pick.sel = (pick.sel + 1) % n;
            }
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) {
                pick.sel = (pick.sel + n - 1) % n;
            }
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                pick.dismissed = Some((id, pick.range.0));
            } else if ui.input_mut(|i| (!i.modifiers.shift && i.consume_key(Modifiers::NONE, Key::Enter)) || i.consume_key(Modifiers::NONE, Key::Tab))
                && let Some(name) = pick.names.get(pick.sel).cloned()
            {
                let at = insert_mention(text, pick.range, &name);
                set_cursor(&ctx, id, at);
            }
        } else if ui.input_mut(|i| !i.modifiers.shift && i.consume_key(Modifiers::NONE, Key::Enter)) {
            submit = true;
        }
    }
    let frame = egui::Frame::NONE.fill(t.field).corner_radius(CornerRadius::same(6)).inner_margin(egui::Margin::symmetric(8, 6));
    let mut cursor = None;
    frame.show(ui, |ui| {
        ui.horizontal(|ui| {
            let out = egui::TextEdit::multiline(text)
                .id(id)
                .hint_text(hint)
                .font(regular(12.0))
                .frame(egui::Frame::NONE)
                .desired_rows(1)
                .desired_width(ui.available_width() - if pending.is_some() { 58.0 } else { 30.0 })
                .show(ui);
            let resp = out.response.response;
            if !resp.has_focus() && !crate::a11y::field_focused(ui.ctx()) {
                resp.request_focus();
            }
            if resp.has_focus() {
                cursor = out.cursor_range.map(|r| r.primary.index.0);
            }
            if pending.is_some() {
                attach = icons::button(ui, Icon::Image, 24.0, false, tr("Attach image or GIF")).clicked();
            }
            let (br, bresp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
            let ready = (!text.trim().is_empty() || has_images) && !loading;
            ui.painter().circle_filled(br.center(), 12.0, if ready { ACCENT } else { t.hover });
            let c = br.center();
            let col = if ready { Color32::WHITE } else { t.icon_secondary };
            ui.painter().line_segment([c + vec2(0.0, 5.0), c + vec2(0.0, -5.0)], Stroke::new(1.6, col));
            ui.painter().line_segment([c + vec2(-4.0, -1.0), c + vec2(0.0, -5.0)], Stroke::new(1.6, col));
            ui.painter().line_segment([c + vec2(4.0, -1.0), c + vec2(0.0, -5.0)], Stroke::new(1.6, col));
            if bresp.on_hover_text(if loading { tr("Loading image…") } else { tr("Post") }).clicked() {
                submit = true;
            }
        });
    });
    // The @mention picker for what's typed now (kept while nothing has the focus: a click on a
    // name takes it from the field for a moment).
    let found = cursor.and_then(|c| mention_query(text, c)).filter(|r| pick.dismissed != Some((id, r.0)));
    let names = found.map(|r| mention_matches(people, text.get(r.0 + 1..r.1).unwrap_or(""), me)).unwrap_or_default();
    let elsewhere = cursor.is_none() && crate::a11y::field_focused(ui.ctx());
    match found {
        Some(r) if !names.is_empty() => {
            if pick.field != Some(id) || pick.range.0 != r.0 {
                pick.sel = 0;
            }
            pick.sel = pick.sel.min(names.len() - 1);
            pick.field = Some(id);
            pick.range = r;
            pick.names = names;
        }
        _ if (cursor.is_some() || elsewhere) && pick.field == Some(id) => {
            pick.field = None;
            pick.names.clear();
        }
        _ => {}
    }
    // Tab inserts the picked name while the picker is open and moves on again when it closes. The
    // TextEdit sets its own filter each pass, so this goes after it.
    if pick.field == Some(id) && pick.active() {
        let keeps = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false };
        ui.memory_mut(|m| {
            if m.has_focus(id) {
                m.set_focus_lock_filter(id, keeps);
            }
        });
    }
    if pick.field == Some(id) && pick.active() {
        ui.add_space(4.0);
        let mut chosen = None;
        for (k, name) in pick.names.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
            if k == pick.sel || resp.hovered() {
                ui.painter().rect_filled(r, CornerRadius::same(5), if k == pick.sel { t.selected_row } else { t.hover });
            }
            avatar(ui.painter(), pos2(r.min.x + 14.0, r.center().y), 9.0, name);
            ui.painter().text(pos2(r.min.x + 30.0, r.center().y), Align2::LEFT_CENTER, name, regular(12.0), t.text);
            if resp.clicked() {
                chosen = Some(name.clone());
            }
        }
        if let Some(name) = chosen {
            let at = insert_mention(text, pick.range, &name);
            set_cursor(&ctx, id, at);
            ctx.memory_mut(|m| m.request_focus(id));
            *pick = MentionPick::default();
        }
    }
    if submit && !loading && (!text.trim().is_empty() || has_images) {
        Ask::Post
    } else if attach {
        Ask::Attach
    } else {
        Ask::Nothing
    }
}

/// The side of an attachment's thumbnail in a thread, and in a composer.
const THUMB: f32 = 72.0;
const PENDING_THUMB: f32 = 44.0;

/// Image `key`'s picture as a texture about `side` points on its longer side, made once per image
/// and size (the renderer's own decode); `None` when it can't be drawn.
pub(crate) fn picture(
    ctx: &egui::Context,
    key: &str,
    data: Option<&ImageData>,
    profile: ColorProfile,
    side: f32,
    frame: (usize, f64),
) -> Option<egui::TextureHandle> {
    type Textures = egui::cache::FramePublisher<Id, egui::TextureHandle>;
    let px = ((side * ctx.pixels_per_point()).ceil() as u32).clamp(1, ctx.input(|i| i.max_texture_side as u32).max(1));
    let id = Id::unique(("comment_attachment_picture", key, px, profile, frame.0));
    let kept = ctx.memory_mut(|m| m.caches.cache::<Textures>().get(&id).cloned());
    let tex = match kept {
        Some(texture) => texture,
        None => {
            let filters = ImageFilters::default();
            let pm = if frame.0 == 0 {
                figcraft_render::images::shown(key, data, &filters, profile, f64::from(px))?
            } else {
                figcraft_render::images::frame_at(key, data, &filters, profile, frame.1)?
            };
            let pm = figcraft_render::images::fit_frame(pm, px)?;
            ctx.load_texture("comment-attachment", crate::render_worker::screen_image(&pm, profile), egui::TextureOptions::LINEAR)
        }
    };
    ctx.memory_mut(|m| m.caches.cache::<Textures>().set(id, tex.clone()));
    Some(tex)
}

/// The part of a `w`×`h` picture a square thumbnail shows: its middle, cut to a square.
pub(crate) fn square_uv(w: f32, h: f32) -> Rect {
    let (w, h) = (w.max(1.0), h.max(1.0));
    let (u, v) = if w > h { ((1.0 - h / w) / 2.0, 0.0) } else { (0.0, (1.0 - w / h) / 2.0) };
    Rect::from_min_max(pos2(u, v), pos2(1.0 - u, 1.0 - v))
}

/// A square thumbnail of `side` at the next place in `ui`; a placeholder when the picture can't be
/// drawn.
fn thumbnail(ui: &mut Ui, t: &Tokens, tex: Option<&egui::TextureHandle>, side: f32, sense: Sense) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(side, side), sense);
    let cr = CornerRadius::same(6);
    match tex {
        Some(tex) => {
            let [w, h] = tex.size();
            egui::Image::new((tex.id(), r.size())).uv(square_uv(w as f32, h as f32)).corner_radius(cr).paint_at(ui, r);
        }
        None => {
            ui.painter().rect_filled(r, cr, t.field);
            icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(20.0, 20.0)), Icon::Image, t.icon_secondary);
        }
    }
    let stroke = if resp.has_focus() { Stroke::new(2.0, ACCENT) } else { Stroke::new(1.0, t.border) };
    ui.painter().rect_stroke(r, cr, stroke, StrokeKind::Inside);
    resp
}

/// An attachment's name as people read it (a pasted image has none).
fn shown_name(name: &str) -> &str {
    if name.is_empty() { tr("Pasted image") } else { name }
}

/// The images going with a new message, each with a button that takes it off.
fn pending_row(ui: &mut Ui, t: &Tokens, list: &mut Vec<Pending>) {
    let ctx = ui.ctx().clone();
    let mut remove = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (i, p) in list.iter().enumerate() {
            let name = shown_name(&p.name);
            let tex = picture(&ctx, &p.key, Some(&p.data), p.profile, PENDING_THUMB, (0, 0.0));
            let resp = thumbnail(ui, t, tex.as_ref(), PENDING_THUMB, Sense::hover());
            crate::a11y::image(&resp, &trf("Attached image {name}", &[("name", &name)]));
            let xr = Rect::from_center_size(resp.rect.right_top() + vec2(-8.0, 8.0), vec2(14.0, 14.0));
            resp.on_hover_text(name);
            let label = trf("Remove image {name}", &[("name", &name)]);
            let x = ui.interact(xr, ui.scope_id().with(("comment_pending_remove", i)), Sense::click());
            ui.painter().circle_filled(xr.center(), 7.0, if x.hovered() { t.text } else { t.text_secondary });
            icons::paint(ui.painter(), xr.shrink(3.0), Icon::Close, t.panel);
            crate::a11y::named_button(&x, &label);
            if x.on_hover_text(label).clicked() {
                remove = Some(i);
            }
        }
    });
    if let Some(i) = remove {
        list.remove(i);
    }
}

/// A message's attachments as thumbnails; the one clicked, to open larger.
fn attachment_row(ui: &mut Ui, cx: &ThreadCtx, m: &Message, indent: f32) -> Option<(String, String)> {
    let t = Tokens::get(ui.ctx());
    let ctx = ui.ctx().clone();
    let mut open = None;
    ui.horizontal_wrapped(|ui| {
        ui.add_space(indent);
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for a in &m.attachments {
            let name = shown_name(&a.name);
            let tex = picture(&ctx, &a.image, cx.images.get(&a.image), cx.profile, THUMB, (0, 0.0));
            let resp = thumbnail(ui, &t, tex.as_ref(), THUMB, Sense::click());
            crate::a11y::named_button(&resp, &trf("Open image {name}", &[("name", &name)]));
            if resp.on_hover_text(name).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                open = Some((a.image.clone(), a.name.clone()));
            }
        }
    });
    open
}

/// The open attachment, larger, over the window (an animated GIF plays): its name and a close
/// button above it. Escape, the button or a click outside closes it.
fn viewer(app: &mut FigApp, ctx: &egui::Context) {
    let Some((key, name)) = app.ui.comments.viewing.clone() else { return };
    let Ok(doc) = app.session.doc() else { return };
    let (data, profile) = (doc.images.get(&key).cloned(), doc.color_profile);
    let t = Tokens::get(ctx);
    let room = (ctx.content_rect().size() * 0.8 - vec2(0.0, 40.0)).max(vec2(1.0, 1.0));
    let (w, h) = data.as_ref().map_or((320.0, 240.0), |d| (d.width.max(1) as f32, d.height.max(1) as f32));
    let size = vec2(w, h) * (room.x / w).min(room.y / h);
    let filters = ImageFilters::default();
    // An animated GIF's frame for now, and when the next one is due.
    let now = ctx.input(|i| i.time);
    let (frame, next) = figcraft_render::images::animation(&key, data.as_ref(), &filters, profile).map_or((0, f64::INFINITY), |a| a.at(now));
    let tex = picture(ctx, &key, data.as_ref(), profile, size.x.max(size.y), (frame, now));
    if next.is_finite() {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(next.max(0.01)));
    }
    let name = shown_name(&name).to_string();
    let mut close = false;
    let modal = egui::Modal::new(Id::unique("comment_attachment_view")).frame(popover_frame(&t)).show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(&name).font(semibold(12.0)).color(t.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = icons::button(ui, Icon::Close, 24.0, false, tr("Close")).clicked();
            });
        });
        ui.add_space(8.0);
        let (r, resp) = ui.allocate_exact_size(size, Sense::hover());
        crate::a11y::image(&resp, &trf("Attached image {name}", &[("name", &name)]));
        match &tex {
            Some(tex) => {
                ui.painter().image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            None => {
                ui.painter().rect_filled(r, CornerRadius::same(6), t.field);
                ui.painter().text(r.center(), Align2::CENTER_CENTER, tr("This image can't be shown"), regular(12.0), t.text_secondary);
            }
        }
    });
    if close || modal.should_close() {
        app.ui.comments.viewing = None;
    }
}

/// Check file `bytes` (named `name`; empty for a pasted image) as an attachment and add it to the
/// message being written, or say why it can't go.
fn attach(app: &mut FigApp, name: String, bytes: Vec<u8>) {
    if app.ui.comments.pending.len() >= Attachment::MAX_PER_MESSAGE {
        app.toast(trf("At most {count} images go with one message", &[("count", &Attachment::MAX_PER_MESSAGE)]));
        return;
    }
    let profile = app.session.doc().map(|d| d.color_profile).unwrap_or_default();
    match cc::attachment_image(shown_name(&name), bytes) {
        Ok((_, data)) if data.byte_len() + app.ui.comments.pending.iter().map(|p| p.data.byte_len()).sum::<u64>() > Attachment::MAX_BYTES => {
            app.toast(trf("The images in one message may total at most {size} MB", &[("size", &(Attachment::MAX_BYTES >> 20))]));
        }
        Ok((key, data)) => app.ui.comments.pending.push(Pending { name, key, data, profile }),
        Err(why) => app.toast(why),
    }
}

/// Whether another file is still being picked or read (for a comment or anything else): a pick or
/// drop can't start until it has, and the person is told so.
fn busy_reading(app: &mut FigApp) -> bool {
    if app.pending_dialog_id().is_none() {
        return false;
    }
    app.toast(tr("Another file is still being opened: try again when it has finished"));
    true
}

/// The file pick or drop just started for composer `to`: its message waits for that dialog
/// ([`loading`]) until it settles.
fn started_reading(app: &mut FigApp, to: Composing) {
    app.ui.comments.picking = app.pending_dialog_id().map(|id| (to, id));
}

/// Whether an image for the composer being written in is still being read: a browser paste, or the
/// file pick or drop started from it while its dialog is pending. Its message doesn't post until it
/// has come (or couldn't be read).
fn loading(app: &FigApp) -> bool {
    let to = composing_here(app);
    let cu = &app.ui.comments;
    cu.reading.iter().any(|r| r.1 == to) || cu.picking.is_some_and(|(c, id)| c == to && app.pending_dialog_id() == Some(id))
}

/// Ask for an image file to attach to the message being written (still that message's when the
/// pick comes back, or it is left out).
fn pick_image(app: &mut FigApp) {
    if busy_reading(app) {
        return;
    }
    let composing = app.ui.comments.composing();
    let to = composing_here(app);
    // What the message's images may still add up to: a browser refuses a larger file before reading it.
    let left = Attachment::MAX_BYTES.saturating_sub(app.ui.comments.pending.iter().map(|p| p.data.byte_len()).sum::<u64>());
    app.pick_file_at_most(tr("Attach image or GIF"), &crate::colorpicker::IMAGE_FILES, true, Some(left), move |app, file| {
        if app.ui.comments.composing() != composing {
            return;
        }
        let name = match (file["name"].as_str(), file["path"].as_str()) {
            (Some(n), _) => n.to_string(),
            (None, Some(p)) => std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            _ => String::new(),
        };
        match cc::attachment_bytes(&file, shown_name(&name)) {
            Ok(bytes) => attach(app, name, bytes),
            Err(why) => app.toast(why),
        }
    });
    started_reading(app, to);
}

/// Images pasted into the composer field `field`, or dropped on its popover `area`, go with the
/// message being written.
fn take_images(app: &mut FigApp, ctx: &egui::Context, field: Id, area: Rect) {
    // A browser's image read that ends (an image paste event without pixels) wasn't pasted here: one
    // pasted into a composer goes back to it by itself (`FigApp::comment_paste_arrived`).
    let browser = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::PasteImage(img) if img.pixels.is_empty())));
    // A control-channel frame never reads the person's clipboard.
    if !browser
        && ctx.memory(|m| m.has_focus(field))
        && !app.control_synthetic
        && ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_) | egui::Event::PasteImage(_)) || crate::menus::is_paste_key(e)))
    {
        if let Some(path) = app.services.clipboard_image_file() {
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            match figcraft_engine::file_access::read_capped(&path, Attachment::MAX_BYTES) {
                Ok(bytes) => attach(app, name, bytes),
                Err(e) => app.toast(e.to_string()),
            }
        } else if let Some(bytes) = app
            .services
            .clipboard_get_png()
            .or_else(|| {
                // The desktop event carries pixels.
                let img = ctx.input(|i| {
                    i.events.iter().find_map(|e| match e {
                        egui::Event::PasteImage(img) if !img.pixels.is_empty() => Some(img.clone()),
                        _ => None,
                    })
                })?;
                let rgba = img.pixels.iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
                crate::menus::encode_png(image::RgbaImage::from_raw(img.width().try_into().ok()?, img.height().try_into().ok()?, rgba)?)
            })
            .or_else(|| crate::menus::encoded_clipboard_image(app))
        {
            attach(app, String::new(), bytes);
        }
    }
    take_drop(app, ctx, area);
}

/// The composer being written in, as an image read that finishes later checks it.
fn composing_here(app: &FigApp) -> Composing {
    (here(app), app.ui.comments.composing())
}

impl FigApp {
    /// The browser is about to read the image file `name` of `size` bytes pasted into the page.
    /// `None`: it wasn't pasted into a comment composer's field, an ordinary image paste. Pasted
    /// into one, it is that composer's: `Ok` to read it, then hand the read back with what this
    /// returns to [`comment_paste_arrived`](Self::comment_paste_arrived); its size is held from the
    /// message's room until then. `Err` (why) without reading it, when the message hasn't room for
    /// it besides its images and the pastes into it still being read.
    pub fn image_paste_started(&mut self, name: &str, size: f64) -> Option<Result<CommentPaste, String>> {
        let cu = &self.ui.comments;
        let field = if cu.draft.is_some() { Some(Id::unique("comment_draft_text")) } else { cu.open.map(reply_id) };
        if !field.is_some_and(|f| self.ui_context.as_ref().is_some_and(|ctx| ctx.memory(|m| m.has_focus(f)))) {
            return None;
        }
        let to = composing_here(self);
        let cu = &mut self.ui.comments;
        let held = cu.pending.iter().map(|p| p.data.byte_len()).sum::<u64>() + cu.reading.iter().filter(|r| r.1 == to).map(|r| r.2).sum::<u64>();
        if let Err(why) = crate::browser_fits(name, size, Attachment::MAX_BYTES.saturating_sub(held)) {
            return Some(Err(why));
        }
        let id = cu.next_paste;
        cu.next_paste += 1;
        // `browser_fits` passed: `size` is a whole number of bytes, at most the room.
        cu.reading.push((id, to, size as u64));
        Some(Ok(CommentPaste { id, to }))
    }

    /// The image pasted into a comment composer ([`image_paste_started`](Self::image_paste_started))
    /// was read (or couldn't be, saying why): it goes with that composer's message, if the composer
    /// is still the one it was pasted in. Otherwise (the message went, the composer closed or
    /// changed) it is dropped, and never pasted anywhere else.
    pub fn comment_paste_arrived(&mut self, paste: CommentPaste, read: Result<Vec<u8>, String>) {
        self.ui.comments.reading.retain(|r| r.0 != paste.id);
        if paste.to != composing_here(self) {
            return;
        }
        match read {
            Ok(bytes) => attach(self, String::new(), bytes),
            Err(why) => self.toast(why),
        }
    }
}

/// Claim image drops over the open composer before the canvas handles other files.
pub(super) fn take_composer_drop(app: &mut FigApp, ctx: &egui::Context) {
    if ctx.input(|i| i.raw.dropped_files.is_empty()) {
        return;
    }
    app.ui.comments.follow(here(app));
    let composer = if app.ui.comments.draft.is_some() {
        "comment_draft"
    } else if app.ui.comments.open.is_some() {
        "comment_thread"
    } else {
        return;
    };
    if let Some(area) = ctx.memory(|m| m.area_rect(Id::unique(composer))) {
        take_drop(app, ctx, area);
    }
}

fn take_drop(app: &mut FigApp, ctx: &egui::Context, area: Rect) {
    use crate::services::Picked;
    let files = crate::open::take_dropped(ctx, area, &crate::colorpicker::IMAGE_FILES);
    if files.is_empty() {
        return;
    }
    // Taken off the drop either way, so they aren't placed on the canvas under the composer.
    if busy_reading(app) {
        return;
    }
    if app.ui.comments.pending.len() + files.len() > Attachment::MAX_PER_MESSAGE {
        app.toast(trf("At most {count} images go with one message", &[("count", &Attachment::MAX_PER_MESSAGE)]));
        return;
    }
    let composing = app.ui.comments.composing();
    let to = composing_here(app);
    app.start_pick(
        move |_| {
            Box::pin(async move {
                let mut results = Vec::new();
                let mut remaining = Attachment::MAX_BYTES;
                for file in files {
                    let path = file.path();
                    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    #[cfg(target_arch = "wasm32")]
                    if file.web_file().is_some_and(|f| f.size() > remaining as f64) {
                        results.push(Err(trf("The images in one message may total at most {size} MB", &[("size", &(Attachment::MAX_BYTES >> 20))])));
                        continue;
                    }
                    let bytes = if path.is_absolute() {
                        figcraft_engine::file_access::read_capped(path, remaining).map_err(|e| e.to_string())
                    } else {
                        crate::dropped_bytes(&file, &name).await
                    };
                    results.push(bytes.and_then(|bytes| {
                        remaining = remaining.checked_sub(bytes.len() as u64).ok_or_else(|| {
                            trf("The images in one message may total at most {size} MB", &[("size", &(Attachment::MAX_BYTES >> 20))])
                        })?;
                        Ok((name, bytes))
                    }));
                }
                Some(Picked::Several(results))
            })
        },
        true,
        move |app, picked| {
            if app.ui.comments.composing() == composing
                && let Picked::Several(files) = picked
            {
                for file in files {
                    match file {
                        Ok((name, bytes)) => attach(app, name, bytes),
                        Err(why) => app.toast(why),
                    }
                }
            }
        },
    );
    started_reading(app, to);
}

/// `{data, name}` for each image going with the message being written, as `comment.add` and
/// `comment.reply` take them.
fn pending_params(list: &[Pending]) -> Vec<Value> {
    use base64::Engine as _;
    list.iter()
        .filter_map(|p| Some(json!({"data": base64::engine::general_purpose::STANDARD.encode(p.data.bytes()?.as_slice()), "name": p.name})))
        .collect()
}

/// What the thread popover asked for.
enum Act {
    Close,
    Run(&'static str, Value),
    CopyLink,
    CopyForAi,
    MarkUnread,
    Edit(usize, String),
    /// Open an attachment larger: its image key and name.
    View(String, String),
    Attach,
}

/// `{id, reply?}` naming a message of a thread (index 0: the first message).
fn message_params(thread: u64, index: usize) -> Value {
    match index.checked_sub(1) {
        Some(r) => json!({"id": thread, "reply": r}),
        None => json!({"id": thread}),
    }
}

/// A small icon button drawn only while `show` (its message is hovered or its menu is open).
fn hover_button(ui: &mut Ui, id: Id, icon: Icon, show: bool, tip: &str) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
    let resp = ui.interact(r, id, Sense::click());
    if !show {
        return resp;
    }
    if resp.hovered() {
        ui.painter().rect_filled(r, CornerRadius::same(4), t.hover);
    }
    icons::paint(ui.painter(), r.shrink(2.0), icon, t.icon_secondary);
    resp.on_hover_text(tip)
}

/// A message's author, with a small "Agent" label when an AI agent wrote it.
fn author_name(ui: &mut Ui, t: &Tokens, m: &Message) {
    ui.label(egui::RichText::new(&m.author).font(semibold(12.0)).color(t.text));
    if !m.agent {
        return;
    }
    let galley = ui.painter().layout_no_wrap(tr("Agent").to_string(), semibold(10.0), t.text_secondary);
    let (r, resp) = ui.allocate_exact_size(galley.size() + vec2(8.0, 2.0), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, tr("Agent")));
    ui.painter().rect_filled(r, CornerRadius::same(4), t.hover);
    ui.painter().galley(r.center() - galley.size() / 2.0, galley, t.text_secondary);
}

/// What every message of a thread needs to know.
struct ThreadCtx<'a> {
    c: &'a Comment,
    me: &'a str,
    people: &'a [String],
    /// The images its messages attach, by key, and the colour space they show in.
    images: &'a BTreeMap<String, ImageData>,
    profile: ColorProfile,
}

/// One message: author, time, its buttons on hover (react; edit and delete when it's yours), the
/// text (or its editor) and the reactions.
fn message(
    ui: &mut Ui,
    cx: &ThreadCtx,
    i: usize,
    m: &Message,
    editing: &mut Option<(u64, usize, String)>,
    pick: &mut MentionPick,
    act: &mut Option<Act>,
) {
    let t = Tokens::get(ui.ctx());
    let ctx = ui.ctx().clone();
    let id = cx.c.id;
    let hover_key = Id::unique(("comment_msg_hover", id, i));
    let hovered = ctx.data(|d| d.get_temp::<bool>(hover_key)).unwrap_or(false);
    let indent = 36.0;
    let block = ui.scope(|ui| {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::hover());
            avatar(ui.painter(), r.center(), 12.0, &m.author);
            ui.add_space(4.0);
            author_name(ui, &t, m);
            let when = if m.edited > 0 { trf("{when} · edited", &[("when", &ago(m.created))]) } else { ago(m.created) };
            ui.label(egui::RichText::new(when).font(regular(11.0)).color(t.text_tertiary));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if m.author == cx.me {
                    let menu = Id::unique(("comment_msg_more_menu", id, i));
                    let more = hover_button(
                        ui,
                        Id::unique(("comment_msg_more", id, i)),
                        Icon::Dots,
                        hovered || egui::Popup::is_id_open(&ctx, menu),
                        tr("More"),
                    );
                    crate::right::menu_popup(&more).id(menu).show(|ui| {
                        if crate::right::menu_item(ui, tr("Edit"), "") {
                            *act = Some(Act::Edit(i, m.text.clone()));
                            ui.close();
                        }
                        if crate::right::menu_item(ui, if i == 0 { tr("Delete thread") } else { tr("Delete") }, "") {
                            *act = Some(Act::Run("comment.delete", message_params(id, i)));
                            ui.close();
                        }
                    });
                }
                let menu = Id::unique(("comment_msg_react_menu", id, i));
                let react = hover_button(
                    ui,
                    Id::unique(("comment_msg_react", id, i)),
                    Icon::Reaction,
                    hovered || egui::Popup::is_id_open(&ctx, menu),
                    tr("Add reaction"),
                );
                crate::right::menu_popup(&react).id(menu).show(|ui| {
                    ui.horizontal(|ui| {
                        for e in REACTIONS {
                            let on = m.reacted(e, cx.me);
                            let (r, resp) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
                            if on || resp.hovered() {
                                ui.painter().rect_filled(r, CornerRadius::same(6), if on { t.selected_row } else { t.hover });
                            }
                            ui.painter().text(r.center(), Align2::CENTER_CENTER, e, regular(16.0), t.text);
                            if resp.clicked() {
                                let mut p = message_params(id, i);
                                p["emoji"] = json!(e);
                                *act = Some(Act::Run("comment.react", p));
                                ui.close();
                            }
                        }
                    });
                });
            });
        });
        match editing.as_mut().filter(|e| e.0 == id && e.1 == i) {
            Some((_, _, text)) => {
                ui.horizontal(|ui| {
                    ui.add_space(indent);
                    ui.vertical(|ui| {
                        if composer(
                            ui,
                            Id::unique(("comment_edit", id, i)),
                            text,
                            tr("Edit comment"),
                            cx.people,
                            cx.me,
                            pick,
                            !m.attachments.is_empty(),
                            None,
                            false,
                        ) == Ask::Post
                        {
                            let mut p = message_params(id, i);
                            p["text"] = json!(text.trim());
                            *act = Some(Act::Run("comment.edit", p));
                        }
                        ui.label(egui::RichText::new(tr("Enter to save · Esc to cancel")).font(regular(10.5)).color(t.text_tertiary));
                    });
                });
            }
            None => {
                ui.horizontal(|ui| {
                    ui.add_space(indent);
                    let mut names: Vec<&str> = cx.people.iter().map(String::as_str).collect();
                    names.push(cx.me);
                    ui.add(egui::Label::new(rich_text(&m.text, &names, t.text, t.accent_text, ui.available_width())).wrap());
                });
            }
        }
        if !m.attachments.is_empty() {
            ui.add_space(4.0);
            if let Some((key, name)) = attachment_row(ui, cx, m, indent) {
                *act = Some(Act::View(key, name));
            }
        }
        if !m.reactions.is_empty() {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_space(indent);
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                for r in &m.reactions {
                    let on = r.users.iter().any(|u| u == cx.me);
                    // The emoji a size up from its count.
                    let mut job = LayoutJob::default();
                    job.append(
                        &r.emoji,
                        0.0,
                        TextFormat { font_id: regular(14.0), color: t.text, valign: egui::Align::Center, ..Default::default() },
                    );
                    job.append(
                        &r.users.len().to_string(),
                        4.0,
                        TextFormat { font_id: regular(11.5), color: t.text, valign: egui::Align::Center, ..Default::default() },
                    );
                    let galley = ui.painter().layout_job(job);
                    let (rect, resp) = ui.allocate_exact_size(galley.size() + vec2(14.0, 6.0), Sense::click());
                    let cr = CornerRadius::same((rect.height() / 2.0) as u8);
                    ui.painter().rect_filled(
                        rect,
                        cr,
                        if on {
                            t.selected_row
                        } else if resp.hovered() {
                            t.hover
                        } else {
                            t.field
                        },
                    );
                    if on {
                        ui.painter().rect_stroke(rect, cr, Stroke::new(1.0, ACCENT), StrokeKind::Inside);
                    }
                    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, t.text);
                    if resp.on_hover_text(r.users.join(", ")).clicked() {
                        let mut p = message_params(id, i);
                        p["emoji"] = json!(r.emoji);
                        *act = Some(Act::Run("comment.react", p));
                    }
                }
            });
        }
        ui.add_space(8.0);
    });
    ctx.data_mut(|d| d.insert_temp(hover_key, block.response.contains_pointer()));
}

/// The popover's place next to a pin's spot, inside `bounds`.
fn popover_pos(anchor: Pos2, bounds: Rect) -> Pos2 {
    let mut p = anchor + vec2(PIN + 8.0, -PIN);
    if p.x + POPOVER_W > bounds.max.x - 8.0 {
        p.x = (anchor.x - POPOVER_W - 8.0).max(bounds.min.x + 8.0);
    }
    p.y = p.y.clamp(bounds.min.y + 8.0, (bounds.max.y - 200.0).max(bounds.min.y + 8.0));
    p
}

/// Where the presenter's popovers go: beside the side panels in the player's room, or over the
/// whole `window` when that room is narrower than a popover (a small window).
pub(crate) fn popover_bounds(player: Rect, window: Rect) -> Rect {
    if player.width() >= POPOVER_W + 16.0 { player } else { window }
}

fn popover_frame(t: &Tokens) -> egui::Frame {
    egui::Frame::NONE
        .fill(t.panel)
        .stroke(Stroke::new(1.0, t.border))
        .corner_radius(CornerRadius::same(12))
        .shadow(egui::epaint::Shadow { offset: [0, 4], blur: 16, spread: 0, color: Color32::from_black_alpha(40) })
        .inner_margin(egui::Margin::same(12))
}

/// Escape: ends an edit, else closes the open thread or the draft (an open @mention picker takes
/// it first). True when they closed.
fn escape(app: &mut FigApp, ctx: &egui::Context) -> bool {
    let cu = &mut app.ui.comments;
    if (cu.open.is_none() && cu.draft.is_none()) || cu.mention.active() || !ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        return false;
    }
    // An attachment shown larger closes first.
    if cu.viewing.take().is_some() || cu.editing.take().is_some() {
        return false;
    }
    cu.close();
    true
}

/// The draft's composer next to its pin at `at` (screen), kept inside `bounds`; posting adds the
/// comment (on `page` when given, else the current one) and shows its thread. The editor and the
/// presenter both draw it here.
///
/// `target` is the page and the presented frame when called from the presenter: the comment then
/// anchors within that frame. A comment that fails to post leaves the draft and its text.
fn draft_composer(app: &mut FigApp, ctx: &egui::Context, at: Pos2, bounds: Rect, target: Option<(NodeId, NodeId)>) {
    let Some((x, y, mut text)) = app.ui.comments.draft.clone() else { return };
    let t = Tokens::get(ctx);
    let people = app.session.doc().map(|d| d.comment_people()).unwrap_or_default();
    let me = me(app);
    let mut pick = std::mem::take(&mut app.ui.comments.mention);
    let mut pending = std::mem::take(&mut app.ui.comments.pending);
    let field = Id::unique("comment_draft_text");
    let reading = loading(app);
    let mut ask = Ask::Nothing;
    let area = egui::Area::new(Id::unique("comment_draft")).order(egui::Order::Foreground).fixed_pos(popover_pos(at, bounds)).show(ctx, |ui| {
        popover_frame(&t).show(ui, |ui| {
            ui.set_width(POPOVER_W - 24.0);
            ask = composer(ui, field, &mut text, tr("Add a comment"), &people, &me, &mut pick, false, Some(&mut pending), reading);
        });
    });
    app.ui.comments.mention = pick;
    app.ui.comments.pending = pending;
    take_images(app, ctx, field, area.response.rect);
    if ask == Ask::Attach {
        pick_image(app);
    }
    // Checked again after the images dropped this frame: one that is still being read keeps the
    // comment waiting for it.
    if ask == Ask::Post && !loading(app) {
        let mut params = json!({"x": x, "y": y, "text": text.trim(), "anchor": true});
        if !app.ui.comments.pending.is_empty() {
            params["attachments"] = json!(pending_params(&app.ui.comments.pending));
        }
        if let (Some((page, frame)), Some(o)) = (target, params.as_object_mut()) {
            o.insert("page".into(), json!(page));
            o.insert("within".into(), json!(frame));
        }
        if let (Some([w, h]), Some(o)) = (app.ui.comments.draft_area, params.as_object_mut()) {
            o.insert("width".into(), json!(w));
            o.insert("height".into(), json!(h));
        }
        if let Some(r) = app.run("comment.add", params) {
            app.ui.comments.draft = None;
            if let Some(id) = r.get("id").and_then(Value::as_u64) {
                app.ui.comments.show(id);
            }
        } else if let Some(d) = &mut app.ui.comments.draft {
            d.2 = text;
        }
    } else if let Some(d) = &mut app.ui.comments.draft {
        d.2 = text;
    }
}

/// The active tab and its page, which the canvas's draft and open thread belong to.
fn here(app: &FigApp) -> Option<(u64, NodeId)> {
    app.session.ds().ok().map(|ds| (ds.uid, ds.page))
}

/// The thread popover and the draft composer, floating next to their pins on the canvas.
pub fn popovers(app: &mut FigApp, ctx: &egui::Context) {
    app.ui.comments.follow(here(app));
    if escape(app, ctx) {
        return;
    }
    let canvas = app.canvas.rect;
    if let Some((x, y, _)) = app.ui.comments.draft {
        draft_composer(app, ctx, app.to_screen(x, y), canvas, None);
        return;
    }
    let Some(open) = app.ui.comments.open else { return };
    let Some(pin) = pins(app).into_iter().find(|p| p.id == open) else {
        app.ui.comments.close();
        return;
    };
    thread(app, ctx, open, pin.at, canvas);
}

/// A thread's popover next to the spot `anchor` (screen), kept inside `bounds`: its messages and a
/// reply field. Showing it reads the thread.
pub fn thread(app: &mut FigApp, ctx: &egui::Context, id: u64, anchor: Pos2, bounds: Rect) {
    let t = Tokens::get(ctx);
    let Ok(ds) = app.session.ds() else { return };
    let previewing = ds.preview.is_some();
    let Some(c) = ds.doc.comment(id).cloned() else {
        app.ui.comments.close();
        return;
    };
    let people = ds.doc.comment_people();
    let me = me(app);
    if c.is_unread(&me) && !previewing {
        app.run("comment.markRead", json!({"id": id}));
    }
    let Ok(doc) = app.session.doc() else { return };
    let mut reply = std::mem::take(&mut app.ui.comments.reply);
    let mut editing = app.ui.comments.editing.take().filter(|e| e.0 == id && c.message(e.1).is_some());
    let mut pick = std::mem::take(&mut app.ui.comments.mention);
    let mut pending = std::mem::take(&mut app.ui.comments.pending);
    let mut act: Option<Act> = None;
    let mut post = false;
    let reading = loading(app);
    let cx = ThreadCtx { c: &c, me: &me, people: &people, images: &doc.images, profile: doc.color_profile };
    let area = egui::Area::new(Id::unique("comment_thread")).order(egui::Order::Foreground).fixed_pos(popover_pos(anchor, bounds)).show(ctx, |ui| {
        popover_frame(&t).show(ui, |ui| {
            ui.set_width(POPOVER_W - 24.0);
            // Header: resolve, more, close.
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(tr("Comment")).font(semibold(12.0)).color(t.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icons::button(ui, Icon::Close, 24.0, false, tr("Close")).clicked() {
                        act = Some(Act::Close);
                    }
                    let more = icons::button(ui, Icon::Dots, 24.0, false, tr("More"));
                    crate::right::menu_popup(&more).show(|ui| {
                        if crate::right::menu_item(ui, tr("Mark as unread"), "") {
                            act = Some(Act::MarkUnread);
                            ui.close();
                        }
                        if crate::right::menu_item(ui, tr("Copy link"), "") {
                            act = Some(Act::CopyLink);
                            ui.close();
                        }
                        if crate::right::menu_item(ui, tr("Copy for AI"), "") {
                            act = Some(Act::CopyForAi);
                            ui.close();
                        }
                        if crate::right::menu_item(ui, if c.resolved { tr("Mark as unresolved") } else { tr("Mark as resolved") }, "") {
                            act = Some(Act::Run("comment.resolve", json!({"id": id, "resolved": !c.resolved})));
                            ui.close();
                        }
                        if c.first.author == me && crate::right::menu_item(ui, tr("Delete thread"), "") {
                            act = Some(Act::Run("comment.delete", json!({"id": id})));
                            ui.close();
                        }
                    });
                    let tip = if c.resolved { tr("Unresolve") } else { tr("Resolve") };
                    if icons::button(ui, Icon::Check, 24.0, c.resolved, tip).clicked() {
                        act = Some(Act::Run("comment.resolve", json!({"id": id, "resolved": !c.resolved})));
                    }
                });
            });
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (i, m) in c.messages().enumerate() {
                    message(ui, &cx, i, m, &mut editing, &mut pick, &mut act);
                }
            });
            match composer(ui, reply_id(id), &mut reply, tr("Reply"), &people, &me, &mut pick, false, Some(&mut pending), reading) {
                Ask::Post => post = true,
                Ask::Attach => act = Some(Act::Attach),
                Ask::Nothing => {}
            }
        });
    });
    app.ui.comments.reply = reply;
    app.ui.comments.editing = editing;
    app.ui.comments.mention = pick;
    app.ui.comments.pending = pending;
    take_images(app, ctx, reply_id(id), area.response.rect);
    // Built after the images pasted or dropped this frame: one that comes with the key that sends
    // the reply goes with it, and one still being read keeps the reply waiting for it.
    if post && !loading(app) {
        let cu = &app.ui.comments;
        let mut p = json!({"id": id, "text": cu.reply.trim()});
        if !cu.pending.is_empty() {
            p["attachments"] = json!(pending_params(&cu.pending));
        }
        act = Some(Act::Run("comment.reply", p));
    }
    match act {
        Some(Act::Close) => app.ui.comments.close(),
        Some(Act::View(key, name)) => app.ui.comments.viewing = Some((key, name)),
        Some(Act::Attach) => pick_image(app),
        Some(Act::Edit(i, text)) => {
            app.ui.comments.editing = Some((id, i, text));
            app.ui.comments.mention = MentionPick::default();
        }
        Some(Act::CopyLink) => {
            if let Some(link) = app.run("comment.link", json!({"id": id})).and_then(|v| v.get("link").and_then(Value::as_str).map(str::to_string)) {
                app.clipboard_set_text(&link);
                app.toast(tr("Link copied"));
            }
        }
        Some(Act::CopyForAi) => copy_for_ai(app, Some(id)),
        // It closes: an open thread reads itself again.
        Some(Act::MarkUnread) => {
            if app.run("comment.markRead", json!({"id": id, "read": false})).is_some() {
                app.ui.comments.close();
            }
        }
        Some(Act::Run(cmd, p)) => {
            let thread_deleted = cmd == "comment.delete" && p.get("reply").is_none();
            if app.run(cmd, p).is_some() {
                match cmd {
                    "comment.reply" => app.ui.comments.replied(),
                    "comment.edit" => {
                        app.ui.comments.editing = None;
                        app.ui.comments.mention = MentionPick::default();
                    }
                    _ if thread_deleted => app.ui.comments.close(),
                    _ => {}
                }
            }
        }
        None => {}
    }
    viewer(app, ctx);
}

// ---------------------------------------------------------------------------------------------
// The Comments panel and keyboard navigation.

/// `comment.next` params for the panel's list (every page, its filter, sort and search).
fn panel_params(cu: &CommentUi, dir: i32) -> Value {
    json!({"id": cu.open, "dir": dir, "page": "all", "filter": cu.filter.id(), "sort": cu.sort.id(), "query": cu.search})
}

/// Open the next (`dir` 1) or previous (-1) thread in the panel's list, bring it into view and
/// put the keyboard in its reply field (where the arrows go on stepping while it's empty).
pub fn step(app: &mut FigApp, ctx: &egui::Context, dir: i32) -> Option<Value> {
    let p = panel_params(&app.ui.comments, dir);
    let r = app.session.execute("comment.next", &p).ok();
    app.handle_ui_requests();
    if r.is_some()
        && let Some(open) = app.ui.comments.open
    {
        app.ui.comments.scroll_to_open = true;
        ctx.memory_mut(|m| m.request_focus(reply_id(open)));
    }
    r
}

/// Up and Down step through the panel's threads while the Comment tool is active and nothing is
/// being typed (an empty reply field doesn't count).
pub fn keys(app: &mut FigApp, ctx: &egui::Context) {
    let cu = &app.ui.comments;
    if app.session.tool.tool != ToolId::Comment || cu.draft.is_some() || cu.editing.is_some() || cu.mention.active() {
        return;
    }
    let free = match ctx.memory(|m| m.focused()).filter(|_| crate::a11y::field_focused(ctx)) {
        None => true,
        Some(f) => cu.open.is_some_and(|o| f == reply_id(o)) && cu.reply.is_empty(),
    };
    if !free {
        return;
    }
    for (key, dir) in [(Key::ArrowDown, 1), (Key::ArrowUp, -1)] {
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
            step(app, ctx, dir);
        }
    }
}

/// Copy the panel's current list (or one thread) as a task brief for an AI agent.
pub(crate) fn copy_for_ai(app: &mut FigApp, id: Option<u64>) {
    let params = match id {
        Some(id) => json!({"ids": [id]}),
        None => {
            let cu = &app.ui.comments;
            json!({"page": "all", "filter": cu.filter.id(), "sort": cu.sort.id(), "query": cu.search})
        }
    };
    let Some(r) = app.run("comment.prompt", params) else { return };
    if r.get("count").and_then(Value::as_u64).unwrap_or(0) == 0 {
        app.toast(tr("No comments to copy"));
        return;
    }
    if let Some(text) = r.get("text").and_then(Value::as_str) {
        app.clipboard_set_text(text);
        app.toast(tr("Copied comments for AI"));
    }
}

/// The Comments panel (right side, Comment tool).
pub fn panel(app: &mut FigApp, ui: &mut Ui) {
    if let Some(id) = threads(app, ui, None) {
        app.run("comment.open", json!({"id": id, "view": "center"}));
    }
}

/// The presenter's comments sidebar: the Comments panel's list kept to the threads on `frames`
/// (the flow's screens). Returns the thread picked and the frame it is on; the presenter goes
/// there and opens it.
pub fn presenter_panel(app: &mut FigApp, ui: &mut Ui, frames: &[NodeId]) -> Option<(u64, NodeId)> {
    let id = threads(app, ui, Some(frames))?;
    let doc = app.session.doc().ok()?;
    let frame = screen_of(doc, doc.comment(id)?)?;
    Some((id, frame))
}

/// The screen a thread is on in the presenter: the frame its layer is in, else the frame under its
/// pin, past any sections around it (the editor's list groups it by the section instead).
pub(crate) fn screen_of(doc: &figcraft_doc::Document, c: &Comment) -> Option<NodeId> {
    if let Some(f) = c.anchor.filter(|a| doc.contains(*a)).and_then(|a| doc.top_level_frame(a)) {
        return Some(f);
    }
    let top = cc::frame_of(doc, c)?;
    if !doc.node(top).is_some_and(|n| matches!(n.kind, figcraft_doc::NodeKind::Section { .. })) {
        return Some(top);
    }
    let (x, y) = c.position(doc);
    // The top-most frame under the pin: last in layer order wins.
    let frames = doc.frames_in(top);
    doc.subtree(top)
        .into_iter()
        .rev()
        .filter(|f| frames.contains(f))
        .find(|f| doc.node(*f).is_some_and(|n| n.visible) && doc.world_bounds(*f).is_some_and(|b| b.contains(figcraft_geom::Point::new(x, y))))
}

/// The frame a thread's row names: in the presenter the screen it is on (a frame inside a section,
/// not the section), in the editor its top-level frame or section.
pub(crate) fn row_frame_name(doc: &figcraft_doc::Document, c: &Comment, presenter: bool) -> Option<String> {
    let on = if presenter { screen_of(doc, c) } else { cc::frame_of(doc, c) };
    on.and_then(|f| doc.node(f)).map(|n| n.name.clone())
}

/// The presenter's search: `search` (any case, empty matches all) in a message, an author or the
/// name of the screen the thread's row names.
pub(crate) fn presenter_matches(doc: &figcraft_doc::Document, c: &Comment, search: &str) -> bool {
    let needle = search.trim().to_lowercase();
    let has = |s: &str| s.to_lowercase().contains(&needle);
    needle.is_empty() || c.messages().any(|m| has(&m.text) || has(&m.author)) || row_frame_name(doc, c, true).is_some_and(|n| has(&n))
}

/// A thread's row in the Comments panel's list.
pub(crate) fn row_id(thread: u64) -> Id {
    Id::unique(("comment_row", thread))
}

/// The Comments panel's header (filter and sort, search) and its list of threads, on every page or
/// only on `frames`. Returns the thread clicked.
fn threads(app: &mut FigApp, ui: &mut Ui, frames: Option<&[NodeId]>) -> Option<u64> {
    let t = Tokens::get(ui.ctx());
    let Ok(ds) = app.session.ds() else { return None };
    let page = ds.page;
    let doc = ds.doc.clone();
    let me = me(app);
    let legacy = cc::legacy_default(&app.session, &me);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(16.0);
        ui.label(egui::RichText::new(tr("Comments")).font(semibold(12.0)).color(t.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(8.0);
            let menu = icons::button(ui, Icon::Adjust, 24.0, app.ui.comments.filter != Filter::Open, tr("Filter and sort"));
            crate::right::menu_popup(&menu).width(200.0).show(|ui| {
                for f in Filter::ALL {
                    if crate::right::menu_check(
                        ui,
                        app.ui.comments.filter == f,
                        if f == Filter::Open { tr("Open|comments") } else { tr(f.label()) },
                        "",
                    ) {
                        app.ui.comments.filter = f;
                        ui.close();
                    }
                }
                ui.separator();
                for s in Sort::ALL {
                    if crate::right::menu_check(ui, app.ui.comments.sort == s, tr(s.label()), "") {
                        app.ui.comments.sort = s;
                        ui.close();
                    }
                }
                ui.separator();
                if crate::right::menu_item(ui, tr("Mark all as read"), "") {
                    app.run("comment.markRead", json!({}));
                    ui.close();
                }
            });
        });
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(16.0);
        let w = ui.available_width() - 16.0;
        if let Some(s) = crate::widgets::text_field(ui, Id::unique("comment_search"), &app.ui.comments.search, w, tr("Search comments")) {
            app.ui.comments.search = s;
        }
    });
    // Another filter than the usual one says so, with a way back.
    if app.ui.comments.filter != Filter::Open {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.label(egui::RichText::new(tr(app.ui.comments.filter.label())).font(regular(11.0)).color(t.text_secondary));
            ui.add_space(4.0);
            if ui.add(egui::Label::new(egui::RichText::new(tr("Show open")).font(regular(11.0)).color(t.accent_text)).sense(Sense::click())).clicked()
            {
                app.ui.comments.filter = Filter::Open;
            }
        });
    }
    ui.add_space(8.0);
    let search = app.ui.comments.search.clone();
    // The presenter matches the search against the screen its rows name (a frame inside a section,
    // not the section); the editor's list matches as `comment.list` does.
    let presenter = frames.is_some();
    let text = if presenter { "" } else { search.as_str() };
    let q = Query { page: None, frame: None, filter: app.ui.comments.filter, sort: app.ui.comments.sort, text };
    let on_frames = |c: &Comment| frames.is_none_or(|f| screen_of(&doc, c).is_some_and(|x| f.contains(&x)));
    let mut list = cc::query(&doc, &q, &me, legacy);
    list.retain(|c| on_frames(c));
    if presenter {
        list.retain(|c| presenter_matches(&doc, c, &search));
    }
    if list.is_empty() {
        let (title, sub) = if doc.comments.iter().any(|c| doc.pages.contains(&c.page) && on_frames(c)) {
            (tr("No matching comments"), tr("Try another search or filter."))
        } else if frames.is_some() {
            (tr("No comments yet"), tr("Click on the prototype to leave one."))
        } else {
            (tr("No comments yet"), tr("Click anywhere on the canvas to leave one."))
        };
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new(title).font(semibold(12.0)).color(t.text_secondary));
            ui.add_space(4.0);
            ui.label(egui::RichText::new(sub).font(regular(11.0)).color(t.text_tertiary));
        });
        return None;
    }
    let by_page = app.ui.comments.sort == Sort::Page;
    let scroll = std::mem::take(&mut app.ui.comments.scroll_to_open);
    let mut go: Option<u64> = None;
    let mut last_page: Option<NodeId> = None;
    for c in list {
        if by_page && last_page != Some(c.page) {
            last_page = Some(c.page);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(16.0);
                let name = doc.node(c.page).map(|n| n.name.clone()).unwrap_or_default();
                ui.label(egui::RichText::new(name).font(semibold(11.0)).color(t.text_secondary));
            });
            ui.add_space(2.0);
        }
        let w = ui.available_width();
        let body = ui.painter().layout(c.first.text.clone(), regular(12.0), t.text, w - 64.0);
        let lines = body.rows.len().clamp(1, 3) as f32;
        let (r, _) = ui.allocate_exact_size(vec2(w, 52.0 + 16.0 * lines), Sense::hover());
        let resp = ui.interact(r, row_id(c.id), Sense::click());
        if app.ui.comments.open == Some(c.id) {
            ui.painter().rect_filled(r, CornerRadius::ZERO, t.selected_row);
            if scroll {
                resp.scroll_to_me(Some(egui::Align::Center));
            }
        } else if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::ZERO, t.hover);
        }
        if resp.hovered() {
            app.ui.comments.panel_hover = Some(c.id);
        }
        let unread = c.is_unread(&me);
        if unread {
            ui.painter().circle_filled(pos2(r.min.x + 8.0, r.min.y + 22.0), 3.5, ACCENT);
        }
        avatar(ui.painter(), pos2(r.min.x + 28.0, r.min.y + 22.0), 12.0, &c.first.author);
        let name_font = if unread { semibold(12.0) } else { regular(12.0) };
        ui.painter().text(pos2(r.min.x + 48.0, r.min.y + 22.0), Align2::LEFT_CENTER, &c.first.author, name_font, t.text);
        ui.painter().text(pos2(r.max.x - 16.0, r.min.y + 22.0), Align2::RIGHT_CENTER, ago(c.last_activity()), regular(11.0), t.text_tertiary);
        let clip = Rect::from_min_size(pos2(r.min.x + 48.0, r.min.y + 38.0), vec2(w - 64.0, 16.0 * lines));
        ui.painter().with_clip_rect(clip).galley(clip.min, body, t.text);
        // The thread's frame and page, replies, state.
        let mut meta = Vec::new();
        if let Some(name) = row_frame_name(&doc, c, frames.is_some()) {
            meta.push(name);
        }
        if !by_page && c.page != page {
            meta.push(doc.node(c.page).map(|n| n.name.clone()).unwrap_or_default());
        }
        if !c.replies.is_empty() {
            meta.push(trn("{n} replies", c.replies.len(), &[]));
        }
        if c.resolved {
            meta.push(tr("Resolved").into());
        }
        if !meta.is_empty() {
            let galley = ui.painter().layout_no_wrap(meta.join(" · "), regular(11.0), t.text_secondary);
            let at = pos2(r.min.x + 48.0, r.max.y - 12.0 - galley.size().y / 2.0);
            ui.painter().with_clip_rect(Rect::from_min_max(pos2(at.x, r.min.y), pos2(r.max.x - 16.0, r.max.y))).galley(at, galley, t.text_secondary);
        }
        ui.painter().line_segment([pos2(r.min.x + 16.0, r.max.y), pos2(r.max.x, r.max.y)], Stroke::new(1.0, t.border));
        if resp.clicked() {
            go = Some(c.id);
        }
    }
    go
}

// ---------------------------------------------------------------------------------------------
// The presenter.

/// Pins on the presented `frame` (placed by the player's `place`, inside `clip`) while the
/// presenter shows comments, and the open thread's popover (read and reply), kept inside `bounds`
/// (the player, beside the comments sidebar).
pub fn presenter(app: &mut FigApp, ctx: &egui::Context, frame: NodeId, place: crate::present::Place, clip: Rect, bounds: Rect) {
    if escape(app, ctx) {
        return;
    }
    let bounds = popover_bounds(bounds, ctx.content_rect());
    let Ok(ds) = app.session.ds() else { return };
    let doc = ds.doc.clone();
    let Some(fb) = doc.world_bounds(frame) else { return };
    let me = me(app);
    let legacy = cc::legacy_default(&app.session, &me);
    let open = app.ui.comments.open;
    // The frame as designed maps onto the frame as presented.
    let to_screen = |(x, y): (f64, f64)| place.pt(place.page_min.0 + x - fb.x0, place.page_min.1 + y - fb.y0);
    let q = Query { page: doc.page_of(frame), filter: app.ui.comments.filter, ..Query::default() };
    let mut list = cc::query(&doc, &q, &me, legacy);
    list.retain(|c| screen_of(&doc, c) == Some(frame));
    list.reverse();
    if let Some(c) = open.and_then(|o| doc.comment(o)).filter(|c| screen_of(&doc, c) == Some(frame) && !list.iter().any(|x| x.id == c.id)) {
        list.push(c);
    }
    let pins: Vec<Pin> = list
        .iter()
        .map(|c| {
            let area = c.area_corners(&doc).map(|q| q.map(|p| to_screen((p.x, p.y))));
            Pin { area, ..Pin::of(c, &me, legacy, to_screen(c.position(&doc))) }
        })
        .filter(|p| clip.contains(p.at))
        .collect();
    // An area comment's region shows while its pin is hovered or its thread is open, over the
    // presented frame and under the pins.
    let hover = ctx.input(|i| i.pointer.hover_pos());
    let areas = ctx.layer_painter(egui::LayerId::new(egui::Order::Middle, Id::unique("present_comment_areas"))).with_clip_rect(clip);
    for p in &pins {
        if let Some(q) = p.area
            && (open == Some(p.id) || hover.is_some_and(|h| pin_rect(p.at).contains(h)))
        {
            paint_area(&areas, q);
        }
    }
    let mut clicked = None;
    for p in &pins {
        let r = pin_rect(p.at);
        egui::Area::new(Id::unique(("present_comment_pin", p.id))).order(egui::Order::Foreground).fixed_pos(r.min).show(ctx, |ui| {
            // A pin by the edge of the view is cut there: it neither covers nor takes clicks from
            // the bars and the comments sidebar around the player.
            ui.set_clip_rect(clip);
            let (rr, resp) = ui.allocate_exact_size(r.size(), Sense::click());
            paint_pin(ui.painter(), rr, p, open == Some(p.id) || resp.hovered());
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                clicked = Some(p.id);
            }
        });
    }
    if let Some(id) = clicked {
        toggle(app, id);
    }
    // A click on the presented frame (not on a pin or a popover) starts a comment there: the
    // presented point back to the frame as designed.
    let frame_rect = place.rect(fb).intersect(clip);
    let click = ctx.input(|i| if i.pointer.primary_clicked() { i.pointer.interact_pos() } else { None });
    // The draft's own pin isn't interactable, so a click on it would start a new draft and lose
    // the typed text: it is left alone.
    let draft_pin = app.ui.comments.draft.as_ref().map(|(x, y, _)| pin_rect(to_screen((*x, *y))));
    if clicked.is_none()
        && let Some(q) = click.filter(|q| frame_rect.contains(*q) && !draft_pin.is_some_and(|r| r.contains(*q)))
        && ctx.layer_id_at(q).is_none_or(|l| l.order == egui::Order::Background)
    {
        let pt = place.page(q);
        start_draft(app, fb.x0 + (pt.x - place.page_min.0), fb.y0 + (pt.y - place.page_min.1));
    }
    if let Some((x, y, _)) = app.ui.comments.draft {
        let at = to_screen((x, y));
        let r = pin_rect(at);
        egui::Area::new(Id::unique("present_comment_draft_pin")).order(egui::Order::Foreground).fixed_pos(r.min).interactable(false).show(
            ctx,
            |ui| {
                // Cut at the edge of the view, as the other pins are.
                ui.set_clip_rect(clip);
                let (rr, _) = ui.allocate_exact_size(r.size(), Sense::hover());
                ui.painter().rect_filled(rr, BUBBLE, ACCENT);
                ui.painter().circle_filled(rr.center(), 3.0, crate::theme::ACCENT_ON);
            },
        );
        draft_composer(app, ctx, at, bounds, doc.page_of(frame).map(|page| (page, frame)));
        return;
    }
    let Some(open) = app.ui.comments.open else { return };
    match pins.iter().find(|p| p.id == open) {
        Some(p) => thread(app, ctx, p.id, p.at, bounds),
        // A thread on this frame whose pin is scrolled out of view (picked in the sidebar) shows
        // at the nearest edge of the view.
        None => match doc.comment(open).filter(|c| screen_of(&doc, c) == Some(frame)) {
            Some(c) => {
                let at = to_screen(c.position(&doc));
                let inner = clip.shrink2(vec2(PIN.min(clip.width() * 0.5), PIN.min(clip.height() * 0.5)));
                thread(app, ctx, open, at.clamp(inner.min, inner.max), bounds);
            }
            // A thread on another frame closes.
            None => app.ui.comments.close(),
        },
    }
}
