//! Boards: a file kind for whiteboarding, and the small piece of metadata board objects carry.
//!
//! Board objects are ordinary nodes (frames, vectors, text) with a [`BoardItem`] on them, so
//! rendering, hit testing, undo, saving, export, copy and paste and live sessions treat them like
//! any other layer. The metadata says what the object is for: which text a sticky note fits, what
//! a connector joins, who placed a stamp or sticker.

use std::f64::consts::FRAC_1_SQRT_2;

use figcraft_color::Color;
use figcraft_geom::kurbo::{Ellipse, RoundedRect};
use figcraft_geom::{BezPath, Point, Rect, Shape, Vec2};
use serde::{Deserialize, Serialize};

use crate::board_shape_sets as sets;
use crate::{CodeLanguage, NodeId};

/// What a file is for: designing screens, or a board to think together on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    #[default]
    Design,
    Board,
}

impl FileKind {
    pub fn is_design(&self) -> bool {
        *self == FileKind::Design
    }
    pub fn id(self) -> &'static str {
        match self {
            FileKind::Design => "design",
            FileKind::Board => "board",
        }
    }
}

/// What a board object is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum BoardItem {
    /// A sticky note: a frame whose first text layer is the note (its size stays fixed, the note
    /// grows taller) and, below it, who wrote it.
    Sticky {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        author: String,
    },
    /// A shape with text: a frame holding the outline (a vector) and a centred text. It grows
    /// taller to fit its text and shrinks back, never below the height it was last given ([`ShapeFit`]).
    Shape {
        shape: BoardShape,
        #[serde(default, skip_serializing_if = "ShapeFit::is_unset")]
        fit: ShapeFit,
    },
    /// A line between two objects or points (a vector, re-routed when they move).
    Connector(Connector),
    /// The label in the middle of connector `connector` (a frame holding its text).
    Label { connector: NodeId },
    /// A stamp, who placed it, and the object it sits on (it moves with it).
    Stamp {
        stamp: Stamp,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        author: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<NodeId>,
    },
    /// A sticker: a frame holding its picture's parts (vectors scaled with it), or, with no
    /// `sticker`, an instance of a component from an enabled sticker library; who placed it, and
    /// the object it sits on, as a stamp's (it moves with it).
    Sticker {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sticker: Option<crate::Sticker>,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        author: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        on: Option<NodeId>,
    },
    /// A marker or highlighter stroke (what the eraser takes).
    Ink,
    /// A table: a frame of row frames holding cell frames with text (its column lines are thin
    /// rectangles laid over it).
    Table,
    /// A mind map's node: a frame hugging its text, with no outline. What it hangs from is the
    /// branch (a connector with `branch`) arriving at it. `folded`: the branches leaving it and
    /// every node under them are hidden, and the map is laid out without them. `kept_hidden`: the
    /// layers under it a fold hides that were hidden by hand, so they stay hidden when it unfolds.
    MindNode {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        folded: bool,
        #[serde(default, rename = "keptHidden", skip_serializing_if = "std::collections::BTreeSet::is_empty")]
        kept_hidden: std::collections::BTreeSet<NodeId>,
    },
    /// A code block: a dark panel holding one monospace text (its first text layer), as wide as
    /// it was made and as tall as its lines. `language` picks the highlighting.
    CodeBlock {
        #[serde(default)]
        language: CodeLanguage,
    },
    /// A card for a web page: a frame holding the page's picture (when it has one), title, one
    /// line of description (when it has one) and site, laid out top to bottom.
    Link {
        url: String,
        /// The layers the card made for them: what a refreshed preview rewrites, whatever they
        /// are named and wherever they sit, leaving what else is put inside (copies of them too).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<NodeId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<NodeId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        site: Option<NodeId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        picture: Option<NodeId>,
    },
    /// A strip of washi tape: a see-through frame holding its zigzag-ended outline and its print
    /// (vectors), turned to run from where it was started to where it was ended.
    Tape {
        #[serde(default)]
        pattern: crate::TapePattern,
        /// Its outline and print vectors (a plain strip has no print): what recolouring paints,
        /// whatever they are named and whatever else is put inside.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outline: Option<NodeId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        print: Option<NodeId>,
    },
    /// A stack of stickies: a frame holding them (the first at the bottom), moved as one, with a
    /// badge counting them on top. `layout` says how they lie in it.
    Stack {
        #[serde(default, skip_serializing_if = "crate::node::is_default")]
        layout: StackLayout,
    },
    /// What a [`BoardItem::Stack`] makes to count its stickies: its badge (a frame) and the number
    /// in it (a text). The stack keeps nothing else in its badge.
    StackCount,
}

impl BoardItem {
    /// Objects selected and moved as a whole: a click on their text or outline picks them, and
    /// they never take other layers in.
    pub fn is_atom(&self) -> bool {
        matches!(
            self,
            BoardItem::Sticky { .. }
                | BoardItem::Shape { .. }
                | BoardItem::Label { .. }
                | BoardItem::Stamp { .. }
                | BoardItem::Sticker { .. }
                | BoardItem::Table
                | BoardItem::MindNode { .. }
                | BoardItem::CodeBlock { .. }
                | BoardItem::Link { .. }
                | BoardItem::Tape { .. }
                | BoardItem::Stack { .. }
        )
    }

    /// Objects whose first text layer is their text (a double-click or Enter edits it).
    pub fn has_text(&self) -> bool {
        matches!(
            self,
            BoardItem::Sticky { .. } | BoardItem::Shape { .. } | BoardItem::Label { .. } | BoardItem::MindNode { .. } | BoardItem::CodeBlock { .. }
        )
    }

    /// Who made it (stickies, stamps and stickers; empty when unknown).
    pub fn author(&self) -> &str {
        match self {
            BoardItem::Sticky { author } | BoardItem::Stamp { author, .. } | BoardItem::Sticker { author, .. } => author,
            _ => "",
        }
    }

    /// What a stamp or sticker sits on (`Some(None)`: nothing); `None` for other objects.
    pub fn stuck_on(&self) -> Option<Option<NodeId>> {
        match self {
            BoardItem::Stamp { on, .. } | BoardItem::Sticker { on, .. } => Some(*on),
            _ => None,
        }
    }

    /// What a stamp or sticker sits on, to change; `None` for other objects.
    pub fn stuck_on_mut(&mut self) -> Option<&mut Option<NodeId>> {
        match self {
            BoardItem::Stamp { on, .. } | BoardItem::Sticker { on, .. } => Some(on),
            _ => None,
        }
    }

