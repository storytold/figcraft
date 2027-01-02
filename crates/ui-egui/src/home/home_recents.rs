//! The home screen's recent files: a grid of cards, each with the picture its file carries on the
//! colour of its page, or a table (name, last modified, created). Sorted by name, creation or last
//! change either way round; a click selects a file, a double-click or Enter opens it, the arrow
//! keys move the selection, and a right-click offers Open, Show in folder and Remove from recents.
//!
//! What the files on disk say (whether they exist, their dates, their pictures) is read off the
//! frame's thread: only the cards in view read their pictures, each cached by path and modification
//! time, and a frame never waits for a file.

use crate::controls::EditorUi as _;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use chrono::Datelike;
use egui::{Color32, CornerRadius, Id, Key, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_engine::Prefs;
use figcraft_format::thumbnail::{FileKind, Preview};
use serde_json::{Value, json};

use crate::FigApp;
use crate::a11y;
use crate::i18n::{tr, tr_noop, trf, trn};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets;

/// The gap between cards, across and down.
pub const GAP: f32 = 32.0;
/// The narrowest and widest a card gets (columns come and go to keep cards within these).
pub const CARD_MIN: f32 = 260.0;
pub const CARD_MAX: f32 = 360.0;
/// The footer under a card's picture: its icon, name and time.
const FOOTER_H: f32 = 58.0;
/// A table row, and the table's header.
const ROW_H: f32 = 44.0;
const HEADER_H: f32 = 32.0;
/// Pictures are decoded at most this many pixels on their longer side (the widest card on a
/// double-density screen).
const PICTURE_PX: u32 = 720;
/// How long a picture takes to fade in (seconds).
const FADE_SECS: f64 = 0.2;
/// Most recent files shown.
pub const SHOWN: usize = 12;
/// The section whose view this is (`Prefs::home_views`).
const SECTION: &str = "recents";

/// Cards or a table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Grid,
    List,
}

impl View {
    /// The id `ui.set {homeRecentsView}`, `ui.inspect` and the preferences use.
    pub fn id(self) -> &'static str {
        match self {
            View::Grid => "grid",
            View::List => "list",
        }
    }

    pub fn parse(id: &str) -> Option<View> {
        [View::Grid, View::List].into_iter().find(|v| v.id() == id)
    }

    /// The view the preferences keep for the recent files.
    pub fn of(prefs: &Prefs) -> View {
        View::of_section(prefs, SECTION)
    }

    pub fn store(self, prefs: &mut Prefs) {
        self.store_section(prefs, SECTION);
    }

    /// The view the preferences keep for the home screen section `section`.
    pub fn of_section(prefs: &Prefs, section: &str) -> View {
        prefs.home_views.get(section).and_then(|v| View::parse(v)).unwrap_or_default()
    }

    pub fn store_section(self, prefs: &mut Prefs, section: &str) {
        prefs.home_views.insert(section.into(), self.id().into());
    }
}

/// What the files are ordered by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Created,
    Modified,
}

impl SortKey {
    /// The sort menu, top to bottom.
    pub const ALL: [SortKey; 3] = [SortKey::Name, SortKey::Created, SortKey::Modified];

    pub fn id(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Created => "created",
            SortKey::Modified => "modified",
        }
    }

    pub fn parse(id: &str) -> Option<SortKey> {
        SortKey::ALL.into_iter().find(|k| k.id() == id)
    }

    fn label(self) -> &'static str {
        match self {
            SortKey::Name => tr_noop("Alphabetical"),
            SortKey::Created => tr_noop("Date created"),
            SortKey::Modified => tr_noop("Last modified"),
        }
    }
}

/// The order of the recent files: by what, and which way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub key: SortKey,
    /// Newest first (Z to A by name).
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Sort::by(SortKey::Modified)
    }
}

impl Sort {
    /// `key` its usual way round: names A to Z, dates newest first.
    pub fn by(key: SortKey) -> Sort {
        Sort { key, descending: key != SortKey::Name }
    }

    /// The order the preferences keep (the default for anything they don't know).
    pub fn of(prefs: &Prefs) -> Sort {
        match SortKey::parse(&prefs.home_sort) {
            Some(key) => match prefs.home_order.as_str() {
                "asc" => Sort { key, descending: false },
                "desc" => Sort { key, descending: true },
                _ => Sort::by(key),
            },
            None => Sort::default(),
        }
    }

    pub fn store(self, prefs: &mut Prefs) {
        prefs.home_sort = self.key.id().into();
        prefs.home_order = if self.descending { "desc" } else { "asc" }.into();
    }

    /// A header click on `key`: the other way round when it is the order already, else `key`'s
    /// usual way.
    pub fn clicked(self, key: SortKey) -> Sort {
        if self.key == key { Sort { key, descending: !self.descending } } else { Sort::by(key) }
    }
}

/// Columns for a grid `width` wide, and the cards' width: as many columns as keep each card
/// between [`CARD_MIN`] and [`CARD_MAX`], at least one (narrower than [`CARD_MIN`] when the width
/// is).
pub fn grid_columns(width: f32) -> (usize, f32) {
    let w = if width.is_finite() { width.max(1.0) } else { CARD_MIN };
    let card = |n: usize| (w - GAP * (n as f32 - 1.0)) / n as f32;
    let mut n = ((w + GAP) / (CARD_MAX + GAP)).ceil().clamp(1.0, 64.0) as usize;
    while n > 1 && card(n) < CARD_MIN {
        n -= 1;
    }
    (n, card(n).min(CARD_MAX))
}

/// A card `width` wide: its picture's height (16:9) and its whole height.
pub fn card_heights(width: f32) -> (f32, f32) {
    let picture = (width * 9.0 / 16.0).round();
    (picture, picture + FOOTER_H)
}

/// How long ago `then` was at `now` (seconds since 1970): "just now", "5 minutes ago",
/// "3 hours ago", "yesterday", "4 days ago", then the date ("Mar 4, 2026", in UTC).
pub fn ago(now: u64, then: u64) -> String {
    let d = now.saturating_sub(then);
    let n = |div: u64| usize::try_from(d / div).unwrap_or(usize::MAX);
    match d {
        0..60 => tr("just now").into(),
        60..3600 => trn("{n} minutes ago", n(60), &[]),
        3600..86_400 => trn("{n} hours ago", n(3600), &[]),
        86_400..172_800 => tr("yesterday").into(),
        172_800..604_800 => trn("{n} days ago", n(86_400), &[]),
        _ => date(then),
    }
}

/// "Edited …" for a file last changed at `then`.
pub fn edited(now: u64, then: u64) -> String {
    trf("Edited {when}", &[("when", &ago(now, then))])
}

const MONTHS: [&str; 12] = [
    tr_noop("Jan"),
    tr_noop("Feb"),
    tr_noop("Mar"),
    tr_noop("Apr"),
    tr_noop("May"),
    tr_noop("Jun"),
    tr_noop("Jul"),
    tr_noop("Aug"),
    tr_noop("Sep"),
    tr_noop("Oct"),
    tr_noop("Nov"),
    tr_noop("Dec"),
];

/// (days since 1970-01-01, seconds-of-day, nanos) → (proleptic Gregorian year, the same wall-clock
/// instant moved into chrono's range by whole 400-year cycles). The calendar repeats every 400
/// years (146_097 days), so month, day and time of day come from chrono and only the year is
/// carried, which keeps the result exact for any `i64` day count. This is not hand-rolled calendar
/// math: chrono still does the date, the cycle count just shifts the year.
fn utc_parts(days: i64, sod: u32, nanos: u32) -> (i64, chrono::NaiveDateTime) {
    let (cycles, rest) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    // `rest + 719_163` (1970-01-01 is CE day 719_163) is always a valid CE day, and `sod` < 86_400.
    let date = i32::try_from(rest + 719_163).ok().and_then(chrono::NaiveDate::from_num_days_from_ce_opt);
    let time = chrono::NaiveTime::from_num_seconds_from_midnight_opt(sod.min(86_399), nanos.min(999_999_999));
    match (date, time) {
        (Some(d), Some(t)) => {
            let y = i128::from(d.year()) + i128::from(cycles) * 400;
            (i64::try_from(y).unwrap_or(if y < 0 { i64::MIN } else { i64::MAX }), d.and_time(t))
        }
        _ => (1970, chrono::NaiveDateTime::default()), // unreachable
    }
}

