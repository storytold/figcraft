use serde_json::{Value, json};

use figcraft_color::PaintKind;
use figcraft_doc::{LayoutMode, Node, NodeId, NodeKind, Sizing};

use crate::Session;

struct Page {
    s: Session,
    out: Value,
}

impl Page {
    fn new(params: Value) -> Self {
        let mut s = Session::new();
        let out = s.execute("node.createFromHtml", &params).unwrap();
        Self { s, out }
    }

    fn html(html: &str) -> Self {
        Self::new(json!({"html": html, "width": 800}))
    }

    fn id(&self, name: &str) -> NodeId {
        crate::params::id_of(&self.out["ids"][name]).unwrap_or_else(|| panic!("no `{name}` in {}", self.out))
    }

    fn node(&self, name: &str) -> &Node {
        self.s.doc().unwrap().node(self.id(name)).unwrap()
    }

    /// The layer's box on the page.
    fn at(&self, name: &str) -> figcraft_geom::Rect {
        self.s.doc().unwrap().world_bounds(self.id(name)).unwrap()
    }

    /// What was left out, without the notes about fonts this machine lacks.
    fn left_out(&self) -> Vec<String> {
        let all = self.out["warnings"].as_array().cloned().unwrap_or_default();
        all.iter().filter_map(|w| w.as_str()).filter(|w| !w.contains("installed")).map(str::to_string).collect()
    }

    fn warnings(&self) -> String {
        self.out["warnings"].to_string()
    }
}

/// A machine without fonts lays no text out: its layers stay as they were made.
fn has_fonts() -> bool {
    let text = figcraft_doc::TextData { characters: "Probe".into(), ..Default::default() };
    figcraft_text::layout_cached(&text, None, None).width > 0.0
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.6
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(w, h, image::Rgba([200, 40, 40, 255])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn data_uri(w: u32, h: u32) -> String {
    use base64::Engine as _;
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png(w, h)))
}

#[test]
fn a_card_is_one_auto_layout_frame_with_real_text() {
    let mut p = Page::html(
        "<style>:root{--ink:#102030} .card{width:320px;padding:24px;box-sizing:border-box;background:#fff;border:1px solid #ddd;
         border-radius:12px;box-shadow:0 4px 12px rgba(0,0,0,.2);color:var(--ink)} .card h2{margin:0 0 8px;font-size:20px} p{margin:0}</style>
         <div class=card id=card><h2 id=title>Harbour <em id=x>tours</em></h2><p id=body>Every day at ten,\n   from the old pier, whatever the weather does.</p></div>",
    );
    let (card, title, body) = (p.node("card"), p.node("title"), p.node("body"));
    assert_eq!(p.out["id"], p.out["ids"]["card"], "a fragment of one element is that element");
    let layout = card.layout.as_ref().unwrap();
    assert_eq!((layout.mode, layout.gap, layout.padding), (LayoutMode::Vertical, 8.0, [24.0; 4]));
    assert_eq!((card.width, card.child_layout.sizing_v), (320.0, Sizing::Hug));
    assert_eq!((card.corners.radii[0], card.effects.len(), card.strokes.len()), (12.0, 1, 1));
    let NodeKind::Text(t) = &title.kind else { panic!("the heading is text") };
    assert_eq!((t.characters.as_str(), t.style.font_size, t.runs.len()), ("Harbour tours", 20.0, 1), "one text, its <em> a run");
    assert!(t.runs[0].style.italic());
    let NodeKind::Text(t) = &body.kind else { panic!("the paragraph is text") };
    assert_eq!(t.characters, "Every day at ten, from the old pier, whatever the weather does.");
    assert!(!has_fonts() || body.height > 1.5 * t.style.font_size, "it wraps inside the card");
    assert_eq!(body.fills[0].solid_color().unwrap().to_css_hex().to_ascii_lowercase(), "#102030", "a custom property, inherited");
    assert_eq!(body.child_layout.sizing_h, Sizing::Fill);
    assert_eq!(p.left_out(), Vec::<String>::new());
    let before = p.s.doc().unwrap().nodes().count();
    p.s.undo().unwrap();
    assert!(p.s.doc().unwrap().nodes().count() < before && !p.s.doc().unwrap().contains(card_id(&p)), "one undo step");
}

fn card_id(p: &Page) -> NodeId {
    crate::params::id_of(&p.out["id"]).unwrap()
}

