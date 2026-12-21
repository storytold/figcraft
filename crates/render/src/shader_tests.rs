//! Shader effect: a generated pattern between two colours over the layer's pixels, in the layer's
//! own coordinates (stable under pans, moving with the layer), turned by its angle.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, Effect, EffectKind, NodeId, NodeKind, Shader, ShaderPattern};

use super::*;

/// A mid-grey 100 × 100 rectangle at (50, 50) with shader `s`.
fn square(s: Shader) -> (Document, NodeId) {
    let mut d = Document::new("shader");
    let p = d.first_page().unwrap();
    let r = d.create(p, NodeKind::Rectangle, "R", 50.0, 50.0, 100.0, 100.0).unwrap();
    let n = d.get_mut(r).unwrap();
    n.fills = vec![Paint::solid(Color::from_hex("808080").unwrap())];
    n.effects = vec![Effect { kind: EffectKind::Shader(s), visible: true }];
    (d, r)
}

/// Opaque red to opaque blue, so every pixel of the square shows the pattern alone.
fn opaque(pattern: ShaderPattern) -> Shader {
    Shader { pattern, color: Color::from_hex("FF0000").unwrap(), secondary: Color::from_hex("0000FF").unwrap(), ..Shader::default() }
}

/// The page on a transparent 200 × 200 view whose top-left is page `origin`.
fn render_at(d: &Document, id: NodeId, origin: (f64, f64)) -> Pixmap {
    let mut pix = Pixmap::new(200, 200).unwrap();
    render_nodes_into(d, &[id], &View { origin, scale: 1.0, width: 200, height: 200 }, &mut pix);
    pix
}

fn px(p: &Pixmap, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * p.width() + x) * 4) as usize;
    [p.data()[i], p.data()[i + 1], p.data()[i + 2], p.data()[i + 3]]
}

#[test]
fn every_pattern_spans_both_colours_on_the_layer_alone() {
    for pattern in ShaderPattern::ALL {
        let (d, r) = square(opaque(pattern));
        let p = render_at(&d, r, (0.0, 0.0));
        let inside: Vec<[u8; 4]> = (52..148).flat_map(|y| (52..148).map(move |x| (x, y))).map(|(x, y)| px(&p, x, y)).collect();
        // Mostly red somewhere, mostly blue somewhere, and no grey left showing through.
        assert!(inside.iter().any(|c| c[0] > 200 && c[2] < 55), "{pattern:?}: no red");
        assert!(inside.iter().any(|c| c[2] > 200 && c[0] < 55), "{pattern:?}: no blue");
        assert!(inside.iter().all(|c| c[1] < 10 && c[3] == 255), "{pattern:?}: grey shows");
        // Outside the layer stays empty.
        for (x, y) in [(40, 100), (160, 100), (100, 40), (100, 160)] {
            assert_eq!(px(&p, x, y)[3], 0, "{pattern:?} at ({x}, {y})");
        }
    }
}

#[test]
fn the_pattern_moves_with_the_layer_and_stays_put_when_panning() {
    let (mut d, r) = square(opaque(ShaderPattern::Plasma));
    let a = render_at(&d, r, (0.0, 0.0));
    // Panning by whole pixels shows the same pixels, moved.
    let b = render_at(&d, r, (7.0, 3.0));
    for (x, y) in [(60, 60), (90, 75), (130, 131)] {
        assert_eq!(px(&a, x, y), px(&b, x - 7, y - 3), "pan at ({x}, {y})");
    }
    // Moving the layer by a part of a period takes its pattern along.
    d.get_mut(r).unwrap().transform = figcraft_geom::Affine::translate((61.0, 55.0));
    let moved = render_at(&d, r, (0.0, 0.0));
    for (x, y) in [(60, 60), (90, 75), (130, 131)] {
        assert_eq!(px(&a, x, y), px(&moved, x + 11, y + 5), "move at ({x}, {y})");
    }
}

