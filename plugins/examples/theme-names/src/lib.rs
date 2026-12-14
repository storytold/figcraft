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
use std::collections::{HashMap, HashSet, VecDeque};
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
/// geometry, sibling order still holds, current engine guid token where the engine
/// reports one).
type Current = (u64, String, Option<String>, Option<Geometry>, bool, Option<String>);

/// A [`Current`] row borrowed, for partition's lookups.
type CurrentRef<'a> = (&'a str, Option<&'a str>, Option<Geometry>, bool, Option<&'a str>);

/// One checked layer's remembered view: (id, name at the Check, scope root id, type
/// then, absolute geometry then, page id then, parent id where the scan saw one,
/// sibling context then, parent's name then, engine guid token then, inside a
/// component main then). Name, type,
/// geometry and guid ride in the same `node.get` reads the scan already makes; page
/// and parent/siblings come from `page.list` and the scan's own parent/children
/// lists, so recording them costs no extra calls either (a directly selected leaf's
/// parent is resolved from a bounded page sweep at capture — see `scan`). The guid
/// is `None` where the engine reported none: on a guid-capable engine that layer's
/// identity was never established and Fix skips it; only an engine without the
/// field at all turns the token gate off (see `partition_current`).
type View = (u64, String, u64, Option<String>, Option<Geometry>, Option<u64>, Option<u64>, Option<Siblings>, Option<String>, Option<String>, bool);

/// A layer's place among its parent's children: (index, previous sibling id, next
/// sibling id, parent's child count). The gate is the surviving-neighbour order, not
/// the index itself: recorded neighbours that still sit under the parent must still
/// precede/follow this layer — a deleted neighbour shifts the index harmlessly, a
/// recreated layer landing on the wrong side of a surviving neighbour fails. Where
/// the engine reports a guid token (#3604) the partition's token gate is stronger —
/// it catches even a same-slot recreation, and a layer recorded without a token
/// there fails closed; only on an engine without the field at all does this order
/// gate remain the only same-slot protection (see [`partition_current`]).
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

/// Whether a panel Check's scan may arm a scope: only when it determined both its
/// page and its document (a scope without a recorded page cannot be verified at Fix
/// time, and one without a document id belongs to no document at all).
fn arm_scope(scan: &Scan) -> bool {
    scan.page.is_some() && scan.document.is_some()
}

/// How many captured views carry no resolved parent (the bounded sweep and the
/// targeted descent both failed to find one): disclosed in the panel note and the
/// log instead of degrading silently, and fail-closed at Fix where sibling context
/// was nevertheless recorded (see `scan_ids`).
fn unresolved_parent_count(views: &[View]) -> usize {
    views.iter().filter(|view| view.6.is_none()).count()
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
/// per-layer name gate reach (see [`Fingerprint`]) — except a refresh from
/// another path, which changes the document name *and* the checked roots and
/// invalidates the remembered scope outright in `do_fix_with`.
/// The id of the page showing for this run, from `page.list` (the read-only command
/// the manifest also asks permission for, to bind a checked scope to its page: the
/// page a layer was checked on is part of what Fix verifies, by fetching under the
/// recorded page id — never under whichever page happens to be showing at Fix time).
fn active_page(engine: EngineCall) -> Option<u64> {
    let pages = engine("page.list", &json!({})).ok()?;
    pages.as_array()?.iter().find(|p| p["current"].as_bool().unwrap_or(false)).and_then(|p| p["id"].as_u64())
}

/// Every page id the document currently has, from `page.list` — the proof that a
/// recorded page id still *is* a page at Fix time (an id-only children list alone
/// proves only that some node holds the child; allocator ids can be reused by a
/// component main after the original page is gone).
fn page_ids(engine: EngineCall) -> HashSet<u64> {
    match engine("page.list", &json!({})) {
        Ok(pages) => pages.as_array().map(|a| a.iter().filter_map(|p| p["id"].as_u64()).collect()).unwrap_or_default(),
        Err(_) => HashSet::new(),
    }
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
    /// Exact children lists by parent (`parent_kids`), shared between the
    /// `scan_ids` membership/sibling pass and the Fix-time ownership pass: one
    /// fetch per distinct parent per Fix callback, never two.
    kids: HashMap<u64, Option<KidsIndex>>,
}

impl NameCache {
    fn new(engine: EngineCall) -> Self {
        NameCache { engine, layers: HashMap::new(), kids: HashMap::new() }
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
            Read::Found(name, _, _, _) => Some(name),
            _ => None,
        }
    }
}

/// One checked layer's live read, as `scan_ids` partitions it: (name, type,
/// geometry, guid token).
type LayerRead = (String, Option<String>, Option<Geometry>, Option<String>);

/// One layer read: its name, type, geometry and guid token as found, gone (the host
/// answered but the id is not there), or unreadable (the read itself failed).
#[derive(Clone, Debug, PartialEq)]
enum Read {
    Found(String, Option<String>, Option<Geometry>, Option<String>),
    Gone,
    Failed,
}

/// The all-zero guid. The engine never emits it — tokenless layers simply carry no
/// `guid` key — so this sentinel is a defensive dead branch only: if some engine
/// ever answered zero, it must still read as no token (`None`), never as a token
/// every legacy layer would share.
const ZERO_GUID: &str = "00000000000000000000000000000000";

/// The guid token a `node.get` reply carries, normalized: a present non-zero string
/// is the token; a missing key or an empty value is `None` (legacy layer, or an
/// engine that took the guid-less retry below), and so is the zero sentinel above.
fn guid_token(node: &Value) -> Option<String> {
    let guid = node["guid"].as_str()?.trim();
    if guid.is_empty() || guid == ZERO_GUID { None } else { Some(guid.to_string()) }
}

/// Whether an engine error is the field rejection of an engine without `guid`
/// (`unknown field \`guid\`; valid keys: …` from inspect's field validation) — the
/// one failure worth exactly one guid-less retry; anything else propagates as-is.
/// Anchored on the exact ``unknown field `guid` `` form: on a guid-capable engine
/// a rejection of some *other* field also mentions `guid` (in its valid-keys
/// list), and matching that would set the unsupported flag on a capable engine.
/// The coupling is deliberate and fail-closed: legacy degradation depends on this
/// exact error format, so if the format ever changes the rejection simply stops
/// matching — Check reads fail (the error propagates) and Fix counts the affected
/// layers unreadable. The plugin never silently degrades the wrong way.
fn guid_rejected(error: &str) -> bool {
    error.contains("unknown field `guid`")
}

/// Whether this engine build has already rejected the `guid` field. Set on the
/// first rejection (see [`node_get`]) and never cleared within this panel
/// instance: guid support is a property of the running engine build, not of any
/// document, and the panel's guest instance lives for the session, so remembering
/// it here — instead of re-paying a rejected read + retry on every layer (10,000
/// layers would burn ~30,000 host imports of the 100,000 callback budget) — is
/// both safe and sufficient. A new panel instance starts unknown again and
/// re-learns once; nothing is persisted, for the same reason the checked scope is
/// not (see [`CHECKED`]). `None` tokens on a guid-less engine: the token gate
/// stays off.
static GUID_UNSUPPORTED: Mutex<bool> = Mutex::new(false);

fn guid_unsupported() -> bool {
    match GUID_UNSUPPORTED.lock() {
        Ok(flag) => *flag,
        Err(poisoned) => *poisoned.into_inner(),
    }
}

fn remember_guid_unsupported() {
    match GUID_UNSUPPORTED.lock() {
        Ok(mut flag) => *flag = true,
        Err(poisoned) => *poisoned.into_inner() = true,
    }
}

/// Test-only: forget the learned capability between guid tests sharing one process
/// (production never clears it — see [`GUID_UNSUPPORTED`]).
#[cfg(test)]
fn clear_guid_unsupported_cache() {
    match GUID_UNSUPPORTED.lock() {
        Ok(mut flag) => *flag = false,
        Err(poisoned) => *poisoned.into_inner() = false,
    }
}

/// One `node.get` for layer `id` with `fields` (guid included by the caller where a
/// token is being recorded): on a guid-less engine the first such read is rejected,
/// remembered ([`GUID_UNSUPPORTED`]), and repeated once without the field; every
/// later read in this instance goes guid-less directly — at most one wasted pair
/// of imports per instance instead of per layer. The token degrades to `None`
/// instead of failing the scan.
fn node_get(engine: EngineCall, id: u64, fields: &[&str]) -> Result<Value> {
    let wants_guid = fields.contains(&"guid");
    let effective: Vec<&str> =
        if wants_guid && guid_unsupported() { fields.iter().copied().filter(|field| *field != "guid").collect() } else { fields.to_vec() };
    match engine("node.get", &json!({"id": id, "fields": effective})) {
        Err(error) if effective.contains(&"guid") && guid_rejected(&error) => {
            remember_guid_unsupported();
            let fields: Vec<&str> = effective.iter().copied().filter(|field| *field != "guid").collect();
            engine("node.get", &json!({"id": id, "fields": fields}))
        }
        reply => reply,
    }
}