    /// Point the layers this object refers to (a connector's ends, a tape's or link card's parts,
    /// a label's connector, the object a stamp or sticker sits on) at their copies in `map`; a connector's or label's others stay,
    /// and a stamp or sticker whose object wasn't copied sits on nothing (its object isn't among
    /// the copies).
    pub fn remap(&mut self, map: &std::collections::BTreeMap<NodeId, NodeId>) {
        match self {
            BoardItem::Stamp { on, .. } | BoardItem::Sticker { on, .. } => {
                *on = on.and_then(|o| map.get(&o).copied());
            }
            BoardItem::Connector(c) => {
                for end in [&mut c.from, &mut c.to] {
                    if let End::Node { node, .. } = end
                        && let Some(m) = map.get(node)
                    {
                        *node = *m;
                    }
                }
            }
            BoardItem::Label { connector } => {
                if let Some(m) = map.get(connector) {
                    *connector = *m;
                }
            }
            BoardItem::MindNode { kept_hidden, .. } => {
                *kept_hidden = kept_hidden.iter().filter_map(|k| map.get(k).copied()).collect();
            }
            BoardItem::Tape { outline, print, .. } => remap_parts([outline, print], map),
            BoardItem::Link { title, description, site, picture, .. } => remap_parts([title, description, site, picture], map),
            _ => {}
        }
    }

    pub fn kind_id(&self) -> &'static str {
        match self {
            BoardItem::Sticky { .. } => "sticky",
            BoardItem::Shape { .. } => "shape",
            BoardItem::Connector(_) => "connector",
            BoardItem::Label { .. } => "label",
            BoardItem::Stamp { .. } => "stamp",
            BoardItem::Sticker { .. } => "sticker",
            BoardItem::Ink => "ink",
            BoardItem::Table => "table",
            BoardItem::MindNode { .. } => "mindNode",
            BoardItem::CodeBlock { .. } => "codeBlock",
            BoardItem::Link { .. } => "link",
            BoardItem::Tape { .. } => "tape",
            BoardItem::Stack { .. } => "stack",
            BoardItem::StackCount => "stackCount",
        }
    }
}

/// How the stickies of a [`BoardItem::Stack`] lie: piled up, each a little below and right of the
/// one under it, or fanned out side by side in a row so every note reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StackLayout {
    #[default]
    Pile,
    Fan,
}

impl StackLayout {
    pub fn id(self) -> &'static str {
        match self {
            StackLayout::Pile => "pile",
            StackLayout::Fan => "fan",
        }
    }
    pub fn from_id(s: &str) -> Option<StackLayout> {
        [StackLayout::Pile, StackLayout::Fan].into_iter().find(|l| l.id().eq_ignore_ascii_case(s))
    }
}

/// The colours stickies, shapes and connectors come in: soft tints that dark text reads on.
pub const BOARD_COLORS: [(&str, Color); 8] = [
    ("yellow", Color::from_rgb8_const(0xFF, 0xE7, 0x8A)),
    ("orange", Color::from_rgb8_const(0xFF, 0xC9, 0x94)),
    ("red", Color::from_rgb8_const(0xFF, 0xAE, 0xA6)),
    ("pink", Color::from_rgb8_const(0xF7, 0xB9, 0xDA)),
    ("violet", Color::from_rgb8_const(0xD4, 0xC2, 0xFC)),
    ("blue", Color::from_rgb8_const(0xAC, 0xD3, 0xFA)),
    ("green", Color::from_rgb8_const(0xC2, 0xE8, 0xA6)),
    ("gray", Color::from_rgb8_const(0xE3, 0xE1, 0xDD)),
];

/// A board colour by name ("yellow") or as hex ("#FFE78A").
pub fn board_color(s: &str) -> Option<Color> {
    let s = s.trim();
    BOARD_COLORS.iter().find(|(n, _)| n.eq_ignore_ascii_case(s)).map(|(_, c)| *c).or_else(|| Color::from_hex(s))
}

/// The page colour boards start with: a warm light grey the colours stand out on.
pub const BOARD_PAGE: Color = Color::from_rgb8_const(0xF4, 0xF3, 0xF0);

/// How a shape with text fits its text, kept by the normalize pass. Old files have none: a shape
/// then takes its height as the one it was given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapeFit {
    /// The height it was last given, as a number of its own (not as "the height it has"), so it
    /// survives a live session's edits merging another person's height with this item: it is at
    /// least that tall, growing taller for its text and shrinking back to it, never below.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_height: Option<f64>,
    /// Where its box was as given (its transform's translation), while it is grown: it shrinks
    /// back to exactly there, whichever way its outline grows ([`BoardShape::grows_both_ways`]),
    /// also after its outline changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_at: Option<[f64; 2]>,
    /// Made shorter than its text by hand: it keeps that height, its text cut off with an
    /// ellipsis, until it is fitted again (`board.fitShape`) or given another height.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub short: bool,
    /// Its text was made a truncating box to cut it off ([`ShapeFit::short`]), and grows with its
    /// lines again once it fits. Text set to truncate otherwise (`textAutoResize`) is left as it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
    /// Its height was given on purpose by the edit being normalized (a resize, `node.set`): the
    /// normalize pass takes it as the height it keeps and clears this. Never saved or sent to a
    /// live session, so a height arriving from elsewhere is never taken for one given here.
    #[serde(skip)]
    pub given: bool,
}

impl ShapeFit {
    pub fn is_unset(&self) -> bool {
        *self == ShapeFit::default()
    }
}

/// The outlines shapes with text come in: the basic ones, then arrows and flowchart symbols.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BoardShape {
    #[default]
    Rectangle,
    RoundedRectangle,
    Ellipse,
    Diamond,
    Triangle,
    SpeechBubble,
    Chevron,
    // Added later: after the first ones, which keep their place in binary encodings.
    TriangleDown,
    ParallelogramRight,
    ParallelogramLeft,
    Trapezoid,
    Pentagon,
    Hexagon,
    Octagon,
    Star,
    Plus,
    ArrowLeft,
    ArrowRight,
    Database,
    Document,
    PredefinedProcess,
    ManualInput,
    InternalStorage,
    Queue,
    File,
    Folder,
    Shield,
    MultipleDocuments,
    SummingJunction,
    Or,
    // The further sets ([`ShapeSet`]), offered by the More shapes panel.
    Server,
    Cloud,
    User,
    Firewall,
    Browser,
    MobileDevice,
    Action,
    State,
    FinalNode,
    SendSignal,
    ReceiveSignal,
    Page,
    PageGroup,
    Milestone,
    UmlClass,
    ErdEntity,
}

impl BoardShape {
    /// The basic and flowchart outlines: the ones the board toolbar's shapes flyout and the
    /// selection bar's shape menu offer. [`BoardShape::MORE`] are the further ones.
    pub const ALL: [BoardShape; 30] = [
        BoardShape::Rectangle,
        BoardShape::RoundedRectangle,
        BoardShape::Ellipse,
        BoardShape::Diamond,
        BoardShape::Triangle,
        BoardShape::TriangleDown,
        BoardShape::ParallelogramRight,
        BoardShape::ParallelogramLeft,
        BoardShape::Trapezoid,
        BoardShape::Pentagon,
        BoardShape::Hexagon,
        BoardShape::Octagon,
        BoardShape::Star,
        BoardShape::Plus,
        BoardShape::ArrowLeft,
        BoardShape::ArrowRight,
        BoardShape::Chevron,
        BoardShape::SpeechBubble,
        BoardShape::Database,
        BoardShape::Queue,
        BoardShape::Document,
        BoardShape::MultipleDocuments,
        BoardShape::File,
        BoardShape::Folder,
        BoardShape::PredefinedProcess,
        BoardShape::ManualInput,
        BoardShape::InternalStorage,
        BoardShape::Shield,
        BoardShape::SummingJunction,
        BoardShape::Or,
    ];

