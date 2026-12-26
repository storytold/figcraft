//! Session restore (milestone M12): the app comes back the way it was left.
//!
//! The interface keeps a [`SavedSession`] with the preferences ([`Prefs::session`](crate::Prefs)),
//! written whenever it changes: each window's place on screen and panels, its tabs in order and
//! the one in front. A tab is a saved file (its path) or one of your online files (its server and
//! id, never a token: it is joined again through the record, `collab.openFile`), or a branch of a
//! saved file (the file's path and the branch's id). On quit a never-saved file and its branch
//! tabs can instead name the recovery copy that holds them.
//!
//! `session.restore` opens the tabs again and asks the interface to put them in their windows.
//! An online file whose server can't be reached comes back as a tab all the same, in its place:
//! an empty, read-only document that says why, until Try again (`session.retry`) joins it from
//! its record.
//! Anything may be in a preferences file: [`SavedSession::read`] keeps what is usable, within
//! limits, and never fails.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::cmd::CommandSpec;
use crate::live::Status;
use crate::{DocState, Document, EngineError, Result, Session, ViewState, bad, spec};

/// Why the tab of an online file that couldn't be reached can't be edited.
pub const UNREACHABLE: &str = "This online file couldn't be reached: Try again to open it from its server";

/// Most windows and most tabs in a window a saved session holds.
pub const MAX_WINDOWS: usize = 16;
pub const MAX_TABS: usize = 100;

/// Identify a kept copy across restarts. A tab uid alone is only unique within its run.
pub fn recovery_key(run: &str, uid: u64) -> String {
    format!("{run}_{uid}")
}

/// A window's sides, in screen points: anything outside isn't a window anyone left.
const SIDE: std::ops::RangeInclusive<f32> = 100.0..=16_384.0;
const FAR: f32 = 1_000_000.0;
/// The pixels a point a screen can have.
const SCALE: std::ops::RangeInclusive<f32> = 0.25..=16.0;

/// The windows the app had open, the main window first.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SavedSession {
    pub windows: Vec<SavedWindow>,
}

/// A window: where it was (the interface checks it against the screens there are now), its
/// panels and its tabs.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedWindow {
    /// `[x, y, width, height]` while it was neither maximized nor full screen (screen points).
    pub rect: Option<[f32; 4]>,
    pub maximized: bool,
    pub fullscreen: bool,
    /// The screen it was on, `[x, y, width, height]`.
    pub monitor: Option<[f32; 4]>,
    /// The pixels a point of the screen it was on (the interface's size included): `rect` and
    /// `monitor` are in that screen's points. `None` (a session kept before scales were): both
    /// are in the main window's points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
    pub tabs: Vec<SavedTab>,
    /// Which of `tabs` was in front.
    pub front: usize,
    /// The side panels' tabs (the interface's own names) and widths.
    pub left_tab: String,
    pub right_tab: String,
    pub left_collapsed: bool,
    pub panel_widths: Option<[f32; 2]>,
    /// Its tab groups, which `tabs` name by their place here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<SavedGroup>,
}

/// A window's tab group.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SavedGroup {
    pub name: String,
    pub color: String,
    pub folded: bool,
}

impl SavedGroup {
    fn read(v: &Value) -> Option<Self> {
        v.as_object()?;
        let name: String =
            v.get("name").and_then(Value::as_str).unwrap_or_default().chars().filter(|c| !c.is_control()).take(crate::tab_groups::MAX_NAME).collect();
        let color = v.get("color").and_then(Value::as_str).and_then(crate::tab_groups::color).unwrap_or(crate::tab_groups::COLORS[0]);
        Some(Self { name, color: color.into(), folded: v.get("folded").and_then(Value::as_bool).unwrap_or(false) })
    }
}

/// A tab: a saved file, one of your online files, a branch of a saved file, or a kept recovery copy.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SavedTab {
    /// A kept recovery copy, identified by its run folder and original tab uid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The branch of the file at `path` or in the `recovery` copy the tab shows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// An online file's server (`wss://host/`, never with a key) and id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The page shown (its place among the file's pages).
    pub page: usize,
    /// The view: the page point at the centre, and the zoom.
    pub view: Option<[f64; 3]>,
    /// Its tab group, by its place among the window's `groups`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<usize>,
}

/// `n` finite numbers.
fn numbers<const N: usize>(v: Option<&Value>) -> Option<[f64; N]> {
    let list = v?.as_array().filter(|a| a.len() == N)?;
    let mut out = [0.0; N];
    for (slot, n) in out.iter_mut().zip(list) {
        *slot = n.as_f64().filter(|n| n.is_finite())?;
    }
    Some(out)
}

