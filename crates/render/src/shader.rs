//! Shader effect: a generated pattern over the layer's pixels, between two colours.
//!
//! The pattern is a smooth value from 0 to 1 at every point of the layer's own coordinates, worked
//! out from that point alone: it stays put when the canvas pans or renders in pieces, moves, turns
//! and scales with the layer, and every export draws the same pattern.

use figcraft_doc::{Document, EffectKind, MAX_SHADER_STACK, NodeId, Shader, ShaderFn, ShaderInput, ShaderOp, ShaderPattern, ShaderProgram};
use figcraft_geom::{Affine, Point};
use std::f64::consts::TAU;
use tiny_skia::Pixmap;

/// Rows of the layer the shader works on at once: its two scratch strips stay small (16 MiB at
/// most, for the widest layer there is) however tall the layer is.
const BAND_ROWS: u32 = 128;

/// Draw `s`'s pattern over the pixels of `layer` (local → layer pixels `xf`, the layer's box
/// `size` in local units), blended with the shader's blend mode, within the layer's own coverage:
/// each pixel keeps its alpha (a translucent fill stays as translucent, an antialiased edge as
/// soft) and only its colour changes. Left out when the layer budget has no room for its strips.
/// A code shader whose code can't be drawn draws nothing ([`Shader::code`] says why). A code
/// shader reads `time` (seconds) and `pointer` (local units; none reads as the layer's centre).
pub fn shader(layer: &mut Pixmap, s: &Shader, xf: Affine, size: (f64, f64), time: f64, pointer: Option<Point>) {
    let s = s.sanitized();
    if s.color.a <= 0.0 && s.secondary.a <= 0.0 {
        return;
    }
    let program = match s.code() {
        Some(Ok(p)) => Some(p),
        Some(Err(_)) => return,
        None => None,
    };
    // Local units → pattern coordinates: about the layer's centre, turned back by the shader's
    // angle and in periods of the pattern (one period is one unit).
    let (w0, h0) = size;
    let centre = (if w0.is_finite() { w0 / 2.0 } else { 0.0 }, if h0.is_finite() { h0 / 2.0 } else { 0.0 });
    let local = Affine::scale(1.0 / s.scale) * Affine::rotate(-s.angle.to_radians()) * Affine::translate((-centre.0, -centre.1));
    // A value that isn't a number reads as a still drawing does: the start of time, the centre.
    let finite = |v: f64| if v.is_finite() { v } else { 0.0 };
    let pointer = pointer.map_or(Point::ZERO, |p| local * p);
    let mut code = program.as_ref().map(|p| Code::new(p, finite(time), (finite(pointer.x), finite(pointer.y))));
    let mut value_at = |u: f64, v: f64| match &mut code {
        Some(c) => c.value(u, v),
        None => value(s.pattern, u, v),
    };
    // Layer pixels → pattern coordinates.
    let m = local * xf.inverse();
    let coeffs = m.as_coeffs();
    if !coeffs.iter().all(|v| v.is_finite()) {
        return;
    }
    let (w, h) = (layer.width(), layer.height());
    let rows = BAND_ROWS.min(h).max(1);
    // The pattern blends over the layer's colours as if they were opaque, then each pixel goes
    // back to its own coverage (source-atop): drawn straight over it, an opaque pattern would turn
    // a 50% pixel 75% opaque. Both strips count against the layer budget.
    let Some(_held) = crate::layer_budget::Held::take(w, rows, 2) else { return };
    let (Some(mut pattern), Some(mut opaque)) = (Pixmap::new(w, rows), Pixmap::new(w, rows)) else { return };
    let stride = w as usize * 4;
    for y0 in (0..h).step_by(rows as usize) {
        let band = rows.min(h - y0);
        let at = y0 as usize * stride;
        let len = band as usize * stride;
        let Some(src) = layer.data().get(at..at + len) else { return };
        pattern.fill(tiny_skia::Color::TRANSPARENT);
        opaque.fill(tiny_skia::Color::TRANSPARENT);
        paint_band(&s, coeffs, src, w, y0, pattern.data_mut(), &mut value_at);
        for (o, l) in opaque.data_mut().chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            let a = u32::from(l[3]);
            if a == 0 {
                continue;
            }
            let straight = |c: u8| ((u32::from(c) * 255 + a / 2) / a).min(255) as u8;
            o.copy_from_slice(&[straight(l[0]), straight(l[1]), straight(l[2]), 255]);
        }
        crate::paint::composite(&mut opaque, (0, 0), &pattern, 1.0, s.blend);
        let Some(dst) = layer.data_mut().get_mut(at..at + len) else { return };
        for (l, o) in dst.chunks_exact_mut(4).zip(opaque.data().chunks_exact(4)) {
            let a = u32::from(l[3]);
            if a == 0 {
                continue;
            }
            // `o` is opaque: its colour is straight, and goes back premultiplied by the layer's alpha.
            let premul = |c: u8| ((u32::from(c) * a + 127) / 255) as u8;
            l[0] = premul(o[0]);
            l[1] = premul(o[1]);
            l[2] = premul(o[2]);
        }
    }
}