#[test]
fn waves_run_across_the_angle() {
    // At 0° the bands are upright: the colour changes along a row and not down a column; at 90°
    // the other way round.
    let changes = |p: &Pixmap, across: bool| {
        (60..140).filter(|&k| if across { px(p, k, 100) != px(p, k + 1, 100) } else { px(p, 100, k) != px(p, 100, k + 1) }).count()
    };
    let (d, r) = square(opaque(ShaderPattern::Waves));
    let upright = render_at(&d, r, (0.0, 0.0));
    let (d, r) = square(Shader { angle: 90.0, ..opaque(ShaderPattern::Waves) });
    let turned = render_at(&d, r, (0.0, 0.0));
    assert!(changes(&upright, true) > changes(&upright, false), "upright bands");
    assert!(changes(&turned, false) > changes(&turned, true), "turned bands");
}

#[test]
fn a_larger_scale_draws_wider_bands() {
    let bands = |scale: f64| {
        let (d, r) = square(Shader { scale, ..opaque(ShaderPattern::Waves) });
        let p = render_at(&d, r, (0.0, 0.0));
        // Flips between mostly red and mostly blue along a row.
        let red = |x: u32| px(&p, x, 100)[0] > px(&p, x, 100)[2];
        (52..147).filter(|&x| red(x) != red(x + 1)).count()
    };
    assert!(bands(10.0) > bands(40.0), "{} vs {}", bands(10.0), bands(40.0));
}

/// The alpha of every pixel of `with`, against `without`: the largest difference.
fn coverage_change(with: &Pixmap, without: &Pixmap) -> u8 {
    with.data().iter().zip(without.data()).skip(3).step_by(4).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0)
}

#[test]
fn a_translucent_fill_keeps_its_opacity_and_takes_the_pattern() {
    // A 50% fill under an opaque shader, and under a half-transparent one: still 50%.
    for s in [opaque(ShaderPattern::Waves), Shader::default()] {
        let (mut d, r) = square(s.clone());
        d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::from_hex("80808080").unwrap())];
        let with = render_at(&d, r, (0.0, 0.0));
        d.get_mut(r).unwrap().effects.clear();
        let without = render_at(&d, r, (0.0, 0.0));
        assert!(coverage_change(&with, &without) <= 1, "{s:?}: {}", coverage_change(&with, &without));
        assert!((127..=129).contains(&px(&with, 100, 100)[3]), "{:?}", px(&with, 100, 100));
        // And it is recoloured: somewhere more red or blue than the grey's green.
        let tinted = (52..148).any(|x| {
            let c = px(&with, x, 100);
            c[0].max(c[2]) > c[1] + 8
        });
        assert!(tinted, "{s:?}");
    }
}

#[test]
fn antialiased_edges_stay_as_soft() {
    // An ellipse off the pixel grid: its edge pixels are partly covered, and stay so.
    for pattern in ShaderPattern::ALL {
        let mut d = Document::new("shader edge");
        let p = d.first_page().unwrap();
        let kind = NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 };
        let r = d.create(p, kind, "E", 50.3, 50.6, 99.4, 80.2).unwrap();
        let n = d.get_mut(r).unwrap();
        n.fills = vec![Paint::solid(Color::from_hex("808080").unwrap())];
        n.effects = vec![Effect { kind: EffectKind::Shader(opaque(pattern)), visible: true }];
        let with = render_at(&d, r, (0.0, 0.0));
        d.get_mut(r).unwrap().effects.clear();
        let without = render_at(&d, r, (0.0, 0.0));
        let soft = without.data().iter().skip(3).step_by(4).filter(|a| (1..255).contains(*a)).count();
        assert!(soft > 50, "the edge is antialiased: {soft}");
        assert!(coverage_change(&with, &without) <= 1, "{pattern:?}: {}", coverage_change(&with, &without));
    }
}

