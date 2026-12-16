use super::{
    Color, CrossAlign, Ctx, LayoutMode, MainAlign, Node, NodeId, NodeKind, PADDING, PaintKind, TextAlignH, drop_shadow, first_fill, indent, named,
    num, paints_a_box, radius, stroke_color, visible_fills,
};
use figcraft_doc::{AutoLayout, Document};

// ------------------------------------------------------------------ Android view XML

const ANDROID_NS: &str = "http://schemas.android.com/apk/res/android";
const APP_NS: &str = "http://schemas.android.com/apk/res-auto";

/// Where a view sits in its parent, which decides its layout attributes.
#[derive(Clone, Copy)]
enum Place<'a> {
    /// The file's root element, which declares the namespaces.
    Root,
    /// In a `LinearLayout`: after the first child, the gap is the margin before the view.
    Linear { vertical: bool, gap: Option<&'a str> },
    /// In a `ConstraintLayout`, at an offset inside the parent's padding: pinned to its top start
    /// corner, or with `after` (the flow sibling before it, whether the flow is vertical, and the
    /// gap) chained after that sibling along the flow and pinned across it.
    Free { x: f64, y: f64, after: Option<(NodeId, bool, Option<&'a str>)> },
}

/// The id a view in a `ConstraintLayout` has, so a sibling can be chained after it.
fn view_id(id: NodeId) -> String {
    format!("layer_{}", id.0)
}

/// Android layout XML for a layer and its subtree: auto layout frames are `LinearLayout`s (their
/// gap as the margin before each child after the first, their padding as padding), other frames
/// and groups `ConstraintLayout`s with their children pinned at their offsets; lengths in dp, text
/// sizes in sp. Corners, strokes, ovals and gradient or image fills need a background drawable,
/// which a comment above the view names.
pub(crate) fn android(doc: &Document, id: NodeId) -> String {
    if !doc.contains(id) {
        return String::new();
    }
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    view(&Ctx::new(doc, id), id, 0, Place::Root, &mut out);
    out
}

/// A bound variable's Android code syntax, else `value`.
fn bound(doc: &Document, n: &Node, fields: &[&str], value: String) -> String {
    named(doc, n, "ANDROID", fields, value)
}

/// [`bound`] for a length in `dp`.
fn bound_dp(doc: &Document, n: &Node, fields: &[&str], value: f64) -> String {
    bound(doc, n, fields, format!("{}dp", num(value)))
}

/// `#RRGGBB`, or `#AARRGGBB` when the colour isn't opaque.
fn android_color(c: Color) -> String {
    match c.to_rgba8() {
        [r, g, b, 255] => format!("#{r:02X}{g:02X}{b:02X}"),
        [r, g, b, a] => format!("#{a:02X}{r:02X}{g:02X}{b:02X}"),
    }
}

/// `s` escaped for an XML attribute value; characters XML can't hold are left out.
fn xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#9;"),
            // Control characters and the two noncharacters XML 1.0 forbids.
            c if c.is_control() || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {}
            c => out.push(c),
        }
    }
    out
}

/// [`bound_dp`], `None` for a zero length no variable names (a bound one stays, whatever its value).
fn bound_len(doc: &Document, n: &Node, fields: &[&str], value: f64) -> Option<String> {
    let s = bound_dp(doc, n, fields, value);
    (value != 0.0 || s != format!("{}dp", num(value))).then_some(s)
}

