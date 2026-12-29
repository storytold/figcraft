//! Pattern tiles: drawn once per pattern and scale in an import, their layers counted in the
//! import's layer budget.

use base64::Engine as _;
use figcraft_color::{Paint, PaintKind};
use figcraft_doc::{Document, NodeKind};
use figcraft_geom::Affine;

use super::paint::contents;
use super::{Ctx, MAX_HASH_WORK, MAX_NODES, MAX_TILE_PIXELS, children, import_svg_with_notes};

fn svg(defs: &str, body: &str) -> String {
    format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><defs>{defs}</defs>{body}</svg>"##)
}

/// What importing `data` with `spent` layers of the budget already used leaves behind: the tiles
/// drawn, the layers counted and the notes.
fn walk(data: &str, spent: usize) -> (usize, usize, Vec<String>) {
    walk_within(data, spent, 0.0)
}

/// [`walk`] with `pixels` of the tile pixel budget already used too.
fn walk_within(data: &str, spent: usize, pixels: f64) -> (usize, usize, Vec<String>) {
    let tree = usvg::Tree::from_data(data.as_bytes(), &usvg::Options::default()).unwrap();
    let mut d = Document::new("tiles");
    let page = d.first_page().unwrap();
    let frame = d.create(page, NodeKind::Frame, "f", 0.0, 0.0, 100.0, 100.0).unwrap();
    let mut cx = Ctx::new(&mut d);
    cx.count = spent;
    cx.tile_pixels = pixels;
    children(&mut cx, tree.root(), frame, Affine::IDENTITY, 0);
    (cx.tiles.values().flatten().count(), cx.count, cx.notes.into_iter().collect())
}

const DOTS: &str = r##"<pattern id="p" patternUnits="userSpaceOnUse" width="10" height="10"><circle cx="5" cy="5" r="3"/><rect width="2" height="2"/><rect x="8" width="2" height="2"/></pattern>"##;