/// A frame of coloured stripes under a translucent white pane carrying `effects`: (document,
/// frame, pane).
pub(crate) fn pane_over_stripes(effects: Vec<EffectKind>) -> (Document, NodeId, NodeId) {
    let mut d = Document::new("shaded pane");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "F", 0.0, 0.0, 200.0, 160.0).unwrap();
    d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
    for (i, x) in [20.0, 80.0, 140.0].into_iter().enumerate() {
        let s = d.create(f, NodeKind::Rectangle, "Stripe", x, 0.0, 30.0, 160.0).unwrap();
        d.get_mut(s).unwrap().fills = vec![Paint::solid(Color::from_hex(if i % 2 == 0 { "2040E0" } else { "20C060" }).unwrap())];
    }
    let pane = d.create(f, NodeKind::Rectangle, "Pane", 40.0, 30.0, 120.0, 100.0).unwrap();
    let n = d.get_mut(pane).unwrap();
    n.fills = vec![Paint::solid(Color::from_hex("FFFFFF40").unwrap())];
    n.effects = effects.into_iter().map(|kind| Effect { kind, visible: true }).collect();
    (d, f, pane)
}

#[test]
fn over_a_backdrop_effect_the_layer_drawn_alone_matches_the_canvas() {
    // On the canvas a shader recolours the background blur or glass in its layer too. Drawn alone
    // with its backdrop (as exports draw it) and laid over what lies beneath, it looks the same.
    let view = View { origin: (0.0, 0.0), scale: 1.0, width: 200, height: 160 };
    for back in [EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(8.0)), EffectKind::Glass(figcraft_doc::Glass::default())] {
        let (d, f, pane) = pane_over_stripes(vec![back.clone(), EffectKind::Shader(Shader::default())]);
        let mut canvas = Pixmap::new(200, 160).unwrap();
        render_nodes_into(&d, &[f], &view, &mut canvas);
        let mut composed = backdrop::render_beneath(&d, &[f], pane, &view).unwrap();
        let layer = backdrop::render_with_backdrop(&d, &[f], pane, &view, None, false).unwrap();
        crate::paint::composite(&mut composed, (0, 0), &layer, 1.0, figcraft_color::BlendMode::Normal);
        let worst = canvas.data().iter().zip(composed.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        assert!(worst <= 3, "{back:?}: {worst}");
        // The shader shows over the backdrop: the pane differs from the same pane without it.
        let (d, f, _) = pane_over_stripes(vec![back.clone()]);
        let mut plain = Pixmap::new(200, 160).unwrap();
        render_nodes_into(&d, &[f], &view, &mut plain);
        assert_ne!(px(&plain, 100, 80), px(&canvas, 100, 80), "{back:?}");
    }
}

#[test]
fn the_shader_works_within_the_layer_budget() {
    // A tall layer: the shader's scratch memory is counted in the layer budget and is a strip of
    // it, not more copies of the whole layer.
    let mut d = Document::new("tall shader");
    let p = d.first_page().unwrap();
    let r = d.create(p, NodeKind::Rectangle, "R", 10.0, 10.0, 280.0, 1250.0).unwrap();
    // Noise that draws no grains: the layer is isolated with or without the shader.
    let none = Effect { kind: EffectKind::Noise(figcraft_doc::Noise { density: 0.0, ..Default::default() }), visible: true };
    let n = d.get_mut(r).unwrap();
    n.fills = vec![Paint::solid(Color::from_hex("808080").unwrap())];
    n.effects = vec![none.clone()];
    let view = View { origin: (0.0, 0.0), scale: 1.0, width: 300, height: 1300 };
    let draw = |d: &Document| {
        let mut pix = Pixmap::new(300, 1300).unwrap();
        render_nodes_into(d, &[r], &view, &mut pix);
        pix
    };
    let (plain, without) = crate::layer_budget::within(crate::layer_budget::BUDGET, || draw(&d));
    d.get_mut(r).unwrap().effects = vec![none, Effect { kind: EffectKind::Shader(opaque(ShaderPattern::Waves)), visible: true }];
    let (shaded, with) = crate::layer_budget::within(crate::layer_budget::BUDGET, || draw(&d));
    let extra = with - without;
    assert!(extra > 0, "the shader's strips are counted");
    assert!(extra * 4 < without, "strips, not whole copies: {extra} more over {without}");
    // Room for the layer but not the strips: the layer is drawn, without the shader.
    let (tight, _) = crate::layer_budget::within(without, || draw(&d));
    assert_eq!(tight.data(), plain.data());
    // Room for both: drawn as with the whole budget.
    let (enough, peak) = crate::layer_budget::within(with, || draw(&d));
    assert!(peak <= with);
    assert_eq!(enough.data(), shaded.data());
    assert_ne!(shaded.data(), plain.data());
}

