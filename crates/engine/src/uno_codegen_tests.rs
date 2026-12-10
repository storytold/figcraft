//! Uno C# Markup code: `inspect.code {language: "uno"}` writes a fluent C# expression tree of
//! WinUI elements for a layer and its subtree.

use crate::Session;
use crate::codegen::{CodeLang, asset_name, cs_ident, cs_literal, cs_unique};
use crate::components::tests::{ex, idv};
use figcraft_doc::*;
use serde_json::json;
use std::collections::BTreeSet;

fn uno(s: &mut Session, id: NodeId) -> String {
    ex(s, "inspect.code", json!({"id": id, "language": "uno"}))["code"].as_str().unwrap_or_default().to_string()
}

#[test]
fn uno_is_a_code_language() {
    assert!(CodeLang::ALL.contains(&CodeLang::Uno));
    assert_eq!(CodeLang::Uno.id(), "uno");
    assert_eq!(CodeLang::Uno.label(), "Uno C# Markup");
    for alias in ["uno", "UNO", "csharp-markup", "cs-markup", "Uno C# Markup"] {
        assert_eq!(CodeLang::from_id(alias), Some(CodeLang::Uno), "{alias}");
    }
    assert!(!CodeLang::Uno.is_web() && !CodeLang::Uno.escapes_dollar());
    assert_eq!(crate::code_connect::language("uno"), Some(CodeLang::Uno), "connectable to code");
}

#[test]
fn inspect_code_answers_in_uno() {
    let mut s = Session::new();
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 50, "name": "Box"})));
    let r = ex(&mut s, "inspect.code", json!({"id": f, "language": "uno"}));
    assert_eq!(r["language"], "uno");
    assert!(!uno(&mut s, f).is_empty());
}

fn frame(s: &mut Session, name: &str, w: f64, h: f64) -> NodeId {
    idv(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": w, "height": h, "name": name})))
}

fn set(s: &mut Session, id: NodeId, props: serde_json::Value) {
    ex(s, "node.set", json!({"id": id, "props": props}));
}

/// The statements of the generated constructor, as written (eight spaces of indent): what sits
/// between `public XView()` `{` and its closing brace.
fn tree(code: &str) -> String {
    let start = code.find("    {\n").map_or(0, |i| i + "    {\n".len());
    let end = code.rfind("    }\n}").unwrap_or(code.len());
    code.get(start..end).unwrap_or_default().to_string()
}

/// [`tree`] with the indent taken off.
fn body(code: &str) -> String {
    tree(code).lines().map(|l| format!("{}\n", l.get(8..).unwrap_or(l))).collect::<String>().trim_end().to_string()
}

/// Whether `block` (lines, indent and a closing `;` ignored) appears in `code` as consecutive lines.
fn has_block(code: &str, block: &str) -> bool {
    let norm = |t: &str| t.lines().map(|l| l.trim().trim_end_matches(';').to_string()).collect::<Vec<_>>();
    let (c, b) = (norm(code), norm(block));
    !b.is_empty() && c.windows(b.len()).any(|w| w == b.as_slice())
}

/// Whether one line of `code` is exactly `call` (a closing `;` ignored).
fn has_call(code: &str, call: &str) -> bool {
    has_block(code, call)
}

#[test]
fn an_empty_frame_is_a_view_class_with_a_sized_border() {
    let mut s = Session::new();
    let f = frame(&mut s, "Empty", 100.0, 50.0);
    let expected = "using Windows.UI;

// Empty
namespace MyApp;

internal sealed partial class EmptyView : UserControl
{
    public EmptyView()
    {
        // Empty
        var empty = new Border()
            .Width(100)
            .Height(50)
            .Background(Color.FromArgb(0xFF, 0xFF, 0xFF, 0xFF));
        Content = empty;
    }
}
";
    assert_eq!(uno(&mut s, f), expected);
    // Deterministic: the same document gives the same code.
    assert_eq!(uno(&mut s, f), uno(&mut s, f));
}

#[test]
fn a_frame_with_a_stroke_and_children_keeps_the_children_out_of_the_border() {
    let mut s = Session::new();
    let f = frame(&mut s, "Login Screen", 200.0, 100.0);
    set(&mut s, f, json!({"fill": "#112233", "stroke": "#FF0000", "strokeWeight": 3, "opacity": 0.5, "cornerRadius": 8}));
    ex(&mut s, "shape.rectangle", json!({"x": 5, "y": 5, "width": 20, "height": 20, "parent": f, "props": {"name": "Box"}}));
    let expected = "// warning: 1 frame has no auto layout: its children are positioned absolutely and do not adapt to size.
// Login Screen
var loginScreen = new Grid()
    .Width(200)
    .Height(100)
    .Opacity(0.5);
var loginScreenBorder = new Border()
    .Background(Color.FromArgb(0xFF, 0x11, 0x22, 0x33))
    .BorderBrush(Color.FromArgb(0xFF, 0xFF, 0x00, 0x00))
    .BorderThickness(3)
    .CornerRadius(8);
loginScreen.Children.Add(loginScreenBorder);
var loginScreenCanvas = new Canvas();
// Box
var box = new Border()
    .Canvas(left: 5, top: 5)
    .Width(20)
    .Height(20)
    .Background(Color.FromArgb(0xFF, 0xD9, 0xD9, 0xD9));
loginScreenCanvas.Children.Add(box);
loginScreen.Children.Add(loginScreenCanvas);
Content = loginScreen;";
    let code = uno(&mut s, f);
    assert!(code.contains("internal sealed partial class LoginScreenView : UserControl"), "{code}");
    assert_eq!(body(&code), expected, "{code}");
}

#[test]
fn a_box_maps_its_stroke_sides_corners_opacity_rotation_and_what_it_cannot() {
    let mut s = Session::new();
    let f = frame(&mut s, "Frame", 120.0, 80.0);
    let r = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 60, "height": 30, "parent": f, "props": {"name": "Box"}})));
    set(&mut s, r, json!({"fill": "#336699", "topLeftRadius": 4, "topRightRadius": 8, "bottomRightRadius": 12, "bottomLeftRadius": 16}));
    let code = uno(&mut s, f);
    assert!(code.contains(".CornerRadius(new CornerRadius(4, 8, 12, 16))"), "{code}");
    // Per-side stroke weights are top, right, bottom, left; a Thickness takes left first.
    set(&mut s, r, json!({"stroke": "#000000", "strokeWeight": 1}));
    set(&mut s, r, json!({"strokeTopWeight": 1, "strokeRightWeight": 2, "strokeBottomWeight": 3, "strokeLeftWeight": 4}));
    let code = uno(&mut s, f);
    assert!(code.contains(".BorderThickness(new Thickness(4, 1, 2, 3))"), "{code}");
    set(&mut s, r, json!({"opacity": 0.25, "rotation": 90, "strokeAlign": "outside"}));
    let code = uno(&mut s, f);
    assert!(code.contains(".Opacity(0.25)"), "{code}");
    assert!(code.contains(".RenderTransform(new RotateTransform().Angle(-90))"), "{code}");
    assert!(code.contains("// not mapped: stroke outside or centred"), "{code}");
}

#[test]
fn a_shadow_is_left_as_a_not_mapped_comment() {
    let mut s = Session::new();
    let f = frame(&mut s, "Fx", 100.0, 100.0);
    set(&mut s, f, json!({"effects": [{"type": "dropShadow", "color": "#00000040", "offset": [0, 4], "radius": 8}]}));
    let code = uno(&mut s, f);
    assert!(code.contains("// not mapped: drop shadow (needs Uno.Toolkit ShadowContainer)"), "{code}");
}

#[test]
fn an_ellipse_is_an_ellipse_with_a_centred_stroke() {
    let mut s = Session::new();
    let f = frame(&mut s, "Dots", 100.0, 100.0);
    ex(
        &mut s,
        "shape.ellipse",
        json!({"x": 10, "y": 20, "width": 40, "height": 40, "parent": f, "props": {"name": "Dot", "fill": "#FF0000", "stroke": "#000000", "strokeWeight": 2, "strokeAlign": "center"}}),
    );
    let code = uno(&mut s, f);
    let expected = "var dot = new Ellipse()
    .Canvas(left: 10, top: 20)
    .Width(40)
    .Height(40)
    .Fill(Color.FromArgb(0xFF, 0xFF, 0x00, 0x00))
    .Stroke(Color.FromArgb(0xFF, 0x00, 0x00, 0x00))
    .StrokeThickness(2);";
    assert!(has_block(&code, expected), "{code}");
}

#[test]
fn text_maps_its_style_and_box() {
    let mut s = Session::new();
    let f = frame(&mut s, "Texts", 300.0, 200.0);
    let t = idv(&ex(&mut s, "text.create", json!({"text": "Say \"hi\"\n\\", "x": 10, "y": 12, "parent": f, "props": {"name": "T"}})));
    set(
        &mut s,
        t,
        json!({"fontFamily": "Zzyzx Test Family", "fontSize": 16, "fontWeight": 600, "fontStyle": "Semi Bold Italic", "letterSpacing": 2, "lineHeight": "150%", "textDecoration": "underline", "textAlign": "center", "width": 150, "textAutoResize": "height", "fill": "#112233"}),
    );
    let code = uno(&mut s, f);
    assert!(code.contains("using Microsoft.UI.Text;"), "{code}");
    for line in [
        ".Canvas(left: 10, top: 12)",
        ".Text(\"Say \\\"hi\\\"\\n\\\\\")",
        ".FontFamily(\"Zzyzx Test Family\")",
        ".FontSize(16)",
        ".FontWeight(FontWeights.SemiBold)",
        ".FontStyle(FontStyle.Italic)",
        ".Foreground(Color.FromArgb(0xFF, 0x11, 0x22, 0x33))",
        ".LineHeight(24)",
        ".CharacterSpacing(125)",
        ".TextDecorations(Windows.UI.Text.TextDecorations.Underline)",
        ".TextAlignment(TextAlignment.Center)",
        ".Width(150)",
        ".TextWrapping(TextWrapping.Wrap)",
    ] {
        assert!(has_call(&code, line) || code.contains(&format!("{line})")), "{line} in {code}");
    }
    // Auto height has a width but no height of its own.
    assert!(!code.contains(".Height(") || code.matches(".Height(").count() == 1, "{code}");
    // A fixed box aligned to the middle sits in a grid of its height.
    set(&mut s, t, json!({"textAutoResize": "none", "height": 60, "textAlignVertical": "middle"}));
    let code = uno(&mut s, f);
    assert!(code.contains("new Grid()") && code.contains(".VerticalAlignment(VerticalAlignment.Center)"), "{code}");
    // Truncation ends in an ellipsis.
    set(&mut s, t, json!({"textAutoResize": "truncate", "textAlignVertical": "top"}));
    assert!(uno(&mut s, f).contains(".TextTrimming(TextTrimming.CharacterEllipsis)"));
}

