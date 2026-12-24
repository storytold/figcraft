use figcraft_doc::{AutoLayout, TextData};

use super::swift::{one_line, swift_weight};
use super::{
    Color, CrossAlign, Ctx, Document, LayoutMode, LineHeight, MainAlign, Node, NodeId, NodeKind, PADDING, PaintKind, Sizing, TextAlignH,
    TextDecoration, drop_shadow, first_fill, image_asset, literal, named, num, paints_a_box, pattern_notes, radius, stroke_color, visible_fills,
};
use crate::component_codegen::{ident, type_name};

// ------------------------------------------------------------------ UIKit

/// Statements sit one level into the generated function.
const PAD: &str = "    ";

fn ui_color(c: Color) -> String {
    format!("UIColor(red: {}, green: {}, blue: {}, alpha: {})", num(f64::from(c.r)), num(f64::from(c.g)), num(f64::from(c.b)), num(f64::from(c.a)))
}

/// Where a view goes in its parent: at a frame, or arranged by a stack (with a size constraint on
/// each fixed axis).
enum Place {
    At(f64, f64),
    Arranged { width: bool, height: bool },
}

/// UIKit for a layer and its subtree: a Swift function building the views, `UIStackView`s for
/// auto layout and frames for everything else. Instances are built as the layers they show.
pub(crate) fn uikit(doc: &Document, id: NodeId) -> String {
    let ctx = Ctx::new(doc, id);
    let mut used = Vec::new();
    let mut body = String::new();
    let name = doc.node(id).map_or_else(|| "View".into(), |n| type_name(&n.name));
    let root = view(&ctx, id, 0, Place::At(0.0, 0.0), &mut used, &mut body).unwrap_or_else(|| "UIView()".into());
    // UIKit views are built on the main actor.
    format!("import UIKit\n\n@MainActor\nfunc make{name}() -> UIView {{\n{body}{PAD}return {root}\n}}\n")
}

/// Writes the statements building `id` and its children into `out` and returns the view's
/// variable (`None` for a missing layer or one past the depth cap).
fn view(ctx: &Ctx, id: NodeId, depth: usize, place: Place, used: &mut Vec<String>, out: &mut String) -> Option<String> {
    let doc = ctx.doc;
    let n = doc.node(id)?;
    if ctx.too_deep(depth) {
        out.push_str(&format!("{PAD}// {} …\n", one_line(&n.name)));
        return None;
    }
    let label = if n.name.chars().any(|c| c.is_ascii_alphanumeric()) { n.name.as_str() } else { n.kind.label() };
    let v = ident(label, used);
    let (w, h) = (bound(doc, n, &["width"], num(n.width)), bound(doc, n, &["height"], num(n.height)));
    // Wrapping and grid layouts have no stack: their children keep the frames laid out for them.
    let stack = n.layout.as_ref().filter(|l| l.mode != LayoutMode::Grid && !l.wrap);
    let mut lines = match &n.kind {
        NodeKind::Text(t) => {
            out.push_str(&format!("{PAD}let {v} = UILabel()\n"));
            label_lines(doc, n, t, &v, label, used, out)
        }
        k if k.is_frame_like() || matches!(k, NodeKind::Group | NodeKind::Rectangle | NodeKind::Ellipse { .. }) => match stack {
            Some(l) => {
                out.push_str(&format!("{PAD}let {v} = UIStackView()\n"));
                stack_lines(doc, n, l, &v)
            }
            None => {
                if n.layout.is_some() {
                    out.push_str(&format!("{PAD}// grid or wrapping auto layout: the children keep the frames it gives them\n"));
                }
                out.push_str(&format!("{PAD}let {v} = UIView()\n"));
                Vec::new()
            }
        },
        _ => {
            out.push_str(&format!("{PAD}// {}: export as an image asset\n", n.kind.label()));
            out.push_str(&format!("{PAD}let {v} = UIImageView(image: UIImage(named: {}))\n", literal(&n.name, false)));
            Vec::new()
        }
    };
    match place {
        Place::At(x, y) => lines.push(format!("{v}.frame = CGRect(x: {}, y: {}, width: {w}, height: {h})", num(x), num(y))),
        Place::Arranged { width, height } => {
            if width {
                lines.push(format!("{v}.widthAnchor.constraint(equalToConstant: {w}).isActive = true"));
            }
            if height {
                lines.push(format!("{v}.heightAnchor.constraint(equalToConstant: {h}).isActive = true"));
            }
        }
    }
    let kids = if n.kind.is_frame_like() || matches!(n.kind, NodeKind::Group) { ctx.kids(n) } else { Vec::new() };
    lines.extend(look_lines(doc, n, &v, (&w, &h), !kids.is_empty(), out));
    for line in lines {
        out.push_str(&format!("{PAD}{line}\n"));
    }
    children(ctx, &Parent { n, v: &v, label, stack }, &kids, depth, used, out);
    if depth == 0 {
        out.push('\n');
    }
    Some(v)
}

