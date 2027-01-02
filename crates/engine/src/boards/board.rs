//! Boards: files for thinking together, with sticky notes, shapes with text, connectors, ink and
//! stamps. Board objects are ordinary layers with a [`BoardItem`] on them; [`settle_text`] and
//! [`settle_routes`] keep what follows from it (a sticky's text size, a shape's text room,
//! connectors' routes and their labels) up to date in the normalize pass, so local edits, undo and
//! live-session edits from others all end in the same geometry.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_color::{BlendMode, Color, Paint};
use figcraft_doc::{
    AutoLayout, BOARD_COLORS, BoardItem, BoardShape, Connector, Constraints, CrossAlign, DocError, Document, Effect, EffectKind, End, FileKind,
    HConstraint, LayoutMode, MainAlign, Node, NodeId, NodeKind, Routing, STAMP_SIZE, Shadow, Side, Sizing, Stamp, StrokeAlign, StrokeCap, StrokeJoin,
    TextAlignH, TextAutoResize, TextData, VConstraint, VectorNetwork, board_color,
};
use figcraft_geom::kurbo::PathEl;
use figcraft_geom::{Affine, BezPath, Point, Rect, Shape};
use serde_json::{Value, json};

use crate::cmd::CommandSpec;
use crate::params::{boolean, color_of, get, id, id_of, num, num_or, opt_id, req_num, req_string, req_targets, string};
use crate::tools::{Gesture, PointerEvent, ToolId};
use crate::{EngineError, Result, Session, bad, spec, textedit};

mod code;
mod connectors;
mod derived;
mod edit;
mod emote;
mod ink;
mod ink_shape;
mod items;
mod link;
mod mention;
mod mindmap;
mod pens;
mod reshape;
mod sort;
mod stack;
mod sticker;
mod tape;
mod tools;

pub use code::is_code_text;
pub(crate) use code::{make_code_block, settle_code};
pub(crate) use connectors::end_handle_at;
pub use connectors::{END_HANDLE_PX, selected_connector_ends};
use connectors::{connector_cmd, reattach};
pub use derived::{cuts_text, route};
pub(crate) use derived::{refit_after_layout, settle_routes, settle_stamps, settle_text, shape_widths};
pub use emote::{EMOTE_GAP, EMOTE_SECS, Emote, EmoteBurst};
pub(crate) use emote::{record as record_emote, session_emote_cmd};
pub(crate) use figcraft_doc::stamp_target;
pub(crate) use ink_shape::{InkHold, preview_points};
pub use link::web_address;
pub use mention::{board_reads, count_board_read, mention_people, mention_people_with, takes_mentions};
pub(crate) use pens::read as read_pens;
pub use pens::{InkPen, MAX_PENS, active_pen};
pub use sticker::{
    LibrarySticker, MAX_RECENT_STICKERS, StickerLibrary, StickerRef, library_stickers, matching_stickers, recent_stickers, specs as sticker_specs,
    sticker_libraries, sticker_matches,
};
pub(crate) use sticker::{read_recents as read_sticker_recents, recents_mark as sticker_recents_mark, settle_recents as settle_sticker_recents};
pub use tape::{TAPE_OPACITY, specs as tape_specs};

/// Whether the selection `sel` is one code block (only its width is kept) or one strip of washi
/// tape (only its length changes, along its own axis): its box has only its left and right edges
/// to drag, the middles of a strip's torn ends.
pub fn width_only(doc: &Document, sel: &[NodeId]) -> bool {
    matches!(sel, [id] if doc.node(*id).is_some_and(|n| matches!(n.board, Some(BoardItem::CodeBlock { .. } | BoardItem::Tape { .. }))))
}

/// A board read from another app's file: what the normalize pass keeps on code blocks (plain code
/// coloured by its language, and its line numbers) is worked out for every block, and every mind
/// map is laid out with its branches routed, as none was edited here yet.
pub(crate) fn settle_imported(doc: &mut Document) {
    let blocks: BTreeSet<NodeId> = doc.nodes().filter(|n| matches!(n.board, Some(BoardItem::CodeBlock { .. }))).map(|n| n.id).collect();
    if !blocks.is_empty() {
        code::settle_code(doc, &blocks);
    }
    let nodes: BTreeSet<NodeId> = doc.nodes().filter(|n| matches!(n.board, Some(BoardItem::MindNode { .. }))).map(|n| n.id).collect();
    mindmap::settle_imported_maps(doc, &nodes);
}

