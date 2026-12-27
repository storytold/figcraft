//! Paints → tiny-skia shaders, in a node's local space (width × height box).

use std::sync::Arc;

use figcraft_color::{BlendMode, Color, Gradient, GradientKind, ImagePaint, ImageScaleMode, Paint, PaintKind};
use figcraft_doc::{Document, ImageData};
use tiny_skia::{FilterQuality, GradientStop, Pixmap, Point, Shader, SpreadMode, Transform};

pub fn ts_color(c: Color) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba(c.r, c.g, c.b, c.a).unwrap_or(tiny_skia::Color::BLACK)
}

pub fn ts_blend(b: BlendMode) -> tiny_skia::BlendMode {
    use tiny_skia::BlendMode as T;
    match b {
        BlendMode::PassThrough | BlendMode::Normal => T::SourceOver,
        BlendMode::Darken => T::Darken,
        BlendMode::Multiply => T::Multiply,
        // Plus darker has no tiny-skia mode and plus lighter's (`Plus`) adds the alphas too:
        // `composite` draws both (see [`own_blend`]); elsewhere the nearest one.
        BlendMode::PlusDarker => T::Multiply,
        BlendMode::ColorBurn => T::ColorBurn,
        BlendMode::Lighten => T::Lighten,
        BlendMode::Screen => T::Screen,
        BlendMode::PlusLighter => T::Plus,
        BlendMode::ColorDodge => T::ColorDodge,
        BlendMode::Overlay => T::Overlay,
        BlendMode::SoftLight => T::SoftLight,
        BlendMode::HardLight => T::HardLight,
        BlendMode::Difference => T::Difference,
        BlendMode::Exclusion => T::Exclusion,
        BlendMode::Hue => T::Hue,
        BlendMode::Saturation => T::Saturation,
        BlendMode::Color => T::Color,
        BlendMode::Luminosity => T::Luminosity,
    }
}

/// The blend modes [`composite`] draws itself rather than through a tiny-skia mode.
pub fn own_blend(b: BlendMode) -> bool {
    matches!(b, BlendMode::PlusDarker | BlendMode::PlusLighter)
}

/// Draw `src` (top-left at `at`) onto `dst` at `opacity`, blended by `blend`.
pub fn composite(dst: &mut Pixmap, at: (i32, i32), src: &Pixmap, opacity: f32, blend: BlendMode) {
    if blend == BlendMode::PlusDarker {
        crate::fx::plus_darker(dst, at, src, opacity);
    } else if blend == BlendMode::PlusLighter {
        crate::fx::plus_lighter(dst, at, src, opacity);
    } else {
        let paint = tiny_skia::PixmapPaint { opacity, blend_mode: ts_blend(blend), ..Default::default() };
        dst.draw_pixmap(at.0, at.1, src.as_ref(), &paint, Transform::identity(), None);
    }
}

fn stops(g: &Gradient, opacity: f32) -> Vec<GradientStop> {
    g.sorted_stops().into_iter().map(|s| GradientStop::new(s.position, ts_color(s.color.with_alpha(s.color.a * opacity)))).collect()
}

/// The unit-box → local mapping for a gradient's handles: maps (0,0)→from, (1,0)→to,
/// (0,1)→width (relative to from), in a w×h box.
fn handle_frame(g: &Gradient, w: f64, h: f64) -> Transform {
    let f = (g.from.0 * w, g.from.1 * h);
    let t = (g.to.0 * w, g.to.1 * h);
    let k = (g.width.0 * w, g.width.1 * h);
    Transform::from_row((t.0 - f.0) as f32, (t.1 - f.1) as f32, (k.0 - f.0) as f32, (k.1 - f.1) as f32, f.0 as f32, f.1 as f32)
}

/// The side a paint's unit box takes for a layer side `v`: a straight line's zero width (or
/// height) stands in as a sliver, so the box stays invertible. Canvas handles use the same, so a
/// handle shows where its stop paints (#2967).
pub fn paint_side(v: f64) -> f64 {
    v.max(1e-6)
}