#[test]
fn text_case_is_applied_when_the_code_runs() {
    let mut s = Session::new();
    let f = frame(&mut s, "Cases", 300.0, 100.0);
    let t = idv(&ex(&mut s, "text.create", json!({"text": "Hello", "x": 0, "y": 0, "parent": f, "props": {"name": "T"}})));
    for (case, expr) in [("upper", ".Text(\"Hello\".ToUpperInvariant())"), ("lower", ".Text(\"Hello\".ToLowerInvariant())")] {
        set(&mut s, t, json!({"textCase": case}));
        let code = uno(&mut s, f);
        assert!(code.contains(expr), "{code}");
    }
    set(&mut s, t, json!({"textCase": "title"}));
    assert!(uno(&mut s, f).contains("TextInfo.ToTitleCase(\"Hello\")"));
    set(&mut s, t, json!({"textCase": "smallCaps"}));
    assert!(uno(&mut s, f).contains("// not mapped: small caps"));
}

#[test]
fn mixed_styles_become_runs() {
    let mut s = Session::new();
    let f = frame(&mut s, "Runs", 300.0, 100.0);
    let t = idv(&ex(
        &mut s,
        "text.create",
        json!({"text": "Plain bold end", "x": 0, "y": 0, "parent": f, "props": {"name": "T", "fontFamily": "Inter", "fontSize": 18}}),
    ));
    set(&mut s, t, json!({"fontWeight": 700, "start": 6, "end": 10}));
    let code = uno(&mut s, f);
    let expected = ".Inlines(
    new Run()
        .Text(\"Plain \"),
    new Run()
        .Text(\"bold\")
        .FontWeight(FontWeights.Bold),
    new Run()
        .Text(\" end\"))";
    assert!(has_block(&code, expected), "{code}");
    assert!(!code.contains(".Text(\"Plain bold end\")"), "{code}");
}

#[test]
fn an_image_fill_is_an_image_brush_on_a_png_asset() {
    use base64::Engine as _;
    let mut s = Session::new();
    let image = image::RgbaImage::from_fn(8, 4, |x, y| image::Rgba([x as u8, y as u8, 120, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(bytes.into_inner());
    let img = idv(&ex(&mut s, "file.import", json!({"data": data, "name": "Foto Größe.png", "x": 0, "y": 0})));
    set(&mut s, img, json!({"name": "Foto Größe"}));
    let code = uno(&mut s, img);
    assert!(
        code.contains(".Background(new ImageBrush().ImageSource(\"ms-appx:///Assets/foto_grosse.png\").Stretch(Stretch.UniformToFill))"),
        "{code}"
    );
}

#[test]
fn hidden_layers_and_deep_trees_are_left_out_or_summarised() {
    let mut s = Session::new();
    let f = frame(&mut s, "Tree", 100.0, 100.0);
    let hidden = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10, "parent": f, "props": {"name": "Hidden"}})));
    set(&mut s, hidden, json!({"visible": false}));
    assert!(!uno(&mut s, f).contains("Hidden"));
    let mut parent = f;
    for i in 0..20 {
        parent = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 50, "height": 50, "parent": parent, "name": format!("Level {i}")})));
    }
    let code = uno(&mut s, f);
    assert!(code.contains("// Level ") && code.contains(" …\n"), "{code}");
    assert!(code.lines().all(|l| l.len() < 400), "{code}");
}

#[test]
fn literals_are_escaped_never_interpolated() {
    assert_eq!(cs_literal("a\"b\\c"), "\"a\\\"b\\\\c\"");
    assert_eq!(cs_literal("line\r\n\ttab"), "\"line\\r\\n\\ttab\"");
    assert_eq!(cs_literal("{x} $y\u{0}\u{2028}\u{85}"), "\"{x} $y\\u0000\\u2028\\u0085\"");
    assert_eq!(cs_literal("é日本"), "\"é日本\"");
    // Cut, not crashed, at 10,000 characters.
    assert_eq!(cs_literal(&"x".repeat(20_000)).chars().count(), 10_002);
}

#[test]
fn identifiers_are_c_sharp_names() {
    assert_eq!(cs_ident("Login Screen", true, "Frame"), "LoginScreen");
    assert_eq!(cs_ident("main card", false, "Frame"), "mainCard");
    assert_eq!(cs_ident("mainCard / title-1", true, "Frame"), "MainCardTitle1");
    assert_eq!(cs_ident("кнопка", true, "Frame"), "Knopka");
    assert_eq!(cs_ident("3 cards", true, "Frame"), "_3Cards");
    assert_eq!(cs_ident("class", false, "Frame"), "class_");
    assert_eq!(cs_ident("???", true, "frame"), "Frame");
    assert_eq!(cs_ident("", false, "Text"), "text");
    assert!(cs_ident(&"word ".repeat(40), true, "Frame").chars().count() <= 40);
    let mut used = BTreeSet::new();
    assert_eq!(cs_unique("Card", &mut used), "Card");
    assert_eq!(cs_unique("Card", &mut used), "Card2");
    assert_eq!(cs_unique("Card", &mut used), "Card3");
    assert_eq!(cs_unique("card", &mut used), "card");
}

#[test]
fn asset_names_are_lowercase_ascii_starting_with_a_letter_and_unique() {
    let mut used = BTreeSet::new();
    assert_eq!(asset_name("Hero Image", "Rectangle", &mut used), "hero_image");
    assert_eq!(asset_name("hero image", "Rectangle", &mut used), "hero_image_2");
    assert_eq!(asset_name("HERO-IMAGE", "Rectangle", &mut used), "hero_image_3");
    assert_eq!(asset_name("Größe über Äpfel", "Vector", &mut used), "grosse_uber_apfel");
    assert_eq!(asset_name("로그인 화면", "Vector", &mut used), "rogeuin_hwamyeon");
    assert_eq!(asset_name("2x icon", "Vector", &mut used), "img_2x_icon");
    assert_eq!(asset_name("***", "Star", &mut used), "star");
    assert_eq!(asset_name("", "", &mut used), "image");
    // Windows opens a device for `con.png` and `com1.png`.
    assert_eq!(asset_name("CON", "Vector", &mut used), "img_con");
    assert_eq!(asset_name("com1", "Vector", &mut used), "img_com1");
    let long = asset_name(&"segment ".repeat(20), "Vector", &mut used);
    assert!(long.len() <= 40 && !long.ends_with('_') && long.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'), "{long}");
}

fn rect(s: &mut Session, parent: NodeId, w: f64, h: f64, name: &str) -> NodeId {
    idv(&ex(s, "shape.rectangle", json!({"parent": parent, "x": 0, "y": 0, "width": w, "height": h, "props": {"name": name, "fill": "#FF0000"}})))
}

/// A frame with auto layout and one rectangle child.
fn row(s: &mut Session, props: serde_json::Value) -> NodeId {
    let f = frame(s, "Row", 200.0, 100.0);
    let mut all = json!({"layout": "horizontal", "padding": 0, "gap": 0, "fills": [], "sizingH": "fixed", "sizingV": "fixed"});
    if let (Some(all), serde_json::Value::Object(extra)) = (all.as_object_mut(), props) {
        all.extend(extra);
    }
    set(s, f, all);
    rect(s, f, 20.0, 20.0, "A");
    f
}

#[test]
fn a_row_is_an_auto_layout_with_its_box_gap_padding_and_alignment() {
    let mut s = Session::new();
    let f = row(
        &mut s,
        json!({"fills": ["#112233"], "gap": 12, "padding": [7, 15, 7, 15], "mainAlign": "center", "crossAlign": "center", "cornerRadius": 8}),
    );
    rect(&mut s, f, 20.0, 20.0, "B");
    let code = uno(&mut s, f);
    assert!(code.starts_with("using Windows.UI;\nusing Uno.Toolkit.UI;\n") || code.contains("using Uno.Toolkit.UI;"), "{code}");
    let expected = "// Row
var row = new AutoLayout()
    .Width(200)
    .Height(100)
    .Background(Color.FromArgb(0xFF, 0x11, 0x22, 0x33))
    .CornerRadius(8)
    .Orientation(Orientation.Horizontal)
    .Spacing(12)
    .Padding(15, 7, 15, 7)
    .PrimaryAxisAlignment(AutoLayoutAlignment.Center)
    .CounterAxisAlignment(AutoLayoutAlignment.Center);
// A
var a = new Border()
    .Width(20)
    .Height(20)
    .Background(Color.FromArgb(0xFF, 0xFF, 0x00, 0x00));
row.Children.Add(a);
// B
var b = new Border()
    .Width(20)
    .Height(20)
    .Background(Color.FromArgb(0xFF, 0xFF, 0x00, 0x00));
row.Children.Add(b);
Content = row;";
    assert_eq!(body(&code), expected, "{code}");
    // A frame with auto layout is not a frame without one: no warning.
    assert!(!code.contains("// warning"), "{code}");
}

#[test]
fn a_column_has_a_vertical_orientation_and_a_uniform_padding_is_one_number() {
    let mut s = Session::new();
    let f = row(&mut s, json!({"layout": "vertical", "padding": 8, "gap": 0}));
    let code = uno(&mut s, f);
    assert!(has_call(&code, ".Orientation(Orientation.Vertical)"), "{code}");
    assert!(has_call(&code, ".Padding(8)"), "{code}");
    assert!(!code.contains(".Spacing("), "no gap, no spacing: {code}");
    set(&mut s, f, json!({"padding": 0}));
    assert!(!uno(&mut s, f).contains(".Padding("));
}

#[test]
fn main_and_cross_alignment_map_with_notes_for_what_the_toolkit_lacks() {
    let mut s = Session::new();
    let f = row(&mut s, json!({"gap": 5}));
    for (main, line) in [("max", ".PrimaryAxisAlignment(AutoLayoutAlignment.End)"), ("spaceBetween", ".Justify(AutoLayoutJustify.SpaceBetween)")] {
        set(&mut s, f, json!({"mainAlign": main}));
        let code = uno(&mut s, f);
        assert!(code.contains(line), "{main}: {code}");
        assert!(!code.contains("// not mapped"), "{main}: {code}");
    }
    // The distributions make the gaps: the gap value is not written.
    assert!(!uno(&mut s, f).contains(".Spacing("));
    for main in ["spaceAround", "spaceEvenly"] {
        set(&mut s, f, json!({"mainAlign": main}));
        let code = uno(&mut s, f);
        assert!(
            code.contains(".Justify(AutoLayoutJustify.SpaceBetween)")
                && code.contains("// not mapped: space around/evenly exported as space between"),
            "{code}"
        );
    }
    set(&mut s, f, json!({"mainAlign": "min", "crossAlign": "max"}));
    assert!(uno(&mut s, f).contains(".CounterAxisAlignment(AutoLayoutAlignment.End)"));
    set(&mut s, f, json!({"crossAlign": "baseline"}));
    let code = uno(&mut s, f);
    assert!(!code.contains("CounterAxisAlignment") && code.contains("// not mapped: baseline alignment"), "{code}");
}

#[test]
fn the_stroke_weight_comes_off_the_padding_unless_strokes_are_included() {
    let mut s = Session::new();
    let f = row(&mut s, json!({"padding": 10, "stroke": "#0000FF", "strokeWeight": 4, "strokeAlign": "inside", "strokesIncluded": false}));
    let code = uno(&mut s, f);
    assert!(code.contains(".BorderThickness(4)") && has_call(&code, ".Padding(6)"), "{code}");
    assert!(!code.contains("new Grid()"), "{code}");
    set(&mut s, f, json!({"strokesIncluded": true}));
    assert!(has_call(&uno(&mut s, f), ".Padding(10)"));
    // A stroke thicker than the padding on a side: the border sits behind the layout.
    set(&mut s, f, json!({"strokesIncluded": false, "padding": 2}));
    let code = uno(&mut s, f);
    assert!(code.contains("new Grid()") && code.contains("new Border()") && has_call(&code, ".Padding(2)"), "{code}");
    let (grid, layout) = (code.find("new Grid()"), code.find("new AutoLayout()"));
    assert!(grid < layout, "{code}");
    assert!(!code[layout.unwrap_or(0)..].contains(".BorderThickness("), "{code}");
}

#[test]
fn frames_without_auto_layout_get_one_warning_per_view_with_their_count() {
    let mut s = Session::new();
    let outer = frame(&mut s, "Free", 200.0, 200.0);
    for name in ["One", "Two"] {
        let inner = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 50, "height": 50, "parent": outer, "name": name})));
        rect(&mut s, inner, 10.0, 10.0, "R");
    }
    let code = uno(&mut s, outer);
    assert_eq!(code.matches("// warning:").count(), 1, "{code}");
    assert!(code.contains("// warning: 3 frames have no auto layout: children are positioned absolutely and do not adapt to size."), "{code}");
    // An empty frame has no children to place: nothing to warn about.
    let empty = frame(&mut s, "Empty2", 10.0, 10.0);
    assert!(!uno(&mut s, empty).contains("// warning"));
}