#[test]
fn a_pattern_used_a_thousand_times_is_drawn_once() {
    let uses: String = (0..1000).map(|i| format!(r#"<rect x="{}" y="{}" width="10" height="10" fill="url(#p)"/>"#, i % 10 * 10, i / 10)).collect();
    let (tiles, count, _) = walk(&svg(DOTS, &uses), 0);
    assert_eq!(tiles, 1);
    // A thousand rectangles and the tile's three layers, once.
    assert_eq!(count, 1003);
    // Another scale is another tile.
    let scaled = format!(r#"{uses}<rect transform="scale(3)" width="10" height="10" fill="url(#p)"/>"#);
    assert_eq!(walk(&svg(DOTS, &scaled), 0).0, 2);
}

/// The image fills of `data`'s layers, and the images they show.
fn fills(data: &str) -> Vec<(Paint, Vec<u8>)> {
    let mut d = Document::new("fills");
    let page = d.first_page().unwrap();
    let f = import_svg_with_notes(&mut d, data.as_bytes(), page, 0.0, 0.0, "x").unwrap().frame;
    let layers: Vec<_> = d.subtree(f).into_iter().filter_map(|id| d.node(id)).filter_map(|n| n.fills.first().cloned()).collect();
    layers
        .into_iter()
        .map(|p| {
            let PaintKind::Image(ip) = &p.kind else { panic!("not an image fill: {p:?}") };
            let bytes = d.images.get(&ip.image).unwrap().bytes().unwrap().to_vec();
            (p, bytes)
        })
        .collect()
}

#[test]
fn a_reused_tile_is_the_tile_a_single_use_draws() {
    let once = fills(&svg(DOTS, r#"<rect width="40" height="40" fill="url(#p)"/>"#));
    let twice = fills(&svg(DOTS, r#"<rect width="40" height="40" fill="url(#p)"/><rect x="50" width="40" height="40" fill="url(#p)"/>"#));
    assert_eq!(once.len(), 1);
    assert_eq!(twice.len(), 2);
    assert!(twice.iter().all(|f| *f == once[0]), "both uses show the single use's tile");
}

#[test]
fn a_nested_pattern_bomb_is_refused_within_the_budget() {
    // Pattern `a` holds 50 layers, each filled with a pattern of its own (a tile each), and each
    // of those holds 50 layers: 2,601 layers from one rectangle (each of `a`'s layers comes with
    // the group carrying its transform).
    // Each inner pattern draws something of its own, or the 50 would share one tile.
    let b = |i: u32| -> String { (0..50).map(|_| format!(r#"<rect width="1" height="{}"/>"#, 1.0 + f64::from(i) / 100.0)).collect() };
    let inner = |i: u32| format!(r#"<pattern id="b{i}" patternUnits="userSpaceOnUse" width="4" height="4">{}</pattern>"#, b(i));
    let bs: String = (1..=50).map(inner).collect();
    let a: String = (1..=50).map(|i| format!(r#"<rect transform="scale(1.{i:02})" width="1" height="1" fill="url(#b{i})"/>"#)).collect();
    let defs = format!(r#"{bs}<pattern id="a" patternUnits="userSpaceOnUse" width="4" height="4">{a}</pattern>"#);
    let data = svg(&defs, r#"<rect width="40" height="40" fill="url(#a)"/>"#);
    // Every tile's layers count.
    assert_eq!(walk(&data, 0).1, 2601);
    // With 500 layers left the tiles stop there.
    let (_, count, notes) = walk(&data, MAX_NODES - 500);
    assert!(count <= MAX_NODES, "{count}");
    assert!(notes.iter().any(|n| n.contains("the rest was left out")), "{notes:?}");
    // With room for `a`'s 8x8 tile only, the tiles inside it are left out.
    let (tiles, count, notes) = walk_within(&data, 0, MAX_TILE_PIXELS - 64.0);
    assert_eq!((tiles, count), (1, 101));
    assert!(notes.iter().any(|n| n.contains("more tile images")), "{notes:?}");
}

#[test]
fn shapes_of_slightly_different_scales_share_tiles() {
    // Scales 1.00 to 2.99: tiles at 2, 4 and 8 pixels to the unit, not 200 tiles.
    let rect = |i: u32| format!(r#"<rect transform="scale({})" width="10" height="10" fill="url(#p)"/>"#, 1.0 + f64::from(i) / 100.0);
    let uses: String = (0..200).map(rect).collect();
    let (tiles, _, _) = walk(&svg(DOTS, &uses), 0);
    assert!((1..=3).contains(&tiles), "{tiles}");
}

#[test]
fn uses_of_a_default_unit_pattern_with_equal_bounds_share_a_tile() {
    // No `patternUnits`: the pattern is in `objectBoundingBox` units, one object per use.
    let defs = r##"<pattern id="p" width="0.5" height="0.5"><circle cx="0.25" cy="0.25" r="0.2"/></pattern>"##;
    let uses: String = (0..20).map(|i| format!(r#"<rect x="{}" y="0" width="10" height="10" fill="url(#p)"/>"#, i * 12)).collect();
    let data = svg(defs, &uses);
    let (tiles, _, notes) = walk(&data, 0);
    assert_eq!(tiles, 1);
    assert!(notes.is_empty(), "{notes:?}");
    // Each shape keeps its fill.
    assert!(fills(&data).len() >= 20);
    // Another size is another tile.
    let wider = format!(r#"{uses}<rect y="20" width="30" height="10" fill="url(#p)"/>"#);
    assert_eq!(walk(&svg(defs, &wider), 0).0, 2);
}

#[test]
fn tiles_stop_at_the_pixel_budget() {
    let data = svg(DOTS, r#"<rect width="40" height="40" fill="url(#p)"/>"#);
    assert_eq!(walk_within(&data, 0, MAX_TILE_PIXELS - 400.0).0, 1);
    let (tiles, _, notes) = walk_within(&data, 0, MAX_TILE_PIXELS - 399.0);
    assert_eq!(tiles, 0);
    assert!(notes.iter().any(|n| n.contains("more tile images")), "{notes:?}");
}

#[test]
fn patterns_holding_different_images_of_one_size_keep_their_own_tiles() {
    // An image's pixels aren't hashed, so such patterns are told apart by their address.
    let image = |colour: &str| {
        let inner = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="{colour}"/></svg>"#);
        format!(r#"<image width="10" height="10" href="data:image/svg+xml;base64,{}"/>"#, base64::engine::general_purpose::STANDARD.encode(inner))
    };
    let pattern = |id: &str, colour: &str| {
        format!(r#"<pattern id="{id}" patternUnits="userSpaceOnUse" width="10" height="10">{}<rect width="2" height="2"/></pattern>"#, image(colour))
    };
    let defs = format!("{}{}", pattern("a", "#ff0000"), pattern("b", "#0000ff"));
    let body = r##"<rect width="40" height="40" fill="url(#a)"/><rect x="50" width="40" height="40" fill="url(#b)"/>"##;
    let (tiles, _, _) = walk(&svg(&defs, body), 0);
    assert_eq!(tiles, 2);
}

#[test]
fn uses_of_a_default_unit_pattern_holding_a_gradient_share_a_tile() {
    // Both the pattern and its gradient are in bounding-box units: usvg gives each use its own copy
    // of the gradient, under an id of its own.
    let stops = |colour: &str| format!(r##"<stop offset="0" stop-color="{colour}"/><stop offset="1" stop-color="#ffffff"/>"##);
    let gradient = |id: &str, colour: &str| format!(r#"<linearGradient id="{id}">{}</linearGradient>"#, stops(colour));
    let pattern =
        |id: &str, paint: &str| format!(r#"<pattern id="{id}" width="0.5" height="0.5"><rect width="4" height="4" fill="url(#{paint})"/></pattern>"#);
    let (red, blue) = (gradient("g", "#ff0000"), gradient("h", "#0000ff"));
    let defs = format!("{red}{blue}{}{}", pattern("p", "g"), pattern("q", "h"));
    let uses: String = (0..5).map(|i| format!(r#"<rect x="{}" width="10" height="10" fill="url(#p)"/>"#, i * 12)).collect();
    assert_eq!(walk(&svg(&defs, &uses), 0).0, 1);
    // Another gradient is another tile.
    let other = format!(r#"{uses}<rect y="20" width="10" height="10" fill="url(#q)"/>"#);
    assert_eq!(walk(&svg(&defs, &other), 0).0, 2);
}

#[test]
fn hashing_nested_patterns_stops_at_its_budget() {
    // Each pattern fills two shapes with the one before: in full the chain is 2^12 copies.
    let open = |i: u32| format!(r#"<pattern id="p{i}" patternUnits="userSpaceOnUse" width="4" height="4">"#);
    let mut defs = format!(r#"{}<rect width="1" height="1"/></pattern>"#, open(0));
    for i in 1..=12 {
        let fill = format!(r#"width="1" height="1" fill="url(#p{})""#, i - 1);
        defs += &format!(r#"{}<rect {fill}/><rect x="2" {fill}/></pattern>"#, open(i));
    }
    let data = svg(&defs, r#"<rect width="40" height="40" fill="url(#p12)"/>"#);
    let tree = usvg::Tree::from_data(data.as_bytes(), &usvg::Options::default()).unwrap();
    let pat = tree.patterns().iter().find(|p| p.id() == "p12").unwrap();
    let address = std::ptr::from_ref::<usvg::Pattern>(pat).addr() as u64;
    let mut work = 1000;
    assert_eq!(contents(pat, &mut work), address, "past the budget the pattern is named by itself");
    assert!(work < 1000, "{work}");
    let mut work = MAX_HASH_WORK;
    assert_ne!(contents(pat, &mut work), address);
    assert!(MAX_HASH_WORK - work > 4096, "each use of a nested pattern is counted: {work}");
    // It still imports, and says what it left out.
    let (tiles, _, notes) = walk(&data, 0);
    assert!(tiles >= 1);
    assert!(notes.iter().any(|n| n.contains("nested too deeply")), "{notes:?}");
}

#[test]
fn a_tile_of_fractional_size_still_repeats_after_its_scale_is_rounded() {
    // At 3 pixels to the unit the tile is 2 x 4 pixels, at the rounded 4 it would be 3 x 5: not
    // the same factor on both axes.
    let defs = r##"<pattern id="p" patternUnits="userSpaceOnUse" width="0.625" height="1.25"><rect width="0.625" height="1.25"/></pattern>"##;
    let (fills, notes) = {
        let data = svg(defs, r##"<rect transform="scale(1.5)" width="10" height="10" fill="url(#p)"/>"##);
        let mut d = Document::new("fractional");
        let page = d.first_page().unwrap();
        let imported = import_svg_with_notes(&mut d, data.as_bytes(), page, 0.0, 0.0, "x").unwrap();
        (fills(&data).len(), imported.notes)
    };
    assert_eq!(fills, 1);
    assert!(notes.iter().all(|n| !n.contains("left out")), "{notes:?}");
}

#[test]
fn a_tile_stretched_on_one_axis_keeps_the_scale_that_lets_it_repeat() {
    // At the exact scale the 3 x 4 pixel tile is placed with one factor on both axes; at the
    // rounded scale the 4 x 6 tile would not be.
    let open = r#"<pattern id="p" patternUnits="userSpaceOnUse" width="1" height="1.5" patternTransform="scale(1.125 1)">"#;
    let defs = format!(r#"{open}<rect width="1" height="1.5"/></pattern>"#);
    let data = svg(&defs, r##"<rect width="10" height="10" fill="url(#p)"/>"##);
    assert_eq!(fills(&data).len(), 1);
    let (_, _, notes) = walk(&data, 0);
    assert!(notes.iter().all(|n| !n.contains("left out")), "{notes:?}");
}

#[test]
fn a_filled_tile_of_fractional_size_repeats_without_seams() {
    // At the rounded-up scale of 4 the tile is 2.5 pixels a side, in an image of 3.
    let defs = r##"<pattern id="p" patternUnits="userSpaceOnUse" width="0.625" height="0.625"><rect width="0.625" height="0.625"/></pattern>"##;
    let data = svg(defs, r##"<rect transform="scale(1.59)" width="40" height="40" fill="url(#p)"/>"##);
    let mut d = Document::new("seams");
    let page = d.first_page().unwrap();
    let frame = import_svg_with_notes(&mut d, data.as_bytes(), page, 0.0, 0.0, "x").unwrap().frame;
    let view = figcraft_render::View { origin: (0.0, 0.0), scale: 4.0, width: 200, height: 200 };
    let mut pix = figcraft_render::Pixmap::new(200, 200).unwrap();
    figcraft_render::render_nodes_into(&d, &[frame], &view, &mut pix);
    // Well inside the filled shape, across some fifty repeats each way.
    let clear = (8..192).flat_map(|y| (8..192).map(move |x| (x, y))).find(|&(x, y)| pix.pixel(x, y).is_none_or(|p| p.alpha() < 250));
    assert_eq!(clear, None, "a see-through pixel between tiles");
}