/// What a paint needs beyond a shader: an owned pixmap backing an image/diamond pattern.
pub enum Prepared {
    Shader(Shader<'static>),
    Pattern { pixmap: Arc<Pixmap>, mode: SpreadMode, quality: FilterQuality, opacity: f32, transform: Transform },
}

impl Prepared {
    pub fn shader(&self) -> Shader<'_> {
        match self {
            Prepared::Shader(s) => s.clone(),
            Prepared::Pattern { pixmap, mode, quality, opacity, transform } => {
                tiny_skia::Pattern::new(pixmap.as_ref().as_ref(), *mode, *quality, *opacity, *transform)
            }
        }
    }
}

fn diamond_pixmap(g: &Gradient, opacity: f32) -> Option<Arc<Pixmap>> {
    const N: u32 = 256;
    let mut p = Pixmap::new(N, N)?;
    let half = f64::from(N) / 2.0;
    // Sorted once for the 65 536 samples below, not once per sample.
    let stops = g.sorted_stops();
    for (i, px) in p.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = ((i as u32 % N) as f64 + 0.5 - half) / half;
        let y = ((i as u32 / N) as f64 + 0.5 - half) / half;
        let t = (x.abs() + y.abs()) as f32;
        let c = figcraft_color::sample_sorted(&stops, t);
        let a = c.a * opacity;
        let q = |v: f32| (v * a * 255.0).round().clamp(0.0, 255.0) as u8;
        px.copy_from_slice(&[q(c.r), q(c.g), q(c.b), (a * 255.0).round().clamp(0.0, 255.0) as u8]);
    }
    Some(Arc::new(p))
}

/// Paint `paints` (bottom to top, each in its blend mode) over all of `pix`, as a layer with a
/// `w`×`h` box placed by `to_pixmap` (local units → pixels of `pix`) would paint them if its shape
/// covered `pix`: what anything taking that box and those fills, such as text, shows at each pixel.
/// False, leaving `pix` as it was, when `to_pixmap` can't be inverted.
pub fn fill_over(pix: &mut Pixmap, paints: &[Paint], w: f64, h: f64, to_pixmap: figcraft_geom::Affine, doc: &Document) -> bool {
    let ts = crate::draw::ts_transform(to_pixmap);
    let Some(inv) = ts.invert() else { return false };
    let (pw, ph) = (pix.width() as f32, pix.height() as f32);
    let mut corners = [Point::from_xy(0.0, 0.0), Point::from_xy(pw, 0.0), Point::from_xy(pw, ph), Point::from_xy(0.0, ph)];
    inv.map_points(&mut corners);
    let (x0, y0) = corners.iter().fold((f32::MAX, f32::MAX), |(x, y), p| (x.min(p.x), y.min(p.y)));
    let (x1, y1) = corners.iter().fold((f32::MIN, f32::MIN), |(x, y), p| (x.max(p.x), y.max(p.y)));
    let Some(rect) = tiny_skia::Rect::from_ltrb(x0, y0, x1, y1) else { return false };
    let scale = to_pixmap.determinant().abs().sqrt();
    for p in paints {
        if let Some(prepared) = prepare(p, w, h, scale, doc) {
            let paint = tiny_skia::Paint { shader: prepared.shader(), blend_mode: ts_blend(p.blend), ..Default::default() };
            pix.fill_rect(rect, &paint, ts, None);
        }
    }
    true
}

/// Build the shader for `paint` on a `w`×`h` local box shown at `scale` device pixels per unit
/// (the resolution pattern tiles are drawn at). Returns `None` when the paint draws nothing
/// (invisible, fully transparent, missing image or pattern source).
pub fn prepare(paint: &Paint, w: f64, h: f64, scale: f64, doc: &Document) -> Option<Prepared> {
    prepare_at(paint, w, h, scale, doc, (0.0, 0.0), false)
}