/// `secs` since 1970 as a date in UTC: "Mar 4, 2026". Years past chrono's own range (262143) keep
/// converting: the instant is moved into range by whole 400-year cycles and the real year restored,
/// so every `u64` reads as the date the old hand-rolled conversion produced.
fn date(secs: u64) -> String {
    // The day count of any `u64` seconds fits in `i64` (`u64::MAX / 86_400` ≈ 2.1e14), so the
    // conversion is always exact (no epoch fallback). Splitting with `u64` arithmetic (as the old
    // code did) avoids the `i64` seconds overflow near `u64::MAX`.
    let (days, sod) = (i64::try_from(secs / 86_400).unwrap_or(i64::MAX), (secs % 86_400) as u32);
    let (year, dt) = utc_parts(days, sod, 0);
    let (month, day) = (i64::from(dt.month()), i64::from(dt.day()));
    let name = usize::try_from(month - 1).ok().and_then(|m| MONTHS.get(m)).map_or("", |m| tr(m));
    trf("{month} {day}, {year}", &[("month", &name), ("day", &day), ("year", &year)])
}

/// What a file on disk says about itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stat {
    pub exists: bool,
    /// Seconds since 1970.
    pub modified: Option<u64>,
    /// Where the platform keeps it.
    pub created: Option<u64>,
    /// The full modification time and the size, which tell a resave within the same second apart.
    pub version: Option<(std::time::SystemTime, u64)>,
}

/// A recent file as the screen shows it.
#[derive(Clone, Debug)]
pub struct Shown {
    pub path: String,
    /// The file name without its folder.
    pub name: String,
    /// `None` until the file has been looked at.
    pub stat: Option<Stat>,
    /// A design file or a board (design until its picture has been read).
    pub kind: figcraft_doc::FileKind,
}

impl Shown {
    fn new(path: &str, stat: Option<Stat>) -> Shown {
        // Shown without its extension, like a document's name; the full path is the tooltip.
        let p = Path::new(path);
        let name = p.file_stem().or_else(|| p.file_name()).map_or_else(|| path.to_string(), |f| f.to_string_lossy().into_owned());
        Shown { path: path.to_string(), name, stat, kind: figcraft_doc::FileKind::Design }
    }

    fn date(&self, key: SortKey) -> Option<u64> {
        let s = self.stat?;
        match key {
            SortKey::Modified => s.modified,
            SortKey::Created => s.created,
            SortKey::Name => None,
        }
    }

    /// The line under the name: "Edited 3 hours ago", "File not found", nothing yet.
    fn detail(&self, now: u64) -> String {
        match self.stat {
            Some(Stat { exists: false, .. }) => tr("File not found").into(),
            Some(Stat { modified: Some(m), .. }) => edited(now, m),
            _ => String::new(),
        }
    }
}

/// `files` in `sort` order. Files without the date sorted by come last either way round, in the
/// order they had; names compare without regard to case.
pub fn sorted(mut files: Vec<Shown>, sort: Sort) -> Vec<Shown> {
    match sort.key {
        SortKey::Name => files.sort_by(|a, b| {
            let o = a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.path.cmp(&b.path));
            if sort.descending { o.reverse() } else { o }
        }),
        key => files.sort_by(|a, b| match (a.date(key), b.date(key)) {
            (Some(x), Some(y)) => {
                if sort.descending {
                    y.cmp(&x)
                } else {
                    x.cmp(&y)
                }
            }
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }),
    }
    files
}

/// A file's picture as the screen has it.
struct Ready {
    /// The [`Stat::version`] of the file it was read from.
    version: Option<(std::time::SystemTime, u64)>,
    page: Option<Color32>,
    texture: Option<egui::TextureHandle>,
    kind: figcraft_doc::FileKind,
    /// When it came in (for its fade).
    arrived: f64,
}

#[derive(Default)]
struct Known {
    stat: Option<Stat>,
    /// Whether the dates were asked for since the recent files came into view, and whether that is
    /// still under way.
    asked: bool,
    pending: bool,
    /// The pending dates were asked for ahead of the rest ([`Recents::refresh_first`]).
    rushed: bool,
    /// The picture shown (an older one stays until a changed file's new one is in).
    shown: Option<Ready>,
    /// The picture being read, by the file's [`Stat::version`].
    wanted: Option<Option<(std::time::SystemTime, u64)>>,
    /// The picture being read was asked for ahead of the rest ([`Recents::refresh_first`]).
    wanted_rushed: bool,
    /// What the file is, read without its picture ([`Recents::discover_kind`]), and whether that
    /// was asked for.
    kind: Option<figcraft_doc::FileKind>,
    kind_asked: bool,
}

/// The recent files' state: what is known about each file, the reader, the selection.
#[derive(Default)]
pub struct Recents {
    files: HashMap<String, Known>,
    loader: Option<Loader>,
    /// The selected file (a click, the arrow keys, a right-click).
    pub selected: Option<String>,
    /// The pass the recent files were last drawn in: coming back to them reads the dates again.
    drawn: u64,
    /// When the dates were last read again while in view, and whether the window had the focus:
    /// files deleted, moved or saved elsewhere show up within [`RECHECK_SECS`], or at once when
    /// the window gets the focus back.
    checked: f64,
    focused: bool,
    /// For the macOS menu bar, rebuilt every frame: the recent files it was worked out from and the
    /// ones the file roots let it list. Checking the roots can reach the disk, so the reader does it
    /// ([`Recents::list`]), again only when the recent files change or a menu opens.
    pub(crate) menu_files: (Vec<String>, Vec<String>),
    /// Files whose pictures are in view now ([`Recents::refresh_first`]): read before the rest.
    urgent: HashSet<String>,
}

/// How often the dates of the recent files in view are read again (seconds).
const RECHECK_SECS: f64 = 2.0;

enum Job {
    /// The recent files the file roots let a menu list, under the roots of the thread that asked.
    List(Vec<String>, Option<std::sync::Arc<figcraft_engine::file_access::Roots>>),
    Stat(String),
    Preview(String, Option<(std::time::SystemTime, u64)>),
    Kind(String),
}

enum Reply {
    List(Vec<String>, Vec<String>),
    Stat(String, Stat),
    Preview(String, Option<(std::time::SystemTime, u64)>, Preview),
    Kind(String, figcraft_doc::FileKind),
}

fn secs(t: std::io::Result<std::time::SystemTime>) -> Option<u64> {
    t.ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs())
}

fn run(job: Job) -> Reply {
    match job {
        Job::List(recents, roots) => {
            let paths = figcraft_engine::file_access::confined(roots.as_ref(), || listed(&recents).cloned().collect());
            Reply::List(recents, paths)
        }
        Job::Stat(path) => {
            let meta = std::fs::metadata(&path).ok().filter(std::fs::Metadata::is_file);
            let stat = Stat {
                exists: meta.is_some(),
                modified: meta.as_ref().and_then(|m| secs(m.modified())),
                created: meta.as_ref().and_then(|m| secs(m.created())),
                version: meta.as_ref().and_then(|m| Some((m.modified().ok()?, m.len()))),
            };
            Reply::Stat(path, stat)
        }
        Job::Preview(path, version) => {
            let preview = figcraft_format::thumbnail::file_preview(Path::new(&path), PICTURE_PX);
            Reply::Preview(path, version, preview)
        }
        Job::Kind(path) => {
            let kind = figcraft_format::thumbnail::file_preview(Path::new(&path), 1).kind;
            Reply::Kind(path, kind)
        }
    }
}

