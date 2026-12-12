//! Watchface layer names: checks layer names against our team's naming convention for a
//! Theme Studio handoff (`bg_` background, `time_` clock, `date_`, `comp_`
//! complications, `hand_` hands, `aod_` always-on-display, `label_` free label) on the
//! selection — or on the whole current page when nothing is selected. The prefixes are
//! our design-organisation convention, not a Huawei rule: Theme Studio assigns its
//! groups itself and slice names are its own numbered file names, so this only keeps
//! our layers recognisable before export. Checking only logs the findings, returns
//! them and remembers the checked layers for this panel/session only; fixing renames
//! just the layers with a known suggested name — and only from that last checked
//! scope, in the document it was checked in, whatever is selected by then (one undo
//! step, since one run is one undo step) — and leaves the rest for manual naming.

use figcraft_plugin_sdk::{Event, Input, Result, Value, call, close_ui, entry, json, log, notify, show_ui};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// Layers looked at in one run, at most (the `tidy-names` limit).
const MAX_LAYERS: usize = 10_000;

/// Findings detailed per run, at most: the same number caps the finding log lines, the
/// rename log lines and the findings in the returned JSON, so a run stays far below
/// the host's 1,000-log-line limit (a Fix run logs both findings and renames).
const MAX_REPORTED: usize = 200;

/// Names (plus suggestions) detailed in the returned JSON, at most, in UTF-8 bytes:
/// [`reported_count`] stops at this before the count cap when names are long.
const MAX_FINDINGS_BYTES: usize = 256 * 1024;

/// Hard backstop for one run's log, whatever is logged: lines and UTF-8 bytes (the host
/// allows 1,000 lines and 1 MiB; names in a line are also cut short, see [`short`]).
const MAX_LOG_LINES: usize = 450;
const MAX_LOG_BYTES: usize = 512 * 1024;

/// A name in a log line is cut at this many characters (plus an ellipsis) when longer.
const MAX_LOG_NAME_CHARS: usize = 60;

/// The prefixes a name in our Theme Studio handoff convention may start with.
const VALID_PREFIXES: &[&str] = &["bg_", "time_", "date_", "comp_", "hand_", "aod_", "label_"];

/// Whole-name corrections: the cleaned-up name on the left becomes the right one.
/// The first-token rules in [`suggest`] cover longer names (`battery_arc` and the like).
const EXACT: &[(&str, &str)] = &[
    ("background", "bg_main"),
    ("backdrop", "bg_main"),
    ("wallpaper", "bg_main"),
    ("bg", "bg_main"),
    ("dial", "bg_dial"),
    ("time", "time_main"),
    ("clock", "time_clock"),
    ("saat", "time_main"),
    ("date", "date_main"),
    ("tarih", "date_main"),
    ("aod", "aod_main"),
    ("label", "label_main"),
    ("text", "label_text"),
    ("title", "label_title"),
    ("steps", "comp_steps"),
    ("step", "comp_steps"),
    ("step_count", "comp_steps"),
    ("steps_count", "comp_steps"),
    ("adim", "comp_steps"),
    ("heart", "comp_hr"),
    ("heartbeat", "comp_hr"),
    ("heart_rate", "comp_hr"),
    ("heart_beat", "comp_hr"),
    ("hr", "comp_hr"),
    ("bpm", "comp_hr"),
    ("pulse", "comp_hr"),
    ("nabiz", "comp_hr"),
    ("battery", "comp_battery"),
    ("batt", "comp_battery"),
    ("battery_level", "comp_battery"),
    ("pil", "comp_battery"),
    ("weather", "comp_weather"),
    ("hava_durumu", "comp_weather"),
    ("temperature", "comp_temperature"),
    ("temp", "comp_temperature"),
    ("sicaklik", "comp_temperature"),
    ("calories", "comp_calories"),
    ("calorie", "comp_calories"),
    ("kcal", "comp_calories"),
    ("cal", "comp_calories"),
    ("distance", "comp_distance"),
    ("stress", "comp_stress"),
    ("spo2", "comp_spo2"),
    ("oxygen", "comp_spo2"),
    ("sleep", "comp_sleep"),
    ("weekday", "date_weekday"),
    ("day", "date_day"),
    ("month", "date_month"),
    ("year", "date_year"),
    ("hourhand", "hand_hour"),
    ("minutehand", "hand_minute"),
    ("secondhand", "hand_second"),
    ("akrep", "hand_hour"),
    ("yelkovan", "hand_minute"),
    ("saniye", "hand_second"),
];

/// One layer whose name breaks the convention.
struct Finding {
    id: u64,
    name: String,
    problem: String,
    suggested: Option<String>,
}

/// A layer's absolute geometry as `node.get` reports it in `absoluteBounds`:
/// (x, y, width, height) in page coordinates, rounded by the engine, so an unchanged
/// layer reports it identically. (The frame-relative `x`/`y` fields would miss a layer
/// recreated at the same local spot inside another frame.)
type Geometry = (f64, f64, f64, f64);

/// One layer as read at Fix time: (id, current name, current type, current absolute
/// geometry, sibling order still holds).
type Current = (u64, String, Option<String>, Option<Geometry>, bool);

/// A [`Current`] row borrowed, for partition's lookups.
type CurrentRef<'a> = (&'a str, Option<&'a str>, Option<Geometry>, bool);

/// Targeted membership fetches by (ancestor, name): the matching ids and their total,
/// or `None` when the fetch failed.
type TargetedCache = HashMap<(u64, String), Option<(HashSet<u64>, Option<u64>)>>;

/// One checked layer's remembered view: (id, name at the Check, scope root id, type
/// then, absolute geometry then, page id then, parent id where the scan saw one,
/// sibling context then, parent's name then). Name, type and geometry ride in the
/// same `node.get` reads the scan already makes; page and parent/siblings come from
/// `page.list` and the scan's own parent/children lists, so recording them costs no
/// extra calls either (a directly selected leaf's parent is resolved from a bounded
/// page sweep at capture — see `scan`).
type View = (u64, String, u64, Option<String>, Option<Geometry>, Option<u64>, Option<u64>, Option<Siblings>, Option<String>);

/// A layer's place among its parent's children: (index, previous sibling id, next
/// sibling id, parent's child count). The gate is the surviving-neighbour order, not
/// the index itself: recorded neighbours that still sit under the parent must still
/// precede/follow this layer — a deleted neighbour shifts the index harmlessly, a
/// recreated layer landing on the wrong side of a surviving neighbour fails. No
/// per-layer token exists to record instead: `crates/doc`'s `Node` has no guid/uuid
/// field (only the allocator `id`), inspect's `NODE_KEYS` has no such key, and the
/// `fig.guid` pluginData keys exist only on Figma-imported component mains
/// (upstream issue #3604 tracks a stable per-layer token).
type Siblings = (usize, Option<u64>, Option<u64>, usize);

/// One parent's children as an ordered list plus its id->index map (see [`parent_kids`]).
type KidsIndex = (Vec<u64>, HashMap<u64, usize>);

/// A scan's outcome: how many layers were looked at, and those whose names break the rules.
struct Scan {
    checked: usize,
    findings: Vec<Finding>,
    truncated: bool,
    whole_page: bool,
    /// Every layer looked at, flattened, as (id, name at the Check, scope root id,
    /// layer type then): a Check remembers these as the scope its Fix may touch. The
    /// root is the selected layer the entry was reached from, or, on a whole-page
    /// scan, its top-level layer.
    views: Vec<View>,
    /// The document the scan ran in (see [`active_document`]), if it answered.
    document: Option<u64>,
    /// That document's name then: a file refreshed from another path under the same
    /// tab usually changes it (see [`active_document`]).
    document_name: Option<String>,
    /// Whether layers inside the selection were included (always true for a
    /// whole-page scan, where every descendant is in scope by definition).
    children: bool,
    /// The page the scan ran on, when capture determined it: a panel Check whose
    /// page could not be determined arms no scope at all (see the panel handler).
    page: Option<u64>,
    /// A signature of each scope root's contents at scan time (see [`Fingerprint`]).
    fingerprint: Fingerprint,
}

/// How many of a root's first layers (depth-first) a root print samples.
const SENTINELS_PER_ROOT: usize = 8;

/// A scope this large may approach the host's per-callback budget — 100,000 counted
/// host calls and 1,000,000,000 fuel (`Limits` defaults in the plugin sandbox; every
/// ABI import counts). Warned about at Check time already, so the user learns before
/// pressing Fix that a run this size can be rolled back for budget.
const LARGE_SCOPE_VIEWS: usize = 8000;
const LARGE_SCOPE_ROOTS: usize = 2000;

fn large_scope(layers: usize, roots: usize) -> bool {
    layers > LARGE_SCOPE_VIEWS || roots > LARGE_SCOPE_ROOTS
}

/// The large-scope advice for a scope of this kind: a whole-page scope should be
/// narrowed by turning Whole page off or selecting a single frame; a selection scope
/// by selecting fewer layers. Shown in the panel note at Check time and logged at Fix.
fn large_scope_advice(whole_page: bool) -> &'static str {
    if whole_page { "turn off Whole current page and make a selection (an empty selection scans the page too)" } else { "select fewer layers" }
}

/// The panel note's large-scope suffix (empty when the scope is unremarkable): the
/// same thresholds and warning as the Fix log, shown at Check time already.
fn large_scope_suffix(layers: usize, roots: usize, whole_page: bool) -> String {
    if large_scope(layers, roots) {
        format!(
            " Large scope: a Fix run may approach the host call/fuel budget — narrow the scope ({}) and Check again.",
            large_scope_advice(whole_page)
        )
    } else {
        String::new()
    }
}

/// At most this many sentinel names are read from layers outside the checked scope;
/// names of checked layers themselves are already known and never cost a read.
const SENTINEL_READ_BUDGET: usize = 256;

/// One scope root's signature: the root's own name, every descendant count under it and
/// its first [`SENTINELS_PER_ROOT`] layers (id, and the name sampled for it when one was
/// read). With "include layers inside" off, only the root's presence and name are
/// recorded — descendants were not checked, so edits to them must not block a Fix.
#[derive(Clone, Debug, Default, PartialEq)]
struct RootPrint {
    root: u64,
    name: Option<String>,
    total: Option<u64>,
    first: Vec<(u64, Option<String>)>,
}

/// A signature of the checked roots' contents at Check time — per root, its name,
/// descendant total and first layers — against a document replaced on disk under the
/// same tab and document id, and against roots moved or deleted since. Root-scoped
/// (not page-scoped), so switching pages does not disturb it; see [`fingerprints_match`].
/// Residual limit, honestly: a replacement with the same document id, the same per-root
/// totals, first layers and root names — and the same names on every checked layer —
/// is indistinguishable from the checked document; at that point the layers renamed
/// are the checked ones in every observable respect.
#[derive(Clone, Debug, Default, PartialEq)]
struct Fingerprint {
    roots: Vec<RootPrint>,
}

/// The layers one Check looked at, with the name each had then: the only layers a later
/// Fix may touch, and only while they still carry that name — ids restart per document,
/// so the expected name is what binds the scope to the document it was checked in.
#[derive(Clone, Debug, PartialEq)]
struct Scope {
    views: Vec<View>,
    whole_page: bool,
    truncated: bool,
    /// The document the Check ran in: a Fix in any other document renames nothing, even
    /// where ids and names happen to match (`None`: checked before a document id could
    /// be bound, bound to no document at all).
    document: Option<u64>,
    /// That document's name at the Check: a refresh from another file under the same
    /// tab changes it even when the document id survives (see [`scope_belongs`]).
    document_name: Option<String>,
    /// Whether the Check included layers inside the selection: with it off, the
    /// fingerprint records only each root's presence and name (see [`RootPrint`]).
    children: bool,
    /// The roots' signature at Check time, advisory only: a Fix whose roots no longer
    /// match it counts and logs the stale roots, then judges every checked layer by
    /// name, type, geometry and (under a stale root) membership — the fingerprint
    /// itself renames and blocks nothing. See [`Fingerprint`].
    fingerprint: Fingerprint,
}

/// The last Check's scope in this panel/session, while this module stays loaded. It is
/// deliberately never persisted to settings: document ids restart from 1 in every
/// process, so a scope saved across a restart could bind to a different document that
/// happens to reuse the id (and the layer ids and names). The guest is single-threaded,
/// so this lock is never contended.
static CHECKED: Mutex<Option<Scope>> = Mutex::new(None);

/// One run's log budget: [`LogBudget::emit`] stops logging past the line/byte caps, so
/// reporting never pushes a run over the host's log limits and rolls its edits back.
struct LogBudget {
    lines: usize,
    bytes: usize,
}

impl LogBudget {
    fn new() -> Self {
        LogBudget { lines: 0, bytes: 0 }
    }

    fn emit(&mut self, line: &str) {
        if self.lines >= MAX_LOG_LINES || self.bytes + line.len() > MAX_LOG_BYTES {
            return;
        }
        self.lines += 1;
        self.bytes += line.len();
        log(line);
    }
}

/// `text` cut to [`MAX_LOG_NAME_CHARS`] characters plus an ellipsis, when it is longer:
/// keeps one log line's bytes bounded even for very long layer names.
fn short(text: &str) -> String {
    if text.chars().count() <= MAX_LOG_NAME_CHARS {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(MAX_LOG_NAME_CHARS).collect::<String>())
    }
}

/// Whether a panel Check's scan may arm a scope: only when it determined its page
/// (a scope without a recorded page cannot be verified at Fix time at all).
fn arm_scope(scan: &Scan) -> bool {
    scan.page.is_some()
}

/// Remember `scan`'s layers as the scope Fix may touch, for this panel/session only:
/// the scope is never persisted (see [`CHECKED`]), so a Fix in a later run or process
/// starts from no scope and asks for a fresh Check.
fn remember_scope(scan: &Scan) {
    let scope = Scope {
        views: scan.views.clone(),
        whole_page: scan.whole_page,
        truncated: scan.truncated,
        document: scan.document,
        document_name: scan.document_name.clone(),
        children: scan.children,
        fingerprint: scan.fingerprint.clone(),
    };
    match CHECKED.lock() {
        Ok(mut slot) => *slot = Some(scope),
        Err(poisoned) => *poisoned.into_inner() = Some(scope),
    }
}

/// Forget the remembered scope: a panel Check disarms the previous one before it
/// scans, so a failed Check can never leave an older scope armed for its Fix button.
fn clear_scope() {
    match CHECKED.lock() {
        Ok(mut slot) => *slot = None,
        Err(poisoned) => *poisoned.into_inner() = None,
    }
}

/// The last checked scope of this panel/session, if a Check ran in it.
fn remembered_scope() -> Option<Scope> {
    match CHECKED.lock() {
        Ok(slot) => slot.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    }
}

/// The document active for this run as (id, name), from `doc.list` — the read-only
/// command the manifest asks permission for exactly to learn which open document a
/// checked scope belongs to (a plugin gets each document's id, name and `active`,
/// never its path). The id is unique among the session's open documents, and survives
/// a file refresh of the same tab — the name is what changes then. `None` when no
/// document answers.
fn active_document(engine: EngineCall) -> Option<(u64, Option<String>)> {
    let docs = engine("doc.list", &json!({})).ok()?;
    let active = docs.as_array()?.iter().find(|d| d["active"].as_bool().unwrap_or(false))?;
    Some((active["id"].as_u64()?, active["name"].as_str().map(|name| name.to_string())))
}

/// Whether a Fix running against document `active` may rename anything from `scope`
/// at all: the scope belongs only to the document it was checked in, by id alone. The
/// document name is deliberately not gated on: a first save or Save As renames an
/// untitled document to its file name under the same tab and id, and Fix must still
/// run there (the name stays in the scope and the results as information only). An
/// unbound scope (checked by a build with no document id to bind) belongs to no
/// document, this one included. This gate stays batch-wide: document identity is
/// about the whole scope, unlike the per-root fingerprint below. `doc.list`'s dirty
/// flag cannot separate a refresh from a save (both end clean), so it gates nothing
/// either; a same-tab refresh is covered only as far as the fingerprint and the
/// per-layer name gate reach (see [`Fingerprint`]).
/// The id of the page showing for this run, from `page.list` (the read-only command
/// the manifest also asks permission for, to bind a checked scope to its page: the
/// page a layer was checked on is part of what Fix verifies, by fetching under the
/// recorded page id — never under whichever page happens to be showing at Fix time).
fn active_page(engine: EngineCall) -> Option<u64> {
    let pages = engine("page.list", &json!({})).ok()?;
    pages.as_array()?.iter().find(|p| p["current"].as_bool().unwrap_or(false)).and_then(|p| p["id"].as_u64())
}