#[test]
fn nested_auto_layouts_carry_no_canvas_offsets() {
    let mut s = Session::new();
    let outer = row(&mut s, json!({"layout": "vertical"}));
    let inner = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 50, "height": 50, "parent": outer, "name": "Inner"})));
    set(&mut s, inner, json!({"layout": "horizontal", "padding": 3, "gap": 2}));
    rect(&mut s, inner, 5.0, 5.0, "C");
    let code = uno(&mut s, outer);
    assert_eq!(code.matches("new AutoLayout()").count(), 2, "{code}");
    assert!(!code.contains(".Canvas("), "{code}");
}

#[test]
fn children_are_added_never_chained() {
    // Fluent `.Children(…)` / `.Child(…)` doubles the load time with every level of nesting, so
    // containers are locals and their children are added one by one.
    let mut s = Session::new();
    let outer = frame(&mut s, "Outer", 300.0, 300.0);
    set(&mut s, outer, json!({"stroke": "#000000", "strokeWeight": 2}));
    let inner = idv(&ex(&mut s, "frame.create", json!({"x": 5, "y": 5, "width": 100, "height": 100, "parent": outer, "name": "Inner"})));
    set(&mut s, inner, json!({"layout": "vertical", "padding": 4, "gap": 3, "stroke": "#FF0000", "strokeWeight": 9, "strokesIncluded": false}));
    rect(&mut s, inner, 10.0, 10.0, "R");
    let t = idv(&ex(&mut s, "text.create", json!({"text": "Hi", "x": 0, "y": 0, "parent": outer, "props": {"name": "T"}})));
    set(&mut s, t, json!({"textAutoResize": "none", "width": 50, "height": 40, "textAlignVertical": "middle"}));
    let mut parent = outer;
    for i in 0..6 {
        parent = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 50, "height": 50, "parent": parent, "name": format!("Level {i}")})));
    }
    let code = uno(&mut s, outer);
    assert!(!code.contains(".Children(") && !code.contains(".Child("), "{code}");
    assert!(code.contains(".Children.Add(") && code.contains(".Child = "), "{code}");
    // A single child of a border is assigned.
    let lone = frame(&mut s, "Lone", 20.0, 20.0);
    rect(&mut s, lone, 5.0, 5.0, "X");
    let code = uno(&mut s, lone);
    assert!(!code.contains(".Child(") && !code.contains(".Children("), "{code}");
    // Names of locals are unique C# identifiers, the parent's before its children's.
    let twins = frame(&mut s, "Card", 50.0, 50.0);
    rect(&mut s, twins, 5.0, 5.0, "Card");
    rect(&mut s, twins, 5.0, 5.0, "class");
    let code = uno(&mut s, twins);
    for decl in ["var card = ", "var card2 = ", "var class_ = "] {
        assert_eq!(code.matches(decl).count(), 1, "{decl} in {code}");
    }
}

/// The calls of the local `var`, in order, without indent or the closing `;`.
fn chain(code: &str, var: &str) -> Vec<String> {
    let head = format!("var {var} = ");
    let mut out = Vec::new();
    let mut lines = code.lines().skip_while(|l| !l.trim_start().starts_with(&head));
    let Some(first) = lines.next() else { return out };
    let mut done = first.trim_end().ends_with(';');
    for l in lines {
        // A `// not mapped` comment may follow the call that ends the statement.
        if done && !l.trim_start().starts_with("//") {
            break;
        }
        done = done || l.trim_end().ends_with(';');
        out.push(l.trim().trim_end_matches(';').to_string());
    }
    out
}

fn first_child(s: &Session, f: NodeId) -> NodeId {
    s.doc().ok().and_then(|d| d.node(f)).and_then(|n| n.children.first().copied()).unwrap_or(f)
}

#[test]
fn fill_stretches_on_the_axis_it_fills_and_fixed_keeps_its_size() {
    let mut s = Session::new();
    let f = row(&mut s, json!({}));
    let a = first_child(&s, f);
    let has = |c: &[String], p: &str| c.iter().any(|l| l.starts_with(p));
    // Horizontal parent: width is the primary axis, height the counter axis.
    set(&mut s, a, json!({"sizingH": "fill"}));
    let code = uno(&mut s, f);
    let kid = chain(&code, "a");
    assert_eq!(kid[0], ".AutoLayout(primaryAlignment: AutoLayoutPrimaryAlignment.Stretch)", "{code}");
    assert!(!has(&kid, ".Width(") && has(&kid, ".Height("), "{code}");
    set(&mut s, a, json!({"sizingV": "fill"}));
    let kid = chain(&uno(&mut s, f), "a");
    assert_eq!(kid[0], ".AutoLayout(primaryAlignment: AutoLayoutPrimaryAlignment.Stretch, counterAlignment: AutoLayoutAlignment.Stretch)");
    assert!(!has(&kid, ".Width(") && !has(&kid, ".Height("));
    // In a column the axes swap.
    set(&mut s, f, json!({"layout": "vertical"}));
    set(&mut s, a, json!({"sizingH": "fixed"}));
    let kid = chain(&uno(&mut s, f), "a");
    assert_eq!(kid[0], ".AutoLayout(primaryAlignment: AutoLayoutPrimaryAlignment.Stretch)");
    assert!(has(&kid, ".Width("));
    set(&mut s, a, json!({"sizingH": "fill", "sizingV": "fixed"}));
    assert_eq!(chain(&uno(&mut s, f), "a")[0], ".AutoLayout(counterAlignment: AutoLayoutAlignment.Stretch)");
}

#[test]
fn a_hugging_frame_has_no_size_of_its_own_the_root_included() {
    let mut s = Session::new();
    let outer = row(&mut s, json!({"layout": "vertical", "sizingH": "hug", "sizingV": "hug"}));
    let inner = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 50, "height": 50, "parent": outer, "name": "Inner"})));
    set(&mut s, inner, json!({"layout": "horizontal", "padding": 3, "gap": 2, "sizingH": "hug", "sizingV": "hug"}));
    rect(&mut s, inner, 5.0, 5.0, "C");
    let code = uno(&mut s, outer);
    let has = |c: &[String], p: &str| c.iter().any(|l| l.starts_with(p));
    let root = chain(&code, "row");
    // The root hugs too: its size follows its content, as FigCraft lays it out.
    assert!(!has(&root, ".Width(") && !has(&root, ".Height("), "{code}");
    let nested = chain(&code, "inner");
    assert!(!has(&nested, ".Width(") && !has(&nested, ".Height("), "{code}");
}

#[test]
fn min_and_max_sizes_go_on_the_child() {
    let mut s = Session::new();
    let f = row(&mut s, json!({}));
    let a = first_child(&s, f);
    set(&mut s, a, json!({"sizingH": "fill", "minWidth": 40, "maxWidth": 120, "minHeight": 10, "maxHeight": 30}));
    let code = uno(&mut s, f);
    for line in [".MinWidth(40)", ".MaxWidth(120)", ".MinHeight(10)", ".MaxHeight(30)"] {
        assert!(chain(&code, "a").contains(&line.to_string()), "{line} in {code}");
    }
}