/// [`prepare`] `times.0` seconds into animated GIFs (0: their first frame), with a pattern
/// source's code shaders `times.1` seconds into theirs; on the canvas (`preview`) a large image
/// shown smaller than its pixels draws from a smaller copy (see [`still`]), and a pattern as the canvas
/// has it ([`crate::pattern::cell_pixmap`]).
pub fn prepare_at(paint: &Paint, w: f64, h: f64, scale: f64, doc: &Document, times: (f64, f64), preview: bool) -> Option<Prepared> {
    let (time, shader_time) = times;
    if !paint.visible || paint.opacity <= 0.0 {
        return None;
    }
    let op = paint.opacity.clamp(0.0, 1.0);
    match &paint.kind {
        PaintKind::Solid { color } => {
            let c = color.with_alpha(color.a * op);
            (c.a > 0.0).then(|| Prepared::Shader(Shader::SolidColor(ts_color(c))))
        }
        PaintKind::Gradient(g) => {
            let frame = handle_frame(g, paint_side(w), paint_side(h));
            let st = stops(g, op);
            let shader = match g.kind {
                GradientKind::Linear => {
                    tiny_skia::LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(1.0, 0.0), st, SpreadMode::Pad, frame)
                }
                GradientKind::Radial => {
                    tiny_skia::RadialGradient::new(Point::from_xy(0.0, 0.0), 0.0, Point::from_xy(0.0, 0.0), 1.0, st, SpreadMode::Pad, frame)
                }
                GradientKind::Angular => tiny_skia::SweepGradient::new(Point::from_xy(0.0, 0.0), 0.0, 360.0, st, SpreadMode::Pad, frame),
                GradientKind::Diamond => {
                    let pm = diamond_pixmap(g, op)?;
                    // Pattern pixel space (0..256) → unit square (-1..1) → handle frame.
                    let to_unit = Transform::from_row(2.0 / 256.0, 0.0, 0.0, 2.0 / 256.0, -1.0, -1.0);
                    return Some(Prepared::Pattern {
                        pixmap: pm,
                        mode: SpreadMode::Pad,
                        quality: FilterQuality::Bilinear,
                        opacity: 1.0,
                        transform: to_unit.post_concat(frame),
                    });
                }
            };
            shader.map(Prepared::Shader)
        }
        PaintKind::Image(img) => {
            let (hash, filters) = doc.rendered_image(img);
            let data = doc.images.get(hash);
            let moving = moving_frame(img, data, time, doc);
            let pm = match &moving {
                Some(f) => f.clone(),
                None => still(img, data, w, h, scale, doc, preview)?,
            };
            let (pw, ph) = (f64::from(pm.width()), f64::from(pm.height()));
            if img.scale_mode == ImageScaleMode::Tile {
                let transform = image_transform(img, pw, ph, w, h);
                return Some(Prepared::Pattern { pixmap: pm, mode: SpreadMode::Repeat, quality: FilterQuality::Bicubic, opacity: op, transform });
            }
            // A smaller copy goes where the image itself would.
            let (iw, ih) = crate::images::source_size(data, &pm);
            let transform = Transform::from_scale((iw / pw) as f32, (ih / ph) as f32).post_concat(image_transform(img, iw, ih, w, h));
            // An image covering the whole box fills it to its edges (a transparent border would
            // fade them where the image is scaled up).
            if covers_box(img, iw, ih, w, h) {
                return Some(Prepared::Pattern { pixmap: pm, mode: SpreadMode::Pad, quality: FilterQuality::Bicubic, opacity: op, transform });
            }
            // Fit/Crop: a transparent 1-px border so Pad spreads transparency, not edge pixels.
            // A GIF's later frames each show once per loop: not worth caching padded.
            let padded = match moving {
                Some(_) => Arc::new(crate::images::pad(&pm)?),
                None => crate::images::padded(hash, filters, doc.color_profile, &pm, preview)?,
            };
            let transform = Transform::from_translate(-1.0, -1.0).post_concat(transform);
            Some(Prepared::Pattern { pixmap: padded, mode: SpreadMode::Pad, quality: FilterQuality::Bicubic, opacity: op, transform })
        }
        PaintKind::Pattern(pt) => crate::pattern::prepare(doc, pt, w, h, scale, (time, shader_time), preview, op),
    }
}

