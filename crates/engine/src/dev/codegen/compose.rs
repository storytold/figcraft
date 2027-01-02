use super::swift::one_line;
use super::{
    CodeLang, Color, CrossAlign, Ctx, GradientKind, ImageScaleMode, LayoutMode, MainAlign, Node, NodeId, NodeKind, PADDING, Paint, PaintKind,
    crop_frame, drop_shadow, first_fill, gradient_axis, gradient_stops, image_asset, indent, is_circle, literal, named, native_gradient_kind, num,
    num6, paints_a_box, pattern_notes, radius, stroke_color, text_paints, tile_scale, visible_fills,
};
use figcraft_doc::{AutoLayout, Document};

// ------------------------------------------------------------------ Jetpack Compose

/// `Color(0xAARRGGBB)`, as Compose and Flutter both write a colour.
pub(crate) fn kotlin_color(c: Color) -> String {
    let [r, g, b, a] = c.to_rgba8();
    format!("Color(0x{a:02X}{r:02X}{g:02X}{b:02X})")
}

/// A bound variable's Android code syntax, else `value`.
fn bound(doc: &Document, n: &Node, fields: &[&str], value: String) -> String {
    named(doc, n, "ANDROID", fields, value)
}

/// [`bound`] for a length: `value` in `dp`.
fn bound_dp(doc: &Document, n: &Node, fields: &[&str], value: f64) -> String {
    bound(doc, n, fields, format!("{}.dp", num(value)))
}

/// One end of a linear brush's axis along one direction: `sign` is 0 for none, 1 for with the
/// axis and -1 against it. `Float.POSITIVE_INFINITY` stands for the far edge, which a modifier
/// can't know in pixels.
fn compose_edge(sign: i8) -> (&'static str, &'static str) {
    match sign {
        0 => ("0f", "0f"),
        s if s > 0 => ("0f", "Float.POSITIVE_INFINITY"),
        _ => ("Float.POSITIVE_INFINITY", "0f"),
    }
}

/// A direction's sign: its component counts as none when it is at most tan 22.5 degrees of the other.
fn compose_sign(v: f64, other: f64) -> i8 {
    if v.abs() <= 0.4142 * other.abs() {
        0
    } else if v > 0.0 {
        1
    } else {
        -1
    }
}

/// A gradient fill as a Compose `Brush` for a `w` x `h` layer. A linear gradient snaps to the
/// nearest of eight directions; radial and angular ones sit at the box's centre.
fn compose_gradient(g: &figcraft_color::Gradient, w: f64, h: f64, opacity: f32) -> String {
    let stops = gradient_stops(g, opacity).into_iter().map(|(at, c)| format!("{}f to {}", num(at), kotlin_color(c))).collect::<Vec<_>>().join(", ");
    match native_gradient_kind(g) {
        GradientKind::Linear => {
            let (dx, dy) = gradient_axis(g, w, h);
            let (sx, sy) = if dx == 0.0 && dy == 0.0 { (0, 1) } else { (compose_sign(dx, dy), compose_sign(dy, dx)) };
            let ((x0, x1), (y0, y1)) = (compose_edge(sx), compose_edge(sy));
            format!("Brush.linearGradient({stops}, start = Offset({x0}, {y0}), end = Offset({x1}, {y1}))")
        }
        GradientKind::Angular => format!("Brush.sweepGradient({stops})"),
        _ => format!("Brush.radialGradient({stops})"),
    }
}

