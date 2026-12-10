//! Stickers on boards: small pictures drawn for FigCraft as filled vector outlines, larger than a
//! stamp, each on a white die-cut backing. Like a stamp, a sticker sticks to the object it lands on
//! ([`crate::BoardItem::Sticker`]).

use figcraft_color::Color;
use serde::{Deserialize, Serialize};

/// A new sticker's side, on the page (it resizes and turns like any layer).
pub const STICKER_SIZE: f64 = 100.0;

/// The stickers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Sticker {
    #[default]
    Sun,
    Smile,
    Idea,
    Rocket,
    Rainbow,
    Coffee,
}

/// One part of a sticker: SVG path data on the sticker's [`STICKER_SIZE`] box, filled in `color`.
pub struct StickerPart {
    pub d: &'static str,
    pub color: Color,
}

const WHITE: Color = Color::from_rgb8_const(0xFF, 0xFF, 0xFF);
const YELLOW: Color = Color::from_rgb8_const(0xFF, 0xD2, 0x3F);
const ORANGE: Color = Color::from_rgb8_const(0xF2, 0x8C, 0x28);
const RED: Color = Color::from_rgb8_const(0xE5, 0x48, 0x4D);
const GREEN: Color = Color::from_rgb8_const(0x2F, 0xA8, 0x4F);
const BLUE: Color = Color::from_rgb8_const(0x3B, 0x82, 0xE8);
const DARK: Color = Color::from_rgb8_const(0x3A, 0x2E, 0x1F);
const PINK: Color = Color::from_rgb8_const(0xF5, 0x9A, 0xA0);
const GREY: Color = Color::from_rgb8_const(0x8A, 0x8F, 0x98);
const STEAM: Color = Color::from_rgb8_const(0xB8, 0xBC, 0xC4);
const HULL: Color = Color::from_rgb8_const(0xE9, 0xEE, 0xF5);
const BROWN: Color = Color::from_rgb8_const(0x6B, 0x3E, 0x26);

/// A round backing, 47 from the middle.
const ROUND: &str = "M3 50 A47 47 0 1 0 97 50 A47 47 0 1 0 3 50 Z";

impl Sticker {
    pub const ALL: [Sticker; 6] = [Sticker::Sun, Sticker::Smile, Sticker::Idea, Sticker::Rocket, Sticker::Rainbow, Sticker::Coffee];

