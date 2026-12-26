//! A clip's edge as the system's graphics apply it: a pixel the edge crosses takes its share of each
//! step drawn inside on its own (a fill, a shadow, a border), not of what they all come to. Two
//! layers that both cover such a pixel half leave a quarter of what is under them, not a half.

use tiny_skia::{Mask, Pixmap};

use crate::backdrop::Under;

/// The pixels a clip's edge crosses.
pub struct Cut<'a> {
    /// Where the clip's top-left pixel lies on the canvas.
    at: (i32, i32),
    /// Each one's place on the clip, and how much of it is inside.
    edge: Vec<(i32, i32, u8)>,
    /// The clip this one lies in.
    above: Option<&'a Cut<'a>>,
}

/// Where on the canvas the surface over `under` starts.
fn origin(mut under: Option<&Under>) -> (i32, i32) {
    let mut at = (0, 0);
    while let Some(u) = under {
        at = (at.0 + u.at.0, at.1 + u.at.1);
        under = u.below;
    }
    at
}

impl<'a> Cut<'a> {
    /// The edge of the clip `mask`, which lies at `at` on the surface over `under`, taken out of it:
    /// the mask then lets those pixels through whole.
    pub fn take(mask: &mut Mask, at: (i32, i32), under: Option<&Under>, above: Option<&'a Cut<'a>>) -> Self {
        let (x, y) = origin(under);
        let w = mask.width().max(1) as usize;
        let mut edge = Vec::new();
        for (row, y) in mask.data_mut().chunks_exact_mut(w).zip(0..) {
            for (k, x) in row.iter_mut().zip(0..).filter(|(k, _)| !matches!(**k, 0 | 255)) {
                edge.push((x, y, *k));
                *k = 255;
            }
        }
        Self { at: (x + at.0, y + at.1), edge, above }
    }

    /// `draw` on `pix`, the surface over `under`, as one step inside the clip.
    pub fn step(&self, pix: &mut Pixmap, under: Option<&Under>, draw: impl FnOnce(&mut Pixmap)) {
        let (ox, oy) = origin(under);
        let (w, h) = (i64::from(pix.width()), i64::from(pix.height()));
        let mut was: Vec<(usize, [u8; 4], u8)> = Vec::new();
        for cut in std::iter::successors(Some(self), |c| c.above) {
            let (dx, dy) = (i64::from(cut.at.0) - i64::from(ox), i64::from(cut.at.1) - i64::from(oy));
            let px = pix.data().as_chunks::<4>().0;
            was.extend(cut.edge.iter().filter_map(|(x, y, k)| {
                let (x, y) = (i64::from(*x) + dx, i64::from(*y) + dy);
                let i = (x >= 0 && y >= 0 && x < w && y < h).then_some((y * w + x) as usize)?;
                Some((i, *px.get(i)?, *k))
            }));
        }
        draw(pix);
        let px = pix.data_mut().as_chunks_mut::<4>().0;
        for (i, was, k) in was {
            if let Some(to) = px.get_mut(i) {
                let k = u32::from(k);
                *to = std::array::from_fn(|c| ((u32::from(was[c]) * (255 - k) + u32::from(to[c]) * k + 127) / 255) as u8);
            }
        }
    }
}