#[test]
fn text_in_a_flow_hugs_fills_or_is_fixed() {
    let mut s = Session::new();
    let f = row(&mut s, json!({}));
    let t = idv(&ex(&mut s, "text.create", json!({"text": "Hello", "x": 0, "y": 0, "parent": f, "props": {"name": "T"}})));
    let calls = |s: &mut Session| chain(&uno(s, f), "t");
    let has = |c: &[String], p: &str| c.iter().any(|l| l.starts_with(p));
    set(&mut s, t, json!({"textAutoResize": "widthAndHeight", "sizingH": "hug", "sizingV": "hug"}));
    let c = calls(&mut s);
    assert!(c.contains(&".TextWrapping(TextWrapping.NoWrap)".to_string()), "{c:?}");
    assert!(!has(&c, ".Width(") && !has(&c, ".Height("), "{c:?}");
    set(&mut s, t, json!({"textAutoResize": "height", "sizingH": "fill"}));
    let c = calls(&mut s);
    assert_eq!(c.first().map(String::as_str), Some(".AutoLayout(primaryAlignment: AutoLayoutPrimaryAlignment.Stretch)"), "{c:?}");
    assert!(c.contains(&".TextWrapping(TextWrapping.Wrap)".to_string()) && !has(&c, ".Width("), "{c:?}");
    set(&mut s, t, json!({"textAutoResize": "height", "sizingH": "fixed", "width": 90}));
    let c = calls(&mut s);
    assert!(c.contains(&".Width(90)".to_string()) && c.contains(&".TextWrapping(TextWrapping.Wrap)".to_string()), "{c:?}");
}

#[test]
fn an_absolute_child_ignores_the_layout_and_keeps_its_offsets() {
    let mut s = Session::new();
    let f = row(&mut s, json!({"padding": 10}));
    let b = rect(&mut s, f, 12.0, 12.0, "Badge");
    set(&mut s, b, json!({"absolute": true, "x": 30, "y": 40}));
    let code = uno(&mut s, f);
    let expected = [
        ".AutoLayout(isIndependentLayout: true)",
        ".HorizontalAlignment(HorizontalAlignment.Left)",
        ".VerticalAlignment(VerticalAlignment.Top)",
        ".Margin(30, 40, 0, 0)",
        ".Width(12)",
        ".Height(12)",
    ];
    assert_eq!(chain(&code, "badge")[..6], expected, "{code}");
    // A top-left child needs no note; another constraint does, and the offsets stay.
    assert!(!code.contains("// not mapped: constraints"), "{code}");
    set(&mut s, b, json!({"constraints": {"horizontal": "right"}}));
    let code = uno(&mut s, f);
    assert!(chain(&code, "badge").iter().any(|l| l == "// not mapped: constraints (the child stays at its top-left offset)"), "{code}");
    assert!(chain(&code, "badge").contains(&".Margin(30, 40, 0, 0)".to_string()), "{code}");
}

#[test]
fn a_hugging_parent_with_an_absolute_child_is_written_at_its_size() {
    let mut s = Session::new();
    let outer = row(&mut s, json!({"layout": "vertical"}));
    let hug = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 60, "height": 40, "parent": outer, "name": "Hug"})));
    set(&mut s, hug, json!({"layout": "horizontal", "padding": 0, "gap": 0, "sizingH": "hug", "sizingV": "hug"}));
    rect(&mut s, hug, 60.0, 40.0, "Body");
    let code = uno(&mut s, outer);
    assert!(!code.contains("hug size fixed"), "{code}");
    let badge = rect(&mut s, hug, 8.0, 8.0, "Badge");
    set(&mut s, badge, json!({"absolute": true, "x": 50, "y": -4}));
    let code = uno(&mut s, outer);
    let c = chain(&code, "hug");
    assert!(c.contains(&"// not mapped: hug size fixed: an absolute child would enlarge it".to_string()), "{code}");
    assert!(c.contains(&".Width(60)".to_string()) && c.contains(&".Height(40)".to_string()), "{code}");
}

#[test]
fn first_on_top_paints_in_descending_order_without_reordering() {
    let mut s = Session::new();
    let f = row(&mut s, json!({"gap": -10}));
    rect(&mut s, f, 20.0, 20.0, "B");
    rect(&mut s, f, 20.0, 20.0, "C");
    let plain = uno(&mut s, f);
    assert!(!plain.contains("zIndex") && !plain.contains("IsReverseZIndex"), "{plain}");
    set(&mut s, f, json!({"reverseZ": true}));
    let code = uno(&mut s, f);
    for (var, z) in [("a", 3), ("b", 2), ("c", 1)] {
        assert!(chain(&code, var).contains(&format!(".Canvas(zIndex: {z})")), "{var} in {code}");
    }
    // The order of the children is unchanged.
    assert!(code.find("var a = ") < code.find("var b = ") && code.find("var b = ") < code.find("var c = "), "{code}");
    assert!(!code.contains("IsReverseZIndex"), "{code}");
}

/// A grid frame of 300 × 200 with no padding and no fill.
fn grid(s: &mut Session, props: serde_json::Value) -> NodeId {
    let f = frame(s, "Table", 300.0, 200.0);
    let mut all = json!({"layout": "grid", "padding": 0, "gap": 0, "crossGap": 0, "fills": [], "sizingH": "fixed", "sizingV": "fixed"});
    if let (Some(all), serde_json::Value::Object(extra)) = (all.as_object_mut(), props) {
        all.extend(extra);
    }
    set(s, f, all);
    f
}

#[test]
fn a_grid_frame_is_a_grid_with_tracks_spacing_and_cells_from_the_layout_crate() {
    let mut s = Session::new();
    let g = grid(&mut s, json!({"columnTracks": [120, "auto", "1fr", "2fr"], "rowTracks": ["auto", "1fr"], "gap": 16, "crossGap": 8, "padding": 4}));
    let kids: Vec<NodeId> = ["A", "B", "C", "D", "E"].iter().map(|n| rect(&mut s, g, 20.0, 20.0, n)).collect();
    set(&mut s, kids[1], json!({"gridColumnSpan": 2}));
    set(&mut s, kids[4], json!({"gridColumn": 3, "gridRow": 1}));
    let code = uno(&mut s, g);
    let root = chain(&code, "table");
    for call in [".ColumnDefinitions(\"120,Auto,1*,2*\")", ".RowDefinitions(\"Auto,1*\")", ".ColumnSpacing(16)", ".RowSpacing(8)", ".Padding(4)"] {
        assert!(root.contains(&call.to_string()), "{call} in {code}");
    }
    assert!(!code.contains("new AutoLayout()") && !code.contains("// not mapped"), "{code}");
    // Every child sits in the cell FigCraft's own layout gives it.
    let doc = s.doc().unwrap();
    let (cells, _) = figcraft_layout::grid_place(doc, doc.node(g).unwrap().layout.as_ref().unwrap(), &kids);
    for (cell, name) in cells.iter().zip(["a", "b", "c", "d", "e"]) {
        let mut want = format!(".Grid(row: {}, column: {}", cell.row, cell.column);
        if cell.row_span > 1 {
            want.push_str(&format!(", rowSpan: {}", cell.row_span));
        }
        if cell.column_span > 1 {
            want.push_str(&format!(", columnSpan: {}", cell.column_span));
        }
        want.push(')');
        assert_eq!(chain(&code, name)[0], want, "{name} in {code}");
    }
    assert!(chain(&code, "b")[0].contains("columnSpan: 2"), "{code}");
    assert_eq!(chain(&code, "e")[0], ".Grid(row: 1, column: 3)", "{code}");
    // The cell alignment is written, since a fixed size would otherwise be centred.
    assert!(chain(&code, "a").contains(&".HorizontalAlignment(HorizontalAlignment.Left)".to_string()), "{code}");
}

#[test]
fn fractional_stars_are_scaled_to_whole_numbers_or_rounded_with_a_note() {
    let mut s = Session::new();
    let g = grid(&mut s, json!({"columnTracks": ["1.5fr", "1fr", "0.5fr"], "rowTracks": ["fill"]}));
    rect(&mut s, g, 20.0, 20.0, "A");
    let code = uno(&mut s, g);
    assert!(chain(&code, "table").contains(&".ColumnDefinitions(\"3*,2*,1*\")".to_string()), "{code}");
    assert!(!code.contains("// not mapped"), "{code}");
    set(&mut s, g, json!({"columnTracks": ["1.3333fr", "1fr"]}));
    let code = uno(&mut s, g);
    assert!(chain(&code, "table").contains(&".ColumnDefinitions(\"1*,1*\")".to_string()), "{code}");
    assert!(code.contains("// not mapped: fractional grid track sizes"), "{code}");
}

#[test]
fn a_grid_writes_at_most_sixty_four_tracks_per_axis() {
    let mut s = Session::new();
    let tracks: Vec<serde_json::Value> = (0..70).map(|_| json!("1fr")).collect();
    let g = grid(&mut s, json!({ "columnTracks": tracks }));
    for i in 0..3 {
        rect(&mut s, g, 5.0, 5.0, &format!("R{i}"));
    }
    let code = uno(&mut s, g);
    let defs = chain(&code, "table").into_iter().find(|l| l.starts_with(".ColumnDefinitions(")).unwrap_or_default();
    assert_eq!(defs.matches('*').count(), 64, "{defs}");
    assert!(code.contains("// not mapped: more than 64 grid tracks"), "{code}");
}

#[test]
fn grid_children_align_in_their_cell_and_a_filling_one_stretches() {
    let mut s = Session::new();
    let g = grid(&mut s, json!({"columnTracks": ["1fr", "1fr"], "rowTracks": ["1fr"], "mainAlign": "center", "crossAlign": "max"}));
    let a = rect(&mut s, g, 20.0, 20.0, "A");
    let b = rect(&mut s, g, 20.0, 20.0, "B");
    set(&mut s, a, json!({"gridAlignH": "max", "gridAlignV": "min"}));
    set(&mut s, b, json!({"sizingH": "fill", "sizingV": "fill"}));
    let code = uno(&mut s, g);
    let (ka, kb) = (chain(&code, "a"), chain(&code, "b"));
    assert!(ka.contains(&".HorizontalAlignment(HorizontalAlignment.Right)".to_string()), "{code}");
    assert!(ka.contains(&".VerticalAlignment(VerticalAlignment.Top)".to_string()), "{code}");
    assert!(!kb.iter().any(|l| l.starts_with(".HorizontalAlignment") || l.starts_with(".VerticalAlignment") || l.starts_with(".Width(")), "{code}");
    // With no alignment of its own a child takes the frame's.
    let c = rect(&mut s, g, 20.0, 20.0, "C");
    let _ = c;
    let code = uno(&mut s, g);
    assert!(chain(&code, "c").contains(&".HorizontalAlignment(HorizontalAlignment.Center)".to_string()), "{code}");
    assert!(chain(&code, "c").contains(&".VerticalAlignment(VerticalAlignment.Bottom)".to_string()), "{code}");
}