#[test]
fn two_columns_share_the_page_and_end_level() {
    let p = Page::html(
        "<body style='margin:0'><main id=row style='display:flex;gap:20px;padding:30px'>
           <article id=a style='flex:2;background:#eee'><p id=long>Long text that goes on and on, so that it needs more than one line in its column,
             and then some more of it to be sure that this column is the taller one of the two.</p></article>
           <aside id=b style='flex:1;background:#ddd'><p>Short</p></aside></main></body>",
    );
    let (row, a, b) = (p.at("row"), p.at("a"), p.at("b"));
    assert!(close(row.width(), 800.0) && close(a.x0, 30.0) && close(b.x1, 770.0), "{row:?} {a:?} {b:?}");
    assert!(close(a.width(), 2.0 * b.width()), "flex: 2 beside flex: 1: {a:?} {b:?}");
    assert!(close(b.x0 - a.x1, 20.0) && close(a.height(), b.height()), "the shorter column stretches");
    assert!(p.at("long").width() <= a.width() + 0.6);
    // Padding comes off before the parts are shared, as with a zero flex basis in a browser.
    let p =
        Page::html("<div style='display:flex'><div id=a style='flex:2'>A</div><div id=b style='flex:1;padding:0 25px;background:red'>B</div></div>");
    assert!(close(p.at("a").width(), 500.0) && close(p.at("b").width(), 300.0), "{:?} {:?}", p.at("a"), p.at("b"));
    // The grid way to write it.
    let g = Page::html(
        "<div id=g style='display:grid;grid-template-columns:200px 1fr;gap:10px 20px'><div id=a style='background:red'>One</div>
         <div id=b><p>Two</p><p>lines</p></div><div id=c style='grid-column:1 / -1'>Below</div></div>",
    );
    let (a, b, c) = (g.at("a"), g.at("b"), g.at("c"));
    assert!(close(a.width(), 200.0) && close(b.x0, 220.0) && close(b.x1, 800.0), "{a:?} {b:?}");
    assert!(close(a.height(), b.height()) && close(c.width(), 800.0) && close(c.y0 - b.y1, 10.0), "{a:?} {b:?} {c:?}");
}

#[test]
fn a_poster_places_absolute_parts_against_its_container() {
    let p = Page::new(json!({"width": 600, "html": format!(
        "<style>body{{margin:0}} #poster{{position:relative;width:148mm;height:210mm;overflow:hidden;background:linear-gradient(to bottom right,#123,#456)}}
          #bg{{position:absolute;inset:0;width:100%;height:100%;object-fit:cover}} #corner{{position:absolute;right:10mm;bottom:5%}}
          #middle{{position:absolute;left:50%;top:50%;transform:translate(-50%,-50%) rotate(90deg)}} h1{{position:relative;margin:40px}}</style>
         <body><div id=poster><img id=bg src='{}'><h1 id=head>Night market</h1><div id=corner>1 May</div><b id=middle>Free entry</b></div></body>",
        data_uri(20, 10)
    )}));
    let (poster, bg, corner, middle) = (p.at("poster"), p.at("bg"), p.at("corner"), p.at("middle"));
    let mm = 96.0 / 25.4;
    assert!(close(poster.width(), 148.0 * mm) && close(poster.height(), 210.0 * mm), "{poster:?}");
    assert!(close(bg.width(), poster.width()) && close(bg.height(), poster.height()), "{bg:?}");
    assert!(close(poster.x1 - corner.x1, 10.0 * mm) && close(poster.y1 - corner.y1, poster.height() * 0.05), "{corner:?}");
    assert!(close(middle.center().x, poster.center().x) && close(middle.center().y, poster.center().y));
    assert!(!has_fonts() || middle.height() > middle.width(), "it stands on its end: {middle:?}");
    assert!(p.node("corner").child_layout.absolute && p.node("poster").clip);
    let order = &p.node("poster").children;
    let place = |name: &str| order.iter().position(|i| *i == p.id(name));
    assert!(place("bg") < place("head") || place("head").is_none(), "the picture lies under the positioned heading");
    assert!(p.node("poster").fills.iter().any(|f| matches!(f.kind, PaintKind::Gradient(_))));
    assert_eq!(p.left_out(), Vec::<String>::new());
}

