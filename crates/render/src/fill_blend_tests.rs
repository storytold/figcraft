//! Blend modes of a layer's paints and shadows, against renders of the same synthetic scenes by
//! the reference tool (the expected values are its pixels, within a few levels): a layer in a
//! blend mode of its own (Normal included) is a group, so its fills blend with each other only and
//! then lie over the canvas as one, with or without effects; a pass-through frame's fills blend
//! with what lies under it, shadows or not. A group's drop shadows blend among themselves, a
//! pass-through frame's with the backdrop; inner shadows blend with the fills under them. Plus lighter adds the premultiplied colours and combines the alphas
//! as source-over does.

use figcraft_color::{BlendMode, Color, Paint};
use figcraft_doc::{Document, Effect, EffectKind, NodeId, NodeKind, Shadow};

use super::paint_behaviour_tests::{hex, near, page, px, rect, render, solid_at};
use super::*;

const BACK: &str = "F7F8FC";

fn blended(c: &str, opacity: f32, blend: BlendMode) -> Paint {
    Paint { blend, ..solid_at(c, opacity) }
}

/// The fill stack of the reference tool's glass buttons: black and white at 25%, `#444` at 60%
/// plus lighter, `#F8F8F8` at 20% luminosity.
fn stack() -> Vec<Paint> {
    vec![
        solid_at("000000", 0.25),
        solid_at("FFFFFF", 0.25),
        blended("444444", 0.6, BlendMode::PlusLighter),
        blended("F8F8F8", 0.2, BlendMode::Luminosity),
    ]
}

fn shadow(kind: fn(Shadow) -> EffectKind, c: &str, a: f32, offset: (f64, f64), radius: f64, spread: f64, blend: BlendMode) -> Effect {
    let color = Color { a, ..hex(c) };
    Effect { kind: kind(Shadow { color, offset, radius, spread, blend, ..Shadow::default() }), visible: true }
}

/// A faint drop shadow that only makes the layer carry an effect.
fn faint() -> Effect {
    shadow(EffectKind::DropShadow, "000000", 0.02, (0.0, 8.0), 15.0, 0.0, BlendMode::Normal)
}

/// The backdrop: the page filled `BACK` with a blue stripe on the left.
fn backdrop() -> (Document, NodeId) {
    let (mut d, p) = page();
    rect(&mut d, p, (0.0, 0.0, 200.0, 200.0), vec![Paint::solid(hex(BACK))]);
    rect(&mut d, p, (0.0, 0.0, 40.0, 200.0), vec![Paint::solid(hex("2A7FFF"))]);
    (d, p)
}

/// A 160 × 120 layer at (20, 40) of `kind` with `fills` and `effects` over [`backdrop`].
fn scene(kind: NodeKind, blend: BlendMode, fills: Vec<Paint>, effects: Vec<Effect>) -> Pixmap {
    let (mut d, p) = backdrop();
    let id = d.create(p, kind, "L", 20.0, 40.0, 160.0, 120.0).unwrap();
    let n = d.get_mut(id).unwrap();
    (n.fills, n.effects, n.blend) = (fills, effects, blend);
    render(&d)
}

fn shape(fills: Vec<Paint>, effects: Vec<Effect>) -> Pixmap {
    scene(NodeKind::Rectangle, BlendMode::Normal, fills, effects)
}

#[test]
fn a_shapes_fills_blend_among_themselves_with_or_without_effects() {
    for effects in [vec![], vec![faint()]] {
        let pix = shape(stack(), effects.clone());
        assert!(near(px(&pix, 100, 100), [179, 179, 179], 3), "{:?} with {} effects", px(&pix, 100, 100), effects.len());
        assert!(near(px(&pix, 30, 100), [142, 157, 180], 3), "{:?} over blue", px(&pix, 30, 100));
    }
}

