//! The blend modes that take the hue, saturation or luminosity of one colour and the rest of the
//! other (Hue, Saturation, Color, Luminosity), as the W3C compositing formulas have them.
//!
//! tiny-skia has them too, but where a grey comes out a rounding error brighter than white it
//! divides nothing by nothing, and the pixel turns black: a near-white luminosity fill, premultiplied
//! in bytes, does along its edges and over a white backdrop.

use tiny_skia::{BlendMode, Pixmap};

type Rgb = [f32; 3];

/// Whether `mode` is one of these.
pub(crate) fn has(mode: BlendMode) -> bool {
    matches!(mode, BlendMode::Hue | BlendMode::Saturation | BlendMode::Color | BlendMode::Luminosity)
}

/// Blend `src` at `opacity` onto `dst`, its top-left at `at`, by `mode`, one that [`has`] holds for.
pub(crate) fn blend(dst: &mut Pixmap, at: (i32, i32), src: &Pixmap, opacity: f32, mode: BlendMode) {
    let opacity = if opacity.is_finite() { opacity.clamp(0.0, 1.0) } else { 0.0 };
    crate::fx::overlap_rows(dst, at, src, |to, from, _, _| {
        for (d, s) in to.as_chunks_mut::<4>().0.iter_mut().zip(from.as_chunks::<4>().0) {
            let share = |v: u8| f32::from(v) / 255.0;
            let (source, backdrop) = (s.map(|v| share(v) * opacity), d.map(share));
            let ([sr, sg, sb, sa], [dr, dg, db, da]) = (source, backdrop);
            if sa <= 0.0 {
                continue;
            }
            // Both at the alpha they have together, so nothing divides by one.
            let (over, under) = ([sr * da, sg * da, sb * da], [dr * sa, dg * sa, db * sa]);
            let mixed = match mode {
                BlendMode::Hue => with_luminosity(with_saturation(over, saturation(under)), luminosity(under), sa * da),
                BlendMode::Saturation => with_luminosity(with_saturation(under, saturation(over)), luminosity(under), sa * da),
                BlendMode::Color => with_luminosity(over, luminosity(under), sa * da),
                _ => with_luminosity(under, luminosity(over), sa * da),
            };
            for i in 0..3 {
                let v = source[i] * (1.0 - da) + backdrop[i] * (1.0 - sa) + mixed[i];
                d[i] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
            d[3] = ((sa + da - sa * da).clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    });
}

fn luminosity([r, g, b]: Rgb) -> f32 {
    0.3 * r + 0.59 * g + 0.11 * b
}

fn saturation(c: Rgb) -> f32 {
    most(c) - least(c)
}

fn most([r, g, b]: Rgb) -> f32 {
    r.max(g).max(b)
}

fn least([r, g, b]: Rgb) -> f32 {
    r.min(g).min(b)
}

/// `c` with the luminosity `l`, brought back within 0 and `alpha` round it.
fn with_luminosity(c: Rgb, l: f32, alpha: f32) -> Rgb {
    let l = l.min(alpha);
    let by = l - luminosity(c);
    let c = c.map(|v| v + by);
    let (low, high) = (least(c), most(c));
    // A grey is at `l` itself, within both.
    if high - low <= f32::EPSILON {
        return [l; 3];
    }
    let below = if low < 0.0 { l / (l - low) } else { 1.0 };
    let above = if high > alpha { (alpha - l) / (high - l) } else { 1.0 };
    c.map(|v| l + (v - l) * below.min(above))
}

/// `c` with the saturation `s`; a grey has none to stretch.
fn with_saturation(c: Rgb, s: f32) -> Rgb {
    let (low, range) = (least(c), saturation(c));
    if range > 0.0 { c.map(|v| (v - low) * s / range) } else { [0.0; 3] }
}
