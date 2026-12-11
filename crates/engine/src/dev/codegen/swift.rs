use super::{
    CodeLang, Color, CrossAlign, Ctx, Document, GradientKind, ImageScaleMode, LayoutMode, MainAlign, Node, NodeId, NodeKind, PADDING, Paint,
    PaintKind, crop_frame, drop_shadow, first_fill, gradient_axis, gradient_stops, image_asset, indent, literal, named, native_gradient_kind, num,
    num6, paints_a_box, pattern_notes, radius, stroke_color, text_paints, tile_scale, visible_fills,
};
use figcraft_doc::AutoLayout;

// ------------------------------------------------------------------ SwiftUI

fn swift_color(c: Color) -> String {
    format!("Color(red: {}, green: {}, blue: {}, opacity: {})", num(f64::from(c.r)), num(f64::from(c.g)), num(f64::from(c.b)), num(f64::from(c.a)))
}

fn swift_point(p: (f64, f64)) -> String {
    format!("UnitPoint(x: {}, y: {})", num(p.0), num(p.1))
}

/// A gradient fill on a layer of `w` x `h` as a SwiftUI gradient.
fn swift_gradient(g: &figcraft_color::Gradient, w: f64, h: f64, opacity: f32) -> String {
    let stops = gradient_stops(g, opacity)
        .into_iter()
        .map(|(at, c)| format!("Gradient.Stop(color: {}, location: {})", swift_color(c), num(at)))
        .collect::<Vec<_>>()
        .join(", ");
    let (dx, dy) = gradient_axis(g, w, h);
    match native_gradient_kind(g) {
        GradientKind::Linear => format!("LinearGradient(stops: [{stops}], startPoint: {}, endPoint: {})", swift_point(g.from), swift_point(g.to)),
        GradientKind::Angular => {
            format!("AngularGradient(stops: [{stops}], center: {}, angle: .degrees({}))", swift_point(g.from), num(dy.atan2(dx).to_degrees()))
        }
        _ => format!("RadialGradient(stops: [{stops}], center: {}, startRadius: 0, endRadius: {})", swift_point(g.from), num(dx.hypot(dy))),
    }
}

/// One paint (the one at document index `i`) as SwiftUI: a shape style, or for an image a view of
/// its asset (`true`); `None` for a pattern (see [`pattern_notes`]). Only a solid at index 0 takes
/// the `fill` variable's name.
fn swift_paint(doc: &Document, n: &Node, i: usize, p: &Paint) -> Option<(String, bool)> {
    match &p.kind {
        PaintKind::Solid { .. } => {
            let c = swift_color(p.solid_color()?);
            Some((if i == 0 { named(doc, n, "iOS", &["fill"], c) } else { c }, false))
        }
        PaintKind::Gradient(g) => Some((swift_gradient(g, n.width, n.height, p.opacity), false)),
        PaintKind::Image(img) => {
            // A scaled tiling or a crop is laid out at its own size from the layer's top-left corner.
            let at_corner = format!(".frame(width: {}, height: {}, alignment: .topLeading)", num(n.width), num(n.height));
            let scale = match (img.scale_mode, tile_scale(img), crop_frame(img, n.width, n.height)) {
                // Tiles the box grown by 1 / scale, then shrinks it back with its tiles.
                (ImageScaleMode::Tile, Some(s), _) => format!(
                    ".resizable(resizingMode: .tile).frame(width: {}, height: {}).scaleEffect({}, anchor: .topLeading){at_corner}",
                    num(n.width / s),
                    num(n.height / s),
                    num6(s)
                ),
                (ImageScaleMode::Crop, _, Some([x, y, w, h])) => {
                    format!(".resizable().frame(width: {}, height: {}).offset(x: {}, y: {}){at_corner}", num(w), num(h), num(x), num(y))
                }
                (ImageScaleMode::Fit, ..) => ".resizable().scaledToFit()".into(),
                (ImageScaleMode::Tile, ..) => ".resizable(resizingMode: .tile)".into(),
                (ImageScaleMode::Fill | ImageScaleMode::Crop, ..) => ".resizable().scaledToFill()".into(),
            };
            let opacity = if p.opacity < 1.0 { format!(".opacity({})", num(f64::from(p.opacity))) } else { String::new() };
            Some((format!("Image({}){scale}{opacity}", literal(&image_asset(doc, img).0, false)), true))
        }
        PaintKind::Pattern(_) => None,
    }
}