/// The topmost sticky or shape at `p` on `page`, other than `except`, sections and frames looked
/// into: what a "+" handle dragged onto it joins (#1919).
pub fn sticky_or_shape_at(doc: &Document, page: NodeId, p: Point, except: Option<NodeId>) -> Option<NodeId> {
    fn find(doc: &Document, id: NodeId, p: Point, except: Option<NodeId>, depth: usize) -> Option<NodeId> {
        let n = doc.node(id)?;
        for c in n.children.iter().rev() {
            let Some(k) = doc.node(*c) else { continue };
            if !k.visible {
                continue;
            }
            match k.board {
                Some(BoardItem::Sticky { .. } | BoardItem::Shape { .. }) => {
                    if Some(*c) != except && doc.world_bounds(*c).is_some_and(|b| b.contains(p)) {
                        return Some(*c);
                    }
                }
                // Not a board object of its own (a section, a frame): what is inside it may be.
                None if depth < 32 => {
                    if let Some(hit) = find(doc, *c, p, except, depth + 1) {
                        return Some(hit);
                    }
                }
                _ => {}
            }
        }
        None
    }
    find(doc, page, p, except, 0)
}
pub(crate) use edit::{copied_items, copy_map, rejoin};
use edit::{fit_shapes, label_cmd, set_color, set_style};
pub use edit::{label_of, label_size};
pub use items::{CONNECTED_GAP, connected_place};
pub use items::{STICKY_TEXT_SIZE, edit_text, owner_of_text, text_of};
use items::{add_connected, ink_cmd, next_sticky, shape_cmd, stamp_cmd, sticky_cmd};
pub(crate) use items::{add_text, soft_shadow};
pub use mindmap::{
    MIND_IMAGE_MAX, MIND_MAX_PASTED, MindFold, MindSides, OutlineRow, OutlineStep, mind_child_sides, mind_fold, mind_folded_nodes, mind_has_image,
    mind_image_of, mind_node_target, mind_outline, mind_sibling, mind_sides, outline_drop, outline_step, pasted_topics,
};
pub(crate) use mindmap::{hidden_by_fold, set_visible, settle_mind_maps};
pub(crate) use reshape::path_handle_at;
pub use reshape::{bend_of, selected_connector_handles};
pub(crate) use stack::settle_stacks;
pub use stack::{STACK_MAX, STACK_STEP, is_stack, select_stacks, stack_drops, stack_of, stack_stickies};

/// Why a board command refuses on a design file.
pub const NEEDS_BOARD: &str = "this is for boards: make one with File ▸ New board";
/// Why prototyping and Dev Mode refuse on a board.
pub const NOT_ON_BOARDS: &str = "boards have no prototypes or Developer Mode: use a design file for those";

/// A sticky note's side (it grows taller for long notes).
pub const STICKY: f64 = 200.0;
const STICKY_PAD: f64 = 16.0;
/// The room between a sticky and the next one made beside it.
const STICKY_GAP: f64 = 24.0;
/// A new shape's size.
pub const SHAPE: f64 = 160.0;
/// Text on board objects, and the author line under a sticky's note.
pub(crate) const INK: Color = Color::from_rgb8_const(0x1E, 0x1E, 0x1E);
const AUTHOR_INK: Color = Color::from_rgb8_const(0x5C, 0x5A, 0x55);
/// Connectors' default colour and weight.
const LINE: Color = Color::from_rgb8_const(0x3A, 0x39, 0x36);
const LINE_WEIGHT: f64 = 2.0;
/// Marker and highlighter strokes: (weight, opacity).
const MARKER: (f64, f32) = (4.0, 1.0);
const HIGHLIGHTER: (f64, f32) = (20.0, 0.45);
/// The ink colours the drawing tools offer (`tool.ink`): name and colour.
pub const INK_COLORS: [(&str, Color); 8] = [
    ("black", INK),
    ("gray", Color::from_rgb8_const(0x8A, 0x88, 0x83)),
    ("red", Color::from_rgb8_const(0xE0, 0x3E, 0x3E)),
    ("orange", Color::from_rgb8_const(0xF2, 0x86, 0x1F)),
    ("yellow", Color::from_rgb8_const(0xFF, 0xD2, 0x1F)),
    ("green", Color::from_rgb8_const(0x2F, 0xA8, 0x4F)),
    ("blue", Color::from_rgb8_const(0x2D, 0x7F, 0xF9)),
    ("violet", Color::from_rgb8_const(0x8B, 0x5C, 0xF6)),
];
/// The stroke weights `tool.ink` takes.
pub const INK_WEIGHTS: std::ops::RangeInclusive<f64> = 0.1..=100.0;

/// The five stroke widths the ink bar offers for `tool` (#2641), finest first: each tool's own
/// weight at first is among them.
pub fn ink_widths(tool: ToolId) -> [f64; 5] {
    if tool == ToolId::Highlighter { [8.0, 12.0, HIGHLIGHTER.0, 32.0, 48.0] } else { [1.0, 2.0, MARKER.0, 8.0, 16.0] }
}
/// How far the eraser reaches around the pointer (screen pixels).
pub const ERASER_PX: f64 = 8.0;
/// The point eraser's sizes (`tool.eraser {size}`): name and how far it reaches around the pointer
/// (screen pixels).
pub const ERASER_SIZES: [(&str, f64); 3] = [("small", 4.0), ("medium", 10.0), ("large", 20.0)];

/// What the Eraser takes (#2641): every stroke it touches, whole, or only the part of a stroke
/// under it, cutting the stroke there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EraserMode {
    #[default]
    Stroke,
    Point,
}