/// A rectangle a window or a screen can have: on a sane part of the plane, neither empty nor huge.
fn rect(v: Option<&Value>) -> Option<[f32; 4]> {
    let r = numbers::<4>(v)?.map(|n| n as f32);
    (r[0].abs() <= FAR && r[1].abs() <= FAR && SIDE.contains(&r[2]) && SIDE.contains(&r[3])).then_some(r)
}

/// A short text without control characters (`None`: not one, or longer than `max`).
fn text(v: Option<&Value>, max: usize) -> Option<String> {
    v?.as_str().filter(|s| !s.is_empty() && s.len() <= max && !s.contains(char::is_control)).map(str::to_string)
}

/// An id: letters, digits, `-` and `_`, at most 64 of them.
fn id(v: Option<&Value>) -> Option<String> {
    text(v, 64).filter(|f| f.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
}

impl SavedTab {
    fn read(v: &Value) -> Option<Self> {
        let path = text(v.get("path"), 4096);
        let server = text(v.get("server"), 512).filter(|s| s.starts_with("ws://") || s.starts_with("wss://"));
        let (server, file) = server.zip(id(v.get("file"))).unzip();
        let recovery = id(v.get("recovery")).filter(|_| path.is_none() && file.is_none());
        let branch = id(v.get("branch")).filter(|_| path.is_some() || recovery.is_some());
        if path.is_none() && file.is_none() && recovery.is_none() {
            return None;
        }
        let page = v.get("page").and_then(Value::as_u64).map_or(0, |p| p.min(100_000) as usize);
        let far = |n: f64| n.clamp(-1e9, 1e9);
        let view = numbers::<3>(v.get("view")).map(|[x, y, z]| [far(x), far(y), z.clamp(ViewState::MIN_ZOOM, ViewState::MAX_ZOOM)]);
        // Checked against the window's groups when it is read.
        let group = v.get("group").and_then(Value::as_u64).and_then(|g| usize::try_from(g).ok());
        Some(Self { path, branch, server, file, recovery, page, view, group })
    }

    /// The same file (and branch) as `other`.
    fn is(&self, other: &SavedTab) -> bool {
        match (&self.path, &other.path) {
            (Some(a), Some(b)) => a == b && self.branch == other.branch,
            (None, None) => self.file == other.file && self.server == other.server && self.recovery == other.recovery && self.branch == other.branch,
            _ => false,
        }
    }

    /// The file's name, for a message.
    fn name(&self) -> String {
        let path =
            self.path.as_deref().map(|p| std::path::Path::new(p).file_name().map_or_else(|| p.to_string(), |f| f.to_string_lossy().into_owned()));
        path.or_else(|| self.file.clone()).unwrap_or_else(|| "Unsaved file".into())
    }
}

impl SavedWindow {
    fn read(v: &Value) -> Option<Self> {
        v.as_object()?;
        let flag = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        let mut tabs: Vec<SavedTab> = Vec::new();
        let listed = v.get("tabs").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        // The tab in front keeps its place when tabs before it are dropped.
        let asked = v.get("front").and_then(Value::as_u64).unwrap_or(0);
        let mut front = 0;
        for (i, tab) in listed.iter().take(4 * MAX_TABS).enumerate() {
            let Some(tab) = SavedTab::read(tab).filter(|t| tabs.len() < MAX_TABS && !tabs.iter().any(|o| o.is(t))) else { continue };
            if i as u64 <= asked {
                front = tabs.len();
            }
            tabs.push(tab);
        }
        let listed = v.get("groups").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        // A malformed group is skipped; tabs keep naming the groups they named (by their saved place).
        let mut groups: Vec<SavedGroup> = Vec::new();
        let places: Vec<Option<usize>> = listed
            .iter()
            .take(MAX_TABS)
            .map(|g| {
                let g = SavedGroup::read(g)?;
                groups.push(g);
                Some(groups.len() - 1)
            })
            .collect();
        for tab in &mut tabs {
            tab.group = tab.group.and_then(|g| places.get(g).copied().flatten());
        }
        Some(Self {
            rect: rect(v.get("rect")),
            maximized: flag("maximized"),
            fullscreen: flag("fullscreen"),
            monitor: rect(v.get("monitor")),
            scale: v.get("scale").and_then(Value::as_f64).map(|s| s as f32).filter(|s| SCALE.contains(s)),
            tabs,
            front,
            left_tab: text(v.get("leftTab"), 32).unwrap_or_default(),
            right_tab: text(v.get("rightTab"), 32).unwrap_or_default(),
            left_collapsed: flag("leftCollapsed"),
            panel_widths: numbers::<2>(v.get("panelWidths")).map(|w| w.map(|w| (w as f32).clamp(0.0, 10_000.0))),
            groups,
        })
    }
}

impl SavedSession {
    /// What of `v` is a usable saved session (nothing, for anything else).
    pub fn read(v: &Value) -> Self {
        let listed = v.get("windows").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        Self { windows: listed.iter().take(4 * MAX_WINDOWS).filter_map(SavedWindow::read).take(MAX_WINDOWS).collect() }
    }

    /// How many tabs it would open.
    pub fn tabs(&self) -> usize {
        self.windows.iter().map(|w| w.tabs.len()).sum()
    }
}

impl<'de> Deserialize<'de> for SavedSession {
    /// Junk here never costs the other preferences.
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(Value::deserialize(d).map(|v| Self::read(&v)).unwrap_or_default())
    }
}