/// The view children are added to: its layer, variable, name and stack layout (`None` when it
/// places its children by frame).
struct Parent<'a> {
    n: &'a Node,
    v: &'a str,
    label: &'a str,
    stack: Option<&'a AutoLayout>,
}

/// Writes `kids` and adds them to `p`: arranged in its stack (sized as the design sizes them), or
/// at their frames.
fn children(ctx: &Ctx, p: &Parent, kids: &[NodeId], depth: usize, used: &mut Vec<String>, out: &mut String) {
    let (doc, v) = (ctx.doc, p.v);
    let arranged: Vec<&Node> = kids.iter().filter_map(|c| doc.node(*c)).filter(|cn| p.stack.is_some() && !cn.child_layout.absolute).collect();
    let packed = p.stack.filter(|_| !arranged.is_empty()).and_then(|l| packed_spacers(p.n, l, &arranged));
    // Even spreading: an empty view at each end, so `.equalSpacing` gives the ends the same room as
    // the gaps between children.
    let evenly = p.stack.filter(|l| l.main_align == MainAlign::SpaceEvenly && !arranged.is_empty()).map(|l| main_dim(l).0);
    let lead = match (packed, evenly) {
        (Some((true, _, axis)), _) => Some(spacer(v, p.label, axis, used, out)),
        (_, Some(dim)) => Some(edge(v, p.label, dim, used, out)),
        _ => None,
    };
    let (mut last, mut first_fill) = (None, None::<String>);
    for c in kids {
        let Some(cn) = doc.node(*c) else { continue };
        let [_, _, _, _, x, y] = cn.transform.as_coeffs();
        let (sizing_h, sizing_v) = (cn.child_layout.sizing_h, cn.child_layout.sizing_v);
        // A grid or wrapping frame is a plain view with no size of its own, so hugging keeps its size too.
        let framed = cn.layout.as_ref().is_some_and(|l| l.mode == LayoutMode::Grid || l.wrap);
        let sized = |s: Sizing| s == Sizing::Fixed || (s == Sizing::Hug && framed);
        // A child filling the stack across is as wide (or tall) as the stack inside its margins.
        let (place, add, cross_fill, main_fill) = match p.stack {
            Some(l) if !cn.child_layout.absolute => {
                let vertical = l.mode == LayoutMode::Vertical;
                let anchor = if vertical { "widthAnchor" } else { "heightAnchor" };
                let (across, along) = if vertical { (sizing_h, sizing_v) } else { (sizing_v, sizing_h) };
                let guide = if l.padding.iter().any(|p| *p > 0.0) { format!("{v}.layoutMarginsGuide") } else { v.to_string() };
                let fill = (across == Sizing::Fill).then(|| format!("{anchor}.constraint(equalTo: {guide}.{anchor}).isActive = true"));
                let place = Place::Arranged { width: sized(sizing_h), height: sized(sizing_v) };
                (place, "addArrangedSubview", fill, (along == Sizing::Fill).then(|| main_dim(l)))
            }
            _ => (Place::At(x, y), "addSubview", None, None),
        };
        out.push('\n');
        let Some(child) = view(ctx, *c, depth + 1, place, used, out) else { continue };
        out.push_str(&format!("{PAD}{v}.{add}({child})\n"));
        // The constraints tie the child to the stack or a sibling, so they are activated once it is in.
        if let Some(fill) = cross_fill {
            out.push_str(&format!("{PAD}{child}.{fill}\n"));
        }
        if let Some((dim, axis)) = main_fill {
            // Filling children take the room left over before any hugging one grows, in equal shares.
            out.push_str(&format!("{PAD}{child}.setContentHuggingPriority(UILayoutPriority(1), for: {axis})\n"));
            match &first_fill {
                Some(first) => out.push_str(&format!("{PAD}{child}.{dim}.constraint(equalTo: {first}.{dim}).isActive = true\n")),
                None => first_fill = Some(child.clone()),
            }
        }
        if add == "addArrangedSubview" {
            last = Some(child);
        }
    }
    if let Some((_, trail, axis)) = packed {
        end_packing(v, p.label, (lead.as_deref(), trail.then_some(last).flatten().as_deref()), axis, used, out);
    } else if let Some(dim) = evenly {
        edge(v, p.label, dim, used, out);
    }
}

/// A stack's length anchor and axis.
fn main_dim(l: &AutoLayout) -> (&'static str, &'static str) {
    if l.mode == LayoutMode::Vertical { ("heightAnchor", ".vertical") } else { ("widthAnchor", ".horizontal") }
}

/// Adds an empty view of no length to stack `v` and returns its name.
fn edge(v: &str, label: &str, dim: &str, used: &mut Vec<String>, out: &mut String) -> String {
    let s = ident(&format!("{label} edge"), used);
    out.push_str(&format!("\n{PAD}let {s} = UIView()\n"));
    out.push_str(&format!("{PAD}{s}.{dim}.constraint(equalToConstant: 0).isActive = true\n"));
    out.push_str(&format!("{PAD}{v}.addArrangedSubview({s})\n"));
    s
}

