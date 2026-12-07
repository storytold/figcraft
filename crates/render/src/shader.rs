//! Shader effect: a generated pattern over the layer's pixels, between two colours.
//!
//! The pattern is a smooth value from 0 to 1 at every point of the layer's own coordinates, worked
//! out from that point alone: it stays put when the canvas pans or renders in pieces, moves, turns
//! and scales with the layer, and every export draws the same pattern.

use figcraft_doc::{Shader, ShaderPattern};
use figcraft_geom::Affine;
use std::f64::consts::TAU;
use tiny_skia::Pixmap;

/// Rows of the layer the shader works on at once: its two scratch strips stay small (16 MiB at
/// most, for the widest layer there is) however tall the layer is.
const BAND_ROWS: u32 = 128;

/// Draw `s`'s pattern over the pixels of `layer` (local → layer pixels `xf`, the layer's box
/// `size` in local units), blended with the shader's blend mode, within the layer's own coverage:
/// each pixel keeps its alpha (a translucent fill stays as translucent, an antialiased edge as
/// soft) and only its colour changes. Left out when the layer budget has no room for its strips.
pub fn shader(layer: &mut Pixmap, s: &Shader, xf: Affine, size: (f64, f64)) {
    let s = s.sanitized();
    if s.color.a <= 0.0 && s.secondary.a <= 0.0 {
        return;
    }
    // Layer pixels → local units, about the layer's centre, turned back by the shader's angle and
    // in periods of the pattern: one period is one unit.
    let (w0, h0) = size;
    let centre = (if w0.is_finite() { w0 / 2.0 } else { 0.0 }, if h0.is_finite() { h0 / 2.0 } else { 0.0 });
    let m = Affine::scale(1.0 / s.scale) * Affine::rotate(-s.angle.to_radians()) * Affine::translate((-centre.0, -centre.1)) * xf.inverse();
    let coeffs = m.as_coeffs();
    if !coeffs.iter().all(|v| v.is_finite()) {
        return;
    }
    let (w, h) = (layer.width(), layer.height());
    let rows = BAND_ROWS.min(h).max(1);
    // The pattern blends over the layer's colours as if they were opaque, then each pixel goes
    // back to its own coverage (source-atop): drawn straight over it, an opaque pattern would turn
    // a 50% pixel 75% opaque. Both strips count against the layer budget.
    let Some(_held) = crate::layer_budget::Held::take(w, rows, 2) else { return };
    let (Some(mut pattern), Some(mut opaque)) = (Pixmap::new(w, rows), Pixmap::new(w, rows)) else { return };
    let stride = w as usize * 4;
    for y0 in (0..h).step_by(rows as usize) {
        let band = rows.min(h - y0);
        let at = y0 as usize * stride;
        let len = band as usize * stride;
        let Some(src) = layer.data().get(at..at + len) else { return };
        pattern.fill(tiny_skia::Color::TRANSPARENT);
        opaque.fill(tiny_skia::Color::TRANSPARENT);
        paint_band(&s, coeffs, src, w, y0, pattern.data_mut());
        for (o, l) in opaque.data_mut().chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            let a = u32::from(l[3]);
            if a == 0 {
                continue;
            }
            let straight = |c: u8| ((u32::from(c) * 255 + a / 2) / a).min(255) as u8;
            o.copy_from_slice(&[straight(l[0]), straight(l[1]), straight(l[2]), 255]);
        }
        crate::paint::composite(&mut opaque, (0, 0), &pattern, 1.0, s.blend);
        let Some(dst) = layer.data_mut().get_mut(at..at + len) else { return };
        for (l, o) in dst.chunks_exact_mut(4).zip(opaque.data().chunks_exact(4)) {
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
}

/// The sanitised shader `s`'s pattern (with the colours' own opacity, premultiplied) into `dst`,
/// for the pixels that `src` covers: rows of the layer `w` pixels wide from row `y0`. `m` maps
/// layer pixels to pattern coordinates.
fn paint_band(s: &Shader, m: [f64; 6], src: &[u8], w: u32, y0: u32, dst: &mut [u8]) {
    let [a, b, c, d, e, f] = m;
    let (c1, c2) = (s.color, s.secondary);
    for (i, (px, l)) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)).enumerate() {
        if l[3] == 0 {
            continue;
        }
        let (x, y) = (i as u32 % w, y0 + i as u32 / w);
        let (cx, cy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
        let (u, v) = (a * cx + c * cy + e, b * cx + d * cy + f);
        let t = value(s.pattern, u, v) as f32;
        let mix = |p: f32, q: f32| p + (q - p) * t;
        let al = mix(c1.a, c2.a);
        if al <= 0.0 {
            continue;
        }
        let q = |v: f32| (v * al * 255.0).round().clamp(0.0, 255.0) as u8;
        px.copy_from_slice(&[q(mix(c1.r, c2.r)), q(mix(c1.g, c2.g)), q(mix(c1.b, c2.b)), (al * 255.0).round().clamp(0.0, 255.0) as u8]);
    }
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