    pub fn id(self) -> &'static str {
        match self {
            Sticker::Sun => "sun",
            Sticker::Smile => "smile",
            Sticker::Idea => "idea",
            Sticker::Rocket => "rocket",
            Sticker::Rainbow => "rainbow",
            Sticker::Coffee => "coffee",
        }
    }

    /// The sticker by its id or its name, in any case.
    pub fn from_id(s: &str) -> Option<Sticker> {
        let s = s.trim();
        Sticker::ALL.into_iter().find(|k| k.id().eq_ignore_ascii_case(s) || k.label().eq_ignore_ascii_case(s))
    }

    pub fn label(self) -> &'static str {
        match self {
            Sticker::Sun => "Sun sticker",
            Sticker::Smile => "Smile sticker",
            Sticker::Idea => "Idea sticker",
            Sticker::Rocket => "Rocket sticker",
            Sticker::Rainbow => "Rainbow sticker",
            Sticker::Coffee => "Coffee sticker",
        }
    }

    /// Its parts, bottom first: the white backing, then the picture, drawn for FigCraft from
    /// circles, arcs and simple outlines.
    pub fn parts(self) -> &'static [StickerPart] {
        match self {
            // A disc with eight pointed rays.
            Sticker::Sun => &[
                StickerPart { d: ROUND, color: WHITE },
                StickerPart {
                    d: "M92 50 L77.7 61.5 L79.7 79.7 L61.5 77.7 L50 92 L38.5 77.7 L20.3 79.7 L22.3 61.5 L8 50 L22.3 38.5 L20.3 20.3 L38.5 22.3 L50 8 L61.5 22.3 L79.7 20.3 L77.7 38.5 Z",
                    color: ORANGE,
                },
                StickerPart { d: "M24 50 A26 26 0 1 0 76 50 A26 26 0 1 0 24 50 Z", color: YELLOW },
            ],
            // A round face with two eyes, rosy cheeks and a grin.
            Sticker::Smile => &[
                StickerPart { d: ROUND, color: WHITE },
                StickerPart { d: "M10 50 A40 40 0 1 0 90 50 A40 40 0 1 0 10 50 Z", color: YELLOW },
                StickerPart { d: "M20.5 55 A4.5 4.5 0 1 0 29.5 55 A4.5 4.5 0 1 0 20.5 55 Z", color: PINK },
                StickerPart { d: "M70.5 55 A4.5 4.5 0 1 0 79.5 55 A4.5 4.5 0 1 0 70.5 55 Z", color: PINK },
                StickerPart { d: "M32 42 A5 5 0 1 0 42 42 A5 5 0 1 0 32 42 Z", color: DARK },
                StickerPart { d: "M58 42 A5 5 0 1 0 68 42 A5 5 0 1 0 58 42 Z", color: DARK },
                StickerPart { d: "M32 58 C36 72 64 72 68 58 C60 64 40 64 32 58 Z", color: DARK },
            ],
            // A light bulb with a shine on its glass and a banded base.
            Sticker::Idea => &[
                StickerPart {
                    d: "M50 3 C71 3 87 19 87 40 C87 53 80 61 74 68 V86 C74 92 69 97 63 97 H37 C31 97 26 92 26 86 V68 C20 61 13 53 13 40 C13 19 29 3 50 3 Z",
                    color: WHITE,
                },
                StickerPart {
                    d: "M50 10 C67 10 80 23 80 40 C80 51 74 58 68 64 C66 66 65 69 65 72 H35 C35 69 34 66 32 64 C26 58 20 51 20 40 C20 23 33 10 50 10 Z",
                    color: YELLOW,
                },
                StickerPart { d: "M33 37 C33 28 39 21 47 19 C42 24 38 30 38 37 Z", color: WHITE },
                StickerPart { d: "M35 75 H65 V84 C65 88 62 90 58 90 H42 C38 90 35 88 35 84 Z", color: GREY },
                StickerPart { d: "M35 79 H65 V81 H35 Z", color: HULL },
            ],
            // An upright rocket with fins, a round window and a flame.
            Sticker::Rocket => &[
                StickerPart {
                    d: "M50 3 C66 14 72 32 72 52 L84 66 V86 L68 81 C66 87 62 91 58 93 L50 99 L42 93 C38 91 34 87 32 81 L16 86 V66 L28 52 C28 32 34 14 50 3 Z",
                    color: WHITE,
                },
                StickerPart { d: "M41 78 H59 C59 86 55 92 50 96 C45 92 41 86 41 78 Z", color: ORANGE },
                StickerPart { d: "M45 78 H55 C55 84 53 88 50 91 C47 88 45 84 45 78 Z", color: YELLOW },
                StickerPart { d: "M31 56 L20 68 V81 L35 75 Z", color: RED },
                StickerPart { d: "M69 56 L80 68 V81 L65 75 Z", color: RED },
                StickerPart { d: "M50 8 C62 18 66 34 66 52 V76 C66 78 64 80 62 80 H38 C36 80 34 78 34 76 V52 C34 34 38 18 50 8 Z", color: HULL },
                StickerPart { d: "M50 8 C57 14 61 21 63 28 H37 C39 21 43 14 50 8 Z", color: RED },
                StickerPart { d: "M39 46 A11 11 0 1 0 61 46 A11 11 0 1 0 39 46 Z", color: GREY },
                StickerPart { d: "M42 46 A8 8 0 1 0 58 46 A8 8 0 1 0 42 46 Z", color: BLUE },
            ],
            // Five bands in an arch.
            Sticker::Rainbow => &[
                StickerPart { d: "M3 80 V74 A47 47 0 0 1 97 74 V80 C97 83 95 85 92 85 H8 C5 85 3 83 3 80 Z", color: WHITE },
                StickerPart { d: "M10 74 A40 40 0 0 1 90 74 H83 A33 33 0 0 0 17 74 Z", color: RED },
                StickerPart { d: "M17 74 A33 33 0 0 1 83 74 H76 A26 26 0 0 0 24 74 Z", color: ORANGE },
                StickerPart { d: "M24 74 A26 26 0 0 1 76 74 H69 A19 19 0 0 0 31 74 Z", color: YELLOW },
                StickerPart { d: "M31 74 A19 19 0 0 1 69 74 H62 A12 12 0 0 0 38 74 Z", color: GREEN },
                StickerPart { d: "M38 74 A12 12 0 0 1 62 74 H55 A5 5 0 0 0 45 74 Z", color: BLUE },
            ],
            // A steaming mug with a heart on it.
            Sticker::Coffee => &[
                StickerPart {
                    d: "M8 30 C8 12 22 4 45 4 C68 4 82 12 82 30 V36 C93 37 97 47 97 57 C97 69 89 80 79 81 C76 91 67 97 56 97 H34 C20 97 8 88 8 76 Z",
                    color: WHITE,
                },
                StickerPart { d: "M30 26 C26 21 34 17 30 10 L34 10 C38 17 30 21 34 26 Z", color: STEAM },
                StickerPart { d: "M44 26 C40 21 48 17 44 10 L48 10 C52 17 44 21 48 26 Z", color: STEAM },
                StickerPart { d: "M58 26 C54 21 62 17 58 10 L62 10 C66 17 58 21 62 26 Z", color: STEAM },
                StickerPart { d: "M74 44 C84 44 90 50 90 57 C90 65 84 72 74 72 V65 C80 65 83 62 83 57 C83 52 80 51 74 51 Z", color: BLUE },
                StickerPart { d: "M16 32 H74 V74 C74 84 66 90 56 90 H34 C24 90 16 84 16 74 Z", color: BLUE },
                StickerPart { d: "M16 32 H74 V39 H16 Z", color: BROWN },
                StickerPart { d: "M45 74 C37 68 34 64 35 60 C36 56 41 55 45 59 C49 55 54 56 55 60 C56 64 53 68 45 74 Z", color: WHITE },
            ],
        }
    }
}