#[test]
fn an_absolute_child_of_a_grid_spans_all_cells_at_its_offset_inside_the_padding() {
    let mut s = Session::new();
    let g = grid(&mut s, json!({"columnTracks": ["1fr", "1fr"], "rowTracks": ["1fr"], "padding": 10}));
    rect(&mut s, g, 20.0, 20.0, "A");
    let badge = rect(&mut s, g, 12.0, 12.0, "Badge");
    set(&mut s, badge, json!({"absolute": true, "x": 30, "y": 40}));
    let code = uno(&mut s, g);
    let c = chain(&code, "badge");
    assert_eq!(c[0], ".Grid(row: 0, column: 0, rowSpan: 1, columnSpan: 2)", "{code}");
    assert!(c.contains(&".Margin(20, 30, 0, 0)".to_string()), "{code}");
}

#[test]
fn a_horizontal_wrap_is_a_flex_panel_with_row_and_column_gaps() {
    let mut s = Session::new();
    let f = row(&mut s, json!({"wrap": true, "gap": 8, "crossGap": 12, "padding": [1, 2, 3, 4], "mainAlign": "center", "crossAlign": "max"}));
    let b = rect(&mut s, f, 20.0, 20.0, "B");
    set(&mut s, b, json!({"sizingH": "fill", "sizingV": "fill"}));
    let code = uno(&mut s, f);
    assert!(code.contains("using Uno.Toolkit.UI;\n"), "{code}");
    assert_eq!(code.matches("using Uno.Toolkit.UI;").count(), 1, "{code}");
    assert!(!code.contains("new AutoLayout()") && !code.contains("not mapped"), "{code}");
    assert!(
        has_block(
            &code,
            "var row = new FlexPanel()
            .Width(200)
            .Height(100)
            .Direction(FlexDirection.Row)
            .Wrap(FlexWrap.Wrap)
            .ColumnGap(8)
            .RowGap(12)
            .Padding(4, 1, 2, 3)
            .JustifyContent(FlexJustify.Center)
            .AlignItems(FlexAlign.FlexEnd)
            .AlignContent(FlexAlign.FlexEnd)"
        ),
        "{code}"
    );
    // A filling child grows along its line and stretches across it.
    assert_eq!(chain(&code, "b")[0], ".FlexPanel(grow: 1, alignSelf: FlexAlign.Stretch)", "{code}");
    assert!(!chain(&code, "a").iter().any(|c| c.starts_with(".FlexPanel(") || c.starts_with(".AutoLayout(")), "{code}");
    // Without wrap it is an AutoLayout again.
    set(&mut s, f, json!({"wrap": false}));
    let code = uno(&mut s, f);
    assert!(code.contains("new AutoLayout()") && !code.contains("FlexPanel"), "{code}");
}

#[test]
fn a_wrapping_frame_with_a_stroke_or_corners_draws_them_on_a_border_behind_its_panel() {
    let mut s = Session::new();
    let stroke = json!({"wrap": true, "padding": 6, "fills": ["#FFFFFF"], "stroke": "#000000", "strokeWeight": 2, "strokeAlign": "inside"});
    let mut excluded = stroke.clone();
    excluded["strokesIncluded"] = json!(false);
    for (name, props, padding) in [
        // Included in the layout, an inside stroke adds to the padding, as FigCraft lays it out.
        ("stroke", stroke, ".Padding(8)"),
        ("stroke", excluded, ".Padding(6)"),
        ("corners", json!({"wrap": true, "padding": 6, "fills": ["#FFFFFF"], "cornerRadius": 8}), ".Padding(6)"),
    ] {
        let f = row(&mut s, props);
        let code = uno(&mut s, f);
        // The panel takes neither (it has no such properties) and keeps the layout, inset as in the design.
        let panel = chain(&code, "rowLayout");
        assert!(code.contains("var rowLayout = new FlexPanel()") && panel.contains(&padding.to_string()), "{name}: {code}");
        assert!(!panel.iter().any(|c| c.starts_with(".Border") || c.starts_with(".CornerRadius") || c.starts_with(".Background")), "{name}: {code}");
        // A border behind it in a grid of the frame's size draws the box.
        let border = chain(&code, "rowBorder");
        assert!(border.contains(&".Background(Color.FromArgb(0xFF, 0xFF, 0xFF, 0xFF))".to_string()), "{name}: {code}");
        let want = if name == "stroke" { ".BorderThickness(2)" } else { ".CornerRadius(8)" };
        assert!(border.contains(&want.to_string()), "{name}: {code}");
        assert!(chain(&code, "row").contains(&".Width(200)".to_string()) && code.contains("var row = new Grid()"), "{name}: {code}");
        assert_eq!(adds(&code), ["row.Children.Add(rowBorder);", "rowLayout.Children.Add(a);", "row.Children.Add(rowLayout);"], "{name}: {code}");
    }
    // Per-side weights add side by side (a `Padding` takes left, top, right, bottom).
    let f = row(&mut s, json!({"wrap": true, "padding": 6, "stroke": "#000000", "strokeAlign": "inside"}));
    set(&mut s, f, json!({"strokeTopWeight": 1, "strokeRightWeight": 2, "strokeBottomWeight": 3, "strokeLeftWeight": 4}));
    let code = uno(&mut s, f);
    assert!(chain(&code, "rowLayout").contains(&".Padding(10, 7, 8, 9)".to_string()), "{code}");
}

#[test]
fn a_vertical_wrap_swaps_the_gaps_and_spreads_its_lines() {
    let mut s = Session::new();
    let f = row(
        &mut s,
        json!({"layout": "vertical", "wrap": true, "gap": 8, "crossGap": 12, "contentAlign": "spaceBetween", "mainAlign": "spaceBetween"}),
    );
    let code = uno(&mut s, f);
    let c = chain(&code, "row");
    assert!(c.contains(&".Direction(FlexDirection.Column)".to_string()), "{code}");
    // Space between makes the gaps along a line itself, and spread lines the gaps between them.
    assert!(!c.iter().any(|l| l.starts_with(".RowGap(") || l.starts_with(".ColumnGap(")), "{code}");
    assert!(c.contains(&".JustifyContent(FlexJustify.SpaceBetween)".to_string()), "{code}");
    assert!(c.contains(&".AlignContent(FlexAlign.SpaceBetween)".to_string()), "{code}");
    // The children of a line are stretched by default, so their start alignment is written.
    assert!(c.contains(&".AlignItems(FlexAlign.FlexStart)".to_string()), "{code}");
    // Packed lines keep their gap: in a column it is the gap between columns.
    set(&mut s, f, json!({"contentAlign": "auto"}));
    let code = uno(&mut s, f);
    assert!(chain(&code, "row").contains(&".ColumnGap(12)".to_string()), "{code}");
}

#[test]
fn a_child_that_ignores_a_wrapping_layout_goes_with_the_child_under_it_at_its_offset() {
    let mut s = Session::new();
    let f = row(&mut s, json!({"wrap": true, "gap": 8, "crossGap": 12, "padding": 10, "fills": ["#FFFFFF"]}));
    let badge = rect(&mut s, f, 10.0, 10.0, "Badge");
    set(&mut s, badge, json!({"absolute": true, "x": 30, "y": 40}));
    let code = uno(&mut s, f);
    // The panel keeps the box, gaps and padding.
    let panel = chain(&code, "row");
    for want in
        [".Width(200)", ".Background(Color.FromArgb(0xFF, 0xFF, 0xFF, 0xFF))", ".Wrap(FlexWrap.Wrap)", ".ColumnGap(8)", ".RowGap(12)", ".Padding(10)"]
    {
        assert!(panel.contains(&want.to_string()), "{want}: {code}");
    }
    assert!(code.contains("var row = new FlexPanel()"), "{code}");
    // A grid takes A's place in the line, with a canvas over A holding the badge at its offset from
    // A (which sits inside the padding): the badge takes no place in the lines.
    assert!(code.contains("// A\n        var aStack = new Grid();"), "the layer's name stays above its outermost element: {code}");
    assert_eq!(chain(&code, "badge")[0], ".Canvas(left: 20, top: 30)", "{code}");
    assert_eq!(
        adds(&code),
        ["aStack.Children.Add(a);", "aOver.Children.Add(badge);", "aStack.Children.Add(aOver);", "row.Children.Add(aStack);"],
        "{code}"
    );
    assert!(!code.contains("isIndependentLayout") && !code.contains("not mapped"), "{code}");
}

