//! Pattern fills: the source layer drawn into one repeating cell at the resolution it shows at,
//! repeated by a tiling shader.

use std::cell::Cell;
use std::sync::Arc;

use figcraft_color::{PatternCell, PatternPaint};
use figcraft_doc::{Document, NodeId};
use figcraft_geom::Affine;
use tiny_skia::{FilterQuality, Pixmap, SpreadMode, Transform};

use crate::draw::{Bounds, Ctx, draw_node};
use crate::paint::Prepared;

/// The largest side of a cell's pixmap; a cell showing larger is drawn coarser.
const MAX_CELL_PX: f64 = 2048.0;
/// How deep patterns nest (a source filled with a pattern); deeper ones, and a source filled
/// with its own pattern, draw nothing.
pub const MAX_DEPTH: u32 = figcraft_doc::MAX_PATTERN_DEPTH;

// Keep one small sample of a completed tile for repeated fills beyond the
// allowance. Never substitute a different source, layout, animation frame or nesting level
// (a level draws the patterns inside the source, a deeper one cuts them off).
struct TileSample {
    source: u64,
    cell: PatternCell,
    time: (f64, f64),
    /// How deep the pattern and the layer drawing it were when the tile was drawn.
    depth: (u32, usize),
    pix: Pixmap,
}

impl TileSample {
    fn new(source: u64, cell: &PatternCell, time: (f64, f64), depth: (u32, usize), tile: &Pixmap) -> Option<Self> {
        let (w, h) = (tile.width().min(64), tile.height().min(64));
        let mut pix = Pixmap::new(w, h)?;
        for (i, pixel) in pix.pixels_mut().iter_mut().enumerate() {
            let x = (i as u32 % w) * tile.width() / w;
            let y = (i as u32 / w) * tile.height() / h;
            *pixel = *tile.pixels().get((y * tile.width() + x) as usize)?;
        }
        Some(Self { source, cell: cell.clone(), time, depth, pix })
    }
}

thread_local! {
    static SAMPLE: std::cell::RefCell<Option<TileSample>> = const { std::cell::RefCell::new(None) };
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    static RASTER_WORK: Cell<Option<u64>> = const { Cell::new(None) };
    static APPROXIMATED: Cell<bool> = const { Cell::new(false) };
}

/// Bound every raster pattern tile drawn synchronously by one export, including nested source
/// paints, and say whether any tile past the allowance was approximated: a tile of the same source
/// already drawn is reused, else it is left out (drawn transparent). The export always goes on.
pub fn with_raster_budget<T>(limit: u64, draw: impl FnOnce() -> T) -> (T, bool) {
    struct Restore(Option<u64>, bool, Option<TileSample>);
    impl Drop for Restore {
        fn drop(&mut self) {
            RASTER_WORK.with(|w| w.set(self.0));
            APPROXIMATED.with(|r| r.set(self.1));
            SAMPLE.with(|s| s.replace(self.2.take()));
        }
    }
    let _restore = Restore(RASTER_WORK.with(|w| w.replace(Some(limit))), APPROXIMATED.with(|r| r.replace(false)), SAMPLE.with(|s| s.take()));
    let value = draw();
    (value, APPROXIMATED.with(Cell::get))
}

/// Run `f`, which draws a changed copy of a document (something hidden, an opacity set) or the
/// same one in another state, with a sample slot of its own: what it draws never reuses a tile
/// drawn of the document as it was, and the export's sample is back afterwards.
pub fn with_fresh_samples<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(Option<TileSample>);
    impl Drop for Restore {
        fn drop(&mut self) {
            SAMPLE.with(|s| s.replace(self.0.take()));
        }
    }
    let _restore = Restore(SAMPLE.with(|s| s.take()));
    f()
}

fn allow_tile_work(cost: impl FnOnce() -> u64) -> bool {
    let Some(left) = RASTER_WORK.with(Cell::get) else { return true };
    if left == 0 {
        return false;
    }
    if let Some(next) = left.checked_sub(cost()) {
        RASTER_WORK.with(|w| w.set(Some(next)));
        return true;
    }
    RASTER_WORK.with(|w| w.set(Some(0)));
    false
}