/// One paint (the one at document index `i`) as the modifier drawing it in `shape`; `None` for a
/// pattern (see [`pattern_notes`]). Only a solid at index 0 takes the `fill` variable's name. An
/// image is its asset as a drawable, `image_` first since a resource name can't start with a digit.
fn compose_paint(doc: &Document, n: &Node, i: usize, p: &Paint, shape: &str) -> Option<String> {
    let background = match &p.kind {
        PaintKind::Solid { .. } => {
            let c = kotlin_color(p.solid_color()?);
            if i == 0 { bound(doc, n, &["fill"], c) } else { c }
        }
        PaintKind::Gradient(g) => compose_gradient(g, n.width, n.height, p.opacity),
        PaintKind::Image(img) => {
            let drawable = format!("R.drawable.image_{}", image_asset(doc, img).0);
            let alpha = if p.opacity < 1.0 { format!(", alpha = {}f", num(f64::from(p.opacity))) } else { String::new() };
            let tiles = format!("ImageShader(ImageBitmap.imageResource({drawable}), TileMode.Repeated, TileMode.Repeated)");
            return Some(match (img.scale_mode, tile_scale(img), crop_frame(img, n.width, n.height)) {
                (ImageScaleMode::Tile, Some(s), _) => format!(
                    ".background(ShaderBrush({tiles}.apply {{ setLocalMatrix(android.graphics.Matrix().apply {{ setScale({0}f, {0}f) }}) }}), {shape}{alpha})",
                    num6(s)
                ),
                (ImageScaleMode::Tile, ..) => format!(".background(ShaderBrush({tiles}), {shape}{alpha})"),
                // The cropped picture drawn at its own place and size; the shape clips it to the box.
                (ImageScaleMode::Crop, _, Some([x, y, w, h])) => format!(
                    ".clip({shape}).then(painterResource({drawable}).let {{ p -> Modifier.drawBehind {{ translate({}.dp.toPx(), {}.dp.toPx()) {{ with(p) {{ draw(Size({}.dp.toPx(), {}.dp.toPx()){alpha}) }} }} }} }})",
                    num(x),
                    num(y),
                    num(w),
                    num(h)
                ),
                // `paint` draws past the bounds when it crops, so the shape clips it.
                (mode, ..) => format!(
                    ".clip({shape}).paint(painterResource({drawable}), contentScale = ContentScale.{}{alpha})",
                    if mode == ImageScaleMode::Fit { "Fit" } else { "Crop" }
                ),
            });
        }
        PaintKind::Pattern(_) => return None,
    };
    Some(format!(".background({background}, {shape})"))
}

/// One colour or gradient fill (the one at document index `i`) of a text layer as the `Text`
/// argument painting its glyphs: a colour, or a `Brush` in the inherited `TextStyle` (so every copy
/// of a stacked text keeps the same typography). Only a solid at index 0 takes the `fill` variable's
/// name.
fn compose_text_paint(doc: &Document, n: &Node, i: usize, p: &Paint) -> Option<String> {
    match &p.kind {
        PaintKind::Solid { .. } => {
            let c = kotlin_color(p.solid_color()?);
            Some(format!("color = {}", if i == 0 { bound(doc, n, &["fill"], c) } else { c }))
        }
        PaintKind::Gradient(g) => Some(format!("style = LocalTextStyle.current.copy(brush = {})", compose_gradient(g, n.width, n.height, p.opacity))),
        PaintKind::Image(_) | PaintKind::Pattern(_) => None,
    }
}

/// The Modifier chain for a layer (size, shadow, background, border, alpha, padding).
fn modifier(doc: &Document, n: &Node, shape: &str, padding: bool) -> String {
    let mut m = format!("Modifier.size({}, {})", bound_dp(doc, n, &["width"], n.width), bound_dp(doc, n, &["height"], n.height));
    if let Some(s) = drop_shadow(n) {
        m.push_str(&format!(".shadow({}.dp, {shape})", num(s.radius / 2.0)));
    }
    // Each background draws and lets the rest of the chain draw over it: bottom fill first.
    for b in visible_fills(n).filter_map(|(i, p)| compose_paint(doc, n, i, p, shape)) {
        m.push_str(&b);
    }
    if let Some(c) = stroke_color(n) {
        m.push_str(&format!(
            ".border({}, {}, {shape})",
            bound_dp(doc, n, &["strokeWeight"], n.stroke.weight),
            bound(doc, n, &["stroke"], kotlin_color(c))
        ));
    }
    if n.opacity < 1.0 {
        m.push_str(&format!(".alpha({})", bound(doc, n, &["opacity"], format!("{}f", num(f64::from(n.opacity))))));
    }
    if padding && let Some(l) = &n.layout {
        let [t, r, b, lft] = l.padding;
        if [t, r, b, lft].iter().any(|v| *v > 0.0) {
            let side = |at: usize, v: f64| bound_dp(doc, n, &PADDING[at], v);
            m.push_str(&format!(".padding(start = {}, top = {}, end = {}, bottom = {})", side(3, lft), side(0, t), side(1, r), side(2, b)));
        }
    }
    m
}

