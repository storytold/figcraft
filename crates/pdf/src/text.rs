//! Text: real, selectable text in embedded (subset) fonts, positioned glyph by glyph from the
//! `figcraft_text` layout the renderer uses, with outline fallbacks.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;

use figcraft_doc::{Node, NodeKind};
use figcraft_geom::{Affine, BezPath};
use figcraft_text::fontdb::FontBytes;
use figcraft_text::{Face, Glyph, TextLayout};
use krilla::geom::Point;
use krilla::paint::{Fill, FillRule};
use krilla::surface::Surface;
use krilla::text::{Font, GlyphId, KrillaGlyph};

use figcraft_color::{GradientKind, Paint, PaintKind};

use crate::draw::{Exporter, PaintFrame, PaintSize, above, affine_ok, blend, stroke_rule, to_xf, vector_paint};
use crate::raster::Raster;

/// Glyphs of one face and size on one line, written as one text run.
struct Run {
    face: u32,
    font: Font,
    size: f64,
    x0: f64,
    y0: f64,
    /// The horizontal and vertical scale the run's glyphs are drawn at ([`glyph_scale`]).
    scale: (f64, f64),
    /// (glyph id, x, y, advance, source text range in `text`)
    glyphs: Vec<(u32, f64, f64, f64, Range<usize>)>,
    text: String,
    /// The last glyph's source chars (glyphs of one cluster share their text).
    last_chars: Option<(usize, usize)>,
}

struct GlyphSelection<'a> {
    glyphs: &'a [Glyph],
    /// The line and glyph indices for this style, in layout order.
    indices: &'a [(usize, usize)],
    chars: &'a [char],
}

fn glyphs_by_style(lines: impl Iterator<Item = Range<usize>>, mut styles: impl Iterator<Item = usize>) -> BTreeMap<usize, Vec<(usize, usize)>> {
    let mut by_style: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (line, range) in lines.enumerate() {
        for (i, style) in range.zip(&mut styles) {
            by_style.entry(style).or_default().push((line, i));
        }
    }
    by_style
}

fn selected_lines(indices: &[(usize, usize)]) -> impl Iterator<Item = &[(usize, usize)]> {
    indices.chunk_by(|a, b| a.0 == b.0)
}

/// Draw a text node; `xf` maps its local space to the page.
pub(crate) fn draw_text(ex: &mut Exporter, s: &mut Surface, n: &Node, xf: Affine, inner: &[Raster]) {
    let NodeKind::Text(t) = &n.kind else { return };
    let Some((layout, dy)) = figcraft_text::layout_node(n) else { return };
    let gxf = xf * Affine::translate((0.0, dy));
    if !affine_ok(gxf) {
        return;
    }
    if ex.masking == 0 && ex.tiling == 0 {
        record_links(ex, &layout, gxf);
    }
    let (w, h) = (n.width, n.height);
    let frame = PaintFrame { size: PaintSize { width: w, height: h }, transform: gxf };
    let chars: Vec<char> = t.characters.chars().collect();
    let styles: BTreeSet<usize> = layout.glyphs.iter().map(|g| g.style).chain(layout.decorations.iter().map(|d| d.style)).collect();
    // Every run's fills, then the inner shadows over them, then the strokes on top.
    let mut stroked = Vec::new();
    // Glyphs and decorations are grouped by style in one pass; each style's paths are built (and
    // dropped) inside its own iteration, so only one style's paths are held at a time.
    let mut decoration_of: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, d) in layout.decorations.iter().enumerate() {
        decoration_of.entry(d.style).or_default().push(i);
    }
    let lines = layout.lines.iter().map(|line| line.glyph_start..line.glyph_end);
    let mut glyph_of = glyphs_by_style(lines, layout.glyphs.iter().map(|g| g.style));
    for k in styles {
        let fills = layout.styles.get(k).and_then(|st| st.fills.as_ref()).unwrap_or(&n.fills);
        let mut decorations = BezPath::new();
        for d in decoration_of.remove(&k).unwrap_or_default().into_iter().filter_map(|i| layout.decorations.get(i)) {
            decorations.extend(d.path());
        }
        let mut outlines = BezPath::new();
        let indices = glyph_of.remove(&k).unwrap_or_default();
        for g in indices.iter().filter_map(|&(_, i)| layout.glyphs.get(i)) {
            outlines.extend(g.path());
        }
        outlines.extend(decorations.iter());
        let mut real_text_written = false;
        for p in fills {
            if !p.visible || !above(p.opacity, 0.0) {
                continue;
            }
            let embeddable = matches!(&p.kind, PaintKind::Solid { .. })
                || matches!(&p.kind, PaintKind::Gradient(g) if matches!(g.kind, GradientKind::Linear | GradientKind::Radial));
            // shortcut: text on a path is written as outlines (not selectable); turn each glyph
            // with its own text matrix when selectable path text is asked for.
            if embeddable && !real_text_written && !ex.opts.outline_text && layout.on_path.is_none() {
                // The first fill writes the text itself; the rest paint its outlines on top.
                real_text_written = true;
                let mut rest = glyph_runs(ex, s, GlyphSelection { glyphs: &layout.glyphs, indices: &indices, chars: &chars }, p, frame);
                rest.extend(decorations.iter());
                ex.fill(s, &rest, FillRule::NonZero, p, frame);
            } else {
                ex.fill(s, &outlines, FillRule::NonZero, p, frame);
            }
        }
        if n.has_visible_stroke() {
            stroked.push(outlines);
        }
    }
    ex.place_inner(s, inner);
    // Glyph outlines are closed: inside and outside strokes clip to them, as on the canvas (#615).
    for outlines in &stroked {
        let area = figcraft_render::draw::stroke_area(n, outlines, true);
        for p in &n.strokes {
            ex.fill(s, &area, stroke_rule(n, true), p, frame);
        }
    }
}