/// Whether a shown code shader on a visible layer of `root`'s subtree reads `time`, and whether
/// one reads `pointer`: what a player must redraw that layer for as time passes or the pointer
/// moves (nothing, when both are false). A pattern fill's source counts for `time` (its cells play
/// it), as deep as patterns nest; not for the pointer, which a cell reads at its centre.
pub fn reads_live(doc: &Document, root: NodeId) -> (bool, bool) {
    reads_live_at(doc, root, 0)
}

fn reads_live_at(doc: &Document, root: NodeId, depth: u32) -> (bool, bool) {
    let (mut time, mut pointer) = (false, false);
    for n in doc.subtree(root).into_iter().filter_map(|id| doc.node(id)).filter(|n| n.visible) {
        if !time && depth < crate::pattern::MAX_DEPTH {
            time = crate::retained::pattern_sources_of(n).any(|src| src != root && reads_live_at(doc, src, depth + 1).0);
        }
        for e in n.effects.iter().filter(|e| e.visible) {
            if let EffectKind::Shader(s) = &e.kind
                && let Some(Ok(p)) = s.code()
            {
                time |= p.reads(ShaderInput::Time);
                pointer |= p.reads(ShaderInput::PointerX) || p.reads(ShaderInput::PointerY);
                if time && pointer {
                    return (true, true);
                }
            }
        }
    }
    (time, pointer)
}

/// The sanitised shader `s`'s pattern (with the colours' own opacity, premultiplied) into `dst`,
/// for the pixels that `src` covers: rows of the layer `w` pixels wide from row `y0`. `m` maps
/// layer pixels to pattern coordinates, where `value_at` gives the pattern's value.
fn paint_band(s: &Shader, m: [f64; 6], src: &[u8], w: u32, y0: u32, dst: &mut [u8], value_at: &mut impl FnMut(f64, f64) -> f64) {
    let [a, b, c, d, e, f] = m;
    let (c1, c2) = (s.color, s.secondary);
    for (i, (px, l)) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)).enumerate() {
        if l[3] == 0 {
            continue;
        }
        let (x, y) = (i as u32 % w, y0 + i as u32 / w);
        let (cx, cy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
        let (u, v) = (a * cx + c * cy + e, b * cx + d * cy + f);
        let t = value_at(u, v) as f32;
        let mix = |p: f32, q: f32| p + (q - p) * t;
        let al = mix(c1.a, c2.a);
        if al <= 0.0 {
            continue;
        }
        let q = |v: f32| (v * al * 255.0).round().clamp(0.0, 255.0) as u8;
        px.copy_from_slice(&[q(mix(c1.r, c2.r)), q(mix(c1.g, c2.g)), q(mix(c1.b, c2.b)), (al * 255.0).round().clamp(0.0, 255.0) as u8]);
    }
}

/// The pattern's value (0–1) at `(u, v)`: a point about the layer's centre, turned by the shader's
/// angle, in periods. A code shader's value comes from [`Code`]; here it is 0.
pub fn value(pattern: ShaderPattern, u: f64, v: f64) -> f64 {
    let wave = |x: f64| 0.5 + 0.5 * (TAU * x).sin();
    let r = u.hypot(v);
    let t = match pattern {
        ShaderPattern::Code => 0.0,
        ShaderPattern::Waves => wave(u),
        ShaderPattern::Rings => wave(r),
        // Three arms, winding one period outwards per turn.
        ShaderPattern::Swirl => wave(r + 3.0 * v.atan2(u) / TAU),
        ShaderPattern::Plasma => {
            let sum = (TAU * u).sin() + (TAU * v).sin() + (TAU * (u + v) * std::f64::consts::FRAC_1_SQRT_2).sin() + (TAU * r * 0.75).sin();
            0.5 + 0.125 * sum
        }
    };
    settle(t)
}