#[test]
fn what_is_left_out_is_named() {
    let p = Page::html(
        "<style>@media print{p{color:red}} p::before{content:'x'} .n{float:left;width:calc(100% - 3px)}</style><script>document.write('no')</script>
         <p class=n id=n>Text</p><p style='margin-top:-30px;color:var(--gone)'>More</p><video src=a.mp4>fallback</video><link rel=stylesheet href=site.css>",
    );
    let w = p.warnings();
    for left_out in
        ["`float`", "p#n", "@media", "p::before", "`width`: calc()", "<script>", "<video>", "negative margins", "`color` uses a variable", "site.css"]
    {
        assert!(w.contains(left_out), "`{left_out}` is not in {w}");
    }
    let all: String = p.s.doc().unwrap().nodes().filter_map(|n| n.kind.text().map(|t| t.characters.clone())).collect();
    assert_eq!(all, "TextMore", "no script ran and no fallback shows");
}

#[test]
fn block_margins_collapse_and_uneven_ones_keep_their_place() {
    let p = Page::html(
        "<body style='margin:10px'><style>h1,p{margin:0;font-size:16px;line-height:20px}</style>
         <h1 id=a style='margin:30px 0 24px'>A</h1><p id=b style='margin:16px 0 10px'>B</p><p id=c>C</p>
         <div id=d style='width:200px;margin:0 auto;height:20px;background:red'></div></body>",
    );
    let (a, b, c, d) = (p.at("a"), p.at("b"), p.at("c"), p.at("d"));
    assert!(close(a.y0, 30.0), "the first margin shows through the page's own: {a:?}");
    assert!(close(b.y0 - a.y1, 24.0) && close(c.y0 - b.y1, 10.0) && close(d.y0, c.y1), "{a:?} {b:?} {c:?} {d:?}");
    assert!(close(d.center().x, 400.0) && close(d.width(), 200.0), "{d:?}");
    // A negative margin takes from the one it meets.
    let p = Page::html("<p id=a style='margin:0 0 16px'>A</p><p id=b style='margin:-5px 0 0'>B</p>");
    assert!(close(p.at("b").y0 - p.at("a").y1, 11.0) && p.left_out().is_empty(), "{}", p.out);
}

#[test]
fn a_full_row_gives_way_at_the_long_text() {
    let long = "words that have to wrap ".repeat(12);
    let p = Page::html(&format!(
        "<div id=row style='display:flex;gap:10px;align-items:center'><b id=label>Label</b><p id=long>{long}</p><span id=end style='margin-left:auto'>End</span></div>"
    ));
    let (row, label, text, end) = (p.at("row"), p.at("label"), p.at("long"), p.at("end"));
    assert!(end.x1 <= row.x1 + 0.6 && text.x1 <= end.x0 && label.x1 <= text.x0, "{label:?} {text:?} {end:?}");
    assert!(!has_fonts() || label.height() < text.height() / 2.0, "the label stays on its line");
    let p = Page::html("<div id=row style='display:flex'><span id=a>Left</span><span id=b style='margin-left:auto'>Right</span></div>");
    assert!(close(p.at("b").x1, 800.0) && close(p.at("a").x0, 0.0));
}

#[test]
fn a_column_as_tall_as_the_view_grows_its_middle() {
    let p = Page::new(json!({"width": 400, "height": 700, "html":
        "<body style='margin:0;min-height:100vh;display:flex;flex-direction:column'><header id=h>Top</header><main id=m style='flex:1'>Middle</main><footer id=f>End</footer></body>"}));
    assert!(close(p.out["height"].as_f64().unwrap(), 700.0) && close(p.at("f").y1, 700.0), "{}", p.out);
    assert!(p.at("m").height() > 500.0);
}

#[test]
fn lists_images_and_inline_boxes() {
    let p = Page::html(&format!(
        "<ol><li id=one>First<li id=two>Second</ol><img id=pic width=60 src='{0}'><p id=line>See <img id=icon src='{0}' style='height:10px'> <span id=badge
          style='background:#000;color:#fff;padding:2px 6px'>New</span> here</p><div id=svg><svg id=s width=48 height=48 viewBox='0 0 24 24' fill=currentColor><path d='M0 0h24v24H0z'/></svg></div>",
        data_uri(20, 10)
    ));
    let t = |n: &str| p.node(n).kind.text().unwrap().clone();
    assert_eq!((t("one").para_list(0).list, t("two").para_list(0).list), (figcraft_doc::ListStyle::Numbered, figcraft_doc::ListStyle::Numbered));
    assert_eq!(t("two").paragraphs[0].start_offset, 1, "the second item counts on");
    assert_eq!((p.node("pic").width, p.node("pic").height), (60.0, 30.0), "the height follows the picture");
    assert!(p.at("badge").x0 > p.at("icon").x1 && p.at("line").contains(p.at("badge").center()));
    assert_eq!((p.node("s").width, p.node("s").height), (48.0, 48.0));
    assert!(p.s.doc().unwrap().subtree(p.id("s")).len() > 1, "the drawing is layers");
}