#[test]
fn a_child_that_ignores_a_wrapping_layout_stays_at_its_offset_from_the_frame_as_the_lines_reflow() {
    let mut s = Session::new();
    let f = frame(&mut s, "Row", 50.0, 100.0);
    set(
        &mut s,
        f,
        json!({"layout": "horizontal", "wrap": true, "padding": 0, "gap": 0, "crossGap": 4, "fills": [], "sizingH": "fixed", "sizingV": "fixed"}),
    );
    rect(&mut s, f, 30.0, 20.0, "A");
    // B doesn't fit next to A: it starts the second line, at 0, 24.
    rect(&mut s, f, 30.0, 20.0, "B");
    let front = rect(&mut s, f, 10.0, 10.0, "Front");
    set(&mut s, front, json!({"absolute": true, "x": 40, "y": 30}));
    let code = uno(&mut s, f);
    // Written at its offset from B in the design, it goes with B for its paint order ...
    assert_eq!(chain(&code, "front")[0], ".Canvas(left: 40, top: 6)", "{code}");
    assert!(has_call(&code, "bOver.Children.Add(front)"), "{code}");
    // ... and whenever layout runs (B may move to another line or place as the frame resizes) it
    // is put back at its offset from the frame, less where B's grid sits in the panel.
    assert!(
        has_block(
            &code,
            "bStack.LayoutUpdated += (_, _) =>
            {
                if (bStack.Parent is FrameworkElement bStackPanel)
                {
                    var bStackAt = bStack.TransformToVisual(bStackPanel).TransformPoint(new Point(0, 0));
                    Canvas.SetLeft(front, 40 - bStackAt.X);
                    Canvas.SetTop(front, 30 - bStackAt.Y);
                }
            };
            row.Children.Add(bStack);"
        ),
        "{code}"
    );
    assert!(code.contains("using Windows.Foundation;\n"), "{code}");
    // A child in the lines with nothing going with it has no handler.
    assert!(!code.contains("aStack"), "{code}");

    // Pinned to the right and bottom it follows those edges as the panel resizes; stretched
    // across, it keeps its offsets and grows with the panel.
    set(&mut s, front, json!({"constraints": {"horizontal": "right", "vertical": "bottom"}}));
    let code = uno(&mut s, f);
    assert!(has_call(&code, "Canvas.SetLeft(front, 40 + (bStackPanel.ActualWidth - 50) - bStackAt.X)"), "{code}");
    assert!(has_call(&code, "Canvas.SetTop(front, 30 + (bStackPanel.ActualHeight - 100) - bStackAt.Y)"), "{code}");
    set(&mut s, front, json!({"constraints": {"horizontal": "leftRight", "vertical": "scale"}}));
    let code = uno(&mut s, f);
    assert!(has_call(&code, "Canvas.SetLeft(front, 40 - bStackAt.X)"), "{code}");
    assert!(has_call(&code, "front.Width = System.Math.Max(0, 10 + (bStackPanel.ActualWidth - 50))"), "{code}");
    assert!(has_call(&code, "Canvas.SetTop(front, 30 * bStackPanel.ActualHeight / 100 - bStackAt.Y)"), "{code}");
    assert!(has_call(&code, "front.Height = 10 * bStackPanel.ActualHeight / 100"), "{code}");
    assert!(!code.contains("not mapped"), "the constraints are applied: {code}");
}

#[test]
fn text_that_ignores_a_wrapping_layout_keeps_its_half_leading_as_the_lines_reflow() {
    use crate::codegen::num;
    let mut s = Session::new();
    let f = row(&mut s, json!({"wrap": true}));
    let Some((t, h)) = spaced_text(&mut s, f, 60.0) else { return };
    set(&mut s, t, json!({"absolute": true, "x": 7, "y": 9}));
    let code = uno(&mut s, f);
    // Written over A (at 0, 0) moved down by its half-leading, and put back there when layout runs.
    assert!(chain(&code, "para").contains(&format!(".Canvas(left: 7, top: {})", num(9.0 + h))), "{code}");
    assert!(has_call(&code, &format!("Canvas.SetTop(para, 9 + {} - aStackAt.Y)", num(h))), "{code}");
    // Scaled with the frame, its offset scales but the half-leading doesn't (the font keeps its size).
    set(&mut s, t, json!({"constraints": {"vertical": "scale"}}));
    let code = uno(&mut s, f);
    assert!(has_call(&code, &format!("Canvas.SetTop(para, 9 * aStackPanel.ActualHeight / 100 + {} - aStackAt.Y)", num(h))), "{code}");
}

#[test]
fn a_child_under_the_lines_of_an_opaque_wrapping_frame_is_drawn_over_its_fill() {
    let mut s = Session::new();
    let f = frame(&mut s, "Row", 200.0, 100.0);
    set(
        &mut s,
        f,
        json!({"layout": "horizontal", "wrap": true, "padding": 0, "gap": 0, "fills": ["#FFFFFF"], "sizingH": "fixed", "sizingV": "fixed"}),
    );
    let back = rect(&mut s, f, 30.0, 30.0, "Back");
    set(&mut s, back, json!({"absolute": true, "x": 2, "y": 3}));
    rect(&mut s, f, 20.0, 20.0, "A");
    let code = uno(&mut s, f);
    // The fill is the panel's background, painted under all its children: the back plate is in the
    // panel, on a canvas under A.
    assert!(chain(&code, "row").contains(&".Background(Color.FromArgb(0xFF, 0xFF, 0xFF, 0xFF))".to_string()), "{code}");
    assert_eq!(
        adds(&code),
        ["aUnder.Children.Add(back);", "aStack.Children.Add(aUnder);", "aStack.Children.Add(a);", "row.Children.Add(aStack);"],
        "{code}"
    );
    assert_eq!(chain(&code, "back")[0], ".Canvas(left: 2, top: 3)", "{code}");
}

#[test]
fn a_wrapping_frame_with_only_children_that_ignore_it_has_a_canvas_over_its_panel() {
    let mut s = Session::new();
    let f = frame(&mut s, "Row", 200.0, 100.0);
    set(
        &mut s,
        f,
        json!({"layout": "horizontal", "wrap": true, "padding": 10, "gap": 0, "fills": ["#FFFFFF"], "sizingH": "fixed", "sizingV": "fixed"}),
    );
    let mut ids = Vec::new();
    for (name, x) in [("One", 30), ("Two", 50)] {
        let r = rect(&mut s, f, 10.0, 10.0, name);
        set(&mut s, r, json!({"absolute": true, "x": x, "y": 40}));
        ids.push(r);
    }
    set(&mut s, f, json!({"reverseZ": true}));
    let code = uno(&mut s, f);
    assert!(code.contains("var row = new Grid()") && code.contains("var rowLayout = new FlexPanel()"), "{code}");
    assert!(chain(&code, "rowLayout").contains(&".Background(Color.FromArgb(0xFF, 0xFF, 0xFF, 0xFF))".to_string()), "{code}");
    assert_eq!(
        adds(&code),
        ["row.Children.Add(rowLayout);", "rowOverlay.Children.Add(one);", "rowOverlay.Children.Add(two);", "row.Children.Add(rowOverlay);"],
        "{code}"
    );
    // At their offsets from the frame, first on top.
    assert_eq!(chain(&code, "one")[..2], [".Canvas(left: 30, top: 40)", ".Canvas(zIndex: 2)"], "{code}");
    assert_eq!(chain(&code, "two")[..2], [".Canvas(left: 50, top: 40)", ".Canvas(zIndex: 1)"], "{code}");
    // Pinned to the top left, nothing moves them as the frame resizes.
    assert!(!code.contains("LayoutUpdated") && !code.contains("not mapped"), "{code}");

    // Pinned to the right and bottom, it keeps there against the canvas it is in (as large as the frame).
    set(&mut s, ids[1], json!({"constraints": {"horizontal": "right", "vertical": "bottom"}}));
    let code = uno(&mut s, f);
    assert!(
        has_block(
            &code,
            "two.LayoutUpdated += (_, _) =>
            {
                if (two.Parent is FrameworkElement twoCanvas)
                {
                    Canvas.SetLeft(two, 50 + (twoCanvas.ActualWidth - 200));
                    Canvas.SetTop(two, 40 + (twoCanvas.ActualHeight - 100));
                }
            };
            rowOverlay.Children.Add(two);"
        ),
        "{code}"
    );
    assert!(!code.contains("SetLeft(one,") && !code.contains("not mapped"), "only the pinned one has a handler: {code}");
}

/// The lines of `code` that add a child, in order.
fn adds(code: &str) -> Vec<String> {
    code.lines().map(str::trim).filter(|l| l.contains(".Children.Add(")).map(str::to_string).collect()
}

#[test]
fn children_that_ignore_a_wrapping_layout_keep_their_paint_order() {
    let mut s = Session::new();
    let f = frame(&mut s, "Row", 200.0, 100.0);
    set(&mut s, f, json!({"layout": "horizontal", "wrap": true, "padding": 0, "gap": 0, "fills": [], "sizingH": "fixed", "sizingV": "fixed"}));
    // Children overlap: from the bottom, a back plate, a, a mark between, b, a front badge.
    for (name, absolute) in [("Back", true), ("A", false), ("Mid", true), ("B", false), ("Front", true)] {
        let r = rect(&mut s, f, 20.0, 20.0, name);
        if absolute {
            set(&mut s, r, json!({"absolute": true, "x": 5, "y": 5}));
        }
    }
    let code = uno(&mut s, f);
    // Each goes with the child in the lines just under it (the back plate, under them all, under
    // the lowest), so it paints between the same children: back < a < mid < b < front.
    assert_eq!(
        adds(&code),
        [
            "aUnder.Children.Add(back);",
            "aStack.Children.Add(aUnder);",
            "aStack.Children.Add(a);",
            "aOver.Children.Add(mid);",
            "aStack.Children.Add(aOver);",
            "row.Children.Add(aStack);",
            "bStack.Children.Add(b);",
            "bOver.Children.Add(front);",
            "bStack.Children.Add(bOver);",
            "row.Children.Add(bStack);",
        ],
        "{code}"
    );
    // At its offset from the child it goes with (b sits 20 to the right).
    assert_eq!(chain(&code, "back")[0], ".Canvas(left: 5, top: 5)", "{code}");
    assert_eq!(chain(&code, "mid")[0], ".Canvas(left: 5, top: 5)", "{code}");
    assert_eq!(chain(&code, "front")[0], ".Canvas(left: -15, top: 5)", "{code}");
    assert!(!code.contains("not mapped"), "{code}");

    // First on top: front < b < mid < a < back. The grids in the lines take the descending z-index.
    set(&mut s, f, json!({"reverseZ": true}));
    let code = uno(&mut s, f);
    assert_eq!(
        adds(&code),
        [
            "aStack.Children.Add(a);",
            "aOver.Children.Add(back);",
            "aStack.Children.Add(aOver);",
            "row.Children.Add(aStack);",
            "bUnder.Children.Add(front);",
            "bStack.Children.Add(bUnder);",
            "bStack.Children.Add(b);",
            "bOver.Children.Add(mid);",
            "bStack.Children.Add(bOver);",
            "row.Children.Add(bStack);",
        ],
        "{code}"
    );
    assert_eq!(chain(&code, "aStack"), [".Canvas(zIndex: 4)"], "{code}");
    assert_eq!(chain(&code, "bStack"), [".Canvas(zIndex: 2)"], "{code}");
    assert!(!chain(&code, "a").iter().any(|l| l.starts_with(".Canvas(")), "{code}");
    assert_eq!(chain(&code, "mid")[0], ".Canvas(left: -15, top: 5)", "{code}");
    assert!(!code.contains("not mapped"), "{code}");
}

