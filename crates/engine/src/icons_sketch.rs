//! Find an icon by drawing it (#3161): a sketch, a few strokes of points, is compared with the
//! shapes of a downloaded library's icons and the closest come first.
//!
//! Both sides become a small grid of ink. The sketch's strokes are drawn as lines; an icon is
//! rendered and reduced to its outline, so a drawn outline also finds a filled icon. Each is
//! cropped to its ink and scaled, aspect kept, to fill the grid: where the sketch is drawn and how
//! big doesn't matter, only its shape. The distance between two grids is the mean distance from
//! each ink cell of one to the nearest ink cell of the other, taken both ways (a chamfer distance).
//!
//! Limits: shape only, not stroke order or direction; a rotated or mirrored sketch doesn't find the
//! upright icon; detail finer than a grid cell is lost. A library's grids are built the first time
//! a variant is searched by sketch in this process, which renders each of its icons once.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use figcraft_color::Color;
use serde_json::{Value, json};

use super::{Library, installed, lib_param, libraries, names, preview, search};
use crate::cmd::CommandSpec;
use crate::params::{f64_of, get, num, string};
use crate::{Result, Session, bad};

/// Cells a side of the grid shapes are compared on.
pub const GRID: usize = 32;
/// Cells kept clear around the ink.
const MARGIN: f64 = 1.0;
/// Pixels an icon's longer side is rendered at before it's reduced to the grid.
const RENDER: f64 = 64.0;
/// Most points a sketch may have, over all its strokes.
pub const MAX_POINTS: usize = 20_000;
/// Distance-map steps: 3 for a side, 4 for a diagonal (in thirds of a cell).
const STRAIGHT: u16 = 3;
const DIAGONAL: u16 = 4;

/// A shape on the grid: its ink cells, and each cell's distance to the nearest ink.
#[derive(Clone, Debug)]
pub struct Shape {
    ink: Vec<u16>,
    dist: Vec<u16>,
}

impl Shape {
    /// The shape of `cells` (GRID × GRID, row by row); None without ink.
    fn from_cells(cells: &[bool]) -> Option<Self> {
        let ink: Vec<u16> = cells.iter().enumerate().filter(|(_, on)| **on).map(|(i, _)| i as u16).collect();
        if ink.is_empty() {
            return None;
        }
        Some(Self { dist: distance_map(cells), ink })
    }

    /// How many grid cells hold ink.
    pub fn ink_cells(&self) -> usize {
        self.ink.len()
    }

    /// The mean distance, in cells, between this shape's ink and `other`'s, both ways: 0 for the
    /// same shape, growing as they differ.
    pub fn distance(&self, other: &Self) -> f64 {
        let one_way = |from: &Self, to: &Self| {
            let sum: u64 = from.ink.iter().map(|&i| u64::from(to.dist[usize::from(i)])).sum();
            sum as f64 / from.ink.len() as f64 / f64::from(STRAIGHT)
        };
        (one_way(self, other) + one_way(other, self)) / 2.0
    }

    /// How alike two shapes are, from 1 (the same) towards 0.
    pub fn similarity(&self, other: &Self) -> f64 {
        1.0 / (1.0 + self.distance(other))
    }
}