/// Note the hyperlinked text of text node `n` (`xf`: its local space → PDF page) without drawing
/// it: text drawn as an image keeps its links.
pub(crate) fn record_text_links(ex: &mut Exporter, n: &Node, xf: Affine) {
    let Some((layout, dy)) = figcraft_text::layout_node(n) else { return };
    let gxf = xf * Affine::translate((0.0, dy));
    if affine_ok(gxf) {
        record_links(ex, &layout, gxf);
    }
}

/// Most hyperlink areas on one page.
const MAX_LINKS: usize = 10_000;

/// Note the hyperlinked text of a layout (`gxf`: layout → PDF page): one area per line and run of
/// glyphs linking to the same URL.
fn record_links(ex: &mut Exporter, layout: &TextLayout, gxf: Affine) {
    for line in &layout.lines {
        let mut run: Option<(&str, f64, f64)> = None;
        let glyphs = layout.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]);
        for g in glyphs.iter().map(Some).chain([None]) {
            let link = g.and_then(|g| {
                // Checked here, not when the annotation is written: every linked line copies
                // the destination, so one oversized link must not be copied at all.
                let url = layout.styles.get(g.style)?.link.as_deref().map(str::trim).filter(|u| !u.is_empty() && u.len() <= crate::MAX_URL)?;
                let (a, b) = (g.x, g.x + g.advance);
                (a.is_finite() && b.is_finite()).then(|| (url, a.min(b), a.max(b)))
            });
            if let (Some(r), Some((url, a, b))) = (run.as_mut(), link)
                && r.0 == url
            {
                r.1 = r.1.min(a);
                r.2 = r.2.max(b);
                continue;
            }
            if let Some((url, x0, x1)) = run.take()
                && ex.links.len() < MAX_LINKS
            {
                let area = gxf.transform_rect_bbox(figcraft_geom::Rect::new(x0, line.top, x1, line.top + line.height));
                ex.links.push((area, url.to_string()));
            }
            run = link;
        }
    }
}

impl Exporter<'_> {
    /// The PDF font of a face (cached; `None` when krilla can't read it).
    fn font(&mut self, face: &Arc<Face>) -> Option<Font> {
        if let Some(f) = self.fonts.get(&face.id) {
            return f.clone();
        }
        let data = match &face.bytes {
            FontBytes::Static(b) => krilla::Data::from(*b),
            FontBytes::Shared(v) => krilla::Data::from(v.clone()),
        };
        let font = Font::new(data, face.index);
        if font.is_none() {
            log::warn!("PDF export: the font {} {} can't be embedded; its text is outlined", face.family, face.style);
        }
        self.fonts.insert(face.id, font.clone());
        font
    }
}

/// Write the selected glyphs as text with fill `p`. The frame maps them to the page.
/// Return the outlines of glyphs that cannot be written as text.
fn glyph_runs(ex: &mut Exporter, s: &mut Surface, selection: GlyphSelection<'_>, p: &Paint, frame: PaintFrame) -> BezPath {
    let GlyphSelection { glyphs, indices, chars } = selection;
    let mut rest = BezPath::new();
    for line in selected_lines(indices) {
        let mut run: Option<Run> = None;
        for g in line.iter().filter_map(|&(_, i)| glyphs.get(i)) {
            // Glyphs at a variable font instance other than the default are outlined (an
            // embedded font draws its default instance).
            let has_source = g.char_end > g.char_start && g.char_end <= chars.len() && g.coords.is_empty();
            // A run's scale would scale its paint too: a gradient, laid out over the whole layer,
            // is drawn on condensed glyphs' outlines instead.
            let scale = glyph_scale(g).filter(|s| *s == (1.0, 1.0) || matches!(p.kind, PaintKind::Solid { .. }));
            let font = match scale {
                Some(_) if has_source && g.size.is_finite() && g.size > 0.0 && g.x.is_finite() && g.y.is_finite() => ex.font(&g.face),
                _ => None,
            };
            let (Some(font), Some(scale)) = (font, scale) else {
                // List markers, ellipses, unembeddable fonts and other warps: outlines.
                rest.extend(g.path());
                continue;
            };
            let continues = run.as_ref().is_some_and(|r| r.face == g.face.id && (r.size - g.size).abs() < 1e-9 && r.scale == scale);
            if !continues {
                if let Some(r) = run.take() {
                    write_run(s, r, p, frame, ex.ink());
                }
                let (x0, y0) = (g.x, g.y);
                run = Some(Run { face: g.face.id, font, size: g.size, x0, y0, scale, glyphs: Vec::new(), text: String::new(), last_chars: None });
            }
            if let Some(r) = run.as_mut() {
                push_glyph(r, g, chars);
            }
        }
        if let Some(r) = run.take() {
            write_run(s, r, p, frame, ex.ink());
        }
    }
    rest
}