/// A text in `parent` with an explicit pixel line height, in the first installed family (any, as the
/// formula is checked against the face the code itself asks for). `None` when no font is installed.
fn spaced_text(s: &mut Session, parent: NodeId, line_height: f64) -> Option<(NodeId, f64)> {
    // The fonts of the machine; a face that exists nearly everywhere is preferred.
    figcraft_text::scan_system_fonts();
    let family = ["DejaVu Sans", "Liberation Sans", "Arial"].into_iter().find(|f| figcraft_text::has_family(f)).map(str::to_string);
    let family = family.or_else(|| figcraft_text::family_names().into_iter().next())?;
    let t = idv(&ex(s, "text.create", json!({"text": "One\nTwo\nThree", "x": 7, "y": 9, "parent": parent, "props": {"name": "Para"}})));
    set(s, t, json!({"fontFamily": family, "fontSize": 20, "lineHeight": line_height, "textAutoResize": "widthAndHeight"}));
    let style = match &s.doc().ok()?.node(t)?.kind {
        NodeKind::Text(td) => td.style.clone(),
        _ => return None,
    };
    let face = figcraft_text::find_face(&style.font_family, &style.font_style)?;
    Some((t, (line_height - (face.ascent + face.descent) / face.upem * 20.0) / 2.0))
}

#[test]
fn half_leading_moves_text_down_with_padding_in_a_flow_and_the_offset_in_a_canvas() {
    use crate::codegen::num;
    let mut s = Session::new();
    let col = row(&mut s, json!({"layout": "vertical"}));
    let Some((_, h)) = spaced_text(&mut s, col, 60.0) else { return };
    assert!(h > 0.5, "60 px lines are looser than any 20 px font");
    let code = uno(&mut s, col);
    let c = chain(&code, "para");
    assert!(c.contains(&".LineHeight(60)".to_string()), "{code}");
    assert!(c.contains(&format!(".Padding(0, {}, 0, 0)", num(h))), "{c:?}");
    assert!(c.contains(&format!(".Margin(0, 0, 0, {})", num(-h))), "{c:?}");
    assert!(!c.iter().any(|l| l.starts_with(".Height(")), "never a height of n lines: {c:?}");
    // In a canvas the offset takes the shift and there is no padding.
    let free = frame(&mut s, "Free", 200.0, 200.0);
    let (_, h) = spaced_text(&mut s, free, 60.0).unwrap_or((free, 0.0));
    let code = uno(&mut s, free);
    let c = chain(&code, "para");
    assert_eq!(c[0], format!(".Canvas(left: 7, top: {})", num(9.0 + h)), "{c:?}");
    assert!(!c.iter().any(|l| l.starts_with(".Padding(") || l.starts_with(".Margin(")), "{c:?}");
}

#[test]
fn half_leading_merges_with_the_margin_of_an_independent_child() {
    use crate::codegen::num;
    let mut s = Session::new();
    let col = row(&mut s, json!({"layout": "vertical"}));
    let Some((t, h)) = spaced_text(&mut s, col, 60.0) else { return };
    set(&mut s, t, json!({"absolute": true, "x": 30, "y": 40}));
    let c = chain(&uno(&mut s, col), "para");
    assert!(c.contains(&format!(".Margin(30, 40, 0, {})", num(-h))), "{c:?}");
    assert_eq!(c.iter().filter(|l| l.starts_with(".Margin(")).count(), 1, "{c:?}");
}

#[test]
fn a_line_height_below_the_font_uses_block_line_stacking_and_an_automatic_one_needs_nothing() {
    let mut s = Session::new();
    let col = row(&mut s, json!({"layout": "vertical"}));
    let Some((t, _)) = spaced_text(&mut s, col, 1.0) else { return };
    let c = chain(&uno(&mut s, col), "para");
    assert!(c.contains(&".LineHeight(1)".to_string()), "{c:?}");
    assert!(c.contains(&".LineStackingStrategy(LineStackingStrategy.BlockLineHeight)".to_string()), "{c:?}");
    assert!(!c.iter().any(|l| l.starts_with(".Padding(") || l.starts_with(".Margin(") || l.starts_with("//")), "{c:?}");
    set(&mut s, t, json!({"lineHeight": "auto"}));
    let c = chain(&uno(&mut s, col), "para");
    assert!(
        !c.iter().any(|l| l.starts_with(".Padding(") || l.starts_with(".Margin(") || l.starts_with("//") || l.starts_with(".LineStacking")),
        "{c:?}"
    );
    // A looser line height than the font's keeps the half-leading shift and no block stacking.
    set(&mut s, t, json!({"lineHeight": 60}));
    let c = chain(&uno(&mut s, col), "para");
    assert!(c.iter().any(|l| l.starts_with(".Padding(0, ")) && !c.iter().any(|l| l.starts_with(".LineStacking")), "{c:?}");
}

#[test]
fn a_font_that_is_not_installed_gets_no_shift_and_a_note() {
    let mut s = Session::new();
    let col = row(&mut s, json!({"layout": "vertical"}));
    let t = idv(&ex(&mut s, "text.create", json!({"text": "Hi", "x": 0, "y": 0, "parent": col, "props": {"name": "Para"}})));
    set(&mut s, t, json!({"fontFamily": "Nonexistent Family Zzyzx", "fontSize": 20, "lineHeight": 60}));
    let c = chain(&uno(&mut s, col), "para");
    assert!(c.iter().any(|l| l.starts_with("// not mapped: line height shift")), "{c:?}");
    assert!(!c.iter().any(|l| l.starts_with(".Padding(") || l.starts_with(".Margin(")), "{c:?}");
}

#[test]
fn path_data_writes_moves_lines_curves_and_closes_with_the_fill_rule() {
    use crate::codegen::path_data;
    use figcraft_geom::BezPath;
    use figcraft_render::FillRule;
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    p.line_to((24.0, 0.0));
    p.quad_to((30.5, 6.25), (24.0, 12.0));
    p.curve_to((20.0, 20.0), (4.0, 20.125), (0.0, 12.0));
    p.close_path();
    assert_eq!(path_data(&p, FillRule::Winding).as_deref(), Some("F1 M 0 0 L 24 0 Q 30.5 6.25 24 12 C 20 20 4 20.13 0 12 Z"));
    assert!(path_data(&p, FillRule::EvenOdd).is_some_and(|d| d.starts_with("F0 M 0 0")));
    // An open path has no Z; a second subpath starts with its own M.
    let mut open = BezPath::new();
    open.move_to((1.0, 2.0));
    open.line_to((3.0, 4.0));
    open.move_to((5.0, 6.0));
    open.line_to((7.0, 8.0));
    assert_eq!(path_data(&open, FillRule::Winding).as_deref(), Some("F1 M 1 2 L 3 4 M 5 6 L 7 8"));
}

#[test]
fn path_data_refuses_empty_non_finite_and_huge_outlines() {
    use crate::codegen::path_data;
    use figcraft_geom::BezPath;
    use figcraft_render::FillRule;
    assert!(path_data(&BezPath::new(), FillRule::Winding).is_none());
    let mut bad = BezPath::new();
    bad.move_to((0.0, 0.0));
    bad.line_to((f64::NAN, 1.0));
    assert!(path_data(&bad, FillRule::Winding).is_none());
    let mut inf = BezPath::new();
    inf.move_to((0.0, f64::INFINITY));
    assert!(path_data(&inf, FillRule::Winding).is_none());
    let mut huge = BezPath::new();
    huge.move_to((0.0, 0.0));
    for i in 0..5_000 {
        huge.line_to((f64::from(i), 1.0));
    }
    assert!(path_data(&huge, FillRule::Winding).is_none(), "5,001 elements are past the cap");
    // Under the element cap but longer than one C# literal (10,000 characters): refused too.
    let mut long = BezPath::new();
    long.move_to((0.0, 0.0));
    for i in 0..2_000 {
        long.line_to((f64::from(i), 1.0));
    }
    assert!(path_data(&long, FillRule::Winding).is_none(), "about 16,000 characters");
    let mut ok = BezPath::new();
    ok.move_to((0.0, 0.0));
    for i in 0..999 {
        ok.line_to((f64::from(i), 1.0));
    }
    let data = path_data(&ok, FillRule::Winding);
    assert!(data.as_ref().is_some_and(|d| d.len() <= 10_000 && d.ends_with("L 998 1")), "{data:?}");
}

#[test]
fn a_star_is_a_path_with_its_fill_and_size_and_no_asset() {
    let mut s = Session::new();
    let f = frame(&mut s, "Icons", 100.0, 100.0);
    let star =
        idv(&ex(&mut s, "node.create", json!({"type": "star", "parent": f, "name": "Star Icon", "x": 10, "y": 20, "width": 40, "height": 40})));
    set(&mut s, star, json!({"fill": "#141414"}));
    let code = uno(&mut s, f);
    let c = chain(&code, "starIcon");
    assert_eq!(c.first().map(String::as_str), Some(".Canvas(left: 10, top: 20)"), "{code}");
    let data = c.iter().find(|l| l.starts_with(".Data(\"F1 M ")).cloned().unwrap_or_default();
    assert!(data.ends_with(" Z\")") && data.contains(" L "), "{c:?}");
    assert!(c.contains(&".Fill(Color.FromArgb(0xFF, 0x14, 0x14, 0x14))".to_string()), "{c:?}");
    assert!(c.contains(&".Width(40)".to_string()) && c.contains(&".Height(40)".to_string()), "{c:?}");
    assert!(code.contains("var starIcon = new Microsoft.UI.Xaml.Shapes.Path()"), "{code}");
    assert!(!code.contains("Assets/") && !code.contains(".svg") && !code.contains("new Image()"), "{code}");
}

#[test]
fn a_boolean_result_and_an_even_odd_outline_are_paths_too() {
    let mut s = Session::new();
    let f = frame(&mut s, "Shapes", 200.0, 100.0);
    let a = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 40, "height": 40, "parent": f, "props": {"name": "A"}})));
    let b = idv(&ex(&mut s, "shape.rectangle", json!({"x": 20, "y": 20, "width": 40, "height": 40, "parent": f, "props": {"name": "B"}})));
    let u = idv(&ex(&mut s, "bool.union", json!({"ids": [a, b]})));
    set(&mut s, u, json!({"name": "Union", "fill": "#00FF00"}));
    let code = uno(&mut s, f);
    let c = chain(&code, "union");
    assert!(c.iter().any(|l| l.starts_with(".Data(\"F") && l.contains(" M ")), "{code}");
    // A boolean's result is even-odd; a star is non-zero.
    assert!(c.iter().any(|l| l.starts_with(".Data(\"F0 ")), "{c:?}");
    assert!(!code.contains("export it as"), "{code}");
}

