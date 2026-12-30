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

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    /// The sources of the patterns being drawn now, outermost first.
    static ACTIVE: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Run `f` one pattern level deeper; `None` past [`MAX_DEPTH`].
pub fn nested<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    let d = DEPTH.with(Cell::get);
    if d >= MAX_DEPTH {
        return None;
    }
    struct RestoreDepth(u32);
    impl Drop for RestoreDepth {
        fn drop(&mut self) {
            DEPTH.with(|c| c.set(self.0));
        }
    }
    let _restore = RestoreDepth(d);
    DEPTH.with(|c| c.set(d + 1));
    f()
}

/// Draw one pattern source. Raster and vector exports share the active stack.
pub fn nested_source<T>(source: u64, f: impl FnOnce() -> Option<T>) -> Option<T> {
    struct PopSource;
    impl Drop for PopSource {
        fn drop(&mut self) {
            ACTIVE.with(|a| a.borrow_mut().pop());
        }
    }
    if ACTIVE.with(|a| a.borrow().contains(&source)) {
        return None;
    }
    ACTIVE.with(|a| a.borrow_mut().push(source));
    let _pop = PopSource;
    nested(f)
}

#[cfg(test)]
#[test]
fn source_and_depth_are_restored_after_an_unwind() {
    // A source already being drawn draws nothing; a different one nests (checked outside the
    // unwind below, where a failed assertion would count as the unwind).
    assert_eq!(nested_source(1, || Some(nested_source(1, || Some(())).is_none())), Some(true));
    assert_eq!(nested_source(1, || nested_source(2, || Some(()))), Some(()));
    let failed: std::thread::Result<Option<()>> = std::panic::catch_unwind(|| nested_source(1, || std::panic::resume_unwind(Box::new(()))));
    assert!(failed.is_err());
    assert_eq!(DEPTH.with(Cell::get), 0);
    assert!(ACTIVE.with(|a| a.borrow().is_empty()));
    assert_eq!(nested_source(1, || Some(2)), Some(2));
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
    // A source that is already being drawn would draw itself again to the depth limit, at every
    // level: its cycle is cut at the first repeat instead.
    if ACTIVE.with(|a| a.borrow().contains(&pt.source)) {
        return None;
    }
    let src = doc.node(NodeId(pt.source)).filter(|n| !n.is_page())?;
    let cell = pt.cell(src.width, src.height, w, h)?;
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
    nested_source(pt.source, || {
        for (tx, ty) in &cell.tiles {
            let xf = Affine::scale_non_uniform(kx, ky) * Affine::translate((*tx, *ty)) * Affine::scale(cell.scale) * unrotated;
            draw_node(&ctx, &mut pix, src.id, xf, depth);
        }
        Some(())
    })?;
    Some((pix, cell, (kx, ky)))
}

/// The shader for pattern `pt` on a `w`×`h` box shown at `scale` device pixels per unit.
pub fn prepare(doc: &Document, pt: &PatternPaint, w: f64, h: f64, scale: f64, time: f64, shader_time: f64, opacity: f32) -> Option<Prepared> {
    let (pix, cell, (kx, ky)) = cell_pixmap(doc, pt, w, h, scale, time, shader_time)?;
    let transform = Transform::from_row((1.0 / kx) as f32, 0.0, 0.0, (1.0 / ky) as f32, cell.origin.0 as f32, cell.origin.1 as f32);
    Some(Prepared::Pattern { pixmap: Arc::new(pix), mode: SpreadMode::Repeat, quality: FilterQuality::Bilinear, opacity, transform })
}