/// Each cell's distance to the nearest ink cell (two-pass 3-4 chamfer).
fn distance_map(cells: &[bool]) -> Vec<u16> {
    const FAR: u16 = u16::MAX / 2;
    let mut d: Vec<u16> = cells.iter().map(|on| if *on { 0 } else { FAR }).collect();
    let at = |x: usize, y: usize| y * GRID + x;
    for y in 0..GRID {
        for x in 0..GRID {
            let mut v = d[at(x, y)];
            if x > 0 {
                v = v.min(d[at(x - 1, y)] + STRAIGHT);
            }
            if y > 0 {
                v = v.min(d[at(x, y - 1)] + STRAIGHT);
                if x > 0 {
                    v = v.min(d[at(x - 1, y - 1)] + DIAGONAL);
                }
                if x + 1 < GRID {
                    v = v.min(d[at(x + 1, y - 1)] + DIAGONAL);
                }
            }
            d[at(x, y)] = v;
        }
    }
    for y in (0..GRID).rev() {
        for x in (0..GRID).rev() {
            let mut v = d[at(x, y)];
            if x + 1 < GRID {
                v = v.min(d[at(x + 1, y)] + STRAIGHT);
            }
            if y + 1 < GRID {
                v = v.min(d[at(x, y + 1)] + STRAIGHT);
                if x + 1 < GRID {
                    v = v.min(d[at(x + 1, y + 1)] + DIAGONAL);
                }
                if x > 0 {
                    v = v.min(d[at(x - 1, y + 1)] + DIAGONAL);
                }
            }
            d[at(x, y)] = v;
        }
    }
    d
}

/// Cells between the first and last row or column the ink spans.
const SPAN: f64 = GRID as f64 - 1.0 - 2.0 * MARGIN;

/// Maps points inside a box onto the grid: the longer side fills it, the shorter is centred.
///
/// Any finite points map to finite grid positions: distances are taken between halves (half of
/// `f64::MAX` minus half of `-f64::MAX` is still finite), and a point's place in the box is a
/// fraction of its side rather than a span times a scale that a tiny side would make infinite.
struct Fit {
    /// Half the box's top-left corner.
    half_min: (f64, f64),
    /// Half the box's longer side; 0 for a box of no size.
    half_side: f64,
    offset: (f64, f64),
}

impl Fit {
    fn new(min: (f64, f64), max: (f64, f64)) -> Self {
        let half_min = (min.0 / 2.0, min.1 / 2.0);
        let (half_w, half_h) = (max.0 / 2.0 - half_min.0, max.1 / 2.0 - half_min.1);
        let half_side = half_w.max(half_h);
        let used = |half: f64| if half_side > 0.0 { half / half_side * SPAN } else { 0.0 };
        let offset = (MARGIN + (SPAN - used(half_w)) / 2.0, MARGIN + (SPAN - used(half_h)) / 2.0);
        Self { half_min, half_side, offset }
    }

    /// Where `p` falls on the grid, in cells (fractions between them).
    fn pos(&self, p: (f64, f64)) -> (f64, f64) {
        let to = |v: f64, half_min: f64, off: f64| {
            if self.half_side > 0.0 { (v / 2.0 - half_min) / self.half_side * SPAN + off } else { off }
        };
        (to(p.0, self.half_min.0, self.offset.0), to(p.1, self.half_min.1, self.offset.1))
    }

    /// The cell `p` falls in.
    fn cell(&self, p: (f64, f64)) -> usize {
        cell_at(self.pos(p))
    }
}

/// The cell at grid position `g`.
fn cell_at(g: (f64, f64)) -> usize {
    let to = |v: f64| v.round().clamp(0.0, GRID as f64 - 1.0) as usize;
    to(g.1) * GRID + to(g.0)
}

/// Why a sketch has no shape to search with. Its text is for automation; the interface words each
/// case itself, in the user's language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SketchError {
    /// No points.
    Empty,
    /// All its points are in one place.
    Dot,
    /// More than [`MAX_POINTS`] points (how many).
    TooManyPoints(usize),
    /// A coordinate that isn't a finite number.
    NotANumber,
}

impl std::fmt::Display for SketchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "the sketch is empty; draw the icon's shape"),
            Self::Dot => write!(f, "the sketch is a single dot; draw the icon's shape"),
            Self::TooManyPoints(n) => write!(f, "the sketch has {n} points; at most {MAX_POINTS}"),
            Self::NotANumber => write!(f, "a point of the sketch isn't a number"),
        }
    }
}