impl EraserMode {
    pub fn id(self) -> &'static str {
        match self {
            EraserMode::Stroke => "stroke",
            EraserMode::Point => "point",
        }
    }
}
/// The text sizes the contextual bar offers.
pub const TEXT_SIZES: [(&str, f64); 4] = [("S", 12.0), ("M", 16.0), ("L", 24.0), ("XL", 36.0)];
/// The text sizes a sticky's menu offers (FigJam's, measured 2026-11-12): name and size.
pub const STICKY_SIZES: [(&str, f64); 5] = [("Small", 16.0), ("Medium", 24.0), ("Large", 40.0), ("Extra large", 64.0), ("Huge", 96.0)];

/// The board tools' choices: the colour new stickies get, the shape and stamp the tools place,
/// how new connectors run and the marker's and highlighter's colours and weights.
#[derive(Clone, Debug)]
pub struct BoardTool {
    pub sticky: Color,
    /// The text size new stickies get (the last one chosen on a sticky).
    pub sticky_size: f64,
    pub shape: BoardShape,
    pub stamp: Stamp,
    /// The sticker the Stamp tool places instead of a stamp (built in or from a library), when one
    /// was picked.
    pub sticker: Option<StickerRef>,
    pub routing: Routing,
    pub marker: Color,
    pub highlighter: Color,
    pub marker_weight: f64,
    pub highlighter_weight: f64,
    /// What the Eraser takes, and how far the point eraser reaches (screen pixels).
    pub eraser: EraserMode,
    pub eraser_size: f64,
    /// The pattern and colour the tape tool lays.
    pub tape: figcraft_doc::TapePattern,
    pub tape_color: Color,
}

impl BoardTool {
    /// How far the Eraser reaches around the pointer (screen pixels).
    pub fn eraser_reach(&self) -> f64 {
        match self.eraser {
            EraserMode::Stroke => ERASER_PX,
            EraserMode::Point => self.eraser_size,
        }
    }
}

impl BoardTool {
    /// A board ink tool's current colour, stroke width and opacity.
    pub fn ink_style(&self, highlighter: bool) -> (Color, f64, f32) {
        let opacity = if highlighter { HIGHLIGHTER.1 } else { MARKER.1 };
        if highlighter { (self.highlighter, self.highlighter_weight, opacity) } else { (self.marker, self.marker_weight, opacity) }
    }
}