/// Run `f` one pattern level deeper; `None` past [`MAX_DEPTH`].
pub fn nested<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    let d = DEPTH.with(Cell::get);
    if d >= MAX_DEPTH {
        return None;
    }
    DEPTH.with(|c| c.set(d + 1));
    let out = f();
    DEPTH.with(|c| c.set(d));
    out
}

/// Pattern `pt` on a `w`×`h` box drawn into one cell at about `scale` device pixels per unit and
/// `time` seconds into animated GIFs, with code shaders reading `shader_time` ([`crate::Live`]):
/// the pixmap, the cell and the pixmap's pixels per unit on each axis (whole pixels per cell, so
/// the repeat lines up exactly).
pub fn cell_pixmap(
    doc: &Document,
    pt: &PatternPaint,
    w: f64,
    h: f64,
    scale: f64,
    time: f64,
    shader_time: f64,
) -> Option<(Pixmap, PatternCell, (f64, f64))> {
    // Past the nesting limit nothing is drawn, so don't allocate a cell first.
    if DEPTH.with(Cell::get) >= MAX_DEPTH {
        return None;
    }
    let src = doc.node(NodeId(pt.source)).filter(|n| !n.is_page())?;
    let cell = pt.cell(src.width, src.height, w, h)?;
    let time_key = (time, shader_time);
    let depth_key = (DEPTH.with(Cell::get), crate::draw::layer_depth());
    if !allow_tile_work(|| (doc.subtree(src.id).len() as u64).saturating_mul(cell.tiles.len() as u64)) {
        return approximate(pt.source, cell, time_key, depth_key);
    }
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let k = scale.min(MAX_CELL_PX / cell.size.0.max(cell.size.1));
    // Whole pixels, not counting rounding noise in the size (a box refitted to turned layers).
    let px = |v: f64| (v - 1e-6).ceil().clamp(1.0, MAX_CELL_PX);
    let (pw, ph) = (px(cell.size.0 * k), px(cell.size.1 * k));
    let (kx, ky) = (pw / cell.size.0, ph / cell.size.1);
    let mut pix = Pixmap::new(pw as u32, ph as u32)?;
    let bounds = Bounds::default();
    let ctx = Ctx {
        doc,
        scale: kx.max(ky) * cell.scale,
        outline_mode: false,
        outline: crate::Outline::default(),
        outlined: &[],
        skip: &[],
        lod: false,
        preview: false,
        magnified_image_pixels: false,
        under: None,
        time,
        // The source's code shaders play on with the layer the pattern fills; a pointer has no one
        // place in a repeat, so they read it at their centre.
        live: crate::Live { time: shader_time, pointer: None },
        casting: false,
        masking: false,
        dark_sections: false,
        bounds: &bounds,
    };
    let unrotated = src.transform.inverse();
    // The source is one level below the layer it fills, not a fresh render (#1082).
    let depth = crate::draw::layer_depth() + 1;
    nested(|| {
        for (tx, ty) in &cell.tiles {
            let xf = Affine::scale_non_uniform(kx, ky) * Affine::translate((*tx, *ty)) * Affine::scale(cell.scale) * unrotated;
            draw_node(&ctx, &mut pix, src.id, xf, depth);
        }
        Some(())
    })?;
    if RASTER_WORK.with(|w| w.get().is_some()) {
        SAMPLE.with(|s| s.replace(TileSample::new(pt.source, &cell, time_key, depth_key, &pix)));
    }
    Some((pix, cell, (kx, ky)))
}

/// A tile past the allowance: the sample of the same tile drawn before, else one transparent pixel
/// (the paint is left out). Kept out of [`cell_pixmap`]'s own frame, which sits at the bottom of deep
/// layer nests.
#[inline(never)]
fn approximate(source: u64, cell: PatternCell, time: (f64, f64), depth: (u32, usize)) -> Option<(Pixmap, PatternCell, (f64, f64))> {
    APPROXIMATED.with(|r| r.set(true));
    let cached = SAMPLE.with(|s| {
        let sample = s.borrow();
        let sample = sample.as_ref()?;
        (sample.source == source && sample.cell == cell && sample.time == time && sample.depth == depth).then(|| sample.pix.clone())
    });
    let pix = match cached {
        Some(pix) => pix,
        None => Pixmap::new(1, 1)?,
    };
    let scale = (f64::from(pix.width()) / cell.size.0, f64::from(pix.height()) / cell.size.1);
    Some((pix, cell, scale))
}

