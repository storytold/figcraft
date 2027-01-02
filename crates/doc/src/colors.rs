//! Every colour value a document holds, for converting a file between colour profiles: paints
//! (fills, strokes, text runs), effects, layout grids, page and prototype backgrounds, overlay
//! backdrops, styles, colour variables and the document colours. Image pixels are not values and
//! are left alone.

use figcraft_color::{Color, ColorProfile, ImageFilters, Paint};
use serde::{Deserialize, Serialize};

use crate::proto::Action;
use crate::{Document, Effect, EffectKind, LayoutGrid, Node, NodeKind, Style, StyleKind, TextData, TextStyle, VariableValue, Variables};

/// A visitor over colour values.
pub type ColorVisitor<'a> = dyn FnMut(&mut Color) + 'a;

/// Image adjustments saved in a document under a name (the image paint's preset menu lists them).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImagePreset {
    pub name: String,
    pub filters: ImageFilters,
}

impl Effect {
    pub fn for_each_color_mut(&mut self, f: &mut ColorVisitor) {
        match &mut self.kind {
            EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) => f(&mut s.color),
            EffectKind::Noise(n) => {
                f(&mut n.color);
                f(&mut n.secondary);
            }
            EffectKind::Shader(s) => {
                f(&mut s.color);
                f(&mut s.secondary);
            }
            EffectKind::LayerBlur { .. } | EffectKind::BackgroundBlur { .. } | EffectKind::Texture(_) | EffectKind::Glass(_) => {}
        }
    }
}

impl TextStyle {
    pub fn for_each_color_mut(&mut self, f: &mut ColorVisitor) {
        self.fills.iter_mut().flatten().for_each(|p| p.for_each_color_mut(f));
        if let Some(c) = self.decoration_look.as_deref_mut().and_then(|l| l.color.as_mut()) {
            f(c);
        }
    }
}

impl TextData {
    pub fn for_each_color_mut(&mut self, f: &mut ColorVisitor) {
        self.style.for_each_color_mut(f);
        self.runs.iter_mut().for_each(|r| r.style.for_each_color_mut(f));
    }
}

impl Node {
    /// Visit every colour of this node (not its children).
    pub fn for_each_color_mut(&mut self, f: &mut ColorVisitor) {
        self.fills.iter_mut().chain(self.strokes.iter_mut()).for_each(|p| p.for_each_color_mut(f));
        self.effects.iter_mut().for_each(|e| e.for_each_color_mut(f));
        self.grids.iter_mut().for_each(|g: &mut LayoutGrid| f(&mut g.color));
        match &mut self.kind {
            NodeKind::Page { background, prototype, .. } => {
                f(background);
                f(&mut prototype.background);
            }
            NodeKind::Text(t) => t.for_each_color_mut(f),
            NodeKind::Vector { network } => {
                network.regions.iter_mut().filter_map(|r| r.fills.as_mut()).flatten().for_each(|p| p.for_each_color_mut(f))
            }
            _ => {}
        }
        for it in &mut self.interactions {
            crate::proto::walk_mut(&mut it.actions, &mut |a| {
                if let Action::OpenOverlay { background: Some(c), .. } = a {
                    f(c);
                }
            });
        }
    }
}

impl Node {
    /// Visit every fill list of this node: its own, a vector's regions', a text's and its runs'.
    pub fn fill_lists_mut(&mut self, f: &mut dyn FnMut(&mut Vec<Paint>)) {
        f(&mut self.fills);
        match &mut self.kind {
            NodeKind::Vector { network } => network.regions.iter_mut().filter_map(|r| r.fills.as_mut()).for_each(&mut *f),
            NodeKind::Text(t) => {
                t.style.fills.iter_mut().for_each(&mut *f);
                t.runs.iter_mut().filter_map(|r| r.style.fills.as_mut()).for_each(f);
            }
            _ => {}
        }
    }

    /// Whether any of this node's fill lists holds a paint hidden from exports.
    fn hides_fills_from_export(&self) -> bool {
        let hidden = |ps: &[Paint]| ps.iter().any(|p| !p.show_in_export);
        hidden(&self.fills)
            || match &self.kind {
                NodeKind::Vector { network } => network.regions.iter().filter_map(|r| r.fills.as_deref()).any(hidden),
                NodeKind::Text(t) => std::iter::once(&t.style).chain(t.runs.iter().map(|r| &r.style)).filter_map(|s| s.fills.as_deref()).any(hidden),
                _ => false,
            }
    }
}