fn scope_belongs(scope: &Scope, active: Option<u64>) -> bool {
    scope.document.is_some() && scope.document == active
}

/// One engine command call, as a function: the real host call in production, a fake in
/// tests (which records the roots a measurement is taken at — see the page-switch test).
type EngineCall = fn(&str, &Value) -> Result<Value>;

fn engine_call(command: &str, params: &Value) -> Result<Value> {
    call(command, params)
}

/// Layer names, types and geometries read in one run, each id read once: a large Fix
/// re-reads every checked layer for the fingerprint and again for the partition, and
/// a root that is itself a checked layer (the usual shallow case) would otherwise be
/// read twice more. The host allows 100,000 calls per callback, so a flat page's
/// worth of layers must not pay three reads per layer (see the large-scope warning).
/// A failed read is cached as a failure, distinct from a layer that is gone: the two
/// count differently in a Fix (`unreadable` vs `missing`).
struct NameCache {
    engine: EngineCall,
    layers: HashMap<u64, Read>,
}

impl NameCache {
    fn new(engine: EngineCall) -> Self {
        NameCache { engine, layers: HashMap::new() }
    }

    /// What layer `id` carries now, served from the cache after the first read.
    fn read(&mut self, id: u64) -> Read {
        if let Some(read) = self.layers.get(&id) {
            return read.clone();
        }
        let read = read_layer(self.engine, id);
        self.layers.insert(id, read.clone());
        read
    }

    /// The name layer `id` carries now, from the same single read as [`NameCache::read`].
    fn get(&mut self, id: u64) -> Option<String> {
        match self.read(id) {
            Read::Found(name, _, _) => Some(name),
            _ => None,
        }
    }
}

/// One layer read: its name, type and geometry as found, gone (the host answered but
/// the id is not there), or unreadable (the read itself failed).
#[derive(Clone, Debug, PartialEq)]
enum Read {
    Found(String, Option<String>, Option<Geometry>),
    Gone,
    Failed,
}

/// Reads layer `id` in one `node.get` (name, type and absolute geometry ride along free).
fn read_layer(engine: EngineCall, id: u64) -> Read {
    let node = match engine("node.get", &json!({"id": id, "fields": ["name", "type", "absoluteBounds"]})) {
        Ok(node) if node["id"].as_u64() == Some(id) => node,
        Ok(_) => return Read::Gone,
        Err(_) => return Read::Failed,
    };
    Read::Found(node["name"].as_str().unwrap_or_default().to_string(), node["type"].as_str().map(|t| t.to_string()), geometry_of(&node))
}

/// The absolute geometry in a `node.get` reply, when `absoluteBounds` is present in
/// full (pages report none; the field is a valid `node.get` field — engine inspect).
fn geometry_of(node: &Value) -> Option<Geometry> {
    let bounds = &node["absoluteBounds"];
    match (bounds["x"].as_f64(), bounds["y"].as_f64(), bounds["width"].as_f64(), bounds["height"].as_f64()) {
        (Some(x), Some(y), Some(w), Some(h)) => Some((x, y, w, h)),
        _ => None,
    }
}

/// One root measured now: its descendant total and first [`SENTINELS_PER_ROOT`] layer
/// ids, in depth-first order (`node.find` at that root answers both in one call, and
/// refuses a root that is not in the document — a moved or deleted root measures as
/// `None` here, never as another page's contents).
fn measure_root(engine: EngineCall, root: u64, limit: usize) -> Option<(u64, Vec<u64>)> {
    let found = engine("node.find", &json!({"root": root, "limit": limit})).ok()?;
    let total = found["total"].as_u64()?;
    let ids = found["ids"].as_array()?.iter().filter_map(Value::as_u64).collect();
    Some((total, ids))
}

/// The first layers' names for `ids`: a name already known from the checked views is
/// reused at capture time and read live (through `cache`) at measure time; names of
/// layers outside the scope are read live within `budget`, and left unsampled (`None`)
/// past it. Sampling the same positions both times keeps the two sides comparable.
fn sample_first(ids: &[u64], known: &HashMap<u64, &str>, live: bool, budget: &mut usize, cache: &mut NameCache) -> Vec<(u64, Option<String>)> {
    ids.iter()
        .map(|&id| match known.get(&id) {
            Some(&name) if !live => (id, Some(name.to_string())),
            Some(_) => (id, cache.get(id)),
            None if *budget > 0 => {
                *budget -= 1;
                (id, cache.get(id))
            }
            None => (id, None),
        })
        .collect()
}

/// The distinct scope roots of `views`, in first-seen order.
fn scope_roots(views: &[View]) -> Vec<u64> {
    let mut seen = HashSet::new();
    let mut roots = Vec::new();
    for view in views {
        let root = view.2;
        if seen.insert(root) {
            roots.push(root);
        }
    }
    roots
}

/// The signature of `roots` now (or at capture, with `live` false: checked names are
/// reused instead of re-read). With `deep` (layers inside the selection were checked)
/// each root also contributes its descendant total and first layers; without it, only
/// the root's presence and name — edits to unchecked descendants must not block a Fix.
/// A root that cannot be measured keeps no total, so a later successful measurement
/// mismatches it — never the other way round. `None` overall when `strict` (a Fix
/// measuring) and any root is gone.
fn fingerprint_for_roots(
    roots: &[u64],
    known: &HashMap<u64, &str>,
    live: bool,
    strict: bool,
    deep: bool,
    cache: &mut NameCache,
) -> Option<Fingerprint> {
    let mut budget = SENTINEL_READ_BUDGET;
    let mut prints = Vec::new();
    for &root in roots {
        let name = if live || !known.contains_key(&root) { cache.get(root) } else { known.get(&root).map(|name| name.to_string()) };
        if !deep {
            if strict && name.is_none() {
                return None;
            }
            prints.push(RootPrint { root, name, total: None, first: Vec::new() });
            continue;
        }
        match measure_root(cache.engine, root, SENTINELS_PER_ROOT) {
            Some((total, ids)) => {
                prints.push(RootPrint { root, name, total: Some(total), first: sample_first(&ids, known, live, &mut budget, cache) })
            }
            None if strict => return None,
            None => prints.push(RootPrint { root, name, total: None, first: Vec::new() }),
        }
    }
    Some(Fingerprint { roots: prints })
}

/// The roots worth fingerprinting, decided from the ancestry the scan itself just
/// walked (`parents`: child -> parent, built from the same `node.get` replies): a
/// root that sits inside another checked root adds nothing (its contents are already
/// covered by the ancestor's total and first layers), so it is dropped here — before
/// any `node.find` fetch is spent on it. The checked layers under it stay in the scope.
fn covered_roots(roots: &[u64], parents: &HashMap<u64, u64>) -> Vec<u64> {
    let set: HashSet<u64> = roots.iter().copied().collect();
    roots
        .iter()
        .filter(|&&root| {
            let mut cur = parents.get(&root).copied();
            let mut steps = 0;
            while let Some(p) = cur {
                if p != root && set.contains(&p) {
                    return false;
                }
                cur = parents.get(&p).copied();
                steps += 1;
                if steps > roots.len() + 4096 {
                    break;
                }
            }
            true
        })
        .copied()
        .collect()
}

/// The signature taken at capture: per (uncovered) root, its name, descendant total
/// and first layers, measured by [`fingerprint_for_roots`] over the deduped roots —
/// no descendant fetch is spent on a root another checked root already covers.
fn capture_fingerprint(engine: EngineCall, views: &[View], known: &HashMap<u64, &str>, deep: bool, parents: &HashMap<u64, u64>) -> Fingerprint {
    let roots = covered_roots(&scope_roots(views), parents);
    fingerprint_for_roots(&roots, known, false, false, deep, &mut NameCache::new(engine)).unwrap_or_default()
}

/// Whether one root measured now is still the root `expected` was taken from: the same
/// root name, descendant total and first layers (ids, and the sampled names where one
/// was taken).
fn root_print_matches(expected: &RootPrint, now: &RootPrint) -> bool {
    expected.root == now.root
        && (expected.name.is_none() || expected.name == now.name)
        && expected.total == now.total
        && expected.first.len() == now.first.len()
        && expected
            .first
            .iter()
            .zip(now.first.iter())
            .all(|((expected_id, expected_name), (id, name))| expected_id == id && (expected_name.is_none() || expected_name == name))
}

/// Whether the roots measured now are still the roots `expected` was taken from, all of
/// them. Root-scoped, so which page is showing never enters it. Production Fix goes
/// through [`matching_roots`] instead; this whole-fingerprint form is the tests' oracle.
#[cfg(test)]
fn fingerprints_match(expected: &Fingerprint, now: &Fingerprint) -> bool {
    expected.roots.len() == now.roots.len() && expected.roots.iter().zip(now.roots.iter()).all(|(expected, now)| root_print_matches(expected, now))
}

/// The checked roots whose print still matches, by root id. Matching roots are only
/// counted for the log and the result now: every checked layer, in a matching root or
/// not, goes through the per-layer name gate in `scan_ids` — a root renamed, edited
/// around or replaced since the Check no longer blocks its unchanged layers, and its
/// changed ones skip individually. Disk-replace protection therefore rests on the
/// document id, this fingerprint as an early warning, and the per-layer names; a
/// replacement preserving every checked name renames those layers (see [`Fingerprint`]).
fn matching_roots(expected: &Fingerprint, now: &Fingerprint) -> HashSet<u64> {
    let now: HashMap<u64, &RootPrint> = now.roots.iter().map(|print| (print.root, print)).collect();
    expected.roots.iter().filter(|print| now.get(&print.root).is_some_and(|now| root_print_matches(print, now))).map(|print| print.root).collect()
}

/// How completely one root's descendant ids are known from its single fetch: every
/// descendant (`Complete`), only the first `limit` of them (`Partial` — the total
/// says more exist), or nothing (`Failed` — the root cannot be searched at all).
#[derive(Clone, Debug)]
enum Membership {
    Complete(HashSet<u64>),
    Partial(HashSet<u64>),
    Failed,
}

/// A layer's membership of its root, as far as the fetch allows it to be decided.
#[derive(Clone, Copy, Debug, PartialEq)]
enum MemberState {
    Member,
    NotMember,
    Unknown,
}

/// Membership of `id` under `ancestor`, decided by one targeted
/// `node.find{root: ancestor, name}` fetch per (ancestor, name) pair, cached in
/// `cache`: the engine still walks the subtree, but the reply carries only matching
/// ids (at most the limit), so a page or parent with more layers than the limit
/// cannot push this layer past the cutoff the way a full-set fetch would. Present is
/// membership; absent with the match total fully returned is not; absent with the
/// total over the returned — or a failed fetch — decides nothing (`Unknown`).
fn targeted_state(engine: EngineCall, cache: &mut TargetedCache, ancestor: u64, name: &str, id: u64) -> MemberState {
    let fetched = cache.entry((ancestor, name.to_string())).or_insert_with(|| {
        match engine("node.find", &json!({"root": ancestor, "name": name, "limit": MAX_LAYERS})) {
            Ok(found) => {
                let set: HashSet<u64> = found["ids"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
                let total = found["total"].as_u64();
                Some((set, total))
            }
            Err(_) => None,
        }
    });
    match fetched {
        Some((set, _)) if set.contains(&id) => MemberState::Member,
        Some((set, Some(total))) if (*total as usize) <= set.len() => MemberState::NotMember,
        _ => MemberState::Unknown,
    }
}

/// Fetches `ancestor`'s descendant membership into `sets` unless it is already there:
/// one `node.find` at the layer limit serves the total and the full id set.
fn ensure_membership(engine: EngineCall, sets: &mut HashMap<u64, Membership>, ancestor: u64) {
    if sets.contains_key(&ancestor) {
        return;
    }
    let membership = match measure_root(engine, ancestor, MAX_LAYERS) {
        Some((total, ids)) => {
            let set: HashSet<u64> = ids.iter().copied().collect();
            if (ids.len() as u64) < total { Membership::Partial(set) } else { Membership::Complete(set) }
        }
        None => Membership::Failed,
    };
    sets.insert(ancestor, membership);
}

/// `parent`'s children as an ordered list plus an id->index map, built once per
/// distinct parent: `None` when the parent cannot be read. The read asks only for
/// `children` — engine-verified: `node_json_in` serializes children at its fixed
/// depth 1 regardless of fields, but applies the field filter to every node it
/// touches, so with `fields: ["children"]` each child comes back as a bare
/// `{"id": …}` (plus a `childCount` when it has children of its own) and no sibling
/// names ride along to blow the reply-size limit. `fields: ["name"]` (the previous
/// form) serialized every sibling's name as well.
fn parent_kids(engine: EngineCall, cache: &mut HashMap<u64, Option<KidsIndex>>, parent: u64) -> Option<&KidsIndex> {
    cache
        .entry(parent)
        .or_insert_with(|| {
            let node = engine("node.get", &json!({"id": parent, "fields": ["children"]})).ok()?;
            if node["id"].as_u64() != Some(parent) {
                return None;
            }
            let kids: Vec<u64> = node["children"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_u64()).collect()).unwrap_or_default();
            let index: HashMap<u64, usize> = kids.iter().enumerate().map(|(i, kid)| (*kid, i)).collect();
            Some((kids, index))
        })
        .as_ref()
}

/// Whether `id` still sits between the same surviving neighbours it had at the
/// Check: a recorded neighbour that is still under this parent must still precede
/// (previous) or follow (next) it; a neighbour that left or was deleted imposes
/// nothing, so deleting a preceding sibling — which shifts `id`'s index but not its
/// order against the survivors — never blocks it.
fn order_holds(index: &HashMap<u64, usize>, id: u64, expected: Siblings) -> bool {
    let Some(&pos) = index.get(&id) else {
        return false;
    };
    if let Some(prev) = expected.1
        && let Some(&prev_pos) = index.get(&prev)
        && prev_pos > pos
    {
        return false;
    }
    if let Some(next) = expected.2
        && let Some(&next_pos) = index.get(&next)
        && next_pos < pos
    {
        return false;
    }
    true
}

/// Whether `id`'s surviving-neighbour order still holds, from its parent's children
/// list (one id-only `node.get` per distinct parent, cached — see [`parent_kids`]:
/// `fields: ["children"]` returns ids only, so even a parent with very many children
/// cannot blow the reply limit with sibling names, and no weaker depth-first fallback
/// is needed). `None` when the parent cannot be read at all: undecidable, counted
/// unknown by the caller — never a guess from a weaker reading.
fn sibling_order(engine: EngineCall, kids_cache: &mut HashMap<u64, Option<KidsIndex>>, parent: u64, id: u64, expected: Siblings) -> Option<bool> {
    parent_kids(engine, kids_cache, parent).map(|(_, index)| order_holds(index, id, expected))
}

/// Resolves `target`'s parent by descending from `page`: at each branch, a targeted
/// `node.find{root: branch_child, name: target_name}` says which child subtree holds
/// the target (the engine's name filter is a case-insensitive substring, and its
/// traversal counts the whole subtree while answering only matches), until the
/// branch whose own children list contains the target — that branch is the parent,
/// returned with its name and children. Descent only, for roots the bounded sweep
/// could not reach; `None` when no branch answers.
fn resolve_parent_descent(engine: EngineCall, page: u64, target: u64, target_name: &str) -> Option<(u64, String, Vec<u64>)> {
    let mut branch = page;
    for _ in 0..64 {
        let node = engine("node.get", &json!({"id": branch, "fields": ["name", "children"]})).ok()?;
        if node["id"].as_u64() != Some(branch) {
            return None;
        }
        let kids: Vec<u64> = node["children"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_u64()).collect()).unwrap_or_default();
        if kids.contains(&target) {
            return Some((branch, node["name"].as_str().unwrap_or_default().to_string(), kids));
        }
        let mut next = None;
        for kid in &kids {
            if let Ok(found) = engine("node.find", &json!({"root": kid, "name": target_name, "limit": MAX_LAYERS}))
                && found["ids"].as_array().is_some_and(|a| a.iter().filter_map(Value::as_u64).any(|id| id == target))
            {
                next = Some(*kid);
                break;
            }
        }
        branch = next?;
    }
    None
}