    /// The outlines only the More shapes panel offers (with the others, in their [`ShapeSet`]).
    pub const MORE: [BoardShape; 16] = [
        BoardShape::Server,
        BoardShape::Cloud,
        BoardShape::User,
        BoardShape::Firewall,
        BoardShape::Browser,
        BoardShape::MobileDevice,
        BoardShape::Action,
        BoardShape::State,
        BoardShape::FinalNode,
        BoardShape::SendSignal,
        BoardShape::ReceiveSignal,
        BoardShape::Page,
        BoardShape::PageGroup,
        BoardShape::Milestone,
        BoardShape::UmlClass,
        BoardShape::ErdEntity,
    ];

    /// Every outline: [`BoardShape::ALL`], then [`BoardShape::MORE`].
    pub fn every() -> impl Iterator<Item = BoardShape> {
        BoardShape::ALL.into_iter().chain(BoardShape::MORE)
    }

    /// The id used in commands and saved files, and the English name shown in the UI.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            BoardShape::Rectangle => ("rectangle", "Rectangle"),
            BoardShape::RoundedRectangle => ("roundedRectangle", "Rounded rectangle"),
            BoardShape::Ellipse => ("ellipse", "Ellipse"),
            BoardShape::Diamond => ("diamond", "Diamond"),
            BoardShape::Triangle => ("triangle", "Triangle"),
            BoardShape::TriangleDown => ("triangleDown", "Triangle down"),
            BoardShape::ParallelogramRight => ("parallelogramRight", "Parallelogram right"),
            BoardShape::ParallelogramLeft => ("parallelogramLeft", "Parallelogram left"),
            BoardShape::Trapezoid => ("trapezoid", "Trapezoid"),
            BoardShape::Pentagon => ("pentagon", "Pentagon"),
            BoardShape::Hexagon => ("hexagon", "Hexagon"),
            BoardShape::Octagon => ("octagon", "Octagon"),
            BoardShape::Star => ("star", "Star"),
            BoardShape::Plus => ("plus", "Plus"),
            BoardShape::ArrowLeft => ("arrowLeft", "Arrow left"),
            BoardShape::ArrowRight => ("arrowRight", "Arrow right"),
            BoardShape::Chevron => ("chevron", "Chevron"),
            BoardShape::SpeechBubble => ("speechBubble", "Speech bubble"),
            BoardShape::Database => ("database", "Database"),
            BoardShape::Document => ("document", "Document"),
            BoardShape::PredefinedProcess => ("predefinedProcess", "Predefined process"),
            BoardShape::ManualInput => ("manualInput", "Manual input"),
            BoardShape::InternalStorage => ("internalStorage", "Internal storage"),
            BoardShape::Queue => ("queue", "Queue"),
            BoardShape::File => ("file", "File"),
            BoardShape::Folder => ("folder", "Folder"),
            BoardShape::Shield => ("shield", "Shield"),
            BoardShape::MultipleDocuments => ("multipleDocuments", "Multiple documents"),
            BoardShape::SummingJunction => ("summingJunction", "Summing junction"),
            BoardShape::Or => ("or", "Or"),
            BoardShape::Server => ("server", "Server"),
            BoardShape::Cloud => ("cloud", "Cloud"),
            BoardShape::User => ("user", "User"),
            BoardShape::Firewall => ("firewall", "Firewall"),
            BoardShape::Browser => ("browser", "Browser window"),
            BoardShape::MobileDevice => ("mobileDevice", "Mobile device"),
            BoardShape::Action => ("action", "Action"),
            BoardShape::State => ("state", "State"),
            BoardShape::FinalNode => ("finalNode", "Final node"),
            BoardShape::SendSignal => ("sendSignal", "Send signal"),
            BoardShape::ReceiveSignal => ("receiveSignal", "Receive signal"),
            BoardShape::Page => ("page", "Web page"),
            BoardShape::PageGroup => ("pageGroup", "Page group"),
            BoardShape::Milestone => ("milestone", "Milestone"),
            BoardShape::UmlClass => ("umlClass", "UML class"),
            BoardShape::ErdEntity => ("erdEntity", "ERD entity"),
        }
    }

    pub fn id(self) -> &'static str {
        self.names().0
    }

    pub fn from_id(s: &str) -> Option<BoardShape> {
        BoardShape::every().find(|b| b.id().eq_ignore_ascii_case(s))
    }

    pub fn label(self) -> &'static str {
        self.names().1
    }

    /// The outline in a `w` × `h` box at the origin.
    pub fn path(self, w: f64, h: f64) -> BezPath {
        let poly = |pts: &[(f64, f64)]| {
            let mut p = BezPath::new();
            for (i, (x, y)) in pts.iter().enumerate() {
                let q = Point::new(x * w, y * h);
                if i == 0 { p.move_to(q) } else { p.line_to(q) }
            }
            p.close_path();
            p
        };
        let r = w.min(h);
        match self {
            BoardShape::Rectangle => Rect::new(0.0, 0.0, w, h).to_path(0.1),
            BoardShape::RoundedRectangle => RoundedRect::new(0.0, 0.0, w, h, r * 0.16).to_path(0.1),
            BoardShape::Ellipse => Ellipse::from_rect(Rect::new(0.0, 0.0, w, h)).to_path(0.1),
            BoardShape::Diamond => poly(&[(0.5, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 0.5)]),
            BoardShape::Triangle => poly(&[(0.5, 0.0), (1.0, 1.0), (0.0, 1.0)]),
            BoardShape::TriangleDown => poly(&[(0.0, 0.0), (1.0, 0.0), (0.5, 1.0)]),
            BoardShape::ParallelogramRight => poly(&[(0.2, 0.0), (1.0, 0.0), (0.8, 1.0), (0.0, 1.0)]),
            BoardShape::ParallelogramLeft => poly(&[(0.0, 0.0), (0.8, 0.0), (1.0, 1.0), (0.2, 1.0)]),
            BoardShape::Trapezoid => poly(&[(0.2, 0.0), (0.8, 0.0), (1.0, 1.0), (0.0, 1.0)]),
            BoardShape::Pentagon => poly(&[(0.5, 0.0), (1.0, 0.38), (0.81, 1.0), (0.19, 1.0), (0.0, 0.38)]),
            BoardShape::Hexagon => poly(&[(0.25, 0.0), (0.75, 0.0), (1.0, 0.5), (0.75, 1.0), (0.25, 1.0), (0.0, 0.5)]),
            BoardShape::Octagon => poly(&[(0.3, 0.0), (0.7, 0.0), (1.0, 0.3), (1.0, 0.7), (0.7, 1.0), (0.3, 1.0), (0.0, 0.7), (0.0, 0.3)]),
            BoardShape::Star => poly(&star_points()),
            BoardShape::Plus => poly(&[
                (THIRD, 0.0),
                (2.0 * THIRD, 0.0),
                (2.0 * THIRD, THIRD),
                (1.0, THIRD),
                (1.0, 2.0 * THIRD),
                (2.0 * THIRD, 2.0 * THIRD),
                (2.0 * THIRD, 1.0),
                (THIRD, 1.0),
                (THIRD, 2.0 * THIRD),
                (0.0, 2.0 * THIRD),
                (0.0, THIRD),
                (THIRD, THIRD),
            ]),
            BoardShape::ArrowLeft => poly(&[(1.0, 0.25), (0.4, 0.25), (0.4, 0.0), (0.0, 0.5), (0.4, 1.0), (0.4, 0.75), (1.0, 0.75)]),
            BoardShape::ArrowRight => poly(&[(0.0, 0.25), (0.6, 0.25), (0.6, 0.0), (1.0, 0.5), (0.6, 1.0), (0.6, 0.75), (0.0, 0.75)]),
            BoardShape::Chevron => poly(&[(0.0, 0.0), (0.72, 0.0), (1.0, 0.5), (0.72, 1.0), (0.0, 1.0), (0.28, 0.5)]),
            BoardShape::ManualInput => poly(&[(0.0, 0.25), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]),
            BoardShape::Database => database(w, h),
            BoardShape::Queue => queue(w, h),
            BoardShape::Document => document(w, h),
            BoardShape::MultipleDocuments => multiple_documents(w, h),
            BoardShape::File => {
                // A page with its top right corner folded down.
                let c = r * 0.2;
                let mut p = BezPath::new();
                p.move_to((0.0, 0.0));
                p.line_to((w - c, 0.0));
                p.line_to((w, c));
                p.line_to((w, h));
                p.line_to((0.0, h));
                p.close_path();
                p.move_to((w - c, 0.0));
                p.line_to((w - c, c));
                p.line_to((w, c));
                p
            }
            BoardShape::Folder => {
                // A tab on the top left, set off from the body by a line.
                let mut p = poly(&[(0.0, 0.0), (0.38, 0.0), (0.46, 0.14), (1.0, 0.14), (1.0, 1.0), (0.0, 1.0)]);
                p.move_to((0.0, h * 0.14));
                p.line_to((w * 0.46, h * 0.14));
                p
            }
            BoardShape::Shield => {
                // Straight sides down to the middle, then curving in to a point.
                let mut p = BezPath::new();
                p.move_to((0.0, 0.0));
                p.line_to((w, 0.0));
                p.line_to((w, h * 0.45));
                p.curve_to((w, h * 0.75), (w * 0.75, h * 0.9), (w * 0.5, h));
                p.curve_to((w * 0.25, h * 0.9), (0.0, h * 0.75), (0.0, h * 0.45));
                p.close_path();
                p
            }
            BoardShape::PredefinedProcess => with_lines(Rect::new(0.0, 0.0, w, h).to_path(0.1), w, h, &[[0.1, 0.0, 0.1, 1.0], [0.9, 0.0, 0.9, 1.0]]),
            BoardShape::InternalStorage => {
                with_lines(Rect::new(0.0, 0.0, w, h).to_path(0.1), w, h, &[[0.12, 0.0, 0.12, 1.0], [0.0, 0.12, 1.0, 0.12]])
            }
            BoardShape::SummingJunction => {
                // The diagonals of the circle's square inside it: an X meeting its rim.
                let (a, b) = (0.5 - 0.5 * FRAC_1_SQRT_2, 0.5 + 0.5 * FRAC_1_SQRT_2);
                with_lines(circle(w, h), w, h, &[[a, a, b, b], [b, a, a, b]])
            }
            BoardShape::Or => with_lines(circle(w, h), w, h, &[[0.5, 0.0, 0.5, 1.0], [0.0, 0.5, 1.0, 0.5]]),
            BoardShape::SpeechBubble => {
                // A rounded body over the bottom fifth, with a tail down to the left.
                let (b, c) = (h * 0.8, r * 0.14);
                let mut p = BezPath::new();
                p.move_to((c, 0.0));
                p.line_to((w - c, 0.0));
                p.quad_to((w, 0.0), (w, c));
                p.line_to((w, b - c));
                p.quad_to((w, b), (w - c, b));
                p.line_to((w * 0.42, b));
                p.line_to((w * 0.18, h));
                p.line_to((w * 0.24, b));
                p.line_to((c, b));
                p.quad_to((0.0, b), (0.0, b - c));
                p.line_to((0.0, c));
                p.quad_to((0.0, 0.0), (c, 0.0));
                p.close_path();
                p
            }
            BoardShape::Server => sets::server(w, h),
            BoardShape::Cloud => sets::cloud(w, h),
            BoardShape::User => sets::user(w, h),
            BoardShape::Firewall => sets::firewall(w, h),
            BoardShape::Browser => sets::browser(w, h),
            BoardShape::MobileDevice => sets::mobile_device(w, h),
            BoardShape::Action => RoundedRect::new(0.0, 0.0, w, h, r * 0.3).to_path(0.1),
            BoardShape::State => with_lines(RoundedRect::new(0.0, 0.0, w, h, r * 0.16).to_path(0.1), w, h, &[[0.0, 0.28, 1.0, 0.28]]),
            BoardShape::FinalNode => sets::final_node(w, h),
            BoardShape::SendSignal => poly(&[(0.0, 0.0), (0.8, 0.0), (1.0, 0.5), (0.8, 1.0), (0.0, 1.0)]),
            // The notch is drawn as lines on a full box, so its left side's middle, where a
            // connector arrives, is on the outline.
            BoardShape::ReceiveSignal => with_lines(Rect::new(0.0, 0.0, w, h).to_path(0.1), w, h, &[[0.0, 0.0, 0.2, 0.5], [0.2, 0.5, 0.0, 1.0]]),
            BoardShape::Page => with_lines(Rect::new(0.0, 0.0, w, h).to_path(0.1), w, h, &[[0.0, 0.2, 1.0, 0.2]]),
            BoardShape::PageGroup => sets::page_group(w, h),
            BoardShape::Milestone => sets::milestone(w, h),
            // Both symbols keep the label in the header. The class has separate compartments
            // for attributes and operations, the entity a key column beside the attributes.
            BoardShape::UmlClass => {
                with_lines(Rect::new(0.0, 0.0, w, h).to_path(0.1), w, h, &[[0.0, THIRD, 1.0, THIRD], [0.0, 2.0 * THIRD, 1.0, 2.0 * THIRD]])
            }
            BoardShape::ErdEntity => with_lines(Rect::new(0.0, 0.0, w, h).to_path(0.1), w, h, &[[0.0, THIRD, 1.0, THIRD], [0.2, THIRD, 0.2, 1.0]]),
        }
    }

    /// Whether it grows taller to fit its text both ways, its centre staying put (round and
    /// diamond-like outlines); the others grow downwards, their top staying put.
    pub fn grows_both_ways(self) -> bool {
        matches!(
            self,
            BoardShape::Ellipse
                | BoardShape::Diamond
                | BoardShape::Hexagon
                | BoardShape::Octagon
                | BoardShape::SummingJunction
                | BoardShape::Or
                | BoardShape::Cloud
                | BoardShape::FinalNode
        )
    }

    /// Where the text goes, as insets of the box (top, right, bottom, left, in fractions of its
    /// size): inside the outline's widest part.
    pub fn text_insets(self) -> [f64; 4] {
        match self {
            BoardShape::Rectangle | BoardShape::RoundedRectangle => [0.08, 0.08, 0.08, 0.08],
            BoardShape::Ellipse => [0.16, 0.16, 0.16, 0.16],
            BoardShape::Diamond => [0.25, 0.25, 0.25, 0.25],
            BoardShape::Triangle => [0.45, 0.22, 0.06, 0.22],
            BoardShape::TriangleDown => [0.06, 0.22, 0.45, 0.22],
            BoardShape::ParallelogramRight | BoardShape::ParallelogramLeft | BoardShape::Hexagon => [0.08, 0.22, 0.08, 0.22],
            BoardShape::Trapezoid => [0.1, 0.22, 0.08, 0.22],
            BoardShape::Pentagon => [0.25, 0.18, 0.08, 0.18],
            BoardShape::Octagon => [0.12, 0.12, 0.12, 0.12],
            BoardShape::Star => [0.38, 0.32, 0.28, 0.32],
            BoardShape::Plus => [0.34, 0.1, 0.34, 0.1],
            BoardShape::ArrowLeft => [0.27, 0.04, 0.27, 0.3],
            BoardShape::ArrowRight => [0.27, 0.3, 0.27, 0.04],
            BoardShape::SpeechBubble => [0.08, 0.08, 0.28, 0.08],
            BoardShape::Chevron => [0.12, 0.3, 0.12, 0.3],
            BoardShape::Database => [0.24, 0.06, 0.1, 0.06],
            BoardShape::Document => [0.08, 0.08, 0.2, 0.08],
            BoardShape::PredefinedProcess => [0.08, 0.14, 0.08, 0.14],
            BoardShape::ManualInput => [0.3, 0.08, 0.08, 0.08],
            BoardShape::InternalStorage => [0.18, 0.08, 0.08, 0.18],
            BoardShape::Queue => [0.08, 0.24, 0.08, 0.12],
            BoardShape::MultipleDocuments => [0.16, 0.16, 0.22, 0.06],
            BoardShape::File => [0.16, 0.08, 0.08, 0.08],
            BoardShape::Folder => [0.22, 0.08, 0.08, 0.08],
            BoardShape::Shield => [0.08, 0.12, 0.3, 0.12],
            BoardShape::SummingJunction | BoardShape::Or => [0.16, 0.16, 0.16, 0.16],
            BoardShape::Server => [0.3, 0.08, 0.08, 0.08],
            BoardShape::Cloud => [0.4, 0.16, 0.14, 0.16],
            BoardShape::User => [0.6, 0.12, 0.04, 0.12],
            BoardShape::Firewall => [0.34, 0.08, 0.08, 0.08],
            BoardShape::Browser => [0.24, 0.08, 0.08, 0.08],
            BoardShape::MobileDevice => [0.16, 0.1, 0.18, 0.1],
            BoardShape::Action => [0.08, 0.12, 0.08, 0.12],
            BoardShape::State => [0.34, 0.08, 0.08, 0.08],
            BoardShape::FinalNode => [0.28, 0.28, 0.28, 0.28],
            BoardShape::SendSignal => [0.08, 0.22, 0.08, 0.08],
            BoardShape::ReceiveSignal => [0.08, 0.08, 0.08, 0.22],
            BoardShape::Page => [0.26, 0.08, 0.08, 0.08],
            BoardShape::PageGroup => [0.16, 0.16, 0.08, 0.08],
            BoardShape::Milestone => [0.06, 0.2, 0.46, 0.08],
            BoardShape::UmlClass | BoardShape::ErdEntity => [0.04, 0.06, 1.0 - THIRD + 0.04, 0.06],
        }
    }
}