/// The shape of a sketch: `strokes` of points (any units, y down). A stroke of one point is a dot.
pub fn sketch_shape(strokes: &[Vec<(f64, f64)>]) -> std::result::Result<Shape, SketchError> {
    let points = strokes.iter().map(Vec::len).sum::<usize>();
    if points == 0 {
        return Err(SketchError::Empty);
    }
    if points > MAX_POINTS {
        return Err(SketchError::TooManyPoints(points));
    }
    if strokes.iter().flatten().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
        return Err(SketchError::NotANumber);
    }
    let all = || strokes.iter().flatten();
    let min = all().fold((f64::INFINITY, f64::INFINITY), |m, p| (m.0.min(p.0), m.1.min(p.1)));
    let max = all().fold((f64::NEG_INFINITY, f64::NEG_INFINITY), |m, p| (m.0.max(p.0), m.1.max(p.1)));
    if max.0 - min.0 <= 0.0 && max.1 - min.1 <= 0.0 {
        return Err(SketchError::Dot);
    }
    let fit = Fit::new(min, max);
    let mut cells = vec![false; GRID * GRID];
    for stroke in strokes {
        if let [only] = stroke.as_slice() {
            cells[fit.cell(*only)] = true;
        }
        for pair in stroke.windows(2) {
            // On the grid, where every distance is a few cells at most.
            let (a, b) = (fit.pos(pair[0]), fit.pos(pair[1]));
            // Steps of under half a cell leave no gaps in the line.
            let len = (b.0 - a.0).hypot(b.1 - a.1);
            let steps = (len * 2.0).ceil().clamp(1.0, (GRID * 4) as f64) as usize;
            for k in 0..=steps {
                let t = k as f64 / steps as f64;
                cells[cell_at((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t))] = true;
            }
        }
    }
    Shape::from_cells(&cells).ok_or(SketchError::Empty)
}

/// The shape of an image's ink, `w` × `h` cells row by row: the outline of what's inked.
pub fn mask_shape(w: usize, h: usize, ink: &[bool]) -> Option<Shape> {
    if w == 0 || h == 0 || ink.len() != w * h {
        return None;
    }
    let on = |x: isize, y: isize| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && ink[y as usize * w + x as usize];
    let mut edge = Vec::new();
    let (mut min, mut max) = ((f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY));
    for y in 0..h as isize {
        for x in 0..w as isize {
            if !on(x, y) {
                continue;
            }
            let p = (x as f64, y as f64);
            min = (min.0.min(p.0), min.1.min(p.1));
            max = (max.0.max(p.0), max.1.max(p.1));
            if !(on(x - 1, y) && on(x + 1, y) && on(x, y - 1) && on(x, y + 1)) {
                edge.push(p);
            }
        }
    }
    if edge.is_empty() {
        return None;
    }
    let fit = Fit::new(min, max);
    let mut cells = vec![false; GRID * GRID];
    for p in edge {
        cells[fit.cell(p)] = true;
    }
    Shape::from_cells(&cells)
}

/// Icon `name`'s shape: rendered with its longer side [`RENDER`] pixels, ink where it's mostly opaque.
fn icon_shape(lib: &Library, variant: &str, name: &str) -> Option<Shape> {
    let (doc, id) = preview(lib, variant, name, Color::BLACK)?;
    let n = doc.node(id)?;
    let side = n.width.max(n.height);
    if side <= 0.0 {
        return None;
    }
    let pix = figcraft_render::render_node(&doc, id, RENDER / side)?;
    let ink: Vec<bool> = pix.pixels().iter().map(|p| p.alpha() >= 128).collect();
    mask_shape(pix.width() as usize, pix.height() as usize, &ink)
}

/// (library, variant) → its icons' shapes by name; dropped when the library is installed again.
type Shapes = HashMap<(&'static str, String), Arc<[(String, Shape)]>>;
static SHAPES: Mutex<Option<Shapes>> = Mutex::new(None);

/// Forget `lib`'s shapes (it was installed again).
pub(super) fn forget(lib: &str) {
    if let Some(cache) = SHAPES.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
        cache.retain(|(id, _), _| *id != lib);
    }
}