/// One of your online files on its way back into a restored window.
struct Pending {
    /// The live session joining it.
    session: u64,
    /// Which of the restored windows it belongs to, and whether it is the tab in front there.
    window: usize,
    front: bool,
    tab: SavedTab,
    /// The tab before it in its window (`None`: it leads).
    after: Option<u64>,
    /// The tab group it goes in (made again as it was when the group is gone by then).
    group: Option<crate::tab_groups::TabGroup>,
}

/// A restored online file that arrived from its server, or the tab of one whose server couldn't
/// be reached ([`Session::restore_arrivals`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arrival {
    /// The open document.
    pub uid: u64,
    /// Which of the restored windows it belongs to (as `session.restore` listed them).
    pub window: usize,
    /// It was the tab in front there.
    pub front: bool,
    /// The tab of the file that couldn't be reached whose place it takes (Try again worked): it
    /// goes in that tab's window, in front where that tab was (`window` and `front` say nothing
    /// then).
    pub replaces: Option<u64>,
}

/// One of your online files whose server couldn't be reached when the session was restored: a tab
/// of its own in its place, an empty document that can't be edited, until Try again
/// (`session.retry`) joins it from its record. Closing the tab forgets it.
#[derive(Clone, Debug, PartialEq)]
pub struct Unreachable {
    /// The tab's document.
    pub uid: u64,
    /// The file, with the page and view it opens on.
    pub tab: SavedTab,
    /// The file's name, and why its server couldn't be reached.
    pub name: String,
    pub reason: String,
    /// The join Try again started, while it is on its way.
    pub session: Option<u64>,
}

/// A restored window for the interface to place: what was saved of it, its tabs that are open
/// (documents, in order) and the one in front.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub saved: SavedWindow,
    pub docs: Vec<u64>,
    pub front: Option<u64>,
}

/// What a session knows about restoring.
#[derive(Default)]
pub struct State {
    /// The session of the last run, when this run started without restoring it: what
    /// `session.restore` brings back (once).
    pub last: Option<SavedSession>,
    /// Untouched copies found by desktop recovery, opened only when their tab is restored.
    pub clean_copies: std::collections::HashMap<String, std::path::PathBuf>,
    /// The windows `session.restore` opened the tabs of, until the interface places them, and
    /// how many files were gone.
    pub placing: Option<(Vec<Placed>, usize)>,
    pending: Vec<Pending>,
    unreachable: Vec<Unreachable>,
}

impl State {
    /// The online file that couldn't be reached whose tab document `uid` is.
    pub fn unreachable(&self, uid: u64) -> Option<&Unreachable> {
        self.unreachable.iter().find(|u| u.uid == uid)
    }

    /// The tabs of online files that couldn't be reached (closed ones may linger until the next
    /// [`Session::restore_arrivals`]).
    pub fn unreachable_tabs(&self) -> impl Iterator<Item = &Unreachable> {
        self.unreachable.iter()
    }

    /// Tab group `id` was ungrouped: the online files on their way no longer go in it.
    pub(crate) fn leave_group(&mut self, id: u64) {
        for p in &mut self.pending {
            if p.group.as_ref().is_some_and(|g| g.id == id) {
                p.group = None;
            }
        }
    }

    /// Tab group `g` was named, coloured or folded: the online files on their way that go in it
    /// make it again (when it is gone by then) and save it as it is now.
    pub(crate) fn group_changed(&mut self, g: &crate::tab_groups::TabGroup) {
        for saved in self.pending.iter_mut().filter_map(|p| p.group.as_mut()).filter(|s| s.id == g.id) {
            saved.name = g.name.clone();
            saved.color = g.color;
            saved.folded = g.folded;
        }
    }

    /// The tab groups the online files on their way go in (by their join), for a batch to put back
    /// when it fails ([`Self::put_back_groups`]).
    pub(crate) fn pending_groups(&self) -> Vec<(u64, Option<crate::tab_groups::TabGroup>)> {
        self.pending.iter().map(|p| (p.session, p.group.clone())).collect()
    }

    /// The groups of the online files still on their way as [`Self::pending_groups`] gave them.
    pub(crate) fn put_back_groups(&mut self, groups: Vec<(u64, Option<crate::tab_groups::TabGroup>)>) {
        for (session, group) in groups {
            if let Some(p) = self.pending.iter_mut().find(|p| p.session == session) {
                p.group = group;
            }
        }
    }