#[test]
fn a_new_layers_blended_fill_reaches_the_layers_under_it() {
    // A cyan Multiply fill on a fresh layer over yellow: pass-through by default, it multiplies to
    // green; set to Normal, the layer is a group of its own and the cyan stays cyan.
    for kind in [NodeKind::Rectangle, NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }, NodeKind::Polygon { count: 6 }] {
        for (layer, want) in [(None, [0, 255, 0]), (Some(BlendMode::Normal), [0, 255, 255])] {
            let (mut d, p) = page();
            rect(&mut d, p, (0.0, 0.0, 200.0, 200.0), vec![Paint::solid(hex("FFFF00"))]);
            let id = d.create(p, kind.clone(), "L", 40.0, 40.0, 120.0, 120.0).unwrap();
            let n = d.get_mut(id).unwrap();
            n.fills = vec![blended("00FFFF", 1.0, BlendMode::Multiply)];
            if let Some(b) = layer {
                n.blend = b;
            }
            let got = px(&render(&d), 100, 100);
            assert!(near(got, want, 2), "{kind:?}, layer {layer:?}: {got:?} want {want:?}");
        }
    }
}

#[test]
fn one_plus_lighter_fill_on_a_shape_is_a_plain_fill() {
    for effects in [vec![], vec![faint()]] {
        let pix = shape(vec![blended("444444", 0.6, BlendMode::PlusLighter)], effects);
        assert!(near(px(&pix, 100, 100), [140, 140, 142], 3), "{:?}", px(&pix, 100, 100));
    }
}

/// The system's plus lighter adds the alphas up too: `#666` at 50% over `#666` at 50% covers all
/// of what is under them, the other way three quarters.
#[test]
fn plus_lighter_adds_alphas_on_a_page_drawn_as_the_system_draws() {
    for (system, want) in [(false, [166, 166, 166]), (true, [102, 102, 102])] {
        let (mut d, p) = page();
        if let NodeKind::Page { system_drawing, background, .. } = &mut d.get_mut(p).unwrap().kind {
            (*system_drawing, *background) = (system, Color::WHITE);
        }
        let mut under = Paint::solid(hex("666666"));
        under.opacity = 0.5;
        let id = d.create(p, NodeKind::Rectangle, "L", 40.0, 40.0, 120.0, 120.0).unwrap();
        let n = d.get_mut(id).unwrap();
        (n.fills, n.blend) = (vec![under, blended("666666", 0.5, BlendMode::PlusLighter)], BlendMode::Normal);
        let got = px(&render(&d), 100, 100);
        assert!(near(got, want, 2), "{system}: {got:?} want {want:?}");
    }
}

/// The system's plus darker adds up what each colour takes away from white, and the alphas:
/// black at 25% over `#B3B3B3` takes a quarter of white away, elsewhere a quarter of the grey left;
/// black at 75% over `#B3B3B3` at 50% covers all of what is under them, elsewhere seven eighths.
#[test]
fn plus_darker_adds_alphas_on_a_page_drawn_as_the_system_draws() {
    let cases = [(("B3B3B3", 1.0), ("000000", 0.25), 134, 115), (("B3B3B3", 0.5), ("000000", 0.75), 54, 26)];
    for ((under, a), (over, b), plain, by_system) in cases {
        for (system, want) in [(false, plain), (true, by_system)] {
            let (mut d, p) = page();
            if let NodeKind::Page { system_drawing, background, .. } = &mut d.get_mut(p).unwrap().kind {
                (*system_drawing, *background) = (system, Color::WHITE);
            }
            let mut under = Paint::solid(hex(under));
            under.opacity = a;
            let id = d.create(p, NodeKind::Rectangle, "L", 40.0, 40.0, 120.0, 120.0).unwrap();
            let n = d.get_mut(id).unwrap();
            (n.fills, n.blend) = (vec![under, blended(over, b, BlendMode::PlusDarker)], BlendMode::Normal);
            let got = px(&render(&d), 100, 100);
            assert!(near(got, [want; 3], 2), "{system}: {got:?} want {want}");
        }
    }
}

