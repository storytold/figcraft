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
/// `size` in local units), blended with the shader's blend mode, within the layer's own coverage:
/// each pixel keeps its alpha (a translucent fill stays as translucent, an antialiased edge as
/// soft) and only its colour changes.
pub fn shader(layer: &mut Pixmap, s: &Shader, xf: Affine, size: (f64, f64)) {
    let Some(p) = pattern(layer, s, xf, size) else { return };
    // The pattern blends over the layer's colours as if they were opaque, then each pixel goes
    // back to its own coverage (source-atop): drawn straight over it, an opaque pattern would turn
    // a 50% pixel 75% opaque.
    let Some(mut opaque) = Pixmap::new(layer.width(), layer.height()) else { return };
    for (o, l) in opaque.data_mut().chunks_exact_mut(4).zip(layer.data().chunks_exact(4)) {
        let a = u32::from(l[3]);
        if a == 0 {
            continue;
        }
        let straight = |c: u8| ((u32::from(c) * 255 + a / 2) / a).min(255) as u8;
        o.copy_from_slice(&[straight(l[0]), straight(l[1]), straight(l[2]), 255]);
    }
    crate::paint::composite(&mut opaque, (0, 0), &p, 1.0, s.blend);
    for (l, o) in layer.data_mut().chunks_exact_mut(4).zip(opaque.data().chunks_exact(4)) {
        let a = u32::from(l[3]);
        if a == 0 {
            continue;
        }
        // `o` is opaque: its colour is straight, and goes back premultiplied by the layer's alpha.
        let premul = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
        l[0] = premul(o[0]);
        l[1] = premul(o[1]);
        l[2] = premul(o[2]);
    }
}

/// `s`'s pattern (with the colours' own opacity) on the pixels `layer` covers (see [`shader`]),
/// to blend over the layer's colours; `None` when it draws nothing.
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
            if src.get(i + 3).is_none_or(|a| *a == 0) {
                continue;
            }
            let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let (u, v) = (a * px + c * py + e, b * px + d * py + f);
            let t = value(s.pattern, u, v) as f32;
            let mix = |p: f32, q: f32| p + (q - p) * t;
            let al = mix(c1.a, c2.a);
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