#[test]
fn hostile_values_draw_without_crashing() {
    for (scale, angle) in [(f64::NAN, f64::NAN), (f64::INFINITY, 1e308), (0.0, -1e300), (-5.0, 0.0), (1e300, f64::NEG_INFINITY)] {
        for pattern in ShaderPattern::ALL {
            let (d, r) = square(Shader { scale, angle, ..opaque(pattern) });
            let p = render_at(&d, r, (0.0, 0.0));
            assert_eq!(px(&p, 100, 100)[3], 255, "{pattern:?} {scale} {angle}");
        }
    }
    // Clear colours leave the layer as it was.
    let (d, r) = square(Shader { color: Color::TRANSPARENT, secondary: Color::TRANSPARENT, ..Shader::default() });
    assert_eq!(px(&render_at(&d, r, (0.0, 0.0)), 100, 100), [128, 128, 128, 255]);
}

/// The built-in patterns written as shader code.
const BUILT_IN_AS_CODE: [(ShaderPattern, &str); 4] = [
    (ShaderPattern::Waves, "0.5 + 0.5 * sin(tau * x)"),
    (ShaderPattern::Rings, "0.5 + 0.5 * sin(tau * length(x, y))"),
    (ShaderPattern::Swirl, "// Three arms.\n0.5 + 0.5 * sin(tau * (length(x, y) + 3 * atan2(y, x) / tau))"),
    (
        ShaderPattern::Plasma,
        "let r = length(x, y);\n0.5 + 0.125 * (sin(tau * x) + sin(tau * y) + sin(tau * (x + y) * 0.7071067811865476) + sin(tau * r * 0.75))",
    ),
];

fn code(source: &str) -> Shader {
    Shader { source: source.into(), ..opaque(ShaderPattern::Code) }
}

#[test]
fn the_built_in_patterns_written_as_code_draw_the_same() {
    for (scale, angle) in [(32.0, 0.0), (17.5, 30.0)] {
        for (pattern, source) in BUILT_IN_AS_CODE {
            let (d, r) = square(Shader { scale, angle, ..opaque(pattern) });
            let built_in = render_at(&d, r, (0.0, 0.0));
            let (d, r) = square(Shader { scale, angle, ..code(source) });
            let coded = render_at(&d, r, (0.0, 0.0));
            assert!(built_in.data() == coded.data(), "{pattern:?} at {scale}, {angle}°");
        }
    }
}

#[test]
fn code_that_cant_be_drawn_draws_nothing() {
    let (mut d, r) = square(Shader::default());
    d.get_mut(r).unwrap().effects.clear();
    let plain = render_at(&d, r, (0.0, 0.0));
    let past_budget = vec!["sin(x)"; 200].join(" + ");
    for source in ["0.5 + * x", "wobble(x)", "", past_budget.as_str()] {
        let s = code(source);
        assert!(matches!(s.code(), Some(Err(_))), "{source:?}");
        let (d, r) = square(s);
        assert!(render_at(&d, r, (0.0, 0.0)).data() == plain.data(), "{source:?}");
    }
}

