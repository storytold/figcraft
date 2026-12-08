//! Web pages opened as designs (`file.openWebPage`, `.html` files): the page's structure and
//! styles become auto layout frames and text, and what is left out is said.

use std::sync::Arc;

use base64::Engine as _;
use figcraft_doc::{Document, LayoutMode, Node, NodeKind, Sizing};
use serde_json::{Value, json};

use crate::Session;

fn open(html: &str, extra: Value) -> (Session, Value) {
    let mut s = Session::new();
    let mut p = json!({"html": html});
    if let (Some(p), Value::Object(e)) = (p.as_object_mut(), extra) {
        p.extend(e);
    }
    let out = s.execute("file.openWebPage", &p).unwrap();
    (s, out)
}

fn named<'a>(doc: &'a Document, name: &str) -> &'a Node {
    doc.nodes().find(|n| n.name == name).unwrap_or_else(|| panic!("no layer {name}"))
}

fn text_of<'a>(doc: &'a Document, chars: &str) -> &'a Node {
    doc.nodes().find(|n| n.kind.text().is_some_and(|t| t.characters == chars)).unwrap_or_else(|| panic!("no text {chars:?}"))
}

fn texts(doc: &Document) -> Vec<String> {
    doc.nodes().filter_map(|n| n.kind.text().map(|t| t.characters.clone())).collect()
}

fn mode(n: &Node) -> Option<LayoutMode> {
    n.layout.as_ref().map(|l| l.mode)
}