/// The horizontal and vertical scale a glyph's warp draws it at about its own origin (a line a
/// stand-in font is condensed to fit its box with; 1 × 1 unwarped). None for any other warp,
/// which only outlines draw.
fn glyph_scale(g: &Glyph) -> Option<(f64, f64)> {
    let [a, b, c, d, e, f] = g.warp.as_coeffs();
    let near = |u: f64, v: f64| (u - v).abs() <= 1e-6 * u.abs().max(v.abs()).max(1.0);
    let about_origin = near(e, g.x * (1.0 - a)) && near(f, g.y * (1.0 - d));
    (b == 0.0 && c == 0.0 && a.is_finite() && d.is_finite() && a > 0.0 && d > 0.0 && about_origin).then_some((a, d))
}

fn push_glyph(r: &mut Run, g: &Glyph, chars: &[char]) {
    let src = (g.char_start, g.char_end);
    let range = match (r.last_chars, r.glyphs.last()) {
        // Another glyph of the same cluster: share its text.
        (Some(last), Some(prev)) if last == src => prev.4.clone(),
        _ => {
            let start = r.text.len();
            r.text.extend(chars.get(g.char_start..g.char_end).unwrap_or(&[]).iter());
            start..r.text.len()
        }
    };
    r.last_chars = Some(src);
    r.glyphs.push((g.gid, g.x, g.y, g.advance, range));
}

fn write_run(s: &mut Surface, r: Run, p: &Paint, frame: PaintFrame, ink: crate::print::Ink) {
    if r.glyphs.is_empty() {
        return;
    }
    let Some((paint, opacity)) = vector_paint(p, frame.size.width, frame.size.height, ink) else { return };
    let size = r.size;
    // A condensed run is written at its glyphs' natural size and scaled about its start, so the
    // text stays selectable and draws as narrow as on the canvas.
    let (sx, sy) = r.scale;
    let (x0, y0) = (r.x0, r.y0);
    let local = |x: f64, y: f64| (x0 + (x - x0) / sx, y0 + (y - y0) / sy);
    let glyphs: Vec<KrillaGlyph> = r
        .glyphs
        .iter()
        .enumerate()
        .map(|(i, (gid, x, y, advance, range))| {
            // Absolute positions: each advance reaches the next glyph's pen position.
            let next = r.glyphs.get(i + 1).map_or(x + advance, |n| n.1);
            let ((lx, ly), (lnext, _)) = (local(*x, *y), local(next, *y));
            KrillaGlyph::new(GlyphId::new(*gid), ((lnext - lx) / size) as f32, 0.0, ((y0 - ly) / size) as f32, 0.0, range.clone(), None)
        })
        .collect();
    let pb = blend(p.blend);
    if let Some(b) = pb {
        s.push_blend_mode(b);
    }
    let squeeze = Affine::translate((x0, y0)) * Affine::scale_non_uniform(sx, sy) * Affine::translate((-x0, -y0));
    s.push_transform(&to_xf(frame.transform * squeeze));
    s.set_stroke(None);
    s.set_fill(Some(Fill { paint, opacity, rule: FillRule::NonZero }));
    s.draw_glyphs(Point::from_xy(r.x0 as f32, r.y0 as f32), &glyphs, r.font, &r.text, size as f32, false);
    s.pop();
    if pb.is_some() {
        s.pop();
    }
}

#[test]
fn styles_visit_only_their_own_lines() {
    for n in [4, 8] {
        let by_style = glyphs_by_style((0..n).map(|i| i..i + 1), 0..n);
        assert_eq!(by_style.values().map(|ids| selected_lines(ids).count()).sum::<usize>(), n);
    }
    let by_style = glyphs_by_style([0..3, 3..3, 3..4].into_iter(), [0, 1, 0, 0].into_iter());
    let mut lines = selected_lines(&by_style[&0]);
    assert_eq!(lines.next(), Some([(0, 0), (0, 2)].as_slice()));
    assert_eq!(lines.next(), Some([(2, 3)].as_slice()));
    assert_eq!(lines.next(), None);
    assert_eq!(selected_lines(&[]).count(), 0);
}