impl Default for BoardTool {
    fn default() -> Self {
        let first = BOARD_COLORS.first().map_or(Color::WHITE, |c| c.1);
        Self {
            sticky: first,
            sticky_size: STICKY_TEXT_SIZE,
            shape: BoardShape::Rectangle,
            stamp: Stamp::ThumbsUp,
            sticker: None,
            routing: Routing::Elbow,
            marker: INK,
            highlighter: Color::from_rgb8_const(0xFF, 0xD2, 0x1F),
            marker_weight: MARKER.0,
            highlighter_weight: HIGHLIGHTER.0,
            eraser: EraserMode::Stroke,
            eraser_size: ERASER_SIZES[1].1,
            tape: figcraft_doc::TapePattern::default(),
            tape_color: board_color("pink").unwrap_or(Color::WHITE),
        }
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "board.sticky",
            "Sticky note",
            "{x, y (its top-left, in the parent), text?, color? (yellow|orange|red|pink|violet|blue|green|gray or hex; default the sticky tool's), fontSize? (1 to 1000; default the sticky tool's, 16 at first), author? (a name, or false for none; default yours), parent?} → {id, text}",
            true,
            sticky_cmd
        ),
        spec!(
            "board.nextSticky",
            "Next sticky note",
            "{id? (a sticky, shape, code block or mind map node; default the selected or edited one), side?: right|below|left|above (default right), edit? (start typing in it; default false)} → {id, text, connector?}  a sticky of the same colour beside a sticky; after a shape, the next shape joined to it by a connector, as board.addConnected; after a code block, the next code block beside it (128 away), as wide and in the same language, not joined; after a mind map node, its next sibling, as board.mindMapAdd {relation: sibling}",
            true,
            next_sticky
        ),
        spec!(
            "board.addConnected",
            "Add connected shape",
            "{id? (a sticky or shape; default the selected or edited one), side?: right|below|left|above (default right), at? ([x, y] on the page: the next one's centre, anywhere, instead of its place on that side; the connector then leaves by `side` and arrives by the side facing it), shape? (sticky or a board.shape kind: what the next one is; default the same kind as this one; a shape after a shape keeps its size), style?: straight|elbow|curved (the connector's, as board.setStyle; default the Connector tool's), edit? (start typing in it; default false)} → {id, text, connector}  the next one of the same kind, size and colour on that side, joined by a connector",
            true,
            add_connected
        ),
        spec!(
            "board.shape",
            "Shape with text",
            "{shape? (a kind board.shapes lists: rectangle|roundedRectangle|ellipse|diamond|…|database|queue|…|server|cloud|user|…; default the Shapes tool's), x, y (its top-left in the parent), width?, height? (default 160), text?, color?, parent?} → {id, text}",
            true,
            shape_cmd
        ),
        spec!(
            "board.shapes",
            "List shapes",
            "{query? (words each part of a shape's name, another word for it or its set's name, any case; default every shape)} → [{set, name, shapes: [{id, name}]}]  the sets of shapes with text (basic, flowchart, architecture, uml, journey), each with the kinds board.shape takes; sets with nothing found are left out",
            false,
            shapes_cmd
        ),
        spec!(
            "board.moreShapes",
            "More shapes",
            "{}  opens the More shapes panel beside the board (the app); a minimized interface (view.minimize) shows its sidebars again so the panel can show",
            false,
            |s, _| {
                require(s, "board.moreShapes")?;
                s.ds_mut()?.view.ui_minimized = false;
                s.request_ui("panel.moreShapes", json!({}));
                Ok(json!({}))
            }
        ),
        spec!(
            "board.connector",
            "Connector",
            "{from, to (each a layer id or {x, y} on the page), fromSide?, toSide? (auto|top|right|bottom|left), fromAt?, toAt? ([x, y] on the layer, fractions of its box), style?: straight|elbow|curved, startCap?, endCap? (none|lineArrow|triangleArrow|circleFilled|diamondFilled…; default an arrow at the end), label?} → {id, label?}  a line that follows the layers it joins",
            true,
            connector_cmd
        ),
        spec!(
            "board.reattach",
            "Reattach connector",
            "{id? (a connector; default the selection), end: from|to, target (a layer id, or {x, y} on the page to leave the end free), side? (auto|top|right|bottom|left), at? ([x, y] on the layer, fractions of its box)} → {id}  moves one end of a connector",
            true,
            reattach
        ),
        spec!(
            "board.reshape",
            "Reshape connector",
            "{id? (a connector; default the selection), portion (0 is the first run of an elbow, or a curve's middle; on a straight line 2k is the middle of run k, which adds a bend there, and 2k+1 is bend k, which moves), x, y (where it moves to on the page; a first or last run gets an extra run to stay on its end)} → {id}",
            true,
            reshape::reshape
        ),
        spec!(
            "board.removeBend",
            "Remove connector bend",
            "{id? (a straight connector; default the selection), bend? (0 is its first bend; default every bend)} → {id, bends (how many are left)}  the line runs straight where the bend was",
            true,
            reshape::remove_bend
        ),
        spec!(
            "board.mindMap",
            "Mind map",
            "{x?, y? (the first node's top-left in the parent; default the middle of the view), text? (default Topic), children? (their texts, at most 20; default Idea 1, Idea 2, Idea 3), parent?, edit? (start typing in the first node; default false)} → {id, text, children: [{id, text, connector}...]}  a first node with children on its right, joined by branches; the map lays itself out",
            true,
            mindmap::mind_map_cmd
        ),
        spec!(
            "board.mindMapAdd",
            "Add mind map node",
            "{id? (a mind map node; default the selected or edited one), relation?: child|sibling (default child), side?: right|left|down (a child's way: its node's own; a first node's right or left unless an org chart, any when it has no children; default the map's side, the shorter on both sides), text?, edit? (start typing in it; default false)} → {id, text, connector}  a child after the node's other children on its side, or a sibling right after it; the map lays itself out again",
            true,
            mindmap::mind_map_add
        ),
        spec!(
            "board.mindMapBranchColor",
            "Set mind map branch colour",
            "{id? (a mind map node; default the selected or edited one), color (a board colour name or hex)} → {ids}  colour the line into the node and every line below it, including folded branches; a new child follows its parent's incoming solid colour",
            true,
            mindmap::mind_map_branch_color
        ),
        spec!(
            "board.mindMapLayout",
            "Mind map layout",
            "{id? (a mind map node; default the selected or edited one), layout: right|left|both|down} → {id (the map's first node), layout}  the sides of the first node its map grows on, or down from it as an org chart with right-angled lines: on both, the first half of its children (right ones then left ones, top to bottom) go on the right and the rest on the left; every node keeps its parent and its place among its siblings, and the map lays itself out again",
            true,
            mindmap::mind_map_layout
        ),
        spec!(
            "board.mindMapOutline",
            "Mind map outline",
            "{id? (a mind map node; default the selected or edited one)} → {rows: [{id, depth, text}]}  the map as an indented list: its first node (depth 0), then every node under it depth first, siblings in the map's order (the right side top to bottom, then the left side, then an org chart's row left to right)",
            false,
            mindmap::mind_map_outline
        ),
        spec!(
            "board.mindMapMove",
            "Move in mind map",
            "{id (a mind map node, not a first one), parent? (a node of the same map, not under it; default its own), index? (its place among the parent's other children in outline order, a whole number from 0 to their count; default the end)} → {id, parent, index}  the node and everything under it hang from that parent there, growing the way of the sibling it lands next to, and the map lays itself out again in that order; a node dragged onto another node or between two siblings on the canvas runs it",
            true,
            mindmap::mind_map_move
        ),
        spec!(
            "board.mindMapFold",
            "Fold mind map branch",
            "{id? (a mind map node with nodes under it; default the selected or edited one), folded? (default: the other way)} → {id, folded, count (the nodes under it)}  folded, its branches and every node under them are hidden and the map lays itself out without them (the outline still lists them); unfolded, they show again; a child added under a folded node, or a node moved there, opens it",
            true,
            mindmap::mind_map_fold
        ),
        spec!(
            "board.mindMapPaste",
            "Paste topics",
            "{id? (a mind map node; default the selected or edited one), text (one topic a line: a tab or two spaces more than the line above hangs it under that line; leading -, *, • and 1. markers and blank lines are dropped; at least two topics, at most 200, none deeper than 64 levels below the map's first node, none longer than 500 characters), relation?: child|sibling (default sibling while typing in that node, else child; the first node takes children)} → {ids, more (lines past the 200th were left out)}  the topics in order as the node's last children (on a first node with children on both sides, all on its left after them, last in outline order) or right after it, through board.mindMapAdd, one undo step; selects them",
            false,
            mindmap::mind_map_paste
        ),
        spec!(
            "board.mindMapImage",
            "Add image to mind map node",
            "{id? (a mind map node; default the selected or edited one), data (base64) | path | image (the hash of an image already in the file)} → {id, image (the picture's layer), hash, width, height}  the node shows the picture above its text, centred, its longest side at most 240 (a smaller one keeps its size), in place of any picture it had; the node grows to hold it and the map lays itself out again",
            true,
            mindmap::mind_map_image
        ),
        spec!(
            "board.mindMapRemoveImage",
            "Remove image from mind map node",
            "{id? (a mind map node; default the selected or edited one)} → {id, removed (the picture's layer)}  the node is its text alone again and the map lays itself out again",
            true,
            mindmap::mind_map_remove_image
        ),
        spec!(
            "board.codeBlock",
            "Code block",
            "{x?, y? (its top-left in the parent; default a four-line block centred in the view), language? (bash|cpp|css|go|graphql|html|javascript|json|kotlin|plainText|python|ruby|rust|sql|swift|typescript; default typescript), text?, width? (210 to 100000; default 576), parent?, edit? (start typing in it; default false)} → {id, text, language}  a dark panel holding monospace text: as wide as it is made, as tall as its lines (four at least)",
            true,
            code::code_block_cmd
        ),
        spec!(
            "board.setLanguage",
            "Code language",
            "{id? | ids? (code blocks; default the selected ones, or the one being typed in), language} → {ids}",
            true,
            code::set_language
        ),
        spec!(
            "board.link",
            "Link card",
            "{url (one http or https address), x?, y? (its top-left in the parent; default centred in the view), parent?} → {id, url}  a card naming the page by its address and site; board.linkPreview fills in its title and picture",
            true,
            link::link_cmd
        ),
        spec!(
            "board.linkPreview",
            "Link preview",
            "{id? (a link card; default the selection)} → {id, title, description, site, picture}  reads the page (desktop app only; a few seconds at most) and shows its title, one-line description, site and picture on the card (run again, it refreshes them); without the network it fails and the card stays as it was",
            true,
            link::preview_cmd
        ),
        spec!(
            "board.openLink",
            "Open link",
            "{id? (a link card; default the selection)} → {id, url}  opens the card's page in the browser",
            false,
            link::open_cmd
        ),
        spec!("board.sort", "Sort stickies", "{by: color|author|stamps, ids?} → {id}  group stickies in a new section", true, sort::sort_cmd),
        spec!(
            "board.stack",
            "Stack stickies",
            "{ids? (stickies and sticky stacks, at least two stickies in all; default the selection)} → {id, count, stickies}  one stack where the first one is: a pile moved as one with a badge counting its stickies, the first one's stack taking the others on top in order (a stack named brings its own, bottom first); stacks left with fewer than two stickies go. Dropping a sticky on another sticky or on a stack does the same",
            true,
            stack::stack_cmd
        ),
        spec!(
            "board.stackLayout",
            "Stack layout",
            "{id? (a sticky stack, or a sticky in one; default the selection), layout: pile|fan} → {id, layout, count}  pile: each sticky a little below and right of the one under it; fan: side by side in a row, 24 apart, so every note reads; still one stack",
            true,
            stack::stack_layout_cmd
        ),
        spec!(
            "board.spreadStack",
            "Spread stack",
            "{id? (a sticky stack, or a sticky in one; default the selection), columns? (1 to 500; default about as many as rows)} → {ids, columns}  the stack's stickies laid out loose in a grid from its top-left, 24 apart, bottom one first; the stack goes and its stickies are selected",
            true,
            stack::spread_cmd
        ),
        spec!("board.label", "Connector label", "{id (a connector; default the selection), text (empty removes it)} → {id, label}", true, label_cmd),
        spec!(
            "board.mention",
            "Mention someone",
            "{name (who: a name from board.people, or any name; a leading @ is fine), id? (a sticky, shape, text, mind map node or connector; default the text being typed in, else the selection)} → {id (the object), text (its text layer), name}  `@name` as a mention, bold and blue: while typing, in place of the selection or the @ typed before the caret, then a space; otherwise at the end of the object's text (a connector without a label gets one). Not in code blocks. Edited to read anything else, it is plain text again",
            true,
            mention::mention_cmd
        ),
        spec!(
            "board.mentions",
            "List mentions",
            "{page? (a page id, or \"all\"; default the current page)} → {mentions: [{id (the sticky, shape, text, mind map node or connector), text (its text layer), page, name, start, end (chars of the text)}]}",
            false,
            mention::mentions_cmd
        ),
        spec!(
            "board.people",
            "People to mention",
            "{} → {people (the people of the live session, everyone in the comments and every name already @mentioned in comments or board text, once each in any case), you}  the names typing @ in board text offers",
            false,
            mention::people_cmd
        ),
        spec!(
            "board.stamp",
            "Stamp",
            "{x, y (its centre on the page), stamp: thumbsUp|heart|plusOne|star|question|check} → {id}  a badge with your name on hover",
            true,
            stamp_cmd
        ),
        spec!(
            "board.fitShape",
            "Fit to text",
            "{ids? (shapes with text; default the selection)} → {ids}  a shape made shorter than its text grows to fit it again (downwards, or both ways for round and diamond-like outlines) and goes on growing as it is typed in",
            true,
            fit_shapes
        ),
        spec!(
            "board.emote",
            "Emote",
            "{kind: heart|thumbsUp|laugh|fire|clap, x, y (on the page)} → {kind, x, y, shared (others in the live session see it too), played (false within 0.15 s of your last one: nothing plays), retryIn? (then: seconds until one would)}  a reaction that floats up and fades at the point for about a second and a half; not in the file and not an undo step",
            false,
            emote::emote_cmd
        ),
        spec!(
            "board.ink",
            "Marker stroke",
            "{path (SVG path data on the page) | points [[x,y],..], highlighter? (wide and see-through), color?, weight? (default the tool's, as tool.ink sets them), select? (default true)} → {id}",
            true,
            ink_cmd
        ),
        spec!(
            "board.setColor",
            "Board color",
            "{ids?, color (a board colour name or hex)}  stickies and shapes take it as their fill, connectors and ink as their line, mind map nodes as their text colour",
            true,
            set_color
        ),
        spec!(
            "board.setStyle",
            "Board style",
            "{ids?, shape? (shapes with text), fontSize? (the text of stickies, shapes, labels and mind nodes; stickies remember it for new ones), style?: straight|elbow|curved, startCap?, endCap? (connectors)}",
            true,
            set_style
        ),
        spec!("tool.sticky", "Sticky note", "{color?} (a click places a sticky and starts typing in it)", false, |s, p| {
            if let Some(c) = color_param("tool.sticky", p)? {
                s.tool.board.sticky = c;
            }
            board_tool(s, ToolId::Sticky)
        }),
        spec!(
            "tool.mindMap",
            "Mind map tool",
            "{} (a click places a mind map, the first node's text starting at the click, and starts typing in it)",
            false,
            |s, _| board_tool(s, ToolId::MindMap)
        ),
        spec!("tool.codeBlock", "Code block tool", "{} (a click places a code block centred there and starts typing in it)", false, |s, _| {
            board_tool(s, ToolId::CodeBlock)
        }),
        spec!("tool.shape", "Shapes", "{shape?} (a click places a shape with text)", false, |s, p| {
            if let Some(v) = string(p, "shape") {
                s.tool.board.shape = shape_of("tool.shape", &v)?;
            }
            board_tool(s, ToolId::BoardShape)
        }),
        spec!("tool.connector", "Connector", "{style?: straight|elbow|curved} (drag from one object to another)", false, |s, p| {
            if let Some(v) = string(p, "style") {
                s.tool.board.routing = routing_of("tool.connector", &v)?;
            }
            board_tool(s, ToolId::Connector)
        }),
        spec!("tool.marker", "Marker", "{color?}", false, |s, p| {
            if let Some(c) = color_param("tool.marker", p)? {
                s.tool.board.marker = c;
            }
            board_tool(s, ToolId::Marker)
        }),
        spec!("tool.highlighter", "Highlighter", "{color?}", false, |s, p| {
            if let Some(c) = color_param("tool.highlighter", p)? {
                s.tool.board.highlighter = c;
            }
            board_tool(s, ToolId::Highlighter)
        }),
        spec!(
            "tool.ink",
            "Ink",
            "{tool? (pencil|marker|highlighter; default the current one), color? (black|gray|red|orange|yellow|green|blue|violet or any colour; the Pencil also takes auto: black, or white on a dark page or frame), weight? (0.1 to 100)} → {tool, color, weight, widths (the five the ink bar offers)}  the ink that tool's new strokes get (omit color and weight to read it)",
            false,
            tool_ink
        ),
        spec!(
            "tool.pens",
            "Saved pens",
            "{save? (true: keep the Marker's or Highlighter's ink as a pen, in the next free of 3 slots; or a slot, 1–3: one in use to save over, or the next free one), tool? (marker|highlighter: whose ink `save` keeps; default the current tool), use? (1–3: draw with that pen, its tool and ink), remove? (1–3)} → {pens: [{slot, tool, color, weight}], active?}  pens kept with the preferences; omit all to list them",
            false,
            pens::pens_cmd
        ),
        spec!(
            "tool.inkLasso",
            "Lasso select",
            "{} (draw a loop around marker and highlighter strokes to select them: they then move, take a colour, resize or go together; Shift adds to the selection)",
            false,
            |s, _| board_tool(s, ToolId::InkLasso)
        ),
        spec!(
            "tool.eraser",
            "Eraser",
            "{mode? (stroke: drag over marker and highlighter strokes to remove them whole; point: remove only the part of a stroke under it, cutting it there), size? (the point eraser's: small|medium|large)} → {tool, mode, size}  the Eraser, and its mode and size (kept for the session)",
            false,
            tool_eraser
        ),
        spec!(
            "tool.stamp",
            "Stamp",
            "{stamp? | sticker? (a sticker id from board.stickers) | component?, library? (a library sticker from board.stickers, as board.sticker takes it)} (a click places the stamp, or the sticker when one was picked; picking a stamp goes back to stamps)",
            false,
            |s, p| {
                // Everything is checked before the tool keeps a choice, so a refused call changes nothing.
                let stamp = string(p, "stamp").map(|v| stamp_of("tool.stamp", &v)).transpose()?;
                let sticker = sticker::tool_sticker(s, p)?;
                if stamp.is_some() && sticker.is_some() {
                    return Err(bad("tool.stamp", "give `stamp` or `sticker`, not both"));
                }
                let r = board_tool(s, ToolId::Stamp)?;
                if let Some(v) = stamp {
                    (s.tool.board.stamp, s.tool.board.sticker) = (v, None);
                }
                if sticker.is_some() {
                    s.tool.board.sticker = sticker;
                }
                sticker::picked_sticker(s);
                Ok(r)
            }
        ),
    ]
}

