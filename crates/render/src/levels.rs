//! Blending with the rounding of the system's graphics (Core Graphics into an 8-bit bitmap), for
//! pages it draws ([`figcraft_doc::Document::system_drawing`]). tiny-skia rounds every step of a
//! blend up, so a stack of translucent paints comes out a level or more too light. Measured on
//! what the public framework draws over random pixels: a colour is premultiplied to the nearest
//! level, then takes its share of an edge pixel to the nearest level, then blends, again to the
//! nearest level.

use tiny_skia::{BlendMode, Color, Mask, Pixmap};

/// `v / 255` to the nearest whole number.
fn share(v: u32) -> u32 {
    (v + 127) / 255
}

/// Whether [`onto`] and [`fill`] draw `mode`.
fn draws(mode: BlendMode) -> bool {
    matches!(mode, BlendMode::SourceOver | BlendMode::Multiply | BlendMode::Screen | BlendMode::DestinationOut)
}

/// `s` over `d` by `mode`, both premultiplied.
fn blended(d: [u8; 4], s: [u8; 4], mode: BlendMode) -> [u8; 4] {
    let (sa, da) = (u32::from(s[3]), u32::from(d[3]));
    std::array::from_fn(|i| {
        let (s, d) = (u32::from(s[i]), u32::from(d[i]));
        let v = match mode {
            BlendMode::Multiply if i < 3 => share(s * (255 - da) + d * (255 - sa) + s * d),
            BlendMode::Screen => share((s + d) * 255 - s * d),
            BlendMode::DestinationOut => share(d * (255 - sa)),
            _ => s + share(d * (255 - sa)),
        };
        v.min(255) as u8
    })
}

/// Blends `src` at `opacity` onto `dst`, its top-left at `at`, by `mode`; false, with nothing
/// drawn, for a mode that has no rounding of its own here.
pub(crate) fn onto(dst: &mut Pixmap, at: (i32, i32), src: &Pixmap, opacity: f32, mode: BlendMode) -> bool {
    if !draws(mode) {
        return false;
    }
    let opacity = if opacity.is_finite() { opacity.clamp(0.0, 1.0) } else { 0.0 };
    crate::fx::overlap_rows(dst, at, src, |to, from, _, _| {
        for (d, s) in to.as_chunks_mut::<4>().0.iter_mut().zip(from.as_chunks::<4>().0) {
            if s[3] == 0 {
                continue;
            }
            let s = if opacity < 1.0 { s.map(|v| (f32::from(v) * opacity).round() as u8) } else { *s };
            *d = blended(*d, s, mode);
        }
    });
    true
}

/// `color` premultiplied, as the system rounds it.
fn premultiplied(color: Color) -> [u8; 4] {
    // A hair more: a half is a half however it was worked out.
    let level = |v: f32| (f64::from(v) * f64::from(color.alpha()) * 255.0 + 0.5 + 1e-4).min(255.0) as u8;
    [level(color.red()), level(color.green()), level(color.blue()), (f64::from(color.alpha()) * 255.0 + 0.5 + 1e-4).min(255.0) as u8]
}

/// Fills what `edges` cover, its top-left at `at`, with `color`; false as for [`onto`].
pub(crate) fn fill(dst: &mut Pixmap, at: (i32, i32), edges: &Mask, color: Color, mode: BlendMode) -> bool {
    if !draws(mode) {
        return false;
    }
    let s = premultiplied(color);
    let (w, dw, dh) = (edges.width() as usize, dst.width() as usize, dst.height() as usize);
    let pixels = dst.data_mut().as_chunks_mut::<4>().0;
    for (row, y) in edges.data().chunks_exact(w).zip(i64::from(at.1)..) {
        let Some(line) = usize::try_from(y).ok().filter(|y| *y < dh).and_then(|y| pixels.get_mut(y * dw..(y + 1) * dw)) else { continue };
        let (skip, start) = (usize::try_from(-at.0).unwrap_or(0), usize::try_from(at.0).unwrap_or(0));
        for (d, c) in line.iter_mut().skip(start).zip(row.iter().skip(skip)) {
            let c = u32::from(*c);
            if c == 0 {
                continue;
            }
            *d = blended(*d, s.map(|v| share(u32::from(v) * c) as u8), mode);
        }
    }
    true
}

/// Cuts `p` to `edges`, of its own size.
pub(crate) fn cut(p: &mut Pixmap, edges: &Mask) {
    for (px, c) in p.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(edges.data()) {
        if *c < 255 {
            *px = px.map(|v| share(u32::from(v) * u32::from(*c)) as u8);
        }
    }
}
