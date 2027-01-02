//! The sets board shapes come in, which the More shapes panel shows and searches, and the outlines
//! only those sets have: architecture and network symbols, UML symbols, and
//! journey and site map blocks, all drawn for FigCraft.

use figcraft_geom::kurbo::{Ellipse, RoundedRect};
use figcraft_geom::{BezPath, Rect, Shape};

use crate::BoardShape;
use crate::board::{circle, with_lines};

/// A set of board shapes, as the More shapes panel groups them. A shape can be in more than one
/// (the database is a flowchart symbol and an architecture one).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShapeSet {
    Basic,
    Flowchart,
    Architecture,
    Uml,
    Journey,
}

impl ShapeSet {
    pub const ALL: [ShapeSet; 5] = [ShapeSet::Basic, ShapeSet::Flowchart, ShapeSet::Architecture, ShapeSet::Uml, ShapeSet::Journey];

    /// The id used in commands, and the English name shown in the UI.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            ShapeSet::Basic => ("basic", "Basic shapes"),
            ShapeSet::Flowchart => ("flowchart", "Flowchart"),
            ShapeSet::Architecture => ("architecture", "Architecture and network"),
            ShapeSet::Uml => ("uml", "UML diagrams"),
            ShapeSet::Journey => ("journey", "Journey and site map"),
        }
    }

    pub fn id(self) -> &'static str {
        self.names().0
    }

    pub fn label(self) -> &'static str {
        self.names().1
    }

    pub fn from_id(s: &str) -> Option<ShapeSet> {
        ShapeSet::ALL.into_iter().find(|k| k.id().eq_ignore_ascii_case(s))
    }

    /// Its shapes, in the order they show.
    pub fn shapes(self) -> &'static [BoardShape] {
        use BoardShape::*;
        match self {
            ShapeSet::Basic => &[
                Rectangle,
                RoundedRectangle,
                Ellipse,
                Diamond,
                Triangle,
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
                Chevron,
                SpeechBubble,
            ],
            ShapeSet::Flowchart => &[
                Database,
                Queue,
                Document,
                MultipleDocuments,
                File,
                Folder,
                PredefinedProcess,
                ManualInput,
                InternalStorage,
                Shield,
                SummingJunction,
                Or,
            ],
            ShapeSet::Architecture => &[Server, Database, Cloud, User, Queue, Firewall, Browser, MobileDevice, ErdEntity],
            ShapeSet::Uml => &[Action, Diamond, State, FinalNode, SendSignal, ReceiveSignal, UmlClass],
            ShapeSet::Journey => &[User, Page, PageGroup, Milestone, Chevron, SpeechBubble, ArrowRight],
        }
    }

    /// The sets with the shapes in them that `query` finds ([`ShapeSet::finds`]), in order,
    /// leaving out sets with none; every set, whole, for an empty query.
    pub fn search(query: &str) -> Vec<(ShapeSet, Vec<BoardShape>)> {
        ShapeSet::ALL
            .into_iter()
            .map(|set| (set, set.shapes().iter().copied().filter(|b| set.finds(*b, query)).collect::<Vec<_>>()))
            .filter(|(_, shapes)| !shapes.is_empty())
            .collect()
    }

    /// The original UML group name remains searchable for its activity and state symbols.
    pub fn search_alias(self, shape: BoardShape) -> Option<&'static str> {
        (self == ShapeSet::Uml && shape != BoardShape::UmlClass).then_some("UML activity and state")
    }

    /// Whether search `query` finds `shape` in this set: every word of it is part of the shape's
    /// English name or its other words, or of this set's name (not another set's, so a set's name
    /// finds only the shapes under it), ignoring case. An empty query finds every shape.
    pub fn finds(self, shape: BoardShape, query: &str) -> bool {
        let hay = format!("{} {} {} {}", shape.label(), shape.keywords(), self.label(), self.search_alias(shape).unwrap_or_default()).to_lowercase();
        query.split_whitespace().all(|w| hay.contains(&w.to_lowercase()))
    }
}