/// A `Row` or `Column`'s arrangement: its children `gap` apart and packed where the main alignment
/// puts them, or spread over the free space by an auto gap.
fn arrangement(l: &AutoLayout, gap: &str) -> String {
    let packed = match (l.main_align, l.mode) {
        (MainAlign::Min, _) => return format!("Arrangement.spacedBy({gap})"),
        (MainAlign::SpaceBetween, _) => return "Arrangement.SpaceBetween".into(),
        (MainAlign::SpaceAround, _) => return "Arrangement.SpaceAround".into(),
        (MainAlign::SpaceEvenly, _) => return "Arrangement.SpaceEvenly".into(),
        (MainAlign::Center, LayoutMode::Vertical) => "CenterVertically",
        (MainAlign::Center, _) => "CenterHorizontally",
        (MainAlign::Max, LayoutMode::Vertical) => "Bottom",
        (MainAlign::Max, _) => "End",
    };
    format!("Arrangement.spacedBy({gap}, Alignment.{packed})")
}

/// A `Row`'s vertical or a `Column`'s horizontal alignment. Baseline reads as the start.
fn cross_alignment(l: &AutoLayout) -> &'static str {
    match (l.cross_align, l.mode) {
        (CrossAlign::Min | CrossAlign::Baseline, LayoutMode::Vertical) => "Alignment.Start",
        (CrossAlign::Min | CrossAlign::Baseline, _) => "Alignment.Top",
        (CrossAlign::Center, LayoutMode::Vertical) => "Alignment.CenterHorizontally",
        (CrossAlign::Center, _) => "Alignment.CenterVertically",
        (CrossAlign::Max, LayoutMode::Vertical) => "Alignment.End",
        (CrossAlign::Max, _) => "Alignment.Bottom",
    }
}

/// Jetpack Compose for a layer and its subtree at `depth`. A layer a boolean parameter shows sits
/// in an `if`.
pub(crate) fn compose(ctx: &Ctx, id: NodeId, depth: usize, out: &mut String) {
    let Some(n) = ctx.doc.node(id) else { return };
    if id != ctx.root
        && let Some(p) = ctx.param(n, "visible")
    {
        let pad = indent(depth);
        out.push_str(&format!("{pad}if ({}) {{\n", p.ident));
        compose_layer(ctx, n, depth + 1, out);
        out.push_str(&format!("{pad}}}\n"));
        return;
    }
    compose_layer(ctx, n, depth, out);
}