    /// Try again is joining a file that couldn't be reached.
    pub fn retrying(&self) -> bool {
        self.unreachable.iter().any(|u| u.session.is_some())
    }

    /// The online files still on their way, with the restored window each belongs to: a session
    /// saved meanwhile keeps them.
    pub fn joining(&self) -> impl Iterator<Item = (usize, &SavedTab)> {
        self.pending.iter().map(|p| (p.window, &p.tab))
    }

    /// A window's tabs for a saved session: its open tabs (`open`: each with its document, in
    /// order) and, each in its saved place among them, the online files still on their way to the
    /// restored windows `here` says are this one. One whose tab before it was closed meanwhile goes
    /// last. With it, which of them is to be in front: one on its way that was (it comes to the
    /// front when it arrives).
    pub fn with_joining(&self, open: Vec<(u64, SavedTab)>, here: impl Fn(usize) -> bool) -> (Vec<SavedTab>, Option<usize>) {
        let (tabs, front) = self.interleave(open, here);
        (tabs.into_iter().map(|(_, tab)| tab).collect(), front)
    }

    /// [`Self::with_joining`], each tab with where it comes from.
    fn interleave(&self, open: Vec<(u64, SavedTab)>, here: impl Fn(usize) -> bool) -> (Vec<(Source, SavedTab)>, Option<usize>) {
        let mine: Vec<&Pending> = self.pending.iter().filter(|p| here(p.window)).collect();
        let waiting = |after: Option<u64>| {
            mine.iter().filter(move |p| p.after == after).map(|p| (Source::Joining(p.group.as_ref().map(|g| g.id)), p.tab.clone()))
        };
        let placed: Vec<u64> = open.iter().map(|(uid, _)| *uid).collect();
        let mut tabs: Vec<(Source, SavedTab)> = waiting(None).collect();
        for (uid, tab) in open {
            tabs.push((Source::Open(uid), tab));
            tabs.extend(waiting(Some(uid)));
        }
        let lost = mine.iter().filter(|p| p.after.is_some_and(|a| !placed.contains(&a)));
        tabs.extend(lost.map(|p| (Source::Joining(p.group.as_ref().map(|g| g.id)), p.tab.clone())));
        let front = mine.iter().find(|p| p.front).and_then(|p| tabs.iter().position(|(s, t)| matches!(s, Source::Joining(_)) && *t == p.tab));
        (tabs, front)
    }
}

/// Where a tab of a saved window comes from: an open document, or an online file on its way back
/// (with the id of the tab group it goes in).
#[derive(Clone, Copy)]
enum Source {
    Open(u64),
    Joining(Option<u64>),
}

/// Show `tab`'s page and view in its document.
fn show(ds: &mut DocState, tab: &SavedTab) {
    let page = ds.doc.pages.get(tab.page).copied().filter(|p| !ds.doc.is_divider(*p));
    if page.is_some_and(|p| p != ds.page) {
        ds.selection.clear();
    }
    let shown = page.unwrap_or(ds.page);
    ds.show_views(page, tab.view.map(|[cx, cy, zoom]| (shown, (cx, cy, zoom))));
}

impl Session {
    /// Open document `d` as a tab of a saved session (`None`: one that was never saved, or a
    /// branch of one).
    pub fn saved_tab(&self, d: &DocState) -> Option<SavedTab> {
        self.saved_tab_with_copy(d, None)
    }

    /// An untouched local tab that needs a session copy on a keep-enabled quit.
    pub fn keep_clean_tab(&self, d: &DocState) -> bool {
        self.prefs.keep_unsaved && d.branch_of.is_none() && d.path.is_none() && self.saved_tab(d).is_none() && !crate::branches::needs_copy(self, d)
    }

    /// Include a pathless tab when its document is kept in the named recovery run.
    pub fn saved_tab_with_copy(&self, d: &DocState, run: Option<&str>) -> Option<SavedTab> {
        // An online file that couldn't be reached stays where it is, to be joined at the next start.
        if let Some(u) = self.restore.unreachable(d.uid) {
            return Some(u.tab.clone());
        }
        let page = d.doc.pages.iter().position(|p| *p == d.page).unwrap_or(0);
        let view = Some([d.view.cx, d.view.cy, d.view.zoom]);
        let (main, branch) = match &d.branch_of {
            Some((uid, id)) => (self.docs.iter().find(|m| m.uid == *uid)?, Some(id.clone())),
            None => (d, None),
        };
        let online = || self.online_of(main.uid).map(|(server, file, _)| (server, file));
        let (server, file) = if main.path.is_some() { (None, None) } else { online().unzip() };
        if branch.is_some() && file.is_some() {
            return None;
        }
        let recovery = if main.path.is_none() && file.is_none() {
            let run = run.filter(|_| self.prefs.keep_unsaved || crate::branches::needs_copy(self, main))?;
            Some(recovery_key(run, main.uid))
        } else {
            None
        };
        Some(SavedTab { path: main.path.clone(), branch, server, file, recovery, page, view, group: None })
    }