#[test]
fn files_are_read_beside_the_page_and_only_inside_the_read_roots() {
    let dir = std::env::temp_dir().join(format!("figcraft-html-{}", std::process::id()));
    let (inside, outside) = (dir.join("in"), dir.join("out"));
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(inside.join("my pic.png"), png(8, 4)).unwrap();
    std::fs::write(outside.join("secret.png"), png(8, 4)).unwrap();
    let page = inside.join("page.html");
    std::fs::write(&page, "<div><img id=a src='my%20pic.png'><img id=b src='../out/secret.png'><img id=c src='https://example.com/x.png'><img id=d src='//example.com/x.png'></div>").unwrap();
    let roots = std::sync::Arc::new(crate::file_access::Roots::new(&[inside.to_string_lossy().into_owned()], &[]).unwrap());
    let mut s = Session::new();
    let out = crate::file_access::confined(Some(&roots), || s.execute("node.createFromHtml", &json!({"path": page.to_string_lossy()}))).unwrap();
    let refused =
        crate::file_access::confined(Some(&roots), || s.execute("node.createFromHtml", &json!({"path": outside.join("x.html").to_string_lossy()})));
    let _ = std::fs::remove_dir_all(&dir);
    let image = |name: &str| {
        let n = s.doc().unwrap().node(crate::params::id_of(&out["ids"][name]).unwrap()).unwrap();
        (n.width, n.height)
    };
    assert_eq!(image("a"), (8.0, 4.0));
    let w = out["warnings"].to_string();
    assert!(w.contains("secret.png") && w.contains("https://example.com/x.png") && w.contains("//example.com/x.png"), "{w}");
    assert!(!w.contains("my%20pic"), "{w}");
    assert_ne!(image("b"), (8.0, 4.0), "a placeholder, not the file");
    assert!(refused.is_err());
}

#[test]
fn hostile_input_is_bounded() {
    let mut s = Session::new();
    let before = s.doc().unwrap().nodes().count();
    let mut refused = |html: String| s.execute("node.createFromHtml", &json!({"html": html})).unwrap_err().to_string();
    assert!(refused("<div>".repeat(500)).contains("deep"));
    assert!(refused("<br>".repeat(6_000)).contains("elements"));
    assert!(refused(" ".repeat(20 << 20)).contains("larger"));
    assert_eq!(s.doc().unwrap().nodes().count(), before, "a refused page leaves nothing behind");
    // Variables that double each other, or refer to themselves.
    let mut css = String::from(":root{--a0:x x;--loop:var(--loop)");
    for i in 1..40 {
        css.push_str(&format!(";--a{i}:var(--a{0})var(--a{0})", i - 1));
    }
    let chain = "div ".repeat(16);
    let html = format!("<style>{css}}} p{{color:var(--a39);width:var(--loop)}} {chain}p{{color:red}}</style>{}<p>x", "<div>".repeat(50));
    s.execute("node.createFromHtml", &json!({"html": html})).unwrap();
    for junk in [
        "",
        "<",
        "<style>",
        "<style>{",
        "<style>a{b",
        "<svg",
        "<svg><svg>",
        "<p style='width:",
        "<p style='width:1e999px;margin:-1e300px;font-size:0'>x",
        "</p></div>",
        "<div style='display:grid;grid-template-columns:repeat(99999999,1fr);grid-column:-5/span 0'><p style='grid-column:-9/99999'>a",
        "<style>:nth-child(-9223372036854775808n){} é::é{} a>>b{} >a{} a+{}</style>é",
        "<img><img src><img src='data:,'><img src='data:image/png;base64,%%'>",
    ] {
        let _ = s.execute("node.createFromHtml", &json!({"html": junk}));
    }
}