/// Text as Android reads a string attribute: quotes, backslashes and line breaks escaped, and a
/// leading `@` or `?` escaped so it isn't taken for a resource reference.
fn android_text(s: &str) -> String {
    let mut out = String::new();
    for (i, c) in s.chars().take(10_000).enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '"' => out.push_str("\\\""),
            '\n' | '\u{2028}' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '@' | '?' if i == 0 => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// A resource name part: ASCII letters, digits and `_`, nothing else.
fn resource_part(s: &str) -> String {
    let part: String = s.trim().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    part.trim_matches('_').to_string()
}

/// An element with its attributes, one per line; `empty` closes it at once.
fn open(out: &mut String, depth: usize, tag: &str, attrs: &[(&str, String)], empty: bool) {
    let pad = indent(depth);
    out.push_str(&format!("{pad}<{tag}"));
    for (k, v) in attrs {
        out.push_str(&format!("\n{pad}    {k}=\"{}\"", xml(v)));
    }
    out.push_str(if empty { " />\n" } else { ">\n" });
}

/// What a layer's background needs beyond one colour, as a comment above it (`None` for nothing).
fn drawable_note(n: &Node) -> Option<String> {
    let mut parts = Vec::new();
    if matches!(n.kind, NodeKind::Ellipse { .. }) {
        parts.push("an oval".to_string());
    } else if radius(n) > 0.0 {
        parts.push(format!("{}dp corners", num(radius(n))));
    }
    if let Some(c) = stroke_color(n) {
        parts.push(format!("a {}dp {} stroke", num(n.stroke.weight), android_color(c)));
    }
    let fills: Vec<_> = visible_fills(n).collect();
    if fills.iter().any(|(_, p)| !matches!(p.kind, PaintKind::Solid { .. })) {
        parts.push("gradient, image or pattern fills".into());
    }
    if fills.len() > 1 {
        parts.push(format!("{} fills (the background is the bottom one)", fills.len()));
    }
    (!parts.is_empty()).then(|| format!("<!-- needs a background drawable for {} -->", parts.join(", ")))
}

/// A `LinearLayout`'s gravity for its main and cross alignment (`None` at the top start).
fn gravity(l: &AutoLayout) -> Option<String> {
    let vertical = l.mode == LayoutMode::Vertical;
    let main = match l.main_align {
        MainAlign::Center => Some(if vertical { "center_vertical" } else { "center_horizontal" }),
        MainAlign::Max => Some(if vertical { "bottom" } else { "end" }),
        _ => None,
    };
    let cross = match l.cross_align {
        CrossAlign::Center => Some(if vertical { "center_horizontal" } else { "center_vertical" }),
        CrossAlign::Max => Some(if vertical { "end" } else { "bottom" }),
        _ => None,
    };
    let g: Vec<&str> = [main, cross].into_iter().flatten().collect();
    (!g.is_empty()).then(|| g.join("|"))
}

/// The attributes that place view `id` in its parent (the namespaces on the root, an id in a
/// `ConstraintLayout`), first.
fn placement(place: Place, id: NodeId, a: &mut Vec<(&str, String)>) {
    match place {
        Place::Root => {
            a.insert(0, ("xmlns:app", APP_NS.into()));
            a.insert(0, ("xmlns:android", ANDROID_NS.into()));
        }
        Place::Free { .. } => a.insert(0, ("android:id", format!("@+id/{}", view_id(id)))),
        Place::Linear { .. } => {}
    }
    match place {
        Place::Root | Place::Linear { gap: None, .. } => {}
        Place::Linear { vertical, gap: Some(g) } => {
            a.push((if vertical { "android:layout_marginTop" } else { "android:layout_marginStart" }, g.into()))
        }
        Place::Free { x, y, after: None } => {
            a.push(("app:layout_constraintStart_toStartOf", "parent".into()));
            a.push(("app:layout_constraintTop_toTopOf", "parent".into()));
            a.push(("android:layout_marginStart", format!("{}dp", num(x))));
            a.push(("android:layout_marginTop", format!("{}dp", num(y))));
        }
        Place::Free { x, y, after: Some((prev, vertical, gap)) } => {
            let prev = format!("@id/{}", view_id(prev));
            if vertical {
                a.push(("app:layout_constraintStart_toStartOf", "parent".into()));
                a.push(("app:layout_constraintTop_toBottomOf", prev));
                a.push(("android:layout_marginStart", format!("{}dp", num(x))));
                a.extend(gap.map(|g| ("android:layout_marginTop", g.to_string())));
            } else {
                a.push(("app:layout_constraintStart_toEndOf", prev));
                a.push(("app:layout_constraintTop_toTopOf", "parent".into()));
                a.extend(gap.map(|g| ("android:layout_marginStart", g.to_string())));
                a.push(("android:layout_marginTop", format!("{}dp", num(y))));
            }
        }
    }
}

fn view(ctx: &Ctx, id: NodeId, depth: usize, place: Place, out: &mut String) {
    let Some(n) = ctx.doc.node(id) else { return };
    let doc = ctx.doc;
    let pad = indent(depth);
    if ctx.too_deep(depth) {
        out.push_str(&format!("{pad}<!-- deeper layers left out -->\n"));
        return;
    }
    let mut a: Vec<(&str, String)> =
        vec![("android:layout_width", bound_dp(doc, n, &["width"], n.width)), ("android:layout_height", bound_dp(doc, n, &["height"], n.height))];
    placement(place, id, &mut a);
    let opacity = num(f64::from(n.opacity));
    let alpha = bound(doc, n, &["opacity"], opacity.clone());
    if n.opacity < 1.0 || alpha != opacity {
        a.push(("android:alpha", alpha));
    }
    if let Some(s) = drop_shadow(n) {
        a.push(("android:elevation", format!("{}dp", num(s.radius / 2.0))));
    }
    let fill = first_fill(n).map(|c| bound(doc, n, &["fill"], android_color(c)));
    if paints_a_box(n)
        && let Some(note) = drawable_note(n)
    {
        out.push_str(&format!("{pad}{note}\n"));
    }
    match &n.kind {
        NodeKind::Text(t) => {
            a.push(("android:text", bound(doc, n, &["characters"], android_text(&t.characters))));
            a.push(("android:textSize", bound(doc, n, &["fontSize"], format!("{}sp", num(t.style.font_size)))));
            if let Some(c) = fill {
                a.push(("android:textColor", c));
            }
            let font = resource_part(&t.style.font_family).to_ascii_lowercase();
            if !font.is_empty() {
                let font = if font.starts_with(|c: char| c.is_ascii_digit()) { format!("font_{font}") } else { font };
                a.push(("android:fontFamily", bound(doc, n, &["fontFamily"], format!("@font/{font}"))));
            }
            let weight = (t.style.weight().clamp(100, 900) / 100) * 100;
            if weight >= 600 {
                a.push(("android:textStyle", "bold".into()));
            }
            if weight != 400 {
                a.push(("android:textFontWeight", weight.to_string()));
            }
            match t.align_h {
                TextAlignH::Center => a.push(("android:gravity", "center_horizontal".into())),
                TextAlignH::Right => a.push(("android:gravity", "end".into())),
                TextAlignH::Left | TextAlignH::Justified => {}
            }
            // A shared text style is a text appearance of the same name.
            let appearance = t
                .text_style_link()
                .flatten()
                .and_then(|s| doc.style(s))
                .map(|s| s.name.split('/').map(resource_part).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("."));
            if let Some(name) = appearance.filter(|s| !s.is_empty()) {
                a.push(("android:textAppearance", format!("@style/TextAppearance.{name}")));
            }
            open(out, depth, "TextView", &a, true);
        }
        NodeKind::Ellipse { .. } | NodeKind::Rectangle => {
            a.extend(fill.map(|c| ("android:background", c)));
            open(out, depth, "View", &a, true);
        }
        k if k.is_frame_like() || matches!(k, NodeKind::Group) => {
            a.extend(fill.map(|c| ("android:background", c)));
            let children = ctx.kids(n);
            let is_absolute = |c: &NodeId| doc.node(*c).is_some_and(|cn| cn.child_layout.absolute);
            // Rows or columns, wrapping or not: the gap is between neighbours on one line.
            let rows = n.layout.as_ref().filter(|l| l.mode != LayoutMode::Grid);
            // A single line whose gap is its own (not space between, around or evenly) with no
            // child ignoring it is a `LinearLayout`. Other layouts are a `ConstraintLayout` with the
            // children where the layout put them (see the loop below).
            let linear = rows.filter(|l| {
                !l.wrap && matches!(l.main_align, MainAlign::Min | MainAlign::Center | MainAlign::Max) && !children.iter().any(is_absolute)
            });
            let gap = rows.and_then(|l| bound_len(doc, n, &["gap"], l.gap));
            // Any auto layout keeps its padding (and the names bound to it); pinned offsets are
            // measured inside it.
            let [pt, _, _, pl] = n.layout.as_ref().map_or([0.0; 4], |l| l.padding);
            if let Some(l) = &n.layout {
                let [t, r, b, lft] = l.padding;
                for (attr, at, v) in
                    [("android:paddingStart", 3, lft), ("android:paddingTop", 0, t), ("android:paddingEnd", 1, r), ("android:paddingBottom", 2, b)]
                {
                    a.extend(bound_len(doc, n, &PADDING[at], v).map(|v| (attr, v)));
                }
            }
            let tag = match linear {
                Some(l) => {
                    let vertical = l.mode == LayoutMode::Vertical;
                    a.push(("android:orientation", if vertical { "vertical" } else { "horizontal" }.into()));
                    a.extend(gravity(l).map(|g| ("android:gravity", g)));
                    "LinearLayout"
                }
                None => "androidx.constraintlayout.widget.ConstraintLayout",
            };
            if children.is_empty() {
                open(out, depth, tag, &a, true);
                return;
            }
            open(out, depth, tag, &a, false);
            let mut prev = None;
            for (i, c) in children.iter().enumerate() {
                let place = match linear {
                    Some(l) => Place::Linear { vertical: l.mode == LayoutMode::Vertical, gap: gap.as_deref().filter(|_| i > 0) },
                    None => {
                        let [_, _, _, _, x, y] = doc.node(*c).map_or([0.0; 6], |cn| cn.transform.as_coeffs());
                        // A child the layout put the gap after the one before it (on the same line)
                        // is chained to that one, which keeps the gap's name; the others are pinned.
                        let after = match (rows.filter(|_| !is_absolute(c)), doc.node(*c)) {
                            (Some(l), Some(cn)) => {
                                let vertical = l.mode == LayoutMode::Vertical;
                                let (at, size) = if vertical { (y, cn.height) } else { (x, cn.width) };
                                let after: Option<(NodeId, f64)> = prev.replace((*c, at + size));
                                after.filter(|(_, end)| (at - (end + l.gap)).abs() < 1e-3).map(|(p, _)| (p, vertical, gap.as_deref()))
                            }
                            _ => None,
                        };
                        Place::Free { x: x - pl, y: y - pt, after }
                    }
                };
                view(ctx, *c, depth + 1, place, out);
            }
            out.push_str(&format!("{pad}</{tag}>\n"));
        }
        _ => {
            out.push_str(&format!("{pad}<!-- {}: export as a vector drawable -->\n", n.kind.label()));
            a.push(("android:src", "@drawable/asset".into()));
            a.push(("android:contentDescription", android_text(&n.name)));
            open(out, depth, "ImageView", &a, true);
        }
    }
}