    /// A window's tabs for a saved session ([`State::with_joining`]: its open tabs `open` and the
    /// online files on their way to it), which of them is in front (`active`, or one on its way that
    /// was) and its tab groups in the order they come, each tab naming the place of its group
    /// there. A file on its way keeps the group it goes in, even one none of the open tabs is in.
    pub fn saved_window_tabs(
        &self,
        open: Vec<(u64, SavedTab)>,
        active: Option<u64>,
        here: impl Fn(usize) -> bool,
    ) -> (Vec<SavedTab>, Option<usize>, Vec<SavedGroup>) {
        let (tabs, waiting_front) = self.restore.interleave(open, here);
        let front = waiting_front.or_else(|| tabs.iter().position(|(s, _)| matches!(s, Source::Open(uid) if Some(*uid) == active)));
        // A group's own state, or as it was saved when it is only on its way (none of it is open).
        let group = |id: u64| {
            let on_way = || self.restore.pending.iter().filter_map(|p| p.group.as_ref()).find(|g| g.id == id);
            self.tab_groups.get(id).or_else(on_way).map(|g| SavedGroup { name: g.name.clone(), color: g.color.into(), folded: g.folded })
        };
        let (mut ids, mut groups): (Vec<u64>, Vec<SavedGroup>) = (Vec::new(), Vec::new());
        let mut out = Vec::with_capacity(tabs.len());
        for (source, mut tab) in tabs {
            let id = match source {
                Source::Open(uid) => self.tab_groups.of(uid).map(|g| g.id),
                Source::Joining(id) => id,
            };
            tab.group = id.and_then(|id| {
                ids.iter().position(|i| *i == id).or_else(|| {
                    groups.push(group(id)?);
                    ids.push(id);
                    Some(groups.len() - 1)
                })
            });
            out.push(tab);
        }
        (out, front, groups)
    }

    /// Move open document `uid` to just after document `after` (`None`: before every other).
    fn tab_after(&mut self, uid: u64, after: Option<u64>) {
        let active = self.docs.get(self.active).map(|d| d.uid);
        let Some(from) = self.docs.iter().position(|d| d.uid == uid) else { return };
        let d = self.docs.remove(from);
        let to = match after {
            Some(a) => self.docs.iter().position(|d| d.uid == a).map_or(self.docs.len(), |i| i + 1),
            None => 0,
        };
        self.docs.insert(to, d);
        self.active = self.docs.iter().position(|d| Some(d.uid) == active).unwrap_or(self.active);
    }

    /// Put open document `uid` in the place of tab `was`, which closes; the tab in front stays in
    /// front (`uid`, when it was `was`).
    fn replace_tab(&mut self, was: u64, uid: u64) {
        let active = self.docs.get(self.active).map(|d| if d.uid == was { uid } else { d.uid });
        let Some(from) = self.docs.iter().position(|d| d.uid == uid) else { return };
        let d = self.docs.remove(from);
        match self.docs.iter().position(|d| d.uid == was) {
            Some(at) => self.docs[at] = d,
            None => self.docs.insert(from, d),
        }
        // It keeps the tab's group too.
        self.tab_groups.replace(was, uid);
        let last = self.docs.len().saturating_sub(1);
        self.active = active.and_then(|a| self.docs.iter().position(|d| d.uid == a)).unwrap_or(self.active.min(last));
    }

    /// Tab `uid` closed: when it was an online file that couldn't be reached, it is forgotten, and
    /// a Try again on its way is called off at once (the file mustn't open after all).
    pub(crate) fn restore_closed(&mut self, uid: u64) {
        let Some(k) = self.restore.unreachable.iter().position(|u| u.uid == uid) else { return };
        if let Some(session) = self.restore.unreachable.remove(k).session {
            self.live.end(session);
        }
    }

    /// Open a tab for online file `tab`, whose server couldn't be reached (`reason`): an empty
    /// document named after the file, which can't be edited, last among the tabs. Its uid.
    fn unreachable_tab(&mut self, tab: &SavedTab, reason: String) -> u64 {
        let (server, file) = (tab.server.as_deref().unwrap_or_default(), tab.file.as_deref().unwrap_or_default());
        let name = self.online_record(server, file).map(|f| f.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| tab.name());
        let ds = DocState::new(Document::new(name.clone()), None);
        let uid = ds.uid;
        self.docs.push(ds);
        self.restore.unreachable.push(Unreachable { uid, tab: tab.clone(), name, reason, session: None });
        uid
    }