const THIRD: f64 = 1.0 / 3.0;
/// How far a cubic's handles reach to draw a quarter ellipse.
const QUARTER: f64 = 0.552_284_75;

/// A five-pointed star's points in the unit box, stretched to fill it (the lower points of a
/// regular star stop short of the bottom).
fn star_points() -> Vec<(f64, f64)> {
    let pts: Vec<(f64, f64)> = (0..10)
        .map(|i| {
            let r = if i % 2 == 0 { 0.5 } else { 0.2 };
            let a = f64::from(i) * std::f64::consts::PI / 5.0;
            (0.5 + r * a.sin(), 0.5 - r * a.cos())
        })
        .collect();
    let bottom = pts.iter().map(|p| p.1).fold(0.0, f64::max);
    pts.into_iter().map(|(x, y)| (x, y / bottom)).collect()
}

/// A cylinder seen from the side: an elliptic top, with its near rim drawn, and an elliptic
/// bottom.
fn database(w: f64, h: f64) -> BezPath {
    let (rx, ry) = (w / 2.0, (h * 0.1).min(w * 0.25));
    let (k, kx) = (ry * QUARTER, rx * QUARTER);
    let mut p = BezPath::new();
    p.move_to((0.0, ry));
    p.curve_to((0.0, ry - k), (rx - kx, 0.0), (rx, 0.0));
    p.curve_to((rx + kx, 0.0), (w, ry - k), (w, ry));
    p.line_to((w, h - ry));
    p.curve_to((w, h - ry + k), (rx + kx, h), (rx, h));
    p.curve_to((rx - kx, h), (0.0, h - ry + k), (0.0, h - ry));
    p.close_path();
    // The top's near rim: a line, not a region.
    p.move_to((0.0, ry));
    p.curve_to((0.0, ry + k), (rx - kx, 2.0 * ry), (rx, 2.0 * ry));
    p.curve_to((rx + kx, 2.0 * ry), (w, ry + k), (w, ry));
    p
}