/// The reader's work: what is in view now goes before what was queued earlier.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Queue {
    urgent: std::collections::VecDeque<Job>,
    rest: std::collections::VecDeque<Job>,
    /// The loader is gone: the thread ends.
    closed: bool,
    /// Nothing is read while this is set, so a test sees the order jobs are taken in.
    #[cfg(test)]
    held: bool,
}

#[cfg(not(target_arch = "wasm32"))]
type Shared = std::sync::Arc<(std::sync::Mutex<Queue>, std::sync::Condvar)>;

/// The next job, urgent ones first; `None` once the loader is gone.
#[cfg(not(target_arch = "wasm32"))]
fn next_job(queue: &Shared) -> Option<Job> {
    let (lock, ready) = &**queue;
    let mut q = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    loop {
        #[cfg(test)]
        let held = q.held && !q.closed;
        #[cfg(not(test))]
        let held = false;
        if !held && let Some(job) = q.urgent.pop_front().or_else(|| q.rest.pop_front()) {
            return Some(job);
        }
        if q.closed {
            return None;
        }
        q = ready.wait(q).unwrap_or_else(std::sync::PoisonError::into_inner);
    }
}

/// Reads files on a thread of its own (on the web, where there are no files to read, in place).
struct Loader {
    #[cfg(not(target_arch = "wasm32"))]
    thread: Option<(Shared, std::sync::mpsc::Receiver<Reply>)>,
    /// Replies read in place.
    done: Vec<Reply>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Loader {
    fn drop(&mut self) {
        if let Some((queue, _)) = &self.thread {
            let (lock, ready) = &**queue;
            lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner).closed = true;
            ready.notify_all();
        }
    }
}

impl Loader {
    fn new(ctx: &egui::Context) -> Loader {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let queue = Shared::default();
            let jobs = queue.clone();
            let (done_tx, rx) = std::sync::mpsc::channel::<Reply>();
            let ctx = ctx.clone();
            let spawned = std::thread::Builder::new().name("figcraft-recents".into()).spawn(move || {
                while let Some(job) = next_job(&jobs) {
                    let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(job)));
                    if let Ok(reply) = reply
                        && done_tx.send(reply).is_err()
                    {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
            let thread = match spawned {
                Ok(_) => Some((queue, rx)),
                Err(e) => {
                    log::warn!("recent files: no reader thread ({e}); reading in place");
                    None
                }
            };
            Loader { thread, done: Vec::new() }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = ctx;
            Loader { done: Vec::new() }
        }
    }

    /// Queue `job`; an `urgent` one goes before everything queued that isn't.
    fn submit(&mut self, job: Job, urgent: bool) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((queue, _)) = &self.thread {
            let (lock, ready) = &**queue;
            let mut q = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if urgent {
                q.urgent.push_back(job)
            } else {
                q.rest.push_back(job)
            }
            ready.notify_one();
            return;
        }
        let _ = urgent;
        self.done.push(run(job));
    }

    fn poll(&mut self) -> Vec<Reply> {
        let out = std::mem::take(&mut self.done);
        #[cfg(not(target_arch = "wasm32"))]
        let out = match &self.thread {
            Some((_, rx)) => out.into_iter().chain(rx.try_iter()).collect(),
            None => out,
        };
        out
    }

    /// Move the waiting read of `path`'s picture (at `version`) ahead of everything that isn't
    /// urgent. One already being read, or read in place, is left as it is.
    fn rush_preview(&mut self, path: &str, version: Option<(std::time::SystemTime, u64)>) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((queue, _)) = &self.thread {
            let (lock, _) = &**queue;
            let mut q = lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let at = q.rest.iter().position(|j| matches!(j, Job::Preview(p, v) if p == path && *v == version));
            if let Some(job) = at.and_then(|i| q.rest.remove(i)) {
                q.urgent.push_back(job);
            }
        }
        let _ = (path, version);
    }

    /// How many jobs wait that `which` picks out.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    fn waiting(&self, which: impl Fn(&Job) -> bool) -> usize {
        let Some((queue, _)) = &self.thread else { return 0 };
        let q = queue.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        q.urgent.iter().chain(&q.rest).filter(|j| which(j)).count()
    }

    /// Stop or resume reading ([`Queue::held`]).
    #[cfg(all(test, not(target_arch = "wasm32")))]
    fn hold(&self, on: bool) {
        if let Some((queue, _)) = &self.thread {
            let (lock, ready) = &**queue;
            lock.lock().unwrap_or_else(std::sync::PoisonError::into_inner).held = on;
            ready.notify_all();
        }
    }
}

impl Recents {
    /// Take in what the reader found, forget files no longer listed, and ask for the dates of
    /// files not looked at since the recent files came into view. `time`: the input time.
    pub(crate) fn refresh(&mut self, ctx: &egui::Context, paths: &[String], time: f64) {
        self.refresh_first(ctx, &[], paths, time);
    }