    /// The restored online files that arrived from their servers since the last call, each in
    /// its place among the tabs with its page and view; one whose server couldn't be reached
    /// comes back as a tab there all the same, which says why ([`Unreachable`]). A file Try again
    /// joined takes the place of its tab; one that can't be reached again leaves its tab saying
    /// why. The interface puts them in their windows.
    pub fn restore_arrivals(&mut self) -> Vec<Arrival> {
        let mut out = self.retried();
        // In saved order: the ones still to look at follow `p` in its window.
        let mut rest = std::collections::VecDeque::from(std::mem::take(&mut self.restore.pending));
        while let Some(p) = rest.pop_front() {
            let live = self.live.get(p.session).map(|l| (l.doc_uid, l.status.clone()));
            let uid = match live {
                Some((Some(uid), _)) if self.docs.iter().any(|d| d.uid == uid) => {
                    self.tab_after(uid, p.after);
                    if let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid) {
                        show(ds, &p.tab);
                    }
                    uid
                }
                Some((_, status)) if status.active() => {
                    self.restore.pending.push(p);
                    continue;
                }
                Some((_, status @ Status::Failed { .. })) => {
                    // Its tab says why, and tries again from there.
                    self.live.end(p.session);
                    let uid = self.unreachable_tab(&p.tab, status.label());
                    self.tab_after(uid, p.after);
                    uid
                }
                gone => {
                    let why = gone.map(|(_, status)| format!(": {}", status.label())).unwrap_or_default();
                    self.message = Some(format!("{} couldn't be reopened from its server{why}", p.tab.name()));
                    continue;
                }
            };
            // The tabs that follow it there come after it (those before it, still on their way,
            // keep their place ahead of it).
            for later in rest.iter_mut().filter(|l| l.window == p.window && l.after == p.after) {
                later.after = Some(uid);
            }
            if let Some(g) = &p.group {
                // Its group was gone (none of its other tabs came back yet): it is made again,
                // for the tabs of it still on their way too.
                let id = if self.tab_groups.get(g.id).is_some() {
                    g.id
                } else {
                    let id = self.tab_groups.create(&[], g.name.clone(), Some(g.color), g.folded);
                    for later in rest.iter_mut().chain(self.restore.pending.iter_mut()).filter_map(|l| l.group.as_mut()).filter(|l| l.id == g.id) {
                        later.id = id;
                    }
                    id
                };
                self.tab_groups.add(id, &[uid]);
            }
            // In its group, or out of one its neighbours went into meanwhile: groups stay whole.
            self.normalize_tab_groups();
            out.push(Arrival { uid, window: p.window, front: p.front, replaces: None });
        }
        out
    }

    /// What became of the joins Try again started: a file that arrived takes its tab's place, on
    /// the saved page and view; one that failed leaves its tab saying why. A tab closed meanwhile
    /// is forgotten and its join called off (a file that arrived anyway stays open in a tab of
    /// its own).
    fn retried(&mut self) -> Vec<Arrival> {
        let mut out = Vec::new();
        for mut u in std::mem::take(&mut self.restore.unreachable) {
            let open = self.docs.iter().any(|d| d.uid == u.uid);
            let Some(session) = u.session else {
                if open {
                    self.restore.unreachable.push(u);
                }
                continue;
            };
            let live = self.live.get(session).map(|l| (l.doc_uid, l.status.clone()));
            match live {
                Some((Some(uid), _)) if self.docs.iter().any(|d| d.uid == uid) => {
                    if open {
                        self.replace_tab(u.uid, uid);
                        // Files still on their way that were to follow the tab follow the file.
                        for p in self.restore.pending.iter_mut().filter(|p| p.after == Some(u.uid)) {
                            p.after = Some(uid);
                        }
                        if let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid) {
                            show(ds, &u.tab);
                        }
                        out.push(Arrival { uid, window: 0, front: false, replaces: Some(u.uid) });
                    }
                }
                Some((_, status)) if status.active() => {
                    if open {
                        self.restore.unreachable.push(u);
                    } else {
                        self.live.end(session);
                    }
                }
                failed => {
                    if let Some((_, status)) = failed {
                        u.reason = status.label();
                        self.live.end(session);
                    }
                    u.session = None;
                    if open {
                        self.restore.unreachable.push(u);
                    }
                }
            }
        }
        out
    }
}

/// Why a join couldn't start, for the tab that says so (without the command's name).
fn why(e: &EngineError) -> String {
    match e {
        EngineError::BadParams { msg, .. } | EngineError::Disabled(_, msg) | EngineError::Other(msg) => msg.clone(),
        e => e.to_string(),
    }
}

/// How `tab` came back.
enum Opened {
    Doc(u64),
    Joining(u64),
    /// An online file whose server couldn't be reached, and why.
    Unreachable(String),
    Missing,
}