/// A cylinder lying on its side: an elliptic left end and an elliptic right end with its near rim
/// drawn.
fn queue(w: f64, h: f64) -> BezPath {
    let (rx, ry) = ((w * 0.1).min(h * 0.25), h / 2.0);
    let (kx, k) = (rx * QUARTER, ry * QUARTER);
    let mut p = BezPath::new();
    p.move_to((rx, 0.0));
    p.line_to((w - rx, 0.0));
    p.curve_to((w - rx + kx, 0.0), (w, ry - k), (w, ry));
    p.curve_to((w, ry + k), (w - rx + kx, h), (w - rx, h));
    p.line_to((rx, h));
    p.curve_to((rx - kx, h), (0.0, ry + k), (0.0, ry));
    p.curve_to((0.0, ry - k), (rx - kx, 0.0), (rx, 0.0));
    p.close_path();
    // The right end's near rim: a line, not a region.
    let c = w - rx;
    p.move_to((c, 0.0));
    p.curve_to((c - kx, 0.0), (c - rx, ry - k), (c - rx, ry));
    p.curve_to((c - rx, ry + k), (c - kx, h), (c, h));
    p
}

/// A page whose bottom edge waves.
fn document(w: f64, h: f64) -> BezPath {
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    p.line_to((w, 0.0));
    p.line_to((w, h * 0.86));
    p.curve_to((w * 0.7, h * 0.7), (w * 0.3, h * 1.04), (0.0, h * 0.86));
    p.close_path();
    p
}