/// `id`'s membership of `root` under `sets`: present in a complete or partial set is
/// membership; absent from a complete set is not; absent from a partial set (the
/// fetch hit its limit below the total) or no set at all decides nothing — `Unknown`,
/// never counted as having left the root.
fn membership_state(sets: &HashMap<u64, Membership>, root: u64, id: u64) -> MemberState {
    match sets.get(&root) {
        Some(Membership::Complete(set)) => {
            if set.contains(&id) {
                MemberState::Member
            } else {
                MemberState::NotMember
            }
        }
        Some(Membership::Partial(set)) => {
            if set.contains(&id) {
                MemberState::Member
            } else {
                MemberState::Unknown
            }
        }
        _ => MemberState::Unknown,
    }
}

/// The checked roots as they are now, measured the way [`fingerprint_for_roots`] takes
/// them at capture (same sampling, names through `cache`), plus each root's descendant
/// membership set from the same single fetch per root (at the layer limit, so the
/// fetch's total and first layers and the full id set all come from one call): a root
/// that cannot be measured keeps no total, so it matches nothing checked, and its
/// membership is `Failed`.
fn measure_scope_fingerprint(scope: &Scope, cache: &mut NameCache) -> (Fingerprint, HashMap<u64, Membership>) {
    let known: HashMap<u64, &str> = scope.views.iter().map(|(id, name, _, _, _, _, _, _, _)| (*id, name.as_str())).collect();
    let mut budget = SENTINEL_READ_BUDGET;
    let mut prints = Vec::new();
    let mut sets: HashMap<u64, Membership> = HashMap::new();
    for expected in &scope.fingerprint.roots {
        let root = expected.root;
        let name = cache.get(root);
        if !scope.children {
            // No descendant set is fetched for a shallow root, so none is seeded: an
            // absent set reads as Unknown (never a false NotMember), and parent
            // membership is fetched targetedly where it is actually asked.
            prints.push(RootPrint { root, name, total: None, first: Vec::new() });
            continue;
        }
        match measure_root(cache.engine, root, MAX_LAYERS) {
            Some((total, ids)) => {
                let first_ids: Vec<u64> = ids.iter().take(SENTINELS_PER_ROOT).copied().collect();
                let set: HashSet<u64> = ids.iter().copied().collect();
                sets.insert(root, if (ids.len() as u64) < total { Membership::Partial(set) } else { Membership::Complete(set) });
                prints.push(RootPrint { root, name, total: Some(total), first: sample_first(&first_ids, &known, true, &mut budget, cache) });
            }
            None => {
                sets.insert(root, Membership::Failed);
                prints.push(RootPrint { root, name, total: None, first: Vec::new() });
            }
        }
    }
    (Fingerprint { roots: prints }, sets)
}

/// `name` as lower snake_case ASCII, with no trailing "copy" left by duplicating.
fn slugify(name: &str) -> String {
    let mut words: Vec<&str> = name.split_whitespace().collect();
    loop {
        match words.as_slice() {
            [_, .., "copy"] => {
                words.pop();
            }
            [_, .., "copy", n] if n.chars().all(|c| c.is_ascii_digit()) => {
                words.truncate(words.len() - 2);
            }
            _ => break,
        }
    }
    let mut out = String::new();
    for ch in words.join(" ").chars() {
        push_slug_char(&mut out, ch);
    }
    out.trim_end_matches('_').to_string()
}

/// One character into the slug: ASCII letters/digits stay (lower-cased), accented and
/// Turkish letters lose their marks, anything else becomes a `_` separator.
fn push_slug_char(out: &mut String, ch: char) {
    // 'İ'.to_lowercase() is 'i' plus a combining dot; the ASCII letter is what we keep.
    let c = ch.to_lowercase().next().unwrap_or(ch);
    if c.is_ascii_alphanumeric() {
        out.push(c);
        return;
    }
    if let Some(ascii) = unmarked(c) {
        out.push_str(ascii);
        return;
    }
    if !out.is_empty() && !out.ends_with('_') {
        out.push('_');
    }
}

/// The ASCII spelling of an accented letter (Turkish included), or `None`.
fn unmarked(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' | 'ŋ' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'ŕ' | 'ř' | 'ŗ' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' | 'ț' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'æ' => "ae",
        'œ' => "oe",
        _ => return None,
    })
}

/// Whether the cleaned-up name starts with a valid prefix and has something after it.
fn has_valid_prefix(slug: &str) -> bool {
    VALID_PREFIXES.iter().any(|p| slug.strip_prefix(p).is_some_and(|rest| !rest.is_empty()))
}

/// The known correction for a cleaned-up name with no valid prefix, if there is one.
fn suggest(slug: &str) -> Option<String> {
    if let Some(to) = EXACT.iter().find(|e| e.0 == slug).map(|e| e.1) {
        return Some(to.to_string());
    }
    if let Some(hand) = hand_suggestion(slug) {
        return Some(hand);
    }
    let (first, rest) = match slug.split_once('_') {
        Some((first, rest)) => (first, Some(rest)),
        None => (slug, None),
    };
    let with_rest = |prefix: &str, canonical: &str| match rest {
        Some(rest) => format!("{prefix}{canonical}_{rest}"),
        None => format!("{prefix}{canonical}"),
    };
    Some(match first {
        "background" | "backdrop" | "wallpaper" | "bg" => match rest {
            Some(rest) => format!("bg_{rest}"),
            None => "bg_main".to_string(),
        },
        "dial" => match rest {
            Some(rest) => format!("bg_dial_{rest}"),
            None => "bg_dial".to_string(),
        },
        "steps" | "step" | "adim" => with_rest("comp_", "steps"),
        "heart" | "heartbeat" | "hr" | "bpm" | "pulse" | "nabiz" => with_rest("comp_", "hr"),
        "battery" | "batt" | "pil" => with_rest("comp_", "battery"),
        "weather" | "hava" => with_rest("comp_", "weather"),
        "temperature" | "temp" | "sicaklik" => with_rest("comp_", "temperature"),
        "calories" | "calorie" | "kcal" | "cal" => with_rest("comp_", "calories"),
        "distance" => with_rest("comp_", "distance"),
        "stress" => with_rest("comp_", "stress"),
        "spo2" | "oxygen" => with_rest("comp_", "spo2"),
        "sleep" => with_rest("comp_", "sleep"),
        "text" => with_rest("label_", "text"),
        "title" => with_rest("label_", "title"),
        _ => return None,
    })
}

/// `hour_hand` (and `my_minute_hand`) becomes `hand_hour` (resp. `hand_minute`).
fn hand_suggestion(slug: &str) -> Option<String> {
    let head = slug.strip_suffix("_hand")?;
    let token = head.rsplit('_').next().unwrap_or(head);
    let canonical = match token {
        "hour" | "akrep" => "hour",
        "minute" | "min" | "yelkovan" => "minute",
        "second" | "sec" | "saniye" => "second",
        _ => return None,
    };
    Some(format!("hand_{canonical}"))
}

/// Why `name` breaks the convention and what it should become — `None` when it is fine.
fn analyze(name: &str) -> Option<(String, Option<String>)> {
    if name.trim().is_empty() {
        return Some(("empty name".to_string(), None));
    }
    let slug = slugify(name);
    if slug.is_empty() {
        return Some(("name has no letters or digits to keep".to_string(), None));
    }
    let valid = has_valid_prefix(&slug);
    let mut problems = Vec::new();
    if !valid {
        problems.push("no convention prefix (bg_/time_/date_/comp_/hand_/aod_/label_)");
    }
    if name != slug {
        problems.push("not lower snake_case (spaces, capitals, special chars, or a `copy` suffix)");
    }
    if problems.is_empty() {
        return None;
    }
    let suggested = if valid { Some(slug) } else { suggest(&slug) };
    Some((problems.join("; "), suggested))
}

/// Every layer in scope (the selection, or the whole page), depth first, with its name.
/// With `capture` (the panel's Check) the scan also takes the scope's root fingerprint;
/// a standalone Check passes false and pays no per-root `node.find` for it — its report
/// sets no Fix scope either way.
fn scan(selection: &[u64], children: bool, force_page: bool, capture: bool) -> Result<Scan> {
    scan_with(engine_call, selection, children, force_page, capture)
}

fn scan_with(engine: EngineCall, selection: &[u64], children: bool, force_page: bool, capture: bool) -> Result<Scan> {
    let (document, document_name) = active_document(engine).map(|(id, name)| (Some(id), name)).unwrap_or_default();
    let page = if capture { active_page(engine) } else { None };
    let whole_page = force_page || selection.is_empty();
    // On the whole page every descendant is in scope, so layers inside always count.
    let children = children || whole_page;
    let mut layers: Vec<(u64, String)> = Vec::new();
    let mut layer_types: Vec<Option<String>> = Vec::new();
    let mut layer_geos: Vec<Option<Geometry>> = Vec::new();
    let mut entry_roots: Vec<u64> = Vec::new();
    // Child -> parent for every layer read at capture: lets the fingerprint drop
    // roots already covered by another checked root before spending any fetch on them.
    let mut parents: HashMap<u64, u64> = HashMap::new();
    // Names of parents found only by the selection sweep below (never visited layers).
    let mut swept_names: HashMap<u64, String> = HashMap::new();
    // Ordered children per visited parent, for each layer's sibling context.
    let mut children_lists: Vec<(u64, Vec<u64>)> = Vec::new();
    let mut truncated = false;
    if whole_page {
        // `node.find` with no root looks on the current page; other pages are out of reach.
        let found = engine("node.find", &json!({"limit": MAX_LAYERS}))?;
        let ids: Vec<u64> = found["ids"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
        truncated = found["total"].as_u64().is_some_and(|total| total > ids.len() as u64);
        // Children ids as well as names, to rebuild each layer's top-level ancestor:
        // a whole-page scope's roots are those top-level layers, not the page itself
        // (its id is not one the allowed commands return). Only a captured scope needs
        // the parent map; a standalone report reads names only.
        let mut children_of: Vec<(u64, Vec<u64>)> = Vec::new();
        for id in ids {
            if layers.len() >= MAX_LAYERS {
                truncated = true;
                break;
            }
            let node = if capture {
                engine("node.get", &json!({"id": id, "fields": ["name", "children", "type", "absoluteBounds"]}))?
            } else {
                engine("node.get", &json!({"id": id, "fields": ["name", "type"]}))?
            };
            if capture {
                let kids: Vec<u64> = node["children"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_u64()).collect()).unwrap_or_default();
                children_of.push((id, kids.clone()));
                children_lists.push((id, kids));
            }
            layers.push((id, node["name"].as_str().unwrap_or_default().to_string()));
            layer_types.push(node["type"].as_str().map(|t| t.to_string()));
            layer_geos.push(geometry_of(&node));
        }
        // Without capture there is no parent map to build and no root list to keep:
        // a standalone report uses neither (its views are never stored).
        if capture {
            for (pid, kids) in &children_of {
                for kid in kids {
                    parents.entry(*kid).or_insert(*pid);
                }
            }
            let mut cache: HashMap<u64, u64> = HashMap::new();
            entry_roots = layers
                .iter()
                .map(|(id, _)| {
                    let mut trail = Vec::new();
                    let mut cur = *id;
                    loop {
                        if let Some(&root) = cache.get(&cur) {
                            cur = root;
                            break;
                        }
                        trail.push(cur);
                        match parents.get(&cur) {
                            Some(&p) => cur = p,
                            None => break,
                        }
                    }
                    for node in trail {
                        cache.insert(node, cur);
                    }
                    cur
                })
                .collect();
            if let Some(page) = page {
                let tops: Vec<u64> = layers.iter().map(|(id, _)| *id).filter(|id| !parents.contains_key(id)).collect();
                children_lists.push((page, tops));
            }
        }
    } else {
        // Depth first, in layer order: the stack takes the children reversed, each
        // carrying the selected layer it was reached from as its scope root.
        let mut stack: Vec<(u64, u64)> = selection.iter().rev().map(|&id| (id, id)).collect();
        let mut seen: HashSet<u64> = HashSet::new();
        while let Some((id, root)) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            if layers.len() >= MAX_LAYERS {
                truncated = true;
                break;
            }
            // Only the name, type, absolute geometry and the children ids (to walk into) are read.
            let node = engine("node.get", &json!({"id": id, "fields": ["name", "children", "type", "absoluteBounds"]}))?;
            let kids: Vec<u64> = node["children"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_u64()).collect()).unwrap_or_default();
            if capture {
                for kid in &kids {
                    parents.entry(*kid).or_insert(id);
                }
                children_lists.push((id, kids.clone()));
            }
            if children {
                stack.extend(kids.iter().rev().map(|&kid| (kid, root)));
            }
            layers.push((id, node["name"].as_str().unwrap_or_default().to_string()));
            layer_types.push(node["type"].as_str().map(|t| t.to_string()));
            layer_geos.push(geometry_of(&node));
            if capture {
                entry_roots.push(root);
            }
        }
        // A directly selected layer's own parent was never visited, so its parent and
        // sibling context are unknown — resolve them from a bounded page sweep (the
        // same find+read machinery as a whole-page scan, stopping as soon as every
        // selected root's parent is found). Unresolvable roots stay tolerantly parentless.
        if capture {
            let mut unresolved: HashSet<u64> = entry_roots.iter().copied().filter(|root| !parents.contains_key(root)).collect();
            if !unresolved.is_empty() {
                let found = engine("node.find", &json!({"limit": MAX_LAYERS})).unwrap_or(Value::Null);
                if let Some(ids) = found["ids"].as_array() {
                    for entry in ids {
                        if unresolved.is_empty() {
                            break;
                        }
                        let Some(pid) = entry.as_u64() else {
                            continue;
                        };
                        let Ok(node) = engine("node.get", &json!({"id": pid, "fields": ["name", "children"]})) else {
                            continue;
                        };
                        let kids: Vec<u64> =
                            node["children"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_u64()).collect()).unwrap_or_default();
                        swept_names.insert(pid, node["name"].as_str().unwrap_or_default().to_string());
                        let mut resolved_any = false;
                        for kid in &kids {
                            if unresolved.remove(kid) {
                                parents.insert(*kid, pid);
                                resolved_any = true;
                            }
                        }
                        if resolved_any {
                            children_lists.push((pid, kids));
                        }
                    }
                }
                // A selected root on the page itself has the page as its parent: the
                // sweep lists descendants only, so it never appears as anyone's child
                // there — read the page's own children directly for the leftovers.
                if !unresolved.is_empty()
                    && let Some(page) = page
                    && let Ok(node) = engine("node.get", &json!({"id": page, "fields": ["name", "children"]}))
                {
                    swept_names.insert(page, node["name"].as_str().unwrap_or_default().to_string());
                    let kids: Vec<u64> = node["children"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_u64()).collect()).unwrap_or_default();
                    let mut resolved_any = false;
                    for kid in &kids {
                        if unresolved.remove(kid) {
                            parents.insert(*kid, page);
                            resolved_any = true;
                        }
                    }
                    if resolved_any {
                        children_lists.push((page, kids));
                    }
                }
                // Still unresolved (past the sweep's fetch limit): descend from the
                // page by targeted name queries instead of fetching the whole page.
                if !unresolved.is_empty()
                    && let Some(page) = page
                {
                    let names: HashMap<u64, String> = layers.iter().map(|(id, name)| (*id, name.clone())).collect();
                    for root in unresolved.clone() {
                        let Some(name) = names.get(&root) else {
                            continue;
                        };
                        if let Some((pid, pname, kids)) = resolve_parent_descent(engine, page, root, name) {
                            parents.insert(root, pid);
                            swept_names.insert(pid, pname);
                            children_lists.push((pid, kids));
                            unresolved.remove(&root);
                        }
                    }
                }
            }
        }
    }
    let checked = layers.len();
    // A standalone report never stores views: findings are collected from `layers`
    // either way, so cloning every checked name into views would be pure waste there.
    let views: Vec<View> = if capture {
        let mut siblings_of: HashMap<u64, Siblings> = HashMap::new();
        for (_, kids) in &children_lists {
            for (i, kid) in kids.iter().enumerate() {
                let prev = if i > 0 { Some(kids[i - 1]) } else { None };
                siblings_of.insert(*kid, (i, prev, kids.get(i + 1).copied(), kids.len()));
            }
        }
        layers
            .iter()
            .zip(&entry_roots)
            .zip(&layer_types)
            .zip(&layer_geos)
            .map(|((((id, name), root), ty), geo)| {
                let parent = parents.get(id).copied().or(if whole_page { page } else { None });
                let parent_name =
                    parent.and_then(|p| layers.iter().find(|(lid, _)| lid == &p).map(|(_, n)| n.clone()).or_else(|| swept_names.get(&p).cloned()));
                (*id, name.clone(), *root, ty.clone(), *geo, page, parent, siblings_of.get(id).copied(), parent_name)
            })
            .collect()
    } else {
        Vec::new()
    };
    let fingerprint = if capture {
        let known: HashMap<u64, &str> = views.iter().map(|(id, name, _, _, _, _, _, _, _)| (*id, name.as_str())).collect();
        capture_fingerprint(engine, &views, &known, children, &parents)
    } else {
        Fingerprint::default()
    };
    let findings =
        layers.into_iter().filter_map(|(id, name)| analyze(&name).map(|(problem, suggested)| Finding { id, name, problem, suggested })).collect();
    Ok(Scan { checked, findings, truncated, whole_page, views, document, document_name, children, page, fingerprint })
}