/// The shader for pattern `pt` on a `w`×`h` box shown at `scale` device pixels per unit.
pub fn prepare(doc: &Document, pt: &PatternPaint, w: f64, h: f64, scale: f64, time: f64, shader_time: f64, opacity: f32) -> Option<Prepared> {
    let (pix, cell, (kx, ky)) = cell_pixmap(doc, pt, w, h, scale, time, shader_time)?;
    let transform = Transform::from_row((1.0 / kx) as f32, 0.0, 0.0, (1.0 / ky) as f32, cell.origin.0 as f32, cell.origin.1 as f32);
    Some(Prepared::Pattern { pixmap: Arc::new(pix), mode: SpreadMode::Repeat, quality: FilterQuality::Bilinear, opacity, transform })
}

#[cfg(test)]
#[test]
fn nested_raster_patterns_share_the_export_budget() {
    let ((), approximated) = with_raster_budget(5, || {
        assert!(allow_tile_work(|| 3));
        assert_eq!(nested(|| Some(allow_tile_work(|| 2))), Some(true));
        assert!(!allow_tile_work(|| 1));
        assert!(!allow_tile_work(|| panic!("do not rescan once the allowance is spent")));
    });
    assert!(!approximated, "only a tile that was drawn coarser or left out counts");
    assert_eq!(with_raster_budget(5, || allow_tile_work(|| 5)), (true, false));
    assert!(allow_tile_work(|| panic!("ordinary drawing needs no export scan")));
}

#[cfg(test)]
#[test]
fn nested_raster_patterns_reuse_only_a_matching_completed_tile() {
    use figcraft_color::{Color, Paint, PaintKind};
    use figcraft_doc::NodeKind;
    let mut doc = Document::new("tile allowance");
    let page = doc.first_page().unwrap();
    let id = doc.create(page, NodeKind::Rectangle, "tile", 0.0, 0.0, 128.0, 128.0).unwrap();
    doc.get_mut(id).unwrap().fills = vec![Paint::solid(Color::from_hex("F05050").unwrap())];
    let PaintKind::Pattern(pt) = Paint::pattern(id.0).kind else { panic!("pattern") };
    let other = doc.create(page, NodeKind::Rectangle, "other", 0.0, 0.0, 128.0, 128.0).unwrap();
    let PaintKind::Pattern(other) = Paint::pattern(other.0).kind else { panic!("pattern") };
    let draw = |time| cell_pixmap(&doc, &pt, 128.0, 128.0, 1.0, time, 0.0);
    let left_out = |pix: &Pixmap| pix.width() == 1 && pix.pixels().iter().all(|p| p.alpha() == 0);
    let cost = pt.cell(128.0, 128.0, 128.0, 128.0).unwrap().tiles.len() as u64;
    let (_, approximated) = with_raster_budget(cost, || {
        let original = draw(0.0).unwrap().0;
        assert_eq!(original.width(), 128);
        let coarse = draw(0.0).unwrap().0;
        assert_eq!(coarse.width(), 64);
        assert_eq!(coarse.pixels().first(), original.pixels().first());
        // Another frame, source or pattern level has no sample: the paint is left out.
        assert!(left_out(&draw(1.0).unwrap().0));
        assert!(left_out(&cell_pixmap(&doc, &other, 128.0, 128.0, 1.0, 0.0, 0.0).unwrap().0));
        assert_eq!(nested(|| Some(draw(0.0).unwrap().0.width())), Some(1));
    });
    assert!(approximated);
    let (pix, approximated) = with_raster_budget(0, || draw(0.0).unwrap().0);
    assert!(left_out(&pix) && approximated);
    // A copy of the document drawn in another state never reads the export's sample, nor replaces it.
    let (_, approximated) = with_raster_budget(cost, || {
        assert_eq!(draw(0.0).unwrap().0.width(), 128);
        assert!(left_out(&with_fresh_samples(|| draw(0.0)).unwrap().0));
        assert_eq!(draw(0.0).unwrap().0.width(), 64);
    });
    assert!(approximated);
}