impl BoardShape {
    /// Other English words it is searched by, besides its name and its set's name.
    fn keywords(self) -> &'static str {
        match self {
            BoardShape::Database => "data storage sql store table",
            BoardShape::Queue => "messages buffer stream topic",
            BoardShape::Server => "host computer machine backend service",
            BoardShape::Cloud => "internet hosting provider network",
            BoardShape::User => "person actor persona customer people",
            BoardShape::Firewall => "security wall network",
            BoardShape::Browser => "web website window app",
            BoardShape::MobileDevice => "phone tablet app",
            BoardShape::UmlClass => "attributes methods operations object",
            BoardShape::ErdEntity => "relationship diagram schema table key",
            BoardShape::Action => "activity task step",
            BoardShape::State => "status",
            BoardShape::FinalNode => "end stop final",
            BoardShape::SendSignal => "message event output",
            BoardShape::ReceiveSignal => "message event accept input",
            BoardShape::Page => "screen website",
            BoardShape::PageGroup => "section pages screens",
            BoardShape::Milestone => "flag goal",
            BoardShape::Diamond => "decision choice",
            BoardShape::Chevron => "stage step phase",
            BoardShape::SpeechBubble => "quote comment thought",
            _ => "",
        }
    }
}

/// A circle of radius `r` about (`x`, `y`), closed so lines can follow it in the same path.
fn dot(x: f64, y: f64, r: f64) -> BezPath {
    let mut p = Ellipse::from_rect(Rect::new(x - r, y - r, x + r, y + r)).to_path(0.1);
    p.close_path();
    p
}

/// A rack unit: a box with a band at the top holding two drive slots and a light.
pub(crate) fn server(w: f64, h: f64) -> BezPath {
    let mut p = with_lines(Rect::new(0.0, 0.0, w, h).to_path(0.1), w, h, &[[0.0, 0.24, 1.0, 0.24], [0.1, 0.09, 0.55, 0.09], [0.1, 0.16, 0.55, 0.16]]);
    p.extend(dot(w * 0.82, h * 0.12, (w.min(h) * 0.04).min(h * 0.08)));
    p
}

/// A cloud: a flat base under a big lobe and a smaller one each side.
pub(crate) fn cloud(w: f64, h: f64) -> BezPath {
    let at = |x: f64, y: f64| (x * w, y * h);
    let mut p = BezPath::new();
    // Each side's middle, where connectors attach, is on the outline: the side lobes reach the
    // box's edges at half its height and the big lobe its top at half its width.
    p.move_to(at(0.2, 1.0));
    p.curve_to(at(0.08, 1.0), at(0.0, 0.8), at(0.0, 0.5));
    p.curve_to(at(0.0, 0.38), at(0.1, 0.3), at(0.24, 0.32));
    p.curve_to(at(0.26, 0.12), at(0.38, 0.0), at(0.5, 0.0));
    p.curve_to(at(0.66, 0.0), at(0.78, 0.12), at(0.8, 0.3));
    p.curve_to(at(0.92, 0.3), at(1.0, 0.4), at(1.0, 0.5));
    p.curve_to(at(1.0, 0.8), at(0.92, 1.0), at(0.8, 1.0));
    p.close_path();
    p
}

/// A person: a round head over rounded shoulders, the text on the body. The shoulders reach the
/// box's sides at half its height, where connectors attach.
pub(crate) fn user(w: f64, h: f64) -> BezPath {
    let r = (w * 0.2).min(h * 0.2);
    let mut p = Ellipse::from_rect(Rect::new(w / 2.0 - r, 0.0, w / 2.0 + r, 2.0 * r)).to_path(0.1);
    p.close_path();
    let at = |x: f64, y: f64| (x * w, y * h);
    p.move_to(at(0.0, 1.0));
    p.line_to(at(0.0, 0.5));
    p.curve_to(at(0.0, 0.46), at(0.2, 0.42), at(0.5, 0.42));
    p.curve_to(at(0.8, 0.42), at(1.0, 0.46), at(1.0, 0.5));
    p.line_to(at(1.0, 1.0));
    p.close_path();
    p
}