/// Whether a stack needs a spacer before and after its `arranged` children, and its axis: a stack
/// whose length is set from outside (fixed, or filling its parent) packs them at its start, centre or end, which `.fill` distribution would
/// otherwise do by stretching one of them. `None` when nothing is left over to take up: the stack
/// hugs, spreads its children, or one of them fills along it.
fn packed_spacers(n: &Node, l: &AutoLayout, arranged: &[&Node]) -> Option<(bool, bool, &'static str)> {
    let vertical = l.mode == LayoutMode::Vertical;
    let along = |sizing: &figcraft_doc::ChildLayout| if vertical { sizing.sizing_v } else { sizing.sizing_h };
    if along(&n.child_layout) == Sizing::Hug || arranged.iter().any(|c| along(&c.child_layout) == Sizing::Fill) {
        return None;
    }
    let axis = if vertical { ".vertical" } else { ".horizontal" };
    match l.main_align {
        MainAlign::Min => Some((false, true, axis)),
        MainAlign::Center => Some((true, true, axis)),
        MainAlign::Max => Some((true, false, axis)),
        MainAlign::SpaceBetween | MainAlign::SpaceAround | MainAlign::SpaceEvenly => None,
    }
}

/// Closes a packed stack `v`: no gap after its `lead` spacer, and with a `last` child (when it
/// packs to the start or centre) no gap after it and a trailing spacer, as long as the lead one.
fn end_packing(v: &str, label: &str, (lead, last): (Option<&str>, Option<&str>), axis: &str, used: &mut Vec<String>, out: &mut String) {
    // The spacers take the room the children leave, without a gap of their own beside them.
    if let Some(lead) = lead {
        out.push_str(&format!("{PAD}{v}.setCustomSpacing(0, after: {lead})\n"));
    }
    let Some(last) = last else { return };
    out.push_str(&format!("{PAD}{v}.setCustomSpacing(0, after: {last})\n"));
    let end = spacer(v, label, axis, used, out);
    if let Some(lead) = lead {
        let dim = if axis == ".horizontal" { "widthAnchor" } else { "heightAnchor" };
        out.push_str(&format!("{PAD}{end}.{dim}.constraint(equalTo: {lead}.{dim}).isActive = true\n"));
    }
}

/// Adds a flexible empty view to stack `v` along `axis` and returns its name: it gives way before
/// any child does, so the children keep their sizes.
fn spacer(v: &str, label: &str, axis: &str, used: &mut Vec<String>, out: &mut String) -> String {
    let s = ident(&format!("{label} spacer"), used);
    out.push_str(&format!("\n{PAD}let {s} = UIView()\n"));
    out.push_str(&format!("{PAD}{s}.setContentHuggingPriority(UILayoutPriority(1), for: {axis})\n"));
    out.push_str(&format!("{PAD}{s}.setContentCompressionResistancePriority(UILayoutPriority(1), for: {axis})\n"));
    out.push_str(&format!("{PAD}{v}.addArrangedSubview({s})\n"));
    s
}

/// A bound variable's iOS code syntax in place of the value.
fn bound(doc: &Document, n: &Node, fields: &[&str], value: String) -> String {
    named(doc, n, "iOS", fields, value)
}

/// A label's text, font, colour and alignment; letter spacing, line height and decoration make it
/// an attributed string (its paragraph style is declared into `out` first).
fn label_lines(doc: &Document, n: &Node, t: &TextData, v: &str, label: &str, used: &mut Vec<String>, out: &mut String) -> Vec<String> {
    let mut lines = vec![format!("{v}.numberOfLines = 0")];
    let text = bound(doc, n, &["characters"], literal(&t.characters, false));
    let size = t.style.font_size;
    let italic = if t.style.italic() { ", .symbolic: UIFontDescriptor.SymbolicTraits.traitItalic.rawValue" } else { "" };
    let font = format!(
        "UIFont(descriptor: UIFontDescriptor(fontAttributes: [.family: {}, .traits: [.weight: UIFont.Weight{}{italic}] as [UIFontDescriptor.TraitKey: Any]]), size: {})",
        bound(doc, n, &["fontFamily"], literal(&t.style.font_family, false)),
        swift_weight(t.style.weight()),
        bound(doc, n, &["fontSize"], num(size))
    );
    let color = first_fill(n).map(|c| bound(doc, n, &["fill"], ui_color(c)));
    let kern = t.style.letter_spacing.resolve(size);
    let line_height = (t.style.line_height != LineHeight::Auto).then(|| t.style.line_height.resolve(size, 1.2));
    let decoration = match t.style.decoration {
        TextDecoration::None => None,
        TextDecoration::Underline => Some(".underlineStyle"),
        TextDecoration::Strikethrough => Some(".strikethroughStyle"),
    };
    if kern != 0.0 || line_height.is_some() || decoration.is_some() {
        let mut attrs = vec![format!(".font: {font}")];
        attrs.extend(color.map(|c| format!(".foregroundColor: {c}")));
        if kern != 0.0 {
            attrs.push(format!(".kern: {}", num(kern)));
        }
        if let Some(lh) = line_height {
            let p = ident(&format!("{label} paragraph"), used);
            out.push_str(&format!("{PAD}let {p} = NSMutableParagraphStyle()\n"));
            out.push_str(&format!("{PAD}{p}.minimumLineHeight = {0}\n{PAD}{p}.maximumLineHeight = {0}\n", num(lh)));
            attrs.push(format!(".paragraphStyle: {p}"));
        }
        attrs.extend(decoration.map(|d| format!("{d}: NSUnderlineStyle.single.rawValue")));
        lines.push(format!("{v}.attributedText = NSAttributedString(string: {text}, attributes: [{}])", attrs.join(", ")));
    } else {
        lines.push(format!("{v}.text = {text}"));
        lines.push(format!("{v}.font = {font}"));
        lines.extend(color.map(|c| format!("{v}.textColor = {c}")));
    }
    let align = match t.align_h {
        TextAlignH::Left => None,
        TextAlignH::Center => Some(".center"),
        TextAlignH::Right => Some(".right"),
        TextAlignH::Justified => Some(".justified"),
    };
    lines.extend(align.map(|a| format!("{v}.textAlignment = {a}")));
    lines
}