pub fn is_board(doc: &Document) -> bool {
    doc.kind == FileKind::Board
}

/// Refuse `cmd` unless the active file is a board.
pub(crate) fn require(s: &Session, cmd: &str) -> Result<()> {
    if s.doc().is_ok_and(is_board) { Ok(()) } else { Err(EngineError::Disabled(cmd.into(), NEEDS_BOARD.into())) }
}

/// Prototyping and Dev Mode: not on boards.
fn design_only(cmd: &str) -> bool {
    cmd.starts_with("proto.") || cmd.starts_with("dev.") || matches!(cmd, "view.prototype" | "view.designPrototype" | "view.devMode")
}

/// Refuse `cmd` on a board when it is prototyping or Dev Mode.
pub(crate) fn refuse_on_board(s: &Session, cmd: &str) -> Result<()> {
    if design_only(cmd) && s.doc().is_ok_and(is_board) { Err(EngineError::Disabled(cmd.into(), NOT_ON_BOARDS.into())) } else { Ok(()) }
}

fn board_tool(s: &mut Session, t: ToolId) -> Result<Value> {
    require(s, &format!("tool.{}", t.id()))?;
    crate::cmd::view::tool(s, t)
}

/// `tool.eraser`: the Eraser, with its mode and size when given.
fn tool_eraser(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "tool.eraser";
    let mode = match string(p, "mode").as_deref() {
        None => None,
        Some("stroke") => Some(EraserMode::Stroke),
        Some("point") => Some(EraserMode::Point),
        Some(other) => return Err(bad(cmd, format!("`mode` is stroke or point, not `{other}`"))),
    };
    let size = match string(p, "size") {
        None => None,
        Some(v) => Some(
            ERASER_SIZES
                .iter()
                .find(|(n, _)| *n == v)
                .map(|(_, r)| *r)
                .ok_or_else(|| bad(cmd, format!("`size` is small, medium or large, not `{v}`")))?,
        ),
    };
    board_tool(s, ToolId::Eraser)?;
    let b = &mut s.tool.board;
    b.eraser = mode.unwrap_or(b.eraser);
    b.eraser_size = size.unwrap_or(b.eraser_size);
    let name = ERASER_SIZES.iter().find(|(_, r)| *r == b.eraser_size).map_or("medium", |(n, _)| *n);
    Ok(json!({"tool": ToolId::Eraser.id(), "mode": b.eraser.id(), "size": name}))
}

