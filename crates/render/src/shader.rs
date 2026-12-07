//! Shader effect: a generated pattern over the layer's pixels, between two colours.
//!
//! The pattern is a smooth value from 0 to 1 at every point of the layer's own coordinates, worked
//! out from that point alone: it stays put when the canvas pans or renders in pieces, moves, turns
//! and scales with the layer, and every export draws the same pattern.

use figcraft_doc::{Shader, ShaderPattern};
use figcraft_geom::Affine;
use std::f64::consts::TAU;
use tiny_skia::Pixmap;

/// Draw `s`'s pattern over the pixels of `layer` (local → layer pixels `xf`, the layer's box
/// `size` in local units), each pixel of the pattern at the alpha of the pixel under it, blended
/// with the shader's blend mode.
pub fn shader(layer: &mut Pixmap, s: &Shader, xf: Affine, size: (f64, f64)) {
    if let Some(p) = pattern(layer, s, xf, size) {
        crate::paint::composite(layer, (0, 0), &p, 1.0, s.blend);
    }
}

/// `s`'s pattern for the pixels of `layer` (see [`shader`]), to draw over it with the shader's
/// blend mode; `None` when it draws nothing.
pub fn pattern(layer: &Pixmap, s: &Shader, xf: Affine, size: (f64, f64)) -> Option<Pixmap> {
    let s = s.sanitized();
    if s.color.a <= 0.0 && s.secondary.a <= 0.0 {
        return None;
    }
    // Layer pixels → local units, about the layer's centre, turned back by the shader's angle and
    // in periods of the pattern: one period is one unit.
    let (w0, h0) = size;
    let centre = (if w0.is_finite() { w0 / 2.0 } else { 0.0 }, if h0.is_finite() { h0 / 2.0 } else { 0.0 });
    let m = Affine::scale(1.0 / s.scale) * Affine::rotate(-s.angle.to_radians()) * Affine::translate((-centre.0, -centre.1)) * xf.inverse();
    let [a, b, c, d, e, f] = m.as_coeffs();
    if ![a, b, c, d, e, f].iter().all(|v| v.is_finite()) {
        return None;
    }
    let (w, h) = (layer.width(), layer.height());
    let mut out = Pixmap::new(w, h)?;
    let (c1, c2) = (s.color, s.secondary);
    let src = layer.data();
    let dst = out.data_mut();
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let la = f32::from(src.get(i + 3).copied().unwrap_or(0)) / 255.0;
            if la <= 0.0 {
                continue;
            }
            let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let (u, v) = (a * px + c * py + e, b * px + d * py + f);
            let t = value(s.pattern, u, v) as f32;
            let mix = |p: f32, q: f32| p + (q - p) * t;
            let al = mix(c1.a, c2.a) * la;
            if al <= 0.0 {
                continue;
            }
            // Premultiplied, as the layer is.
            let q = |v: f32| (v * al * 255.0).round().clamp(0.0, 255.0) as u8;
            if let Some(px) = dst.get_mut(i..i + 4) {
                px.copy_from_slice(&[q(mix(c1.r, c2.r)), q(mix(c1.g, c2.g)), q(mix(c1.b, c2.b)), (al * 255.0).round().clamp(0.0, 255.0) as u8]);
            }
        }
    }
    Some(out)
}

/// The pattern's value (0–1) at `(u, v)`: a point about the layer's centre, turned by the shader's
/// angle, in periods.
pub fn value(pattern: ShaderPattern, u: f64, v: f64) -> f64 {
    let wave = |x: f64| 0.5 + 0.5 * (TAU * x).sin();
    let r = u.hypot(v);
    let t = match pattern {
        ShaderPattern::Waves => wave(u),
        ShaderPattern::Rings => wave(r),
        // Three arms, winding one period outwards per turn.
        ShaderPattern::Swirl => wave(r + 3.0 * v.atan2(u) / TAU),
        ShaderPattern::Plasma => {
            let sum = (TAU * u).sin() + (TAU * v).sin() + (TAU * (u + v) * std::f64::consts::FRAC_1_SQRT_2).sin() + (TAU * r * 0.75).sin();
            0.5 + 0.125 * sum
        }
    };
    if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 }
}