/// The layers of `views` still present in `current` under the name, type and
/// geometry the Check saw (type and geometry only where the Check recorded them),
/// with the missing and changed-since-check counts: Fix renames only these, so a
/// layer of another document — or a new layer reusing an id after an undo, however
/// faithfully it copies the name — is never touched for its name alone. A layer
/// recreated at a different place fails the geometry check even under its own root.
fn partition_current(views: &[View], current: &[Current]) -> (Vec<View>, usize, usize) {
    let current: HashMap<u64, CurrentRef<'_>> =
        current.iter().map(|(id, name, ty, geo, sib)| (*id, (name.as_str(), ty.as_deref(), *geo, *sib))).collect();
    let (mut kept, mut missing, mut changed) = (Vec::new(), 0, 0);
    for (id, expected, root, expected_ty, expected_geo, page, parent, expected_sib, parent_name) in views {
        match current.get(id) {
            None => missing += 1,
            Some(&(name, ty, geo, order_ok))
                if name == expected.as_str()
                    && (expected_ty.is_none() || expected_ty.as_deref() == ty)
                    && (expected_geo.is_none() || *expected_geo == geo)
                    && (expected_sib.is_none() || order_ok) =>
            {
                kept.push((*id, name.to_string(), *root, expected_ty.clone(), *expected_geo, *page, *parent, *expected_sib, parent_name.clone()))
            }
            Some(_) => changed += 1,
        }
    }
    (kept, missing, changed)
}

/// The retained fingerprint root a view's membership is checked against: its own
/// recorded root when that root was kept, else the nearest retained ancestor above
/// it in the recorded parent chain (a covered root — dropped from the fingerprint at
/// capture — still has its layers judged by membership of the ancestor that covers
/// it, so an inner-first nested selection loses nothing). `None` when the chain ends
/// before any retained root: membership is then undecidable, never assumed.
fn promoted_root(view: &View, parents: &HashMap<u64, Option<u64>>, retained: &HashSet<u64>) -> Option<u64> {
    let mut cur = view.2;
    let mut steps = 0;
    loop {
        if retained.contains(&cur) {
            return Some(cur);
        }
        cur = (*parents.get(&cur)?)?;
        steps += 1;
        if steps > parents.len() + 4096 {
            return None;
        }
    }
}

/// The checked layers in `scope` that still exist under their checked name, type and
/// geometry, as a scan (with the Check's truncation flag carried over): Fix re-reads
/// only these ids (never the current selection or page). Existence is settled first
/// from the cached reads — gone layers count `missing`, failed reads count
/// `unreadable` (neither is a rename candidate, and neither is guessed at). Layers
/// that exist then face the remaining gates, in order: membership of the page they
/// were checked on (fetched under the recorded page id, whichever page shows now),
/// membership of their checked root promoted to a retained fingerprint root (see
/// [`promoted_root`]; skipped only in shallow scopes, whose entries are their own
/// roots), and membership of their recorded parent where the scan saw one. A member
/// fetch that cannot decide (capped or failed) counts separately as unknown and is
/// skipped. The exact name, type and geometry are rechecked in `partition_current`
/// in all cases: a layer recreated elsewhere under the same name, type and absolute
/// geometry — or in the same slot of the same parent — is indistinguishable (see
/// [`Fingerprint`]).
fn scan_ids(scope: &Scope, memberships: &HashMap<u64, Membership>, cache: &mut NameCache) -> (Scan, usize, usize, usize, usize) {
    let mut present: Vec<View> = Vec::new();
    let mut reads: HashMap<u64, (String, Option<String>, Option<Geometry>)> = HashMap::new();
    let (mut missing, mut unreadable) = (0, 0);
    for entry in &scope.views {
        match cache.read(entry.0) {
            Read::Found(name, ty, geo) => {
                present.push(entry.clone());
                reads.insert(entry.0, (name, ty, geo));
            }
            Read::Gone => missing += 1,
            Read::Failed => unreadable += 1,
        }
    }
    // Name/type/geometry first: only layers that pass that gate are rename
    // candidates, and only candidates pay for membership work below — a layer whose
    // name already changed is counted there and never queried against its page,
    // parent or root. Sibling order is judged in that same candidate pass.
    let current0: Vec<Current> = present
        .iter()
        .map(|entry| {
            let (name, ty, geo) = &reads[&entry.0];
            (entry.0, name.clone(), ty.clone(), *geo, true)
        })
        .collect();
    let (candidates, partition_missing, mut changed) = partition_current(&present, &current0);
    // Membership is verified for every candidate that is not its own root, matching
    // fingerprint or not: a layer moved out of its checked root (world position kept)
    // must not rename on its name alone. Page membership is one full descendant fetch
    // per page when the page fits the fetch limit, falling back to a targeted name
    // query past it, and then to transitivity through a verified parent; parent
    // membership is a targeted name query under the recorded parent. Fetched sets are
    // dropped once their page group is done. `Unknown` layers are skipped and counted
    // separately — never renamed on a guess, never called changed.
    let retained: HashSet<u64> = memberships.keys().copied().collect();
    let parents_of: HashMap<u64, Option<u64>> = scope.views.iter().map(|v| (v.0, v.6)).collect();
    let mut targeted: TargetedCache = HashMap::new();
    let mut page_sets: HashMap<u64, Membership> = HashMap::new();
    let mut kids_cache: HashMap<u64, Option<KidsIndex>> = HashMap::new();
    let mut layers: Vec<View> = Vec::new();
    let (mut stale_entries, mut unknown_entries) = (0, 0);
    let mut page_groups: Vec<(Option<u64>, Vec<View>)> = Vec::new();
    for entry in &candidates {
        match page_groups.iter_mut().find(|(page, _)| *page == entry.5) {
            Some((_, group)) => group.push(entry.clone()),
            None => page_groups.push((entry.5, vec![entry.clone()])),
        }
    }
    for (page, group) in &page_groups {
        let mut group_parents: HashSet<u64> = HashSet::new();
        for entry in group {
            let (id, expected, root, _, _, _, parent, _, _) = entry;
            let mut verdict = MemberState::Member;
            let mut parent_verdict = MemberState::Member;
            if let Some(parent) = parent {
                group_parents.insert(*parent);
                // Exact children list first (already fetched for the sibling order
                // check below, one read per distinct parent): membership is id
                // presence in it. Only when that read failed does the targeted name
                // query answer — and past its cap it answers Unknown, never a guess.
                parent_verdict = match parent_kids(cache.engine, &mut kids_cache, *parent) {
                    Some((_, index)) => {
                        if index.contains_key(id) {
                            MemberState::Member
                        } else {
                            MemberState::NotMember
                        }
                    }
                    None => targeted_state(cache.engine, &mut targeted, *parent, expected, *id),
                };
                verdict = parent_verdict;
            }
            if verdict == MemberState::Member
                && let Some(page) = page
            {
                ensure_membership(cache.engine, &mut page_sets, *page);
                verdict = membership_state(&page_sets, *page, *id);
                if verdict == MemberState::Unknown {
                    verdict = targeted_state(cache.engine, &mut targeted, *page, expected, *id);
                }
                if verdict == MemberState::Unknown
                    && parent_verdict == MemberState::Member
                    && let (Some(parent), Some(parent_name)) = (*parent, entry.8.as_deref())
                    && targeted_state(cache.engine, &mut targeted, *page, parent_name, parent) == MemberState::Member
                {
                    verdict = MemberState::Member;
                }
            }
            if verdict == MemberState::Member && scope.children && id != root {
                verdict = match promoted_root(entry, &parents_of, &retained) {
                    Some(ancestor) => membership_state(memberships, ancestor, *id),
                    None => MemberState::Unknown,
                };
            }
            if verdict == MemberState::Member
                && let Some(expected_sib) = entry.7
                && let Some(parent) = parent
            {
                match sibling_order(cache.engine, &mut kids_cache, *parent, *id, expected_sib) {
                    Some(true) => {}
                    Some(false) => verdict = MemberState::NotMember,
                    None => verdict = MemberState::Unknown,
                }
            }
            match verdict {
                MemberState::Member => layers.push(entry.clone()),
                MemberState::NotMember => stale_entries += 1,
                MemberState::Unknown => unknown_entries += 1,
            }
        }
        if let Some(page) = page {
            page_sets.remove(page);
        }
        targeted.retain(|(ancestor, _), _| Some(*ancestor) != *page && !group_parents.contains(ancestor));
    }
    changed += stale_entries;
    let checked = layers.len();
    let views = layers.clone();
    let findings = layers
        .into_iter()
        .filter_map(|(id, name, _, _, _, _, _, _, _)| analyze(&name).map(|(problem, suggested)| Finding { id, name, problem, suggested }))
        .collect();
    (
        Scan {
            checked,
            findings,
            truncated: scope.truncated,
            whole_page: scope.whole_page,
            views,
            document: scope.document,
            document_name: scope.document_name.clone(),
            children: scope.children,
            page: None,
            fingerprint: scope.fingerprint.clone(),
        },
        missing + partition_missing,
        changed,
        unreadable,
        unknown_entries,
    )
}

/// One finding as a log line, with its names cut short (see [`short`]).
fn finding_line(finding: &Finding) -> String {
    match &finding.suggested {
        Some(suggested) => {
            format!("theme-names: id {} {:?} -> {:?} ({})", finding.id, short(&finding.name), short(suggested), finding.problem)
        }
        None => format!("theme-names: id {} {:?}: {} (no suggestion)", finding.id, short(&finding.name), finding.problem),
    }
}

/// The byte length `text` takes inside a JSON string, as serde_json writes it: `"` and
/// `\` double, the short control escapes are two bytes, other control characters are
/// `\u00XX` (six), and everything else is its raw UTF-8.
fn escaped_len(text: &str) -> usize {
    text.chars()
        .map(|c| match c {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
            c if (c as u32) < 0x20 => 6,
            c => c.len_utf8(),
        })
        .sum()
}

/// The bytes one finding takes in the returned JSON, budgeted: its texts JSON-escaped
/// ([`escaped_len`]) plus a fixed allowance for the object's keys, punctuation, the id
/// and the separating comma — an upper bound on its serialized size.
fn finding_bytes(finding: &Finding) -> usize {
    escaped_len(&finding.name) + finding.suggested.as_ref().map_or(4, |s| escaped_len(s) + 2) + escaped_len(&finding.problem) + 96
}

/// How many findings a run details, in log and returned JSON alike: at most
/// [`MAX_REPORTED`], and only while their [`finding_bytes`] fit [`MAX_FINDINGS_BYTES`]
/// (whichever cap fills first; the two spare bytes are the findings array's brackets).
/// The first finding gets no exemption: one too large for the budget is omitted whole
/// (and counted in the omitted), never shown over budget.
fn reported_count(scan: &Scan) -> usize {
    let (mut shown, mut bytes) = (0, 0);
    for finding in &scan.findings {
        if shown >= MAX_REPORTED {
            break;
        }
        let entry = finding_bytes(finding);
        if bytes + entry > MAX_FINDINGS_BYTES - 2 {
            break;
        }
        bytes += entry;
        shown += 1;
    }
    shown
}

/// The scan's heading, its findings one log line each (details stop at
/// [`reported_count`], the same cap as the returned JSON), how many checked layers no
/// longer exist or changed since the Check, and any findings past the cap. Every line
/// goes through `budget`.
fn report(scan: &Scan, missing: usize, changed: usize, unreadable: usize, unknown: usize, budget: &mut LogBudget) {
    budget.emit(&format!(
        "theme-names: scope={} checked={} findings={}{}",
        if scan.whole_page { "page" } else { "selection" },
        scan.checked,
        scan.findings.len(),
        if scan.truncated { " (truncated)" } else { "" }
    ));
    if missing > 0 {
        budget.emit(&format!("theme-names: {missing} checked layer(s) no longer exist and were skipped"));
    }
    if changed > 0 {
        budget.emit(&format!("theme-names: {changed} checked layer(s) changed since check and were skipped"));
    }
    if unreadable > 0 {
        budget.emit(&format!("theme-names: {unreadable} checked layer(s) could not be read and were skipped"));
    }
    if unknown > 0 {
        budget.emit(&format!("theme-names: {unknown} checked layer(s) could not be verified under their root and were skipped"));
    }
    let shown = reported_count(scan);
    for finding in scan.findings.iter().take(shown) {
        budget.emit(&finding_line(finding));
    }
    let omitted = scan.findings.len() - shown;
    if omitted > 0 {
        budget.emit(&format!(
            "theme-names: …and {omitted} more finding(s) not shown here or in the returned JSON ({shown} shown) — {}",
            omitted_advice(scan, shown)
        ));
    }
}

/// Whether everything omitted is the scan's only finding: its own details exceed the
/// byte budget, so narrowing the scope cannot display it either.
fn single_oversized(scan: &Scan, shown: usize) -> bool {
    shown == 0 && scan.findings.len() == 1
}

/// What an omitted finding's message should tell the user to do: narrow the scope —
/// unless the only omission is the scan's single oversized finding, which stays
/// omitted however narrow the scope gets.
fn omitted_advice(scan: &Scan, shown: usize) -> &'static str {
    if single_oversized(scan, shown) {
        "its own details exceed the size limit, so it stays omitted even alone"
    } else {
        "narrow the scope and run Check again to see the rest"
    }
}

/// One line on a scan: how much was checked, how much is wrong, how much can be fixed.
fn summary(scan: &Scan) -> String {
    let fixable = scan.findings.iter().filter(|f| f.suggested.is_some()).count();
    let shown = reported_count(scan);
    let omitted = scan.findings.len() - shown;
    format!(
        "Checked {} layer(s) on the {}: {} problem(s), {} with a suggestion{}{}",
        scan.checked,
        if scan.whole_page { "page" } else { "selection" },
        scan.findings.len(),
        fixable,
        if scan.truncated { " (incomplete scan: truncated at 10,000 layers)".to_string() } else { String::new() },
        if single_oversized(scan, shown) {
            "; 1 finding omitted — its own details exceed the size limit, so it stays omitted even alone".to_string()
        } else if omitted > 0 {
            format!("; {omitted} more finding(s) not listed — narrow the scope to see them")
        } else {
            String::new()
        }
    )
}

/// The findings as the run's result: detailed up to [`reported_count`] (the count and
/// name-byte caps), with whatever is past them counted as omitted.
fn findings_json(scan: &Scan) -> Value {
    let shown = reported_count(scan);
    let bytes: usize = scan.findings.iter().take(shown).map(finding_bytes).sum();
    json!({
        "checked": scan.checked,
        "wholePage": scan.whole_page,
        "truncated": scan.truncated,
        "incompleteScan": scan.truncated,
        "document": scan.document,
        "documentName": scan.document_name,
        "children": scan.children,
        "fingerprintRoots": scan.fingerprint.roots.len(),
        "totalFindings": scan.findings.len(),
        "findingsOmitted": scan.findings.len() - shown,
        "findingsBytes": bytes,
        "findings": scan.findings.iter().take(shown).map(|f| json!({
            "id": f.id,
            "name": f.name,
            "problem": f.problem,
            "suggested": f.suggested.as_deref(),
        })).collect::<Vec<_>>(),
    })
}

/// Check only, standalone: log and return the findings, rename nothing, and capture
/// no scope (this run's instance is gone when it returns, and a scope it left behind
/// could only be picked up by a panel Fix looking at a different Check's layers).
fn do_check(selection: &[u64], children: bool, whole_page: bool) -> Result<Value> {
    let scan = scan(selection, children, whole_page, false)?;
    let mut budget = LogBudget::new();
    report(&scan, 0, 0, 0, 0, &mut budget);
    budget.emit("theme-names: standalone Check is a read-only report and sets no Fix scope — to fix, run Check in the panel and use Fix there, in that same panel/session");
    notify(&format!("{} — nothing renamed", summary(&scan)));
    Ok(findings_json(&scan))
}