/// `weight`: an ink stroke's weight, in [`INK_WEIGHTS`].
fn weight_param(cmd: &str, p: &Value) -> Result<Option<f64>> {
    match num(p, "weight") {
        Some(w) if !INK_WEIGHTS.contains(&w) => Err(bad(cmd, "`weight` is 0.1 to 100")),
        w => Ok(w),
    }
}

/// `tool.ink`: set or read a drawing tool's ink.
fn tool_ink(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "tool.ink";
    let tool = match string(p, "tool") {
        Some(t) => ToolId::from_id(&t)
            .filter(|t| s.tool.ink(*t).is_some())
            .ok_or_else(|| bad(cmd, format!("`tool` is pencil, marker or highlighter, not `{t}`")))?,
        None if s.tool.ink(s.tool.tool).is_some() => s.tool.tool,
        None => return Err(bad(cmd, "name a `tool` (pencil, marker or highlighter): the current tool draws no ink")),
    };
    let color = match get(p, "color") {
        None | Some(Value::Null) => None,
        Some(Value::String(v)) if tool == ToolId::Pencil && v.eq_ignore_ascii_case("auto") => Some(None),
        Some(v) => {
            let named = v.as_str().and_then(|v| INK_COLORS.iter().find(|(n, _)| n.eq_ignore_ascii_case(v))).map(|c| c.1);
            Some(Some(named.or_else(|| color_of(v)).ok_or_else(|| bad(cmd, "`color` is an ink colour (black, blue…) or a colour such as #2D7FF9"))?))
        }
    };
    let weight = weight_param(cmd, p)?;
    set_ink(s, tool, color, weight);
    let ink = s.tool.ink(tool).unwrap_or_default();
    Ok(json!({
        "tool": tool.id(),
        "color": ink.color.map_or_else(|| "auto".to_string(), |c| c.to_css_hex()),
        "weight": ink.weight,
        "widths": ink_widths(tool),
    }))
}