impl Style {
    pub fn for_each_color_mut(&mut self, f: &mut ColorVisitor) {
        match &mut self.kind {
            StyleKind::Paint { paints } => paints.iter_mut().for_each(|p| p.for_each_color_mut(f)),
            StyleKind::Text { style, .. } => style.for_each_color_mut(f),
            StyleKind::Effect { effects } => effects.iter_mut().for_each(|e| e.for_each_color_mut(f)),
            StyleKind::Grid { grids } => grids.iter_mut().for_each(|g| f(&mut g.color)),
            StyleKind::Animation { .. } => {}
        }
    }
}

impl Variables {
    pub fn for_each_color_mut(&mut self, f: &mut ColorVisitor) {
        for v in self.variables.iter_mut().flat_map(|v| v.values.values_mut()) {
            match v {
                VariableValue::Color(c) => f(c),
                // A mix's literals are stored colours too (a calculation's alpha is just a
                // number): a profile conversion that left them behind would blend converted
                // operands with unconverted ones, and the bound layers would silently shift
                // relative to the rest of the document.
                VariableValue::ColorMix { from, to, .. } => {
                    for op in [from, to] {
                        if let crate::ColorOperand::Literal { literal } = op {
                            f(literal);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

impl Document {
    /// Replace every colour value in the document with `map(value)`.
    pub fn map_colors(&mut self, map: impl Fn(Color) -> Color) {
        let mut f = |c: &mut Color| *c = map(*c);
        let ids: Vec<_> = self.ids().collect();
        for id in ids {
            if let Some(n) = self.node_mut(id) {
                n.for_each_color_mut(&mut f);
            }
        }
        self.styles.iter_mut().for_each(|s| s.for_each_color_mut(&mut f));
        self.variables.for_each_color_mut(&mut f);
        self.document_colors.iter_mut().for_each(&mut f);
    }

    /// Switch the document to `profile`. With `convert`, colour values are converted so that
    /// colours keep their appearance; without, the values stay and are reinterpreted in the new
    /// space. Returns whether anything changed.
    pub fn set_color_profile(&mut self, profile: ColorProfile, convert: bool) -> bool {
        if self.color_profile == profile {
            return false;
        }
        if convert {
            let conv = self.color_profile.conversion_to(profile);
            self.map_colors(|c| conv.apply(c));
        }
        self.color_profile = profile;
        true
    }

    /// This document with its colour values in sRGB (a converted copy when it is in another
    /// profile), for formats whose colours are always sRGB.
    pub fn in_srgb(&self) -> std::borrow::Cow<'_, Document> {
        if self.color_profile.is_srgb() {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut d = self.clone();
        d.set_color_profile(ColorProfile::Srgb, true);
        std::borrow::Cow::Owned(d)
    }

    /// This document as the exporters draw it: fills hidden from exports
    /// ([`figcraft_color::Paint::show_in_export`] off) turned off, a layer's own, a vector region's
    /// and a text's or its runs' alike. A copy only when there are any, with only those layers
    /// changed.
    pub fn for_export(&self) -> std::borrow::Cow<'_, Document> {
        let ids: Vec<_> = self.ids().filter(|i| self.node(*i).is_some_and(Node::hides_fills_from_export)).collect();
        if ids.is_empty() {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut d = self.clone();
        for i in ids {
            let system = self.system_drawing(i);
            if let Some(n) = d.node_mut(i) {
                // The system's graphics still cut what a frame clips with such a fill: at 0% it
                // stays one.
                let keeps = system && n.clip && !n.children.is_empty();
                n.fill_lists_mut(&mut |ps| {
                    for p in ps.iter_mut().filter(|p| !p.show_in_export) {
                        if keeps {
                            p.opacity = 0.0;
                        } else {
                            p.visible = false;
                        }
                    }
                });
            }
        }
        std::borrow::Cow::Owned(d)
    }
}