#[test]
fn a_pass_through_frames_fills_blend_with_the_backdrop_under_its_shadows() {
    for effects in [vec![], vec![faint()]] {
        let pix = scene(NodeKind::Frame, BlendMode::PassThrough, stack(), effects.clone());
        assert!(near(px(&pix, 100, 100), [245, 245, 247], 3), "{:?} with {} effects", px(&pix, 100, 100), effects.len());
        assert!(near(px(&pix, 30, 100), [153, 191, 249], 3), "{:?} over blue", px(&pix, 30, 100));
    }
}

#[test]
fn drop_shadows_blend_among_themselves_not_with_the_backdrop() {
    let burn = |c, x: f64, spread| shadow(EffectKind::DropShadow, c, 1.0, (x, 0.0), 0.0, spread, BlendMode::PlusDarker);
    let pix = shape(vec![Paint::solid(Color::WHITE)], vec![burn("E8E8E8", 0.0, 4.0), burn("D0D0D0", -6.0, -2.0)]);
    // Both shadows over the blue stripe: `D0 + E8 - FF`, grey; the first alone: its own colour.
    assert!(near(px(&pix, 17, 100), [185, 185, 185], 3), "{:?}", px(&pix, 17, 100));
    assert!(near(px(&pix, 100, 37), [232, 232, 232], 3), "{:?}", px(&pix, 100, 37));
}

/// A clipping frame casting `#A6A6A6` linear-burn shadows (spread 4 all round, a copy 6 to the
/// left): pass-through, the ring above it burns into the backdrop (blue `2A7FFF` → `00 26 A6`,
/// light → its own colour less `59`); in a mode of its own (Normal) the shadows blend among
/// themselves, a grey ring.
#[test]
fn a_pass_through_frames_drop_shadows_blend_with_the_backdrop() {
    let burn = |x: f64, spread| shadow(EffectKind::DropShadow, "A6A6A6", 1.0, (x, 0.0), 0.0, spread, BlendMode::PlusDarker);
    for (blend, blue, light) in [(BlendMode::PassThrough, [0, 38, 166], [158, 159, 163]), (BlendMode::Normal, [166, 166, 166], [166, 166, 166])] {
        let (mut d, p) = backdrop();
        let id = d.create(p, NodeKind::Frame, "L", 20.0, 40.0, 160.0, 120.0).unwrap();
        let n = d.get_mut(id).unwrap();
        (n.fills, n.effects, n.blend, n.clip) = (vec![Paint::solid(Color::WHITE)], vec![burn(0.0, 4.0), burn(-6.0, -2.0)], blend, true);
        let pix = render(&d);
        assert!(near(px(&pix, 30, 37), blue, 3), "{blend:?}: {:?} over blue", px(&pix, 30, 37));
        assert!(near(px(&pix, 100, 37), light, 3), "{blend:?}: {:?} over the light backdrop", px(&pix, 100, 37));
    }
}

#[test]
fn inner_shadows_blend_with_the_fills_under_them() {
    let burn = shadow(EffectKind::InnerShadow, "E6E6E6", 1.0, (0.0, 40.0), 30.0, -10.0, BlendMode::PlusDarker);
    let dodge = shadow(EffectKind::InnerShadow, "282828", 1.0, (0.0, -40.0), 10.0, -10.0, BlendMode::PlusLighter);
    let pix = shape(vec![Paint::solid(hex("808080"))], vec![dodge, burn]);
    // Near the top the burn darkens the grey (`80 + E6 - FF`), near the bottom the dodge lightens it.
    assert!(near(px(&pix, 100, 45), [103, 103, 103], 4), "{:?}", px(&pix, 100, 45));
    assert!(near(px(&pix, 100, 155), [168, 168, 168], 4), "{:?}", px(&pix, 100, 155));
}