fn compose_layer(ctx: &Ctx, n: &Node, depth: usize, out: &mut String) {
    let doc = ctx.doc;
    let pad = indent(depth);
    if ctx.too_deep(depth) {
        out.push_str(&format!("{pad}// {} …\n", one_line(&n.name)));
        return;
    }
    // Nested instances are calls; an instance swap parameter is a composable.
    let call = match ctx.param(n, "mainComponent").filter(|_| n.id != ctx.root) {
        Some(p) => Some(format!("{pad}{}()\n", p.ident)),
        None => ctx.call(n, CodeLang::Compose, depth).map(|(code, _)| code),
    };
    if let Some(call) = call {
        out.push_str(&call);
        return;
    }
    if paints_a_box(n) {
        out.push_str(&pattern_notes(n, &pad));
    }
    let shape = if radius(n) > 0.0 {
        format!("RoundedCornerShape({})", bound_dp(doc, n, &["cornerRadius"], radius(n)))
    } else {
        "RectangleShape".to_string()
    };
    match &n.kind {
        NodeKind::Text(t) => {
            let text = ctx.param(n, "characters").map_or_else(|| bound(doc, n, &["characters"], literal(&t.characters, true)), |p| p.ident.clone());
            let size = bound(doc, n, &["fontSize"], format!("{}.sp", num(t.style.font_size)));
            let weight = (t.style.weight().clamp(100, 900) / 100) * 100;
            let paints = text_paints(n);
            // `quiet` hides a copy from accessibility, so the text is read once.
            let text_at = |pad: &str, paint: &str, quiet: bool| {
                let semantics = if quiet { format!("{pad}    modifier = Modifier.clearAndSetSemantics {{}},\n") } else { String::new() };
                format!(
                    "{pad}Text(\n{pad}    text = {text},\n{semantics}{pad}    fontSize = {size},\n{pad}    fontWeight = FontWeight.W{weight},\n{pad}    {paint},\n{pad})\n"
                )
            };
            match paints.as_slice() {
                // One colour (or none) is written as it always was.
                [] | [(_, Paint { kind: PaintKind::Solid { .. }, .. })] => {
                    let color = first_fill(n).map_or_else(|| "Color.Unspecified".into(), |c| bound(doc, n, &["fill"], kotlin_color(c)));
                    out.push_str(&text_at(&pad, &format!("color = {color}"), false));
                }
                [(i, p)] => {
                    if let Some(paint) = compose_text_paint(doc, n, *i, p) {
                        out.push_str(&text_at(&pad, &paint, false));
                    }
                }
                // A Box draws its children in order: the same text once per fill, bottom first. Only
                // the bottom copy is read out.
                several => {
                    out.push_str(&format!("{pad}Box {{\n"));
                    let inner = indent(depth + 1);
                    for (at, paint) in several.iter().filter_map(|(i, p)| compose_text_paint(doc, n, *i, p)).enumerate() {
                        out.push_str(&text_at(&inner, &paint, at > 0));
                    }
                    out.push_str(&format!("{pad}}}\n"));
                }
            }
        }
        NodeKind::Ellipse { .. } => {
            // `CircleShape` is a pill where the sides differ.
            let shape = if is_circle(n) { "CircleShape" } else { "GenericShape { size, _ -> addOval(Rect(Offset.Zero, size)) }" };
            out.push_str(&format!("{pad}Box(modifier = {})\n", modifier(doc, n, shape, false)));
        }
        NodeKind::Rectangle => out.push_str(&format!("{pad}Box(modifier = {})\n", modifier(doc, n, &shape, false))),
        k if k.is_frame_like() || matches!(k, NodeKind::Group) => {
            let children = ctx.kids(n);
            let open = match &n.layout {
                Some(l) => {
                    let (tag, main, cross) = match l.mode {
                        LayoutMode::Vertical => ("Column", "verticalArrangement", "horizontalAlignment"),
                        _ => ("Row", "horizontalArrangement", "verticalAlignment"),
                    };
                    // Compose aligns baselines child by child, so the code leaves it out and says so.
                    if l.cross_align == CrossAlign::Baseline && l.mode != LayoutMode::Vertical {
                        out.push_str(&format!("{pad}// baseline alignment left out: add Modifier.alignByBaseline() to each child for it\n"));
                    }
                    format!(
                        "{tag}(\n{pad}    modifier = {},\n{pad}    {main} = {},\n{pad}    {cross} = {},\n{pad}) {{",
                        modifier(doc, n, &shape, true),
                        arrangement(l, &bound_dp(doc, n, &["gap"], l.gap)),
                        cross_alignment(l)
                    )
                }
                None => format!("Box(modifier = {}) {{", modifier(doc, n, &shape, false)),
            };
            out.push_str(&format!("{pad}{open}\n"));
            // A slot shows the instance's content, or else the main's.
            let slot = ctx.param(n, "slot");
            let base = match slot {
                Some(p) => {
                    out.push_str(&format!("{pad}    if ({0} != null) {{\n{pad}        {0}()\n{pad}    }} else {{\n", p.ident));
                    depth + 1
                }
                None => depth,
            };
            for c in &children {
                if n.layout.is_none()
                    && let Some(cn) = doc.node(*c)
                {
                    let [_, _, _, _, x, y] = cn.transform.as_coeffs();
                    out.push_str(&format!("{}Box(modifier = Modifier.offset({}.dp, {}.dp)) {{\n", indent(base + 1), num(x), num(y)));
                    compose(ctx, *c, base + 2, out);
                    out.push_str(&format!("{}}}\n", indent(base + 1)));
                } else {
                    compose(ctx, *c, base + 1, out);
                }
            }
            if slot.is_some() {
                out.push_str(&format!("{pad}    }}\n"));
            }
            out.push_str(&format!("{pad}}}\n"));
        }
        _ => out.push_str(&format!(
            "{pad}// {}: export as an image asset\n{pad}Image(painter = painterResource(R.drawable.asset), contentDescription = {}, modifier = Modifier.size({}.dp, {}.dp))\n",
            n.kind.label(),
            literal(&n.name, true),
            num(n.width),
            num(n.height)
        )),
    }
}