/// The frame image paint `img` shows `time` seconds in, when its image moves (a GIF, a video).
fn moving_frame(img: &ImagePaint, data: Option<&ImageData>, time: f64, doc: &Document) -> Option<Arc<Pixmap>> {
    let (hash, filters) = doc.rendered_image(img);
    // Only the presenter moves videos on (at 0 they show their first frame, no decoder needed).
    let moves = time > 0.0 || img.video.playhead.is_some();
    let time = if moves { crate::images::video_at(img, data, time).map_or(time, |(at, _)| at) } else { time };
    crate::images::frame_at(hash, data, filters, doc.color_profile, time)
}

/// The image of image paint `img` itself, however small it shows, and where it lies in a `w` × `h`
/// box (its pixels → the box). `None` for tiles, and where that place isn't one the caller `takes`,
/// before the image is read if its size is known.
pub(crate) fn whole_image(
    img: &ImagePaint,
    (w, h): (f64, f64),
    time: f64,
    doc: &Document,
    takes: impl FnOnce(Transform) -> bool,
) -> Option<(Arc<Pixmap>, Transform)> {
    if img.scale_mode == ImageScaleMode::Tile {
        return None;
    }
    let (hash, filters) = doc.rendered_image(img);
    let data = doc.images.get(hash);
    let size = data.map(|d| (f64::from(d.width), f64::from(d.height))).filter(|(iw, ih)| *iw > 0.0 && *ih > 0.0);
    if size.is_some_and(|(iw, ih)| !takes(image_transform(img, iw, ih, w, h))) {
        return None;
    }
    let pm = moving_frame(img, data, time, doc).or_else(|| crate::images::get(hash, data, filters, doc.color_profile))?;
    let (pw, ph) = (f64::from(pm.width()), f64::from(pm.height()));
    let (iw, ih) = crate::images::source_size(data, &pm);
    let transform = Transform::from_scale((iw / pw) as f32, (ih / ph) as f32).post_concat(image_transform(img, iw, ih, w, h));
    Some((pm, transform))
}

/// The pixmap image paint `img` draws in a `w` × `h` box at `scale` device pixels per unit: on the
/// canvas (`preview`) a copy no larger than the image shows ([`crate::images::shown`]), else the
/// image itself, scaled down where it shows at half its size or less ([`crate::images::filtered`]).
/// Tiles keep the image: their size is in its pixels.
/// shortcut: tiles shown much smaller can still alias; scale their transform with the copy if that turns up.
fn still(img: &ImagePaint, data: Option<&ImageData>, w: f64, h: f64, scale: f64, doc: &Document, preview: bool) -> Option<Arc<Pixmap>> {
    let (hash, filters) = doc.rendered_image(img);
    let (iw, ih) = data.map_or((0, 0), |d| (d.width, d.height));
    if img.scale_mode != ImageScaleMode::Tile && iw > 0 && ih > 0 {
        let t = image_transform(img, f64::from(iw), f64::from(ih), w, h);
        // `scale` is the layer's largest stretch, so the product bounds what any direction shows.
        let stretch = max_stretch(t.sx.into(), t.ky.into(), t.kx.into(), t.sy.into());
        let side = scale * stretch * f64::from(iw.max(ih));
        let pick = if preview { crate::images::shown } else { crate::images::filtered };
        return pick(hash, data, filters, doc.color_profile, side);
    }
    crate::images::get(hash, data, filters, doc.color_profile)
}

/// The most the linear map `[a c; b d]` stretches any direction (its largest singular value): the
/// scale for uniform scaling and rotation, the longer axis for a squeeze.
pub(crate) fn max_stretch(a: f64, b: f64, c: f64, d: f64) -> f64 {
    let sum = a * a + b * b + c * c + d * d;
    let det = a * d - b * c;
    ((sum + (sum * sum - 4.0 * det * det).max(0.0).sqrt()) / 2.0).sqrt()
}