/// Three pages stacked: a waving page in front and two behind it, up and to the right, filled as
/// one; the edges of the front two show across the pages behind them.
fn multiple_documents(w: f64, h: f64) -> BezPath {
    let d = w.min(h) * 0.08;
    let (fw, fh) = (w - 2.0 * d, h - 2.0 * d);
    // The front page's right edge ends here; the pages behind end d and 2d above it.
    let bottom = 2.0 * d + fh * 0.86;
    let mut p = BezPath::new();
    p.move_to((0.0, 2.0 * d));
    p.line_to((d, 2.0 * d));
    p.line_to((d, d));
    p.line_to((2.0 * d, d));
    p.line_to((2.0 * d, 0.0));
    p.line_to((w, 0.0));
    p.line_to((w, bottom - 2.0 * d));
    p.line_to((fw + d, bottom - 2.0 * d));
    p.line_to((fw + d, bottom - d));
    p.line_to((fw, bottom - d));
    p.line_to((fw, bottom));
    p.curve_to((fw * 0.7, 2.0 * d + fh * 0.7), (fw * 0.3, 2.0 * d + fh * 1.04), (0.0, bottom));
    p.close_path();
    // The front two pages' top and right edges: lines, not regions.
    for o in [0.0, d] {
        p.move_to((o + d, 2.0 * d - o));
        p.line_to((fw + o, 2.0 * d - o));
        p.line_to((fw + o, bottom - d - o));
    }
    p
}

/// The ellipse filling the box, closed so lines can follow it in the same path.
pub(crate) fn circle(w: f64, h: f64) -> BezPath {
    let mut p = Ellipse::from_rect(Rect::new(0.0, 0.0, w, h)).to_path(0.1);
    p.close_path();
    p
}

/// `outline` with straight `lines` across it (`[x0, y0, x1, y1]` in the unit box of `w` × `h`),
/// drawn as lines, not regions.
pub(crate) fn with_lines(mut p: BezPath, w: f64, h: f64, lines: &[[f64; 4]]) -> BezPath {
    for [x0, y0, x1, y1] in lines {
        p.move_to((x0 * w, y0 * h));
        p.line_to((x1 * w, y1 * h));
    }
    p
}

/// The stamps: round badges with a mark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stamp {
    #[default]
    ThumbsUp,
    Heart,
    PlusOne,
    Star,
    Question,
    Check,
}

/// One part of a stamp's mark: SVG path data on the badge's 40-unit box, filled or stroked.
pub struct MarkPart {
    pub d: &'static str,
    pub filled: bool,
}

/// A stamp badge's size.
pub const STAMP_SIZE: f64 = 40.0;

/// The object a stamp at `p` among `parent`'s layers sits on: the topmost layer whose shown box
/// holds `p` ([`each_stamp_layer`]), other than `except` and a section or group holding it.
/// Stickers sit on objects by the same rules.
pub fn stamp_target(doc: &crate::Document, parent: NodeId, p: Point, except: Option<NodeId>) -> Option<NodeId> {
    let mut on = None;
    each_stamp_layer(doc, parent, 0, &mut |id, b| {
        let hit = b.contains(p) && !except.is_some_and(|e| holds(doc, id, e));
        on = on.or(hit.then_some(id));
        hit
    });
    on
}

/// Calls `f` on the layers among `parent`'s that a stamp may sit on, topmost first, with their
/// boxes, until it returns true; whether it did. Those are its children other than stamps,
/// stickers, connectors and their labels and ink, and the layers in a section or group as it shows
/// them (a sorted sticky): above the section, also beyond its box (neither clips), and none while
/// it hides its contents.
fn each_stamp_layer(doc: &crate::Document, parent: NodeId, depth: usize, f: &mut dyn FnMut(NodeId, Rect) -> bool) -> bool {
    let Some(node) = doc.node(parent) else { return false };
    for &c in node.children.iter().rev() {
        let (Some(n), Some(b)) = (doc.node(c), doc.world_bounds(c)) else { continue };
        if !stamp_takes(doc, c) {
            continue;
        }
        if (depth < crate::MAX_RENDER_DEPTH && opens_to_stamps(n) && each_stamp_layer(doc, c, depth + 1, f)) || f(c, b) {
            return true;
        }
    }
    false
}

/// Whether layer `id` is stamp `stamp` or holds it: a stamp never sits on itself or on the section
/// or group it was sorted into.
fn holds(doc: &crate::Document, id: NodeId, stamp: NodeId) -> bool {
    id == stamp || doc.is_ancestor(id, stamp)
}

/// Whether [`each_stamp_layer`] looks in layer `n`: a section showing its contents, or a group.
fn opens_to_stamps(n: &crate::Node) -> bool {
    n.board.is_none() && !n.hides_contents() && matches!(n.kind, crate::NodeKind::Section { .. } | crate::NodeKind::Group)
}

/// What stamp `stamp` sits on with its middle at `p`, wherever it is: in a sticky or shape, that
/// object when `p` is on it; else the topmost layer beside it there ([`stamp_target`] among its
/// parent's layers: the page's, or a frame's for one inside it; one in a section or group, sorted
/// with its sticky, looks from where the search enters those). The importer, a stamp let go after
/// a move and the outline while it is dragged all decide by this.
pub fn stamp_target_of(doc: &crate::Document, stamp: NodeId, p: Point) -> Option<NodeId> {
    let parent = doc.node(stamp)?.parent?;
    if stamp_holder(doc, parent) {
        return doc.world_bounds(parent).is_some_and(|b| b.contains(p)).then_some(parent);
    }
    stamp_target(doc, stamp_search_root(doc, parent), p, Some(stamp))
}

/// Where the search for what a stamp in layer `parent` sits on starts: out of the sections and
/// groups [`stamp_target`] looks in, so a sorted stamp finds stickies in other groups.
pub fn stamp_search_root(doc: &crate::Document, mut parent: NodeId) -> NodeId {
    while let Some(up) = doc.node(parent).filter(|n| opens_to_stamps(n)).and_then(|n| n.parent) {
        parent = up;
    }
    parent
}

/// Whether a stamp inside layer `parent` sits on it: a sticky or shape holds the stamps in it.
pub fn stamp_holder(doc: &crate::Document, parent: NodeId) -> bool {
    doc.node(parent).and_then(|p| p.board.as_ref()).is_some_and(|b| matches!(b, BoardItem::Sticky { .. } | BoardItem::Shape { .. }))
}

