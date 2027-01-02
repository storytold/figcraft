//! Boolean group results for drawing, cached so editing one operand stays cheap.
//!
//! A boolean group's result is its operands folded bottom to top, each combined with the result
//! of those below it by its own operation (`Node::bool_op`, else the group's). Every prefix of the
//! fold is cached under a rolling hash of the operands it covers, so when an operand changes (a
//! drag, a point edit) the fold restarts from the longest unchanged prefix: the operands below the
//! edited one are never recombined, and groups whose operands didn't change aren't recomputed at
//! all. The caches drop their least recently used half when full, so a long drag doesn't evict
//! every other group's result.
//!
//! The group's own corner radius is applied to the finished fold ([`result_cached`]) and cached in a
//! separate, smaller map keyed by the folded path plus the radius and smoothing: the fold's caches
//! are keyed by the operands alone, so scrubbing the radius never redoes the fold or evicts its
//! prefixes, and a rounded path is never stored where a fold would find it.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use figcraft_doc::BoolOp;
use figcraft_geom::BezPath;
use figcraft_pathops::{FoldBudget, PathOpsError};

use crate::draw::hash_path;

/// A bounded map of computed paths; the least recently used half goes when it is full.
pub(crate) struct PathCache {
    map: HashMap<u64, (Arc<BezPath>, u64)>,
    tick: u64,
    cap: usize,
}

impl PathCache {
    pub(crate) fn new(cap: usize) -> Self {
        Self { map: HashMap::new(), tick: 0, cap: cap.max(2) }
    }

    pub(crate) fn get(&mut self, key: u64) -> Option<Arc<BezPath>> {
        self.tick += 1;
        let tick = self.tick;
        self.map.get_mut(&key).map(|(p, used)| {
            *used = tick;
            p.clone()
        })
    }

    pub(crate) fn insert(&mut self, key: u64, path: Arc<BezPath>) {
        if self.map.len() >= self.cap {
            let mut ticks: Vec<u64> = self.map.values().map(|(_, t)| *t).collect();
            // Keep the newer half: drop every entry used at or before the median tick.
            let mid = (ticks.len() / 2).saturating_sub(1);
            let (_, cut, _) = ticks.select_nth_unstable(mid);
            let cut = *cut;
            self.map.retain(|_, (_, t)| *t > cut);
        }
        self.tick += 1;
        self.map.insert(key, (path, self.tick));
    }
}

/// The shared cache of a cache-returning `OnceLock`, recovering from a poisoned lock.
pub(crate) fn locked(c: &Mutex<PathCache>) -> std::sync::MutexGuard<'_, PathCache> {
    c.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn cache() -> &'static Mutex<PathCache> {
    static C: OnceLock<Mutex<PathCache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(PathCache::new(4096)))
}

thread_local! {
    static STEPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many boolean steps (one operand combined with the result below it) this thread has
/// computed: what a cache miss costs. For tests and benchmarks.
pub fn boolean_steps() -> u64 {
    STEPS.with(std::cell::Cell::get)
}

/// The folds refused as too complex to combine, so a refused group costs nothing the next time it
/// is drawn (an empty path marks each).
fn refused() -> &'static Mutex<PathCache> {
    static C: OnceLock<Mutex<PathCache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(PathCache::new(256)))
}

static WARNED: AtomicBool = AtomicBool::new(false);

/// The result of folding `operands` (bottom to top, each with its operation; the bottom one's is
/// unused), reusing the longest cached prefix. Invalid geometry gives an empty path. `None`: the
/// fold is past the path operations' caps ([`PathOpsError::TooComplex`]), so the group draws
/// without its result, as layers past the render's memory budget are left out (with a warning,
/// once).
pub fn fold_cached(operands: &[(BezPath, BoolOp)]) -> Option<BezPath> {
    fold_try(operands).map_or_else(refusal, Some)
}

/// [`fold_cached`] with the refusal as the error ([`PathOpsError::TooComplex`]), for a boolean
/// nested in another, which then refuses too.
pub(crate) fn fold_try(operands: &[(BezPath, BoolOp)]) -> Result<BezPath, PathOpsError> {
    let keys = fold_keys(operands);
    let Some(&last) = keys.last() else { return Ok(BezPath::new()) };
    if locked(refused()).get(last).is_some() {
        return Err(PathOpsError::TooComplex);
    }
    let folded =
        if operands.len() < 2 { figcraft_pathops::boolean_ops(operands.iter().map(|(p, op)| (p, *op))) } else { fold_from_cache(operands, &keys) };
    match folded {
        Err(PathOpsError::TooComplex) => {
            locked(refused()).insert(last, Arc::default());
            Err(PathOpsError::TooComplex)
        }
        Err(PathOpsError::BadInput) => Ok(BezPath::new()),
        ok => ok,
    }
}