/// Reads layer `id` in one `node.get` (name, type, absolute geometry — and the guid
/// token where the engine has it — ride along free; a guid-less engine is retried
/// once without the field, see [`node_get`]).
fn read_layer(engine: EngineCall, id: u64) -> Read {
    match node_get(engine, id, &["name", "type", "absoluteBounds", "guid"]) {
        Ok(node) if node["id"].as_u64() == Some(id) => Read::Found(
            node["name"].as_str().unwrap_or_default().to_string(),
            node["type"].as_str().map(|t| t.to_string()),
            geometry_of(&node),
            guid_token(&node),
        ),
        Ok(_) => Read::Gone,
        Err(_) => Read::Failed,
    }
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

/// The top-level ancestor of `id` in the scan's parent map, walking up with the same
/// `len + 4096` step cap the other ancestry walks use (`covered_roots`,
/// `promoted_root`) so a cyclic parent map — impossible in a real tree, kept
/// terminating anyway — cannot loop forever. Resolved nodes are cached.
fn top_level_root(id: u64, parents: &HashMap<u64, u64>, cache: &mut HashMap<u64, u64>) -> u64 {
    if let Some(&root) = cache.get(&id) {
        return root;
    }
    let mut trail = Vec::new();
    let mut cur = id;
    let mut steps = 0;
    loop {
        if let Some(&root) = cache.get(&cur) {
            cur = root;
            break;
        }
        trail.push(cur);
        match parents.get(&cur) {
            Some(&parent) => cur = parent,
            None => break,
        }
        steps += 1;
        if steps > parents.len() + 4096 {
            break;
        }
    }
    for node in trail {
        cache.insert(node, cur);
    }
    cur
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

/// How many ids targeted fetches may retain at once: two full `MAX_LAYERS`
/// replies. One candidate-name set is the working set of a name group; a second
/// full reply can legitimately coexist (a parent fallback beside the page set),
/// but nothing more is needed before the group-end drops below run — past this,
/// the oldest entry goes (see [`TargetedCache`]).
const TARGETED_CACHE_MAX_IDS: usize = 2 * MAX_LAYERS;

/// Targeted membership fetches by (ancestor, name): the matching ids and their
/// total, or `None` when the fetch failed. Retention is bounded two ways: the
/// caller drops a name group's sets at group end and clears everything at page
/// group end — transitive parent-name sets share that page-group lifetime (a
/// shared page query, above all one whose text collides with the candidate name,
/// is fetched once for the group, not once per candidate) — and [`Self::fetch`]
/// evicts oldest-first while the total retained ids exceed
/// [`TARGETED_CACHE_MAX_IDS`], so the group lifetime can never accumulate
/// unbounded distinct parent-name sets on a capped page.
/// Oldest-first is the policy: candidates are processed page/name group by group,
/// so the oldest entries belong to groups already finished (least likely to be
/// asked again), and a plain FIFO needs no touch bookkeeping to keep the cache
/// honest. The newest entry is never evicted by the cap — the caller is answering
/// from it right now.
/// One targeted fetch's cache key: (ancestor, query name text).
type TargetedKey = (u64, String);

/// One targeted fetch's retained reply: the matching ids and their total, or
/// `None` when the fetch failed.
type TargetedFetch = Option<(HashSet<u64>, Option<u64>)>;

struct TargetedCache {
    entries: HashMap<TargetedKey, TargetedFetch>,
    order: VecDeque<TargetedKey>,
    total_ids: usize,
}

impl TargetedCache {
    fn new() -> Self {
        TargetedCache { entries: HashMap::new(), order: VecDeque::new(), total_ids: 0 }
    }

    /// The fetch for (ancestor, name), answered once and cached; on a miss the
    /// entry joins the back of the FIFO queue and over-cap oldest entries go.
    fn fetch(&mut self, engine: EngineCall, ancestor: u64, name: &str) -> &TargetedFetch {
        let key = (ancestor, name.to_string());
        if !self.entries.contains_key(&key) {
            let fetched = match engine("node.find", &json!({"root": ancestor, "name": name, "limit": MAX_LAYERS})) {
                Ok(found) => {
                    let set: HashSet<u64> = found["ids"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
                    Some((set, found["total"].as_u64()))
                }
                Err(_) => None,
            };
            if let Some((set, _)) = &fetched {
                self.total_ids += set.len();
            }
            self.entries.insert(key.clone(), fetched);
            self.order.push_back(key);
            self.evict_over_cap();
        }
        &self.entries[&(ancestor, name.to_string())]
    }

    fn evict_over_cap(&mut self) {
        while self.total_ids > TARGETED_CACHE_MAX_IDS && self.order.len() > 1 {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(Some((set, _))) = self.entries.remove(&oldest) {
                self.total_ids = self.total_ids.saturating_sub(set.len());
            }
        }
    }

    /// Drops every entry fetched for query text `name` (a finished name group's
    /// candidate-name sets), keeping the insertion order of the rest.
    fn retain_query_ne(&mut self, name: &str) {
        self.entries.retain(|(_, query), _| query != name);
        self.order = std::mem::take(&mut self.order).into_iter().filter(|(_, query)| query != name).collect();
        self.total_ids = self.entries.values().map(|fetched| fetched.as_ref().map_or(0, |(set, _)| set.len())).sum();
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.total_ids = 0;
    }
}

/// Membership of `id` under `ancestor`, decided by one targeted
/// `node.find{root: ancestor, name}` fetch per (ancestor, name) pair, cached in
/// `cache` (bounded — see [`TargetedCache`]): the engine still walks the subtree,
/// but the reply carries only matching ids (at most the limit), so a page or
/// parent with more layers than the limit cannot push this layer past the cutoff
/// the way a full-set fetch would. Present is membership; absent with the match
/// total fully returned is not; absent with the total over the returned — or a
/// failed fetch — decides nothing (`Unknown`).
fn targeted_state(engine: EngineCall, cache: &mut TargetedCache, ancestor: u64, name: &str, id: u64) -> MemberState {
    match cache.fetch(engine, ancestor, name) {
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

/// The ordered child ids in a `node.get` reply for `parent`, read strictly: a
/// reply whose `children` is present but not an array of id-carrying objects, or
/// that reports children (`childCount > 0`) without the list, decides nothing
/// (`None`) — answering from it could invent a `NotMember`. Absence of both is a
/// leaf's honest shape (engine `node_json_in` at depth 1 omits `children` exactly
/// when the layer has none) and reads as the empty list.
fn strict_children_ids(node: &Value, parent: u64) -> Option<Vec<u64>> {
    if node["id"].as_u64() != Some(parent) {
        return None;
    }
    match node.get("children") {
        Some(Value::Array(items)) => items.iter().map(|child| child["id"].as_u64()).collect(),
        Some(_) => None,
        None => match node.get("childCount") {
            None => Some(Vec::new()),
            Some(Value::Number(count)) if count.as_u64() == Some(0) => Some(Vec::new()),
            Some(_) => None,
        },
    }
}

/// `parent`'s children as an ordered list plus an id->index map, built once per
/// distinct parent: `None` when the parent cannot be read exactly. The read asks only
/// for `children` — engine-verified: `node_json_in` serializes children at its fixed
/// depth 1 regardless of fields, but applies the field filter to every node it
/// touches, so with `fields: ["children"]` each child comes back as a bare
/// `{"id": …}` (plus a `childCount` when it has children of its own) and no sibling
/// names ride along — an id-only parent read cannot blow the reply limit on names
/// the way the previous `fields: ["name"]` form could. It is not unbounded, though:
/// a parent of around a million children still serializes ~a million ids, and if
/// that reply fails the read is `None` here and the caller falls back to `Unknown`
/// (targeted/skip), never to an empty-but-successful list.
fn parent_kids(engine: EngineCall, cache: &mut HashMap<u64, Option<KidsIndex>>, parent: u64) -> Option<&KidsIndex> {
    cache
        .entry(parent)
        .or_insert_with(|| {
            let node = engine("node.get", &json!({"id": parent, "fields": ["children"]})).ok()?;
            let kids = strict_children_ids(&node, parent)?;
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
/// `fields: ["children"]` returns ids only, so sibling names cannot blow the reply
/// limit; an extreme child count can still fail that read, which is `None` here and
/// counted unknown by the caller). No weaker depth-first fallback is used: a layer
/// moved into a previous sibling's frame must fail this gate, not pass on a weaker
/// reading of its descendants.
fn sibling_order(engine: EngineCall, kids_cache: &mut HashMap<u64, Option<KidsIndex>>, parent: u64, id: u64, expected: Siblings) -> Option<bool> {
    parent_kids(engine, kids_cache, parent).map(|(_, index)| order_holds(index, id, expected))
}

/// Engine calls one capture may spend descending for unresolved parents, across
/// all roots: at most a tenth of the host's 100,000-call callback budget, reserving
/// the rest for the scan itself and its fingerprint. Past it, remaining roots stay
/// parentless (counted and disclosed — see [`unresolved_parent_count`]) instead of
/// the descent filling the host limit inside Check, before any warning could show.
const DESCENT_CALL_BUDGET: usize = 10_000;

/// One capture's descent state: the shared call budget plus the branch reads and
/// targeted finds already answered, so a later root never re-walks a branch an
/// earlier root's descent already read (roots under one frame share every level
/// above it).
#[derive(Default)]
struct DescentState {
    limit: usize,
    calls: usize,
    branches: HashMap<u64, Option<(String, String, Vec<u64>)>>,
    finds: HashMap<(u64, String), Option<Vec<u64>>>,
    /// Child -> parent links for the branches the descent chose to enter (the
    /// ancestry chain above a resolved parent, for component-ownership walks).
    parents: HashMap<u64, u64>,
    /// Whether branch reads also ask for `name` (capture descents need the
    /// parent's name for `parent_name`; Fix-time ownership descents do not —
    /// membership + type only, so wide subtrees stay off the reply-size limit).
    want_names: bool,
}

impl DescentState {
    fn new() -> Self {
        DescentState {
            limit: DESCENT_CALL_BUDGET,
            calls: 0,
            branches: HashMap::new(),
            finds: HashMap::new(),
            parents: HashMap::new(),
            want_names: true,
        }
    }

    /// Spends one descent call, or reports the budget exhausted (`false`).
    fn spend(&mut self) -> bool {
        if self.calls >= self.limit {
            return false;
        }
        self.calls += 1;
        true
    }

    fn exhausted(&self) -> bool {
        self.calls >= self.limit
    }
}

/// `branch`'s (name, type, ordered children) for the descent, cached across roots
/// in `state` and counted against its budget on a miss only. `None` when the read
/// fails, answers malformed, or the budget is spent.
fn descent_branch(engine: EngineCall, state: &mut DescentState, branch: u64) -> Option<(String, String, Vec<u64>)> {
    if let Some(cached) = state.branches.get(&branch) {
        return cached.clone();
    }
    let read = if state.spend() {
        let fields: &[&str] = if state.want_names { &["name", "children", "type"] } else { &["children", "type"] };
        engine("node.get", &json!({"id": branch, "fields": fields})).ok().and_then(|node| {
            let kids = strict_children_ids(&node, branch)?;
            Some((node["name"].as_str().unwrap_or_default().to_string(), node["type"].as_str().unwrap_or_default().to_string(), kids))
        })
    } else {
        None
    };
    state.branches.insert(branch, read.clone());
    read
}

/// The ids a targeted `node.find{root, name}` answered for the descent, cached
/// across roots in `state` and counted against its budget on a miss only; `None`
/// when the fetch failed or answered malformed.
fn descent_find(engine: EngineCall, state: &mut DescentState, root: u64, name: &str) -> Option<Vec<u64>> {
    let key = (root, name.to_string());
    if let Some(cached) = state.finds.get(&key) {
        return cached.clone();
    }
    let read = if state.spend() {
        match engine("node.find", &json!({"root": root, "name": name, "limit": MAX_LAYERS})) {
            Ok(found) => found["ids"].as_array().and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>()),
            Err(_) => None,
        }
    } else {
        None
    };
    state.finds.insert(key, read.clone());
    read
}

/// Resolves `target`'s parent by descending from `page`: at each branch, a targeted
/// `node.find{root: branch_child, name: target_name}` says which child subtree holds
/// the target (the engine's name filter is a case-insensitive substring, and its
/// traversal counts the whole subtree while answering only matches), until the
/// branch whose own children list contains the target — that branch is the parent,
/// returned with its name and children. Descent only, for roots the bounded sweep
/// could not reach; `None` when no branch answers, the reply shapes are malformed,
/// or `state`'s shared budget is spent. Branch reads and finds are cached in
/// `state` across the roots of one capture.
fn resolve_parent_descent_with(
    engine: EngineCall,
    state: &mut DescentState,
    page: u64,
    target: u64,
    target_name: &str,
) -> Option<(u64, String, Vec<u64>)> {
    let mut branch = page;
    for _ in 0..64 {
        let (branch_name, _, kids) = descent_branch(engine, state, branch)?;
        if kids.contains(&target) {
            return Some((branch, branch_name, kids));
        }
        let mut next = None;
        for kid in &kids {
            if descent_find(engine, state, *kid, target_name).is_some_and(|ids| ids.contains(&target)) {
                state.parents.entry(*kid).or_insert(branch);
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
    let known: HashMap<u64, &str> = scope.views.iter().map(|(id, name, _, _, _, _, _, _, _, _, _)| (*id, name.as_str())).collect();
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
    // The guid token each captured layer carried then (`None` on legacy layers or
    // engines without the field — see `partition_current` for when that fails closed).
    let mut layer_guids: Vec<Option<String>> = Vec::new();
    let mut entry_roots: Vec<u64> = Vec::new();
    // Child -> parent for every layer read at capture: lets the fingerprint drop
    // roots already covered by another checked root before spending any fetch on them.
    let mut parents: HashMap<u64, u64> = HashMap::new();
    // Names of parents found only by the selection sweep below (never visited layers).
    let mut swept_names: HashMap<u64, String> = HashMap::new();
    // Types of those swept/descent-read ancestors, for the component-ownership
    // walk at view building (a COMPONENT/COMPONENT_SET ancestor marks the layer).
    let mut swept_types: HashMap<u64, String> = HashMap::new();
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
                node_get(engine, id, &["name", "children", "type", "absoluteBounds", "guid"])?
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
            layer_guids.push(guid_token(&node));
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
            entry_roots = layers.iter().map(|(id, _)| top_level_root(*id, &parents, &mut cache)).collect();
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
            // Only the name, type, absolute geometry, the children ids (to walk
            // into) — and, on capture, the guid token — are read.
            let node = if capture {
                node_get(engine, id, &["name", "children", "type", "absoluteBounds", "guid"])?
            } else {
                engine("node.get", &json!({"id": id, "fields": ["name", "children", "type", "absoluteBounds"]}))?
            };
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
            layer_guids.push(guid_token(&node));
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
            // A top-level root first: one id-only read of the page's own children
            // (`fields: ["children"]` — ids only, no sibling names to blow the
            // reply) proves parent = page outright for every unresolved root in
            // the list, skipping the descendant sweep for them entirely. The
            // sweep lists descendants only, so it could never resolve them anyway
            // — it used to burn up to 10,000 unrelated reads before the page's own
            // list was consulted below. Only roots the page list does not contain
            // fall through to sweep + descent, exactly as before. The list is
            // cached for the whole capture (`page_children`, name empty from this
            // id-only read): the post-sweep page check and the descent's page
            // level below reuse it instead of re-reading the page.
            let mut page_children: Option<(String, Vec<u64>)> = None;
            if !unresolved.is_empty()
                && let Some(page) = page
                && let Ok(node) = engine("node.get", &json!({"id": page, "fields": ["children"]}))
                && let Some(kids) = strict_children_ids(&node, page)
            {
                page_children = Some((String::new(), kids.clone()));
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
                        let Ok(node) = engine("node.get", &json!({"id": pid, "fields": ["name", "children", "type"]})) else {
                            continue;
                        };
                        let kids: Vec<u64> =
                            node["children"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_u64()).collect()).unwrap_or_default();
                        swept_names.insert(pid, node["name"].as_str().unwrap_or_default().to_string());
                        swept_types.insert(pid, node["type"].as_str().unwrap_or_default().to_string());
                        // Record every swept link, not only unresolved resolutions:
                        // the ancestry walk for component ownership needs the chain
                        // above a resolved parent, whose links were read earlier in
                        // this same sweep (ancestors precede descendants in a find).
                        for kid in &kids {
                            parents.entry(*kid).or_insert(pid);
                        }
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
                // there — consult the page's own children directly for the leftovers.
                // Only when the page-first read failed/malformed (no cache) does that
                // consultation fetch here (with the page's name, cached alongside for
                // the descent seeding below). When the first read succeeded, pass 1
                // already scanned the whole list: every root still unresolved is by
                // construction not in it, and the sweep only removes roots — a second
                // clone-and-scan of the list could only re-prove that, so it is
                // skipped outright and the leftovers go straight to the descent.
                if !unresolved.is_empty()
                    && page_children.is_none()
                    && let Some(page) = page
                    && let Ok(node) = engine("node.get", &json!({"id": page, "fields": ["name", "children", "type"]}))
                {
                    swept_names.insert(page, node["name"].as_str().unwrap_or_default().to_string());
                    swept_types.insert(page, node["type"].as_str().unwrap_or_default().to_string());
                    let kids: Vec<u64> = node["children"].as_array().map(|a| a.iter().filter_map(|c| c["id"].as_u64()).collect()).unwrap_or_default();
                    page_children = Some((node["name"].as_str().unwrap_or_default().to_string(), kids.clone()));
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
                // page by targeted name queries instead of fetching the whole page —
                // under one shared call budget and branch cache for the whole capture
                // (see `DescentState`), so many roots cannot each re-walk the same
                // branches or fill the host budget before the scan can warn.
                if !unresolved.is_empty()
                    && let Some(page) = page
                {
                    let names: HashMap<u64, String> = layers.iter().map(|(id, name)| (*id, name.clone())).collect();
                    let mut descent = DescentState::new();
                    // Seed the descent's page branch from the capture's cached page
                    // list: level zero is then replayed from cache, not re-fetched.
                    // (Its name is "" when only the id-only read earned the list —
                    // harmless: a target on that list was already resolved above,
                    // so the descent never returns the page as a parent from it.)
                    if let Some((page_name, page_kids)) = &page_children {
                        descent.branches.insert(page, Some((page_name.clone(), String::new(), page_kids.clone())));
                    }
                    for root in unresolved.clone() {
                        if descent.exhausted() {
                            break;
                        }
                        let Some(name) = names.get(&root) else {
                            continue;
                        };
                        if let Some((pid, pname, kids)) = resolve_parent_descent_with(engine, &mut descent, page, root, name) {
                            swept_names.insert(pid, pname);
                            // Merge the descent's ancestry trail (branch types and
                            // chosen-branch parent links) for the ownership walk.
                            for (branch_id, reading) in &descent.branches {
                                if let Some((_, branch_type, _)) = reading {
                                    swept_types.entry(*branch_id).or_insert_with(|| branch_type.clone());
                                }
                            }
                            for (kid, parent_id) in &descent.parents {
                                parents.entry(*kid).or_insert(*parent_id);
                            }
                            children_lists.push((pid, kids.clone()));
                            // Every unresolved sibling in the returned children list
                            // has this parent too — register them all now, not only
                            // the descent's target: a sibling whose own descent later
                            // fails (its name query caps out) must not be left with
                            // sibling context but no parent (the bypass `scan_ids`
                            // also fails closed on, belt and braces).
                            for kid in &kids {
                                if unresolved.remove(kid) {
                                    parents.insert(*kid, pid);
                                }
                            }
                            parents.insert(root, pid);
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
        // One id -> name index for the whole build: parent names are O(1) lookups
        // here instead of a fresh scan of every checked layer per view. The page
        // itself is not in `layers`, so its name still comes only from
        // `swept_names` when a named read of it happened — exactly as before.
        let name_by_id: HashMap<u64, &String> = layers.iter().map(|(id, name)| (*id, name)).collect();
        let mut type_by_id: HashMap<u64, String> = swept_types.clone();
        for ((id, _), ty) in layers.iter().zip(&layer_types) {
            if let Some(ty) = ty {
                type_by_id.insert(*id, ty.clone());
            }
        }
        layers
            .iter()
            .zip(&entry_roots)
            .zip(&layer_types)
            .zip(&layer_geos)
            .zip(&layer_guids)
            .map(|(((((id, name), root), ty), geo), guid)| {
                let parent = parents.get(id).copied().or(if whole_page { page } else { None });
                let parent_name = parent.and_then(|p| name_by_id.get(&p).map(|n| (*n).clone()).or_else(|| swept_names.get(&p).cloned()));
                let in_component = inside_component_main(*id, &parents, &type_by_id);
                (*id, name.clone(), *root, ty.clone(), *geo, page, parent, siblings_of.get(id).copied(), parent_name, guid.clone(), in_component)
            })
            .collect()
    } else {
        Vec::new()
    };
    let fingerprint = if capture {
        let known: HashMap<u64, &str> = views.iter().map(|(id, name, _, _, _, _, _, _, _, _, _)| (*id, name.as_str())).collect();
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
/// with the missing, changed-since-check and tokenless-recorded counts: Fix
/// renames only these, so a
/// layer of another document — or a new layer reusing an id after an undo, however
/// faithfully it copies the name — is never touched for its name alone. A layer
/// recreated at a different place fails the geometry check even under its own root.
///
/// The guid token gate sits beside them: with a token recorded at the Check,
/// today’s token must be the same one — a different token means a recreated layer
/// (even same id, name, type, geometry and slot: the impostor the other gates
/// cannot tell apart), and a recorded token with none reported now is fail-closed
/// the same way (the token identity cannot be verified, so the layer counts
/// `changed`, never renamed on hope).
///
/// `token_required` is the caller’s verdict that the running engine reports guid
/// tokens at all (it learned the field from a rejection, or it didn’t). When it
/// holds, a layer recorded *without* a token — a legacy layer from a file saved
/// before tokens existed — is skipped and counted separately as `tokenless`
/// (not as `changed`: nothing about the layer changed since the Check, its
/// identity simply was never established). A different tokenless layer restored
/// into the same slot (for example by restoring an older saved version, which
/// recycles the id allocator under a matching name/type/geometry/order) is
/// indistinguishable from it, so Fix must skip it rather than rename on the
/// other gates alone — and say so, so a user with an older file is told why
/// Fix renamed nothing instead of being told their layers changed. Only on an
/// engine that rejects the `guid` field outright (`token_required` false) does
/// the gate stay off entirely, with the name/type/geometry/order gates
/// deciding, exactly as before #3604 — there no layer can carry a token.
fn partition_current(views: &[View], current: &[Current], token_required: bool) -> (Vec<View>, usize, usize, usize) {
    let current: HashMap<u64, CurrentRef<'_>> =
        current.iter().map(|(id, name, ty, geo, sib, guid)| (*id, (name.as_str(), ty.as_deref(), *geo, *sib, guid.as_deref()))).collect();
    let (mut kept, mut missing, mut changed, mut tokenless) = (Vec::new(), 0, 0, 0);
    for (id, expected, root, expected_ty, expected_geo, page, parent, expected_sib, parent_name, guid, in_component) in views {
        match current.get(id) {
            None => missing += 1,
            Some(&(name, ty, geo, order_ok, current_guid)) => {
                let other_gates_ok = name == expected.as_str()
                    && (expected_ty.is_none() || expected_ty.as_deref() == ty)
                    && (expected_geo.is_none() || *expected_geo == geo)
                    && (expected_sib.is_none() || order_ok);
                // No recorded token: identity established only where the engine
                // has no tokens to give (see the token gate note above) — there
                // today's token (or its absence) decides nothing.
                let token_ok = match (guid.as_deref(), current_guid) {
                    (Some(recorded), Some(now)) => recorded == now,
                    (None, _) => !token_required,
                    _ => false,
                };
                if other_gates_ok && token_ok {
                    kept.push((
                        *id,
                        name.to_string(),
                        *root,
                        expected_ty.clone(),
                        *expected_geo,
                        *page,
                        *parent,
                        *expected_sib,
                        parent_name.clone(),
                        guid.clone(),
                        *in_component,
                    ));
                } else if other_gates_ok && guid.is_none() && token_required {
                    // Everything measurable still matches; the only reason to
                    // skip is the missing recorded token.
                    tokenless += 1;
                } else {
                    changed += 1;
                }
            }
        }
    }
    (kept, missing, changed, tokenless)
}

/// Whether any strict ancestor of `id` in the capture's parent chain is a
/// component main (`COMPONENT`/`COMPONENT_SET` by engine type name): renaming such
/// a layer would sync to every instance of the main — including on pages the Check
/// never saw — so Fix skips those renames (scope honesty, see `do_fix_with`). The
/// chain walk is capped like the other ancestry walks; an unreadable ancestor
/// simply ends the walk at `false` (no evidence of ownership in what was read).
fn inside_component_main(id: u64, parents: &HashMap<u64, u64>, types: &HashMap<u64, String>) -> bool {
    let mut cur = id;
    let mut steps = 0;
    while let Some(&parent) = parents.get(&cur) {
        if matches!(types.get(&parent).map(String::as_str), Some("COMPONENT" | "COMPONENT_SET")) {
            return true;
        }
        cur = parent;
        steps += 1;
        if steps > parents.len() + 4096 {
            break;
        }
    }
    false
}

/// Whether an engine type name denotes a component main (or a set of variants).
fn is_component_type(ty: Option<&str>) -> bool {
    matches!(ty, Some("COMPONENT" | "COMPONENT_SET"))
}

/// The outcome of the Fix-time ownership verification for one rename candidate.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Ownership {
    /// A component main owns the layer (capture flag, own type, or a live ancestor).
    Owned,
    /// The live ancestry was verified end-to-end and no main is on it.
    NotOwned,
    /// Ownership could not be proven either way (live lookup failed/capped, or no
    /// page to descend from): the rename is skipped — fail-closed, never guessed.
    Unverified,
}

/// Fix-time ownership, freshly verified against the *current* tree — the capture
/// flag ([`inside_component_main`] at Check) is only the first defense, because
/// cases escape it: the layer *itself* is a top-level main (no strict ancestor
/// carries the mark, yet renaming it propagates through instance rebuilds), a
/// frame checked as ordinary was converted into a component after the Check (the
/// recorded flag is stale), and a whole frame — children untouched — was
/// reparented under a main (recorded links below the moved frame still hold, but
/// the frame's own link upward is new). So for every rename candidate, in order:
/// the capture flag (cheap, already trusted), the layer's own current type
/// (cached read — free), then the recorded ancestry chain with **every link
/// verified live** (each ancestor's current children list must still contain the
/// next link down, and each ancestor's type is re-read through the shared cache),
/// and finally — for chains the recorded views do not cover, or whose links no
/// longer verify — a targeted descent on the current tree, whose branch types and
/// links are all live reads. Only a chain verified live end-to-end (recorded
/// links all holding up to the page, or a descent reaching the page) proves
/// `NotOwned`; anything undecidable is `Unverified` and the caller skips the
/// rename. The same goes for types: the candidate's own type and every verified
/// ancestor's type must be readable at Fix — a failed/missing type read (e.g. a
/// converted frame whose name/type reply exceeds host limits while its id-only
/// children read still succeeds) is `Unverified`, never "not a main". The one
/// exception is the page link: a page is by definition not a component main, so
/// the id-only children proof closes the chain there without a full layer read
/// of the page (whose reply would drag in every child's details). Bounds:
/// ancestry steps capped as elsewhere; the descent shares one
/// budget/cache across the whole Fix run, and exact-children reads are cached per
/// distinct parent.
fn fresh_component_ownership(
    engine: EngineCall,
    cache: &mut NameCache,
    descent: &mut DescentState,
    view: &View,
    parents_of: &HashMap<u64, Option<u64>>,
    pages: &HashSet<u64>,
) -> Ownership {
    if view.10 {
        return Ownership::Owned;
    }
    let id = view.0;
    // The candidate's own type must be readable: an unreadable/missing type is
    // Unverified, never silently "not a main" (a converted main's name/type reply
    // can exceed host limits while its id-only children read still succeeds).
    match cache.read(id) {
        Read::Found(_, ty, _, _) => match ty.as_deref() {
            Some(ty) if is_component_type(Some(ty)) => return Ownership::Owned,
            Some(_) => {}
            None => return Ownership::Unverified,
        },
        _ => return Ownership::Unverified,
    }
    // Recorded chain, link by link, verified live.
    let mut child = id;
    let mut cur = parents_of.get(&id).copied().flatten();
    let mut steps = 0;
    while let Some(parent) = cur {
        if Some(parent) == view.5 {
            // The page link itself: the page's current children must hold `child`,
            // *and* the recorded page id must still be a page (`pages`, from the
            // document's page list — proved without dragging every child's
            // details through a full layer read, which a wide page can push over
            // the host limit). The id-only list alone proves only that some node
            // holds the child; after an undo freed the page, the reused id could
            // be a component main holding a matching child. Both proofs together
            // close the chain here; anything less falls through to the descent.
            if pages.contains(&parent) && matches!(parent_kids(engine, &mut cache.kids, parent), Some((_, index)) if index.contains_key(&child)) {
                return Ownership::NotOwned;
            }
            break;
        }
        match parent_kids(engine, &mut cache.kids, parent) {
            Some((_, index)) if index.contains_key(&child) => {}
            // Broken or unreadable recorded link: only a live descent can decide.
            _ => break,
        }
        // Link proven, but a proven link with an unreadable type proves nothing
        // about ownership — fail closed instead of walking on as "not a main".
        match cache.read(parent) {
            Read::Found(_, ty, _, _) => match ty.as_deref() {
                Some(ty) if is_component_type(Some(ty)) => return Ownership::Owned,
                Some(_) => {}
                None => return Ownership::Unverified,
            },
            _ => return Ownership::Unverified,
        }
        child = parent;
        cur = parents_of.get(&parent).copied().flatten();
        steps += 1;
        if steps > parents_of.len() + 4096 {
            return Ownership::Unverified;
        }
    }
    // Live descent on the current tree. Its page level starts from the shared
    // id-only children list (seeded branch, no name-carrying page read — on a
    // wide page those names alone can blow the reply limit); deeper levels ask
    // for children + type only (`want_names` off for this Fix-run descent).
    let Some(page) = view.5 else {
        return Ownership::Unverified;
    };
    if !descent.branches.contains_key(&page)
        && let Some((kids, _)) = parent_kids(engine, &mut cache.kids, page)
    {
        descent.branches.insert(page, Some((String::new(), String::new(), kids.clone())));
    }
    let Some((mut branch, _, _)) = resolve_parent_descent_with(engine, descent, page, id, &view.1) else {
        return Ownership::Unverified;
    };
    let mut steps = 0;
    loop {
        // Every branch on the live path must carry a readable type: a missing one
        // is Unverified — except the page branch itself, which closes the chain
        // by definition (a page is never a component main; see the recorded-chain
        // page link above).
        match descent.branches.get(&branch) {
            Some(Some((_, ty, _))) => {
                if is_component_type(Some(ty.as_str())) {
                    return Ownership::Owned;
                }
                if branch == page {
                    // The page closes the chain only when the recorded id is
                    // still a page in the document's page list (MINOR 1 proof).
                    return if pages.contains(&page) { Ownership::NotOwned } else { Ownership::Unverified };
                }
                if ty.is_empty() {
                    return Ownership::Unverified;
                }
            }
            _ => return Ownership::Unverified,
        }
        match descent.parents.get(&branch) {
            Some(&next) => branch = next,
            None => return Ownership::Unverified,
        }
        steps += 1;
        if steps > descent.parents.len() + 4096 {
            return Ownership::Unverified;
        }
    }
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
/// in all cases, beside the guid token gate there: a layer recreated elsewhere
/// under the same name, type and absolute geometry — or in the same slot of the
/// same parent — is indistinguishable unless a token was recorded, in which case
/// only the same token passes (see [`Fingerprint`]).
fn scan_ids(scope: &Scope, memberships: &HashMap<u64, Membership>, cache: &mut NameCache) -> (Scan, usize, usize, usize, usize, usize) {
    let mut present: Vec<View> = Vec::new();
    let mut reads: HashMap<u64, LayerRead> = HashMap::new();
    let (mut missing, mut unreadable) = (0, 0);
    for entry in &scope.views {
        match cache.read(entry.0) {
            Read::Found(name, ty, geo, guid) => {
                present.push(entry.clone());
                reads.insert(entry.0, (name, ty, geo, guid));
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
            let (name, ty, geo, guid) = &reads[&entry.0];
            (entry.0, name.clone(), ty.clone(), *geo, true, guid.clone())
        })
        .collect();
    // The reads above already asked for `guid` (through `read_layer`/`node_get`), so on a
    // guid-less engine the rejection has been learned by now and the token gate stays off;
    // on a guid-capable engine a tokenless recorded layer fails closed (see `partition_current`).
    let (partitioned, partition_missing, mut changed, tokenless) = partition_current(&present, &current0, !guid_unsupported());
    // Analyze before any ancestry work: only layers carrying a suggestion are
    // rename candidates and pay for membership queries — a validly named layer
    // (most of a large page) never triggers a page walk per distinct name.
    // Problem layers without a suggestion cannot rename either, so they too skip
    // the gates; they ride along as unresolved findings (below), never renamed.
    let mut candidates: Vec<View> = Vec::new();
    let mut report_only: HashSet<u64> = HashSet::new();
    for entry in partitioned.iter() {
        match analyze(&entry.1) {
            Some((_, Some(_))) => candidates.push(entry.clone()),
            Some(_) => {
                report_only.insert(entry.0);
            }
            None => {}
        }
    }
    // Membership is verified for every candidate that is not its own root, matching
    // fingerprint or not: a layer moved out of its checked root (world position kept)
    // must not rename on its name alone. Page membership is one full descendant fetch
    // per page when the page fits the fetch limit, falling back to a targeted name
    // query past it, and then to transitivity through a verified parent — except
    // where the recorded parent is the page itself and the exact children list
    // already contains the layer, which proves page membership outright. Parent
    // membership is the exact children list first, a targeted name query only when
    // that read failed. Targeted sets are bound to their groups: a name group's
    // sets drop at group end, transitive parent-name sets live to the page group
    // end beside them, and the cache caps total retained ids FIFO in between (see
    // `TargetedCache`). `Unknown` layers are skipped and counted separately —
    // never renamed on a guess, never called changed.
    let retained: HashSet<u64> = memberships.keys().copied().collect();
    let parents_of: HashMap<u64, Option<u64>> = scope.views.iter().map(|v| (v.0, v.6)).collect();
    let mut targeted: TargetedCache = TargetedCache::new();
    let mut page_sets: HashMap<u64, Membership> = HashMap::new();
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
        // Within the page, work name group by name group (first-seen order): the
        // targeted sets fetched for one name are dropped when its group ends —
        // retention stays bounded by a page, never by the whole run.
        let mut name_groups: Vec<(String, Vec<View>)> = Vec::new();
        for entry in group {
            match name_groups.iter_mut().find(|(name, _)| name == &entry.1) {
                Some((_, members)) => members.push(entry.clone()),
                None => name_groups.push((entry.1.clone(), vec![entry.clone()])),
            }
        }
        for (name, members) in &name_groups {
            for entry in members {
                let (id, expected, root, _, _, _, parent, _, _, _, _) = entry;
                // Fail closed on a partial capture: sibling context recorded but no
                // parent resolved (one sibling's descent failed where another's
                // succeeded) leaves nothing to order-check against — the layer is
                // Unknown, never renamed past the sibling gate.
                let sibling_without_parent = entry.7.is_some() && parent.is_none();
                let mut verdict = if sibling_without_parent { MemberState::Unknown } else { MemberState::Member };
                let mut parent_verdict = verdict;
                let mut exact_parent_list = false;
                if let Some(parent) = parent {
                    // Exact children list first (already fetched for the sibling order
                    // check below, one read per distinct parent): membership is id
                    // presence in it. Only when that read failed does the targeted name
                    // query answer — and past its cap it answers Unknown, never a guess.
                    parent_verdict = match parent_kids(cache.engine, &mut cache.kids, *parent) {
                        Some((_, index)) => {
                            exact_parent_list = true;
                            if index.contains_key(id) { MemberState::Member } else { MemberState::NotMember }
                        }
                        None => targeted_state(cache.engine, &mut targeted, *parent, expected, *id),
                    };
                    verdict = parent_verdict;
                }
                // A direct page child proven by the page's own exact children list
                // needs no separate page verdict: past the fetch/name caps a capped
                // page search could never return it, and transitivity through the
                // page's own id is impossible — the list is the proof.
                let proven_by_page_list = exact_parent_list && parent == page && parent_verdict == MemberState::Member;
                if verdict == MemberState::Member
                    && !proven_by_page_list
                    && let Some(page) = page
                {
                    ensure_membership(cache.engine, &mut page_sets, *page);
                    verdict = membership_state(&page_sets, *page, *id);
                    if verdict == MemberState::Unknown {
                        verdict = targeted_state(cache.engine, &mut targeted, *page, expected, *id);
                    }
                    // Transitive fallback: the parent-name set keeps the page
                    // group's lifetime like the candidate sets (the cache's FIFO
                    // cap bounds the total in between). Dropping it the moment it
                    // answers would re-pay a full capped page scan + reply parse
                    // for the next candidate sharing the key — above all when the
                    // parent name collides with the candidate name, where the
                    // page query above and this fallback are the same entry.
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
                    match sibling_order(cache.engine, &mut cache.kids, *parent, *id, expected_sib) {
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
            targeted.retain_query_ne(name);
        }
        if let Some(page) = page {
            page_sets.remove(page);
        }
        targeted.clear();
    }
    changed += stale_entries;
    // Verified candidates plus the suggestion-less problems (which skipped the
    // gates above and cannot rename), in partition order; validly named layers
    // were dropped by the analyze split and appear in neither.
    let verified: HashSet<u64> = layers.iter().map(|view| view.0).collect();
    let views: Vec<View> = partitioned.into_iter().filter(|view| verified.contains(&view.0) || report_only.contains(&view.0)).collect();
    let checked = views.len();
    let findings = views
        .iter()
        .filter_map(|(id, name, _, _, _, _, _, _, _, _, _)| {
            analyze(name).map(|(problem, suggested)| Finding { id: *id, name: name.clone(), problem, suggested })
        })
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
        tokenless,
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

/// The log line for findings past the cap, worded for where findings actually go:
/// a Check result carries the shown findings in its returned JSON, a Fix result
/// carries none at all (counts only), so the same line must not claim otherwise.
fn omitted_line(scan: &Scan, shown: usize, findings_returned: bool) -> Option<String> {
    let omitted = scan.findings.len() - shown;
    if omitted == 0 {
        return None;
    }
    Some(format!(
        "theme-names: …and {omitted} more finding(s) not shown here or in the {} ({shown} shown) — {}",
        if findings_returned { "returned findings JSON" } else { "Fix result JSON (counts only, no findings)" },
        omitted_advice(scan, shown)
    ))
}

/// How many of a capture's layers were recorded without a guid token on an
/// engine that reports tokens — layers from a file saved before tokens
/// existed. Fix will skip exactly those (their identity was never
/// established), so Check already says so instead of letting the Fix report
/// read as if the layers had changed. On an engine without the `guid` field
/// the token gate is off and nothing is counted here.
fn recorded_tokenless(scan: &Scan) -> usize {
    if guid_unsupported() {
        return 0;
    }
    scan.views.iter().filter(|view| view.9.is_none()).count()
}

/// The scan's heading, its findings one log line each (details stop at
/// [`reported_count`], the same cap as the returned JSON), how many checked layers no
/// longer exist or changed since the Check, and any findings past the cap. Every line
/// goes through `budget`. `unresolved_parents` is the captured scope's parentless
/// count (see [`unresolved_parent_count`]); `findings_returned` distinguishes a
/// Check result JSON (carries findings) from a Fix result JSON (counts only).
/// `tokenless` counts layers skipped (at Fix) or about to be skipped (at
/// Check) solely because no guid token was recorded for them.
fn report(
    scan: &Scan,
    missing: usize,
    changed: usize,
    tokenless: usize,
    unreadable: usize,
    unknown: usize,
    unresolved_parents: usize,
    findings_returned: bool,
    budget: &mut LogBudget,
) {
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
    if tokenless > 0 {
        budget.emit(&format!(
            "theme-names: {tokenless} checked layer(s) have no guid token from an older file and {} skipped — Fix cannot verify their identity; rename them manually",
            if findings_returned { "will be" } else { "were" }
        ));
    }
    if unreadable > 0 {
        budget.emit(&format!("theme-names: {unreadable} checked layer(s) could not be read and were skipped"));
    }
    if unknown > 0 {
        budget.emit(&format!("theme-names: {unknown} checked layer(s) could not be verified under their root and were skipped"));
    }
    if unresolved_parents > 0 {
        budget.emit(&format!(
            "theme-names: {unresolved_parents} checked layer(s) had no resolved parent (page sweep/descent) — parent checks were skipped or counted unknown where sibling context exists"
        ));
    }
    let shown = reported_count(scan);
    for finding in scan.findings.iter().take(shown) {
        budget.emit(&finding_line(finding));
    }
    if let Some(line) = omitted_line(scan, shown, findings_returned) {
        budget.emit(&line);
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
    let tokenless = recorded_tokenless(scan);
    format!(
        "Checked {} layer(s) on the {}: {} problem(s), {} with a suggestion{}{}{}",
        scan.checked,
        if scan.whole_page { "page" } else { "selection" },
        scan.findings.len(),
        fixable,
        if scan.truncated { " (incomplete scan: truncated at 10,000 layers)".to_string() } else { String::new() },
        if omitted > 0 { format!("; {omitted} finding(s) omitted — {}", omitted_advice(scan, shown)) } else { String::new() },
        if tokenless > 0 {
            format!("; {tokenless} checked layer(s) have no guid token from an older file — Fix will skip them (rename manually)")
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
        "tokenlessLayers": recorded_tokenless(scan),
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
    report(&scan, 0, 0, recorded_tokenless(&scan), 0, 0, 0, true, &mut budget);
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
    let active = active_document(engine);
    if !scope_belongs(&scope, active.as_ref().map(|(id, _)| *id)) {
        log("theme-names: Fix skipped — checked in another document — run Check again in this document");
        notify("Checked in another document — run Check again here; nothing renamed");
        return Ok(
            json!({"checked": 0, "renamed": 0, "unresolved": 0, "missing": 0, "changed": 0, "needsCheck": false, "wrongDocument": true, "truncated": false, "incompleteScan": false}),
        );
    }
    // The fingerprint no longer gates anything out by itself: roots that no longer
    // match are counted and logged, and their layers fall back to the per-layer
    // name gate in `scan_ids` (unchanged layers rename, changed or deleted ones
    // skip). The protection balance is now: document id (batch-wide, above) and
    // the per-layer name gate are the guards; the fingerprint is an early
    // warning that a root moved, was edited around, or was replaced. The one
    // exception is a file refresh: when the document name changed since the
    // Check *and* checked roots changed with it, the tab's snapshot was
    // replaced from another path under the same document id — the remembered
    // Check no longer describes this document, so it is invalidated outright
    // (a plain Save-As rename in-session changes the name but leaves the roots
    // untouched, and a same-path refresh keeps the name; neither is detectable
    // this way, and both stay covered only as far as the gates reach). One
    // shared name cache serves the fingerprint measurement and the partition
    // reads, so no checked layer is read twice in this run.
    let mut cache = NameCache::new(engine);
    let (now_fingerprint, memberships) = measure_scope_fingerprint(&scope, &mut cache);
    let matching = matching_roots(&scope.fingerprint, &now_fingerprint);
    let stale_roots = scope.fingerprint.roots.len() - matching.len();
    let active_name = active.as_ref().and_then(|(_, name)| name.as_deref());
    let refreshed = stale_roots > 0 && scope.document_name.is_some() && active_name.is_some() && active_name != scope.document_name.as_deref();
    if refreshed {
        clear_scope();
        log(
            "theme-names: Fix skipped — the file was refreshed from another path since the last Check (document name and checked roots changed); the remembered Check was invalidated — run Check again",
        );
        notify("File refreshed since the last Check — run Check again; nothing renamed");
        return Ok(
            json!({"checked": 0, "renamed": 0, "unresolved": 0, "missing": 0, "changed": 0, "noToken": 0, "needsCheck": true, "refreshed": true, "truncated": false, "incompleteScan": false}),
        );
    }
    let (scan, missing, changed, tokenless, unreadable, unknown) = scan_ids(&scope, &memberships, &mut cache);
    let mut budget = LogBudget::new();
    if stale_roots > 0 {
        budget.emit(&format!(
            "theme-names: {stale_roots} checked root(s) changed since the last Check; their layers were checked by name and membership"
        ));
    }
    report(&scan, missing, changed, tokenless, unreadable, unknown, unresolved_parent_count(&scope.views), false, &mut budget);
    if large_scope(scope.views.len(), scope.fingerprint.roots.len()) {
        budget.emit(&format!(
            "theme-names: large scope ({} layers, {} roots) — if this run fails or is rolled back, narrow the scope ({}), then Check again",
            scope.views.len(),
            scope.fingerprint.roots.len(),
            large_scope_advice(scope.whole_page)
        ));
    }
    // Scope honesty for component mains: renaming a layer inside a main — or a
    // main itself — syncs to every instance of that component, on pages this
    // Check never saw, so those renames are skipped and reported, never silently
    // propagated. (Instance discovery within the page would not change the call:
    // out-of-scope instances stay untouched either way.) Ownership is verified
    // freshly per candidate (`fresh_component_ownership`): the capture flag is only
    // the first defense — a top-level main carries no strict ancestor to mark,
    // and a frame converted into a component since the Check flips its type
    // under the recorded flag.
    let views_by_id: HashMap<u64, &View> = scan.views.iter().map(|view| (view.0, view)).collect();
    let parents_of: HashMap<u64, Option<u64>> = scope.views.iter().map(|view| (view.0, view.6)).collect();
    let mut descent = DescentState::new();
    descent.want_names = false;
    let pages = page_ids(engine);
    let mut renamed = 0;
    let mut skipped_component_main = 0;
    let mut skipped_component_names: Vec<String> = Vec::new();
    let mut ownership_unverified = 0;
    let mut unverified_names: Vec<String> = Vec::new();
    for finding in &scan.findings {
        if let Some(suggested) = &finding.suggested {
            let ownership = views_by_id
                .get(&finding.id)
                .map_or(Ownership::Unverified, |view| fresh_component_ownership(engine, &mut cache, &mut descent, view, &parents_of, &pages));
            match ownership {
                Ownership::Owned => {
                    skipped_component_main += 1;
                    skipped_component_names.push(short(&finding.name));
                    continue;
                }
                Ownership::Unverified => {
                    ownership_unverified += 1;
                    unverified_names.push(short(&finding.name));
                    continue;
                }
                Ownership::NotOwned => {}
            }
            engine("object.rename", &json!({"ids": [finding.id], "name": suggested}))?;
            renamed += 1;
            if renamed <= MAX_REPORTED {
                budget.emit(&format!("theme-names: renamed id {} {:?} -> {:?}", finding.id, short(&finding.name), short(suggested)));
            }
        }
    }
    if skipped_component_main > 0 {
        budget.emit(&format!(
            "theme-names: skipped {} rename(s) inside component mains ({}): out of scope — component sync would propagate them to instances, including pages never checked",
            skipped_component_main,
            skipped_component_names.iter().take(10).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if ownership_unverified > 0 {
        budget.emit(&format!(
            "theme-names: skipped {} rename(s) with unverified component ownership ({}): live ancestry could not be proven, so no rename was risked",
            ownership_unverified,
            unverified_names.iter().take(10).cloned().collect::<Vec<_>>().join(", ")
        ));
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
    let tokenless_note = if tokenless > 0 {
        format!("; {tokenless} layer(s) have no guid token from an older file and were skipped (rename manually)")
    } else {
        String::new()
    };
    let unreadable_note = if unreadable > 0 { format!("; {unreadable} layer(s) could not be read and were skipped") } else { String::new() };
    let unknown_note =
        if unknown > 0 { format!("; {unknown} layer(s) could not be verified under their root and were skipped") } else { String::new() };
    let component_note = if skipped_component_main > 0 {
        format!("; {skipped_component_main} rename(s) inside component mains skipped (would sync to instances)")
    } else {
        String::new()
    };
    let unverified_note = if ownership_unverified > 0 {
        format!("; {ownership_unverified} rename(s) skipped with unverified component ownership")
    } else {
        String::new()
    };
    notify(&format!(
        "Renamed {renamed} layer(s) in one undo step; {unresolved} problem(s) need a manual name{stale_note}{missing_note}{tokenless_note}{unreadable_note}{unknown_note}{component_note}{unverified_note}{incomplete}"
    ));
    Ok(json!({
        "checked": scan.checked,
        "renamed": renamed,
        "unresolved": unresolved,
        "missing": missing,
        "changed": changed,
        "noToken": tokenless,
        "unreadable": unreadable,
        "membershipUnknown": unknown,
        "componentMainSkipped": skipped_component_main,
        "ownershipUnverified": ownership_unverified,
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

/// The panel note for a Fix result: a refreshed file invalidates the remembered
/// Check, so its reason wins over the generic needs-Check prompt even though the
/// refresh result carries both flags.
fn fix_panel_note(result: &Value) -> String {
    if result["refreshed"].as_bool().unwrap_or(false) {
        "Nothing renamed: the file was refreshed from another path since the last Check — the remembered Check was invalidated; run Check again."
            .to_string()
    } else if result["needsCheck"].as_bool().unwrap_or(false) {
        "Nothing renamed: run Check first in this panel/session — Fix applies to the last Check in this panel/session.".to_string()
    } else if result["wrongDocument"].as_bool().unwrap_or(false) {
        "Nothing renamed: checked in another document — run Check again in this document.".to_string()
    } else {
        format!(
            "Renamed {} layer(s) (one undo step); {} problem(s) need manual names.{}{}{}{}{}{}{}{}{}",
            result["renamed"].as_u64().unwrap_or(0),
            result["unresolved"].as_u64().unwrap_or(0),
            if result["staleRoots"].as_u64().unwrap_or(0) > 0 {
                format!(
                    " {} checked root(s) changed since the Check; their layers were checked by name and membership.",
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
            if result["noToken"].as_u64().unwrap_or(0) > 0 {
                format!(
                    " {} layer(s) have no guid token from an older file and were skipped (rename manually).",
                    result["noToken"].as_u64().unwrap_or(0)
                )
            } else {
                String::new()
            },
            if result["unreadable"].as_u64().unwrap_or(0) > 0 {
                format!(" {} layer(s) could not be read and were skipped.", result["unreadable"].as_u64().unwrap_or(0))
            } else {
                String::new()
            },
            if result["membershipUnknown"].as_u64().unwrap_or(0) > 0 {
                format!(" {} layer(s) could not be verified under their root and were skipped.", result["membershipUnknown"].as_u64().unwrap_or(0))
            } else {
                String::new()
            },
            if result["componentMainSkipped"].as_u64().unwrap_or(0) > 0 {
                format!(
                    " {} rename(s) inside component mains skipped (would sync to instances).",
                    result["componentMainSkipped"].as_u64().unwrap_or(0)
                )
            } else {
                String::new()
            },
            if result["ownershipUnverified"].as_u64().unwrap_or(0) > 0 {
                format!(" {} rename(s) skipped with unverified component ownership.", result["ownershipUnverified"].as_u64().unwrap_or(0))
            } else {
                String::new()
            },
            if result["incompleteScan"].as_bool().unwrap_or(false) {
                " Incomplete scan: the Check was truncated at 10,000 layers, so layers beyond the limit were not checked or fixed."
            } else {
                ""
            }
        )
    }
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
            let unresolved_parents = unresolved_parent_count(&scan.views);
            report(&scan, 0, 0, recorded_tokenless(&scan), 0, 0, unresolved_parents, true, &mut budget);
            // A Check that could not determine its page and document arms nothing:
            // without the recorded page there is nothing to verify a later Fix
            // against, and without the document id the scope belongs nowhere.
            let armed = arm_scope(&scan);
            let unarmed_what = if armed {
                ""
            } else if scan.page.is_none() && scan.document.is_none() {
                "current page or document"
            } else if scan.page.is_none() {
                "current page"
            } else {
                "current document"
            };
            if armed {
                remember_scope(&scan);
            } else {
                budget.emit(&format!("theme-names: could not determine the {unarmed_what}; scope not armed — run Check again"));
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
                    "{} Nothing renamed yet — see the plugin log. Fix applies to the last Check in this panel/session, even if the selection changes.{}{}{}",
                    summary(&scan),
                    large_scope_suffix(scan.views.len(), scan.fingerprint.roots.len(), scan.whole_page),
                    if unresolved_parents > 0 {
                        format!(" {unresolved_parents} checked layer(s) had no resolved parent (page sweep/descent).")
                    } else {
                        String::new()
                    },
                    if armed { String::new() } else { format!(" Could not determine the {unarmed_what} — nothing was armed; run Check again.") }
                ),
                &event.values,
            )?;
            Ok(findings_json(&scan))
        }
        "fix" => {
            let result = do_fix()?;
            let note = fix_panel_note(&result);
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
            "Check first: findings go to the plugin log, nothing is renamed, and the checked layers are remembered with their names, in this document. Where the engine reports guid tokens, the scope is bound by them: layers from a file saved before tokens existed record none, and Fix skips those — it cannot verify their identity, so rename them manually (Check says how many); only on a legacy engine without the guid field is that gate off. Fix applies to the last Check in this panel/session: it renames only suggested layers from that checked scope whose name is unchanged since the Check (even if the selection changes), in one undo step; in another document it renames nothing, and if the file was refreshed from another path after the Check the remembered scope is invalidated — run Check again. Fix lives only in this panel — there is no standalone Fix command. No selection means the whole current page. The prefixes are our team's Theme Studio handoff convention, not a Huawei rule.",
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
        DescentState, Finding, Fingerprint, LogBudget, MemberState, NameCache, RootPrint, Scan, Scope, TARGETED_CACHE_MAX_IDS, TargetedCache, View,
        analyze, arm_scope, covered_roots, engine_call, escaped_len, finding_line, findings_json, fingerprint_for_roots, fingerprints_match,
        guid_token, matching_roots, measure_scope_fingerprint, omitted_line, parent_kids, partition_current, remember_scope, remembered_scope,
        reported_count, resolve_parent_descent_with, scan_ids, scope_belongs, short, sibling_order, slugify, summary, targeted_state, top_level_root,
        unresolved_parent_count,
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
                (7, "steps".into(), 7, Some("RECTANGLE".into()), None, None, None, None, None, None, false),
                (9, "heart".into(), 7, Some("RECTANGLE".into()), None, None, None, None, None, None, false),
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
                (1, "steps".into(), 1, None, None, None, None, None, None, None, false),
                (2, "BG Dial".into(), 2, None, None, None, None, None, None, None, false),
                (3, "heart".into(), 3, None, None, None, None, None, None, None, false),
            ],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: false,
            fingerprint: fingerprint(Vec::new()),
        };
        // Id 1 unchanged, id 2 now carries another layer's name (another document?), id 3 gone.
        let current = vec![(1, "steps".into(), None, None, true, None), (2, "comp_weather".into(), None, None, true, None)];
        let (kept, missing, changed, _tokenless) = partition_current(&scope.views, &current, false);
        assert_eq!(kept, [(1, "steps".into(), 1, None, None, None, None, None, None, None, false)]);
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
            views: (0..300).map(|i| (i, "x".into(), i, None, None, None, None, None, None, None, false)).collect(),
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
            views: (0..5).map(|i| (i, "x".into(), i, None, None, None, None, None, None, None, false)).collect(),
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
            views: vec![(1, "steps".into(), 1, None, None, None, None, None, None, None, false)],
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
            views: vec![(1, "x".into(), 1, None, None, None, None, None, None, None, false)],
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
    fn switching_pages_keeps_the_measured_root_matching() {
        // Measurement only (the `fingerprints_match` oracle): the fingerprint is
        // measured under each scope root, never under the page now showing, so
        // another page being current at Fix time does not enter the comparison
        // and the same root still matches. Whether a match or a stale root blocks
        // a rename is production Fix's decision — see
        // `a_stale_root_still_renames_unchanged_layers_through_fix`.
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
        // it), so the strict measurement answers `None`: off-wasm every host call
        // fails, which is exactly that path. This is the measurement oracle only —
        // production Fix measures non-strictly, counts the root stale, and still
        // judges its unchanged layers by name (see
        // `a_stale_root_still_renames_unchanged_layers_through_fix`).
        let scope = Scope {
            views: vec![(1, "steps".into(), 10, None, None, None, None, None, None, None, false)],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: true,
            fingerprint: expected.clone(),
        };
        let known: std::collections::HashMap<u64, &str> =
            scope.views.iter().map(|(id, name, _, _, _, _, _, _, _, _, _)| (*id, name.as_str())).collect();
        assert!(
            fingerprint_for_roots(&[10], &known, true, true, true, &mut NameCache::new(engine_call)).is_none(),
            "an unmeasurable root measures as nothing: stale, its layers then judged by name"
        );
        assert!(!fingerprints_match(&expected, &fingerprint(Vec::new())), "no roots measured, no match");
    }

    #[test]
    fn children_off_leaves_unchecked_descendants_alone() {
        // Measurement oracle (`fingerprints_match`): with "include layers inside"
        // off, the fingerprint is only each checked root's presence and name, so
        // renaming a layer inside the checked frame that was not itself checked
        // (no total, no first layers sampled) cannot stale the measurement — only
        // the root's own rename or disappearance can.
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
        let views = vec![
            (1, "steps".into(), 1, None, None, None, None, None, None, None, false),
            (2, "heart".into(), 2, None, None, None, None, None, None, None, false),
        ];
        let current = vec![(1, "steps".into(), None, None, true, None), (2, "heart_manual".into(), None, None, true, None)];
        let (kept, missing, changed, _tokenless) = partition_current(&views, &current, false);
        assert_eq!(kept, [(1, "steps".into(), 1, None, None, None, None, None, None, None, false)], "the unchanged leaf still renames");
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
                    None,
                    false,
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
                    None,
                    false,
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
                    None,
                    false,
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
            let (scan, missing, changed, _tokenless, unreadable, unknown) = scan_ids(&scope, &memberships, &mut cache);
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

    #[test]
    fn a_stale_root_still_renames_unchanged_layers_through_fix() {
        // The production Fix decision the measurement-oracle tests above cannot
        // speak for: capture frame 10, rename heart (12) by hand (the root print
        // stales: its sampled first layers no longer match), then run the whole
        // `do_fix_with` path. Fix must count and report the stale root, yet still
        // rename the unchanged steps (11) — a stale fingerprint warns, it blocks
        // nothing by itself; the per-layer gates decide.
        let _guard = scope_lock();
        fake_seed(3);
        let Ok(scanned) = super::scan_with(fake_engine, &[10], true, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        fake_seed(0);
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["staleRoots"].as_u64(), Some(1), "the renamed heart stales root 10's print, and Fix reports it");
        assert_eq!(result["renamed"].as_u64(), Some(1), "the unchanged steps still renames through the production path");
        assert_eq!(recorded_renames(), [11]);
    }

    /// Every `root` a fake `node.find` was measured at, in call order.
    static FIND_ROOTS: std::sync::Mutex<Vec<Option<u64>>> = std::sync::Mutex::new(Vec::new());
    /// Every (root, name) a fake `node.find` was queried with, in call order.
    static FIND_QUERIES: std::sync::Mutex<Vec<(Option<u64>, Option<String>)>> = std::sync::Mutex::new(Vec::new());
    /// One fake layer: (name, type, (x, y, width, height)).
    type FakeNode = (String, String, (f64, f64, f64, f64));

    /// The fake document: layer id -> (name, type, geometry), and child -> parent.
    static FAKE_NODES: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u64, FakeNode>>> =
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
    /// Malformed-shape mode for a children-only `node.get` of frame 10 (see
    /// `parent_kids`): 0 normal, 1 read error, 2 null reply, 3 `childCount` without
    /// `children`, 4 a child entry without an id, 5 leaf-style omission.
    static FAKE_KIDS_SHAPE: std::sync::Mutex<u8> = std::sync::Mutex::new(0);
    /// Whether the fake `doc.list` fails (no document id can be bound).
    static FAKE_DOC_FAILS: std::sync::Mutex<bool> = std::sync::Mutex::new(false);
    /// The fake document's name as `doc.list` reports it (a refresh from
    /// another path under the same tab/id changes it).
    static FAKE_DOC_NAME: std::sync::LazyLock<std::sync::Mutex<String>> =
        std::sync::LazyLock::new(|| std::sync::Mutex::new("watch.figcraft".to_string()));
    /// The fake document's guid tokens by layer id (absent id = no token reported).
    static FAKE_GUIDS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u64, String>>> =
        std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));
    /// Whether the fake engine is legacy for `guid`: a `node.get` asking for the
    /// field fails with the unknown-field error (the plugin must retry guid-less).
    static FAKE_GUID_LEGACY: std::sync::Mutex<bool> = std::sync::Mutex::new(false);
    /// Layer ids the guid-capable fake reports *without* a token (a legacy layer in
    /// an older file): seeded by mode 35, cleared by every seed.
    static FAKE_GUID_OMIT: std::sync::LazyLock<std::sync::Mutex<Vec<u64>>> = std::sync::LazyLock::new(|| std::sync::Mutex::new(Vec::new()));

    fn set_guid_legacy(legacy: bool) {
        match FAKE_GUID_LEGACY.lock() {
            Ok(mut guard) => *guard = legacy,
            Err(poisoned) => *poisoned.into_inner() = legacy,
        }
    }

    /// How many fake `node.get` calls asked for the `guid` field (the wasted-import
    /// meter for the capability cache: at most one per instance on legacy engines).
    static FAKE_GUID_REQUESTS: std::sync::Mutex<usize> = std::sync::Mutex::new(0);

    fn reset_guid_requests() {
        match FAKE_GUID_REQUESTS.lock() {
            Ok(mut guard) => *guard = 0,
            Err(poisoned) => *poisoned.into_inner() = 0,
        }
    }

    fn guid_request_count() -> usize {
        match FAKE_GUID_REQUESTS.lock() {
            Ok(guard) => *guard,
            Err(poisoned) => *poisoned.into_inner(),
        }
    }

    /// How many fake `node.get` calls read the page itself (id 77): page-first,
    /// post-sweep leftover check and the descent's page level must share one read
    /// per capture.
    static FAKE_PAGE_READS: std::sync::Mutex<usize> = std::sync::Mutex::new(0);

    fn reset_page_reads() {
        match FAKE_PAGE_READS.lock() {
            Ok(mut guard) => *guard = 0,
            Err(poisoned) => *poisoned.into_inner() = 0,
        }
    }

    fn page_read_count() -> usize {
        match FAKE_PAGE_READS.lock() {
            Ok(guard) => *guard,
            Err(poisoned) => *poisoned.into_inner(),
        }
    }

    /// Whether a type-bearing read (fields incl. `absoluteBounds`, the
    /// `read_layer` shape) of layer 10 fails — the converted frame whose
    /// name/type/bounds reply exceeds host limits while its id-only children
    /// read still succeeds (mode 38).
    static FAKE_TYPE_FAIL_10: std::sync::Mutex<bool> = std::sync::Mutex::new(false);

    fn set_type_fail_10(fails: bool) {
        match FAKE_TYPE_FAIL_10.lock() {
            Ok(mut guard) => *guard = fails,
            Err(poisoned) => *poisoned.into_inner() = fails,
        }
    }

    /// Whether a full layer-cache read of the page itself (fields incl.
    /// `absoluteBounds`) fails — the wide page whose full reply exceeds host
    /// limits while its id-only children list still answers (mode 39).
    static FAKE_PAGE_TYPE_FAIL: std::sync::Mutex<bool> = std::sync::Mutex::new(false);

    fn set_page_type_fail(fails: bool) {
        match FAKE_PAGE_TYPE_FAIL.lock() {
            Ok(mut guard) => *guard = fails,
            Err(poisoned) => *poisoned.into_inner() = fails,
        }
    }

    /// Whether page 77 no longer exists as a page (its id reused by a component
    /// main): `page.list` then omits it (mode 41).
    static FAKE_PAGE_GONE: std::sync::Mutex<bool> = std::sync::Mutex::new(false);

    fn set_page_gone(gone: bool) {
        match FAKE_PAGE_GONE.lock() {
            Ok(mut guard) => *guard = gone,
            Err(poisoned) => *poisoned.into_inner() = gone,
        }
    }

    /// Whether a names-carrying read of the page itself fails (wide page: the
    /// reply's top-level names blow the host limit; id-only/type-only reads of
    /// the same page still answer — mode 40).
    static FAKE_PAGE_NAMES_FAIL: std::sync::Mutex<bool> = std::sync::Mutex::new(false);

    fn set_page_names_fail(fails: bool) {
        match FAKE_PAGE_NAMES_FAIL.lock() {
            Ok(mut guard) => *guard = fails,
            Err(poisoned) => *poisoned.into_inner() = fails,
        }
    }

    /// How many id-only children reads of layer 10 the fake host served (the
    /// shared-kids-cache meter: one per Fix callback per parent).
    static FAKE_KIDS10_READS: std::sync::Mutex<usize> = std::sync::Mutex::new(0);

    fn reset_kids10_reads() {
        match FAKE_KIDS10_READS.lock() {
            Ok(mut guard) => *guard = 0,
            Err(poisoned) => *poisoned.into_inner() = 0,
        }
    }

    fn kids10_read_count() -> usize {
        match FAKE_KIDS10_READS.lock() {
            Ok(guard) => *guard,
            Err(poisoned) => *poisoned.into_inner(),
        }
    }

    fn set_fake_kids_shape(shape: u8) {
        match FAKE_KIDS_SHAPE.lock() {
            Ok(mut guard) => *guard = shape,
            Err(poisoned) => *poisoned.into_inner() = shape,
        }
    }

    fn set_doc_list_fails(fails: bool) {
        match FAKE_DOC_FAILS.lock() {
            Ok(mut guard) => *guard = fails,
            Err(poisoned) => *poisoned.into_inner() = fails,
        }
    }

    fn set_doc_name(name: &str) {
        match FAKE_DOC_NAME.lock() {
            Ok(mut guard) => *guard = name.to_string(),
            Err(poisoned) => *poisoned.into_inner() = name.to_string(),
        }
    }

    /// Seeds the fake tree: frame 10 (`frame_main`) always holds `steps` (11); mode 0
    /// renames the sentinel inside it, 1 deletes it, 2 moves a same-named impostor
    /// layer reusing id 12 outside the frame, 4 recreates it inside the frame at a
    /// different geometry, anything else leaves the checked tree (heart plus three
    /// more descendants, five in all) untouched.
    fn fake_seed(mode: u8) {
        let mut nodes: std::collections::HashMap<u64, FakeNode> = [
            (10, ("frame_main".to_string(), "FRAME".to_string(), (0.0, 0.0, 100.0, 100.0))),
            (11, ("steps".to_string(), "RECTANGLE".to_string(), (5.0, 5.0, 10.0, 10.0))),
        ]
        .into_iter()
        .collect();
        let mut parents: std::collections::HashMap<u64, u64> = [(11, 10), (10, 77)].into_iter().collect();
        nodes.insert(77, ("Watch A".to_string(), "PAGE".to_string(), (0.0, 0.0, 0.0, 0.0)));
        let mut guids: std::collections::HashMap<u64, String> = std::collections::HashMap::new();
        let mut guid_omit: Vec<u64> = Vec::new();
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
            20 => {
                // Mode 12, times five: 10,001 page-level `steps` copies cap the
                // targeted page query, and five checked `steps` sit under five
                // distinct parent frames (91000+i under 90000+i) — the first two
                // parents share the name `frame_same`, the rest are distinct — so
                // transitive verification fetches one parent-name set per parent.
                for id in 100..=10100u64 {
                    nodes.insert(id, ("steps".to_string(), "RECTANGLE".to_string(), (500.0, 500.0, 10.0, 10.0)));
                    parents.insert(id, 77);
                }
                for i in 0..5u64 {
                    let parent_id = 90000 + i;
                    let parent_name = if i < 2 { "frame_same".to_string() } else { format!("frame_parent_{i}") };
                    nodes.insert(parent_id, (parent_name, "FRAME".to_string(), (0.0, 0.0, 100.0, 100.0)));
                    parents.insert(parent_id, 77);
                    let candidate = 91000 + i;
                    nodes.insert(candidate, ("steps".to_string(), "RECTANGLE".to_string(), (5.0 + i as f64, 5.0, 10.0, 10.0)));
                    parents.insert(candidate, parent_id);
                }
            }
            21 => {
                // Parent and candidates share the name `steps` (and therefore the
                // targeted cache key): frame 50 is itself named `steps`, holds
                // 10,001 `steps` fillers (200..=10200), then the two checked
                // `steps` (91000, 91001) last — a page-wide `steps` query caps out
                // below both candidates but still contains the parent.
                nodes.insert(50, ("steps".to_string(), "FRAME".to_string(), (0.0, 0.0, 100.0, 100.0)));
                parents.insert(50, 77);
                for id in 200..=10200u64 {
                    nodes.insert(id, ("steps".to_string(), "RECTANGLE".to_string(), (500.0, 500.0, 10.0, 10.0)));
                    parents.insert(id, 50);
                }
                nodes.insert(91000, ("steps".to_string(), "RECTANGLE".to_string(), (5.0, 5.0, 10.0, 10.0)));
                parents.insert(91000, 50);
                nodes.insert(91001, ("steps".to_string(), "RECTANGLE".to_string(), (15.0, 5.0, 10.0, 10.0)));
                parents.insert(91001, 50);
            }
            29 => {
                // Guid-capable originals (capture half of the same-slot test):
                // steps/heart under frame 10 with tokens a…/b….
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
                guids.insert(10, "ffffffffffffffffffffffffffffffff".to_string());
                guids.insert(11, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string());
                guids.insert(12, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string());
            }
            30 => {
                // The same-slot impostor: identical tree, order and geometry, but
                // heart (12) carries a fresh token c… — only the guid can tell.
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
                guids.insert(10, "ffffffffffffffffffffffffffffffff".to_string());
                guids.insert(11, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string());
                guids.insert(12, "cccccccccccccccccccccccccccccccc".to_string());
            }
            31 => {
                // Component main 60 holding `steps` (61), plus a same-page instance
                // 70 of it holding its own `steps` copy (71). The base frame 10 /
                // steps 11 pair rides along as the ordinary, renamable control.
                nodes.insert(60, ("comp_main".to_string(), "COMPONENT".to_string(), (300.0, 0.0, 100.0, 100.0)));
                parents.insert(60, 77);
                nodes.insert(61, ("steps".to_string(), "RECTANGLE".to_string(), (305.0, 5.0, 10.0, 10.0)));
                parents.insert(61, 60);
                nodes.insert(70, ("comp_main".to_string(), "INSTANCE".to_string(), (500.0, 0.0, 100.0, 100.0)));
                parents.insert(70, 77);
                nodes.insert(71, ("steps".to_string(), "RECTANGLE".to_string(), (505.0, 5.0, 10.0, 10.0)));
                parents.insert(71, 70);
            }
            32 => {
                // A top-level component main itself named `steps` (60): no strict
                // ancestor marks it at capture — only its own type can.
                nodes.insert(60, ("steps".to_string(), "COMPONENT".to_string(), (300.0, 0.0, 50.0, 50.0)));
                parents.insert(60, 77);
            }
            33 => {
                // Ordinary frame 10 holding `steps` (11) (capture half of the
                // conversion fixture; mode 34 is its sequel).
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
            }
            34 => {
                // Same ids, names, geometry and order — frame 10 was converted into
                // a component main after the Check (same id, COMPONENT type now).
                nodes.insert(10, ("frame_main".to_string(), "COMPONENT".to_string(), (0.0, 0.0, 100.0, 100.0)));
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
            }
            36 => {
                // Reparenting sequel (from mode 33's capture): frame 10 — same id,
                // children and geometry — now sits under component main 60 instead
                // of directly on the page.
                nodes.insert(60, ("comp_main".to_string(), "COMPONENT".to_string(), (300.0, 0.0, 100.0, 100.0)));
                parents.insert(60, 77);
                parents.insert(10, 60);
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
            }
            37 => {
                // Fail-closed fixture: 10,001 `steps` fillers under frame 10 push
                // the checked `steps` (91000, last) past every targeted name query,
                // so a live descent from the page cannot reach it at Fix time.
                for id in 200..=10200u64 {
                    nodes.insert(id, ("steps".to_string(), "RECTANGLE".to_string(), (500.0, 500.0, 10.0, 10.0)));
                    parents.insert(id, 10);
                }
                nodes.insert(91000, ("steps".to_string(), "RECTANGLE".to_string(), (5.0, 5.0, 10.0, 10.0)));
                parents.insert(91000, 10);
            }
            38 => {
                // Mode 34 (frame 10 converted to COMPONENT) plus the type-read
                // failure for layer 10 (see FAKE_TYPE_FAIL_10): its id-only
                // children read still answers, its name/type/bounds read does not.
                nodes.insert(10, ("frame_main".to_string(), "COMPONENT".to_string(), (0.0, 0.0, 100.0, 100.0)));
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
            }
            39 => {
                // Wide page: 300 top-level fillers beside frame 10 (the page's
                // full layer reply fails — see FAKE_PAGE_TYPE_FAIL — while its
                // id-only children list still answers).
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
                for id in 1000..1300u64 {
                    nodes.insert(id, (format!("filler_{id}"), "RECTANGLE".to_string(), (600.0, 500.0, 10.0, 10.0)));
                    parents.insert(id, 77);
                }
            }
            40 => {
                // Wide page as mode 39, but the failure is names-shaped: a page
                // read asking for `name` fails (see FAKE_PAGE_NAMES_FAIL) while
                // id-only and type-only page reads still answer.
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
                for id in 1000..1300u64 {
                    nodes.insert(id, (format!("filler_{id}"), "RECTANGLE".to_string(), (600.0, 500.0, 10.0, 10.0)));
                    parents.insert(id, 77);
                }
            }
            41 => {
                // Sequel of mode 33: page 77 is gone and its id was reused by a
                // component main (same id 77, COMPONENT now, still holding frame
                // 10 -> steps 11). `page.list` omits 77 (see FAKE_PAGE_GONE).
                nodes.insert(77, ("comp_main".to_string(), "COMPONENT".to_string(), (0.0, 0.0, 100.0, 100.0)));
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
            }
            42 => {
                // Capture half of the tokenless-layer fixture: a guid-capable engine
                // over steps/heart whose heart (12) is a legacy layer reporting no
                // token (see FAKE_GUID_OMIT); steps (11) carries token a….
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
                guids.insert(10, "ffffffffffffffffffffffffffffffff".to_string());
                guids.insert(11, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string());
                guid_omit.push(12);
            }
            43 => {
                // Its sequel (mode 30's tree): the same slot now holds a heart with
                // a fresh token c… — identity was never established at the Check.
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
                guids.insert(10, "ffffffffffffffffffffffffffffffff".to_string());
                guids.insert(11, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string());
                guids.insert(12, "cccccccccccccccccccccccccccccccc".to_string());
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
            13 => {
                // Unchanged heart-before-steps frame (children override below): the
                // capture half of the preceding-sibling-deletion fixture.
                nodes.insert(12, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(12, 10);
            }
            14 => {
                // Its sequel: heart (12) deleted, steps (11) now first under frame 10.
            }
            15 => {
                // `steps` (11) stays under its inner frame (30), but that frame was
                // moved out of checked root 10 to the page, and two replacement
                // leaves keep the root's descendant total at 11 — only checked-root
                // membership can tell. The nine extras (20..=28) hold the root's
                // first eight layers unchanged.
                nodes.insert(30, ("frame_inner".to_string(), "FRAME".to_string(), (2.0, 2.0, 50.0, 50.0)));
                parents.insert(11, 30);
                parents.insert(30, 77);
                for i in 0..9u64 {
                    let id = 20 + i;
                    nodes.insert(
                        id,
                        (format!("extra_{}", (b'a' + i as u8) as char), "RECTANGLE".to_string(), (30.0 + 15.0 * i as f64, 5.0, 10.0, 10.0)),
                    );
                    parents.insert(id, 10);
                }
                for id in [31u64, 32] {
                    nodes.insert(id, ("extra_z".to_string(), "RECTANGLE".to_string(), (200.0, 5.0, 10.0, 10.0)));
                    parents.insert(id, 10);
                }
            }
            16 => {
                // 10,001 page-level `steps` copies (100..=10100) followed by the
                // checked top-level `steps` (20000): past every page fetch cap.
                for id in 100..=10100u64 {
                    nodes.insert(id, ("steps".to_string(), "RECTANGLE".to_string(), (500.0, 500.0, 10.0, 10.0)));
                    parents.insert(id, 77);
                }
                nodes.insert(20000, ("steps".to_string(), "RECTANGLE".to_string(), (5.0, 5.0, 10.0, 10.0)));
                parents.insert(20000, 77);
            }
            17 | 18 => {
                // A 10,000-leaf subtree (80) pushes frame 90000 past the capture
                // sweep; inside it, `steps` (11001) leads, 10,001 `heart` fillers
                // follow, and the checked `heart` (11002) sits last — a targeted
                // heart descent caps out below it. Mode 18 (the sequel) moves that
                // heart to the front of the frame (children override below).
                for id in 100..=10099u64 {
                    nodes.insert(id, (format!("filler_{id}"), "RECTANGLE".to_string(), (500.0, 500.0, 10.0, 10.0)));
                    parents.insert(id, 80);
                }
                nodes.insert(80, ("bg_big".to_string(), "FRAME".to_string(), (0.0, 0.0, 90.0, 90.0)));
                parents.insert(80, 77);
                nodes.insert(90000, ("frame_main".to_string(), "FRAME".to_string(), (0.0, 0.0, 100.0, 100.0)));
                parents.insert(90000, 77);
                nodes.insert(11001, ("steps".to_string(), "RECTANGLE".to_string(), (5.0, 5.0, 10.0, 10.0)));
                parents.insert(11001, 90000);
                for id in 20000..=30000u64 {
                    nodes.insert(id, ("heart".to_string(), "RECTANGLE".to_string(), (600.0, 500.0, 10.0, 10.0)));
                    parents.insert(id, 90000);
                }
                nodes.insert(11002, ("heart".to_string(), "RECTANGLE".to_string(), (20.0, 5.0, 10.0, 10.0)));
                parents.insert(11002, 90000);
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
        if mode == 9 || mode == 13 {
            children.insert(10, vec![12, 11]);
        }
        if mode == 17 {
            let mut kids = vec![11001];
            kids.extend(20000..=30000);
            kids.push(11002);
            children.insert(90000, kids);
        }
        if mode == 18 {
            let mut kids = vec![11002, 11001];
            kids.extend(20000..=30000);
            children.insert(90000, kids);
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
        // The capable fake is opt-in per fixture: only a seed that installs tokens
        // models a guid-capable engine; every other seed models a pre-guid engine
        // (the field is rejected and reads retry guid-less), which is the world the
        // tokenless manual scopes in these tests were written against.
        let guid_capable = !guids.is_empty();
        match FAKE_GUIDS.lock() {
            Ok(mut guard) => *guard = guids,
            Err(poisoned) => *poisoned.into_inner() = guids,
        }
        match FAKE_GUID_OMIT.lock() {
            Ok(mut guard) => *guard = guid_omit,
            Err(poisoned) => *poisoned.into_inner() = guid_omit,
        }
        recorded_roots();
        recorded_queries();
        recorded_renames();
        match CURRENT_PAGE.lock() {
            Ok(mut guard) => *guard = 77,
            Err(poisoned) => *poisoned.into_inner() = 77,
        }
        set_fake_kids_shape(0);
        set_doc_list_fails(false);
        set_doc_name("watch.figcraft");
        set_guid_legacy(!guid_capable);
        reset_guid_requests();
        reset_page_reads();
        reset_kids10_reads();
        set_type_fail_10(mode == 38);
        set_page_type_fail(mode == 39);
        set_page_gone(mode == 41);
        set_page_names_fail(mode == 40);
        // Test isolation lives here, centrally: every seed forgets the learned
        // guid capability, so a leaked flag (e.g. after a panicking test) can never
        // poison the next test's first read. Production never clears it.
        super::clear_guid_unsupported_cache();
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
                // Rootless finds look on the showing page, like the engine.
                let root = match root {
                    Some(root) => root,
                    None => match CURRENT_PAGE.lock() {
                        Ok(guard) => *guard,
                        Err(poisoned) => *poisoned.into_inner(),
                    },
                };
                if !nodes.contains_key(&root) {
                    return Err("no such node".into());
                }
                let mut found: Vec<u64> = Vec::new();
                let mut stack: Vec<u64> = children.get(&root).cloned().unwrap_or_default().into_iter().rev().collect();
                let mut visited: std::collections::HashSet<u64> = std::collections::HashSet::new();
                let needle = name.as_deref().map(|n| n.to_lowercase());
                while let Some(id) = stack.pop() {
                    if !visited.insert(id) {
                        continue;
                    }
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
                let fields: Vec<String> = params
                    .get("fields")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(|s| s.to_string()).collect())
                    .unwrap_or_default();
                let kids_only = fields.len() == 1 && fields[0] == "children";
                if fields.iter().any(|f| f == "guid") {
                    match FAKE_GUID_REQUESTS.lock() {
                        Ok(mut guard) => *guard += 1,
                        Err(poisoned) => *poisoned.into_inner() += 1,
                    }
                }
                if id == 77 {
                    match FAKE_PAGE_READS.lock() {
                        Ok(mut guard) => *guard += 1,
                        Err(poisoned) => *poisoned.into_inner() += 1,
                    }
                }
                if kids_only && id == 10 {
                    match FAKE_KIDS10_READS.lock() {
                        Ok(mut guard) => *guard += 1,
                        Err(poisoned) => *poisoned.into_inner() += 1,
                    }
                }
                // Field validation like the real engine (before the lookup): the
                // valid-keys list carries `guid` only in guid-capable mode, so a
                // rejection of any other field mentions guid there — exactly the
                // shape the plugin's anchored rejection check must not trip on.
                let guid_legacy = match FAKE_GUID_LEGACY.lock() {
                    Ok(guard) => *guard,
                    Err(poisoned) => *poisoned.into_inner(),
                };
                let valid_keys =
                    if guid_legacy { "id, name, type, children, absoluteBounds" } else { "id, name, type, children, absoluteBounds, guid" };
                if let Some(unknown) = fields.iter().find(|f| !valid_keys.split(", ").any(|k| k == f.as_str())) {
                    return Err(format!("unknown field `{unknown}`; valid keys: {valid_keys}"));
                }
                let type_fail_10 = match FAKE_TYPE_FAIL_10.lock() {
                    Ok(guard) => *guard,
                    Err(poisoned) => *poisoned.into_inner(),
                };
                if type_fail_10 && id == 10 && fields.iter().any(|f| f == "absoluteBounds") {
                    return Err("type reply too large".into());
                }
                let page_type_fail = match FAKE_PAGE_TYPE_FAIL.lock() {
                    Ok(guard) => *guard,
                    Err(poisoned) => *poisoned.into_inner(),
                };
                if page_type_fail && id == 77 && fields.iter().any(|f| f == "absoluteBounds") {
                    return Err("page reply too large".into());
                }
                let page_names_fail = match FAKE_PAGE_NAMES_FAIL.lock() {
                    Ok(guard) => *guard,
                    Err(poisoned) => *poisoned.into_inner(),
                };
                if page_names_fail && id == 77 && fields.iter().any(|f| f == "name") {
                    return Err("page names reply too large".into());
                }
                let found = match FAKE_NODES.lock() {
                    Ok(guard) => guard.get(&id).cloned(),
                    Err(poisoned) => poisoned.into_inner().get(&id).cloned(),
                };
                let Some((name, ty, (x, y, w, h))) = found else {
                    // Like the engine: a missing layer answers null, it does not fail.
                    return Ok(figcraft_plugin_sdk::Value::Null);
                };
                let kids: Vec<u64> = match FAKE_CHILDREN.lock() {
                    Ok(guard) => guard.get(&id).cloned().unwrap_or_default(),
                    Err(poisoned) => poisoned.into_inner().get(&id).cloned().unwrap_or_default(),
                };
                // Field-sensitive like the engine: a children-only read carries no
                // names (each child a bare id, plus `childCount` when it has its own
                // children); other reads carry name/type/bounds, and a leaf omits
                // `children` entirely.
                if kids_only && id == 10 {
                    let shape = match FAKE_KIDS_SHAPE.lock() {
                        Ok(guard) => *guard,
                        Err(poisoned) => *poisoned.into_inner(),
                    };
                    match shape {
                        1 => return Err("reply too large".into()),
                        2 => return Ok(figcraft_plugin_sdk::Value::Null),
                        3 => return Ok(figcraft_plugin_sdk::json!({"id": id, "childCount": 3})),
                        4 => return Ok(figcraft_plugin_sdk::json!({"id": id, "children": [{"name": "x"}]})),
                        5 => return Ok(figcraft_plugin_sdk::json!({"id": id})),
                        _ => {}
                    }
                }
                let child_json = |kid: u64| {
                    let grandkids = match FAKE_CHILDREN.lock() {
                        Ok(guard) => guard.get(&kid).map_or(0, Vec::len),
                        Err(poisoned) => poisoned.into_inner().get(&kid).map_or(0, Vec::len),
                    };
                    if kids_only && grandkids > 0 {
                        figcraft_plugin_sdk::json!({"id": kid, "childCount": grandkids})
                    } else {
                        figcraft_plugin_sdk::json!({"id": kid})
                    }
                };
                let mut reply = figcraft_plugin_sdk::json!({"id": id});
                if !kids_only {
                    reply["name"] = figcraft_plugin_sdk::json!(name);
                    reply["type"] = figcraft_plugin_sdk::json!(ty);
                    reply["absoluteBounds"] = figcraft_plugin_sdk::json!({"x": x, "y": y, "width": w, "height": h});
                    if fields.iter().any(|f| f == "guid") {
                        // A mapped token wins; otherwise the capable fake synthesizes a
                        // stable per-id token (like a current-engine document), unless the
                        // layer is seeded tokenless (FAKE_GUID_OMIT, an older file's layer).
                        let mapped = match FAKE_GUIDS.lock() {
                            Ok(guard) => guard.get(&id).cloned(),
                            Err(poisoned) => poisoned.into_inner().get(&id).cloned(),
                        };
                        let omitted = match FAKE_GUID_OMIT.lock() {
                            Ok(guard) => guard.contains(&id),
                            Err(poisoned) => poisoned.into_inner().contains(&id),
                        };
                        let guid = mapped.or_else(|| (!omitted && id != 0).then(|| format!("{id:032x}")));
                        if let Some(guid) = guid {
                            reply["guid"] = figcraft_plugin_sdk::json!(guid);
                        }
                    }
                }
                if !kids.is_empty() {
                    reply["children"] = figcraft_plugin_sdk::json!(kids.iter().map(|k| child_json(*k)).collect::<Vec<_>>());
                }
                Ok(reply)
            }
            "doc.list" => {
                let fails = match FAKE_DOC_FAILS.lock() {
                    Ok(guard) => *guard,
                    Err(poisoned) => *poisoned.into_inner(),
                };
                if fails {
                    Err("doc.list unavailable".into())
                } else {
                    let name = match FAKE_DOC_NAME.lock() {
                        Ok(guard) => guard.clone(),
                        Err(poisoned) => poisoned.into_inner().clone(),
                    };
                    Ok(figcraft_plugin_sdk::json!([{"index": 0, "id": 7, "name": name, "dirty": false, "active": true}]))
                }
            }
            "page.list" => {
                let current = match CURRENT_PAGE.lock() {
                    Ok(guard) => *guard,
                    Err(poisoned) => *poisoned.into_inner(),
                };
                let gone = match FAKE_PAGE_GONE.lock() {
                    Ok(guard) => *guard,
                    Err(poisoned) => *poisoned.into_inner(),
                };
                if gone {
                    Ok(figcraft_plugin_sdk::json!([
                        {"id": 78, "name": "Watch B", "current": current == 78, "children": 1, "divider": false},
                    ]))
                } else {
                    Ok(figcraft_plugin_sdk::json!([
                        {"id": 77, "name": "Watch A", "current": current == 77, "children": 1, "divider": false},
                        {"id": 78, "name": "Watch B", "current": current == 78, "children": 1, "divider": false},
                    ]))
                }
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
                    None,
                    false,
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
                    None,
                    false,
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
                    None,
                    false,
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
                    None,
                    false,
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
                    None,
                    false,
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
                    None,
                    false,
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
        let views = vec![(2, "heart".into(), 2, Some("RECTANGLE".into()), Some((20.0, 5.0, 10.0, 10.0)), None, None, None, None, None, false)];
        let moved = vec![(2, "heart".into(), Some("RECTANGLE".into()), Some((200.0, 200.0, 10.0, 10.0)), true, None)];
        let (kept, missing, changed, _tokenless) = partition_current(&views, &moved, false);
        assert!(kept.is_empty() && missing == 0 && changed == 1, "geometry moved: changed, never renamed");
        let same = vec![(2, "heart".into(), Some("RECTANGLE".into()), Some((20.0, 5.0, 10.0, 10.0)), true, None)];
        let (kept, _, _, _) = partition_current(&views, &same, false);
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
                    None,
                    false,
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
                    None,
                    false,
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
                    None,
                    false,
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
                    None,
                    false,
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
                    None,
                    false,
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
                    None,
                    false,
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
                None,
                false,
            )],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: false,
            fingerprint: fingerprint(vec![root_print(20000, Some("steps".into()), None, Vec::new())]),
        };
        let mut cache = NameCache::new(fake_engine);
        let (scan, missing, changed, _tokenless, unreadable, unknown) = scan_ids(&scope, &std::collections::HashMap::new(), &mut cache);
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
                None,
                false,
            )],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: false,
            fingerprint: fingerprint(vec![root_print(90001, Some("steps".into()), None, Vec::new())]),
        };
        let mut cache = NameCache::new(fake_engine);
        let (scan, missing, changed, _tokenless, unreadable, unknown) = scan_ids(&scope, &std::collections::HashMap::new(), &mut cache);
        assert_eq!(scan.views.iter().map(|v| v.0).collect::<Vec<_>>(), [90001], "verified transitively through its parent");
        assert_eq!((missing, changed, unreadable, unknown), (0, 0, 0, 0));
    }

    #[test]
    fn transitive_parent_sets_live_for_the_page_group() {
        // Mode 20: five checked `steps` under five parents on a page capped by
        // 10,001 other `steps` — every candidate verifies transitively through its
        // named parent. The first two parents share the name `frame_same`: the
        // transitive set keeps the page group's lifetime (bounded by the FIFO id
        // cap), so the second candidate reuses it — fetched exactly once.
        let _guard = scope_lock();
        fake_seed(20);
        let views: Vec<View> = (0..5u64)
            .map(|i| {
                let parent = 90000 + i;
                let parent_name = if i < 2 { "frame_same".to_string() } else { format!("frame_parent_{i}") };
                (
                    91000 + i,
                    "steps".into(),
                    91000 + i,
                    Some("RECTANGLE".into()),
                    Some((5.0 + i as f64, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(parent),
                    Some((0, None, None, 1)),
                    Some(parent_name),
                    None,
                    false,
                )
            })
            .collect();
        let scope = Scope {
            views,
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: false,
            fingerprint: fingerprint((91000..91005).map(|id| root_print(id, Some("steps".into()), None, Vec::new())).collect()),
        };
        let mut cache = NameCache::new(fake_engine);
        let (scan, missing, changed, _tokenless, unreadable, unknown) = scan_ids(&scope, &std::collections::HashMap::new(), &mut cache);
        assert_eq!(scan.views.iter().map(|v| v.0).collect::<Vec<_>>(), [91000, 91001, 91002, 91003, 91004], "every candidate verifies transitively");
        assert_eq!((missing, changed, unreadable, unknown), (0, 0, 0, 0));
        let frame_same_fetches = recorded_queries().into_iter().filter(|q| *q == (Some(77), Some("frame_same".to_string()))).count();
        assert_eq!(frame_same_fetches, 1, "the shared parent-name set was fetched once and reused within the page group");
    }

    #[test]
    fn a_parent_name_colliding_with_the_candidate_name_fetches_once() {
        // Mode 21: parent frame 50 and both candidates are named `steps`, so the
        // transitive parent query and the candidates' own page query are the same
        // cache key (page, "steps"). The page query caps out below both candidates
        // but contains the parent; both verify transitively through it. The shared
        // key must be fetched once for the group — dropping it after the first
        // candidate's transitive check would re-pay the capped page scan for the
        // second.
        let _guard = scope_lock();
        fake_seed(21);
        let scope = Scope {
            views: vec![
                (
                    91000,
                    "steps".into(),
                    91000,
                    Some("RECTANGLE".into()),
                    Some((5.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(50),
                    Some((10001, Some(10200), Some(91001), 10003)),
                    Some("steps".into()),
                    None,
                    false,
                ),
                (
                    91001,
                    "steps".into(),
                    91001,
                    Some("RECTANGLE".into()),
                    Some((15.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(50),
                    Some((10002, Some(91000), None, 10003)),
                    Some("steps".into()),
                    None,
                    false,
                ),
            ],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: false,
            fingerprint: fingerprint([91000, 91001].into_iter().map(|id| root_print(id, Some("steps".into()), None, Vec::new())).collect()),
        };
        let mut cache = NameCache::new(fake_engine);
        let (scan, missing, changed, _tokenless, unreadable, unknown) = scan_ids(&scope, &std::collections::HashMap::new(), &mut cache);
        assert_eq!(
            scan.views.iter().map(|v| v.0).collect::<Vec<_>>(),
            [91000, 91001],
            "both candidates verify transitively through the shared parent"
        );
        assert_eq!((missing, changed, unreadable, unknown), (0, 0, 0, 0));
        let steps_fetches = recorded_queries().into_iter().filter(|q| *q == (Some(77), Some("steps".to_string()))).count();
        assert_eq!(steps_fetches, 1, "the colliding parent/candidate key was fetched once for the group");
    }

    #[test]
    fn targeted_cache_caps_total_retained_ids() {
        // Mode 12's page holds 10,001 `steps` copies; each substring variant below
        // matches them all and returns a full 10,000-id set. Five distinct query
        // texts would retain 50,000 ids unbounded — the FIFO cap (two full
        // replies) evicts the oldest as each new set lands.
        let _guard = scope_lock();
        fake_seed(12);
        let mut targeted = TargetedCache::new();
        for query in ["steps", "step", "tep", "eps", "ps"] {
            assert_eq!(targeted_state(fake_engine, &mut targeted, 77, query, 100), MemberState::Member, "query {query}");
            assert!(targeted.total_ids <= TARGETED_CACHE_MAX_IDS, "after {query}: {} retained ids", targeted.total_ids);
        }
        assert_eq!(targeted.total_ids, TARGETED_CACHE_MAX_IDS, "the two newest full sets are exactly at the cap");
        assert_eq!(targeted.entries.len(), 2, "only the two newest sets survive");
        assert!(targeted.entries.contains_key(&(77, "ps".to_string())), "the newest set is never the evicted one");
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
                    None,
                    false,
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
                    None,
                    false,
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
        let resolved = resolve_parent_descent_with(fake_engine, &mut DescentState::new(), 77, 20000, "steps");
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
        // `steps` (11) still sits under its recorded parent — inner frame 30 — so
        // the exact-parent check passes; but frame 30 itself was moved out of
        // checked root 10 to the page (mode 15), keeping the root's descendant
        // total and first eight layers unchanged. Only the checked-root membership
        // gate (promoted through the recorded parent chain 11 -> 30 -> 10) can
        // catch it; removing that gate would rename `steps`.
        fake_seed(15);
        let expected = fingerprint(vec![root_print(
            10,
            Some("frame_main".into()),
            Some(11),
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
                    30,
                    "frame_inner".into(),
                    10,
                    Some("FRAME".into()),
                    Some((2.0, 2.0, 50.0, 50.0)),
                    Some(77),
                    Some(10),
                    Some((9, Some(28), None, 10)),
                    Some("frame_main".into()),
                    None,
                    false,
                ),
                (
                    11,
                    "steps".into(),
                    10,
                    Some("RECTANGLE".into()),
                    Some((5.0, 5.0, 10.0, 10.0)),
                    Some(77),
                    Some(30),
                    Some((0, None, None, 1)),
                    Some("frame_inner".into()),
                    None,
                    false,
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
                    None,
                    false,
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
        assert!(matching.contains(&10), "the fingerprint matches: only checked-root membership can catch the move");
        let (scan, missing, changed, _tokenless, unreadable, unknown) = scan_ids(&scope, &memberships, &mut cache);
        let kept: Vec<u64> = scan.views.iter().map(|v| v.0).collect();
        assert_eq!(kept, [30, 20], "steps is excluded by checked-root membership; its report-only neighbours stay");
        assert!(!scan.findings.iter().any(|f| f.id == 11 && f.suggested.is_some()), "the moved-out layer never reaches the rename list");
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
        // Through the real capture path: `heart` (12) precedes `steps` (11) in
        // frame 10 (mode 13). The Check must itself record steps' preceding
        // sibling — asserted on the captured view, so a capture that stopped
        // recording it fails here — then heart is deleted (mode 14) and Fix runs.
        // The old absolute-index gate would skip `steps` (index 1 -> 0); the
        // surviving-neighbour order gate lets it rename.
        let _guard = scope_lock();
        fake_seed(13);
        let Ok(scanned) = super::scan_with(fake_engine, &[10], true, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let steps = scanned.views.iter().find(|v| v.0 == 11).expect("steps was checked");
        assert_eq!(steps.6, Some(10), "the scan recorded steps' parent");
        assert_eq!(steps.7, Some((1, Some(12), None, 2)), "the scan recorded steps' preceding sibling heart");
        fake_seed(14);
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(1), "steps still renames after its preceding sibling was deleted");
        assert_eq!(result["missing"].as_u64(), Some(1), "the deleted heart counts missing");
        assert_eq!(recorded_renames(), [11]);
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
                    None,
                    false,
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
                    None,
                    false,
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
    fn a_same_slot_impostor_with_a_different_guid_is_changed() {
        // Through the real capture path: mode 29 records heart's token b…; mode 30
        // recreates heart in the same parent, slot, order, name, type and geometry
        // with token c…. Only the guid gate can tell — heart counts changed and
        // never reaches rename, steps (same token) still renames.
        let _guard = scope_lock();
        fake_seed(29);
        let Ok(scanned) = super::scan_with(fake_engine, &[10], true, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let heart = scanned.views.iter().find(|v| v.0 == 12).expect("heart was checked");
        assert_eq!(heart.9.as_deref(), Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"), "the capture recorded heart's token");
        let steps = scanned.views.iter().find(|v| v.0 == 11).expect("steps was checked");
        assert_eq!(steps.9.as_deref(), Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), "and steps'");
        fake_seed(30);
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(1), "only the same-token steps renames");
        assert_eq!(result["changed"].as_u64(), Some(1), "the impostor counts changed, in the existing counter");
        assert_eq!(recorded_renames(), [11]);
    }

    #[test]
    fn a_legacy_engine_without_guid_keeps_the_old_same_slot_boundary() {
        // Same capture and sequel, but the fake engine rejects `guid` as an unknown
        // field at both Check and Fix: reads retry guid-less, no token is recorded,
        // the gate stays off, and the same-slot impostor renames — the documented
        // pre-#3604 boundary on engines/layers without a token.
        let _guard = scope_lock();
        fake_seed(29);
        set_guid_legacy(true);
        let Ok(scanned) = super::scan_with(fake_engine, &[10], true, false, true) else {
            panic!("the legacy capture scan should answer via the guid-less retry, not fail");
        };
        assert!(scanned.views.iter().all(|v| v.9.is_none()), "no token was recorded through the retry");
        fake_seed(30);
        set_guid_legacy(true);
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(2), "without tokens the impostor is indistinguishable and renames");
        assert_eq!(recorded_renames(), [11, 12]);
    }

    #[test]
    fn a_tokenless_layer_on_a_capable_engine_is_not_renamed() {
        // Mode 42 captures on a guid-capable engine where heart (12) is a legacy
        // layer reporting no token: its identity was never established, so at Fix
        // it counts tokenless (not changed — nothing about it changed) and never
        // renames — even though mode 43's same-slot occupant is indistinguishable
        // by name, type, geometry and order. Steps (11, token a… on both sides)
        // still renames.
        let _guard = scope_lock();
        fake_seed(42);
        let Ok(scanned) = super::scan_with(fake_engine, &[10], true, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let heart = scanned.views.iter().find(|v| v.0 == 12).expect("heart was checked");
        assert!(heart.9.is_none(), "the capable engine reported no token for the legacy heart");
        assert!(!super::guid_unsupported(), "the engine itself is guid-capable");
        fake_seed(43);
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(1), "only the token-established steps renames");
        assert_eq!(result["changed"].as_u64(), Some(0), "nothing changed — the heart is untouched since the Check");
        assert_eq!(result["noToken"].as_u64(), Some(1), "the tokenless heart counts as tokenless, so Fix can say why it skipped it");
        assert_eq!(recorded_renames(), [11]);
    }

    #[test]
    fn a_refresh_from_another_path_invalidates_the_remembered_check() {
        // Capture on the guid-capable tree (mode 29), then reseeding to mode 0
        // changes a checked root's contents (the sentinel's name) while the
        // document keeps its id but answers to another path's name: a refresh
        // replaced the tab's snapshot, so Fix must invalidate the remembered
        // Check instead of renaming under it.
        let _guard = scope_lock();
        fake_seed(29);
        let Ok(scanned) = super::scan_with(fake_engine, &[10], true, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        assert_eq!(scanned.document_name.as_deref(), Some("watch.figcraft"));
        fake_seed(0);
        set_doc_name("refreshed.figcraft");
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(0), "a refreshed file renames nothing");
        assert_eq!(result["refreshed"].as_bool(), Some(true), "the refresh is reported as such, not as changed layers");
        assert_eq!(result["needsCheck"].as_bool(), Some(true), "Fix asks for a fresh Check");
        assert!(recorded_renames().is_empty(), "no rename call was made");
        assert!(remembered_scope().is_none(), "the remembered scope was invalidated, not left armed");
    }

    #[test]
    fn the_panel_note_shows_the_refresh_reason_over_the_generic_prompt() {
        // The refresh result carries both `refreshed` and `needsCheck`: the
        // panel must explain the invalidation, not just ask for a Check.
        let refreshed = figcraft_plugin_sdk::json!({"needsCheck": true, "refreshed": true});
        let note = super::fix_panel_note(&refreshed);
        assert!(note.contains("refreshed from another path"), "the refresh reason is shown: {note}");
        let plain = figcraft_plugin_sdk::json!({"needsCheck": true});
        assert!(super::fix_panel_note(&plain).contains("run Check first"), "the generic prompt still shows without a refresh");
    }

    #[test]
    fn a_save_as_rename_without_root_changes_keeps_the_remembered_check() {
        // The other half of the refresh signal: the document name changes
        // (Save As of an untitled tab) but the checked roots are untouched
        // (mode 30's tree and root prints match mode 29's), so the remembered
        // Check stays armed and Fix runs under the token gates as usual —
        // steps (token a… both sides) renames, the impostor heart counts changed.
        let _guard = scope_lock();
        fake_seed(29);
        let Ok(scanned) = super::scan_with(fake_engine, &[10], true, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        fake_seed(30);
        set_doc_name("renamed.figcraft");
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["refreshed"].as_bool(), None, "a mere rename is not a refresh");
        assert_eq!(result["renamed"].as_u64(), Some(1), "steps still renames under the remembered Check");
        assert_eq!(result["changed"].as_u64(), Some(1), "the impostor heart counts changed");
        assert_eq!(recorded_renames(), [11]);
    }

    #[test]
    fn another_fields_rejection_does_not_set_the_guid_flag() {
        // Capable engine, rejected for a *different* field: the error's valid-keys
        // list still mentions `guid`, so an unanchored substring check would trip
        // and falsely remember the engine as guid-less. The anchored predicate
        // must not — the error propagates and the flag stays clear.
        let _guard = scope_lock();
        fake_seed(29);
        assert!(super::guid_rejected("unknown field `guid`; valid keys: id, name"));
        assert!(!super::guid_rejected("unknown field `bogus`; valid keys: id, name, guid"));
        let Err(error) = super::node_get(fake_engine, 11, &["name", "bogus", "guid"]) else {
            panic!("the bogus field should be rejected");
        };
        assert!(error.contains("unknown field `bogus`"), "{error}");
        assert!(error.contains("guid"), "the capable valid-keys list mentions guid: {error}");
        assert!(!super::guid_unsupported(), "another field's rejection never sets the guid flag");
        let Ok(heart) = super::node_get(fake_engine, 12, &["name", "guid"]) else {
            panic!("a following guid read should still answer");
        };
        assert_eq!(heart["guid"].as_str(), Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"));
        assert!(!super::guid_unsupported());
    }

    #[test]
    fn guid_support_is_remembered_after_the_first_rejection() {
        // Legacy fake engine: the first guid read is rejected and retried guid-less;
        // the capability is then remembered for the instance, so of the next reads
        // none asks for `guid` again — at most one wasted pair per instance, not
        // two imports per layer.
        let _guard = scope_lock();
        fake_seed(29);
        set_guid_legacy(true);
        for id in [10u64, 11, 12, 77, 10, 11, 12, 77] {
            let Ok(node) = super::node_get(fake_engine, id, &["name", "guid"]) else {
                panic!("id {id}: the guid-less retry should answer");
            };
            assert!(node["guid"].is_null(), "id {id}: no token on a legacy engine");
        }
        assert_eq!(guid_request_count(), 1, "only the first read asked for guid (and was rejected once)");
        assert!(super::guid_unsupported(), "the rejection is remembered");
    }

    #[test]
    fn a_successful_guid_read_never_sets_the_unsupported_flag() {
        // Guid-capable fake engine: every read asks for the field, tokens come back,
        // and the unsupported flag is never set.
        let _guard = scope_lock();
        fake_seed(29);
        for id in [10u64, 11, 12, 77, 10, 11, 12, 77] {
            let Ok(_) = super::node_get(fake_engine, id, &["name", "guid"]) else {
                panic!("id {id}: a guid-capable read should answer");
            };
        }
        assert_eq!(guid_request_count(), 8, "every read asked for guid");
        assert!(!super::guid_unsupported(), "no rejection, no flag");
        let Ok(heart) = super::node_get(fake_engine, 12, &["name", "guid"]) else {
            panic!("the guid read should answer");
        };
        assert_eq!(heart["guid"].as_str(), Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"));
    }

    #[test]
    fn the_guid_gate_fails_closed_when_the_token_disappears() {
        // Recorded token, current read reports none (dropped field / legacy layer
        // took the id): identity cannot be verified -> changed, never kept. A view
        // recorded without a token on a guid-capable engine likewise fails closed
        // (identity never established) but counts separately as tokenless — nothing
        // about it changed since the Check; only where the engine has no guid
        // field at all (`token_required` false) does the gate stay off.
        let views = vec![(
            2,
            "heart".into(),
            2,
            Some("RECTANGLE".into()),
            Some((20.0, 5.0, 10.0, 10.0)),
            None,
            None,
            None,
            None,
            Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into()),
            false,
        )];
        let gone = vec![(2, "heart".into(), Some("RECTANGLE".into()), Some((20.0, 5.0, 10.0, 10.0)), true, None)];
        let (kept, missing, changed, _tokenless) = partition_current(&views, &gone, true);
        assert!(kept.is_empty() && missing == 0 && changed == 1, "a vanished token fails closed as changed");
        let different =
            vec![(2, "heart".into(), Some("RECTANGLE".into()), Some((20.0, 5.0, 10.0, 10.0)), true, Some("cccccccccccccccccccccccccccccccc".into()))];
        let (kept, _, changed, _tokenless) = partition_current(&views, &different, true);
        assert!(kept.is_empty() && changed == 1, "a different token is changed");
        let legacy_views = vec![(2, "heart".into(), 2, Some("RECTANGLE".into()), Some((20.0, 5.0, 10.0, 10.0)), None, None, None, None, None, false)];
        let (kept, _, changed, tokenless) = partition_current(&legacy_views, &different, true);
        assert!(
            kept.is_empty() && changed == 0 && tokenless == 1,
            "no recorded token on a capable engine: fail closed as tokenless (not changed), today's token cannot establish identity"
        );
        let (kept, _, changed, _tokenless) = partition_current(&legacy_views, &different, false);
        assert_eq!(kept.len(), 1, "on an engine without the guid field the gate is off and today's token is ignored");
        assert_eq!(changed, 0);
        assert_eq!(guid_token(&figcraft_plugin_sdk::json!({"guid": "00000000000000000000000000000000"})), None, "the zero sentinel is no token");
        assert_eq!(guid_token(&figcraft_plugin_sdk::json!({})), None, "an absent key is no token");
        assert_eq!(
            guid_token(&figcraft_plugin_sdk::json!({"guid": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"})).as_deref(),
            Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        );
    }

    #[test]
    fn a_layer_inside_a_component_main_is_not_renamed() {
        // Mode 31: `steps` (61) directly selected inside component main 60 (an
        // instance 70 of it sits on the same page), beside ordinary `steps` (11).
        // Capture marks 61 as inside the main; Fix must not call object.rename on
        // it (sync would propagate to every instance, checked or not) and must
        // report the skip, while the ordinary layer renames exactly as before.
        let _guard = scope_lock();
        fake_seed(31);
        let Ok(scanned) = super::scan_with(fake_engine, &[61, 11], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let inside = scanned.views.iter().find(|v| v.0 == 61).expect("the main's steps was checked");
        assert!(inside.10, "capture marked the in-main layer as component-owned");
        let ordinary = scanned.views.iter().find(|v| v.0 == 11).expect("the ordinary steps was checked");
        assert!(!ordinary.10, "the ordinary layer is not component-owned");
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(1), "only the ordinary layer renames");
        assert_eq!(result["componentMainSkipped"].as_u64(), Some(1), "the in-main rename is reported as skipped");
        assert_eq!(recorded_renames(), [11], "object.rename never reached the in-main layer");
    }

    #[test]
    fn a_top_level_main_itself_is_not_renamed_at_fix() {
        // Mode 32: the checked layer IS a component main named `steps`. No strict
        // ancestor marks it at capture; the Fix-time fresh type read must catch it
        // before object.rename can propagate the name through instance rebuilds.
        let _guard = scope_lock();
        fake_seed(32);
        let Ok(scanned) = super::scan_with(fake_engine, &[60], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let main = scanned.views.iter().find(|v| v.0 == 60).expect("the main was checked");
        assert!(!main.10, "capture cannot mark the main itself (no strict ancestor)");
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(0));
        assert_eq!(result["componentMainSkipped"].as_u64(), Some(1), "the fresh own-type check skips the main itself");
        assert!(recorded_renames().is_empty(), "object.rename never reached the main");
    }

    #[test]
    fn a_frame_converted_after_the_check_blocks_its_child_at_fix() {
        // Mode 33 captured frame 10 as an ordinary FRAME (child flag clear); mode
        // 34 converts that same id into a COMPONENT afterwards. Files, bounds and
        // sibling order still pass every recorded gate — only the fresh Fix-time
        // ancestor type read can (and must) block the child's rename.
        let _guard = scope_lock();
        fake_seed(33);
        let Ok(scanned) = super::scan_with(fake_engine, &[10, 11], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let steps = scanned.views.iter().find(|v| v.0 == 11).expect("steps was checked");
        assert!(!steps.10, "at capture the frame was ordinary, so no component mark");
        fake_seed(34);
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(0), "the converted frame blocks its child's rename");
        assert_eq!(result["componentMainSkipped"].as_u64(), Some(1));
        assert!(recorded_renames().is_empty());
    }

    #[test]
    fn an_instance_internal_layer_still_renames() {
        // Mode 31 again, selecting the instance copy (71, inside INSTANCE 70)
        // instead of the main's layer: an instance ancestor is not a main, the
        // rename is a local override, and it proceeds — alongside the ordinary
        // control layer.
        let _guard = scope_lock();
        fake_seed(31);
        let Ok(scanned) = super::scan_with(fake_engine, &[71, 11], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let copy = scanned.views.iter().find(|v| v.0 == 71).expect("the instance copy was checked");
        assert!(!copy.10, "an INSTANCE ancestor does not mark ownership");
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(2), "instance-internal and ordinary layers both rename");
        assert_eq!(result["componentMainSkipped"].as_u64(), Some(0));
        assert_eq!(recorded_renames(), [71, 11]);
    }

    #[test]
    fn a_frame_reparented_under_a_main_blocks_its_child_at_fix() {
        // Mode 33 captured frame 10 + steps on the page; mode 36 moves the same
        // frame (same ids, children, geometry) under component main 60. Every
        // recorded link below the frame still holds live, but its page link is
        // broken — the fresh live descent finds the main on the current chain.
        let _guard = scope_lock();
        fake_seed(33);
        let Ok(scanned) = super::scan_with(fake_engine, &[10, 11], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let steps = scanned.views.iter().find(|v| v.0 == 11).expect("steps was checked");
        assert!(!steps.10, "at capture nothing was component-owned");
        fake_seed(36);
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(0), "the reparented child must not rename into the instances");
        assert_eq!(result["componentMainSkipped"].as_u64(), Some(1));
        assert_eq!(result["ownershipUnverified"].as_u64(), Some(0), "the live descent proved ownership");
        assert!(recorded_renames().is_empty());
    }

    #[test]
    fn unverifiable_ownership_skips_the_rename_fail_closed() {
        // Mode 37: the checked `steps` sits past every targeted name query's cap,
        // so at Fix the recorded chain ends at its unviewed frame and the live
        // descent cannot reach it either. Ownership is unproven — the rename is
        // skipped as unverified, never risked.
        let _guard = scope_lock();
        fake_seed(37);
        let Ok(scanned) = super::scan_with(fake_engine, &[91000], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let steps = scanned.views.iter().find(|v| v.0 == 91000).expect("steps was checked");
        assert!(!steps.10);
        assert_eq!(steps.6, Some(10), "capture resolved its immediate parent");
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(0), "unproven ownership never renames");
        assert_eq!(result["ownershipUnverified"].as_u64(), Some(1), "reported as unverified, separately from proven mains");
        assert_eq!(result["componentMainSkipped"].as_u64(), Some(0));
        assert!(recorded_renames().is_empty());
    }

    #[test]
    fn an_unreadable_ancestor_type_is_unverified_not_not_owned() {
        // Mode 33 captured the frame ordinary; mode 38 converts it (16→COMPONENT,
        // same id/links) but its type-bearing read fails while the id-only children
        // read still proves the link. An unreadable ancestor type must not read as
        // "not a main": the child is unverified and never renamed.
        let _guard = scope_lock();
        fake_seed(33);
        let Ok(scanned) = super::scan_with(fake_engine, &[10, 11], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        fake_seed(38);
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(0), "an unreadable ancestor type blocks the rename");
        assert_eq!(result["ownershipUnverified"].as_u64(), Some(1));
        assert_eq!(result["componentMainSkipped"].as_u64(), Some(0), "ownership was not proven either way");
        assert!(recorded_renames().is_empty());
    }

    #[test]
    fn fix_reads_each_parent_child_list_once() {
        // Ordinary frame+child, nothing converted: scan_ids fetches frame 10's
        // children once for membership/sibling order, and the ownership pass
        // reuses that same cached list instead of fetching it again.
        let _guard = scope_lock();
        fake_seed(33);
        let Ok(scanned) = super::scan_with(fake_engine, &[10, 11], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(1), "the ordinary layer still renames");
        assert_eq!(kids10_read_count(), 1, "one id-only fetch of the parent's children for the whole Fix");
    }

    #[test]
    fn a_wide_page_still_verifies_its_link_by_the_id_only_list() {
        // Mode 39: the page's full layer reply fails (wide page), its id-only
        // children list does not. The recorded chain closes at the page on the
        // id-only proof alone — a page is never a main — so the ordinary layer
        // renames instead of being skipped as unverified.
        let _guard = scope_lock();
        fake_seed(39);
        let Ok(scanned) = super::scan_with(fake_engine, &[10, 11], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(1), "the ordinary layer renames on the wide page");
        assert_eq!(result["ownershipUnverified"].as_u64(), Some(0), "the page link needed no full page read");
        assert_eq!(recorded_renames(), [11]);
    }

    #[test]
    fn a_reused_page_id_that_is_now_a_main_is_unverified() {
        // Mode 33 captured frame+steps on page 77; mode 41 deletes that page and
        // the allocator reuses id 77 for a component main still holding the same
        // frame/child. The id-only list alone would "verify" the old page link —
        // the page.list proof (77 is no longer a page) refuses it, and the live
        // descent cannot close the chain at a non-page: unverified, no rename.
        let _guard = scope_lock();
        fake_seed(33);
        let Ok(scanned) = super::scan_with(fake_engine, &[10, 11], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        fake_seed(41);
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(0), "a reused page id must never verify as a page");
        assert_eq!(result["ownershipUnverified"].as_u64(), Some(1));
        assert_eq!(result["componentMainSkipped"].as_u64(), Some(0));
        assert!(recorded_renames().is_empty());
    }

    #[test]
    fn a_nested_layer_on_a_wide_page_verifies_by_id_only_descent() {
        // Mode 40: names-carrying reads of the page fail, id-only/type-only ones
        // answer. A directly selected nested layer (recorded chain ends at its
        // unviewed frame) verifies through the descent seeded from the id-only
        // page list — no names-carrying page read — and renames.
        let _guard = scope_lock();
        fake_seed(40);
        let Ok(scanned) = super::scan_with(fake_engine, &[11], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let steps = scanned.views.iter().find(|v| v.0 == 11).expect("steps was checked");
        assert_eq!(steps.6, Some(10), "capture resolved its immediate parent");
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(1), "the nested layer renames through the id-only-seeded descent");
        assert_eq!(result["ownershipUnverified"].as_u64(), Some(0));
        assert_eq!(recorded_renames(), [11]);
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

    #[test]
    fn a_top_level_capture_resolves_its_parent_without_the_sweep() {
        // Frame 10 sits directly on the page: one id-only read of the page's own
        // children proves parent = page, so capture spends no descendant sweep
        // (and no descent) at all — the recorded find calls stay at zero.
        let _guard = scope_lock();
        fake_seed(3);
        let Ok(scanned) = super::scan_with(fake_engine, &[10], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let frame = scanned.views.iter().find(|v| v.0 == 10).expect("frame 10 was checked");
        assert_eq!(frame.6, Some(77), "parent = the page, from its own children list");
        assert_eq!(frame.7, Some((0, None, None, 1)), "sibling context comes from the same page list");
        assert!(recorded_roots().is_empty(), "no node.find measurement was spent resolving it");
        assert!(recorded_queries().is_empty(), "no sweep/descent find was spent resolving it");
    }

    #[test]
    fn a_page_child_beyond_every_page_cap_renames_via_the_exact_list() {
        // Mode 16: 10,001 page-level `steps` copies precede the checked top-level
        // `steps` (20000), so the full page fetch and the targeted page name query
        // both cap out below it. The capture itself records parent = the page (from
        // the page's own children read), and at Fix the page's exact children list
        // — already fetched for the parent/sibling checks — proves membership.
        let _guard = scope_lock();
        fake_seed(16);
        let Ok(scanned) = super::scan_with(fake_engine, &[20000], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let target = scanned.views.iter().find(|v| v.0 == 20000).expect("the top-level steps was checked");
        assert_eq!(target.6, Some(77), "the capture recorded the page itself as the parent");
        assert_eq!(target.7.map(|s| s.1), Some(Some(10100)), "and its preceding sibling from the page list");
        remember_scope(&scanned);
        recorded_queries();
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(1), "the capped page child still renames");
        assert_eq!(result["membershipUnknown"].as_u64(), Some(0));
        assert_eq!(recorded_renames(), [20000]);
        assert!(
            !recorded_queries().contains(&(Some(77), Some("steps".to_string()))),
            "no separate capped page name-search was spent on a layer the exact list already proves"
        );
    }

    #[test]
    fn a_wrong_order_sibling_after_a_partial_descent_is_not_renamed() {
        // Mode 17: two selected siblings (steps 11001, heart 11002) sit in frame
        // 90000 past the capture sweep. The heart's own descent caps out on the
        // frame's 10,001 heart fillers, but the steps descent's returned children
        // list registers the heart's parent too — so both views carry a parent and
        // the sibling gate applies. Mode 18 then moves the heart (same id, name,
        // type and geometry) to the front of the frame, on the wrong side of its
        // recorded previous sibling: it must not rename.
        let _guard = scope_lock();
        fake_seed(17);
        let Ok(scanned) = super::scan_with(fake_engine, &[11001, 11002], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        for id in [11001, 11002] {
            let view = scanned.views.iter().find(|v| v.0 == id).expect("both siblings were checked");
            assert_eq!(view.6, Some(90000), "every sibling in a successful descent's list gets the parent registered");
        }
        let heart = scanned.views.iter().find(|v| v.0 == 11002).expect("heart was checked");
        assert_eq!(heart.7.map(|s| s.1), Some(Some(30000)), "heart's preceding sibling is the last filler");
        fake_seed(18);
        remember_scope(&scanned);
        let Ok(result) = super::do_fix_with(fake_engine) else {
            panic!("Fix against the fake host should answer, not fail");
        };
        assert_eq!(result["renamed"].as_u64(), Some(1), "only the correctly ordered sibling renames");
        assert_eq!(recorded_renames(), [11001], "the wrong-order heart never reaches object.rename");
    }

    #[test]
    fn sibling_context_without_a_parent_fails_closed() {
        // Belt and braces for the partial-capture bypass: a view carrying sibling
        // context but no resolved parent has nothing to order-check against, so
        // the candidate is Unknown (skipped), never renamed past the gate.
        let _guard = scope_lock();
        fake_seed(3);
        let scope = Scope {
            views: vec![(
                11,
                "steps".into(),
                10,
                Some("RECTANGLE".into()),
                Some((5.0, 5.0, 10.0, 10.0)),
                Some(77),
                None,
                Some((0, None, Some(12), 2)),
                Some("frame_main".into()),
                None,
                false,
            )],
            whole_page: false,
            truncated: false,
            document: Some(7),
            document_name: Some("watch.figcraft".into()),
            children: false,
            fingerprint: fingerprint(vec![root_print(11, Some("steps".into()), None, Vec::new())]),
        };
        let mut cache = NameCache::new(fake_engine);
        let (scan, _, _, _, _, unknown) = scan_ids(&scope, &std::collections::HashMap::new(), &mut cache);
        assert!(scan.views.is_empty(), "the unverifiable sibling is not a rename candidate");
        assert_eq!(unknown, 1, "and counts unknown, not changed");
    }

    #[test]
    fn a_capped_sweep_reuses_the_cached_page_children_read() {
        // Mode 17 with only the capped heart selected: the page list is read once
        // (page-first), the sweep caps out below its frame, and neither the
        // post-sweep leftover check nor the descent's page level re-reads the page.
        let _guard = scope_lock();
        fake_seed(17);
        let Ok(scanned) = super::scan_with(fake_engine, &[11002], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let heart = scanned.views.iter().find(|v| v.0 == 11002).expect("heart was checked");
        assert_eq!(heart.6, None, "the descent still caps out below it — unresolved, as before");
        assert_eq!(page_read_count(), 1, "the page's children were read exactly once for the whole capture");
    }

    #[test]
    fn an_unresolvable_parent_is_counted_for_disclosure() {
        // Mode 17 with only the capped heart selected: sweep and descent both fail,
        // so the captured view stays parentless — the count the panel note and the
        // log report instead of degrading silently.
        let _guard = scope_lock();
        fake_seed(17);
        let Ok(scanned) = super::scan_with(fake_engine, &[11002], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        let heart = scanned.views.iter().find(|v| v.0 == 11002).expect("heart was checked");
        assert_eq!(heart.6, None, "no parent could be resolved for it");
        assert_eq!(unresolved_parent_count(&scanned.views), 1, "the disclosure count sees it");
    }

    #[test]
    fn parent_kids_rejects_malformed_children_shapes() {
        // The fake host's children-only shape modes: only an exact list (or a
        // leaf's omission) may answer Member/NotMember; every malformed shape is
        // None -> Unknown upstream, never an empty-but-successful list.
        let _guard = scope_lock();
        for (shape, expected) in [(1u8, None), (2, None), (3, None), (4, None), (5, Some(Vec::new())), (0, Some(vec![11, 12, 13, 14, 15]))] {
            fake_seed(3);
            set_fake_kids_shape(shape);
            let mut cache = std::collections::HashMap::new();
            let kids = parent_kids(fake_engine, &mut cache, 10).map(|(ids, _)| ids.clone());
            assert_eq!(kids, expected, "shape {shape}");
            let order = sibling_order(fake_engine, &mut cache, 10, 11, (0, None, Some(12), 5));
            match shape {
                1..=4 => assert_eq!(order, None, "shape {shape}: undecidable, never a guess"),
                5 => assert_eq!(order, Some(false), "shape 5: an honest empty list puts steps nowhere"),
                _ => assert_eq!(order, Some(true), "shape 0: the exact list decides"),
            }
        }
        // The normal children-only read is field-sensitive: no names, ids only,
        // with `childCount` on a child that has children of its own.
        fake_seed(7);
        let reply = fake_engine("node.get", &figcraft_plugin_sdk::json!({"id": 10, "fields": ["children"]})).expect("fake read");
        assert!(reply.get("name").is_none(), "a children-only read carries no names");
        let child = &reply["children"][0];
        assert_eq!(child["id"].as_u64(), Some(20));
        assert_eq!(child["childCount"].as_u64(), Some(2), "a child with its own children reports the count, still no name");
        assert!(child.get("name").is_none());
    }

    #[test]
    fn descent_shares_one_budget_and_caches_branches_across_roots() {
        let _guard = scope_lock();
        fake_seed(11);
        let mut limited = DescentState::new();
        limited.limit = 1;
        assert!(resolve_parent_descent_with(fake_engine, &mut limited, 77, 20000, "steps").is_none(), "a spent budget resolves nothing");
        assert_eq!(limited.calls, 1);
        assert!(limited.exhausted());
        let mut state = DescentState::new();
        let first = resolve_parent_descent_with(fake_engine, &mut state, 77, 20000, "steps");
        assert_eq!(first.map(|(pid, _, _)| pid), Some(10));
        let calls = state.calls;
        let second = resolve_parent_descent_with(fake_engine, &mut state, 77, 20000, "steps");
        assert_eq!(second.map(|(pid, _, _)| pid), Some(10));
        assert_eq!(state.calls, calls, "the second root reuses the cached branches and finds");
        assert!(state.branches.contains_key(&10) && state.branches.contains_key(&77));
    }

    #[test]
    fn a_cyclic_parent_map_still_terminates() {
        // The whole-page top-level walk shares the len+4096 cap of the other
        // ancestry walks: a cyclic fixture ends (on some node of the cycle)
        // instead of looping forever.
        let parents: std::collections::HashMap<u64, u64> = [(12, 10), (10, 11), (11, 10)].into_iter().collect();
        let mut cache = std::collections::HashMap::new();
        let root = top_level_root(12, &parents, &mut cache);
        assert!(root == 10 || root == 11, "the walk stops inside the cycle, got {root}");
        assert_eq!(cache.get(&12), Some(&root));
        let chain: std::collections::HashMap<u64, u64> = [(12, 10), (10, 77)].into_iter().collect();
        let mut fresh_cache = std::collections::HashMap::new();
        assert_eq!(top_level_root(12, &chain, &mut fresh_cache), 77, "an acyclic chain still reaches its top");
    }

    #[test]
    fn arming_a_scope_requires_page_and_document() {
        let make = |page: Option<u64>, document: Option<u64>| Scan {
            checked: 0,
            findings: Vec::new(),
            truncated: false,
            whole_page: false,
            views: Vec::new(),
            document,
            document_name: None,
            children: true,
            page,
            fingerprint: fingerprint(Vec::new()),
        };
        assert!(arm_scope(&make(Some(77), Some(7))));
        assert!(!arm_scope(&make(None, Some(7))), "no page: nothing to verify against");
        assert!(!arm_scope(&make(Some(77), None)), "no document: the scope belongs nowhere");
        assert!(!arm_scope(&make(None, None)));
    }

    #[test]
    fn a_failed_doc_list_arms_no_scope() {
        // The genuine capture with `doc.list` failing: the page is known, the
        // document is not (None) — such a scan must not look armed to the panel.
        let _guard = scope_lock();
        fake_seed(3);
        set_doc_list_fails(true);
        let Ok(scanned) = super::scan_with(fake_engine, &[10], false, false, true) else {
            panic!("the fake capture scan should answer, not fail");
        };
        assert_eq!(scanned.document, None);
        assert_eq!(scanned.page, Some(77));
        assert!(!arm_scope(&scanned), "a document-less capture arms nothing");
    }

    #[test]
    fn the_single_oversized_wording_reaches_summary_and_report_line() {
        // One helper feeds both surfaces: the panel/notify summary and the log's
        // omitted line must carry the same "stays omitted even alone" sentence.
        let scan = Scan {
            checked: 1,
            findings: vec![Finding { id: 1, name: "x".repeat(300_000), problem: "p".into(), suggested: None }],
            truncated: false,
            whole_page: true,
            views: Vec::new(),
            document: None,
            document_name: None,
            children: true,
            page: None,
            fingerprint: fingerprint(Vec::new()),
        };
        let shown = reported_count(&scan);
        assert_eq!(shown, 0);
        assert!(summary(&scan).contains("stays omitted even alone"), "summary: {}", summary(&scan));
        let fix_line = omitted_line(&scan, shown, false).expect("the finding is omitted");
        assert!(fix_line.contains("stays omitted even alone"), "report line: {fix_line}");
        assert!(fix_line.contains("Fix result JSON (counts only, no findings)"), "a Fix result carries no findings: {fix_line}");
        let check_line = omitted_line(&scan, shown, true).expect("the finding is omitted");
        assert!(check_line.contains("returned findings JSON"), "a Check result does carry them: {check_line}");
    }
}