/// A stack's axis, spacing (the gap), alignment and layout margins (the padding).
fn stack_lines(doc: &Document, n: &Node, l: &AutoLayout, v: &str) -> Vec<String> {
    let vertical = l.mode == LayoutMode::Vertical;
    let align = match (l.cross_align, vertical) {
        (CrossAlign::Center, _) => ".center",
        (CrossAlign::Max, true) => ".trailing",
        (CrossAlign::Max, false) => ".bottom",
        (CrossAlign::Baseline, false) => ".firstBaseline",
        (_, true) => ".leading",
        (_, false) => ".top",
    };
    let mut lines = vec![
        format!("{v}.axis = {}", if vertical { ".vertical" } else { ".horizontal" }),
        format!("{v}.spacing = {}", bound(doc, n, &["gap"], num(l.gap))),
        format!("{v}.alignment = {align}"),
    ];
    // Packed stacks keep `.fill` and get spacer views (see `children`).
    if matches!(l.main_align, MainAlign::SpaceBetween | MainAlign::SpaceAround | MainAlign::SpaceEvenly) {
        lines.push(format!("{v}.distribution = .equalSpacing"));
    }
    // shortcut: no UIKit distribution gives the ends half a gap; spacers sized against the gaps would.
    if l.main_align == MainAlign::SpaceAround {
        lines.push("// spread with space around: the design leaves half a gap at each end, this leaves none".into());
    }
    let [t, r, b, lft] = l.padding;
    if [t, r, b, lft].iter().any(|p| *p > 0.0) {
        let side = |at: usize, p: f64| bound(doc, n, &PADDING[at], num(p));
        lines.push(format!("{v}.isLayoutMarginsRelativeArrangement = true"));
        lines.push(format!(
            "{v}.directionalLayoutMargins = NSDirectionalEdgeInsets(top: {}, leading: {}, bottom: {}, trailing: {})",
            side(0, t),
            side(3, lft),
            side(2, b),
            side(1, r)
        ));
    }
    lines
}