/// A pass-through frame inside a pass-through frame: its Multiply fill blends with the backdrop
/// whether or not the frame around it casts shadows (yellow over the light backdrop comes out
/// its yellow, not pure yellow).
#[test]
fn a_nested_pass_through_frames_fills_blend_with_the_backdrop_under_shadows() {
    for effects in [vec![], vec![faint()]] {
        let (mut d, p) = backdrop();
        let outer = d.create(p, NodeKind::Frame, "Outer", 20.0, 40.0, 160.0, 120.0).unwrap();
        let n = d.get_mut(outer).unwrap();
        (n.fills, n.effects, n.blend) = (vec![], effects.clone(), BlendMode::PassThrough);
        let inner = d.create(outer, NodeKind::Frame, "Inner", 0.0, 0.0, 160.0, 120.0).unwrap();
        let n = d.get_mut(inner).unwrap();
        (n.fills, n.blend) = (vec![blended("FFFF00", 1.0, BlendMode::Multiply)], BlendMode::PassThrough);
        let pix = render(&d);
        assert!(near(px(&pix, 100, 100), [247, 248, 0], 3), "{:?} with {} effects", px(&pix, 100, 100), effects.len());
    }
}

/// A pass-through frame with `effects` over [`backdrop`], holding pass-through text whose only ink
/// is a Multiply yellow fill on its run (`base` false) or on its own style, no runs (`base` true).
fn text_in_frame(effects: Vec<Effect>, base: bool) -> Pixmap {
    let (mut d, p) = backdrop();
    let frame = d.create(p, NodeKind::Frame, "Frame", 20.0, 40.0, 160.0, 120.0).unwrap();
    let n = d.get_mut(frame).unwrap();
    (n.fills, n.effects, n.blend) = (vec![], effects, BlendMode::PassThrough);
    let mut td = figcraft_doc::TextData::new("MM");
    td.style.font_size = 72.0;
    let fills = Some(vec![blended("FFFF00", 1.0, BlendMode::Multiply)]);
    if base {
        td.style.fills = fills;
    } else {
        td.runs = vec![figcraft_doc::StyleRun { start: 0, end: 2, style: figcraft_doc::TextStyle { fills, ..td.style.clone() } }];
    }
    let t = d.create(frame, NodeKind::Text(td.into()), "T", 10.0, 10.0, 140.0, 100.0).unwrap();
    d.get_mut(t).unwrap().blend = BlendMode::PassThrough;
    render(&d)
}

/// A pixel covered whole by the text's yellow ink, if a font drew any.
fn text_ink(pix: &Pixmap) -> Option<(u32, u32)> {
    (40..170).flat_map(|x| (50..150).map(move |y| (x, y))).find(|&(x, y)| {
        let c = px(pix, x, y);
        c[2] == 0 && c[0] > 200 && c[1] > 200
    })
}

/// The text's ink over [`BACK`] must come out at the Multiply of its yellow fill with the backdrop,
/// with or without the frame's faint shadow, on a run (`base` false) or its style (`base` true).
fn assert_text_blends_with_the_backdrop(base: bool) {
    figcraft_text::scan_system_fonts();
    let plain = text_in_frame(vec![], base);
    let Some((x, y)) = text_ink(&plain) else {
        assert!(option_env!("CRAFT_FONTS_REQUIRED").is_none(), "the required craft-fonts build must carry a Latin face that draws text");
        eprintln!("no font to draw text with; skipping");
        return;
    };
    for (pix, effects) in [(plain, 0), (text_in_frame(vec![faint()], base), 1)] {
        assert!(near(px(&pix, x, y), [247, 248, 0], 3), "{:?} under the text with {} effects", px(&pix, x, y), effects);
    }
}

/// A text run's Multiply fill in a pass-through frame blends with the backdrop, shadow or not.
#[test]
fn a_text_runs_blend_fill_in_a_shadowed_pass_through_frame_blends_with_the_backdrop() {
    assert_text_blends_with_the_backdrop(false);
}

/// A text layer's own Multiply fill (on its style, no runs) in a pass-through frame blends with the
/// backdrop, shadow or not.
#[test]
fn a_text_layers_blend_fill_in_a_shadowed_pass_through_frame_blends_with_the_backdrop() {
    assert_text_blends_with_the_backdrop(true);
}