/// Whether layer `id` is one a stamp may sit on: visible, and not a stamp, sticker, connector,
/// label or ink.
fn stamp_takes(doc: &crate::Document, id: NodeId) -> bool {
    doc.node(id).is_some_and(|n| {
        n.visible
            && !matches!(
                n.board,
                Some(BoardItem::Stamp { .. } | BoardItem::Sticker { .. } | BoardItem::Connector(_) | BoardItem::Label { .. } | BoardItem::Ink)
            )
    })
}

/// What [`stamp_target`] looks through among one parent's layers, with their boxes on the page,
/// worked out once for many stamps beside one another and filed by place: each box goes in the
/// cells of a grid over them all that it covers, or, covering more than [`StampTargets::SPREAD`]
/// cells, in a list looked at for every point. A point then looks only at its cell's boxes and that
/// list, and takes the topmost that holds it, as [`stamp_target`] does.
pub struct StampTargets {
    /// The layers, topmost first, and their boxes.
    targets: Vec<(NodeId, Rect)>,
    /// Per grid cell, row by row, the indices into `targets` of the boxes covering it, in order.
    cells: Vec<Vec<u32>>,
    /// The boxes covering too many cells to file, in order.
    wide: Vec<u32>,
    /// The grid's top left corner, a cell's size and how many cells a side.
    origin: Point,
    cell: (f64, f64),
    side: usize,
}

impl StampTargets {
    /// Most cells one box is filed in.
    pub const SPREAD: usize = 64;
    /// Most cells the grid has a side.
    const MAX_SIDE: usize = 256;

    /// The layers of `parent` a stamp may sit on.
    pub fn new(doc: &crate::Document, parent: NodeId) -> StampTargets {
        let mut targets: Vec<(NodeId, Rect)> = Vec::new();
        each_stamp_layer(doc, parent, 0, &mut |id, b| {
            targets.push((id, b));
            false
        });
        let all = targets.iter().map(|t| t.1).reduce(|a, b| a.union(b)).filter(|r| r.width().is_finite() && r.height().is_finite());
        let side = (targets.len() as f64).sqrt().ceil().clamp(1.0, Self::MAX_SIDE as f64) as usize;
        let mut index = StampTargets { targets, cells: vec![Vec::new(); side * side], wide: Vec::new(), origin: Point::ZERO, cell: (1.0, 1.0), side };
        let Some(all) = all else {
            index.wide = (0..index.targets.len() as u32).collect();
            return index;
        };
        index.origin = Point::new(all.x0, all.y0);
        index.cell = ((all.width() / side as f64).max(f64::MIN_POSITIVE), (all.height() / side as f64).max(f64::MIN_POSITIVE));
        for (i, (_, b)) in index.targets.iter().enumerate() {
            let (c0, r0) = index.slot(Point::new(b.x0, b.y0));
            let (c1, r1) = index.slot(Point::new(b.x1, b.y1));
            if (c1 - c0 + 1) * (r1 - r0 + 1) > Self::SPREAD {
                index.wide.push(i as u32);
                continue;
            }
            for r in r0..=r1 {
                for c in c0..=c1 {
                    index.cells[r * side + c].push(i as u32);
                }
            }
        }
        index
    }

    /// The grid cell (column, row) `p` falls in, the edge cells taking what is beyond them.
    fn slot(&self, p: Point) -> (usize, usize) {
        let at = |v: f64, from: f64, size: f64| {
            let i = ((v - from) / size).floor();
            if i.is_nan() { 0 } else { i.clamp(0.0, (self.side - 1) as f64) as usize }
        };
        (at(p.x, self.origin.x, self.cell.0), at(p.y, self.origin.y, self.cell.1))
    }

    /// The topmost layer whose box holds `p`, looking at no more than `budget` boxes (it counts
    /// down): `None` when the budget ran out before the answer was known.
    pub fn find(&self, p: Point, budget: &mut usize) -> Option<Option<NodeId>> {
        self.find_where(p, budget, |_| false)
    }

    /// [`Self::find`] for stamp `stamp`, as [`stamp_target_of`] decides: never the stamp itself
    /// nor a section or group holding it.
    pub fn find_for(&self, doc: &crate::Document, stamp: NodeId, p: Point, budget: &mut usize) -> Option<Option<NodeId>> {
        self.find_where(p, budget, |id| holds(doc, id, stamp))
    }

    fn find_where(&self, p: Point, budget: &mut usize, skip: impl Fn(NodeId) -> bool) -> Option<Option<NodeId>> {
        let (c, r) = self.slot(p);
        let mut first = |list: &[u32]| -> Option<Option<u32>> {
            for i in list {
                *budget = budget.checked_sub(1)?;
                let (id, b) = self.targets[*i as usize];
                if b.contains(p) && !skip(id) {
                    return Some(Some(*i));
                }
            }
            Some(None)
        };
        let filed = first(&self.cells[r * self.side + c])?;
        let wide = first(&self.wide)?;
        Some([filed, wide].into_iter().flatten().min().map(|i| self.targets[i as usize].0))
    }
}

/// A board table's look: the colour of its outline and lines, its first row's tint, the line's
/// weight, the room around a cell's text ([top, right, bottom, left]) and the least a cell is wide
/// or tall.
pub const TABLE_GRID: Color = Color::from_rgb8_const(0xCF, 0xCB, 0xC4);
pub const TABLE_HEADER: Color = Color::from_rgb8_const(0xF1, 0xEF, 0xEB);
pub const TABLE_LINE_W: f64 = 1.0;
pub const TABLE_CELL_PAD: [f64; 4] = [10.0, 12.0, 10.0, 12.0];
pub const TABLE_MIN_CELL: f64 = 40.0;

impl Stamp {
    pub const ALL: [Stamp; 6] = [Stamp::ThumbsUp, Stamp::Heart, Stamp::PlusOne, Stamp::Star, Stamp::Question, Stamp::Check];

