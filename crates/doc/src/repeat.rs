//! Repeat transforms: a group drawing its layers again around a circle or along a line, kept as a
//! setting on the group (its layers stay the only real ones) until it is applied.

use std::cell::Cell;
use std::f64::consts::TAU;

use figcraft_geom::{Affine, Rect, Vec2};
use serde::{Deserialize, Serialize};

use crate::{Node, NodeKind};

/// How a group's copies are laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum RepeatKind {
    /// Around a circle, each copy turned with it, clockwise from the group's own place on top.
    #[default]
    Radial,
    /// Left to right in a row.
    Horizontal,
    /// Top to bottom in a column.
    Vertical,
}

impl RepeatKind {
    pub const ALL: [RepeatKind; 3] = [RepeatKind::Radial, RepeatKind::Horizontal, RepeatKind::Vertical];
    pub fn id(self) -> &'static str {
        match self {
            RepeatKind::Radial => "radial",
            RepeatKind::Horizontal => "horizontal",
            RepeatKind::Vertical => "vertical",
        }
    }
}

/// A group's repeat: its layers drawn `count` times in all, the group's own place first.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Repeat {
    #[serde(default)]
    pub kind: RepeatKind,
    pub count: u32,
    /// In a row or column: the gap from one copy's box to the next (negative overlaps them).
    /// Around a circle: the distance from the circle's centre to the centre of each copy.
    #[serde(default)]
    pub offset: f64,
}

impl Repeat {
    /// The most copies one group draws.
    pub const MAX_COUNT: u32 = 1000;

    /// How many copies are drawn, the group's own included: `count` within 1 and [`Self::MAX_COUNT`].
    pub fn count(&self) -> u32 {
        self.count.clamp(1, Self::MAX_COUNT)
    }

    /// The offset, 0 when it isn't a number.
    fn offset(&self) -> f64 {
        if self.offset.is_finite() { self.offset } else { 0.0 }
    }

    /// The map from a group's layers to copy `i` (0: where they are), in the coordinates of a
    /// group whose box is `w` × `h`.
    pub fn copy(&self, i: u32, w: f64, h: f64) -> Affine {
        let i = f64::from(i);
        match self.kind {
            RepeatKind::Horizontal => Affine::translate((i * (w + self.offset()), 0.0)),
            RepeatKind::Vertical => Affine::translate((0.0, i * (h + self.offset()))),
            RepeatKind::Radial => {
                let centre = Vec2::new(w / 2.0, h / 2.0 + self.offset());
                Affine::translate(centre) * Affine::rotate(TAU * i / f64::from(self.count())) * Affine::translate(-centre)
            }
        }
    }

    /// Every copy's map ([`Self::copy`]), in drawing order.
    pub fn copies(&self, w: f64, h: f64) -> impl Iterator<Item = Affine> + '_ {
        (0..self.count()).map(move |i| self.copy(i, w, h))
    }
}

impl Node {
    /// This group's repeat, if it has one that draws more than its own layers (other layers
    /// ignore one).
    pub fn repeat_shown(&self) -> Option<Repeat> {
        self.repeat.as_deref().copied().filter(|r| matches!(self.kind, NodeKind::Group) && r.count() > 1)
    }

    /// `r` (in the space `around` maps this group's coordinates to) grown to take in every copy.
    pub fn repeated_rect(&self, r: Rect, around: Affine) -> Rect {
        let Some(rep) = self.repeat_shown() else { return r };
        if around.determinant() == 0.0 || !around.determinant().is_finite() {
            return r;
        }
        let back = around.inverse();
        rep.copies(self.width, self.height).map(|t| figcraft_geom::transform_rect_bbox(around * t * back, r)).fold(r, |a, b| a.union(b))
    }
}

/// The most layers repeats inside repeats multiply to: past it, a nested repeat draws its own
/// layers only, so a file can't make one render draw without end.
pub const MAX_REPEAT_LOAD: u64 = 10_000;

thread_local! {
    /// How many times the layers being drawn are repeated by the groups around them.
    static LOAD: Cell<u64> = const { Cell::new(1) };
}

/// Puts the load back when a repeat's drawing ends, a panic included.
struct Restore(u64);

impl Drop for Restore {
    fn drop(&mut self) {
        LOAD.set(self.0);
    }
}

/// Run `draw` with the map to each copy of `n`'s layers (in `n`'s coordinates; the identity alone
/// for a layer without a repeat), in order. Renderers draw a group's children through this.
pub fn each_repeat(n: &Node, mut draw: impl FnMut(Affine)) {
    let load = LOAD.get();
    let Some(rep) = n.repeat_shown().filter(|r| load.saturating_mul(u64::from(r.count())) <= MAX_REPEAT_LOAD) else {
        return draw(Affine::IDENTITY);
    };
    let _restore = Restore(load);
    LOAD.set(load * u64::from(rep.count()));
    for t in rep.copies(n.width, n.height) {
        draw(t);
    }
}