    /// [`Recents::refresh`] for `first` and `paths`, where `first` (pictures in view) are read
    /// before anything already waiting to be read.
    pub(crate) fn refresh_first(&mut self, ctx: &egui::Context, first: &[String], paths: &[String], time: f64) {
        self.urgent = first.iter().cloned().collect();
        let joined: Vec<String>;
        let paths: &[String] = if first.is_empty() {
            paths
        } else {
            joined = first.iter().chain(paths).cloned().collect();
            &joined
        };
        let pass = ctx.cumulative_pass_nr();
        let (focused, refocused) = ctx.input(|i| (i.focused, i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)))));
        let back = pass > self.drawn.saturating_add(1) || refocused || (focused && !self.focused);
        if back || time - self.checked >= RECHECK_SECS {
            self.files.values_mut().for_each(|k| k.asked = false);
            self.checked = time;
        }
        self.drawn = pass;
        self.focused = focused;
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(RECHECK_SECS));
        self.loader.get_or_insert_with(|| Loader::new(ctx));
        self.poll(ctx, time);
        // Looked up once per file: the library lists many thousands.
        let listed: HashSet<&String> = paths.iter().collect();
        self.files.retain(|p, _| listed.contains(p));
        if self.selected.as_ref().is_some_and(|s| !listed.contains(s)) {
            self.selected = None;
        }
        let loader = self.loader.get_or_insert_with(|| Loader::new(ctx));
        for p in paths {
            let k = self.files.entry(p.clone()).or_default();
            let urgent = self.urgent.contains(p);
            // A file come into view while its dates wait behind others is asked for again, first.
            if (!k.pending && !k.asked) || (urgent && k.pending && !k.rushed) {
                k.pending = true;
                k.asked = true;
                k.rushed = urgent;
                loader.submit(Job::Stat(p.clone()), urgent);
            }
        }
    }

    /// Recent files whose reader reads each file as it is asked to, in place, so a test orders the
    /// replies.
    #[cfg(test)]
    pub(crate) fn reading_in_place() -> Recents {
        let loader = Loader {
            #[cfg(not(target_arch = "wasm32"))]
            thread: None,
            done: Vec::new(),
        };
        Recents { loader: Some(loader), ..Recents::default() }
    }

    /// Have the reader list `recents` for the menu bar ([`Recents::menu_files`]) under this thread's
    /// file roots; a later [`Recents::poll`] takes the list in.
    pub(crate) fn list(&mut self, ctx: &egui::Context, recents: &[String]) {
        self.menu_files.0 = recents.to_vec();
        let roots = figcraft_engine::file_access::current();
        self.loader.get_or_insert_with(|| Loader::new(ctx)).submit(Job::List(recents.to_vec(), roots), true);
    }

    /// Have the next [`Recents::refresh`] ask for every file again, however recently it was asked; a
    /// file still being looked at is asked again once that answer is in ([`Recents::poll`]).
    pub(crate) fn ask_again(&mut self) {
        self.files.values_mut().for_each(|k| k.asked = false);
    }

    /// Take in what the reader found since (nothing before it was first asked), asking again about
    /// a file asked for again while it was being looked at, since that answer may predate the ask.
    /// `time`: the input time.
    pub(crate) fn poll(&mut self, ctx: &egui::Context, time: f64) {
        let Some(loader) = self.loader.as_mut() else { return };
        for reply in loader.poll() {
            match reply {
                // A list older than the one last asked for is dropped; a file it brings that wasn't looked at yet is.
                Reply::List(recents, paths) if recents == self.menu_files.0 => {
                    for p in &paths {
                        let k = self.files.entry(p.clone()).or_default();
                        if !k.pending && !k.asked {
                            k.pending = true;
                            k.asked = true;
                            loader.submit(Job::Stat(p.clone()), false);
                        }
                    }
                    self.menu_files.1 = paths;
                }
                Reply::List(..) => {}
                Reply::Stat(path, stat) => {
                    if let Some(k) = self.files.get_mut(&path) {
                        k.stat = Some(stat);
                        if k.asked {
                            k.pending = false;
                            k.rushed = false;
                        } else {
                            k.asked = true;
                            loader.submit(Job::Stat(path), k.rushed);
                        }
                    }
                }
                Reply::Preview(path, version, preview) => {
                    if let Some(k) = self.files.get_mut(&path)
                        && k.wanted == Some(version)
                    {
                        let texture = preview.picture.map(|p| {
                            let size = [p.width as usize, p.height as usize];
                            let image = egui::ColorImage::from_rgba_unmultiplied(size, &p.rgba);
                            ctx.load_texture(format!("recent-file:{path}"), image, egui::TextureOptions::LINEAR)
                        });
                        let page = preview.page.map(|[r, g, b, a]| crate::theme::c32(figcraft_color::Color { r, g, b, a }));
                        // A changed file's new picture shows at once; a first one fades in.
                        let arrived = if k.shown.is_some() { f64::NEG_INFINITY } else { time };
                        k.shown = Some(Ready { version, page, texture, kind: preview.kind, arrived });
                        k.wanted = None;
                        k.wanted_rushed = false;
                    }
                }
                Reply::Kind(path, kind) => {
                    if let Some(k) = self.files.get_mut(&path) {
                        k.kind = Some(kind);
                    }
                }
            }
        }
    }

    /// Whether `path` was found when last looked at: `None` before that.
    pub(crate) fn exists(&self, path: &str) -> Option<bool> {
        self.files.get(path)?.stat.map(|s| s.exists)
    }

    /// The picture for `path` (asking for it when the card is in view and the file has changed
    /// since): its page colour, its texture and its opacity while it fades in. `None` while there is
    /// nothing to show yet, and for a file that isn't there.
    pub(crate) fn picture(&mut self, path: &str, visible: bool, time: f64) -> Option<(Option<Color32>, Option<egui::TextureHandle>, f32)> {
        let k = self.files.get_mut(path)?;
        let stat = k.stat.filter(|s| s.exists)?;
        let shown = k.shown.as_ref().is_some_and(|r| r.version == stat.version);
        let queued = k.wanted == Some(stat.version);
        let urgent = self.urgent.contains(path);
        if visible
            && !shown
            && let Some(loader) = self.loader.as_mut()
        {
            if !queued {
                loader.submit(Job::Preview(path.to_string(), stat.version), urgent);
                k.wanted = Some(stat.version);
                k.wanted_rushed = urgent;
            } else if urgent && !k.wanted_rushed {
                // Waiting behind others while it is now wanted first: the same read, moved ahead.
                loader.rush_preview(path, stat.version);
                k.wanted_rushed = true;
            }
        }
        let r = k.shown.as_ref()?;
        Some((r.page, r.texture.clone(), (((time - r.arrived) / FADE_SECS) as f32).clamp(0.0, 1.0)))
    }

    /// Whether `path` was found missing when its dates were last read.
    pub(crate) fn missing(&self, path: &str) -> bool {
        self.files.get(path).and_then(|k| k.stat).is_some_and(|s| !s.exists)
    }

    /// What `path` is, once its picture or a read of its own ([`Recents::discover_kind`]) says.
    pub(crate) fn known_kind(&self, path: &str) -> Option<figcraft_doc::FileKind> {
        let k = self.files.get(path)?;
        k.shown.as_ref().map(|r| r.kind).or(k.kind)
    }

    /// Find out what `path` is without waiting for its card to be drawn (a page filtered to boards
    /// draws none of the files not known yet): once, for a file known to be there. Only a
    /// `.figcraft` file can be a board, so nothing else is read.
    pub(crate) fn discover_kind(&mut self, path: &str) {
        let Some(k) = self.files.get_mut(path) else { return };
        if k.kind_asked || k.shown.is_some() || !k.stat.is_some_and(|s| s.exists) {
            return;
        }
        k.kind_asked = true;
        if !Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("figcraft")) {
            k.kind = Some(figcraft_doc::FileKind::Design);
        } else if let Some(loader) = self.loader.as_mut() {
            loader.submit(Job::Kind(path.to_string()), false);
        }
    }

    /// The files as listed, with what is known about them.
    pub(crate) fn shown(&self, paths: &[String]) -> Vec<Shown> {
        paths
            .iter()
            .map(|p| {
                let k = self.files.get(p);
                Shown { kind: k.and_then(|k| k.shown.as_ref()).map_or_else(Default::default, |r| r.kind), ..Shown::new(p, k.and_then(|k| k.stat)) }
            })
            .collect()
    }

    /// For `ui.inspect`: each file listed, whether it is there and whether its picture is in.
    pub fn inspect(&self, prefs: &Prefs) -> Value {
        let paths: Vec<String> = listed(&prefs.recent_files).take(SHOWN).cloned().collect();
        let files: Vec<Value> = sorted(self.shown(&paths), Sort::of(prefs))
            .iter()
            .map(|f| {
                let k = self.files.get(&f.path);
                let picture = match k.map(|k| (k.shown.as_ref(), k.wanted.is_some())) {
                    Some((Some(Ready { texture: Some(_), .. }), _)) => "picture",
                    Some((Some(Ready { page: Some(_), .. }), _)) => "page",
                    Some((Some(_), _)) => "placeholder",
                    Some((None, true)) => "loading",
                    _ => "none",
                };
                json!({"path": f.path, "name": f.name, "exists": f.stat.map(|s| s.exists), "picture": picture, "selected": self.selected.as_deref() == Some(f.path.as_str())})
            })
            .collect();
        json!(files)
    }
}

/// The recent files that may be listed: all of them, or, when the app runs confined to automation
/// roots, those inside them (no name or picture of another file is shown).
pub(crate) fn listed(recents: &[String]) -> impl Iterator<Item = &String> {
    recents.iter().filter(|p| figcraft_engine::file_access::allowed(p, figcraft_engine::file_access::Access::Read))
}

/// The recent files for `ui.inspect`: `{view, sort, order, files: [{path, name, exists, picture,
/// selected}]}` in the order shown (`picture`: `none`, `loading`, `picture`, `page` or
/// `placeholder`).
pub fn inspect(app: &FigApp) -> Value {
    let prefs = &app.session.prefs;
    let sort = Sort::of(prefs);
    json!({
        "view": View::of(prefs).id(),
        "sort": sort.key.id(),
        "order": if sort.descending { "desc" } else { "asc" },
        "files": app.ui.home_view.recents.inspect(prefs),
    })
}

/// What the user asked for on the recent files or the project library this frame.
pub(crate) enum Action {
    Open(String),
    Reveal(String),
    /// Remove from recents.
    Remove(String),
    Sort(Sort),
    View(View),
    /// Add to or take out of Favorites.
    Favorite(String, bool),
    /// Put files in a library folder (`None`: in no folder).
    MoveTo(Vec<String>, Option<String>),
    /// A new folder, with these files put in it.
    NewFolderFor(Vec<String>),
    /// Remove from the project library (asked first).
    Forget(String),
    /// Find a file that moved.
    Locate(String),
}