/// Fix: rename the layers with a suggestion from the last Check's scope — never from
/// the current selection or page, which may have changed or emptied since — and only
/// in the document the Check ran in, while each layer still carries the name the Check
/// saw, so another document reusing its ids and names is never renamed from (one undo
/// step for the run). Each rename is logged within the same budget as the findings;
/// the rest is reported but untouched. Without a previous Check in this panel/session,
/// or in another document, it renames nothing.
fn do_fix() -> Result<Value> {
    do_fix_with(engine_call)
}

fn do_fix_with(engine: EngineCall) -> Result<Value> {
    let Some(scope) = remembered_scope() else {
        log("theme-names: Fix skipped — run Check first in this panel/session; Fix applies to the last Check in this panel/session");
        notify("Run Check first in this panel/session — Fix applies to the last Check in this panel/session");
        return Ok(
            json!({"checked": 0, "renamed": 0, "unresolved": 0, "missing": 0, "changed": 0, "needsCheck": true, "truncated": false, "incompleteScan": false}),
        );
    };
    if !scope_belongs(&scope, active_document(engine).map(|(id, _)| id)) {
        log("theme-names: Fix skipped — checked in another document — run Check again in this document");
        notify("Checked in another document — run Check again here; nothing renamed");
        return Ok(
            json!({"checked": 0, "renamed": 0, "unresolved": 0, "missing": 0, "changed": 0, "needsCheck": false, "wrongDocument": true, "truncated": false, "incompleteScan": false}),
        );
    }
    // The fingerprint no longer gates anything out: roots that no longer match are
    // counted and logged, and their layers fall back to the per-layer name gate in
    // `scan_ids` (unchanged layers rename, changed or deleted ones skip). The
    // protection balance is now: document id (batch-wide, above) and the per-layer
    // name gate are the guards; the fingerprint is an early warning that a root
    // moved, was edited around, or was replaced — a disk replacement that preserves
    // every checked name is caught only by the uid and name gates. One shared name
    // cache serves the fingerprint measurement and the partition reads, so no
    // checked layer is read twice in this run.
    let mut cache = NameCache::new(engine);
    let (now_fingerprint, memberships) = measure_scope_fingerprint(&scope, &mut cache);
    let matching = matching_roots(&scope.fingerprint, &now_fingerprint);
    let stale_roots = scope.fingerprint.roots.len() - matching.len();
    let (scan, missing, changed, unreadable, unknown) = scan_ids(&scope, &memberships, &mut cache);
    let mut budget = LogBudget::new();
    if stale_roots > 0 {
        budget.emit(&format!(
            "theme-names: {stale_roots} checked root(s) changed since the last Check; their layers were checked by name and membership"
        ));
    }
    report(&scan, missing, changed, unreadable, unknown, &mut budget);
    if large_scope(scope.views.len(), scope.fingerprint.roots.len()) {
        budget.emit(&format!(
            "theme-names: large scope ({} layers, {} roots) — if this run fails or is rolled back, narrow the scope ({}), then Check again",
            scope.views.len(),
            scope.fingerprint.roots.len(),
            large_scope_advice(scope.whole_page)
        ));
    }
    let mut renamed = 0;
    for finding in &scan.findings {
        if let Some(suggested) = &finding.suggested {
            engine("object.rename", &json!({"ids": [finding.id], "name": suggested}))?;
            renamed += 1;
            if renamed <= MAX_REPORTED {
                budget.emit(&format!("theme-names: renamed id {} {:?} -> {:?}", finding.id, short(&finding.name), short(suggested)));
            }
        }
    }
    if renamed > MAX_REPORTED {
        budget.emit(&format!("theme-names: …and {} more rename(s) not shown ({MAX_REPORTED} shown)", renamed - MAX_REPORTED));
    }
    let unresolved = scan.findings.len() - renamed;
    let incomplete = if scan.truncated {
        "; incomplete scan (truncated at 10,000 layers) — layers beyond the limit were not checked or fixed".to_string()
    } else {
        String::new()
    };
    let stale_note = if stale_roots > 0 {
        format!("; {stale_roots} checked root(s) changed — their layers were checked by name and membership")
    } else {
        String::new()
    };
    let missing_note = if missing > 0 { format!("; {missing} layer(s) no longer exist and were skipped") } else { String::new() };
    let unreadable_note = if unreadable > 0 { format!("; {unreadable} layer(s) could not be read and were skipped") } else { String::new() };
    let unknown_note =
        if unknown > 0 { format!("; {unknown} layer(s) could not be verified under their root and were skipped") } else { String::new() };
    notify(&format!(
        "Renamed {renamed} layer(s) in one undo step; {unresolved} problem(s) need a manual name{stale_note}{missing_note}{unreadable_note}{unknown_note}{incomplete}"
    ));
    Ok(json!({
        "checked": scan.checked,
        "renamed": renamed,
        "unresolved": unresolved,
        "missing": missing,
        "changed": changed,
        "unreadable": unreadable,
        "membershipUnknown": unknown,
        "staleRoots": stale_roots,
        "staleFingerprint": stale_roots > 0,
        "truncated": scan.truncated,
        "incompleteScan": scan.truncated,
    }))
}

/// Show the panel with `note` at the top and the other fields as in `values` (null: defaults).
fn panel(note: &str, values: &Value) -> Result<Value> {
    show_ui(&json!({"title": "Watchface layer names", "controls": [
        {"type": "note", "label": note},
        {"type": "boolean", "name": "children", "label": "Include layers inside the selection", "value": values["children"].as_bool().unwrap_or(true)},
        {"type": "boolean", "name": "wholePage", "label": "Whole current page (not just the selection)", "value": values["wholePage"].as_bool().unwrap_or(false)},
        {"type": "button", "name": "check", "label": "Check only (log findings, rename nothing)"},
        {"type": "button", "name": "fix", "label": "Fix suggested names (one undo step)"},
        {"type": "button", "name": "close", "label": "Close"}
    ]}))?;
    Ok(Value::Null)
}

/// A button pressed in the panel. Check shows its summary in the panel and remembers
/// its scope before Fix can rename anything in it; neither button acts without the
/// user's press, and Fix ignores the current selection and fields.
fn on_event(selection: &[u64], event: Event) -> Result<Value> {
    let children = event.values["children"].as_bool().unwrap_or(true);
    let whole_page = event.values["wholePage"].as_bool().unwrap_or(false);
    match event.control.as_str() {
        "check" => {
            // Disarm first: if this Check fails, Fix must not fall back to the older scope.
            clear_scope();
            let scan = scan(selection, children, whole_page, true)?;
            let mut budget = LogBudget::new();
            report(&scan, 0, 0, 0, 0, &mut budget);
            // A Check that could not determine its page arms nothing: without the
            // recorded page there is nothing to verify a later Fix against.
            let armed = arm_scope(&scan);
            if armed {
                remember_scope(&scan);
            } else {
                budget.emit("theme-names: could not determine the current page; scope not armed — run Check again");
            }
            if large_scope(scan.views.len(), scan.fingerprint.roots.len()) {
                budget.emit(&format!(
                    "theme-names: large scope ({} layers, {} roots) — a Fix run approaches the host call/fuel budget and may be rolled back; narrow the scope and Check again",
                    scan.views.len(),
                    scan.fingerprint.roots.len()
                ));
            }
            panel(
                &format!(
                    "{} Nothing renamed yet — see the plugin log. Fix applies to the last Check in this panel/session, even if the selection changes.{}{}",
                    summary(&scan),
                    large_scope_suffix(scan.views.len(), scan.fingerprint.roots.len(), scan.whole_page),
                    if armed { "" } else { " Could not determine the current page — nothing was armed; run Check again." }
                ),
                &event.values,
            )?;
            Ok(findings_json(&scan))
        }
        "fix" => {
            let result = do_fix()?;
            let note = if result["needsCheck"].as_bool().unwrap_or(false) {
                "Nothing renamed: run Check first in this panel/session — Fix applies to the last Check in this panel/session.".to_string()
            } else if result["wrongDocument"].as_bool().unwrap_or(false) {
                "Nothing renamed: checked in another document — run Check again in this document.".to_string()
            } else {
                format!(
                    "Renamed {} layer(s) (one undo step); {} problem(s) need manual names.{}{}{}{}{}{}",
                    result["renamed"].as_u64().unwrap_or(0),
                    result["unresolved"].as_u64().unwrap_or(0),
                    if result["staleRoots"].as_u64().unwrap_or(0) > 0 {
                        format!(
                            " {} checked root(s) changed since the Check; their layers were checked by name.",
                            result["staleRoots"].as_u64().unwrap_or(0)
                        )
                    } else {
                        String::new()
                    },
                    if result["changed"].as_u64().unwrap_or(0) > 0 {
                        format!(" {} layer(s) changed since check and were skipped.", result["changed"].as_u64().unwrap_or(0))
                    } else {
                        String::new()
                    },
                    if result["missing"].as_u64().unwrap_or(0) > 0 {
                        format!(" {} layer(s) no longer exist and were skipped.", result["missing"].as_u64().unwrap_or(0))
                    } else {
                        String::new()
                    },
                    if result["unreadable"].as_u64().unwrap_or(0) > 0 {
                        format!(" {} layer(s) could not be read and were skipped.", result["unreadable"].as_u64().unwrap_or(0))
                    } else {
                        String::new()
                    },
                    if result["membershipUnknown"].as_u64().unwrap_or(0) > 0 {
                        format!(
                            " {} layer(s) could not be verified under their root and were skipped.",
                            result["membershipUnknown"].as_u64().unwrap_or(0)
                        )
                    } else {
                        String::new()
                    },
                    if result["incompleteScan"].as_bool().unwrap_or(false) {
                        " Incomplete scan: the Check was truncated at 10,000 layers, so layers beyond the limit were not checked or fixed."
                    } else {
                        ""
                    }
                )
            };
            panel(&note, &event.values)?;
            Ok(result)
        }
        "close" => {
            close_ui();
            Ok(Value::Null)
        }
        _ => Ok(Value::Null),
    }
}

fn run(input: Input) -> Result<Value> {
    if let Some(event) = input.event {
        return on_event(&input.selection, event);
    }
    match input.command.as_str() {
        "panel" => panel(
            "Check first: findings go to the plugin log, nothing is renamed, and the checked layers are remembered with their names, in this document. Fix applies to the last Check in this panel/session: it renames only suggested layers from that checked scope whose name is unchanged since the Check (even if the selection changes), in one undo step; in another document it renames nothing. Fix lives only in this panel — there is no standalone Fix command. No selection means the whole current page. The prefixes are our team's Theme Studio handoff convention, not a Huawei rule.",
            &Value::Null,
        ),
        // No standalone fix command: fixing is the panel's Fix button alone (see `on_event`).
        _ => do_check(&input.selection, input.bool("children").unwrap_or(true), input.bool("wholePage").unwrap_or(false)),
    }
}

entry!(run);

#[cfg(test)]
mod tests {
    use super::{
        Finding, Fingerprint, LogBudget, NameCache, RootPrint, Scan, Scope, analyze, covered_roots, engine_call, escaped_len, finding_line,
        findings_json, fingerprint_for_roots, fingerprints_match, matching_roots, measure_scope_fingerprint, partition_current, remember_scope,
        remembered_scope, reported_count, scan_ids, scope_belongs, short, slugify,
    };

    /// An empty roots signature, for scans whose fingerprint is not what the test is about.
    fn fingerprint(roots: Vec<RootPrint>) -> Fingerprint {
        Fingerprint { roots }
    }

    fn root_print(root: u64, name: Option<String>, total: Option<u64>, first: Vec<(u64, Option<String>)>) -> RootPrint {
        RootPrint { root, name, total, first }
    }

    /// What `name` would be renamed to, if anything (the fix's suggestion).
    fn fix(name: &str) -> Option<String> {
        analyze(name).and_then(|(_, suggested)| suggested)
    }

    /// Serializes the tests that touch the one remembered scope, so they cannot race.
    static SCOPE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn scope_lock() -> std::sync::MutexGuard<'static, ()> {
        match SCOPE_LOCK.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn clear_scope() {
        super::clear_scope();
    }

    #[test]
    fn valid_names_pass() {
        for name in [
            "bg_dial",
            "time_digital",
            "date_main",
            "comp_steps",
            "comp_hr",
            "comp_battery",
            "comp_weather",
            "hand_hour",
            "hand_minute_aod",
            "aod_bg",
            "label_title",
            "bg_dial_aod",
        ] {
            assert!(analyze(name).is_none(), "{name} should be fine");
        }
    }

    #[test]
    fn known_names_get_their_prefix() {
        assert_eq!(fix("background"), Some("bg_main".into()));
        assert_eq!(fix("Background copy"), Some("bg_main".into()));
        assert_eq!(fix("steps"), Some("comp_steps".into()));
        assert_eq!(fix("Steps copy 2"), Some("comp_steps".into()));
        assert_eq!(fix("heart"), Some("comp_hr".into()));
        assert_eq!(fix("heart rate"), Some("comp_hr".into()));
        assert_eq!(fix("hr"), Some("comp_hr".into()));
        assert_eq!(fix("battery"), Some("comp_battery".into()));
        assert_eq!(fix("battery_arc"), Some("comp_battery_arc".into()));
        assert_eq!(fix("weather"), Some("comp_weather".into()));
        assert_eq!(fix("hour hand"), Some("hand_hour".into()));
        assert_eq!(fix("Minute Hand"), Some("hand_minute".into()));
        assert_eq!(fix("second_hand"), Some("hand_second".into()));
        assert_eq!(fix("adım sayısı"), Some("comp_steps_sayisi".into()));
        assert_eq!(fix("pil"), Some("comp_battery".into()));
        assert_eq!(fix("saat"), Some("time_main".into()));
    }

    #[test]
    fn tidyable_names_only_need_the_slug() {
        assert_eq!(fix("BG Dial"), Some("bg_dial".into()));
        assert_eq!(fix("Comp Weather Icon"), Some("comp_weather_icon".into()));
        assert_eq!(fix("HAND_HOUR"), Some("hand_hour".into()));
        assert_eq!(fix("aod dial"), Some("aod_dial".into()));
    }

    #[test]
    fn unknown_names_are_reported_without_a_guess() {
        assert_eq!(fix("Rectangle 12"), None);
        assert_eq!(fix(""), None);
        assert_eq!(fix("   "), None);
        let (problem, _) = analyze("Rectangle 12").unwrap_or_default();
        assert!(problem.contains("no convention prefix"), "{problem}");
        assert_eq!(slugify("  BG   Dial copy 2 "), "bg_dial");
        assert_eq!(slugify("adım sayısı"), "adim_sayisi");
        assert_eq!(slugify("Battery %"), "battery");
        assert_eq!(slugify("copy"), "copy", "a name that is only `copy` stays");
    }

    #[test]
    fn log_lines_cut_long_names() {
        assert_eq!(short(&"x".repeat(61)), format!("{}…", "x".repeat(60)));
        assert_eq!(short(&"x".repeat(60)), "x".repeat(60));
        assert_eq!(short("günaydın"), "günaydın");
        let line = finding_line(&Finding { id: 1, name: "y".repeat(500), problem: "p".into(), suggested: Some("z".repeat(500)) });
        assert!(line.contains('…'), "{line}");
        assert!(line.len() < 400, "{}", line.len());
    }

    #[test]
    fn the_log_budget_stops_at_its_caps() {
        let mut budget = LogBudget::new();
        for _ in 0..super::MAX_LOG_LINES + 10 {
            budget.emit("theme-names: x");
        }
        assert_eq!(budget.lines, super::MAX_LOG_LINES);
        let mut bytes = LogBudget::new();
        bytes.emit(&"x".repeat(super::MAX_LOG_BYTES + 1));
        assert_eq!(bytes.lines, 0, "a line over the byte budget is not logged");
    }

    #[test]
    fn after_a_restart_fix_refuses_without_a_fresh_check() {
        let _guard = scope_lock();
        // A fresh instance (app restart, a new panel session, a standalone Fix run): no
        // Check has run in it. Scopes are never persisted, so nothing — not an older
        // build's saved scope in the settings, which no code reads back any more — can
        // be renamed from; Fix asks for a fresh Check and renames nothing.
        // Arm a scope first, then clear it the way a failed panel Check now does:
        // Fix must not fall back to the older scope.
        let armed = Scan {
            checked: 0,
            findings: Vec::new(),
            truncated: false,
            whole_page: false,
            views: Vec::new(),
            document: Some(7),
            document_name: None,
            children: false,
            page: None,
            fingerprint: fingerprint(Vec::new()),
        };
        remember_scope(&armed);
        assert!(remembered_scope().is_some());
        clear_scope();
        let Ok(result) = super::do_fix() else {
            panic!("Fix with no checked scope should answer, not fail");
        };
        assert_eq!(result["needsCheck"].as_bool(), Some(true));
        assert_eq!(result["renamed"].as_u64(), Some(0));
    }