#[test]
fn code_that_cant_be_drawn_leaves_a_pass_through_frame_blending_with_its_backdrop() {
    // A multiply layer in a pass-through frame darkens what lies under the frame; an effect would
    // isolate the frame, so it multiplied over nothing. A shader that draws nothing must not.
    use figcraft_color::BlendMode;
    let mut d = Document::new("pass through");
    let p = d.first_page().unwrap();
    let under = d.create(p, NodeKind::Rectangle, "Under", 50.0, 50.0, 100.0, 100.0).unwrap();
    d.get_mut(under).unwrap().fills = vec![Paint::solid(Color::from_hex("FFCC00").unwrap())];
    let f = d.create(p, NodeKind::Frame, "F", 50.0, 50.0, 100.0, 100.0).unwrap();
    let n = d.get_mut(f).unwrap();
    n.fills.clear();
    n.blend = BlendMode::PassThrough;
    let kid = d.create(f, NodeKind::Rectangle, "Multiply", 0.0, 0.0, 100.0, 100.0).unwrap();
    let k = d.get_mut(kid).unwrap();
    k.fills = vec![Paint::solid(Color::from_hex("8080FF").unwrap())];
    k.blend = BlendMode::Multiply;
    let draw = |d: &Document| {
        let mut pix = Pixmap::new(200, 200).unwrap();
        render_nodes_into(d, &[under, f], &View { origin: (0.0, 0.0), scale: 1.0, width: 200, height: 200 }, &mut pix);
        pix.data().to_vec()
    };
    let before = draw(&d);
    d.get_mut(f).unwrap().effects = vec![Effect { kind: EffectKind::Shader(code("0.5 + ")), visible: true }];
    assert!(draw(&d) == before);
}

#[test]
fn code_that_cant_be_drawn_leaves_a_drop_shadow_cast_from_the_outline() {
    let (mut d, r) = square(Shader::default());
    let shadow = Effect::of_type("dropShadow").unwrap();
    d.get_mut(r).unwrap().effects = vec![shadow.clone()];
    assert!(crate::shadow::outline_caster(&d, d.node(r).unwrap()).is_some());
    let before = render_at(&d, r, (0.0, 0.0));
    d.get_mut(r).unwrap().effects = vec![shadow, Effect { kind: EffectKind::Shader(code("0.5 + ")), visible: true }];
    assert!(crate::shadow::outline_caster(&d, d.node(r).unwrap()).is_some(), "still cast from the outline");
    assert!(render_at(&d, r, (0.0, 0.0)).data() == before.data());
}

#[test]
fn parameters_time_and_pointer_change_the_value() {
    let s = Shader { params: vec![figcraft_doc::ShaderParam { name: "k".into(), value: 0.25 }], ..code("fract(k * x + time)") };
    let Some(Ok(p)) = s.code() else { panic!("{:?}", s.code()) };
    let still = shader::Code::new(&p, 0.0, (0.0, 0.0)).value(1.0, 0.0);
    let later = shader::Code::new(&p, 0.5, (0.0, 0.0)).value(1.0, 0.0);
    assert!((still - 0.25).abs() < 1e-9 && (later - 0.75).abs() < 1e-9, "{still} {later}");
    let Ok(p) = figcraft_doc::ShaderProgram::compile("pointer.x - x", &[]) else { panic!() };
    let near = shader::Code::new(&p, 0.0, (0.75, 0.0)).value(0.25, 0.0);
    assert!((near - 0.5).abs() < 1e-9, "{near}");
}

#[test]
fn hostile_code_draws_without_crashing() {
    for source in ["x / 0 + n", "ln(-1) + sqrt(-x)", "pow(1e300, 1e300)", "clamp(x, 1, 0) + smoothstep(1, 1, x)", "x % 0"] {
        let s = Shader { params: vec![figcraft_doc::ShaderParam { name: "n".into(), value: f64::NAN }], ..code(source) };
        let (d, r) = square(s);
        assert_eq!(px(&render_at(&d, r, (0.0, 0.0)), 100, 100)[3], 255, "{source}");
    }
}

#[test]
fn time_moves_a_playing_shader_and_a_still_drawing_holds_it_at_the_start() {
    let (d, r) = square(code("fract(x + time)"));
    let still = render_node(&d, r, 1.0).unwrap();
    assert!(render_node_at(&d, r, 1.0, Live::default()).unwrap().data() == still.data(), "exports draw time 0");
    let later = render_node_at(&d, r, 1.0, Live { time: 0.25, pointer: None }).unwrap();
    assert!(later.data() != still.data(), "a quarter of a second on, the pattern has moved");
    // A shader that doesn't read time stays as it was.
    let (d, r) = square(opaque(ShaderPattern::Plasma));
    assert!(render_node_at(&d, r, 1.0, Live { time: 0.25, pointer: None }).unwrap().data() == render_node(&d, r, 1.0).unwrap().data());
}

