//! Section colours on a dark interface: each preset tint (and the border sections are made with)
//! has a dark tone the canvas draws it in while the interface is dark. The stored colour stays
//! the same, so the light theme, exports, thumbnails and the file are unchanged.

use crate::{Node, NodeKind};
use figcraft_color::{Color, PaintKind};

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::from_rgb8_const(r, g, b)
}

/// The section colour presets (light tints that keep dark text readable) in the order the Design
/// panel shows them, each with its dark tone. White's is a step lighter than the dark page.
pub const SECTION_COLORS: [(Color, Color); 8] = [
    (rgb(0xFF, 0xFF, 0xFF), rgb(0x2C, 0x2C, 0x2C)),
    (rgb(0xED, 0xED, 0xED), rgb(0x3A, 0x3A, 0x3A)),
    (rgb(0xFF, 0xE0, 0xDE), rgb(0x4D, 0x2E, 0x2B)),
    (rgb(0xFF, 0xE8, 0xD1), rgb(0x4D, 0x3A, 0x26)),
    (rgb(0xFF, 0xF4, 0xC2), rgb(0x4A, 0x43, 0x25)),
    (rgb(0xDD, 0xF5, 0xE3), rgb(0x26, 0x42, 0x2F)),
    (rgb(0xDC, 0xEB, 0xFF), rgb(0x26, 0x36, 0x4F)),
    (rgb(0xEB, 0xE3, 0xFF), rgb(0x3A, 0x30, 0x50)),
];

/// The border new sections get ([`Node::new_section`]) and its dark tone.
pub(crate) const SECTION_BORDER: (Color, Color) = (rgb(0xE6, 0xE6, 0xE6), rgb(0x44, 0x44, 0x44));

/// The dark tone of section colour `c` (a preset's, or the default border's), at `c`'s alpha;
/// `None` for any other colour, which a dark interface draws as it is.
pub fn section_dark_tone(c: Color) -> Option<Color> {
    let opaque = |c: Color| c.with_alpha(1.0).to_rgba8();
    SECTION_COLORS.iter().chain([&SECTION_BORDER]).find(|(light, _)| opaque(*light) == opaque(c)).map(|(_, dark)| dark.with_alpha(c.a))
}

impl Node {
    /// This section as the canvas draws it while the interface is dark: its preset fills and default
    /// border in their dark tones. `None` for other layers and for a section with neither. Boxed:
    /// a renderer keeps it on a recursion's stack.
    pub fn section_in_dark(&self) -> Option<Box<Node>> {
        if !matches!(self.kind, NodeKind::Section { .. }) {
            return None;
        }
        let mut n = Box::new(self.clone());
        let mut toned = false;
        let (fills, strokes) = n.paint_lists_mut();
        for p in fills.iter_mut().chain(strokes) {
            if let PaintKind::Solid { color } = &mut p.kind
                && let Some(dark) = section_dark_tone(*color)
            {
                *color = dark;
                toned = true;
            }
        }
        toned.then_some(n)
    }
}