/// Whether image paint `img` paints its whole `w` × `h` box opaque: an image without transparent
/// pixels that covers the box (or tiles it).
/// Exact, also on the canvas: the image is looked at in full once ([`crate::images::opaque`]),
/// and after that its opacity and size are remembered.
pub(crate) fn fills_box_opaque(doc: &Document, img: &ImagePaint, w: f64, h: f64) -> bool {
    // Once the image has been looked at in full, its opacity and size are all this needs: asking
    // for the full image again decoded it again whenever the cache had let it go, and the full
    // image took room in the cache from the copies the canvas draws.
    let (hash, filters) = doc.rendered_image(img);
    if let Some((opaque, iw, ih)) = crate::images::known_opaque(hash) {
        return opaque && (img.scale_mode == ImageScaleMode::Tile || covers_box(img, f64::from(iw), f64::from(ih), w, h));
    }
    let Some(pm) = crate::images::get(hash, doc.images.get(hash), filters, doc.color_profile) else { return false };
    (img.scale_mode == ImageScaleMode::Tile || covers_box(img, f64::from(pm.width()), f64::from(pm.height()), w, h))
        && crate::images::opaque(hash, &pm)
}

/// Whether an image paint covers its whole `w` × `h` box: Fill always, Crop when its frame does.
pub(crate) fn covers_box(img: &ImagePaint, iw: f64, ih: f64, w: f64, h: f64) -> bool {
    match img.scale_mode {
        ImageScaleMode::Fill => true,
        ImageScaleMode::Crop => {
            let m = img.effective_crop(iw, ih, w, h);
            let (x0, y0, x1, y1) = ImagePaint::crop_rect(m);
            m[1] == 0.0 && m[2] == 0.0 && x0.min(x1) <= 0.0 && y0.min(y1) <= 0.0 && x0.max(x1) >= 1.0 && y0.max(y1) >= 1.0
        }
        ImageScaleMode::Fit | ImageScaleMode::Tile => false,
    }
}

/// Mapping from image pixels to the node's local box for each scale mode.
pub fn image_transform(img: &ImagePaint, iw: f64, ih: f64, w: f64, h: f64) -> Transform {
    let iw = iw.max(1.0);
    let ih = ih.max(1.0);
    let rot = img.rotation.rem_euclid(4);
    let (rw, rh) = if rot % 2 == 1 { (ih, iw) } else { (iw, ih) };
    // Rotation about the image centre, then translate so the rotated image's box starts at 0.
    let rot_t = Transform::from_translate(-(iw / 2.0) as f32, -(ih / 2.0) as f32)
        .post_rotate(90.0 * rot as f32)
        .post_translate((rw / 2.0) as f32, (rh / 2.0) as f32);
    let fitted = match img.scale_mode {
        ImageScaleMode::Fill => {
            let s = (w / rw).max(h / rh);
            Transform::from_scale(s as f32, s as f32).post_translate(((w - rw * s) / 2.0) as f32, ((h - rh * s) / 2.0) as f32)
        }
        ImageScaleMode::Fit => {
            let s = (w / rw).min(h / rh);
            Transform::from_scale(s as f32, s as f32).post_translate(((w - rw * s) / 2.0) as f32, ((h - rh * s) / 2.0) as f32)
        }
        ImageScaleMode::Tile => {
            let s = if img.scale.is_finite() && img.scale > 0.0 { img.scale } else { 1.0 };
            // The grid's own placement in the node; one that can't be inverted leaves it upright.
            let [a, b, c, d, e, f] = img.tile_transform;
            let placed = Transform::from_row(a as f32, b as f32, c as f32, d as f32, e as f32, f as f32);
            let placed = if img.tile_transform.iter().all(|v| v.is_finite()) && placed.invert().is_some() { placed } else { Transform::identity() };
            Transform::from_scale(s as f32, s as f32).post_concat(placed)
        }
        ImageScaleMode::Crop => {
            // crop = unit box → image uv (a, b, c, d, e, f). Inverse maps uv → unit box.
            let m = img.effective_crop(iw, ih, w, h);
            let uv_to_unit =
                Transform::from_row(m[0] as f32, m[1] as f32, m[2] as f32, m[3] as f32, m[4] as f32, m[5] as f32).invert().unwrap_or_default();
            Transform::from_scale((1.0 / rw) as f32, (1.0 / rh) as f32).post_concat(uv_to_unit).post_scale(w as f32, h as f32)
        }
    };
    rot_t.post_concat(fitted)
}