    #[test]
    fn a_truncated_scan_carries_its_flag_into_the_remembered_scope() {
        let _guard = scope_lock();
        let scan = Scan {
            checked: 2,
            findings: Vec::new(),
            truncated: true,
            whole_page: true,
            views: vec![
                (7, "steps".into(), 7, Some("RECTANGLE".into()), None, None, None, None, None),
                (9, "heart".into(), 7, Some("RECTANGLE".into()), None, None, None, None, None),
            ],
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: true,
            page: Some(77),
            fingerprint: fingerprint(vec![root_print(7, Some("steps".into()), Some(2), vec![(7, Some("steps".into())), (9, Some("heart".into()))])]),
        };
        remember_scope(&scan);
        let Some(scope) = remembered_scope() else {
            panic!("the checked scope should be remembered");
        };
        assert!(scope.truncated, "Fix must be able to warn about its incomplete scan");
        assert_eq!(scope.document, Some(7), "Fix must be able to tell this document from another");
        assert_eq!(scope.views, scan.views);
    }

    #[test]
    fn a_layer_whose_name_changed_since_the_check_is_skipped() {
        let scope = Scope {
            views: vec![
                (1, "steps".into(), 1, None, None, None, None, None, None),
                (2, "BG Dial".into(), 2, None, None, None, None, None, None),
                (3, "heart".into(), 3, None, None, None, None, None, None),
            ],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: false,
            fingerprint: fingerprint(Vec::new()),
        };
        // Id 1 unchanged, id 2 now carries another layer's name (another document?), id 3 gone.
        let current = vec![(1, "steps".into(), None, None, true), (2, "comp_weather".into(), None, None, true)];
        let (kept, missing, changed) = partition_current(&scope.views, &current);
        assert_eq!(kept, [(1, "steps".into(), 1, None, None, None, None, None, None)]);
        assert_eq!(missing, 1);
        assert_eq!(changed, 1);
    }

    #[test]
    fn the_json_cap_matches_the_log_cap() {
        let scan = Scan {
            checked: 300,
            findings: (0..300).map(|i| Finding { id: i, name: "x".into(), problem: "p".into(), suggested: None }).collect(),
            truncated: false,
            whole_page: true,
            views: (0..300).map(|i| (i, "x".into(), i, None, None, None, None, None, None)).collect(),
            document: None,
            document_name: None,
            children: true,
            page: None,
            fingerprint: fingerprint(Vec::new()),
        };
        let json = findings_json(&scan);
        assert_eq!(json["totalFindings"].as_u64(), Some(300));
        assert_eq!(json["findings"].as_array().map_or(0, |a| a.len()), super::MAX_REPORTED);
        assert_eq!(json["findingsOmitted"].as_u64(), Some(300 - super::MAX_REPORTED as u64));
    }

    #[test]
    fn the_name_byte_cap_cuts_the_json_before_the_count_cap() {
        // Five findings with 100 KB names: two fit the 256 KiB byte cap, the rest are omitted.
        let scan = Scan {
            checked: 5,
            findings: (0..5).map(|i| Finding { id: i, name: "x".repeat(100_000), problem: "p".into(), suggested: None }).collect(),
            truncated: false,
            whole_page: true,
            views: (0..5).map(|i| (i, "x".into(), i, None, None, None, None, None, None)).collect(),
            document: None,
            document_name: None,
            children: true,
            page: None,
            fingerprint: fingerprint(Vec::new()),
        };
        assert_eq!(reported_count(&scan), 2);
        let json = findings_json(&scan);
        assert_eq!(json["findings"].as_array().map_or(0, |a| a.len()), 2);
        assert_eq!(json["findingsOmitted"].as_u64(), Some(3));
        // Per finding: 100,000 name bytes + `null` + "p" + the fixed per-entry allowance.
        assert_eq!(json["findingsBytes"].as_u64(), Some(2 * (100_000 + 4 + 1 + 96)));
    }

    #[test]
    fn a_scope_from_another_document_blocks_fix() {
        let scope = Scope {
            views: vec![(1, "steps".into(), 1, None, None, None, None, None, None)],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: false,
            fingerprint: fingerprint(Vec::new()),
        };
        assert!(scope_belongs(&scope, Some(7)));
        assert!(scope_belongs(&scope, Some(7)), "the document name is information only: a save that renames the tab still belongs");
        assert!(!scope_belongs(&scope, Some(9)), "the same id and name in another document must not rename");
        assert!(!scope_belongs(&scope, None));
        let unbound = Scope { document: None, document_name: None, ..scope.clone() };
        assert!(!scope_belongs(&unbound, Some(7)), "a scope with no document bound belongs nowhere");
    }

    #[test]
    fn omitted_advice_distinguishes_a_single_oversized_finding() {
        let scan_with = |names: Vec<String>| Scan {
            checked: names.len(),
            findings: names.into_iter().map(|name| Finding { id: 1, name, problem: "p".into(), suggested: None }).collect(),
            truncated: false,
            whole_page: true,
            views: Vec::new(),
            document: None,
            document_name: None,
            children: true,
            page: None,
            fingerprint: fingerprint(Vec::new()),
        };
        // One finding, too large for the byte budget on its own: narrowing cannot help.
        let single = scan_with(vec!["x".repeat(300_000)]);
        assert!(super::single_oversized(&single, 0));
        assert!(super::omitted_advice(&single, 0).contains("stays omitted even alone"));
        // Many omitted: the usual advice stands.
        let many = scan_with((0..5).map(|_| "x".repeat(100_000)).collect());
        assert!(!super::single_oversized(&many, reported_count(&many)));
        assert!(super::omitted_advice(&many, reported_count(&many)).contains("narrow the scope"));
        // One finding but shown: nothing omitted, no oversized claim.
        let small = scan_with(vec!["x".into()]);
        assert!(!super::single_oversized(&small, reported_count(&small)));
    }

    #[test]
    fn a_single_giant_finding_is_omitted_instead_of_overflowing_the_budget() {
        // Escaped lengths: a quote or backslash doubles, a newline is two, \u{1} is six,
        // and non-ASCII letters stay at their UTF-8 width.
        assert_eq!(escaped_len("a\"b\nc\\d\u{1}gün"), 20);
        // Backslashes double when JSON-escaped: 200k of them alone bust the 256 KiB budget,
        // first finding included — it is omitted whole, never shown over budget.
        let scan = Scan {
            checked: 1,
            findings: vec![Finding { id: 1, name: "\\".repeat(200_000), problem: "p".into(), suggested: None }],
            truncated: false,
            whole_page: true,
            views: vec![(1, "x".into(), 1, None, None, None, None, None, None)],
            document: None,
            document_name: None,
            children: true,
            page: None,
            fingerprint: fingerprint(Vec::new()),
        };
        assert_eq!(reported_count(&scan), 0);
        let json = findings_json(&scan);
        assert_eq!(json["findings"].as_array().map_or(99, |a| a.len()), 0);
        assert_eq!(json["findingsOmitted"].as_u64(), Some(1));
        assert_eq!(json["findingsBytes"].as_u64(), Some(0));
    }

    #[test]
    fn switching_pages_does_not_block_fix() {
        // The fingerprint is measured under each scope root, never under the page now
        // showing: another page (with whatever total it has) being current at Fix time
        // does not enter the comparison, so the same root still matches.
        let expected =
            fingerprint(vec![root_print(10, Some("frame_main".into()), Some(120), vec![(1, Some("steps".into())), (2, Some("heart".into()))])]);
        let now_same_root =
            fingerprint(vec![root_print(10, Some("frame_main".into()), Some(120), vec![(1, Some("steps".into())), (2, Some("heart".into()))])]);
        assert!(fingerprints_match(&expected, &now_same_root), "root 10 unchanged, whichever page is showing");
    }

    #[test]
    fn an_unmeasurable_root_measures_as_nothing() {
        // Root 10 as the Check saw it: named frame_main, 120 descendants, first layers steps/heart.
        let expected =
            fingerprint(vec![root_print(10, Some("frame_main".into()), Some(120), vec![(1, Some("steps".into())), (2, Some("heart".into()))])]);
        // The file was replaced on disk under the same tab, root id and all: its name,
        // descendant total or a first layer differs now.
        let renamed_root =
            fingerprint(vec![root_print(10, Some("frame_other".into()), Some(120), vec![(1, Some("steps".into())), (2, Some("heart".into()))])]);
        assert!(!fingerprints_match(&expected, &renamed_root), "the root itself was renamed");
        let replaced_total =
            fingerprint(vec![root_print(10, Some("frame_main".into()), Some(121), vec![(1, Some("steps".into())), (2, Some("heart".into()))])]);
        assert!(!fingerprints_match(&expected, &replaced_total), "the root's descendant total changed");
        let replaced_first =
            fingerprint(vec![root_print(10, Some("frame_main".into()), Some(120), vec![(1, Some("comp_steps".into())), (2, Some("heart".into()))])]);
        assert!(!fingerprints_match(&expected, &replaced_first), "a first layer under the root carries another name");
        let sentinel_gone = fingerprint(vec![root_print(10, Some("frame_main".into()), Some(120), vec![(2, Some("heart".into()))])]);
        assert!(!fingerprints_match(&expected, &sentinel_gone), "a first layer under the root is gone");
        // A root that no longer exists cannot be measured at all (`node.find` refuses
        // it), so the strict measurement answers `None` and Fix refuses: off-wasm every
        // host call fails, which is exactly that path.
        let scope = Scope {
            views: vec![(1, "steps".into(), 10, None, None, None, None, None, None)],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: true,
            fingerprint: expected.clone(),
        };
        let known: std::collections::HashMap<u64, &str> = scope.views.iter().map(|(id, name, _, _, _, _, _, _, _)| (*id, name.as_str())).collect();
        assert!(
            fingerprint_for_roots(&[10], &known, true, true, true, &mut NameCache::new(engine_call)).is_none(),
            "an unmeasurable root measures as nothing: stale, its layers then judged by name"
        );
        assert!(!fingerprints_match(&expected, &fingerprint(Vec::new())), "no roots measured, no match");
    }

    #[test]
    fn children_off_leaves_unchecked_descendants_alone() {
        // "Include layers inside" off: the fingerprint is only each checked root's
        // presence and name. Renaming a layer inside the checked frame that was not
        // itself checked (no total, no first layers sampled) cannot block the Fix —
        // only the root's own rename or disappearance can.
        let expected = fingerprint(vec![root_print(10, Some("frame_main".into()), None, Vec::new())]);
        let now_same = fingerprint(vec![root_print(10, Some("frame_main".into()), None, Vec::new())]);
        assert!(fingerprints_match(&expected, &now_same), "an unchecked descendant changed; the checked roots did not");
        let root_renamed = fingerprint(vec![root_print(10, Some("frame_other".into()), None, Vec::new())]);
        assert!(!fingerprints_match(&expected, &root_renamed), "the checked root itself was renamed");
        // And a root that no longer exists measures as nothing in shallow mode too.
        let known: std::collections::HashMap<u64, &str> = [(10, "frame_main")].into_iter().collect();
        assert!(
            fingerprint_for_roots(&[10], &known, true, true, false, &mut NameCache::new(engine_call)).is_none(),
            "a gone root measures as nothing, even shallow"
        );
    }

    #[test]
    fn a_renamed_leaf_root_skips_only_itself() {
        // children=false, two leaf layers each its own root: `heart` was renamed by hand
        // since the Check. Its root's print no longer matches (counted stale), but Fix
        // judges layers by name now: `steps` still renames, `heart` skips as changed.
        let expected =
            fingerprint(vec![root_print(1, Some("steps".into()), None, Vec::new()), root_print(2, Some("heart".into()), None, Vec::new())]);
        let now =
            fingerprint(vec![root_print(1, Some("steps".into()), None, Vec::new()), root_print(2, Some("heart_manual".into()), None, Vec::new())]);
        let matching = matching_roots(&expected, &now);
        assert!(matching.contains(&1) && !matching.contains(&2), "only the renamed leaf's root is stale");
        let views = vec![(1, "steps".into(), 1, None, None, None, None, None, None), (2, "heart".into(), 2, None, None, None, None, None, None)];
        let current = vec![(1, "steps".into(), None, None, true), (2, "heart_manual".into(), None, None, true)];
        let (kept, missing, changed) = partition_current(&views, &current);
        assert_eq!(kept, [(1, "steps".into(), 1, None, None, None, None, None, None)], "the unchanged leaf still renames");
        assert_eq!(missing, 0);
        assert_eq!(changed, 1, "the renamed leaf counts as changed, not as a batch failure");
    }

