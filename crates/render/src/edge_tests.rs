//! What a layer paints is cut by its outline once: a pixel the outline covers in part shows as
//! much of the layer as it covers, however many effects and fills end there.

use figcraft_color::{BlendMode, Color, Paint};
use figcraft_doc::{Blur, Document, Effect, EffectKind, NodeKind, Shadow};

use super::*;

const SIZE: u32 = 64;

/// A five-sided dot (straight edges cover the same however they are drawn) on a flat grey frame, `scale` pixels a unit.
fn dot(blend: BlendMode, fill: Paint, effects: &[EffectKind], scale: f64) -> Pixmap {
    let mut d = Document::new("one edge");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, f64::from(SIZE), f64::from(SIZE)).unwrap();
    d.get_mut(f).unwrap().fills = vec![Paint::solid(grey(0.5))];
    let id = d.create(f, NodeKind::Polygon { count: 5 }, "Dot", 12.3, 12.6, 40.0, 40.0).unwrap();
    let n = d.get_mut(id).unwrap();
    n.blend = blend;
    n.fills = vec![fill];
    n.effects = effects.iter().map(|kind| Effect { kind: kind.clone(), visible: true }).collect();
    render_node(&d, f, scale).unwrap()
}

fn grey(v: f32) -> Color {
    Color::new(v, v, v, 1.0)
}

/// A half-strength black shadow moved far off: as an inner one it covers all of the dot evenly,
/// as a drop shadow it falls out of sight.
fn far() -> Shadow {
    Shadow { color: Color { a: 0.5, ..Color::BLACK }, offset: (100.0, 0.0), radius: 0.0, ..Shadow::default() }
}

fn red(p: &Pixmap) -> Vec<f64> {
    p.data().as_chunks::<4>().0.iter().map(|c| f64::from(c[0])).collect()
}

/// The furthest a pixel of `got` is from its place between the frame's colour and the dot's, as
/// far as the plain black dot covers it; with how many pixels lie on the edge.
fn off(got: &Pixmap, scale: f64) -> (f64, usize) {
    let plain = red(&dot(BlendMode::Normal, Paint::solid(Color::BLACK), &[], scale));
    let got_px = red(got);
    let w = got.width() as usize;
    let (out, within) = (got_px[0], got_px[got_px.len() / 2 + w / 2]);
    let mut edge = 0;
    let mut worst: f64 = 0.0;
    for (g, p) in got_px.iter().zip(&plain) {
        let cover = 1.0 - p / plain[0];
        edge += usize::from(cover > 0.02 && cover < 0.98);
        worst = worst.max((g - (out + (within - out) * cover)).abs());
    }
    (worst, edge)
}

#[test]
fn an_edge_pixel_shows_as_much_of_the_layer_as_the_outline_covers() {
    let light = Paint::solid(grey(0.9));
    let multiply = Paint { blend: BlendMode::Multiply, ..Paint::solid(grey(0.4)) };
    let inner = EffectKind::InnerShadow(far());
    let blur = EffectKind::BackgroundBlur(Blur::uniform(4.0));
    let drop = EffectKind::DropShadow(far());
    let cases: [(&str, &Paint, Vec<EffectKind>); 6] = [
        ("inner shadows", &light, vec![inner.clone(), inner.clone()]),
        ("inner shadows over a drop shadow", &light, vec![drop.clone(), inner.clone(), inner.clone()]),
        ("a fill that blends with a blurred backdrop", &multiply, vec![blur.clone()]),
        ("a fill that blends with a blurred backdrop over a drop shadow", &multiply, vec![drop.clone(), blur.clone()]),
        ("the fill, the backdrop and inner shadows", &multiply, vec![inner.clone(), blur.clone()]),
        ("all of them", &multiply, vec![drop, inner, blur]),
    ];
    for (name, fill, effects) in cases {
        for blend in [BlendMode::PassThrough, BlendMode::Normal] {
            for scale in [1.0, 1.5] {
                let (worst, edge) = off(&dot(blend, fill.clone(), &effects, scale), scale);
                assert!(edge > 60, "{name}: the dot has an edge ({edge} pixels)");
                assert!(worst <= 1.2, "{name} ({blend:?}, {scale}x): an edge pixel is {worst:.1} levels off");
            }
        }
    }
}