/// Set the ink `tool` draws with: its colour (`Some(None)`: the Pencil's own) and weight, each
/// when given.
fn set_ink(s: &mut Session, tool: ToolId, color: Option<Option<Color>>, weight: Option<f64>) {
    let b = &mut s.tool.board;
    match tool {
        ToolId::Marker => {
            b.marker = color.flatten().unwrap_or(b.marker);
            b.marker_weight = weight.unwrap_or(b.marker_weight);
        }
        ToolId::Highlighter => {
            b.highlighter = color.flatten().unwrap_or(b.highlighter);
            b.highlighter_weight = weight.unwrap_or(b.highlighter_weight);
        }
        _ => {
            let ink = &mut s.tool.pencil_ink;
            ink.color = color.unwrap_or(ink.color);
            ink.weight = weight.unwrap_or(ink.weight);
        }
    }
}

/// `board.shapes`: the shape sets with the kinds in them a search finds.
fn shapes_cmd(_: &mut Session, p: &Value) -> Result<Value> {
    let query = match get(p, "query") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(q)) => q.chars().take(256).collect(),
        Some(_) => return Err(bad("board.shapes", "`query` is text")),
    };
    let sets = figcraft_doc::ShapeSet::search(&query).into_iter().map(|(set, shapes)| {
        let shapes: Vec<Value> = shapes.into_iter().map(|b| json!({"id": b.id(), "name": b.label()})).collect();
        json!({"set": set.id(), "name": set.label(), "shapes": shapes})
    });
    Ok(Value::Array(sets.collect()))
}