#[test]
fn selectors_count_as_css_counts_them() {
    let red = |css: &str, html: &str| {
        let p = Page::html(&format!("<style>{css}</style>{html}"));
        p.node("x").fills == vec![figcraft_color::Paint::solid(super::css_color("red").unwrap())]
    };
    assert!(!red("#a#x{color:red}", "<p id=x>x</p>"), "both ids have to match");
    assert!(red("#x#x{color:red} #x.c{color:blue}", "<p id=x class=c>x</p>"), "a repeated id counts twice");
    assert!(!red("p:only-child{color:red} p.item{color:blue}", "<div><p id=x class=item>x</p></div>"), "`:only-child` is one pseudo-class");
    assert!(red(".a\u{a0}b{color:red}", "<p id=x class='a\u{a0}b'>x</p>"), "a no-break space is part of a name");
    assert!(red("div > p + p.c{color:red}", "<div><p>a</p><p id=x class=c>x</p></div>"));
    assert!(!red("div > p + p.c{color:red}", "<div><p id=x class=c>x</p></div>"));
    assert!(red("/*/ p{color:blue} */ p{color:red}", "<p id=x>x</p>"), "`/*/` only opens a comment");
    assert!(red("#x{color:red}", "<p id=x id=y>x</p>"), "the first of two attributes counts");
    let p = Page::html("<p id=x style='color:red;/* a; b:c */background-color:blue'>x</p>");
    assert!(p.left_out().is_empty() && !p.node("x").fills.is_empty(), "{}", p.out);
}

#[test]
fn inline_elements_keep_their_ids_opacity_and_initial_values() {
    let p = Page::html(
        "<p id=p>Hello <em id=word>world</em><span style='opacity:.5'> half <b style='opacity:50%'>less</b></span><i style='visibility:hidden'>gone</i></p>
         <div style='color:red;font-size:40px'><p id=plain style='color:initial;font-size:INITIAL'>X</p></div>
         <p id=mixed>See <a id=link href='https://example.com'><img width=10 src='data:,'></a></p>",
    );
    assert_eq!(p.id("word"), p.id("p"));
    assert!(close(p.at("link").width(), 10.0), "the link's id is its picture's");
    let t = p.node("p").kind.text().unwrap();
    let alpha = |word: &str| {
        let at = t.characters.find(word).unwrap();
        let run = t.runs.iter().find(|r| r.start <= at && at < r.end).unwrap();
        match run.style.fills.as_deref() {
            Some([one]) => match &one.kind {
                PaintKind::Solid { color } => color.a * one.opacity,
                _ => panic!("not a colour"),
            },
            _ => 1.0,
        }
    };
    assert!((alpha("half") - 0.5).abs() < 0.01 && (alpha("less") - 0.25).abs() < 0.01 && alpha("gone") == 0.0, "{:?}", t.runs);
    assert_eq!(p.node("plain").kind.text().unwrap().style.font_size, 16.0);
    assert_eq!(p.node("plain").fills, vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)]);
}

#[test]
fn preformatted_text_and_skipped_elements() {
    let p = Page::html(
        "<pre id=a>\ncode  </pre><pre id=b>one\n</pre><p id=c>plain  </p><template><template></template>Hidden</template><p id=d>Shown</p>",
    );
    let t = |n: &str| p.node(n).kind.text().unwrap().characters.clone();
    assert_eq!((t("a").as_str(), t("b").as_str(), t("c").as_str()), ("code  ", "one", "plain"));
    let all: String = p.s.doc().unwrap().nodes().filter_map(|n| n.kind.text().map(|t| t.characters.clone())).collect();
    assert!(!all.contains("Hidden") && all.contains("Shown"), "{all}");
}

#[test]
fn a_drawing_with_a_colour_of_its_own_is_read() {
    let p = Page::html(
        "<div><svg id=s color=red fill=currentColor FILL=blue width=24 height=24 viewBox='0 0 24 24'><path d='M0 0h24v24H0z'/></svg></div>",
    );
    assert!(p.left_out().is_empty() && p.s.doc().unwrap().subtree(p.id("s")).len() > 1, "{}", p.out);
    let fill = |html: &str| {
        let p = Page::html(html);
        let doc = p.s.doc().unwrap();
        let fills: Vec<_> =
            doc.subtree(p.id("s")).into_iter().filter(|id| *id != p.id("s")).flat_map(|id| doc.node(id).unwrap().fills.clone()).collect();
        match fills.first().map(|f| &f.kind) {
            Some(PaintKind::Solid { color }) => color.to_css_hex().to_lowercase(),
            _ => panic!("no colour in {html}"),
        }
    };
    let drawing = "<svg id=s color=red fill=currentColor width=24 height=24 viewBox='0 0 24 24'><path d='M0 0h24v24H0z'/></svg>";
    let hex = |name: &str| super::css_color(name).unwrap().to_css_hex().to_lowercase();
    assert_eq!(fill(&format!("<div style='color:lime'>{drawing}</div>")), hex("red"), "the attribute, not the inherited colour");
    assert_eq!(fill(&format!("<style>*{{color:blue}}</style><div>{drawing}</div>")), hex("blue"), "any rule, not the attribute");
}