fn open(s: &mut Session, tab: &SavedTab) -> Opened {
    if let Some(key) = &tab.recovery {
        let main = if let Some(d) = s.docs.iter().find(|d| d.recovered_from.as_ref() == Some(key)) {
            d.uid
        } else {
            let Some(path) = s.restore.clean_copies.get(key) else { return Opened::Missing };
            let Ok((mut d, _)) = crate::cmd::file::recovered(&path.to_string_lossy()) else { return Opened::Missing };
            d.mark_saved();
            d.recovered_from = Some(key.clone());
            let uid = d.uid;
            s.docs.push(d);
            s.restore.clean_copies.remove(key);
            uid
        };
        return match &tab.branch {
            Some(branch) => crate::branches::open_tab(s, main, branch).map_or(Opened::Missing, |i| Opened::Doc(s.docs[i].uid)),
            None => Opened::Doc(main),
        };
    }
    let uid_at =
        |s: &Session, r: &Value| r.get("index").or(r.get("document")).and_then(Value::as_u64).and_then(|i| s.docs.get(i as usize)).map(|d| d.uid);
    if let Some(path) = &tab.path {
        let was_open: Vec<u64> = s.docs.iter().map(|d| d.uid).collect();
        let opened = crate::cmd::file::open(s, &json!({"path": path})).and_then(|r| {
            let Some(main) = uid_at(s, &r) else { return Ok(None) };
            let Some(branch) = &tab.branch else { return Ok(Some(main)) };
            match crate::branches::open_tab(s, main, branch) {
                Ok(i) => Ok(s.docs.get(i).map(|d| d.uid)),
                Err(e) => {
                    // The file was opened only for its branch: it isn't a tab of the session.
                    if !was_open.contains(&main) {
                        let active = s.docs.get(s.active).map(|d| d.uid).filter(|u| *u != main);
                        s.docs.retain(|d| d.uid != main);
                        s.active = active.and_then(|u| s.docs.iter().position(|d| d.uid == u)).unwrap_or(s.docs.len().saturating_sub(1));
                    }
                    Err(e)
                }
            }
        });
        return match opened {
            Ok(uid) => uid.map_or(Opened::Missing, Opened::Doc),
            Err(e) => {
                log::info!("session restore: {e}");
                Opened::Missing
            }
        };
    }
    // One forgotten on this computer, or removed from its server, is gone.
    let (server, file) = (tab.server.as_deref().unwrap_or_default(), tab.file.as_deref().unwrap_or_default());
    if s.online_record(server, file).is_none() {
        return Opened::Missing;
    }
    match crate::online::open_file(s, &json!({"file": tab.file, "server": tab.server})) {
        Ok(r) => match (uid_at(s, &r), r.get("session").and_then(Value::as_u64)) {
            (Some(uid), _) => Opened::Doc(uid),
            (None, Some(session)) => Opened::Joining(session),
            (None, None) => Opened::Missing,
        },
        Err(e) => {
            log::info!("session restore: {e}");
            Opened::Unreachable(why(&e))
        }
    }
}

fn restore(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "session.restore";
    let saved = match p.get("session") {
        None | Some(Value::Null) => s.restore.last.take().unwrap_or_else(|| s.prefs.session.clone()),
        Some(v) if v.is_object() => SavedSession::read(v),
        Some(_) => {
            return Err(bad(CMD, "`session` must be a saved session: {windows: [{tabs: [{path, branch?} | {server, file} | {recovery, branch?}]}]}"));
        }
    };
    let was_open: Vec<u64> = s.docs.iter().map(|d| d.uid).collect();
    let (mut windows, mut missing, mut unreachable, mut joining, mut opened) = (Vec::new(), Vec::new(), Vec::new(), 0, 0);
    // The tabs take the saved order: each after the one placed before it.
    let (mut front_doc, mut last) = (None, None);
    for (k, w) in saved.windows.iter().enumerate() {
        let (mut docs, mut front) = (Vec::new(), None);
        // Its groups, for its tabs to join (one none of them came back to is gone again).
        let color = |c: &str| crate::tab_groups::color(c).unwrap_or(crate::tab_groups::COLORS[0]);
        let groups: Vec<u64> = w.groups.iter().map(|g| s.tab_groups.create(&[], g.name.clone(), Some(color(&g.color)), g.folded)).collect();
        let group_of = |tab: &SavedTab| tab.group.and_then(|g| groups.get(g)).copied();
        for (i, tab) in w.tabs.iter().enumerate() {
            let came = match open(s, tab) {
                // Its tab says why, and tries again from there.
                Opened::Unreachable(reason) => {
                    let uid = s.unreachable_tab(tab, reason);
                    unreachable.push(tab.name());
                    Opened::Doc(uid)
                }
                came => came,
            };
            match came {
                // A file is a tab of one window: the first that lists it.
                Opened::Doc(uid) if docs.contains(&uid) || windows.iter().any(|w: &Placed| w.docs.contains(&uid)) => {}
                Opened::Doc(uid) => {
                    let newly_opened = !was_open.contains(&uid);
                    if newly_opened {
                        opened += usize::from(s.restore.unreachable(uid).is_none());
                    }
                    if (newly_opened || tab.recovery.is_some())
                        && let Some(ds) = s.docs.iter_mut().find(|d| d.uid == uid)
                    {
                        show(ds, tab);
                    }
                    s.tab_after(uid, last);
                    if let Some(id) = group_of(tab) {
                        s.tab_groups.add(id, &[uid]);
                    }
                    docs.push(uid);
                    last = Some(uid);
                    if i == w.front {
                        front = Some(uid);
                    }
                }
                Opened::Joining(session) => {
                    joining += 1;
                    s.restore.pending.retain(|p| p.session != session);
                    let group = group_of(tab).and_then(|id| s.tab_groups.get(id)).cloned();
                    // A saved session lists it with the groups of its window as they are then.
                    let tab = SavedTab { group: None, ..tab.clone() };
                    s.restore.pending.push(Pending { session, window: k, front: i == w.front, tab, after: docs.last().copied(), group });
                }
                Opened::Missing | Opened::Unreachable(_) => missing.push(tab.name()),
            }
        }
        front_doc = front_doc.or(front).or(docs.first().copied());
        windows.push(Placed { saved: w.clone(), docs, front });
    }
    s.normalize_tab_groups();
    if let Some(i) = front_doc.and_then(|u| s.docs.iter().position(|d| d.uid == u)) {
        s.active = i;
    }
    let out = json!({"windows": windows.len(), "opened": opened, "joining": joining, "unreachable": unreachable, "missing": missing});
    if !windows.is_empty() {
        s.restore.placing = Some((windows, missing.len()));
        s.request_ui(CMD, json!({}));
    }
    Ok(out)
}