#[test]
fn a_stroked_vector_has_a_centred_stroke_and_a_note_for_inside_or_outside() {
    let mut s = Session::new();
    let f = frame(&mut s, "Strokes", 100.0, 100.0);
    let v = idv(&ex(&mut s, "node.create", json!({"type": "star", "parent": f, "name": "Line Star", "x": 0, "y": 0, "width": 30, "height": 30})));
    set(&mut s, v, json!({"fill": "#FF0000", "stroke": "#0000FF", "strokeWeight": 2, "strokeAlign": "center"}));
    let c = chain(&uno(&mut s, f), "lineStar");
    assert!(c.contains(&".Stroke(Color.FromArgb(0xFF, 0x00, 0x00, 0xFF))".to_string()) && c.contains(&".StrokeThickness(2)".to_string()), "{c:?}");
    assert!(!c.iter().any(|l| l.starts_with("//")), "{c:?}");
    set(&mut s, v, json!({"strokeAlign": "inside"}));
    let c = chain(&uno(&mut s, f), "lineStar");
    assert!(c.contains(&"// not mapped: stroke inside or outside (drawn centred)".to_string()), "{c:?}");
}

#[test]
fn vectors_that_a_path_cannot_draw_are_png_assets_with_unique_lowercase_names() {
    let mut s = Session::new();
    let f = frame(&mut s, "Icons", 300.0, 100.0);
    let gradient = json!({"type": "gradient", "kind": "linear",
        "stops": [{"position": 0, "color": {"r": 1, "g": 0, "b": 0, "a": 1}}, {"position": 1, "color": {"r": 0, "g": 0, "b": 1, "a": 1}}],
        "from": [0, 0.5], "to": [1, 0.5]});
    let mut ids = Vec::new();
    for x in [0, 50, 100, 150] {
        ids.push(idv(&ex(
            &mut s,
            "node.create",
            json!({"type": "star", "parent": f, "name": "Star Icon", "x": x, "y": 0, "width": 40, "height": 40}),
        )));
    }
    set(&mut s, ids[0], json!({"fills": [gradient]}));
    set(&mut s, ids[1], json!({"fills": ["#FF0000", "#00FF00"]}));
    set(&mut s, ids[2], json!({"effects": [{"type": "dropShadow", "color": "#00000040", "offset": [0, 4], "radius": 8}]}));
    let code = uno(&mut s, f);
    for n in ["star_icon", "star_icon_2", "star_icon_3"] {
        assert!(code.contains(&format!(".Source(\"ms-appx:///Assets/{n}.png\")")), "{n} in {code}");
        assert!(code.contains(&format!("// Star \"Star Icon\": export it as a PNG to Assets/{n}.png")), "{code}");
    }
    assert!(code.contains(".Stretch(Stretch.Uniform)"), "{code}");
    // The fourth is plain: a path, and it takes no asset name.
    assert_eq!(code.matches("new Microsoft.UI.Xaml.Shapes.Path()").count(), 1, "{code}");
    assert!(!code.contains("star_icon_4") && !code.contains(".svg"), "{code}");
}

#[test]
fn a_path_too_long_for_one_literal_is_an_image_not_cut_geometry() {
    let mut s = Session::new();
    let f = frame(&mut s, "Long", 2000.0, 2000.0);
    // 2,001 elements (under the element cap) but about 24,000 characters of path data.
    let mut d = String::from("M0 0");
    for i in 0..2000 {
        d.push_str(&format!(" L{}.25 {}.75", 1000 + i % 997, 1000 + (i * 7) % 991));
    }
    d.push_str(" Z");
    let v = idv(&ex(&mut s, "node.create", json!({"type": "vector", "path": d, "closed": true, "parent": f, "name": "Long Line"})));
    set(&mut s, v, json!({"fills": ["#000000"]}));
    let code = uno(&mut s, f);
    assert!(!code.contains(".Data("), "{code}");
    assert!(code.contains(".Source(\"ms-appx:///Assets/long_line.png\")"), "{code}");
    // A short outline is still a path.
    let short = idv(&ex(&mut s, "node.create", json!({"type": "vector", "path": "M0 0 L10 0 L10 10 Z", "closed": true, "parent": f})));
    set(&mut s, short, json!({"fills": ["#000000"]}));
    assert_eq!(uno(&mut s, f).matches(".Data(").count(), 1);
}

#[test]
fn the_last_comment_line_above_a_layer_is_its_name_and_notes_and_warnings_cannot_be_taken_for_it() {
    // The plugin that post-processes the code pairs elements with layers by this rule.
    let mut s = Session::new();
    let root = frame(&mut s, "Root", 200.0, 200.0);
    let warn = rect(&mut s, root, 10.0, 10.0, "warning: x");
    set(&mut s, warn, json!({"effects": [{"type": "dropShadow", "color": "#00000040", "offset": [0, 4], "radius": 8}]}));
    rect(&mut s, root, 10.0, 10.0, "line one\nline two\u{2028}three");
    rect(&mut s, root, 10.0, 10.0, &"long ".repeat(40));
    let hidden = rect(&mut s, root, 10.0, 10.0, "Hidden Layer");
    set(&mut s, hidden, json!({"visible": false}));
    let code = uno(&mut s, root);
    let tree_text = tree(&code);
    let lines: Vec<&str> = tree_text.lines().map(str::trim).collect();
    // For every statement that creates a layer's element (not the helpers a layer needs), the line
    // above it is `// <name>`; `// warning:` lines come before that line.
    let decl = |l: &str| l.starts_with("var ");
    let anchors: Vec<(&str, &str)> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| decl(l))
        .map(|(i, l)| (*l, i.checked_sub(1).and_then(|j| lines.get(j)).copied().unwrap_or("")))
        .collect();
    let name_of = |var: &str| anchors.iter().find(|(l, _)| l.starts_with(&format!("var {var} = "))).map(|(_, a)| *a);
    assert_eq!(name_of("root"), Some("// Root"), "{code}");
    assert_eq!(name_of("warningX"), Some("// warning: x"), "{code}");
    assert_eq!(name_of("lineOneLineTwoThree"), Some("// line one line two three"), "{code}");
    assert!(anchors.iter().any(|(_, a)| a.starts_with("// long long ") && a.ends_with('…') && a.chars().count() <= 84), "{code}");
    // The root's warning is above its name, never between the name and the statement.
    let at = lines.iter().position(|l| l.starts_with("var root = ")).unwrap_or(0);
    assert!(lines.get(at.wrapping_sub(2)).is_some_and(|l| l.starts_with("// warning: 1 frame has no auto layout")), "{code}");
    // A note is below the constructor, in the chain, and the layer's name still comes first.
    let shadow = chain(&code, "warningX");
    assert!(shadow.iter().any(|l| l.starts_with("// not mapped: drop shadow")), "{code}");
    assert!(!anchors.iter().any(|(_, a)| a.starts_with("// not mapped:")), "{code}");
    // Hidden layers write nothing.
    assert!(!code.contains("Hidden Layer") && !code.contains("hiddenLayer"), "{code}");
}

#[test]
fn a_slice_writes_nothing_and_a_cut_subtree_keeps_its_name() {
    let mut s = Session::new();
    let f = frame(&mut s, "Cut", 100.0, 100.0);
    ex(&mut s, "node.create", json!({"type": "slice", "parent": f, "name": "Export Area", "x": 0, "y": 0, "width": 10, "height": 10}));
    let mut parent = f;
    for i in 0..20 {
        parent = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 50, "height": 50, "parent": parent, "name": format!("Level {i}")})));
    }
    let code = uno(&mut s, f);
    assert!(!code.contains("Export Area") && !code.contains("exportArea"), "{code}");
    // The placeholder where the depth cap cuts keeps its layer's name above its statement.
    let tree_text = tree(&code);
    let lines: Vec<&str> = tree_text.lines().map(str::trim).collect();
    let cut = lines.iter().position(|l| l.ends_with(" …")).unwrap_or(0);
    assert!(lines.get(cut + 1).is_some_and(|l| l.starts_with("var ") && l.ends_with("new Border();")), "{code}");
}

#[test]
fn a_root_that_hugs_its_content_keeps_hugging() {
    let mut s = Session::new();
    let f = frame(&mut s, "Card", 240.0, 200.0);
    set(&mut s, f, json!({"layout": "vertical", "padding": 16, "gap": 8, "sizingH": "fixed", "sizingV": "hug", "fills": []}));
    idv(&ex(&mut s, "text.create", json!({"parent": f, "text": "Hello", "x": 0, "y": 0})));
    let code = uno(&mut s, f);
    let root = tree(&code).split("// ").nth(1).unwrap_or_default().to_string();
    // The width is fixed; the height follows the content, so a longer text or a larger gap grows it.
    assert!(root.contains(".Width(240)"), "{code}");
    assert!(!root.contains(".Height("), "{code}");
    // A root fixed on both axes keeps both sizes.
    set(&mut s, f, json!({"sizingV": "fixed"}));
    let fixed = uno(&mut s, f);
    assert!(fixed.contains(".Width(240)") && fixed.contains(".Height("), "{fixed}");
}

#[test]
fn a_frame_that_hugs_or_fills_is_not_clipped_at_its_design_size() {
    let mut s = Session::new();
    let f = frame(&mut s, "Card", 240.0, 120.0);
    set(&mut s, f, json!({"layout": "vertical", "sizingV": "hug", "clip": true, "fills": []}));
    idv(&ex(&mut s, "text.create", json!({"parent": f, "text": "Hello", "x": 0, "y": 0})));
    let code = uno(&mut s, f);
    assert!(!code.contains(".Clip("), "{code}");
    assert!(code.contains("// not mapped: clip content on a frame that hugs or fills"), "{code}");
    // Fixed on both axes, the clip is the frame's box.
    set(&mut s, f, json!({"sizingV": "fixed"}));
    let fixed = uno(&mut s, f);
    assert!(fixed.contains(".Clip(new RectangleGeometry().Rect(new Rect(0, 0, 240, "), "{fixed}");
}