#[test]
fn the_pointer_reaches_the_shader_in_its_layers_own_coordinates() {
    // Blue within a quarter period (8 units) of the pointer, red elsewhere.
    let (mut d, r) = square(code("1 - step(0.25, length(x - pointer.x, y - pointer.y))"));
    let blue = |p: &Pixmap, x: u32, y: u32| px(p, x, y)[2] > 200;
    let at = |d: &Document, x: f64, y: f64| render_node_at(d, r, 1.0, Live { time: 0.0, pointer: Some(figcraft_geom::Point::new(x, y)) }).unwrap();
    // The square's top-left is page (50, 50): the pointer at page (70, 130) is (20, 80) in it.
    let followed = at(&d, 70.0, 130.0);
    assert!(blue(&followed, 20, 80) && !blue(&followed, 80, 20), "the shader follows the pointer");
    // Without a pointer it reads the layer's centre.
    let p = render_node(&d, r, 1.0).unwrap();
    assert!(blue(&p, 50, 50) && !blue(&p, 20, 80));
    // Moved with the layer, the pointer at the same place in it draws the same.
    d.get_mut(r).unwrap().transform = figcraft_geom::Affine::translate((300.0, -40.0));
    assert!(at(&d, 320.0, 40.0).data() == followed.data());
}

#[test]
fn a_player_redraws_only_for_the_inputs_a_shown_shader_reads() {
    let reads = |source: &str, visible: bool| {
        let (mut d, r) = square(code(source));
        d.get_mut(r).unwrap().effects[0].visible = visible;
        let page = d.first_page().unwrap();
        shader::reads_live(&d, page)
    };
    assert_eq!(reads("fract(x + time)", true), (true, false));
    assert_eq!(reads("pointer.x - x", true), (false, true));
    assert_eq!(reads("let t = time; t + pointer.y", true), (true, true));
    assert_eq!(reads("x", true), (false, false));
    assert_eq!(reads("fract(x + time)", false), (false, false), "a hidden shader");
    assert_eq!(reads("time +", true), (false, false), "code that can't be drawn");
}

#[test]
fn the_retained_canvas_redraws_when_time_moves_on() {
    let (d, _) = square(code("fract(x + time)"));
    let page = d.first_page().unwrap();
    let doc = std::sync::Arc::new(d);
    let v = View { origin: (0.0, 0.0), scale: 1.0, width: 200, height: 200 };
    let mut retained = Retained::default();
    let at = |retained: &mut Retained, time: f64| {
        let opts = Options { live: Live { time, pointer: None }, ..Options::default() };
        retained.render(&doc, page, &v, &opts).map(|(_, p, _)| p.data().to_vec()).unwrap()
    };
    let still = at(&mut retained, 0.0);
    let later = at(&mut retained, 0.25);
    assert!(later != still);
    assert!(later == at(&mut Retained::default(), 0.25), "as a fresh render draws it");
}

#[test]
fn a_pattern_fills_source_shader_plays_on_with_the_layer_it_fills() {
    let (mut d, src) = square(code("fract(x + time)"));
    let p = d.first_page().unwrap();
    let filled = d.create(p, NodeKind::Rectangle, "Filled", 300.0, 0.0, 100.0, 100.0).unwrap();
    d.get_mut(filled).unwrap().fills = vec![Paint::pattern(src.0)];
    assert_eq!(shader::reads_live(&d, filled), (true, false), "the source's time counts; a cell reads the pointer at its centre");
    let still = render_node(&d, filled, 1.0).unwrap();
    assert!(render_node_at(&d, filled, 1.0, Live { time: 0.25, pointer: None }).unwrap().data() != still.data(), "the cells move on");
}