/// What a file's context menu offers besides Open and Show in folder.
pub(crate) struct Menu<'a> {
    pub projects: &'a figcraft_engine::projects::Projects,
    /// The files listed are the library's (Remove from projects; Type and Folder columns), not the
    /// recent files (Remove from recents).
    pub library: bool,
}

/// The Recent files heading, its toolbar and the files as cards or a table. With a `query` (lower
/// case, from the Home search) only the files not open whose path has it, from every recent file;
/// nothing at all when none has it. How many files are shown.
pub fn section(app: &mut FigApp, ui: &mut Ui, t: &Tokens, query: &str) -> usize {
    let searching = !query.is_empty();
    // A search reaches every recent file; the files shown without one stay known through it.
    // Every recent file (at most `MAX_RECENT`) is kept looked at, for File ▸ Open recent too.
    let all: Vec<String> = listed(&app.session.prefs.recent_files).cloned().collect();
    let paths: Vec<String> = all.iter().take(if searching { usize::MAX } else { SHOWN }).cloned().collect();
    let time = ui.input(|i| i.time);
    let now = figcraft_engine::cmd::comment::now_secs();
    let reduce_motion = app.reduce_motion();
    let (view, sort) = (View::of(&app.session.prefs), Sort::of(&app.session.prefs));
    let state = &mut app.ui.home_view.recents;
    state.refresh(ui.ctx(), &all, time);
    let mut files = sorted(state.shown(&paths), sort);
    if searching {
        let docs = &app.session.docs;
        files.retain(|f| f.path.to_lowercase().contains(query) && !docs.iter().any(|d| d.path.as_deref() == Some(f.path.as_str())));
        if files.is_empty() {
            return 0;
        }
    }
    let with_created = files.iter().any(|f| f.stat.is_some_and(|s| s.created.is_some()));
    let (mut action, _) = toolbar(ui, t, tr("Recent files"), view, sort, with_created);
    ui.add_space(16.0);
    let menu = Menu { projects: &app.session.projects, library: false };
    let chosen = match view {
        View::Grid => grid(ui, t, state, &files, now, time, reduce_motion, &menu),
        View::List => list(ui, t, state, &files, now, sort, with_created, &menu),
    };
    action = action.or(chosen);
    if let Some(action) = action {
        apply(app, action, SECTION);
    }
    files.len()
}

/// Do what was asked on a file list of the home screen section `section` (whose view it keeps).
pub(crate) fn apply(app: &mut FigApp, action: Action, section: &str) {
    match action {
        Action::Open(path) => {
            if app.run_user("file.open", json!({"path": path})).is_some() {
                app.ui.home = false;
            }
        }
        Action::Reveal(path) => app.services.reveal_path(Path::new(&path)),
        Action::Remove(path) => {
            app.run("file.openRecent", json!({"remove": path}));
            app.save_prefs();
        }
        Action::Sort(sort) => {
            sort.store(&mut app.session.prefs);
            app.save_prefs();
        }
        Action::View(view) => {
            view.store_section(&mut app.session.prefs, section);
            app.save_prefs();
        }
        Action::Favorite(path, on) => {
            app.run("projects.favorite", json!({"path": path, "on": on}));
        }
        Action::MoveTo(paths, folder) => {
            app.run("projects.moveFiles", json!({"paths": paths, "folder": folder}));
        }
        Action::NewFolderFor(paths) => crate::home_projects::new_folder_dialog(app, paths),
        Action::Forget(path) => crate::home_projects::confirm_forget(app, vec![path]),
        Action::Locate(path) => crate::home_projects::locate(app, path),
    }
}

/// `title`, and at the right the sort menu and the grid and list buttons. What was asked, and the
/// row's part still free from its start up to the sort menu (its right part when mirrored).
pub(crate) fn toolbar(ui: &mut Ui, t: &Tokens, title: &str, view: View, sort: Sort, with_created: bool) -> (Option<Action>, Rect) {
    let mut action = None;
    ui.add_space(28.0);
    let width = ui.available_width();
    let (row, _) = ui.allocate_exact_size(vec2(width, widgets::FIELD_H), Sense::hover());
    // Mirrored in a right-to-left window: the title on the right, the buttons on the left.
    let rtl = widgets::rtl(ui);
    let flip = |r: Rect| widgets::flip_rect(rtl, row, r);
    let title_x = widgets::flip_x(rtl, row, row.min.x);
    ui.painter().text(pos2(title_x, row.center().y), widgets::start_align(rtl), title, semibold(12.0), t.text_secondary);
    let toggle_ltr = Rect::from_min_size(pos2(row.max.x - 56.0, row.min.y), vec2(56.0, widgets::FIELD_H));
    let toggle = flip(toggle_ltr);
    ui.scope_builder(egui::UiBuilder::new().max_rect(toggle), |ui| {
        let active = Some(if view == View::Grid { 0 } else { 1 });
        match widgets::start_segmented(ui, &[(Icon::ViewGrid, tr("Show as grid")), (Icon::ViewList, tr("Show as list"))], active, 28.0) {
            Some(0) if view != View::Grid => action = Some(Action::View(View::Grid)),
            Some(1) if view != View::List => action = Some(Action::View(View::List)),
            _ => {}
        }
    });
    let label = tr(sort.key.label());
    let w = (ui.painter().layout_no_wrap(label.to_string(), regular(11.0), t.text).size().x + 40.0).max(110.0);
    let menu_ltr = Rect::from_min_size(pos2(toggle_ltr.min.x - 8.0 - w, row.min.y), vec2(w, widgets::FIELD_H));
    let menu = flip(menu_ltr);
    ui.scope_builder(egui::UiBuilder::new().max_rect(menu), |ui| {
        let resp = widgets::dropdown(ui, label, w, None);
        crate::right::menu_popup(&resp).show(|ui| {
            heading(ui, t, tr("Sort by"));
            for key in SortKey::ALL.into_iter().filter(|k| *k != SortKey::Created || with_created) {
                if crate::right::menu_check(ui, sort.key == key, tr(key.label()), "") {
                    action = Some(Action::Sort(Sort { key, ..Sort::by(key) }));
                    ui.close();
                }
            }
            ui.rule();
            heading(ui, t, tr("Order"));
            let (first, second) = if sort.key == SortKey::Name { (tr("A to Z"), tr("Z to A")) } else { (tr("Oldest first"), tr("Newest first")) };
            for (descending, label) in [(false, first), (true, second)] {
                if crate::right::menu_check(ui, sort.descending == descending, label, "") {
                    action = Some(Action::Sort(Sort { descending, ..sort }));
                    ui.close();
                }
            }
        });
    });
    (action, flip(Rect::from_min_max(row.min, pos2(menu_ltr.min.x - 8.0, row.max.y))))
}

/// A group's heading in a menu.
fn heading(ui: &mut Ui, t: &Tokens, text: &str) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    let rtl = widgets::rtl(ui);
    ui.painter().text(pos2(widgets::flip_x(rtl, r, r.min.x + 8.0), r.center().y), widgets::start_align(rtl), text, regular(10.5), t.text_secondary);
}

/// A card or row is clicked, and dragged onto a library folder where there is a library.
fn card_sense() -> Sense {
    if crate::home_projects::available() { Sense::click_and_drag() } else { Sense::click() }
}

/// The id of `path`'s card or row (stable, so the keyboard stays on it as the order changes).
fn card_id(path: &str) -> Id {
    Id::unique(("home_recent_file", path))
}