    pub fn id(self) -> &'static str {
        match self {
            Stamp::ThumbsUp => "thumbsUp",
            Stamp::Heart => "heart",
            Stamp::PlusOne => "plusOne",
            Stamp::Star => "star",
            Stamp::Question => "question",
            Stamp::Check => "check",
        }
    }

    pub fn from_id(s: &str) -> Option<Stamp> {
        Stamp::ALL.into_iter().find(|b| b.id().eq_ignore_ascii_case(s))
    }

    pub fn label(self) -> &'static str {
        match self {
            Stamp::ThumbsUp => "Thumbs up",
            Stamp::Heart => "Heart",
            Stamp::PlusOne => "Plus one",
            Stamp::Star => "Star",
            Stamp::Question => "Question",
            Stamp::Check => "Check",
        }
    }

    /// The badge's colour (the mark is white on it).
    pub fn color(self) -> Color {
        match self {
            Stamp::ThumbsUp => Color::from_rgb8_const(0x3B, 0x82, 0xE8),
            Stamp::Heart => Color::from_rgb8_const(0xE5, 0x48, 0x5F),
            Stamp::PlusOne => Color::from_rgb8_const(0x2E, 0xA0, 0x63),
            Stamp::Star => Color::from_rgb8_const(0xEE, 0x9B, 0x1A),
            Stamp::Question => Color::from_rgb8_const(0x84, 0x5E, 0xD8),
            Stamp::Check => Color::from_rgb8_const(0x14, 0x96, 0x8C),
        }
    }

    /// The mark, drawn for FigCraft from lines, arcs and simple outlines.
    pub fn mark(self) -> &'static [MarkPart] {
        match self {
            // A cuff and a raised hand with its thumb up.
            Stamp::ThumbsUp => &[
                MarkPart { d: "M10.5 19 H15 V29 H10.5 Z", filled: true },
                MarkPart {
                    d: "M16.5 19 L20.6 11.4 C21.6 9.8 24.6 10.6 24.2 13 L23.4 17 H28.2 C29.8 17 30.9 18.5 30.4 20 L28.4 27.3 C28 28.4 27.1 29 25.9 29 H16.5 Z",
                    filled: true,
                },
            ],
            // Two round lobes meeting in a point.
            Stamp::Heart => &[MarkPart {
                d: "M20 29.5 C12.5 24.5 9.5 20.6 10.4 16.4 C11.3 12.2 16.8 11.2 20 15.4 C23.2 11.2 28.7 12.2 29.6 16.4 C30.5 20.6 27.5 24.5 20 29.5 Z",
                filled: true,
            }],
            Stamp::PlusOne => &[MarkPart { d: "M10 20 H20 M15 15 V25", filled: false }, MarkPart { d: "M24.5 15 L27.5 12.5 V27.5", filled: false }],
            Stamp::Star => &[MarkPart {
                d: "M20 10.5 L22.8 16.7 L29.5 17.4 L24.5 21.9 L25.9 28.6 L20 25.2 L14.1 28.6 L15.5 21.9 L10.5 17.4 L17.2 16.7 Z",
                filled: true,
            }],
            Stamp::Question => &[
                MarkPart { d: "M15.6 16.2 C15.6 10.6 24.4 10.6 24.4 16 C24.4 19.6 20 19.9 20 23.6", filled: false },
                MarkPart { d: "M18.2 28 A1.8 1.8 0 1 0 21.8 28 A1.8 1.8 0 1 0 18.2 28 Z", filled: true },
            ],
            Stamp::Check => &[MarkPart { d: "M12.5 20.5 L18 26 L28 14.5", filled: false }],
        }
    }
}

/// How a connector runs between its ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Routing {
    #[default]
    Straight,
    /// Right angles only: out of each end along its side's normal, turning once or twice, around
    /// the objects it joins when the short way would cross them.
    Elbow,
    /// One smooth curve, leaving and arriving along the sides' normals.
    Curved,
}

impl Routing {
    pub fn id(self) -> &'static str {
        match self {
            Routing::Straight => "straight",
            Routing::Elbow => "elbow",
            Routing::Curved => "curved",
        }
    }
    pub fn from_id(s: &str) -> Option<Routing> {
        [Routing::Straight, Routing::Elbow, Routing::Curved].into_iter().find(|r| r.id().eq_ignore_ascii_case(s))
    }
}

/// The side of an object a connector end is attached to (at its middle).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    /// The side facing the other end.
    #[default]
    Auto,
    Top,
    Right,
    Bottom,
    Left,
}

impl Side {
    pub fn from_id(s: &str) -> Option<Side> {
        Some(match s.to_ascii_lowercase().as_str() {
            "auto" => Side::Auto,
            "top" => Side::Top,
            "right" => Side::Right,
            "bottom" => Side::Bottom,
            "left" => Side::Left,
            _ => return None,
        })
    }

    /// The side's middle on `b`.
    pub fn point(self, b: Rect) -> Point {
        let c = b.center();
        match self {
            Side::Top => Point::new(c.x, b.y0),
            Side::Right => Point::new(b.x1, c.y),
            Side::Bottom => Point::new(c.x, b.y1),
            Side::Left => Point::new(b.x0, c.y),
            Side::Auto => c,
        }
    }

    pub fn horizontal(self) -> bool {
        matches!(self, Side::Left | Side::Right)
    }

    /// The way out of the side (y down; none for [`Side::Auto`]).
    pub fn normal(self) -> Vec2 {
        match self {
            Side::Top => Vec2::new(0.0, -1.0),
            Side::Right => Vec2::new(1.0, 0.0),
            Side::Bottom => Vec2::new(0.0, 1.0),
            Side::Left => Vec2::new(-1.0, 0.0),
            Side::Auto => Vec2::ZERO,
        }
    }
}

/// One end of a connector: attached to a layer, or a free point on the page.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum End {
    Node {
        node: NodeId,
        #[serde(default)]
        side: Side,
        /// Where on the layer it sits by hand, as fractions of its box (`None`: on its side).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<[f64; 2]>,
    },
    Point {
        x: f64,
        y: f64,
    },
}

impl End {
    pub fn node(&self) -> Option<NodeId> {
        match self {
            End::Node { node, .. } => Some(*node),
            End::Point { .. } => None,
        }
    }
}

/// A connector's path as reshaped by hand. Its numbers are measured from the middle of the
/// connector's two ends, so the shape travels with what the connector joins.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConnectorPath {
    /// An elbow's straight runs, each at right angles to the one before: whether the first runs
    /// across (else up or down), and where the runs between the first and last lie (x of one that
    /// runs up or down, y of one that runs across). The first and last lie on the ends.
    Runs { across: bool, at: Vec<f64> },
    /// How far a curve's middle was moved.
    Bow { x: f64, y: f64 },
    /// A straight line's own bend points, in order from the start: each as `[x, y]` from the
    /// middle of the ends' centres (a free end's point, the middle of an attached layer's box, or
    /// where an end placed by hand sits), so the bends travel with what the line joins.
    Bends { at: Vec<[f64; 2]> },
}

impl ConnectorPath {
    /// The line style the path was shaped in.
    pub fn routing(&self) -> Routing {
        match self {
            ConnectorPath::Runs { .. } => Routing::Elbow,
            ConnectorPath::Bow { .. } => Routing::Curved,
            ConnectorPath::Bends { .. } => Routing::Straight,
        }
    }
}

/// What a connector joins and how it runs (its arrowheads are its stroke's caps).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Connector {
    pub from: End,
    pub to: End,
    #[serde(default)]
    pub routing: Routing,
    /// Its path as reshaped by hand; `None`: routed by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<ConnectorPath>,
    /// A mind map's branch: `from` is the parent, `to` the child. The map's shape is read from these.
    #[serde(default, skip_serializing_if = "crate::node::is_default")]
    pub branch: bool,
}

/// Point each of an object's parts that was copied at its copy.
fn remap_parts<const N: usize>(parts: [&mut Option<NodeId>; N], map: &std::collections::BTreeMap<NodeId, NodeId>) {
    for part in parts.into_iter().flatten() {
        if let Some(m) = map.get(part) {
            *part = *m;
        }
    }
}