#[test]
fn growing_items_keep_the_width_they_start_from() {
    let row = |a: &str, b: &str| {
        let p = Page::html(&format!(
            "<div style='display:flex;width:600px'><div id=a style='height:9px;{a}'></div><div id=b style='height:9px;{b}'></div></div>"
        ));
        (p.at("a").width(), p.at("b").width())
    };
    let (a, b) = row("width:100px;flex-grow:2", "width:100px;flex-grow:1");
    assert!(close(a, 1100.0 / 3.0) && close(b, 700.0 / 3.0), "{a} {b}");
    let (a, b) = row("width:100px;flex-grow:1", "width:200px;flex-grow:1");
    assert!(close(a, 250.0) && close(b, 350.0), "{a} {b}");
    let (a, b) = row("flex:2", "flex:1");
    assert!(close(a, 400.0) && close(b, 200.0), "{a} {b}");
    let (a, b) = row("width:500px;flex-grow:2", "width:500px;flex-grow:1");
    assert!(close(a, 300.0) && close(b, 300.0), "{a} {b}");
}

#[test]
fn margins_and_percentage_padding_take_from_the_container() {
    let p = Page::html(
        "<div id=box style='position:relative;width:200px;height:100px'><div id=in style='position:absolute;inset:0;margin:5px 10px'><div id=deep style='height:4px'></div></div></div>
         <div style='width:200px'><div id=pad style='padding:10%'><div id=kid style='height:20px'></div></div></div>",
    );
    let (b, i, deep) = (p.at("box"), p.at("in"), p.at("deep"));
    assert!(close(i.x0 - b.x0, 10.0) && close(b.x1 - i.x1, 10.0) && close(i.y0 - b.y0, 5.0) && close(b.y1 - i.y1, 5.0), "{b:?} {i:?}");
    assert!(close(deep.width(), 180.0), "{deep:?}");
    let (pad, kid) = (p.at("pad"), p.at("kid"));
    assert!(close(pad.height(), 60.0) && close(kid.x0 - pad.x0, 20.0) && close(kid.width(), 160.0), "{pad:?} {kid:?}");
    assert!(p.left_out().is_empty(), "{}", p.out);
}

#[test]
fn a_layer_on_another_page_is_selected_there() {
    let mut s = Session::new();
    let first = s.page().unwrap();
    s.execute("page.add", &json!({})).unwrap();
    let second = s.page().unwrap();
    assert_ne!(first, second);
    s.execute("node.createFromHtml", &json!({"html": "<p>x", "parent": first, "select": false})).unwrap();
    assert_eq!(s.page().unwrap(), second);
    let out = s.execute("node.createFromHtml", &json!({"html": "<p>x", "parent": first})).unwrap();
    assert_eq!(s.page().unwrap(), first);
    assert_eq!(s.ds().unwrap().selection, vec![crate::params::id_of(&out["id"]).unwrap()]);
}

#[test]
fn costly_styles_are_bounded() {
    let mut s = Session::new();
    let mut run = |html: String| s.execute("node.createFromHtml", &json!({"html": html}));
    let long = "a".repeat(1 << 20);
    let divs = "<div></div>".repeat(4_900);
    let error = |r: crate::Result<Value>| r.unwrap_err().to_string();
    assert!(error(run(format!("<style>div{{font-family:{long}}}</style>{divs}"))).contains("styles"));
    assert!(error(run(format!("<body style='font-family:{long}'>{divs}"))).contains("styles"), "inherited");
    assert!(error(run(format!("<style>:root{{--a:{long}}} div{{--b:1}}</style>{divs}"))).contains("styles"), "variables");
    let classes = "a ".repeat(100_000);
    assert!(error(run(format!("<style>{}{{color:red}}</style><p class='{classes}z'>x", ".z".repeat(100_000)))).contains("too much work"));
    let nested = format!("{}1px{}", "repeat(1,".repeat(100_000), ")".repeat(100_000));
    for tracks in [nested.as_str(), "repeat(1000000000000,none)", "repeat(1000000000000,)"] {
        let out = run(format!("<div style='display:grid;grid-template-columns:{tracks}'><p>x</p></div>")).unwrap();
        assert!(out["warnings"].to_string().contains("grid-template-columns"), "{out}");
    }
}