/// What a boolean group draws when its result can't be computed: nothing of it past the path
/// operations' caps (`None`, with a warning, once), an empty result for invalid geometry.
pub(crate) fn refusal(e: PathOpsError) -> Option<BezPath> {
    match e {
        PathOpsError::TooComplex => {
            if !WARNED.swap(true, Ordering::Relaxed) {
                log::warn!("render: a boolean group's result is left out: {}", PathOpsError::TooComplex);
            }
            None
        }
        PathOpsError::BadInput => Some(BezPath::new()),
    }
}

fn operands() -> &'static Mutex<PathCache> {
    static C: OnceLock<Mutex<PathCache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(PathCache::new(1024)))
}

/// The operands that could not be cleaned up, past the caps or invalid (an empty path marks each),
/// so a group holding one costs nothing the next time it is drawn.
fn refused_operands(e: &PathOpsError) -> &'static Mutex<PathCache> {
    static TOO_COMPLEX: OnceLock<Mutex<PathCache>> = OnceLock::new();
    static BAD_INPUT: OnceLock<Mutex<PathCache>> = OnceLock::new();
    let c = if *e == PathOpsError::TooComplex { &TOO_COMPLEX } else { &BAD_INPUT };
    c.get_or_init(|| Mutex::new(PathCache::new(256)))
}

thread_local! {
    static CLEANUPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many operand outlines this thread has cleaned up ([`solid_operand`] cache misses). For
/// tests and benchmarks.
pub fn operand_cleanups() -> u64 {
    CLEANUPS.with(std::cell::Cell::get)
}

/// Operand `path`, filled even-odd or non-zero, as the contours of the area it fills (cached).
/// The path operations read every operand non-zero: an even-odd operand keeps its holes this way,
/// and operands laid side by side (a group's layers) add up to their union whichever way each is
/// drawn, mirrored or not. Narrow contours are kept: the layers above may still scale them up.
/// An error (past the path operations' caps, invalid geometry) is remembered too; the group then
/// draws as [`refusal`] says rather than read the operand the wrong way.
pub(crate) fn solid_operand(path: BezPath, even_odd: bool) -> Result<BezPath, PathOpsError> {
    let mut h = DefaultHasher::new();
    hash_path(&path, &mut h);
    (even_odd, 0x4fu8).hash(&mut h);
    let key = h.finish();
    if let Some(p) = locked(operands()).get(key) {
        return Ok((*p).clone());
    }
    for e in [PathOpsError::TooComplex, PathOpsError::BadInput] {
        if locked(refused_operands(&e)).get(key).is_some() {
            return Err(e);
        }
    }
    CLEANUPS.with(|c| c.set(c.get() + 1));
    let out = figcraft_pathops::normalize_with_rule(&path, even_odd);
    match &out {
        Ok(p) => locked(operands()).insert(key, Arc::new(p.clone())),
        Err(e) => locked(refused_operands(e)).insert(key, Arc::default()),
    }
    out
}

fn rounded() -> &'static Mutex<PathCache> {
    static C: OnceLock<Mutex<PathCache>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(PathCache::new(512)))
}

/// A boolean group's result as it is drawn: the fold of `operands` ([`fold_cached`]), then the
/// group's corner `radius` and `smoothing` on every corner still sharp.
pub fn result_cached(operands: &[(BezPath, BoolOp)], radius: f64, smoothing: f64) -> Option<BezPath> {
    result_try(operands, radius, smoothing).map_or_else(refusal, Some)
}

/// [`result_cached`] with the refusal as the error, as [`fold_try`].
pub(crate) fn result_try(operands: &[(BezPath, BoolOp)], radius: f64, smoothing: f64) -> Result<BezPath, PathOpsError> {
    let folded = fold_try(operands)?;
    if !(radius.is_finite() && radius > 0.0) {
        return Ok(folded);
    }
    let mut h = DefaultHasher::new();
    hash_path(&folded, &mut h);
    (radius.to_bits(), smoothing.to_bits(), 0x52u8).hash(&mut h);
    let key = h.finish();
    if let Some(p) = locked(rounded()).get(key) {
        return Ok((*p).clone());
    }
    let out = figcraft_pathops::round_corners(&folded, radius, smoothing);
    locked(rounded()).insert(key, Arc::new(out.clone()));
    Ok(out)
}

/// `keys[i]`: the cache key of the fold of operands `0..=i`.
fn fold_keys(operands: &[(BezPath, BoolOp)]) -> Vec<u64> {
    let mut h = DefaultHasher::new();
    operands
        .iter()
        .enumerate()
        .map(|(i, (p, op))| {
            if i > 0 {
                (*op as u8).hash(&mut h);
            }
            hash_path(p, &mut h);
            9u8.hash(&mut h);
            h.finish()
        })
        .collect()
}