/// Clicks, keys and the context menu on a card or row: a click selects, a double-click or Enter
/// opens, a right-click selects and offers the menu.
fn interact(ui: &Ui, resp: &Response, recents: &mut Recents, file: &Shown, menu: &Menu) -> Option<Action> {
    let mut action = None;
    if resp.gained_focus() {
        recents.selected = Some(file.path.clone());
    }
    // The arrow keys move the selection here, not egui's focus.
    if resp.has_focus() {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(resp.id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() })
        });
    }
    let enter = resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    // A click soon after another counts as a triple: it opens too.
    if resp.double_clicked() || resp.triple_clicked() || enter {
        action = Some(Action::Open(file.path.clone()));
    } else if resp.clicked() || resp.secondary_clicked() {
        recents.selected = Some(file.path.clone());
        resp.request_focus();
    }
    if resp.secondary_clicked() {
        crate::menus::forget_tree(&resp.ctx, crate::home_projects::file_menu_root());
    }
    crate::right::context_popup(resp).show(|ui| {
        if crate::right::menu_item(ui, tr("Open"), "") {
            action = Some(Action::Open(file.path.clone()));
            ui.close();
        }
        if cfg!(not(target_arch = "wasm32")) && file.stat.is_some_and(|s| s.exists) && crate::right::menu_item(ui, reveal_label(), "") {
            action = Some(Action::Reveal(file.path.clone()));
            ui.close();
        }
        if crate::home_projects::available() && figcraft_engine::cmd::projects::is_project_file(Path::new(&file.path)) {
            ui.rule();
            if let Some(a) = crate::home_projects::file_menu(ui, menu.projects, &file.path, file.stat.is_some_and(|s| !s.exists)) {
                action = Some(a);
                ui.close();
            }
        }
        ui.rule();
        if menu.library {
            if crate::right::menu_item(ui, tr("Remove from projects…"), "") {
                action = Some(Action::Forget(file.path.clone()));
                ui.close();
            }
        } else if crate::right::menu_item(ui, tr("Remove from recents"), "") {
            action = Some(Action::Remove(file.path.clone()));
            ui.close();
        }
    });
    action
}

/// The platform's name for showing a file in its folder.
fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        tr("Show in Finder")
    } else if cfg!(windows) {
        tr("Show in Explorer")
    } else {
        tr("Show in folder")
    }
}

/// The arrow keys on the selected file: the one `step` away in `files` (wrapping at row ends,
/// stopping at the first and last), selected and given the keyboard.
fn arrows(ui: &Ui, recents: &mut Recents, files: &[Shown], across: usize, down: usize) {
    let Some(at) = files.iter().position(|f| ui.memory(|m| m.has_focus(card_id(&f.path)))) else { return };
    let pressed = |k: Key| ui.input(|i| i.key_pressed(k) && !i.modifiers.any());
    // A mirrored grid runs from the right: the next card is on the left.
    let (next, previous) = if widgets::rtl(ui) { (Key::ArrowLeft, Key::ArrowRight) } else { (Key::ArrowRight, Key::ArrowLeft) };
    let to = if pressed(next) {
        (across > 0).then(|| at + across)
    } else if pressed(previous) {
        (across > 0).then(|| at.checked_sub(across)).flatten()
    } else if pressed(Key::ArrowDown) {
        Some(at + down)
    } else if pressed(Key::ArrowUp) {
        at.checked_sub(down)
    } else {
        None
    };
    if let Some(f) = to.and_then(|i| files.get(i)) {
        recents.selected = Some(f.path.clone());
        ui.memory_mut(|m| m.request_focus(card_id(&f.path)));
    }
}

/// The square file-type mark before a name (a design file's pen nib, a board's note).
fn file_icon(ui: &Ui, t: &Tokens, center: egui::Pos2, file: &Shown) {
    let r = Rect::from_center_size(center, vec2(16.0, 16.0));
    match FileKind::of(Path::new(&file.path)) {
        FileKind::FigCraft | FileKind::Fig | FileKind::Sketch => {
            ui.painter().rect_filled(r, CornerRadius::same(4), t.accent);
            icons::paint(ui.painter(), r.shrink(3.0), icons::file_mark(file.kind), t.accent_on);
        }
        kind => {
            ui.painter().rect_filled(r, CornerRadius::same(4), t.field);
            let glyph = match kind {
                FileKind::Svg => Icon::Vector,
                FileKind::Image => Icon::Image,
                _ => Icon::Page,
            };
            icons::paint(ui.painter(), r.shrink(2.0), glyph, t.icon_secondary);
        }
    }
}

/// The name a card or row has for screen readers: "name, Edited 3 hours ago".
fn spoken(file: &Shown, now: u64) -> String {
    let detail = file.detail(now);
    if detail.is_empty() { file.name.clone() } else { format!("{}, {detail}", file.name) }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn grid(
    ui: &mut Ui,
    t: &Tokens,
    recents: &mut Recents,
    files: &[Shown],
    now: u64,
    time: f64,
    reduce_motion: bool,
    menu: &Menu,
) -> Option<Action> {
    let (columns, card_w) = grid_columns(ui.available_width());
    let (picture_h, card_h) = card_heights(card_w);
    let mut action = None;
    let mut fading = false;
    for row in files.chunks(columns) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), card_h), Sense::hover());
        // A mirrored grid runs from the right.
        let rtl = widgets::rtl(ui);
        for (i, file) in row.iter().enumerate() {
            let rect = widgets::flip_rect(rtl, r, Rect::from_min_size(pos2(r.min.x + i as f32 * (card_w + GAP), r.min.y), vec2(card_w, card_h)));
            let resp = ui.interact(rect, card_id(&file.path), card_sense());
            a11y::named_button(&resp, &spoken(file, now));
            let resp = resp.on_hover_text(&file.path);
            let visible = ui.is_rect_visible(rect);
            let picture = recents.picture(&file.path, visible, time);
            let selected = recents.selected.as_deref() == Some(file.path.as_str());
            if let Some(a) = interact(ui, &resp, recents, file, menu) {
                action = Some(a);
            }
            crate::home_projects::drag_file(ui, &resp, &file.path);
            if !visible {
                continue;
            }
            let Some(stat) = file.stat else {
                skeleton(ui, t, rect, picture_h);
                continue;
            };
            let alpha = picture.as_ref().map_or(1.0, |(_, _, a)| if reduce_motion { 1.0 } else { *a });
            fading |= alpha < 1.0;
            let favorite = menu.projects.is_favorite(&figcraft_engine::projects::Favorite::File(file.path.clone()));
            card(CardPaint { ui, tokens: t, rect, picture_h, response: &resp, selected, file, stat, picture, alpha, now, favorite });
        }
        ui.add_space(GAP);
    }
    if fading {
        ui.ctx().request_repaint();
    }
    arrows(ui, recents, files, 1, columns);
    action
}

/// A card while its file is being looked at: grey blocks where the picture, icon and text go.
fn skeleton(ui: &Ui, t: &Tokens, rect: Rect, picture_h: f32) {
    let p = ui.painter();
    let flip = |r: Rect| widgets::flip_rect(widgets::rtl(ui), rect, r);
    p.rect_filled(rect, CornerRadius::same(8), t.panel);
    let picture = Rect::from_min_size(rect.min, vec2(rect.width(), picture_h)).shrink(1.0);
    p.rect_filled(picture, CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 }, t.field);
    let y = picture.max.y + FOOTER_H / 2.0;
    p.rect_filled(flip(Rect::from_center_size(pos2(rect.min.x + 24.0, y), vec2(16.0, 16.0))), CornerRadius::same(4), t.field);
    p.rect_filled(flip(Rect::from_min_size(pos2(rect.min.x + 44.0, y - 11.0), vec2(rect.width() * 0.45, 9.0))), CornerRadius::same(3), t.field);
    p.rect_filled(flip(Rect::from_min_size(pos2(rect.min.x + 44.0, y + 4.0), vec2(rect.width() * 0.3, 8.0))), CornerRadius::same(3), t.field);
    p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, t.border), StrokeKind::Inside);
}

struct CardPaint<'a> {
    ui: &'a Ui,
    tokens: &'a Tokens,
    rect: Rect,
    picture_h: f32,
    response: &'a Response,
    selected: bool,
    file: &'a Shown,
    stat: Stat,
    picture: Option<(Option<Color32>, Option<egui::TextureHandle>, f32)>,
    alpha: f32,
    now: u64,
    favorite: bool,
}