/// A box with two rows of bricks along its top.
pub(crate) fn firewall(w: f64, h: f64) -> BezPath {
    with_lines(
        Rect::new(0.0, 0.0, w, h).to_path(0.1),
        w,
        h,
        &[
            [0.0, 0.14, 1.0, 0.14],
            [0.0, 0.28, 1.0, 0.28],
            [0.33, 0.0, 0.33, 0.14],
            [0.67, 0.0, 0.67, 0.14],
            [0.17, 0.14, 0.17, 0.28],
            [0.5, 0.14, 0.5, 0.28],
            [0.83, 0.14, 0.83, 0.28],
        ],
    )
}

/// A window with a title bar holding three buttons.
pub(crate) fn browser(w: f64, h: f64) -> BezPath {
    let mut p = with_lines(RoundedRect::new(0.0, 0.0, w, h, w.min(h) * 0.04).to_path(0.1), w, h, &[[0.0, 0.16, 1.0, 0.16]]);
    let r = (w * 0.025).min(h * 0.04);
    for i in 0..3 {
        p.extend(dot(w * 0.06 + f64::from(i) * 3.2 * r, h * 0.08, r));
    }
    p
}

/// A phone: a rounded body with a speaker slot at the top and a button at the bottom.
pub(crate) fn mobile_device(w: f64, h: f64) -> BezPath {
    let mut p = with_lines(RoundedRect::new(0.0, 0.0, w, h, w.min(h) * 0.14).to_path(0.1), w, h, &[[0.4, 0.07, 0.6, 0.07]]);
    p.extend(dot(w * 0.5, h * 0.91, (w.min(h) * 0.04).min(h * 0.05)));
    p
}

/// The end of an activity: a ring around a circle.
pub(crate) fn final_node(w: f64, h: f64) -> BezPath {
    let mut p = circle(w, h);
    let mut inner = Ellipse::from_rect(Rect::new(w * 0.2, h * 0.2, w * 0.8, h * 0.8)).to_path(0.1);
    inner.close_path();
    p.extend(inner);
    p
}

/// Two pages, one behind the other up and to the right, filled as one; the front page's top and
/// right edges show across the one behind.
pub(crate) fn page_group(w: f64, h: f64) -> BezPath {
    let d = w.min(h) * 0.1;
    let mut p = BezPath::new();
    p.move_to((0.0, d));
    p.line_to((d, d));
    p.line_to((d, 0.0));
    p.line_to((w, 0.0));
    p.line_to((w, h - d));
    p.line_to((w - d, h - d));
    p.line_to((w - d, h));
    p.line_to((0.0, h));
    p.close_path();
    p.move_to((d, d));
    p.line_to((w - d, d));
    p.line_to((w - d, h - d));
    p
}

/// A banner with a notched end on a post standing on a short base, the text on the banner. Each
/// side's middle, where connectors attach, is on the outline: the banner's left edge and its
/// notch's point on the right, its top, and the foot of the post in the middle of the bottom.
pub(crate) fn milestone(w: f64, h: f64) -> BezPath {
    let at = |x: f64, y: f64| (x * w, y * h);
    let mut p = BezPath::new();
    p.move_to(at(0.0, 0.0));
    p.line_to(at(1.0, 0.0));
    p.line_to(at(0.86, 0.25));
    p.line_to(at(1.0, 0.5));
    p.line_to(at(1.0, 0.6));
    p.line_to(at(0.0, 0.6));
    p.close_path();
    p.move_to(at(0.5, 0.6));
    p.line_to(at(0.5, 1.0));
    p.move_to(at(0.35, 1.0));
    p.line_to(at(0.65, 1.0));
    p
}