#[test]
fn blocks_stack_and_flex_rows_line_up() {
    let page = r#"<!doctype html><html><head><title>Trail club</title>
        <style>
          body { margin: 0 }
          .nav { display: flex; gap: 24px; padding: 16px 32px; background: #102030; justify-content: space-between }
          .nav a { color: white; text-decoration: none }
          .card { padding: 20px; border: 2px solid #ccc; border-radius: 12px; box-shadow: 0 4px 12px rgba(0,0,0,.2) }
        </style></head>
        <body>
          <nav class="nav"><a href="/">Home</a><a href="/trails">Trails</a></nav>
          <main id="content"><h1>Find a trail</h1><p>Pick a <b>route</b> and go.</p>
            <div class="card">A card</div></main>
        </body></html>"#;
    let (s, out) = open(page, json!({}));
    let doc = s.doc().unwrap();
    assert_eq!(doc.name, "Trail club", "the title names the file");
    assert_eq!(out["index"], json!(s.active));
    assert!(out["summary"]["layers"].as_u64().unwrap() >= 6, "{out}");

    // One top-level frame the viewport's width, its content stacked.
    let page_id = doc.current_page.unwrap();
    let top = doc.node(page_id).unwrap().children.clone();
    assert_eq!(top.len(), 1);
    let root = doc.node(top[0]).unwrap();
    assert_eq!(root.width, 1440.0);
    assert_eq!(mode(root), Some(LayoutMode::Vertical));

    let nav = named(doc, "nav.nav");
    assert_eq!(mode(nav), Some(LayoutMode::Horizontal), "a flex container lines its items up");
    assert_eq!(nav.layout.as_ref().unwrap().gap, 24.0);
    assert_eq!(nav.layout.as_ref().unwrap().padding, [16.0, 32.0, 16.0, 32.0]);
    assert!(!nav.fills.is_empty(), "its background carries over");
    assert_eq!(nav.child_layout.sizing_h, Sizing::Fill, "a block fills the page's width");
    assert_eq!(nav.width, root.width, "the bar spans the page");

    let main = named(doc, "main#content");
    let h1 = text_of(doc, "Find a trail");
    let p = text_of(doc, "Pick a route and go.");
    let size = |n: &Node| n.kind.text().unwrap().style_at(0).font_size;
    assert!(size(h1) > size(p), "a heading is set larger than a paragraph");
    assert!(doc.world_bounds(h1.id).unwrap().y0 < doc.world_bounds(p.id).unwrap().y0, "blocks stack in source order");
    assert!(doc.world_bounds(nav.id).unwrap().y1 <= doc.world_bounds(main.id).unwrap().y0 + 0.5, "the bar is above the content");
    // The bold word is a styled range of the paragraph, not a layer of its own.
    let t = p.kind.text().unwrap();
    assert!(t.style_at(7).weight() > t.style_at(0).weight(), "\"route\" is bolder than the words around it");

    let card = named(doc, "div.card");
    assert!(!card.strokes.is_empty() && card.stroke.weight == 2.0);
    assert_eq!(card.corners.radii, [12.0; 4]);
    assert!(!card.effects.is_empty(), "the shadow carries over");
}

#[test]
fn the_cascade_picks_the_winning_declaration() {
    let page = r#"<style>
        p { color: #ff0000 }
        .note { color: #00ff00 }
        #one { color: #0000ff }
        .strong { color: #123456 !important }
        @media (min-width: 1000px) { .wide { display: none } }
        @media (max-width: 600px) { .narrow { display: none } }
        .hover:hover { display: none }
      </style>
      <p class="note">by class</p>
      <p class="note" id="one">by id</p>
      <p id="one" style="color: #ff00ff">inline</p>
      <p class="strong" style="color: #ff00ff">important</p>
      <p class="wide">wide only</p>
      <p class="narrow">narrow only</p>
      <p class="hover">still shown</p>"#;
    let color = |doc: &Document, chars: &str| text_of(doc, chars).fills[0].solid_color().unwrap().to_css_hex();
    let (s, out) = open(page, json!({}));
    let doc = s.doc().unwrap();
    assert_eq!(color(doc, "by class"), "#00FF00");
    assert_eq!(color(doc, "by id"), "#0000FF");
    assert_eq!(color(doc, "inline"), "#FF00FF");
    assert_eq!(color(doc, "important"), "#123456");
    let shown = texts(doc);
    assert!(!shown.contains(&"wide only".to_string()) && shown.contains(&"narrow only".to_string()), "{shown:?}");
    assert!(shown.contains(&"still shown".to_string()), "a :hover rule doesn't apply to a still page");
    assert!(out["warnings"].to_string().contains(":hover"), "{out}");

    // Laid out narrower, the other media query applies.
    let (s, _) = open(page, json!({"width": 500}));
    let shown = texts(s.doc().unwrap());
    assert!(shown.contains(&"wide only".to_string()) && !shown.contains(&"narrow only".to_string()), "{shown:?}");
}

#[test]
fn custom_properties_and_relative_units_resolve() {
    let page = r#"<style>
        :root { --brand: #336699; --space: 1.5rem }
        html { font-size: 20px }
        .box { background: var(--brand); padding: var(--space); width: 50%; font-size: 2em }
      </style><div class="box">Brand</div>"#;
    let (s, _) = open(page, json!({}));
    let doc = s.doc().unwrap();
    let b = named(doc, "div.box");
    assert_eq!(b.fills[0].solid_color().unwrap().to_css_hex(), "#336699");
    assert_eq!(b.layout.as_ref().unwrap().padding[0], 30.0, "rem is of the root's size");
    let root = doc.node(doc.node(doc.current_page.unwrap()).unwrap().children[0]).unwrap();
    assert!(b.width < root.width && b.width > 0.0, "a percentage width is part of its parent's");
    assert_eq!(text_of(doc, "Brand").kind.text().unwrap().style_at(0).font_size, 40.0);
}

#[test]
fn lists_get_markers_and_hidden_things_stay_out() {
    let page = r#"<ul><li>One</li><li>Two</ul><ol start="3"><li>Three<li>Four</ol>
        <script>document.write("<p>added</p>")</script><div hidden>secret</div>
        <p style="display:none">gone</p><template><p>later</p></template>"#;
    let (s, out) = open(page, json!({}));
    let shown = texts(s.doc().unwrap());
    for t in ["• One", "• Two", "3. Three", "4. Four"] {
        assert!(shown.contains(&t.to_string()), "{t}: {shown:?}");
    }
    for gone in ["secret", "gone", "later", "added"] {
        assert!(!shown.iter().any(|t| t.contains(gone)), "{gone}: {shown:?}");
    }
    assert!(out["warnings"].to_string().contains("scripts don't run"), "{out}");
}

#[test]
fn images_become_placeholders_and_inline_svg_vectors() {
    let page = r#"<img src="hero.jpg" alt="Hero" width="320" height="180">
        <svg width="48" height="48" viewBox="0 0 24 24"><path d="M2 2L22 12L2 22C6 16 6 8 2 2z" fill="currentColor"/></svg>"#;
    let (s, out) = open(page, json!({}));
    let doc = s.doc().unwrap();
    let img = named(doc, "img: Hero");
    assert!(matches!(img.kind, NodeKind::Rectangle));
    assert_eq!((img.width, img.height), (320.0, 180.0));
    assert!(out["warnings"].to_string().contains("placeholder"), "{out}");
    let svg = named(doc, "svg");
    assert!(doc.subtree(svg.id).iter().any(|i| matches!(doc.node(*i).unwrap().kind, NodeKind::Vector { .. })), "the SVG's path is a vector");
    assert_eq!((svg.width, svg.height), (48.0, 48.0));
}

#[test]
fn an_html_file_opens_and_imports_as_pages() {
    let page = "<html><head><title>From a file</title></head><body><h2>Hello</h2></body></html>";
    let data = base64::engine::general_purpose::STANDARD.encode(page);
    let mut s = Session::new();
    let out = s.execute("file.open", &json!({"data": data, "name": "landing.html"})).unwrap();
    assert!(out["summary"]["layers"].as_u64().unwrap() >= 2, "{out}");
    assert!(texts(s.doc().unwrap()).contains(&"Hello".to_string()));
    assert!(s.ds().unwrap().path.is_none(), "the HTML file is never saved over");
    let pages = s.doc().unwrap().pages.len();
    s.execute("file.import", &json!({"data": data, "name": "again.htm"})).unwrap();
    assert!(s.doc().unwrap().pages.len() > pages, "imported pages are added");
}

#[test]
fn a_file_reads_the_style_sheets_next_to_it() {
    let dir = std::env::temp_dir().join(format!("figcraft-web-page-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("site.css"), ".hero { background: #ABCDEF; padding: 40px }").unwrap();
    std::fs::write(dir.join("index.html"), r#"<link rel="stylesheet" href="site.css"><section class="hero">Hi</section>"#).unwrap();
    let mut s = Session::new();
    let out = s.execute("file.open", &json!({"path": dir.join("index.html").to_string_lossy()})).unwrap();
    let hero = named(s.doc().unwrap(), "section.hero");
    assert_eq!(hero.fills[0].solid_color().unwrap().to_css_hex(), "#ABCDEF", "{out}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn bad_requests_are_refused() {
    let mut s = Session::new();
    let before = s.docs.len();
    for p in
        [json!({}), json!({"url": "ftp://example.com"}), json!({"html": "<p>x</p>", "url": "https://example.com"}), json!({"html": "x", "width": 5})]
    {
        assert!(s.execute("file.openWebPage", &p).is_err(), "{p}");
    }
    assert_eq!(s.docs.len(), before, "nothing opened");
}

#[test]
fn confined_to_roots_no_page_is_fetched() {
    let dir = std::env::temp_dir().join(format!("figcraft-web-roots-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let roots = Arc::new(crate::file_access::Roots::new(&[], &[dir.to_string_lossy().into_owned()]).unwrap());
    let mut s = Session::new();
    crate::file_access::confined(Some(&roots), || {
        let e = s.execute("file.openWebPage", &json!({"url": "https://example.com"})).unwrap_err();
        assert!(matches!(e, crate::EngineError::Disabled(..)), "{e}");
        // Source passed in needs no network.
        assert!(s.execute("file.openWebPage", &json!({"html": "<p>ok</p>"})).is_ok());
    });
    let _ = std::fs::remove_dir_all(dir);
}

/// Broken and hostile markup opens without a crash, within the layer budget.
#[test]
fn hostile_markup_opens() {
    let deep = "<div>".repeat(5_000) + "deep";
    let many = "<p>x</p>".repeat(8_000);
    let samples = [
        "<",
        "</p></div><p>stray",
        "<div class=\"a",
        "<p a=b c='d' e>t&amp;&#x41;&#65;&bogus;&#xFFFFFFFF;</p>",
        "<style>@media (min-width:{ .a{ color: var(--x, var(--x)) } } .b{</style><b class=b>x",
        "<style>:root{--a: var(--b); --b: var(--a)} p{color: var(--a)}</style><p>loop</p>",
        "<svg><path d='nonsense'/></svg><svg",
        "<table><tr><td>1<td>2<tr><td>3</table>",
        "<p style=\"width: calc(100% - ); border-radius: 50% / 10%; font: ; flex: ;\">odd</p>",
        deep.as_str(),
        many.as_str(),
        "<img width=1e309 height=-5>",
    ];
    for src in samples {
        let mut s = Session::new();
        let out = s.execute("file.openWebPage", &json!({"html": src}));
        let out = out.unwrap_or_else(|e| panic!("{src:.60}: {e}"));
        assert!(out["summary"]["layers"].as_u64().unwrap() <= 5_100, "{src:.60}");
    }
}

#[test]
fn relative_addresses_resolve_against_the_page() {
    let base = "https://example.com/docs/guide/page.html?x=1";
    assert_eq!(crate::web_page::resolve_url(base, "style.css").as_deref(), Some("https://example.com/docs/guide/style.css"));
    assert_eq!(crate::web_page::resolve_url(base, "/a.css").as_deref(), Some("https://example.com/a.css"));
    assert_eq!(crate::web_page::resolve_url(base, "//cdn.example.org/b.css").as_deref(), Some("https://cdn.example.org/b.css"));
    assert_eq!(crate::web_page::resolve_url(base, "data:text/css,p{}"), None);
}

/// A folder for a test's files, relative to the working folder; removed when dropped.
struct RelDir(std::path::PathBuf);

impl RelDir {
    fn new(tag: &str) -> Self {
        let dir = std::path::PathBuf::from(format!("figcraft-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn write(&self, rel: &str, text: &str) {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    fn path(&self, rel: &str) -> String {
        self.0.join(rel).to_string_lossy().into_owned()
    }
}

impl Drop for RelDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fill_hex(n: &Node) -> Option<String> {
    n.fills.first().and_then(|f| f.solid_color()).map(|c| c.to_css_hex())
}

/// A page opened by a relative path reads its style sheets, and their `@import`s, against the
/// folder of the sheet that names them.
#[test]
fn a_relative_path_reads_its_style_sheets_and_their_imports() {
    let dir = RelDir::new("web-relative");
    dir.write("index.html", r#"<link rel="stylesheet" href="css/site.css"><section class="hero">Hi</section><p class="note">Note</p>"#);
    dir.write("css/site.css", "@import \"parts/hero.css\";\n.note { background: #123456 }");
    dir.write("css/parts/hero.css", "@import url('../../more/deep.css'); .hero { background: #ABCDEF }");
    dir.write("more/deep.css", ".hero { padding: 40px }");
    let path = dir.path("index.html");
    assert!(std::path::Path::new(&path).is_relative());
    let mut s = Session::new();
    let out = s.execute("file.open", &json!({"path": path})).unwrap();
    let doc = s.doc().unwrap();
    let hero = named(doc, "section.hero");
    assert_eq!(fill_hex(hero).as_deref(), Some("#ABCDEF"), "{out}");
    assert_eq!(hero.layout.as_ref().map(|l| l.padding[0]), Some(40.0), "a nested import is read against its own sheet");
    assert_eq!(fill_hex(named(doc, "p.note")).as_deref(), Some("#123456"));
    let pages = doc.pages.len();
    s.execute("file.import", &json!({"path": path})).unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.pages.len() > pages);
    let heroes = doc.nodes().filter(|n| n.name == "section.hero" && fill_hex(n).as_deref() == Some("#ABCDEF")).count();
    assert_eq!(heroes, 2, "the import reads them too");
}

/// A page passed as data reads nothing from the disk, even named like a file next to style sheets.
#[test]
fn a_page_given_as_data_reads_no_files() {
    let dir = RelDir::new("web-data");
    dir.write("site.css", ".hero { background: #ABCDEF }");
    let page = r#"<link rel="stylesheet" href="site.css"><section class="hero">Hi</section>"#;
    let data = base64::engine::general_purpose::STANDARD.encode(page);
    let mut s = Session::new();
    let out = s.execute("file.open", &json!({"data": data, "name": dir.path("index.html")})).unwrap();
    assert_eq!(fill_hex(named(s.doc().unwrap(), "section.hero")), None);
    assert!(out.to_string().contains("wasn't read"), "{out}");
    s.execute("file.import", &json!({"data": data, "name": dir.path("index.html")})).unwrap();
    assert!(s.doc().unwrap().nodes().all(|n| fill_hex(n).as_deref() != Some("#ABCDEF")));
}

/// Linked and imported sheets share one budget, import cycles end, and what was left is said.
#[test]
fn style_sheets_beyond_the_budget_are_reported() {
    let dir = RelDir::new("web-budget");
    dir.write("loop.css", "@import 'loop.css'; .a { color: red }");
    dir.write("plain.css", "p { margin: 0 }");
    let folder = || crate::web_page::Origin::Folder(dir.0.clone());
    let opts = crate::web_page::Options::default();
    let page =
        r#"<link rel="stylesheet" href="loop.css">"#.to_string() + &r#"<link rel="stylesheet" href="plain.css">"#.repeat(3) + "<p class=a>x</p>";
    let (doc, warnings) = crate::web_page::from_source(&page, folder(), &opts).unwrap();
    assert!(doc.nodes().count() > 1);
    // The loop reads 9 sheets (8 imports deep) and the links 3 more; the import past the depth is left.
    assert!(warnings.iter().any(|w| w.starts_with("1 style sheet weren't read")), "{warnings:?}");

    let many = r#"<link rel="stylesheet" href="plain.css">"#.repeat(20);
    let (_, warnings) = crate::web_page::from_source(&many, folder(), &opts).unwrap();
    assert!(warnings.iter().any(|w| w.starts_with("4 style sheets weren't read")), "{warnings:?}");
}

/// `background: true` opens the page on a thread of its own; polling the job opens it in the
/// session, and a cancelled job is gone.
#[test]
fn a_page_opens_in_the_background() {
    let mut s = Session::new();
    let before = s.docs.len();
    let started = s.execute("file.openWebPage", &json!({"html": "<h1>Later</h1>", "background": true})).unwrap();
    let job = started["job"].as_u64().unwrap();
    assert_eq!(started["state"], "converting", "{started}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let done = loop {
        let out = s.execute("file.openWebPage", &json!({"job": job})).unwrap();
        if out["state"] == "done" {
            break out;
        }
        assert_eq!(s.docs.len(), before, "nothing opens before the job is done");
        assert!(std::time::Instant::now() < deadline, "the job never finished");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!(done["index"].as_u64(), Some(s.active as u64), "{done}");
    assert!(texts(s.doc().unwrap()).contains(&"Later".to_string()));
    assert!(s.execute("file.openWebPage", &json!({"job": job})).is_err(), "a finished job is gone");

    let other = s.execute("file.openWebPage", &json!({"html": "<p>x</p>".repeat(2_000), "background": true})).unwrap();
    let job = other["job"].as_u64().unwrap();
    let out = s.execute("file.openWebPage", &json!({"job": job, "cancel": true})).unwrap();
    assert_eq!(out["state"], "cancelled");
    assert!(s.execute("file.openWebPage", &json!({"job": job})).is_err());
    assert!(s.execute("file.openWebPage", &json!({"cancel": true})).is_err(), "cancel needs a job");
    assert!(s.execute("file.openWebPage", &json!({"job": "x"})).is_err());
}

/// The page's one top-level frame.
fn root(doc: &Document) -> &Node {
    let page = doc.current_page.unwrap();
    doc.node(doc.node(page).unwrap().children[0]).unwrap()
}

/// A flex or grid body lays the page out as it asks, at the viewport's width.
#[test]
fn the_body_lays_out_as_flex_or_grid() {
    let flex = "<style>body { margin: 0; display: flex; gap: 24px; justify-content: center; align-items: center }
        div { width: 100px; height: 50px; background: #eee }</style><body><div>One</div><div>Two</div><div>Three</div></body>";
    let (s, _) = open(flex, json!({"width": 1000}));
    let doc = s.doc().unwrap();
    let r = root(doc);
    assert_eq!(r.width, 1000.0, "the page keeps the viewport's width");
    let l = r.layout.as_ref().unwrap();
    assert_eq!(l.mode, LayoutMode::Horizontal, "a flex body lines its children up");
    assert_eq!(l.gap, 24.0);
    assert_eq!(l.main_align, figcraft_doc::MainAlign::Center);
    assert_eq!(r.children.len(), 3);
    let xs: Vec<f64> = r.children.iter().map(|&c| doc.world_bounds(c).unwrap().x0).collect();
    assert!(xs[0] < xs[1] && xs[1] < xs[2], "{xs:?}");
    assert!((xs[1] - xs[0] - 124.0).abs() < 0.5, "100 wide, 24 apart: {xs:?}");
    let ys: Vec<f64> = r.children.iter().map(|&c| doc.world_bounds(c).unwrap().y0).collect();
    assert!(ys.iter().all(|y| (*y - ys[0]).abs() < 0.5), "one row: {ys:?}");

    let column = "<style>body { margin: 0; display: flex; flex-direction: column; row-gap: 12px }</style><p>a</p><p>b</p>";
    let (s, _) = open(column, json!({}));
    let l = root(s.doc().unwrap()).layout.clone().unwrap();
    assert_eq!((l.mode, l.gap), (LayoutMode::Vertical, 12.0));

    let grid = "<style>body { margin: 0; display: grid; grid-template-columns: 1fr 1fr 1fr; gap: 10px 20px }</style>
        <div>1</div><div>2</div><div>3</div><div>4</div>";
    let (s, _) = open(grid, json!({}));
    let r = root(s.doc().unwrap());
    let l = r.layout.as_ref().unwrap();
    assert_eq!(l.mode, LayoutMode::Grid, "a grid body keeps its columns");
    assert_eq!(l.grid_columns, 3);
    assert_eq!((l.gap, l.cross_gap), (20.0, 10.0));
    assert_eq!(r.width, 1440.0);
}

/// Each child of a flex container is an item of its own, even plain inline ones, so the gap and
/// alignment space them; in ordinary text they still join the sentence.
#[test]
fn flex_items_stay_separate_layers() {
    let page = r#"<style>body { margin: 0 } nav { display: flex; gap: 30px; width: 600px; justify-content: space-between }</style>
        <nav><a href="https://example.com/a">Alpha</a> <a href="/b">Beta</a> <span>Gamma</span></nav><p>Read <a href="/c">this</a> now.</p>"#;
    let (s, _) = open(page, json!({}));
    let doc = s.doc().unwrap();
    let nav = named(doc, "nav");
    assert_eq!(nav.layout.as_ref().unwrap().main_align, figcraft_doc::MainAlign::SpaceBetween);
    let names: Vec<String> = nav.children.iter().filter_map(|&c| doc.node(c)?.kind.text().map(|t| t.characters.clone())).collect();
    assert_eq!(names, ["Alpha", "Beta", "Gamma"], "three items, not one text");
    let b: Vec<_> = nav.children.iter().map(|&c| doc.world_bounds(c).unwrap()).collect();
    assert!(b[0].x1 <= b[1].x0 && b[1].x1 <= b[2].x0, "side by side");
    assert!((b[0].x0 - doc.world_bounds(nav.id).unwrap().x0).abs() < 0.5, "the first starts at the edge");
    assert!((doc.world_bounds(nav.id).unwrap().x1 - b[2].x1).abs() < 0.5, "space between pushes the last to the end");
    assert!(text_of(doc, "Alpha").kind.text().unwrap().style_at(0).link.is_some(), "the link stays");
    // A link in a sentence is still a styled range of the paragraph.
    text_of(doc, "Read this now.");
}

/// Style sheet and link addresses resolve as browsers do, also against a site's root address
/// with a query or a fragment.
#[test]
fn addresses_resolve_against_root_queries_and_fragments() {
    let r = |base: &str, href: &str| crate::web_page::resolve_url(base, href);
    assert_eq!(r("https://example.com?theme=dark", "site.css").as_deref(), Some("https://example.com/site.css"));
    assert_eq!(r("https://example.com#top", "site.css").as_deref(), Some("https://example.com/site.css"));
    assert_eq!(r("https://example.com/a/b?x=1#y", "../c.css").as_deref(), Some("https://example.com/c.css"));
    assert_eq!(r("https://example.com/a/?x=1", "?y=2").as_deref(), Some("https://example.com/a/?y=2"));
    assert_eq!(r("https://example.com:8443/a/page", "s.css").as_deref(), Some("https://example.com:8443/a/s.css"));
    assert_eq!(r("https://example.com/", "javascript:alert(1)"), None);
    assert_eq!(r("not an address", "s.css"), None);
}

/// What the SVG importer leaves out of an inline SVG is in the warnings too.
#[test]
fn inline_svg_notes_are_reported() {
    let page = r#"<svg width="40" height="40" viewBox="0 0 40 40"><defs><filter id="grain"><feTurbulence baseFrequency="0.5"/></filter></defs>
        <path d="M0 0 L40 0 L20 40 Z" fill="red" filter="url(#grain)"/></svg>"#;
    let (_, out) = open(page, json!({}));
    let warnings = out["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().unwrap().starts_with("inline SVG: filter grain")), "{out}");
}

/// An `@import` with a media query is read only at a viewport it matches.
#[test]
fn conditional_imports_follow_the_viewport() {
    let dir = RelDir::new("web-import-media");
    let page = r#"<style>@import url("mobile.css") screen and (max-width: 600px); @import 'print.css' print; .hero { background: #111111 }</style><section class="hero">Hi</section>"#;
    // `!important`: an imported rule would win over the importing sheet's own.
    dir.write("mobile.css", ".hero { background: #ABCDEF !important }");
    dir.write("print.css", ".hero { padding: 77px !important }");
    let hero_at = |width: f64| {
        let opts = crate::web_page::Options { width, ..Default::default() };
        let (doc, _) = crate::web_page::from_source(page, crate::web_page::Origin::Folder(dir.0.clone()), &opts).unwrap();
        let hero = named(&doc, "section.hero");
        (fill_hex(hero), hero.layout.as_ref().map(|l| l.padding[0]))
    };
    let (desktop, pad) = hero_at(1440.0);
    assert_eq!(desktop.as_deref(), Some("#111111"), "the mobile sheet stays out on a desktop width");
    assert_ne!(pad, Some(77.0), "a print sheet is never read");
    assert_eq!(hero_at(375.0).0.as_deref(), Some("#ABCDEF"), "the mobile sheet applies on a phone width");
}

/// Hidden inline content keeps its place in the line but isn't drawn.
#[test]
fn hidden_inline_text_is_not_drawn() {
    let page = r#"<style>body { margin: 0 } .x { visibility: hidden } nav { display: flex }</style>
        <p>Shown <span class="x">secret</span> text</p><nav><a class="x">Gone</a><a>Here</a></nav>"#;
    let (s, _) = open(page, json!({}));
    let doc = s.doc().unwrap();
    let p = text_of(doc, "Shown secret text");
    assert!(p.visible);
    let t = p.kind.text().unwrap();
    let clear = |i: usize| {
        let fills = t.style_at(i).fills.as_ref().unwrap_or(&p.fills);
        fills.iter().all(|f| f.solid_color().is_none_or(|c| c.a == 0.0))
    };
    assert!(clear(7), "the hidden word is clear");
    assert!(!clear(0), "the words around it show");
    let gone = text_of(doc, "Gone");
    assert!(gone.visible && gone.opacity == 0.0, "a hidden flex item is transparent, still in the layout");
    assert!(text_of(doc, "Here").visible);
    // It keeps its space: the visible item sits where it would if the first one showed.
    let shown = "<style>body { margin: 0 } nav { display: flex }</style><nav><a>Gone</a><a>Here</a></nav>";
    let (s2, _) = open(shown, json!({}));
    let x = |d: &Document| d.world_bounds(text_of(d, "Here").id).unwrap().x0;
    assert!(x(doc) > 0.0);
    assert!((x(doc) - x(s2.doc().unwrap())).abs() < 0.5, "hidden {} vs shown {}", x(doc), x(s2.doc().unwrap()));
}

/// `@import` addresses with layers, `supports()` and nested parentheses keep their media query,
/// and malformed ones (non-ASCII, unclosed) are skipped without a panic.
#[test]
fn import_qualifiers_keep_the_media_query() {
    let dir = RelDir::new("web-import-layer");
    dir.write("mobile.css", ".hero { background: #ABCDEF !important }");
    let fill_at = |page: &str, width: f64| {
        let opts = crate::web_page::Options { width, ..Default::default() };
        let (doc, _) = crate::web_page::from_source(page, crate::web_page::Origin::Folder(dir.0.clone()), &opts).unwrap();
        fill_hex(named(&doc, "section.hero"))
    };
    for import in [
        r#"@import "mobile.css" layer(theme) screen and (max-width: 600px);"#,
        r#"@import url(mobile.css) layer supports(display: grid) (max-width: 600px);"#,
        r#"@import 'mobile.css' supports((display: flex) and (not (display: grid))) screen and (max-width: 600px);"#,
    ] {
        let page = format!("<style>{import} .hero {{ background: #111111 }}</style><section class=\"hero\">Hi</section>");
        assert_eq!(fill_at(&page, 1440.0).as_deref(), Some("#111111"), "desktop: {import}");
        assert_eq!(fill_at(&page, 375.0).as_deref(), Some("#ABCDEF"), "phone: {import}");
    }
    // An unclosed `(` runs to the end of the sheet (as CSS reads it): no styles, and no panic.
    for unclosed in ["@import ü(;", "@import url(é;"] {
        let page = format!("<style>{unclosed} .hero {{ background: #111111 }}</style><section class=\"hero\">Hi</section>");
        assert_eq!(fill_at(&page, 375.0), None, "{unclosed}");
    }
    for bad in ["@import é€😀x;", "@import ü€x screen;", "@import 'é€😀' layer;"] {
        let page = format!("<style>{bad} .hero {{ background: #111111 }}</style><section class=\"hero\">Hi</section>");
        assert_eq!(fill_at(&page, 375.0).as_deref(), Some("#111111"), "{bad}");
    }
}

/// A page whose `html` or `body` is `display: none` shows nothing, and says so.
#[test]
fn a_hidden_document_imports_empty() {
    for page in ["<body style=\"display: none\"><h1>Hidden</h1></body>", "<html style=\"display:none\"><body><h1>Hidden</h1></body></html>"] {
        let (s, out) = open(page, json!({}));
        let doc = s.doc().unwrap();
        assert!(texts(doc).is_empty(), "{page}");
        assert!(root(doc).children.is_empty());
        assert!(out["warnings"].to_string().contains("display: none"), "{out}");
    }
}
