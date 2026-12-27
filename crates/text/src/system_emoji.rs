//! Emoji as the system's own text drawing (Core Text) places them, for text that came from an app
//! that draws with it ([`TextData::system_text`](figcraft_doc::TextData::system_text)): larger than
//! their size below 24 px, and lower than the font says. Measured on what those public frameworks
//! answer and draw for Apple Color Emoji, not read from any code; its tables say none of this.

use std::sync::Arc;

use figcraft_geom::{Affine, Point};

use crate::color::ColorBitmap;
use crate::fontdb::Face;
use crate::layout::Glyph;

impl Glyph {
    /// The picture the system draws a colour glyph from, as the font holds it, and where in device
    /// pixels it draws it (`xf`: layout to device): the smallest one no smaller than the glyph,
    /// from a whole pixel. `None` where that isn't known: text that is turned, mirrored, stretched
    /// or on a path.
    pub fn pixel_picture(&self, xf: Affine) -> Option<(Arc<ColorBitmap>, Affine)> {
        let [a, b, c, d, ..] = xf.as_coeffs();
        let upright = b == 0.0 && c == 0.0 && a > 0.0 && (a - d).abs() < 1e-9 * a;
        let px = self.size * a;
        if !upright || self.warp != Affine::IDENTITY || !(px.is_finite() && px > 0.0) {
            return None;
        }
        let held = self.face.color_strike(self.gid, px - HAIR)?;
        let s = px / held.em;
        let at = xf * Point::new(self.x, self.y);
        let at = (at.x + held.left * s, at.y + held.top * s);
        (at.0.is_finite() && at.1.is_finite()).then(|| (held, Affine::translate(at) * Affine::scale(s)))
    }
}

/// Rounding slack.
const HAIR: f64 = 1e-6;

/// Advances at whole sizes from 1 to 29 px (whole pixels themselves); from there on the size.
const ADVANCES: [f64; 29] = [
    1.0, 3.0, 4.0, 5.0, 6.0, 8.0, 9.0, 11.0, 12.0, 13.0, 15.0, 16.0, 17.0, 19.0, 20.0, 21.0, 22.0, 22.0, 23.0, 23.0, 23.0, 24.0, 24.0, 25.0, 26.0,
    26.0, 27.0, 28.0, 29.0,
];

/// How the system draws an emoji of a size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SystemEmoji {
    /// The side of the picture.
    pub em: f64,
    /// How far the picture reaches below the baseline.
    pub drop: f64,
    pub advance: f64,
    /// How far right of its start the picture stands.
    pub inset: f64,
}

impl SystemEmoji {
    /// For `size` px in `face`, or None when that isn't the system's emoji font.
    pub(crate) fn of(face: &Face, size: f64) -> Option<Self> {
        (face.family == "Apple Color Emoji" && size > 0.0).then(|| Self::at(size))
    }

    fn at(size: f64) -> Self {
        let em = emoji_em(size);
        let drop = if size <= 16.0 {
            size / 4.0
        } else if size < 24.0 {
            6.0 - size / 8.0
        } else {
            size / 8.0
        };
        let whole = |i: f64| ADVANCES.get((i as usize).saturating_sub(1)).copied().unwrap_or(i);
        let (lo, hi) = (size.floor(), size.ceil());
        let advance = if size <= 1.0 { em } else { whole(lo) + (whole(hi) - whole(lo)) * (size - lo) };
        let inset = if size <= 16.0 {
            0.46 * size / 16.0
        } else if size < 22.0 {
            0.46 - 0.115 * (size - 16.0) / 6.0
        } else {
            (0.345 * (29.0 - size) / 7.0).max(0.0)
        };
        Self { em, drop, advance, inset }
    }
}

/// The side of the system's emoji of `size` px: a quarter more than the size up to 16 px, coming
/// back to it at 24.
pub fn emoji_em(size: f64) -> f64 {
    if size <= 16.0 {
        size * 1.25
    } else if size < 24.0 {
        12.0 + size / 2.0
    } else {
        size
    }
}