fn shape_of(cmd: &str, v: &str) -> Result<BoardShape> {
    BoardShape::from_id(v).ok_or_else(|| {
        let known: Vec<&str> = BoardShape::every().map(|b| b.id()).collect();
        bad(cmd, format!("unknown shape `{v}` ({})", known.join("|")))
    })
}

fn stamp_of(cmd: &str, v: &str) -> Result<Stamp> {
    Stamp::from_id(v).ok_or_else(|| bad(cmd, format!("unknown stamp `{v}` (thumbsUp|heart|plusOne|star|question|check)")))
}

fn routing_of(cmd: &str, v: &str) -> Result<Routing> {
    Routing::from_id(v).ok_or_else(|| bad(cmd, format!("`style` is straight, elbow or curved, not `{v}`")))
}

fn cap_of(cmd: &str, p: &Value, key: &str) -> Result<Option<StrokeCap>> {
    match get(p, key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => crate::cmd::props::enum_of::<StrokeCap>(v).map(Some).ok_or_else(|| bad(cmd, format!("`{key}`: unknown cap"))),
    }
}

/// `color`: a board colour's name, or any colour.
fn color_param(cmd: &str, p: &Value) -> Result<Option<Color>> {
    match get(p, "color") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if board_color(s).is_some() => Ok(board_color(s)),
        Some(v) => color_of(v).map(Some).ok_or_else(|| bad(cmd, "`color` is a board colour (yellow, blue…) or a colour such as #FFE78A")),
    }
}

/// The deeper shade of a board colour lines are drawn in (light tints are too faint as lines).
fn line_shade(c: Color) -> Color {
    let palette = BOARD_COLORS.iter().any(|(_, b)| *b == c);
    if palette { Color::new(c.r * 0.55, c.g * 0.55, c.b * 0.55, c.a) } else { c }
}

/// Your name on what you make: the name from Preferences, else the one a live session gave you
/// (none for the default name outside a session).
pub(crate) fn author(s: &Session) -> String {
    let name = crate::live::display_name(&s.prefs);
    if name.is_empty() { s.live().info.as_ref().map(|i| i.name.clone()).unwrap_or_default() } else { name }
}

/// The parent a command places into, and that parent's page-to-local transform.
fn parent_of(cmd: &str, s: &Session, p: &Value) -> Result<NodeId> {
    let page = s.page()?;
    let parent = opt_id(cmd, p, "parent")?.unwrap_or(page);
    let doc = s.doc()?;
    let n = doc.get(parent)?;
    let takes = n.is_page() || matches!(n.kind, NodeKind::Section { .. }) || (n.kind.is_frame_like() && !n.is_board_atom());
    if !takes {
        return Err(bad(cmd, "`parent` is the page, a section or a frame"));
    }
    Ok(parent)
}