/// The modifiers filling a rectangle or ellipse: the bottom paint fills the `shape`, and each paint
/// above it is a copy of the shape, or an image, laid over it.
fn swift_shape_fills(doc: &Document, n: &Node, shape: &str) -> Vec<String> {
    let paints: Vec<(String, bool)> = visible_fills(n).filter_map(|(i, p)| swift_paint(doc, n, i, p)).collect();
    let mut mods: Vec<String> = Vec::new();
    // A shape with no fill draws in the foreground colour, so an image at the bottom lies over a clear one.
    if paints.first().is_some_and(|(_, image)| *image) {
        mods.push(".fill(Color.clear)".into());
    }
    for (c, image) in &paints {
        mods.push(match (mods.is_empty(), image) {
            (true, _) => format!(".fill({c})"),
            (false, true) => format!(".overlay({c})"),
            (false, false) => format!(".overlay({shape}.fill({c}))"),
        });
    }
    // An image filling the shape is larger than it, so the shape clips what lies over it.
    if paints.iter().any(|(_, image)| *image) {
        mods.push(format!(".clipShape({shape})"));
    }
    mods
}

/// The modifiers colouring a text layer's glyphs: the bottom fill as its foreground style, and each
/// fill above it laid over the text as that paint masked by `same` (the same text and font). One
/// colour stays the `foregroundColor` it always was: `fill`, the bottom one under its variable's name.
fn swift_text_fills(doc: &Document, n: &Node, fill: Option<&str>, same: &str) -> Vec<String> {
    let paints = text_paints(n);
    match paints.as_slice() {
        [] => Vec::new(),
        [(_, p)] if matches!(p.kind, PaintKind::Solid { .. }) => fill.map(|c| format!(".foregroundColor({c})")).into_iter().collect(),
        [(i, bottom), above @ ..] => {
            let bottom = swift_paint(doc, n, *i, bottom).map(|(c, _)| format!(".foregroundStyle({c})"));
            let above = above.iter().filter_map(|(i, p)| swift_paint(doc, n, *i, p)).map(|(c, _)| format!(".overlay({c}.mask({same}))"));
            bottom.into_iter().chain(above).collect()
        }
    }
}

pub(super) fn swift_weight(w: u16) -> &'static str {
    match w {
        0..=150 => ".thin",
        151..=250 => ".ultraLight",
        251..=350 => ".light",
        351..=450 => ".regular",
        451..=550 => ".medium",
        551..=650 => ".semibold",
        651..=750 => ".bold",
        751..=850 => ".heavy",
        _ => ".black",
    }
}

/// SwiftUI for a layer and its subtree at `depth`; `extra` modifiers go last (a free child's
/// offset). A layer a boolean parameter shows sits in an `if`.
pub(crate) fn swift(ctx: &Ctx, id: NodeId, depth: usize, out: &mut String, extra: &[String]) {
    swift_spaced(ctx, id, depth, out, extra, &Default::default());
}

/// Takes an equal share of a stack's free space.
const SPACER: &str = "Spacer(minLength: 0)";

/// [`swift`] with a line of code before and after the layer (empty for none), inside its `if`:
/// hiding a layer takes its share of an auto gap away too.
fn swift_spaced(ctx: &Ctx, id: NodeId, depth: usize, out: &mut String, extra: &[String], (before, after): &(String, String)) {
    let Some(n) = ctx.doc.node(id) else { return };
    let shown = ctx.param(n, "visible").filter(|_| id != ctx.root);
    let at = depth + usize::from(shown.is_some());
    let line = |code: &str| if code.is_empty() { String::new() } else { format!("{}{code}\n", indent(at)) };
    if let Some(p) = shown {
        out.push_str(&format!("{}if {} {{\n", indent(depth), p.ident));
    }
    out.push_str(&line(before));
    swift_layer(ctx, n, at, out, extra);
    out.push_str(&line(after));
    if shown.is_some() {
        out.push_str(&format!("{}}}\n", indent(depth)));
    }
}

/// The spacers before and after each child of a stack (none but for an auto gap): one between the
/// children, two between them for one at each edge, or one after each child, where the stack itself
/// starts with one more.
fn auto_gap_spacers(ctx: &Ctx, align: MainAlign, children: &[NodeId]) -> Vec<(String, String)> {
    let shown: Vec<Option<&str>> =
        children.iter().map(|c| ctx.doc.node(*c).and_then(|n| ctx.param(n, "visible")).map(|p| p.ident.as_str())).collect();
    // Counting from a child that is always there keeps the spacers between the ones that show.
    let anchor = shown.iter().position(Option::is_none);
    let spacer = |there: bool| if there { SPACER.to_string() } else { String::new() };
    let mut earlier: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for (i, own) in shown.iter().enumerate() {
        out.push(match (align, anchor) {
            (MainAlign::Min | MainAlign::Center | MainAlign::Max, _) => Default::default(),
            (MainAlign::SpaceAround, _) => (spacer(true), spacer(true)),
            (MainAlign::SpaceEvenly, _) => (String::new(), spacer(true)),
            (MainAlign::SpaceBetween, Some(a)) => (spacer(i > a), spacer(i < a)),
            (MainAlign::SpaceBetween, None) if i == 0 => Default::default(),
            // Every child can be hidden: there is a gap before this one if an earlier one shows.
            (MainAlign::SpaceBetween, None) => (format!("if {} {{ {SPACER} }}", earlier.join(" || ")), String::new()),
        });
        earlier.extend(own.filter(|p| !earlier.contains(p)));
    }
    out
}