/// A pattern value as drawn: within 0–1, and 0 when it isn't a number.
fn settle(t: f64) -> f64 {
    if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 }
}

/// A checked code shader run at one point after another, with the same `time` and `pointer`.
/// Its steps are bounded when it is checked ([`figcraft_doc::MAX_SHADER_OPS`]), so every point
/// costs at most that many.
pub struct Code<'a> {
    program: &'a ShaderProgram,
    time: f64,
    pointer: (f64, f64),
    stack: Vec<f64>,
    lets: Vec<f64>,
}

impl<'a> Code<'a> {
    pub fn new(program: &'a ShaderProgram, time: f64, pointer: (f64, f64)) -> Self {
        Code { program, time, pointer, stack: Vec::with_capacity(MAX_SHADER_STACK), lets: vec![0.0; program.lets()] }
    }

    /// The value (0–1) at pattern point `(x, y)`.
    pub fn value(&mut self, x: f64, y: f64) -> f64 {
        let stack = &mut self.stack;
        stack.clear();
        for op in self.program.ops() {
            let out = match *op {
                ShaderOp::Const(n) => n,
                ShaderOp::Input(i) => match i {
                    ShaderInput::X => x,
                    ShaderInput::Y => y,
                    ShaderInput::Time => self.time,
                    ShaderInput::PointerX => self.pointer.0,
                    ShaderInput::PointerY => self.pointer.1,
                },
                ShaderOp::Load(k) => self.lets.get(k).copied().unwrap_or(0.0),
                ShaderOp::Store(k) => {
                    let v = pop(stack);
                    if let Some(slot) = self.lets.get_mut(k) {
                        *slot = v;
                    }
                    continue;
                }
                ShaderOp::Neg => -pop(stack),
                ShaderOp::Call(f) => {
                    let mut args = [0.0; 3];
                    for k in (0..f.arity()).rev() {
                        if let Some(a) = args.get_mut(k) {
                            *a = pop(stack);
                        }
                    }
                    call(f, args)
                }
                ShaderOp::Add | ShaderOp::Sub | ShaderOp::Mul | ShaderOp::Div | ShaderOp::Rem => {
                    let (b, a) = (pop(stack), pop(stack));
                    match op {
                        ShaderOp::Add => a + b,
                        ShaderOp::Sub => a - b,
                        ShaderOp::Mul => a * b,
                        ShaderOp::Div => a / b,
                        _ => a - b * (a / b).floor(),
                    }
                }
            };
            stack.push(out);
        }
        settle(pop(stack))
    }
}

/// The top of `stack` (a checked program never runs it dry).
fn pop(stack: &mut Vec<f64>) -> f64 {
    stack.pop().unwrap_or(0.0)
}

/// Function `f` of `[a, b, c]`, its values in the order written (those past its arity unused).
fn call(f: ShaderFn, [a, b, c]: [f64; 3]) -> f64 {
    match f {
        ShaderFn::Sin => a.sin(),
        ShaderFn::Cos => a.cos(),
        ShaderFn::Tan => a.tan(),
        ShaderFn::Asin => a.asin(),
        ShaderFn::Acos => a.acos(),
        ShaderFn::Atan => a.atan(),
        ShaderFn::Atan2 => a.atan2(b),
        ShaderFn::Sqrt => a.sqrt(),
        ShaderFn::Exp => a.exp(),
        ShaderFn::Ln => a.ln(),
        ShaderFn::Pow => a.powf(b),
        ShaderFn::Abs => a.abs(),
        ShaderFn::Sign if a == 0.0 => 0.0,
        ShaderFn::Sign => a.signum(),
        ShaderFn::Floor => a.floor(),
        ShaderFn::Ceil => a.ceil(),
        ShaderFn::Round => a.round(),
        ShaderFn::Fract => a - a.floor(),
        ShaderFn::Min => a.min(b),
        ShaderFn::Max => a.max(b),
        // `f64::clamp` would panic on a range turned round or not a number.
        ShaderFn::Clamp => a.max(b).min(c),
        ShaderFn::Mix => a + (b - a) * c,
        ShaderFn::Step if b < a => 0.0,
        ShaderFn::Step => 1.0,
        ShaderFn::Smoothstep => {
            let t = ((c - a) / (b - a)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        }
        ShaderFn::Length => a.hypot(b),
    }
}