    #[test]
    fn a_renamed_deleted_or_moved_sentinel_skips_only_itself() {
        let _guard = scope_lock();
        // The production Fix path (measure -> matching roots -> scan_ids) against the
        // fake tree below: one checked frame (root 10) holding `steps` (11) and `heart`
        // (12). In each variant `heart` is renamed, deleted, or moved out of the frame
        // (an undo freed its id and a new layer elsewhere took it — the impostor): the
        // root print stales every time, `steps` still reaches the rename list, `heart`
        // never does.
        let expected =
            fingerprint(vec![root_print(10, Some("frame_main".into()), Some(2), vec![(11, Some("steps".into())), (12, Some("heart".into()))])]);
        let scope = Scope {
            views: vec![
                (
                    10,
                    "frame_main".into(),
                    10,
                    Some("FRAME".into()),
                    Some((0.0, 0.0, 100.0, 100.0)),
                    Some(77),
                    Some(77),
                    Some((0, None, None, 1)),
                    None,
                ),
                (
                    11,
                    "steps".into(),
                    10,
                    Some("RECTANGLE".into()),
                    Some((5.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(10),
                    Some((0, None, Some(12), 2)),
                    Some("frame_main".into()),
                ),
                (
                    12,
                    "heart".into(),
                    10,
                    Some("RECTANGLE".into()),
                    Some((20.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(10),
                    Some((1, Some(11), None, 2)),
                    Some("frame_main".into()),
                ),
            ],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: true,
            fingerprint: expected,
        };
        for mode in [0u8, 1, 2, 4] {
            fake_seed(mode);
            let mut cache = NameCache::new(fake_engine);
            let (now, memberships) = measure_scope_fingerprint(&scope, &mut cache);
            let matching = matching_roots(&scope.fingerprint, &now);
            if mode == 4 {
                assert!(matching.contains(&10), "mode 4: recreated in place under the root, the print still matches — geometry is the catcher");
            } else {
                assert!(matching.is_empty(), "mode {mode}: the root print stales");
            }
            let (scan, missing, changed, unreadable, unknown) = scan_ids(&scope, &memberships, &mut cache);
            let kept: Vec<u64> = scan.views.iter().map(|v| v.0).collect();
            assert_eq!(kept, [10, 11], "mode {mode}: unchanged layers still rename");
            assert!(!scan.findings.iter().any(|f| f.id == 12), "mode {mode}: heart is never in the rename list");
            assert!(scan.findings.iter().any(|f| f.id == 11 && f.suggested.as_deref() == Some("comp_steps")), "mode {mode}: steps renames");
            assert_eq!(unreadable, 0, "mode {mode}");
            assert_eq!(unknown, 0, "mode {mode}");
            if mode == 1 {
                assert_eq!((missing, changed), (1, 0), "mode 1: a deleted layer is missing, settled before membership");
            } else {
                assert_eq!((missing, changed), (0, 1), "mode {mode}: heart counts changed (by name, by membership, or by geometry)");
            }
            if mode != 4 {
                assert!(recorded_queries().contains(&(Some(10), None)), "mode {mode}: membership was fetched once for the stale root");
            }
        }
    }

    /// Every `root` a fake `node.find` was measured at, in call order.
    static FIND_ROOTS: std::sync::Mutex<Vec<Option<u64>>> = std::sync::Mutex::new(Vec::new());
    /// Every (root, name) a fake `node.find` was queried with, in call order.
    static FIND_QUERIES: std::sync::Mutex<Vec<(Option<u64>, Option<String>)>> = std::sync::Mutex::new(Vec::new());
    /// The fake document: layer id -> (name, type, geometry), and child -> parent.
    static FAKE_NODES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u64, (String, String, (f64, f64, f64, f64))>>> =
        std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    /// Every layer id a fake `object.rename` was applied to, in call order.
    static RENAMES: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
    /// Which fake page `page.list` reports as showing.
    static CURRENT_PAGE: std::sync::Mutex<u64> = std::sync::Mutex::new(77);
    static FAKE_PARENTS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u64, u64>>> =
        std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    /// The fake document's ordered children per parent (seeded explicitly where order matters).
    static FAKE_CHILDREN: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u64, Vec<u64>>>> =
        std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

    /// Seeds the fake tree: frame 10 (`frame_main`) always holds `steps` (11); mode 0
    /// renames the sentinel inside it, 1 deletes it, 2 moves a same-named impostor
    /// layer reusing id 12 outside the frame, 4 recreates it inside the frame at a
    /// different geometry, anything else leaves the checked tree (heart plus three
    /// more descendants, five in all) untouched.
    fn fake_seed(mode: u8) {
        let mut nodes: std::collections::HashMap<u64, (String, String, (f64, f64, f64, f64))> = [
            (10, ("frame_main".to_string(), "FRAME".to_string(), (0.0, 0.0, 100.0, 100.0))),
            (11, ("steps".to_string(), "RECTANGLE".to_string(), (5.0, 5.0, 10.0, 10.0))),
        ]
        .into_iter()
        .collect();
        let mut parents: std::collections::HashMap<u64, u64> = [(11, 10), (10, 77)].into_iter().collect();
        nodes.insert(77, ("Watch A".to_string(), "PAGE".to_string(), (0.0, 0.0, 0.0, 0.0)));
        match mode {
            0 => {
                nodes.insert(12, ("heart_manual".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
            }
            1 => {}
            2 => {
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (200.0, 200.0, 10.0, 10.0)));
            }
            4 => {
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (99.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
            }
            5 => {
                // `steps` (11) was moved out of frame 10 to the page (world position
                // kept) and a ninth child took its place in the count: the root's
                // total and first eight layers are unchanged, only membership can tell.
                parents.remove(&11);
                for i in 0..9u64 {
                    let id = 20 + i;
                    nodes.insert(
                        id,
                        (format!("extra_{}", (b'a' + i as u8) as char), "RECTANGLE".to_string(), (30.0 + 15.0 * i as f64, 5.0, 10.0, 10.0)),
                    );
                    parents.insert(id, 10);
                }
            }
            6 => {
                // Two pages: frame 10 with `steps` (11) on Watch A (77); a `heart` (12)
                // at the checked geometry exists only on Watch B (78) — the impostor.
                nodes.insert(77, ("Watch A".to_string(), "PAGE".to_string(), (0.0, 0.0, 0.0, 0.0)));
                nodes.insert(78, ("Watch B".to_string(), "PAGE".to_string(), (0.0, 0.0, 0.0, 0.0)));
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(10, 77);
                parents.insert(12, 78);
            }
            7 => {
                // Nested frames: outer 10 holds inner 20, which holds steps (11) and
                // heart (12) — the base tree's ids reused under the inner frame.
                nodes.insert(77, ("Watch A".to_string(), "PAGE".to_string(), (0.0, 0.0, 0.0, 0.0)));
                nodes.insert(20, ("frame_inner".to_string(), "FRAME".to_string(), (2.0, 2.0, 50.0, 50.0)));
                parents.insert(20, 10);
                parents.insert(11, 20);
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 20);
                parents.insert(10, 77);
            }
            11 => {
                // 10,001 fillers under frame 10 push `steps` (20000) past the 10,000-id
                // fetch limit: a full-set fetch cannot see it, a targeted name query can.
                for id in 100..=10100u64 {
                    nodes.insert(id, (format!("filler_{id}"), "RECTANGLE".to_string(), (500.0, 500.0, 10.0, 10.0)));
                    parents.insert(id, 10);
                }
                nodes.insert(20000, ("steps".to_string(), "RECTANGLE".to_string(), (5.0, 5.0, 10.0, 10.0)));
                parents.insert(20000, 10);
            }
            12 => {
                // 10,001 page-level `steps` copies push the checked one (90001, under
                // frame 90000) past the targeted name query's limit too: only the
                // transitive check through its named parent can still verify it.
                for id in 100..=10100u64 {
                    nodes.insert(id, ("steps".to_string(), "RECTANGLE".to_string(), (500.0, 500.0, 10.0, 10.0)));
                    parents.insert(id, 77);
                }
                nodes.insert(90000, ("frame_main".to_string(), "FRAME".to_string(), (0.0, 0.0, 100.0, 100.0)));
                parents.insert(90000, 77);
                nodes.insert(90001, ("steps".to_string(), "RECTANGLE".to_string(), (5.0, 5.0, 10.0, 10.0)));
                parents.insert(90001, 90000);
            }
            8 => {
                // The preceding sibling (11) was deleted: heart (12) is now first.
                nodes.remove(&11);
                parents.remove(&11);
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
            }
            9 => {
                // Heart recreated at the end of the same frame (order flipped by the
                // children-list override below): same id, name, type and geometry.
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
            }
            _ => {
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
                if mode == 3 {
                    for (id, name, x) in [(13, "extra_a", 30.0), (14, "extra_b", 45.0), (15, "extra_c", 60.0)] {
                        nodes.insert(id, (name.to_string(), "RECTANGLE".to_string(), (x, 5.0, 10.0, 10.0)));
                        parents.insert(id, 10);
                    }
                }
            }
        }
        let mut children: std::collections::HashMap<u64, Vec<u64>> = std::collections::HashMap::new();
        for (child, parent) in &parents {
            children.entry(*parent).or_default().push(*child);
        }
        for kids in children.values_mut() {
            kids.sort_unstable();
        }
        if mode == 9 {
            children.insert(10, vec![12, 11]);
        }
        match FAKE_NODES.lock() {
            Ok(mut guard) => *guard = nodes,
            Err(poisoned) => *poisoned.into_inner() = nodes,
        }
        match FAKE_PARENTS.lock() {
            Ok(mut guard) => *guard = parents,
            Err(poisoned) => *poisoned.into_inner() = parents,
        }
        match FAKE_CHILDREN.lock() {
            Ok(mut guard) => *guard = children,
            Err(poisoned) => *poisoned.into_inner() = children,
        }
        recorded_roots();
        recorded_queries();
        recorded_renames();
        match CURRENT_PAGE.lock() {
            Ok(mut guard) => *guard = 77,
            Err(poisoned) => *poisoned.into_inner() = 77,
        }
    }

    fn set_current_page(id: u64) {
        match CURRENT_PAGE.lock() {
            Ok(mut guard) => *guard = id,
            Err(poisoned) => *poisoned.into_inner() = id,
        }
    }

    fn recorded_renames() -> Vec<u64> {
        match RENAMES.lock() {
            Ok(mut renames) => std::mem::take(&mut *renames),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        }
    }

    fn fake_engine(command: &str, params: &figcraft_plugin_sdk::Value) -> figcraft_plugin_sdk::Result<figcraft_plugin_sdk::Value> {
        use figcraft_plugin_sdk::Value;
        match command {
            "node.find" => {
                let root = params.get("root").and_then(Value::as_u64);
                let name = params.get("name").and_then(Value::as_str).map(|s| s.to_string());
                match FIND_ROOTS.lock() {
                    Ok(mut roots) => roots.push(root),
                    Err(poisoned) => poisoned.into_inner().push(root),
                }
                match FIND_QUERIES.lock() {
                    Ok(mut queries) => queries.push((root, name.clone())),
                    Err(poisoned) => poisoned.into_inner().push((root, name.clone())),
                }
                let nodes = match FAKE_NODES.lock() {
                    Ok(guard) => guard.clone(),
                    Err(poisoned) => poisoned.into_inner().clone(),
                };
                let children = match FAKE_CHILDREN.lock() {
                    Ok(guard) => guard.clone(),
                    Err(poisoned) => poisoned.into_inner().clone(),
                };
                let Some(root) = root else {
                    return Ok(figcraft_plugin_sdk::json!({"ids": [], "total": 999}));
                };
                if !nodes.contains_key(&root) {
                    return Err("no such node".into());
                }
                let mut found: Vec<u64> = Vec::new();
                let mut stack: Vec<u64> = children.get(&root).cloned().unwrap_or_default().into_iter().rev().collect();
                let needle = name.as_deref().map(|n| n.to_lowercase());
                while let Some(id) = stack.pop() {
                    if let Some(kids) = children.get(&id) {
                        stack.extend(kids.iter().rev().copied());
                    }
                    let matches =
                        needle.as_ref().is_none_or(|n| nodes.get(&id).is_some_and(|(node_name, _, _)| node_name.to_lowercase().contains(n.as_str())));
                    if matches {
                        found.push(id);
                    }
                }
                let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
                Ok(figcraft_plugin_sdk::json!({"ids": found.iter().take(limit).collect::<Vec<_>>(), "total": found.len()}))
            }
            "node.get" => {
                let id = params["id"].as_u64().unwrap_or_default();
                let nodes = match FAKE_NODES.lock() {
                    Ok(guard) => guard.clone(),
                    Err(poisoned) => poisoned.into_inner().clone(),
                };
                let kids: Vec<u64> = match FAKE_CHILDREN.lock() {
                    Ok(guard) => guard.get(&id).cloned().unwrap_or_default(),
                    Err(poisoned) => poisoned.into_inner().get(&id).cloned().unwrap_or_default(),
                };
                match nodes.get(&id) {
                    Some((name, ty, (x, y, w, h))) => Ok(figcraft_plugin_sdk::json!({
                        "id": id, "name": name, "type": ty,
                        "absoluteBounds": {"x": x, "y": y, "width": w, "height": h},
                        "children": kids.iter().map(|k| figcraft_plugin_sdk::json!({"id": k})).collect::<Vec<_>>(),
                    })),
                    // Like the engine: a missing layer answers null, it does not fail.
                    None => Ok(figcraft_plugin_sdk::Value::Null),
                }
            }
            "doc.list" => Ok(figcraft_plugin_sdk::json!([{"index": 0, "id": 7, "name": "watch.figcraft", "dirty": false, "active": true}])),
            "page.list" => {
                let current = match CURRENT_PAGE.lock() {
                    Ok(guard) => *guard,
                    Err(poisoned) => *poisoned.into_inner(),
                };
                Ok(figcraft_plugin_sdk::json!([
                    {"id": 77, "name": "Watch A", "current": current == 77, "children": 1, "divider": false},
                    {"id": 78, "name": "Watch B", "current": current == 78, "children": 1, "divider": false},
                ]))
            }
            "object.rename" => {
                if let Some(id) = params["ids"].as_array().and_then(|a| a.first()).and_then(Value::as_u64) {
                    match RENAMES.lock() {
                        Ok(mut renames) => renames.push(id),
                        Err(poisoned) => poisoned.into_inner().push(id),
                    }
                }
                Ok(figcraft_plugin_sdk::json!({"renamed": 1}))
            }
            _ => Err("unexpected command".into()),
        }
    }

    fn recorded_roots() -> Vec<Option<u64>> {
        match FIND_ROOTS.lock() {
            Ok(mut roots) => std::mem::take(&mut *roots),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        }
    }

    fn recorded_queries() -> Vec<(Option<u64>, Option<String>)> {
        match FIND_QUERIES.lock() {
            Ok(mut queries) => std::mem::take(&mut *queries),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        }
    }

    #[test]
    fn fix_measures_only_the_checked_roots() {
        // The production Fix measurement (`measure_scope_fingerprint`) against a fake
        // host whose showing page (no root) has 999 layers while checked root 10 has 5:
        // the measurement taken at the checked root matches the checked fingerprint,
        // and the recorded calls prove Fix never fell back to measuring the showing page.
        let _guard = scope_lock();
        fake_seed(3);
        let expected = fingerprint(vec![root_print(
            10,
            Some("frame_main".into()),
            Some(5),
            vec![
                (11, Some("steps".into())),
                (12, Some("heart".into())),
                (13, Some("extra_a".into())),
                (14, Some("extra_b".into())),
                (15, Some("extra_c".into())),
            ],
        )]);
        let scope = Scope {
            views: vec![
                (
                    10,
                    "frame_main".into(),
                    10,
                    Some("FRAME".into()),
                    Some((0.0, 0.0, 100.0, 100.0)),
                    Some(77),
                    Some(77),
                    Some((0, None, None, 1)),
                    None,
                ),
                (
                    11,
                    "steps".into(),
                    10,
                    Some("RECTANGLE".into()),
                    Some((5.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(10),
                    Some((0, None, Some(12), 2)),
                    Some("frame_main".into()),
                ),
                (
                    12,
                    "heart".into(),
                    10,
                    Some("RECTANGLE".into()),
                    Some((20.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(10),
                    Some((1, Some(11), None, 2)),
                    Some("frame_main".into()),
                ),
            ],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: true,
            fingerprint: expected.clone(),
        };
        let mut cache = NameCache::new(fake_engine);
        let (measured, _) = measure_scope_fingerprint(&scope, &mut cache);
        assert!(fingerprints_match(&expected, &measured), "measured at root 10, not at the showing page");
        assert_eq!(recorded_roots(), [Some(10)], "the only measurement was taken at the checked root");
        assert!(cache.layers.contains_key(&11), "sentinel names were read through the shared cache");
        // A root that is gone answers as such, still at that root and nowhere else, and
        // its print matches nothing checked.
        let gone_scope = Scope { fingerprint: fingerprint(vec![root_print(999, Some("frame_main".into()), Some(5), Vec::new())]), ..scope.clone() };
        let (measured_gone, _) = measure_scope_fingerprint(&gone_scope, &mut cache);
        assert_eq!(recorded_roots(), [Some(999)]);
        assert!(!fingerprints_match(&gone_scope.fingerprint, &measured_gone), "a gone root matches nothing");
    }

    #[test]
    fn fix_renames_only_the_unchanged_layers() {
        // The full production Fix (`do_fix_with` against the fake host): an impostor
        // reusing heart's id outside the frame, and a heart recreated inside the frame
        // at a different geometry, must never reach `object.rename` — only the
        // unchanged `steps` does.
        let _guard = scope_lock();
        let expected =
            fingerprint(vec![root_print(10, Some("frame_main".into()), Some(2), vec![(11, Some("steps".into())), (12, Some("heart".into()))])]);
        let scope = Scope {
            views: vec![
                (
                    10,
                    "frame_main".into(),
                    10,
                    Some("FRAME".into()),
                    Some((0.0, 0.0, 100.0, 100.0)),
                    Some(77),
                    Some(77),
                    Some((0, None, None, 1)),
                    None,
                ),
                (
                    11,
                    "steps".into(),
                    10,
                    Some("RECTANGLE".into()),
                    Some((5.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(10),
                    Some((0, None, Some(12), 2)),
                    Some("frame_main".into()),
                ),
                (
                    12,
                    "heart".into(),
                    10,
                    Some("RECTANGLE".into()),
                    Some((20.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(10),
                    Some((1, Some(11), None, 2)),
                    Some("frame_main".into()),
                ),
            ],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: true,
            fingerprint: expected,
        };
        for mode in [2u8, 4] {
            fake_seed(mode);
            remember_scope(&Scan {
                checked: scope.views.len(),
                findings: Vec::new(),
                truncated: false,
                whole_page: false,
                views: scope.views.clone(),
                document: scope.document,
                document_name: scope.document_name.clone(),
                children: true,
                page: Some(77),
                fingerprint: scope.fingerprint.clone(),
            });
            let Ok(result) = super::do_fix_with(fake_engine) else {
                panic!("mode {mode}: Fix against the fake host should answer, not fail");
            };
            assert_eq!(result["renamed"].as_u64(), Some(1), "mode {mode}: only steps renames");
            assert_eq!(recorded_renames(), [11], "mode {mode}: object.rename reached only the unchanged layer");
        }
    }

    #[test]
    fn a_recreated_layer_at_another_place_is_changed() {
        // Own-root (children=false) impostor geometry: same id, name and type, moved.
        let views = vec![(2, "heart".into(), 2, Some("RECTANGLE".into()), Some((20.0, 5.0, 10.0, 10.0)), None, None, None, None)];
        let moved = vec![(2, "heart".into(), Some("RECTANGLE".into()), Some((200.0, 200.0, 10.0, 10.0)), true)];
        let (kept, missing, changed) = partition_current(&views, &moved);
        assert!(kept.is_empty() && missing == 0 && changed == 1, "geometry moved: changed, never renamed");
        let same = vec![(2, "heart".into(), Some("RECTANGLE".into()), Some((20.0, 5.0, 10.0, 10.0)), true)];
        let (kept, _, _) = partition_current(&views, &same);
        assert_eq!(kept.len(), 1, "unchanged geometry still renames");
    }

    #[test]
    fn an_impostor_on_another_page_is_not_renamed() {
        // children=false leaves 11 (`steps`, on Watch A) and 12 (`heart`, recreated at
        // the same absolute geometry on Watch B after an undo freed its id): name,
        // type and bounds all match for 12 — only its recorded page (and parent) differ.
        // Switching the showing page must not matter either way: membership is fetched
        // under the recorded page, never the current one.
        let _guard = scope_lock();
        let scope = Scope {
            views: vec![
                (
                    11,
                    "steps".into(),
                    11,
                    Some("RECTANGLE".into()),
                    Some((5.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(10),
                    Some((0, None, Some(12), 2)),
                    Some("frame_main".into()),
                ),
                (
                    12,
                    "heart".into(),
                    12,
                    Some("RECTANGLE".into()),
                    Some((20.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(10),
                    Some((1, Some(11), None, 2)),
                    Some("frame_main".into()),
                ),
            ],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: false,
            fingerprint: fingerprint(vec![
                root_print(11, Some("steps".into()), None, Vec::new()),
                root_print(12, Some("heart".into()), None, Vec::new()),
            ]),
        };
        for showing in [77u64, 78] {
            fake_seed(6);
            set_current_page(showing);
            remember_scope(&Scan {
                checked: scope.views.len(),
                findings: Vec::new(),
                truncated: false,
                whole_page: false,
                views: scope.views.clone(),
                document: scope.document,
                document_name: scope.document_name.clone(),
                children: false,
                page: Some(77),
                fingerprint: scope.fingerprint.clone(),
            });
            let Ok(result) = super::do_fix_with(fake_engine) else {
                panic!("showing page {showing}: Fix against the fake host should answer, not fail");
            };
            assert_eq!(result["renamed"].as_u64(), Some(1), "showing page {showing}: only steps renames");
            assert_eq!(recorded_renames(), [11], "showing page {showing}: the other-page impostor is never renamed");
        }
    }

    #[test]
    fn a_nested_selection_keeps_membership_through_the_ancestor() {
        // Inner frame (20) selected before its ancestor (10): traversal roots the inner
        // layers at 20, the fingerprint dedupe drops 20 under 10, and membership for
        // 20's layers must be resolved through the retained ancestor 10 — with nothing
        // changed, `steps` renames and nothing lands in membershipUnknown.
        let _guard = scope_lock();
        fake_seed(7);
        let expected = fingerprint(vec![root_print(
            10,
            Some("frame_main".into()),
            Some(3),
            vec![(20, Some("frame_inner".into())), (11, Some("steps".into())), (12, Some("heart".into()))],
        )]);
        let scope = Scope {
            views: vec![
                (
                    20,
                    "frame_inner".into(),
                    20,
                    Some("FRAME".into()),
                    Some((2.0, 2.0, 50.0, 50.0)),
                    Some(77),
                    Some(10),
                    Some((0, None, None, 1)),
                    Some("frame_main".into()),
                ),
                (
                    11,
                    "steps".into(),
                    20,
                    Some("RECTANGLE".into()),
                    Some((5.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(20),
                    Some((0, None, Some(12), 2)),
                    Some("frame_inner".into()),
                ),
                (
                    12,
                    "heart".into(),
                    20,
                    Some("RECTANGLE".into()),
                    Some((20.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(20),
                    Some((1, Some(11), None, 2)),
                    Some("frame_inner".into()),
                ),
                (
                    10,
                    "frame_main".into(),
                    10,
                    Some("FRAME".into()),
                    Some((0.0, 0.0, 100.0, 100.0)),
                    Some(77),
                    Some(77),
                    Some((0, None, None, 1)),
                    None,
                ),
            ],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: true,
            fingerprint: expected,
        };
        remember_scope(&Scan {
            checked: scope.views.len(),
            findings: Vec::new(),
            truncated: false,
            whole_page: false,
            views: scope.views.clone(),
            document: scope.document,
            document_name: scope.document_name.clone(),
            children: true,
            page: Some(77),
            fingerprint: scope.fingerprint.clone(),
        });
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(2), "steps and heart both rename");
        assert_eq!(result["membershipUnknown"].as_u64(), Some(0), "no layer lost its membership to the dedupe");
        assert_eq!(recorded_renames(), [11, 12]);
    }

    #[test]
    fn a_layer_beyond_the_fetch_cutoff_still_verifies_by_name() {
        // Page 77 holds over 10,000 descendants and the checked `steps` sits past the
        // full-fetch cutoff: the targeted name query under the page still finds it.
        let _guard = scope_lock();
        fake_seed(11);
        let scope = Scope {
            views: vec![(
                20000,
                "steps".into(),
                20000,
                Some("RECTANGLE".into()),
                Some((5.0, 5.0, 10.0, 10.0)),
                Some(77),
                Some(10),
                Some((10001, Some(10100), None, 10002)),
                Some("frame_main".into()),
            )],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: false,
            fingerprint: fingerprint(vec![root_print(20000, Some("steps".into()), None, Vec::new())]),
        };
        let mut cache = NameCache::new(fake_engine);
        let (scan, missing, changed, unreadable, unknown) = scan_ids(&scope, &std::collections::HashMap::new(), &mut cache);
        assert_eq!(scan.views.iter().map(|v| v.0).collect::<Vec<_>>(), [20000], "the cutoff layer still verifies and renames");
        assert_eq!((missing, changed, unreadable, unknown), (0, 0, 0, 0));
    }

    #[test]
    fn a_layer_verifies_through_its_parent_when_the_name_query_caps_out() {
        // 10,001 other `steps` on the page cap the targeted name query below the checked
        // layer (90001): membership stays Unknown by name, but its named parent (90000)
        // verifies under the page and the layer sits under that parent — transitive.
        let _guard = scope_lock();
        fake_seed(12);
        let scope = Scope {
            views: vec![(
                90001,
                "steps".into(),
                90001,
                Some("RECTANGLE".into()),
                Some((5.0, 5.0, 10.0, 10.0)),
                Some(77),
                Some(90000),
                Some((0, None, None, 1)),
                Some("frame_main".into()),
            )],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: false,
            fingerprint: fingerprint(vec![root_print(90001, Some("steps".into()), None, Vec::new())]),
        };
        let mut cache = NameCache::new(fake_engine);
        let (scan, missing, changed, unreadable, unknown) = scan_ids(&scope, &std::collections::HashMap::new(), &mut cache);
        assert_eq!(scan.views.iter().map(|v| v.0).collect::<Vec<_>>(), [90001], "verified transitively through its parent");
        assert_eq!((missing, changed, unreadable, unknown), (0, 0, 0, 0));
    }

    #[test]
    fn a_shallow_frame_and_child_both_survive_fix() {
        // Frame 10 and its `steps` child (11) selected with children off, nothing
        // edited since: the child's recorded parent is the frame, whose root set was
        // never fetched shallow — the parent check must fetch targetedly, not read
        // the shallow (absent) set as "not a member".
        let _guard = scope_lock();
        fake_seed(3);
        let scope = Scope {
            views: vec![
                (
                    10,
                    "frame_main".into(),
                    10,
                    Some("FRAME".into()),
                    Some((0.0, 0.0, 100.0, 100.0)),
                    Some(77),
                    Some(77),
                    Some((0, None, None, 1)),
                    None,
                ),
                (
                    11,
                    "steps".into(),
                    11,
                    Some("RECTANGLE".into()),
                    Some((5.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(10),
                    Some((0, None, Some(12), 2)),
                    Some("frame_main".into()),
                ),
            ],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: false,
            fingerprint: fingerprint(vec![
                root_print(10, Some("frame_main".into()), None, Vec::new()),
                root_print(11, Some("steps".into()), None, Vec::new()),
            ]),
        };
        remember_scope(&Scan {
            checked: scope.views.len(),
            findings: Vec::new(),
            truncated: false,
            whole_page: false,
            views: scope.views.clone(),
            document: scope.document,
            document_name: scope.document_name.clone(),
            children: false,
            page: Some(77),
            fingerprint: scope.fingerprint.clone(),
        });
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(1), "steps renames");
        assert_eq!(result["missing"].as_u64(), Some(0));
        assert_eq!(result["changed"].as_u64(), Some(0));
        assert_eq!(result["membershipUnknown"].as_u64(), Some(0), "the shallow parent check fetched targetedly instead of reading an empty set");
        assert_eq!(recorded_renames(), [11]);
    }

    #[test]
    fn descent_resolves_a_parent_past_the_sweep_cutoff() {
        // Seed 11 puts `steps` (20000) past a 10,000-id sweep under frame 10; the
        // targeted descent from the page still walks straight to its parent.
        let _guard = scope_lock();
        fake_seed(11);
        let resolved = super::resolve_parent_descent(fake_engine, 77, 20000, "steps");
        assert_eq!(resolved.map(|(pid, pname, _)| (pid, pname)), Some((10, "frame_main".to_string())));
    }

    #[test]
    fn roots_inside_other_roots_are_deduped() {
        // From the ancestry the scan itself walked (child -> parent), before any fetch:
        // 11 and 12 sit inside checked root 10, so only 10 is measured.
        let parents: std::collections::HashMap<u64, u64> = [(11, 10), (12, 10), (13, 11)].into_iter().collect();
        assert_eq!(covered_roots(&[10, 11, 12], &parents), [10]);
        assert_eq!(covered_roots(&[11, 12], &parents), [11, 12], "without the ancestor in the list, both stand");
    }

    #[test]
    fn a_layer_moved_out_of_its_root_is_not_renamed() {
        let _guard = scope_lock();
        // `steps` was reparented out of frame 10 to the page (world position kept, so
        // name, type and absolute geometry all still match) and a ninth child took its
        // place in the count: the root's total and first eight layers are unchanged, so
        // the fingerprint matches — only the always-on membership check catches it.
        fake_seed(5);
        let expected = fingerprint(vec![root_print(
            10,
            Some("frame_main".into()),
            Some(9),
            vec![
                (20, Some("extra_a".into())),
                (21, Some("extra_b".into())),
                (22, Some("extra_c".into())),
                (23, Some("extra_d".into())),
                (24, Some("extra_e".into())),
                (25, Some("extra_f".into())),
                (26, Some("extra_g".into())),
                (27, Some("extra_h".into())),
            ],
        )]);
        let scope = Scope {
            views: vec![
                (
                    11,
                    "steps".into(),
                    10,
                    Some("RECTANGLE".into()),
                    Some((5.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(10),
                    Some((0, None, Some(12), 2)),
                    Some("frame_main".into()),
                ),
                (
                    20,
                    "extra_a".into(),
                    10,
                    Some("RECTANGLE".into()),
                    Some((30.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(10),
                    Some((0, None, Some(21), 9)),
                    Some("frame_main".into()),
                ),
            ],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: true,
            fingerprint: expected.clone(),
        };
        let mut cache = NameCache::new(fake_engine);
        let (now, memberships) = measure_scope_fingerprint(&scope, &mut cache);
        assert!(fingerprints_match(&expected, &now), "the fingerprint itself still matches: total and first eight unchanged");
        let matching = matching_roots(&expected, &now);
        assert!(matching.contains(&10), "the fingerprint matches: only membership can catch the move");
        let (scan, missing, changed, unreadable, unknown) = scan_ids(&scope, &memberships, &mut cache);
        let kept: Vec<u64> = scan.views.iter().map(|v| v.0).collect();
        assert_eq!(kept, [20], "the moved-out layer is excluded by membership, its sibling still renames");
        assert_eq!((missing, changed, unreadable, unknown), (0, 1, 0, 0));
    }

    #[test]
    fn large_scope_suffix_matches_the_scope_kind() {
        assert!(super::large_scope_suffix(9000, 10, false).contains("fewer layers"), "selection advice");
        assert!(super::large_scope_suffix(9000, 10, true).contains("Whole current page"), "whole-page advice");
        assert!(super::large_scope_suffix(9000, 10, true).contains("empty selection scans the page"), "whole-page advice says a selection is needed");
        assert!(super::large_scope_suffix(10, 3000, true).contains("Whole current page"), "root-count advice too");
        assert_eq!(super::large_scope_suffix(10, 10, true), "", "small scopes get no suffix");
    }

    #[test]
    fn deleting_the_preceding_sibling_still_renames() {
        // `heart` (12) follows `steps` (11); `steps` was deleted since the Check. The
        // old absolute-index gate would skip `heart` (index 1 -> 0); the surviving-
        // neighbour order gate lets it rename — its recorded previous sibling is gone.
        let _guard = scope_lock();
        fake_seed(8);
        let scope = Scope {
            views: vec![
                (
                    10,
                    "frame_main".into(),
                    10,
                    Some("FRAME".into()),
                    Some((0.0, 0.0, 100.0, 100.0)),
                    Some(77),
                    Some(77),
                    Some((0, None, None, 1)),
                    None,
                ),
                (
                    12,
                    "heart".into(),
                    10,
                    Some("RECTANGLE".into()),
                    Some((20.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(10),
                    Some((1, Some(11), None, 2)),
                    Some("frame_main".into()),
                ),
            ],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: true,
            fingerprint: fingerprint(vec![root_print(
                10,
                Some("frame_main".into()),
                Some(2),
                vec![(11, Some("steps".into())), (12, Some("heart".into()))],
            )]),
        };
        remember_scope(&Scan {
            checked: scope.views.len(),
            findings: Vec::new(),
            truncated: false,
            whole_page: false,
            views: scope.views.clone(),
            document: scope.document,
            document_name: scope.document_name.clone(),
            children: true,
            page: Some(77),
            fingerprint: scope.fingerprint.clone(),
        });
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(1), "heart still renames after its preceding sibling was deleted");
        assert_eq!(recorded_renames(), [12]);
    }

    #[test]
    fn a_layer_recreated_at_the_same_place_but_wrong_order_is_not_renamed() {
        // `heart` (12) was deleted and recreated inside the same frame at the same
        // geometry, but at the end: its recorded previous sibling (11) now sits after
        // it, so the surviving-neighbour order fails and nothing renames.
        let _guard = scope_lock();
        fake_seed(9);
        let scope = Scope {
            views: vec![
                (
                    11,
                    "steps".into(),
                    10,
                    Some("RECTANGLE".into()),
                    Some((5.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(10),
                    Some((0, None, Some(12), 2)),
                    Some("frame_main".into()),
                ),
                (
                    12,
                    "heart".into(),
                    10,
                    Some("RECTANGLE".into()),
                    Some((20.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(10),
                    Some((1, Some(11), None, 2)),
                    Some("frame_main".into()),
                ),
            ],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: true,
            fingerprint: fingerprint(vec![root_print(
                10,
                Some("frame_main".into()),
                Some(2),
                vec![(11, Some("steps".into())), (12, Some("heart".into()))],
            )]),
        };
        remember_scope(&Scan {
            checked: scope.views.len(),
            findings: Vec::new(),
            truncated: false,
            whole_page: false,
            views: scope.views.clone(),
            document: scope.document,
            document_name: scope.document_name.clone(),
            children: true,
            page: Some(77),
            fingerprint: scope.fingerprint.clone(),
        });
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(0), "both layers sit on the wrong side of a surviving neighbour");
        assert!(recorded_renames().is_empty());
    }

    #[test]
    fn a_real_check_capture_arms_a_shallow_frame_and_child() {
        // The genuine capture path (`scan_with` against the fake host): frame 10 and
        // its `steps` child (11) selected, children off. The scan itself must record
        // 11's parent (10) and sibling context, arm the scope, and Fix renames steps.
        let _guard = scope_lock();
        fake_seed(3);
        let Ok(scanned) = super::scan_with(fake_engine, &[10, 11], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let steps = scanned.views.iter().find(|v| v.0 == 11).expect("steps was checked");
        assert_eq!(steps.6, Some(10), "the scan recorded steps' parent from its own traversal");
        assert_eq!(steps.7, Some((0, None, Some(12), 5)), "and its sibling context");
        assert_eq!(steps.5, Some(77), "and its page");
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(1), "steps renames through the captured scope");
        assert_eq!(result["membershipUnknown"].as_u64(), Some(0));
        assert_eq!(recorded_renames(), [11]);
    }
}