/// Where a stack sits in its frame: the main alignment on its axis, the cross alignment on the
/// other.
fn swift_frame_alignment(l: &AutoLayout) -> &'static str {
    // 0 at the start, 1 in the middle, 2 at the end. A stack with an auto gap fills its axis.
    let main = match l.main_align {
        MainAlign::Center => 1,
        MainAlign::Max => 2,
        _ => 0,
    };
    let cross = match l.cross_align {
        CrossAlign::Min | CrossAlign::Baseline => 0,
        CrossAlign::Center => 1,
        CrossAlign::Max => 2,
    };
    match if l.mode == LayoutMode::Vertical { (cross, main) } else { (main, cross) } {
        (0, 0) => ".topLeading",
        (1, 0) => ".top",
        (_, 0) => ".topTrailing",
        (0, 1) => ".leading",
        (1, 1) => ".center",
        (_, 1) => ".trailing",
        (0, _) => ".bottomLeading",
        (1, _) => ".bottom",
        _ => ".bottomTrailing",
    }
}

/// A layer name safe for a single-line `//` comment: line breaks become spaces.
pub(super) fn one_line(name: &str) -> String {
    name.replace(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}'], " ")
}

fn swift_layer(ctx: &Ctx, n: &Node, depth: usize, out: &mut String, extra: &[String]) {
    let doc = ctx.doc;
    let pad = indent(depth);
    if ctx.too_deep(depth) {
        out.push_str(&format!("{pad}// {} …\n", one_line(&n.name)));
        return;
    }
    // Nested instances are calls; an instance swap parameter is a view.
    let call = match ctx.param(n, "mainComponent").filter(|_| n.id != ctx.root) {
        Some(p) => Some(format!("{pad}{}\n", p.ident)),
        None => ctx.call(n, CodeLang::SwiftUi, depth).map(|(code, _)| code),
    };
    if let Some(call) = call {
        out.push_str(&call);
        for m in extra {
            out.push_str(&format!("{pad}    {m}\n"));
        }
        return;
    }
    if paints_a_box(n) {
        out.push_str(&pattern_notes(n, &pad));
    }
    // A bound variable's iOS code syntax in place of the value.
    let bound = |fields: &[&str], value: String| named(doc, n, "iOS", fields, value);
    let fill = first_fill(n).map(|c| bound(&["fill"], swift_color(c)));
    let (w, h) = (bound(&["width"], num(n.width)), bound(&["height"], num(n.height)));
    let corner = bound(&["cornerRadius"], num(radius(n)));
    let mut mods: Vec<String> = Vec::new();
    match &n.kind {
        NodeKind::Text(t) => {
            let text = ctx.param(n, "characters").map_or_else(|| bound(&["characters"], literal(&t.characters, false)), |p| p.ident.clone());
            out.push_str(&format!("{pad}Text({text})\n"));
            let font = format!(
                ".font(.custom({}, size: {}).weight({}))",
                bound(&["fontFamily"], literal(&t.style.font_family, false)),
                bound(&["fontSize"], num(t.style.font_size)),
                swift_weight(t.style.weight())
            );
            mods.push(font.clone());
            mods.extend(swift_text_fills(doc, n, fill.as_deref(), &format!("Text({text}){font}")));
        }
        NodeKind::Ellipse { .. } => {
            out.push_str(&format!("{pad}Ellipse()\n"));
            mods.extend(swift_shape_fills(doc, n, "Ellipse()"));
            mods.push(format!(".frame(width: {w}, height: {h})"));
        }
        NodeKind::Rectangle => {
            out.push_str(&format!("{pad}RoundedRectangle(cornerRadius: {corner})\n"));
            mods.extend(swift_shape_fills(doc, n, &format!("RoundedRectangle(cornerRadius: {corner})")));
            mods.push(format!(".frame(width: {w}, height: {h})"));
        }
        k if k.is_frame_like() || matches!(k, NodeKind::Group) => {
            let children = ctx.kids(n);
            let open = match &n.layout {
                Some(l) => {
                    let (tag, cross) = match (l.mode, l.cross_align) {
                        (LayoutMode::Vertical, CrossAlign::Min | CrossAlign::Baseline) => ("VStack", ".leading"),
                        (LayoutMode::Vertical, CrossAlign::Center) => ("VStack", ".center"),
                        (LayoutMode::Vertical, CrossAlign::Max) => ("VStack", ".trailing"),
                        (_, CrossAlign::Min) => ("HStack", ".top"),
                        (_, CrossAlign::Center) => ("HStack", ".center"),
                        (_, CrossAlign::Max) => ("HStack", ".bottom"),
                        (_, CrossAlign::Baseline) => ("HStack", ".firstTextBaseline"),
                    };
                    let spacing = if l.main_align.is_auto_gap() { "0".into() } else { bound(&["gap"], num(l.gap)) };
                    format!("{tag}(alignment: {cross}, spacing: {spacing}) {{")
                }
                None => "ZStack(alignment: .topLeading) {".to_string(),
            };
            out.push_str(&format!("{pad}{open}\n"));
            // A slot shows the instance's content, or else the main's.
            let slot = ctx.param(n, "slot");
            let inner = match slot {
                Some(p) => {
                    out.push_str(&format!("{pad}    if let {0} {{\n{pad}        {0}\n{pad}    }} else {{\n", p.ident));
                    depth + 2
                }
                None => depth + 1,
            };
            let main = n.layout.as_ref().map_or(MainAlign::Min, |l| l.main_align);
            if main == MainAlign::SpaceEvenly {
                out.push_str(&format!("{}{SPACER}\n", indent(inner)));
            }
            for (c, spacers) in children.iter().zip(auto_gap_spacers(ctx, main, &children)) {
                // Free children sit at their offset inside a ZStack.
                let offset: Vec<String> = match doc.node(*c).filter(|_| n.layout.is_none()) {
                    Some(cn) => {
                        let [_, _, _, _, x, y] = cn.transform.as_coeffs();
                        vec![format!(".offset(x: {}, y: {})", num(x), num(y))]
                    }
                    None => Vec::new(),
                };
                swift_spaced(ctx, *c, inner, out, &offset, &spacers);
            }
            if slot.is_some() {
                out.push_str(&format!("{pad}    }}\n"));
            }
            out.push_str(&format!("{pad}}}\n"));
            if let Some(l) = &n.layout {
                let [t, r, b, lft] = l.padding;
                if [t, r, b, lft].iter().any(|v| *v > 0.0) {
                    let side = |at: usize, v: f64| bound(&PADDING[at], num(v));
                    mods.push(format!(
                        ".padding(EdgeInsets(top: {}, leading: {}, bottom: {}, trailing: {}))",
                        side(0, t),
                        side(3, lft),
                        side(2, b),
                        side(1, r)
                    ));
                }
            }
            let align = n.layout.as_ref().map_or(".topLeading", swift_frame_alignment);
            mods.push(format!(".frame(width: {w}, height: {h}, alignment: {align})"));
            // Each background goes behind the ones before it, so the top fill is written first.
            let paints: Vec<(String, bool)> = visible_fills(n).rev().filter_map(|(i, p)| swift_paint(doc, n, i, p)).collect();
            let image = paints.iter().any(|(_, image)| *image);
            mods.extend(paints.into_iter().map(|(c, _)| format!(".background({c})")));
            if radius(n) > 0.0 {
                mods.push(format!(".clipShape(RoundedRectangle(cornerRadius: {corner}))"));
            } else if image {
                // An image filling the frame is larger than it.
                mods.push(".clipped()".into());
            }
        }
        _ => {
            out.push_str(&format!("{pad}// {}: export as an image asset\n{pad}Image({})\n", n.kind.label(), literal(&n.name, false)));
            mods.push(".resizable()".into());
            mods.push(format!(".frame(width: {w}, height: {h})"));
        }
    }
    if !matches!(n.kind, NodeKind::Vector { .. })
        && let Some(c) = stroke_color(n)
    {
        mods.push(format!(
            ".overlay(RoundedRectangle(cornerRadius: {corner}).stroke({}, lineWidth: {}))",
            bound(&["stroke"], swift_color(c)),
            bound(&["strokeWeight"], num(n.stroke.weight))
        ));
    }
    if let Some(s) = drop_shadow(n) {
        mods.push(format!(
            ".shadow(color: {}, radius: {}, x: {}, y: {})",
            swift_color(s.color),
            num(s.radius / 2.0),
            num(s.offset.0),
            num(s.offset.1)
        ));
    }
    if n.opacity < 1.0 {
        mods.push(format!(".opacity({})", bound(&["opacity"], num(f64::from(n.opacity)))));
    }
    mods.extend(extra.iter().cloned());
    for m in mods {
        out.push_str(&format!("{pad}    {m}\n"));
    }
}