/// A file's picture ([`Recents::picture`]) in `area`: its page colour filling it, its thumbnail
/// fitted inside, both at `alpha` while fading in.
pub(crate) fn paint_picture(
    p: &egui::Painter,
    area: Rect,
    radius: CornerRadius,
    page: Option<Color32>,
    texture: Option<&egui::TextureHandle>,
    alpha: f32,
) {
    if let Some(page) = page {
        p.rect_filled(area, radius, page.gamma_multiply(alpha));
    }
    if let Some(texture) = texture {
        let size = texture.size_vec2();
        let inner = area.shrink(area.height() * 0.05);
        let fit = (inner.width() / size.x.max(1.0)).min(inner.height() / size.y.max(1.0));
        let image = Rect::from_center_size(inner.center(), size * fit);
        p.image(texture.id(), image, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE.gamma_multiply(alpha));
    }
}

fn card(paint: CardPaint<'_>) {
    let CardPaint { ui, tokens: t, rect, picture_h, response: resp, selected, file, stat, picture, alpha, now, favorite } = paint;
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(8), if resp.hovered() { t.hover } else { t.panel });
    let area = Rect::from_min_size(rect.min, vec2(rect.width(), picture_h)).shrink(1.0);
    let top = CornerRadius { nw: 7, ne: 7, sw: 0, se: 0 };
    p.rect_filled(area, top, t.canvas);
    match picture {
        Some((page, texture, _)) if stat.exists && (page.is_some() || texture.is_some()) => {
            paint_picture(p, area, top, page, texture.as_ref(), alpha)
        }
        // Being read: the empty area, the picture fades in.
        None if stat.exists => {}
        // Nothing to show (a missing file, an svg, a damaged picture): a file glyph.
        _ => icons::paint(p, Rect::from_center_size(area.center(), vec2(28.0, 28.0)), Icon::Page, t.icon_secondary),
    }
    p.line_segment([pos2(rect.min.x, area.max.y + 0.5), pos2(rect.max.x, area.max.y + 0.5)], Stroke::new(1.0, t.border));
    let y = area.max.y + 1.0 + FOOTER_H / 2.0;
    // The mark and the text from the card's start edge: its right in a right-to-left window.
    let rtl = widgets::rtl(ui);
    let (fx, start) = (|x: f32| widgets::flip_x(rtl, rect, x), widgets::start_align(rtl));
    file_icon(ui, t, pos2(fx(rect.min.x + 24.0), y), file);
    let (x, w) = (fx(rect.min.x + 44.0), rect.width() - 56.0);
    let name = widgets::elide_font(ui, &file.name, w, semibold(12.5));
    p.text(pos2(x, y - 8.0), start, name, semibold(12.5), t.text);
    let detail = widgets::elide_font(ui, &file.detail(now), w, regular(11.5));
    p.text(pos2(x, y + 9.0), start, detail, regular(11.5), t.text_secondary);
    if favorite {
        // At the picture's end corner: its top left in a right-to-left window.
        crate::home_projects::favorite_badge(p, t, pos2(fx(area.max.x - 18.0), area.min.y + 18.0));
    }
    let ground = if resp.hovered() { t.hover } else { t.panel };
    if selected {
        p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(2.0, crate::theme::accent_over(t, ground)), StrokeKind::Inside);
    } else {
        p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(1.0, if resp.hovered() { t.border_strong } else { t.border }), StrokeKind::Inside);
    }
    // The keyboard's card shows the focus ring, selected or not.
    if resp.has_focus() {
        p.rect_stroke(rect, CornerRadius::same(8), Stroke::new(2.0, t.focus), StrokeKind::Outside);
    }
}

/// A file's Last modified or Created cell in the table.
fn date_cell(file: &Shown, key: SortKey, now: u64) -> String {
    match file.stat {
        Some(Stat { exists: false, .. }) if key == SortKey::Modified => tr("File not found").into(),
        Some(s) => match key {
            SortKey::Modified => s.modified,
            _ => s.created,
        }
        .map(|then| ago(now, then))
        .unwrap_or_default(),
        None => String::new(),
    }
}