/// The shapes of `lib`'s icons in `variant`, built on first use (empty when it isn't installed).
/// An icon that doesn't render has none.
pub fn shapes(lib: &'static Library, variant: &str) -> Arc<[(String, Shape)]> {
    let key = (lib.id, variant.to_string());
    if let Some(found) = SHAPES.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(HashMap::new).get(&key) {
        return found.clone();
    }
    let all = names(lib, variant);
    let threads = std::thread::available_parallelism().map_or(1, usize::from).clamp(1, 8);
    let chunk = all.len().div_ceil(threads).max(1);
    let built: Vec<(String, Shape)> = std::thread::scope(|scope| {
        let parts: Vec<_> = all
            .chunks(chunk)
            .map(|part| scope.spawn(move || part.iter().filter_map(|n| Some((n.clone(), icon_shape(lib, variant, n)?))).collect::<Vec<_>>()))
            .collect();
        parts.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    let built: Arc<[(String, Shape)]> = built.into();
    // Kept once there were icons to build from, even when none of them rendered: building again
    // would give the same. Without icons it isn't kept: the library may be installing.
    if !all.is_empty() {
        let mut cache = SHAPES.lock().unwrap_or_else(PoisonError::into_inner);
        // A reload can finish while this background job is still rendering the old icons.
        if Arc::ptr_eq(&all, &names(lib, variant)) {
            cache.get_or_insert_with(HashMap::new).insert(key, built.clone());
        }
    }
    built
}

/// (library, variant) pairs whose shapes are being built on a thread of their own.
static BUILDING: Mutex<Vec<(&'static str, String)>> = Mutex::new(Vec::new());

/// Takes its pair off [`BUILDING`] when the build ends, even if it panicked.
struct Built((&'static str, String));

impl Drop for Built {
    fn drop(&mut self) {
        BUILDING.lock().unwrap_or_else(PoisonError::into_inner).retain(|k| *k != self.0);
    }
}

/// [`shapes`] for the interface, which mustn't wait: the shapes when they're built (empty when the
/// library has no icons in `variant`). Otherwise None, and they start building on a thread of their
/// own, once; ask again later.
pub fn shapes_ready(lib: &'static Library, variant: &str) -> Option<Arc<[(String, Shape)]>> {
    let key = (lib.id, variant.to_string());
    if let Some(found) = SHAPES.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(HashMap::new).get(&key) {
        return Some(found.clone());
    }
    if names(lib, variant).is_empty() {
        return Some(Arc::from([]));
    }
    let mut building = BUILDING.lock().unwrap_or_else(PoisonError::into_inner);
    if building.contains(&key) {
        return None;
    }
    building.push(key.clone());
    drop(building);
    let guard = Built(key.clone());
    let spawned = std::thread::Builder::new().name("figcraft-icon-shapes".into()).spawn(move || {
        let guard = guard;
        let _ = shapes(lib, &guard.0.1);
    });
    if spawned.is_err() {
        // No thread to spare: build here rather than never.
        BUILDING.lock().unwrap_or_else(PoisonError::into_inner).retain(|k| *k != key);
        return Some(shapes(lib, variant));
    }
    None
}

/// The icons of `shapes` whose names hold every word of `query`, most like `sketch` first (ties
/// by name), with their similarity.
pub fn rank<'a>(sketch: &Shape, shapes: &'a [(String, Shape)], query: &str) -> Vec<(&'a str, f64)> {
    let names: Vec<String> = shapes.iter().map(|(n, _)| n.clone()).collect();
    let keep: std::collections::HashSet<&str> = search(&names, query).into_iter().collect();
    let mut out: Vec<(&str, f64)> =
        shapes.iter().filter(|(n, _)| keep.contains(n.as_str())).map(|(n, shape)| (n.as_str(), sketch.similarity(shape))).collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    out
}

/// `strokes` as the command takes them: a list of strokes, each a list of `[x, y]` or `{x, y}`.
fn strokes_param(cmd: &str, p: &Value) -> Result<Vec<Vec<(f64, f64)>>> {
    let shape_err = || bad(cmd, "`strokes` is a list of strokes, each a list of points `[x, y]` or `{x, y}`");
    let list = get(p, "strokes").and_then(Value::as_array).ok_or_else(shape_err)?;
    let mut strokes = Vec::with_capacity(list.len().min(MAX_POINTS));
    let mut points = 0usize;
    for stroke in list {
        let stroke = stroke.as_array().ok_or_else(shape_err)?;
        points += stroke.len();
        if points > MAX_POINTS {
            return Err(bad(cmd, format!("the sketch has more than {MAX_POINTS} points")));
        }
        let parsed = stroke
            .iter()
            .map(|pt| match pt {
                Value::Array(xy) if xy.len() == 2 => Some((f64_of(&xy[0])?, f64_of(&xy[1])?)),
                Value::Object(_) => Some((f64_of(pt.get("x")?)?, f64_of(pt.get("y")?)?)),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(shape_err)?;
        strokes.push(parsed);
    }
    Ok(strokes)
}

/// `icons.sketch`: icons of the downloaded libraries ranked by how like a drawing they are.
fn sketch_cmd(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "icons.sketch";
    let sketch = sketch_shape(&strokes_param(CMD, p)?).map_err(|e| bad(CMD, e.to_string()))?;
    let libs: Vec<&'static Library> = match p.get("library") {
        Some(_) => vec![lib_param(CMD, p)?],
        None => libraries().filter(|l| installed(l)).collect(),
    };
    let query = string(p, "query").unwrap_or_default();
    let limit = num(p, "limit").map_or(50, |n| n.clamp(1.0, 2000.0) as usize);
    let mut found: Vec<(&'static str, String, String, f64)> = Vec::new();
    for lib in libs {
        let variant = string(p, "variant").unwrap_or_else(|| lib.variants[0].to_string());
        if !lib.variants.contains(&variant.as_str()) {
            // Without a library, a variant only some libraries have searches just those.
            if p.get("library").is_some() {
                return Err(bad(CMD, format!("{} has no variant `{variant}`; it has {}", lib.name, lib.variants.join(", "))));
            }
            continue;
        }
        let shapes = shapes(lib, &variant);
        found.extend(rank(&sketch, &shapes, &query).into_iter().map(|(n, s)| (lib.id, variant.clone(), n.to_string(), s)));
    }
    found.sort_by(|a, b| b.3.total_cmp(&a.3).then_with(|| (a.0, &a.2).cmp(&(b.0, &b.2))));
    let total = found.len();
    let icons: Vec<Value> = found
        .into_iter()
        .take(limit)
        .map(|(library, variant, name, score)| json!({"library": library, "variant": variant, "name": name, "score": (score * 1000.0).round() / 1000.0}))
        .collect();
    Ok(json!({"icons": icons, "total": total}))
}

pub(super) fn spec() -> CommandSpec {
    crate::spec!(
        "icons.sketch",
        "Find icons by drawing",
        "{strokes (the drawing: a list of strokes, each a list of points [x, y] or {x, y} in any units, y down; at most 20000 points), query? (words the name holds as well), library? (default: every downloaded one), variant? (default: the library's first), limit? (default 50, at most 2000)}  icons of the downloaded libraries ranked by how like the drawing their shape is, wherever and however big it was drawn (shape only: not rotated or mirrored, not stroke order); the first sketch search of a variant renders its icons once → {icons: [{library, variant, name, score (0–1, 1: the same shape)}], total}",
        false,
        sketch_cmd
    )
}

#[cfg(test)]
#[path = "icons_sketch_tests.rs"]
mod tests;