#[test]
fn percentage_padding_follows_the_final_width() {
    let row = |first: &str, inside: &str| {
        Page::html(&format!(
            "<div style='display:flex;width:600px'><div id=a style='{first}'>{inside}</div><div style='flex-grow:1;height:9px'></div></div>"
        ))
    };
    let pad = "<div id=pad style='padding:10%'><div id=in style='padding:10%'><div id=kid style='height:20px'></div></div></div>";
    let p = row("width:100px;flex-grow:1", pad);
    let (a, pad_box, kid) = (p.at("a"), p.at("pad"), p.at("kid"));
    assert!(close(a.width(), 350.0) && close(p.at("in").x0 - pad_box.x0, 35.0), "{a:?} {pad_box:?}");
    // 280 px are left inside the outer one, so the inner one takes 28 px a side.
    assert!(close(kid.width(), 224.0) && close(pad_box.height(), 146.0), "{pad_box:?} {kid:?}");
    assert!(p.left_out().is_empty(), "{}", p.out);
    let p = row("width:100px;flex-grow:1", "<div id=pad style='width:50px;height:20px;padding:10%'></div>");
    assert!(close(p.at("pad").width(), 120.0) && close(p.at("pad").height(), 90.0), "the size is the content's: {:?}", p.at("pad"));
    let p = row("width:100px;flex-grow:1", "<div id=pad style='box-sizing:border-box;width:90px;padding:10%'></div>");
    assert!(close(p.at("pad").width(), 90.0), "{:?}", p.at("pad"));
    let p = row("width:100px;flex-grow:1;position:relative", "<div id=pad style='position:absolute;width:50px;height:20px;padding:10%'></div>");
    assert!(close(p.at("pad").width(), 120.0) && close(p.at("pad").height(), 90.0), "{:?}", p.at("pad"));
    let grid =
        "<div style='display:grid;grid-template-columns:1fr 1fr'><div id=pad style='padding:10%'><div id=kid style='height:20px'></div></div></div>";
    let p = row("width:100px;flex-grow:1", grid);
    assert!(close(p.at("pad").width(), 175.0) && close(p.at("kid").width(), 140.0), "{:?} {:?}", p.at("pad"), p.at("kid"));
    let p = row("width:100px;flex-grow:1", &grid.replace("padding:10%", "width:50px;padding:10%"));
    assert!(close(p.at("pad").width(), 85.0), "an item with a width of its own: {:?}", p.at("pad"));
    let p = row("width:100px;flex-grow:1", &grid.replace("padding:10%", "grid-column:span 2;padding:10%"));
    assert!(close(p.at("pad").width(), 350.0) && close(p.at("kid").width(), 280.0), "{:?} {:?}", p.at("pad"), p.at("kid"));
    let wide = |style: &str| {
        Page::html(&format!(
            "<div style='display:grid;width:200px;grid-template-columns:100px 1fr'><div id=pad style='{style}'><div id=kid style='height:10px'></div></div></div>"
        ))
    };
    let p = wide("box-sizing:border-box;min-width:150px;padding:10%");
    assert!(close(p.at("kid").x0 - p.at("pad").x0, 10.0) && close(p.at("pad").height(), 30.0), "wider than its cell: {:?}", p.at("pad"));
    let p = wide("grid-column:2;min-width:150px;padding:60%");
    assert!(close(p.at("pad").width(), 330.0), "padding doesn't count for its own column: {:?}", p.at("pad"));
    // The numbers are a browser's.
    let two = |columns: &str, first: &str, second: &str| {
        let p = Page::html(&format!(
            "<div style='display:grid;width:200px;grid-template-columns:{columns}'><div id=a style='{first}'><div id=ka style='height:10px'></div></div>
             <div id=b style='box-sizing:border-box;{second}'><div id=kb style='height:10px'></div></div></div>"
        ));
        (p.at("ka").x0 - p.at("a").x0, p.at("kb").x0 - p.at("b").x0)
    };
    let (a, b) = two("auto 100px", "box-sizing:border-box;min-width:150px;padding:10%", "");
    assert!(close(a, 15.0) && b == 0.0, "{a} {b}");
    let (a, b) = two("1fr 1fr", "min-width:150px;padding:10%", "padding:10%");
    assert!(close(a, 15.0) && close(b, 5.0), "{a} {b}");
    // Known only once the row is laid out: no warning.
    let p = row("flex:1", "<div id=pad style='padding:10%'><div id=kid style='height:20px'></div></div>");
    assert!(close(p.at("kid").x0 - p.at("pad").x0, p.at("a").width() / 10.0) && p.left_out().is_empty(), "{}", p.out);
    let p = Page::html("<div style='display:flex'><div><div style='padding:10%'><div style='width:9px;height:9px'></div></div></div></div>");
    assert!(p.warnings().contains("percentage `padding`"), "{}", p.out);
}