/// `session.retry`: join the online file of a tab whose server couldn't be reached again, from its
/// record (as its owner, never with a token kept anywhere else). The tab comes to the front; the
/// file takes its place when it arrives ([`Session::restore_arrivals`]).
fn retry(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "session.retry";
    let i = match p.get("index") {
        None | Some(Value::Null) => s.active,
        Some(v) => v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(CMD, "`index` must be a tab's place (0 for the first)"))?,
    };
    let uid = s.docs.get(i).map(|d| d.uid).ok_or_else(|| bad(CMD, "no tab there"))?;
    let Some(k) = s.restore.unreachable.iter().position(|u| u.uid == uid) else {
        return Err(bad(CMD, "that tab isn't an online file whose server couldn't be reached"));
    };
    s.active = i;
    if let Some(session) = s.restore.unreachable[k].session {
        return Ok(json!({"session": session, "status": "connecting"}));
    }
    let tab = s.restore.unreachable[k].tab.clone();
    let joined = crate::online::open_file(s, &json!({"file": tab.file, "server": tab.server}));
    let Some(u) = s.restore.unreachable.iter_mut().find(|u| u.uid == uid) else { return Err(bad(CMD, "that tab closed")) };
    match joined {
        Ok(r) => {
            let session = r.get("session").and_then(Value::as_u64);
            u.session = session;
            Ok(json!({"session": session, "status": r.get("status").cloned().unwrap_or(Value::Null)}))
        }
        Err(e) => {
            u.reason = why(&e);
            Err(e)
        }
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "session.restore",
            "Restore last session",
            "{session? (a saved session, as the control channel's `ui.inspect` gives it under `session.saved`: {windows: [{tabs: [{path, branch?} | {server, file} | {recovery, branch?}, page?, view?: [cx, cy, zoom], group? (its place in groups)], front?, groups?: [{name, color, folded}] (its tab groups), rect?: [x, y, width, height], scale? (pixels a point of its screen: rect is in its points; without it, in the main window's), maximized?, fullscreen?}]}; default: the one kept with the preferences, or the last run's when this run started without it)} → {windows, opened (tabs opened now), joining (your online files on their way from their servers), unreachable: [names of your online files whose server couldn't be reached: each is a tab all the same, which says why, until `session.retry`], missing: [names of files that are gone]}: opens the saved windows' tabs again in order, with their page and view (a recovery key names a copy kept at quit; a file opened independently keeps its current view), and the app puts them in their windows where they were (a window that would be off every screen moves onto one). An online file whose server fails the join later becomes such a tab too. Headless (CLI, MCP): the tabs only",
            false,
            restore
        ),
        spec!(
            "session.retry",
            "Try again",
            "{index? (the tab's place; default: the one in front)} → {session, status}: joins the online file of a tab whose server couldn't be reached when the session was restored again, from its record on this computer, and brings the tab to the front. When the file arrives it takes the tab's place, on the page and at the view it was left at; when the server still can't be reached, the tab says why. Closing the tab forgets it",
            false,
            retry
        ),
    ]
}
