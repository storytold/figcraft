//! Image pixels for picking: a click selects an image fill only where its pixels show (#2564).

use figcraft_color::{ImagePaint, ImageScaleMode};
use figcraft_doc::{Document, Node};
use figcraft_geom::Point;

/// Whether `paint` of `n` has a pixel with some alpha at local point `lp`; `None` when the image can't be decoded or its transform can't be inverted.
pub fn coverage(doc: &Document, paint: &ImagePaint, n: &Node, lp: Point) -> Option<bool> {
    let pm = figcraft_render::images::get(&paint.image, doc.images.get(&paint.image), &paint.filters, doc.color_profile)?;
    let (iw, ih) = (f64::from(pm.width()), f64::from(pm.height()));
    let inv = figcraft_render::paint::image_transform(paint, iw, ih, n.width, n.height).invert()?;
    let (x, y) = (lp.x as f32, lp.y as f32);
    let (mut u, mut v) = (inv.sx * x + inv.kx * y + inv.tx, inv.ky * x + inv.sy * y + inv.ty);
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    if paint.scale_mode == ImageScaleMode::Tile {
        (u, v) = (u.rem_euclid(w), v.rem_euclid(h));
    }
    Some((0.0..w).contains(&u) && (0.0..h).contains(&v) && pm.pixel(u as u32, v as u32).is_some_and(|c| c.alpha() > 0))
}