#[test]
fn auto_columns_are_as_wide_as_their_content() {
    let grid = |columns: &str, a: &str, b: &str| {
        let p = Page::html(&format!(
            "<div style='display:grid;width:300px;gap:20px;grid-template-columns:{columns}'><div id=a>{a}</div><div id=b>{b}</div></div>"
        ));
        assert!(p.left_out().is_empty(), "{}", p.out);
        (p.at("a").width(), p.at("b").x0 - p.at("a").x0, p.at("b").width())
    };
    let part = |w: u32| format!("<div style='width:{w}px;height:10px'></div>");
    let is =
        |got: (f64, f64, f64), a: f64, x: f64, b: f64| assert!(close(got.0, a) && close(got.1, x) && close(got.2, b), "{got:?}, not {a} {x} {b}");
    is(grid("auto 1fr", &part(60), &part(10)), 60.0, 80.0, 220.0);
    is(grid("1fr auto", &part(10), &part(60)), 220.0, 240.0, 60.0);
    // 280 px less 60 and 40: each gets half of what is left.
    is(grid("auto auto", &part(60), &part(40)), 150.0, 170.0, 130.0);
    let sized = |w: u32| format!("<div style='width:{w}px;height:10px'></div>");
    let row = |style: &str, a: &str, b: &str| {
        let p = Page::html(&format!("<div style='display:grid;width:300px;{style}'><div id=a>{a}</div><div id=b>{b}</div></div>"));
        ((p.at("a").width(), p.at("b").x0 - p.at("a").x0, p.at("b").width()), p.left_out())
    };
    let (got, left_out) = row("grid-template-columns:max-content 100px", &sized(60), &sized(100));
    is(got, 60.0, 60.0, 100.0);
    assert!(left_out.is_empty(), "{left_out:?}");
    let (got, left_out) = row("grid-template-columns:auto auto;justify-content:start", &sized(100), &sized(50));
    is(got, 100.0, 100.0, 50.0);
    assert!(left_out.is_empty(), "{left_out:?}");
    let (got, left_out) = row("grid-template-columns:auto auto;justify-content:center", &sized(100), &sized(50));
    is(got, 100.0, 100.0, 50.0);
    assert!(left_out.iter().any(|w| w.contains("justify-content: center")), "{left_out:?}");
    let p = Page::html(
        "<div style='display:grid;width:200px;grid-template-columns:1fr 1fr'><div id=a style='min-width:120px;margin:0 10px;padding:10%'><div id=ka style='height:9px'></div></div>
         <div id=b style='box-sizing:border-box;padding:10%'><div id=kb style='height:9px'></div></div></div>",
    );
    let (a, b) = (p.at("ka").x0 - p.at("a").x0, p.at("kb").x0 - p.at("b").x0);
    assert!(close(a, 14.0) && close(b, 6.0) && close(p.at("a").width(), 148.0), "margins count for the cell: {a} {b}");
    if has_fonts() {
        let nowrap = |text: &str| {
            Page::html(&format!(
                "<div style='display:grid;width:300px;grid-template-columns:auto 1fr'><div id=a style='width:60px;height:9px'></div><div id=b style='white-space:nowrap;text-align:right'>{text}</div></div>"
            ))
        };
        assert!(close(nowrap("short").at("b").width(), 240.0));
        let p = nowrap(&"long ".repeat(40));
        assert!(p.at("b").width() > 300.0 && p.at("b").height() < 40.0, "{:?}", p.at("b"));
        let words = "word ".repeat(80);
        let (a, _, b) = grid("auto 100px", &words, "x");
        assert!(close(a, 180.0) && close(b, 100.0), "text wraps in the room there is: {a} {b}");
    }
}