/// A view's background, corners, clipping, border, shadow and opacity; notes on the fills UIKit
/// can't set as one colour go into `out`.
fn look_lines(doc: &Document, n: &Node, v: &str, (w, h): (&str, &str), has_kids: bool, out: &mut String) -> Vec<String> {
    let mut lines = Vec::new();
    if paints_a_box(n) {
        out.push_str(&pattern_notes(n, PAD));
        for (_, p) in visible_fills(n) {
            match &p.kind {
                PaintKind::Gradient(_) => out.push_str(&format!("{PAD}// gradient fill: its first colour here; a CAGradientLayer draws all of it\n")),
                PaintKind::Image(img) => out.push_str(&format!(
                    "{PAD}// image fill: UIImage(named: {}) in a UIImageView behind the content\n",
                    literal(&image_asset(doc, img).0, false)
                )),
                _ => {}
            }
        }
        lines.extend(first_fill(n).map(|c| format!("{v}.backgroundColor = {}", bound(doc, n, &["fill"], ui_color(c)))));
    }
    match &n.kind {
        // A circle is rounded by half its size; any other ellipse is masked to its oval.
        NodeKind::Ellipse { .. } if n.width == n.height => lines.push(format!("{v}.layer.cornerRadius = {}", num(n.width / 2.0))),
        NodeKind::Ellipse { .. } => lines.push(format!(
            "{v}.layer.mask = {{ let oval = CAShapeLayer(); oval.path = UIBezierPath(ovalIn: CGRect(x: 0, y: 0, width: {w}, height: {h})).cgPath; return oval }}()"
        )),
        _ if radius(n) > 0.0 && paints_a_box(n) => lines.push(format!("{v}.layer.cornerRadius = {}", bound(doc, n, &["cornerRadius"], num(radius(n))))),
        _ => {}
    }
    let shadow = drop_shadow(n);
    if n.clip && has_kids {
        lines.push(match shadow {
            Some(_) => "// clipping would hide the shadow: clip a subview that holds the content instead".into(),
            None => format!("{v}.clipsToBounds = true"),
        });
    }
    if !matches!(n.kind, NodeKind::Vector { .. })
        && let Some(c) = stroke_color(n)
    {
        lines.push(format!("{v}.layer.borderColor = {}.cgColor", bound(doc, n, &["stroke"], ui_color(c))));
        lines.push(format!("{v}.layer.borderWidth = {}", bound(doc, n, &["strokeWeight"], num(n.stroke.weight))));
    }
    if let Some(s) = shadow {
        lines.push(format!("{v}.layer.shadowColor = {}.cgColor", ui_color(s.color)));
        lines.push(format!("{v}.layer.shadowOpacity = 1"));
        lines.push(format!("{v}.layer.shadowRadius = {}", num(s.radius / 2.0)));
        lines.push(format!("{v}.layer.shadowOffset = CGSize(width: {}, height: {})", num(s.offset.0), num(s.offset.1)));
    }
    if n.opacity < 1.0 {
        lines.push(format!("{v}.alpha = {}", bound(doc, n, &["opacity"], num(f64::from(n.opacity)))));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;
    use crate::codegen::{CodeLang, code_for};
    use crate::params::id_of;
    use serde_json::json;

    fn make(s: &mut Session, cmd: &str, params: serde_json::Value) -> NodeId {
        id_of(&s.execute(cmd, &params).unwrap()["id"]).unwrap()
    }

    /// A vertical auto layout card (gap 8, padding 16 12) with a title and a fixed-size box.
    fn card(s: &mut Session) -> NodeId {
        let f = make(s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 120, "name": "Card"}));
        s.execute("node.set", &json!({"id": f, "props": {"fills": ["#FFFFFF"], "cornerRadius": 12}})).unwrap();
        make(s, "text.create", json!({"text": "Say \"hi\"\nnow", "x": 0, "y": 0, "parent": f, "name": "Title"}));
        make(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 40, "height": 30, "parent": f, "name": "Box"}));
        s.execute("layout.add", &json!({"ids": [f]})).unwrap();
        let props = json!({"layout": "vertical", "gap": 8, "paddingTop": 16, "paddingBottom": 16, "paddingLeft": 12, "paddingRight": 12});
        s.execute("node.set", &json!({"id": f, "props": props})).unwrap();
        f
    }

    #[test]
    fn auto_layout_frame_is_a_stack_with_its_gap_and_padding() {
        let mut s = Session::new();
        let f = card(&mut s);
        let code = code_for(s.doc().unwrap(), f, CodeLang::UiKit);
        for want in [
            "@MainActor\nfunc makeCard() -> UIView {",
            "let card = UIStackView()",
            "card.axis = .vertical",
            "card.spacing = 8",
            "card.isLayoutMarginsRelativeArrangement = true",
            "card.directionalLayoutMargins = NSDirectionalEdgeInsets(top: 16, leading: 12, bottom: 16, trailing: 12)",
            "card.addArrangedSubview(title)",
            "card.addArrangedSubview(box)",
            "box.widthAnchor.constraint(equalToConstant: 40).isActive = true",
            "card.layer.cornerRadius = 12",
            "card.backgroundColor = UIColor(red: 1, green: 1, blue: 1, alpha: 1)",
            "title.text = \"Say \\\"hi\\\"\\nnow\"",
            "return card",
        ] {
            assert!(code.contains(want), "{want}:\n{code}");
        }
        assert!(code.find("let title").unwrap() < code.find("card.addArrangedSubview(title)").unwrap(), "{code}");
    }

    #[test]
    fn free_children_keep_their_frames() {
        let mut s = Session::new();
        let f = make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 100, "name": "Free"}));
        let e = make(&mut s, "shape.ellipse", json!({"x": 10, "y": 20, "width": 24, "height": 24, "parent": f, "name": "Dot"}));
        s.execute("node.set", &json!({"id": e, "props": {"fills": ["#FF0000"]}})).unwrap();
        let code = code_for(s.doc().unwrap(), f, CodeLang::UiKit);
        assert!(code.contains("let free = UIView()"), "{code}");
        assert!(!code.contains("UIStackView"), "{code}");
        assert!(code.contains("dot.frame = CGRect(x: 10, y: 20, width: 24, height: 24)"), "{code}");
        assert!(code.contains("dot.layer.cornerRadius = 12"), "a circle: {code}");
        assert!(code.contains("free.addSubview(dot)"), "{code}");
    }

    #[test]
    fn text_attributes_shadows_and_variables() {
        let mut s = Session::new();
        let f = card(&mut s);
        s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
        s.execute("variable.create", &json!({"collection": "Tokens", "name": "space", "type": "number", "value": 8})).unwrap();
        s.execute("variable.update", &json!({"variable": "space", "codeSyntax": {"iOS": "Spacing.sm"}})).unwrap();
        s.execute("variable.bind", &json!({"ids": [f], "field": "gap", "variable": "space"})).unwrap();
        let t = s.doc().unwrap().node(f).unwrap().children[0];
        s.execute("node.set", &json!({"id": t, "props": {"letterSpacing": 2, "textDecoration": "underline"}})).unwrap();
        s.execute("effect.add", &json!({"ids": [f], "type": "dropShadow"})).unwrap();
        let code = code_for(s.doc().unwrap(), f, CodeLang::UiKit);
        assert!(code.contains("card.spacing = Spacing.sm"), "{code}");
        assert!(code.contains("title.attributedText = NSAttributedString(string: "), "{code}");
        assert!(code.contains(".kern: 2") && code.contains(".underlineStyle: NSUnderlineStyle.single.rawValue"), "{code}");
        assert!(code.contains("card.layer.shadowOffset = CGSize("), "{code}");
        assert!(!code.contains("card.clipsToBounds"), "clipping would hide the shadow: {code}");
    }

    #[test]
    fn children_filling_a_stack_across_are_tied_to_its_margins() {
        let mut s = Session::new();
        let f = card(&mut s);
        let b = s.doc().unwrap().node(f).unwrap().children[1];
        s.execute("node.set", &json!({"id": b, "props": {"sizingH": "fill"}})).unwrap();
        let code = code_for(s.doc().unwrap(), f, CodeLang::UiKit);
        let tie = "box.widthAnchor.constraint(equalTo: card.layoutMarginsGuide.widthAnchor).isActive = true";
        assert!(code.contains(tie), "{code}");
        assert!(code.find("card.addArrangedSubview(box)").unwrap() < code.find(tie).unwrap(), "activated after it joins the stack: {code}");
        assert!(!code.contains("box.widthAnchor.constraint(equalToConstant"), "{code}");
        // Across a row is its height; without padding the stack's own edges.
        s.execute("node.set", &json!({"id": f, "props": {"layout": "horizontal", "padding": 0, "sizingH": "fixed", "sizingV": "fixed"}})).unwrap();
        s.execute("node.set", &json!({"id": b, "props": {"sizingH": "fixed", "sizingV": "fill"}})).unwrap();
        let code = code_for(s.doc().unwrap(), f, CodeLang::UiKit);
        assert!(code.contains("box.heightAnchor.constraint(equalTo: card.heightAnchor).isActive = true"), "{code}");
        assert!(code.contains("box.widthAnchor.constraint(equalToConstant: "), "a fixed width stays: {code}");
        assert!(!code.contains("title.widthAnchor") && !code.contains("title.heightAnchor"), "hugging text stays free: {code}");
    }

    /// A fixed 300 wide row (padding 10, gap 8) of two fixed 40 wide buttons, packed by `align`.
    fn row(s: &mut Session, align: &str) -> String {
        let f = make(s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 60, "name": "Row"}));
        for name in ["Ok", "Cancel"] {
            make(s, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 40, "parent": f, "name": name}));
        }
        s.execute("layout.add", &json!({"ids": [f]})).unwrap();
        let props = json!({"layout": "horizontal", "gap": 8, "padding": 10, "sizingH": "fixed", "sizingV": "fixed", "mainAlign": align});
        s.execute("node.set", &json!({"id": f, "props": props})).unwrap();
        s.execute("node.set", &json!({"id": f, "props": {"width": 300, "height": 60}})).unwrap();
        assert_eq!(s.doc().unwrap().node(f).map(|n| n.width), Some(300.0), "the row keeps its width");
        code_for(s.doc().unwrap(), f, CodeLang::UiKit)
    }

    #[test]
    fn a_fixed_stack_packs_its_children_with_spacers() {
        let mut s = Session::new();
        let code = row(&mut s, "min");
        for want in [
            "ok.widthAnchor.constraint(equalToConstant: 40)",
            "cancel.widthAnchor.constraint(equalToConstant: 40)",
            "row.spacing = 8",
            "row.setCustomSpacing(0, after: cancel)",
            "let rowSpacer = UIView()",
            "rowSpacer.setContentHuggingPriority(UILayoutPriority(1), for: .horizontal)",
        ] {
            assert!(code.contains(want), "{want}:\n{code}");
        }
        assert!(code.find("row.addArrangedSubview(cancel)").unwrap() < code.find("row.addArrangedSubview(rowSpacer)").unwrap(), "{code}");
        // Centred: a spacer on each side, as wide as each other; at the end: one before them.
        let code = row(&mut s, "center");
        assert!(code.find("row.addArrangedSubview(rowSpacer)").unwrap() < code.find("row.addArrangedSubview(ok)").unwrap(), "{code}");
        assert!(code.contains("rowSpacer2.widthAnchor.constraint(equalTo: rowSpacer.widthAnchor).isActive = true"), "{code}");
        let code = row(&mut s, "max");
        assert!(code.contains("row.setCustomSpacing(0, after: rowSpacer)") && !code.contains("rowSpacer2"), "{code}");
        // Spread children and hugging stacks leave nothing over.
        assert!(!row(&mut s, "spaceBetween").contains("Spacer"));
        let f = make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 60, "name": "Hug"}));
        make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 40, "parent": f}));
        s.execute("layout.add", &json!({"ids": [f]})).unwrap();
        assert!(!code_for(s.doc().unwrap(), f, CodeLang::UiKit).contains("Spacer"));
    }

    /// A fixed 300 wide row of a hugging label between two boxes that fill along it.
    fn mixed_row(s: &mut Session) -> String {
        let f = make(s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 60, "name": "Mixed"}));
        let a = make(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 40, "height": 40, "parent": f, "name": "Left"}));
        make(s, "text.create", json!({"text": "Hi", "x": 0, "y": 0, "parent": f, "name": "Label"}));
        let b = make(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 40, "height": 40, "parent": f, "name": "Right"}));
        s.execute("layout.add", &json!({"ids": [f]})).unwrap();
        s.execute("node.set", &json!({"id": f, "props": {"layout": "horizontal", "padding": 0, "sizingH": "fixed", "sizingV": "fixed"}})).unwrap();
        s.execute("node.set", &json!({"id": f, "props": {"width": 300, "height": 60}})).unwrap();
        for id in [a, b] {
            s.execute("node.set", &json!({"id": id, "props": {"sizingH": "fill"}})).unwrap();
        }
        code_for(s.doc().unwrap(), f, CodeLang::UiKit)
    }

    #[test]
    fn filling_children_take_the_room_in_equal_shares_and_hugging_ones_keep_theirs() {
        let mut s = Session::new();
        let code = mixed_row(&mut s);
        for want in [
            "left.setContentHuggingPriority(UILayoutPriority(1), for: .horizontal)",
            "right.setContentHuggingPriority(UILayoutPriority(1), for: .horizontal)",
            "right.widthAnchor.constraint(equalTo: left.widthAnchor).isActive = true",
        ] {
            assert!(code.contains(want), "{want}:\n{code}");
        }
        assert!(!code.contains("label.setContentHuggingPriority") && !code.contains("label.widthAnchor"), "the label hugs: {code}");
        assert!(!code.contains("left.widthAnchor.constraint(equalToConstant") && !code.contains("Spacer"), "{code}");
    }

    #[test]
    fn a_hugging_grid_in_a_stack_keeps_its_size() {
        let mut s = Session::new();
        let col = make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "Column"}));
        let g = make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 60, "parent": col, "name": "Tags"}));
        for _ in 0..3 {
            make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 50, "height": 20, "parent": g}));
        }
        s.execute("layout.add", &json!({"ids": [col]})).unwrap();
        s.execute("node.set", &json!({"id": col, "props": {"layout": "vertical"}})).unwrap();
        s.execute("layout.add", &json!({"ids": [g]})).unwrap();
        s.execute("node.set", &json!({"id": g, "props": {"layout": "horizontal", "wrap": true, "sizingH": "hug", "sizingV": "hug"}})).unwrap();
        let code = code_for(s.doc().unwrap(), col, CodeLang::UiKit);
        assert!(code.contains("let tags = UIView()") && code.contains("column.addArrangedSubview(tags)"), "{code}");
        assert!(
            code.contains("tags.widthAnchor.constraint(equalToConstant: ") && code.contains("tags.heightAnchor.constraint(equalToConstant: "),
            "{code}"
        );
    }

    #[test]
    fn spreading_evenly_leaves_room_at_the_ends_and_around_says_what_it_leaves_out() {
        let mut s = Session::new();
        let code = row(&mut s, "spaceEvenly");
        assert!(code.contains("row.distribution = .equalSpacing"), "{code}");
        assert!(code.contains("rowEdge.widthAnchor.constraint(equalToConstant: 0)"), "{code}");
        assert!(code.find("row.addArrangedSubview(rowEdge)").unwrap() < code.find("row.addArrangedSubview(ok)").unwrap(), "{code}");
        assert!(code.find("row.addArrangedSubview(cancel)").unwrap() < code.find("row.addArrangedSubview(rowEdge2)").unwrap(), "{code}");
        let code = row(&mut s, "spaceBetween");
        assert!(!code.contains("rowEdge"), "{code}");
        let code = row(&mut s, "spaceAround");
        assert!(code.contains("// spread with space around"), "{code}");
    }

    #[test]
    fn a_row_filling_its_parent_packs_its_children_with_spacers() {
        let mut s = Session::new();
        let col = make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "Column"}));
        let r = make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 60, "parent": col, "name": "Row"}));
        for name in ["Ok", "Cancel"] {
            make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 40, "parent": r, "name": name}));
        }
        s.execute("layout.add", &json!({"ids": [col]})).unwrap();
        s.execute("node.set", &json!({"id": col, "props": {"layout": "vertical", "padding": 0, "sizingH": "fixed", "sizingV": "fixed"}})).unwrap();
        s.execute("node.set", &json!({"id": col, "props": {"width": 300, "height": 200}})).unwrap();
        s.execute("layout.add", &json!({"ids": [r]})).unwrap();
        s.execute("node.set", &json!({"id": r, "props": {"layout": "horizontal", "gap": 8, "padding": 0, "sizingH": "fill"}})).unwrap();
        let doc = s.doc().unwrap();
        let row = doc.node(r).unwrap();
        assert!(row.width > 88.0, "room is left over in the row: {}", row.width);
        let code = code_for(doc, col, CodeLang::UiKit);
        assert!(code.contains("row.widthAnchor.constraint(equalTo: column.widthAnchor).isActive = true"), "{code}");
        assert!(code.contains("ok.widthAnchor.constraint(equalToConstant: 40)"), "{code}");
        assert!(code.contains("let rowSpacer = UIView()") && code.contains("row.setCustomSpacing(0, after: cancel)"), "{code}");
    }

    #[test]
    fn swift_keywords_are_not_view_names_and_italics_are_kept() {
        let mut s = Session::new();
        let f = make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100, "name": "Inout"}));
        let t = make(&mut s, "text.create", json!({"text": "Hi", "x": 0, "y": 0, "parent": f, "name": "subscript"}));
        let code = code_for(s.doc().unwrap(), f, CodeLang::UiKit);
        assert!(code.contains("let inoutValue = UIView()") && code.contains("let subscriptValue = UILabel()"), "{code}");
        assert!(!code.contains("traitItalic"), "{code}");
        s.execute("node.set", &json!({"id": t, "props": {"fontStyle": "Italic"}})).unwrap();
        let code = code_for(s.doc().unwrap(), f, CodeLang::UiKit);
        assert!(code.contains(".symbolic: UIFontDescriptor.SymbolicTraits.traitItalic.rawValue"), "{code}");
    }

    #[test]
    fn uikit_is_offered_and_parses() {
        assert!(CodeLang::ALL.contains(&CodeLang::UiKit));
        assert_eq!(CodeLang::from_id("UIKit"), Some(CodeLang::UiKit));
        let mut s = Session::new();
        let f = card(&mut s);
        // An oval named by a keyword that fills the stack, an italic line height and a shadow reach
        // the rest of the statements.
        let e = make(&mut s, "shape.ellipse", json!({"x": 0, "y": 0, "width": 40, "height": 20, "parent": f, "name": "inout"}));
        s.execute("node.set", &json!({"id": e, "props": {"sizingH": "fill"}})).unwrap();
        let t = s.doc().unwrap().node(f).unwrap().children[0];
        s.execute("node.set", &json!({"id": t, "props": {"lineHeight": 20, "fontStyle": "Italic"}})).unwrap();
        s.execute("effect.add", &json!({"ids": [f], "type": "dropShadow"})).unwrap();
        let out = s.execute("inspect.code", &json!({"id": f, "language": "uikit"})).unwrap();
        assert_eq!(out["language"], "uikit");
        let code = out["code"].as_str().unwrap().to_string();
        assert!(code.contains(".paragraphStyle: titleParagraph") && code.contains("CAShapeLayer()"), "{code}");
        // Spacers, end views and filling children too, as more functions in the file; the second
        // row is renamed, since one file can't declare `makeRow` twice.
        let evenly = row(&mut s, "spaceEvenly").replacen("func makeRow()", "func makeEvenRow()", 1);
        let code = format!("{code}\n{}\n{evenly}\n{}", row(&mut s, "center"), mixed_row(&mut s));
        let factories: Vec<&str> = code.lines().filter(|l| l.starts_with("func make")).collect();
        let unique: std::collections::HashSet<&&str> = factories.iter().collect();
        assert_eq!((factories.len(), unique.len()), (4, 4), "one declaration per factory: {code}");
        let path = std::env::temp_dir().join(format!("figcraft-uikit-{}.swift", std::process::id()));
        std::fs::write(&path, &code).unwrap();
        let parse = std::process::Command::new("swiftc").arg("-parse").arg(&path).output();
        // Type-checked against UIKit in Swift 6 mode where an iOS SDK is installed (Xcode).
        let sdk = std::process::Command::new("xcrun").args(["--sdk", "iphonesimulator", "--show-sdk-path"]).output();
        let typecheck = sdk.ok().filter(|o| o.status.success()).map(|_| {
            std::process::Command::new("xcrun")
                .args(["--sdk", "iphonesimulator", "swiftc", "-typecheck", "-swift-version", "6", "-target", "arm64-apple-ios17.0-simulator"])
                .arg(&path)
                .output()
        });
        let _ = std::fs::remove_file(&path);
        match parse {
            // Without a Swift toolchain there is nothing to parse with; the checks above still hold.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => eprintln!("swiftc not found: the UIKit code was not parsed"),
            Err(e) => panic!("{e}"),
            Ok(o) => assert!(o.status.success(), "{}\n{code}", String::from_utf8_lossy(&o.stderr)),
        }
        match typecheck {
            None => eprintln!("no iOS SDK: the UIKit code was not type-checked"),
            Some(o) => {
                let o = o.unwrap();
                assert!(o.status.success(), "{}\n{code}", String::from_utf8_lossy(&o.stderr));
            }
        }
    }
}