/// Most path elements the prefixes of one fold may hold together while it runs: about 56 MB, far
/// above a real design's fold and well below what [`FoldBudget`] alone lets a cold fold keep.
const MAX_RETAINED_PREFIX_ELEMENTS: usize = 1_000_000;

/// The fold of two or more `operands` from the longest cached prefix (`keys`: [`fold_keys`]); the
/// steps it computes count against one [`FoldBudget`].
fn fold_from_cache(operands: &[(BezPath, BoolOp)], keys: &[u64]) -> Result<BezPath, PathOpsError> {
    fold_from_cache_retaining(operands, keys, MAX_RETAINED_PREFIX_ELEMENTS)
}

/// [`fold_from_cache`], keeping prefixes while they hold at most `allowance` path elements together.
fn fold_from_cache_retaining(operands: &[(BezPath, BoolOp)], keys: &[u64], allowance: usize) -> Result<BezPath, PathOpsError> {
    let hit = {
        let mut c = locked(cache());
        keys.iter().enumerate().skip(1).rev().find_map(|(i, k)| c.get(*k).map(|p| (i, p)))
    };
    let (start, mut acc) = match hit {
        Some((i, p)) if i + 1 == operands.len() => return Ok((*p).clone()),
        Some((i, p)) => (i, (*p).clone()),
        None => match operands.first() {
            Some((p, _)) => (0, p.clone()),
            None => return Ok(BezPath::new()),
        },
    };
    let mut budget = FoldBudget::default();
    let mut fresh = Vec::new();
    // Every prefix is kept for the next draw, but the copies a fold holds before it finishes are
    // bounded: disjoint operands make each prefix longer than the last, so all of them together
    // grow with the square of the operands. Past the allowance only the result is kept.
    let mut retained = 0usize;
    let last = operands.len().saturating_sub(1);
    for (i, ((p, op), key)) in operands.iter().zip(keys).enumerate().skip(start + 1) {
        STEPS.with(|s| s.set(s.get() + 1));
        budget.spend(&acc, p)?;
        acc = figcraft_pathops::boolean_step(&acc, p, *op)?;
        retained = retained.saturating_add(acc.elements().len());
        if retained <= allowance || i == last {
            fresh.push((*key, Arc::new(acc.clone())));
        }
    }
    let mut c = locked(cache());
    for (k, p) in fresh {
        c.insert(k, p);
    }
    Ok(acc)
}

#[cfg(test)]
#[test]
fn a_fold_past_the_prefix_allowance_keeps_only_its_result() {
    use figcraft_geom::kurbo::Shape;
    // Disjoint squares of sizes no other test folds, so no cache entry is shared with one.
    let square = |i: usize| figcraft_geom::Rect::new(100.0 * i as f64, 0.0, 100.0 * i as f64 + 7.0 + 0.0137 * i as f64, 7.0).to_path(0.1);
    let mut operands: Vec<(BezPath, BoolOp)> = (0..5).map(|i| (square(i), BoolOp::Union)).collect();
    let steps = |operands: &[(BezPath, BoolOp)]| {
        let before = boolean_steps();
        let out = fold_from_cache_retaining(operands, &fold_keys(operands), 0).unwrap();
        (boolean_steps() - before, out)
    };
    let (n, folded) = steps(&operands);
    let area: f64 = operands.iter().map(|(p, _)| p.area().abs()).sum();
    assert_eq!(n, 4, "the first time: every operand above the bottom one");
    assert!((folded.area().abs() - area).abs() < 1e-3, "the result is the union of the squares: {}", folded.area());
    assert_eq!(steps(&operands).0, 0, "the result is kept");
    // Only the result was kept: a new top operand recombines from the bottom.
    operands[4].0 = figcraft_geom::Rect::new(400.0, 0.0, 407.5, 7.0).to_path(0.1);
    assert_eq!(steps(&operands).0, 4, "no intermediate prefix was kept");
    // The same fold with the normal allowance, on operands of its own (a different row, so no
    // cache entry is shared), comes out the same size.
    let row: Vec<(BezPath, BoolOp)> = (0..5)
        .map(|i| (square(i), BoolOp::Union))
        .map(|(mut p, op)| {
            p.apply_affine(figcraft_geom::kurbo::Affine::translate((0.0, 50.0)));
            (p, op)
        })
        .collect();
    let normal = fold_from_cache_retaining(&row, &fold_keys(&row), MAX_RETAINED_PREFIX_ELEMENTS).unwrap();
    assert!((normal.area().abs() - area).abs() < 1e-3, "{}", normal.area());
}