/// The table: Name, Last modified and Created (where the platform keeps it) headers that sort, and
/// a row per file; for the library also its Type and Folder.
#[allow(clippy::too_many_arguments)]
pub(crate) fn list(
    ui: &mut Ui,
    t: &Tokens,
    recents: &mut Recents,
    files: &[Shown],
    now: u64,
    sort: Sort,
    with_created: bool,
    menu: &Menu,
) -> Option<Action> {
    let width = ui.available_width();
    let date_w = 180.0_f32.min(width / 4.0);
    let mut columns = vec![(SortKey::Name, tr("Name")), (SortKey::Modified, tr("Last modified"))];
    if with_created {
        columns.push((SortKey::Created, tr("Created")));
    }
    // Each column's left edge: the name takes what the dates (and the library's Type and Folder)
    // leave.
    let date_x = |i: usize| width - date_w * (columns.len() - i) as f32;
    let (type_w, folder_w) = if menu.library { (110.0_f32.min(width / 8.0), 170.0_f32.min(width / 6.0)) } else { (0.0, 0.0) };
    let type_x = date_x(1) - folder_w - type_w;
    let folder_x = date_x(1) - folder_w;
    let name_end = if menu.library { type_x } else { date_x(1) };
    let mut action = None;
    // Laid out left to right, mirrored inside the table in a right-to-left window: the names on
    // the right, the dates to their left.
    let rtl = widgets::rtl(ui);
    let start = widgets::start_align(rtl);
    let (header, _) = ui.allocate_exact_size(vec2(width, HEADER_H), Sense::hover());
    for (i, (key, label)) in columns.iter().enumerate() {
        let x0 = if i == 0 { header.min.x } else { header.min.x + date_x(i) };
        let x1 = if i == 0 {
            header.min.x + name_end
        } else if i + 1 < columns.len() {
            header.min.x + date_x(i + 1)
        } else {
            header.max.x
        };
        let cell = widgets::flip_rect(rtl, header, Rect::from_min_max(pos2(x0, header.min.y), pos2(x1, header.max.y)));
        let resp = ui.interact(cell, Id::unique(("home_recents_header", key.id())), Sense::click());
        a11y::button(&resp, &trf("Sort by {column}", &[("column", label)]));
        let on = sort.key == *key;
        if resp.hovered() {
            ui.painter().rect_filled(cell, CornerRadius::same(4), t.hover);
        }
        let font = if on { semibold(11.0) } else { regular(11.0) };
        let painted = ui.painter().text(
            pos2(widgets::flip_x(rtl, cell, cell.min.x + 12.0), cell.center().y),
            start,
            *label,
            font,
            if on { t.text } else { t.text_secondary },
        );
        if on {
            let icon = if sort.descending { Icon::Chevron } else { Icon::ChevronUp };
            let x = if rtl { painted.min.x - 10.0 } else { painted.max.x + 10.0 };
            icons::paint(ui.painter(), Rect::from_center_size(pos2(x, cell.center().y), vec2(10.0, 10.0)), icon, t.icon_secondary);
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(cell, CornerRadius::same(4), Stroke::new(2.0, t.focus), StrokeKind::Outside);
        }
        if resp.clicked() {
            action = Some(Action::Sort(sort.clicked(*key)));
        }
    }
    if menu.library {
        for (x, label) in [(type_x, tr("Type")), (folder_x, tr("Folder"))] {
            let at = widgets::flip_x(rtl, header, header.min.x + x + 12.0);
            ui.painter().text(pos2(at, header.center().y), start, label, regular(11.0), t.text_secondary);
        }
    }
    ui.painter().line_segment([pos2(header.min.x, header.max.y - 0.5), pos2(header.max.x, header.max.y - 0.5)], Stroke::new(1.0, t.border));
    for file in files {
        let (r, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
        let resp = ui.interact(r, card_id(&file.path), card_sense());
        a11y::named_button(&resp, &spoken(file, now));
        let resp = resp.on_hover_text(&file.path);
        if let Some(a) = interact(ui, &resp, recents, file, menu) {
            action = Some(a);
        }
        crate::home_projects::drag_file(ui, &resp, &file.path);
        if !ui.is_rect_visible(r) {
            continue;
        }
        // The row's mark says what kind of file it is: read it like a card's picture.
        recents.picture(&file.path, true, ui.input(|i| i.time));
        let selected = recents.selected.as_deref() == Some(file.path.as_str());
        let p = ui.painter();
        if selected {
            p.rect_filled(r, CornerRadius::same(5), t.selected_row);
        } else if resp.hovered() {
            p.rect_filled(r, CornerRadius::same(5), t.hover);
        }
        if resp.has_focus() && !selected {
            p.rect_stroke(r, CornerRadius::same(5), Stroke::new(2.0, t.focus), StrokeKind::Inside);
        }
        let fx = |x: f32| widgets::flip_x(rtl, r, x);
        file_icon(ui, t, pos2(fx(r.min.x + 20.0), r.center().y), file);
        let favorite = menu.projects.is_favorite(&figcraft_engine::projects::Favorite::File(file.path.clone()));
        let name_w = name_end - 52.0 - if favorite { 20.0 } else { 0.0 };
        let name = widgets::elide_font(ui, &file.name, name_w, regular(12.0));
        let painted = p.text(pos2(fx(r.min.x + 40.0), r.center().y), start, name, regular(12.0), t.text);
        if favorite {
            let x = if rtl { painted.min.x - 12.0 } else { painted.max.x + 12.0 };
            crate::home_projects::favorite_badge(p, t, pos2(x, r.center().y));
        }
        let mut cells: Vec<(f32, f32, String)> = Vec::new();
        if menu.library {
            cells.push((type_x, type_w, type_label(file)));
            let folder = menu
                .projects
                .file(&file.path)
                .and_then(|f| f.folder.as_deref())
                .map(|id| menu.projects.folder_name(id).to_string())
                .unwrap_or_default();
            cells.push((folder_x, folder_w, folder));
        }
        for (i, (key, _)) in columns.iter().enumerate().skip(1) {
            cells.push((date_x(i), date_w, date_cell(file, *key, now)));
        }
        for (x, w, text) in &cells {
            p.text(
                pos2(fx(r.min.x + x + 12.0), r.center().y),
                start,
                widgets::elide_font(ui, text, w - 16.0, regular(11.5)),
                regular(11.5),
                t.text_secondary,
            );
        }
        p.line_segment([pos2(r.min.x, r.max.y - 0.5), pos2(r.max.x, r.max.y - 0.5)], Stroke::new(1.0, t.border.gamma_multiply(0.6)));
    }
    arrows(ui, recents, files, 0, 1);
    action
}

/// What kind of file it is, in the table's Type column.
pub(crate) fn type_label(file: &Shown) -> String {
    match FileKind::of(Path::new(&file.path)) {
        FileKind::Fig => tr(".fig file").into(),
        FileKind::Sketch => tr("Sketch file").into(),
        _ if file.kind == figcraft_doc::FileKind::Board => tr("Board").into(),
        _ => tr("Design file").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reader's order of work (it has a thread of its own only off the web).
    #[cfg(not(target_arch = "wasm32"))]
    mod reader {
        use super::super::*;

        /// A file in a fresh temporary folder, and paths of files that aren't there beside it.
        fn files(tag: &str, n: usize) -> (std::path::PathBuf, String, Vec<String>) {
            let dir = std::env::temp_dir().join(format!("figcraft-recents-{tag}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let seen = dir.join("seen.figcraft");
            std::fs::write(&seen, b"not a real file").unwrap();
            let seen = seen.to_string_lossy().into_owned();
            let backlog = (0..n).map(|i| dir.join(format!("gone-{i}.figcraft")).to_string_lossy().into_owned()).collect();
            (dir, seen, backlog)
        }

        /// How many replies the reader sends before the first one `wanted` picks out.
        fn replies_before(r: &mut Recents, wanted: impl Fn(&Reply) -> bool) -> usize {
            let loader = r.loader.as_mut().expect("a reader");
            let start = std::time::Instant::now();
            let mut before = 0;
            loop {
                for reply in loader.poll() {
                    if wanted(&reply) {
                        return before;
                    }
                    before += 1;
                }
                assert!(start.elapsed() < std::time::Duration::from_secs(60), "never read ({before} others)");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }

        /// A file come into view is read ahead of others already waiting to be read (a folder card's
        /// pictures on a page that listed the whole library first).
        #[test]
        fn a_file_in_view_is_read_before_a_backlog() {
            let (dir, seen, backlog) = files("backlog", 2_000);
            let ctx = egui::Context::default();
            let mut r = Recents::default();
            r.refresh(&ctx, &[], 0.0);
            // Held while the work is queued, so the order it is taken in is what is measured.
            r.loader.as_ref().expect("a reader").hold(true);
            r.refresh(&ctx, &backlog, 0.0);
            r.refresh_first(&ctx, std::slice::from_ref(&seen), &backlog, 0.0);
            r.loader.as_ref().expect("a reader").hold(false);
            let before = replies_before(&mut r, |reply| matches!(reply, Reply::Stat(p, _) if *p == seen));
            let _ = std::fs::remove_dir_all(&dir);
            assert_eq!(before, 0, "read after {before} of the {} waiting", backlog.len());
        }

        /// A picture already waiting behind other reads (asked for by a file card) is moved ahead of
        /// them once a folder card in view wants it too.
        #[test]
        fn a_waiting_picture_is_moved_ahead_when_in_view() {
            let (dir, seen, backlog) = files("rush", 2_000);
            let ctx = egui::Context::default();
            let mut r = Recents::default();
            let start = std::time::Instant::now();
            while r.files.get(&seen).and_then(|k| k.stat).is_none() {
                assert!(start.elapsed() < std::time::Duration::from_secs(30), "never read");
                r.refresh(&ctx, std::slice::from_ref(&seen), 0.0);
            }
            let mut all = vec![seen.clone()];
            all.extend(backlog);
            r.loader.as_ref().expect("a reader").hold(true);
            // Its picture is asked for after the backlog, in the ordinary order; then it comes into view.
            r.refresh(&ctx, &all, 0.0);
            let _ = r.picture(&seen, true, 0.0);
            r.refresh_first(&ctx, std::slice::from_ref(&seen), &all, 0.0);
            let _ = r.picture(&seen, true, 0.0);
            // Moved, not asked for twice: the picture is decoded once.
            let reads = r.loader.as_ref().expect("a reader").waiting(|j| matches!(j, Job::Preview(p, _) if *p == seen));
            assert_eq!(reads, 1);
            r.loader.as_ref().expect("a reader").hold(false);
            let before = replies_before(&mut r, |reply| matches!(reply, Reply::Preview(p, _, _) if *p == seen));
            let _ = std::fs::remove_dir_all(&dir);
            assert_eq!(before, 0, "read after {before} of the {} waiting", all.len() - 1);
        }
    }

    /// `date` keeps the exact "Mon D, YYYY" (UTC) output the hand-rolled days-from-civil code
    /// produced. With no catalog loaded the month and format strings pass through in English.
    #[test]
    fn date_formats_seconds_since_1970_in_utc() {
        assert_eq!(date(0), "Jan 1, 1970");
        assert_eq!(date(951_782_400), "Feb 29, 2000");
        assert_eq!(date(1_709_164_800), "Feb 29, 2024");
        assert_eq!(date(1_741_046_400), "Mar 4, 2025");
        // A year past chrono's own `NaiveDate` range (262143): the instant is moved into range by
        // whole 400-year cycles and the real year restored.
        assert_eq!(date(253_402_300_800), "Jan 1, 10000");
        // Past chrono's year range, `u64::MAX` keeps the old hand-rolled output instead of falling
        // back to the epoch.
        assert_eq!(date(u64::MAX), "Nov 9, 584554051223");
    }
}
