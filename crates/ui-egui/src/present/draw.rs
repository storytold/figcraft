use super::actions::texture_scale;
use super::layout::{Layout, Place, hotspots};
use super::transition::{smart_interpolate, transition_frames};
use super::{
    Affine, Color32, CornerRadius, Document, FLASH_SECS, NodeId, OverlayState, Pos2, Presenter, Rect, Stroke, StrokeKind, Transition, Vec2, pos2,
    vec2,
};

pub(super) fn draw(p: &mut Presenter, painter: &egui::Painter, ctx: &egui::Context, l: &Layout, now: f64) {
    let ppp = f64::from(ctx.pixels_per_point());
    let px = l.scale * ppp;
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    p.pointers = ctx
        .input(|i| i.pointer.hover_pos())
        .map(|q| std::iter::once((p.current, l.place.page(q))).chain(l.overlays.iter().map(|(id, place, _)| (*id, place.page(q)))).collect())
        .unwrap_or_default();
    // While Smart Animate plays every frame is rendered from both screens, so the screen it lands
    // on is only rendered once it is shown: rendered up front, it would hold up the transition's
    // first frames.
    let smart = p.anim.as_ref().is_some_and(|a| matches!(a.transition, Transition::SmartAnimate) && (now - a.start) / a.dur.max(1e-3) < 1.0);
    let to_tex = if smart { None } else { p.texture(ctx, &l.disp, p.current, px, now) };
    // Transition progress.
    let mut drawn = false;
    if let Some(a) = &p.anim {
        let raw = ((now - a.start) / a.dur.max(1e-3)).clamp(0.0, 1.0);
        if raw >= 1.0 {
            p.anim = None;
            p.anim_patch = None;
        } else {
            ctx.request_repaint();
            let e = a.easing.eval(raw);
            let from_place = a.from_doc.world_bounds(a.from_frame).map(|fb| Place::centered(fb, l.screen.center(), l.scale));
            if matches!(a.transition, Transition::SmartAnimate) {
                drawn = smart_frame(p, painter, ctx, l, e, now);
            } else if let (Some(ft), Some(to), Some(fp)) = (&a.from_tex, &to_tex, from_place) {
                let f = transition_frames(a.transition, e as f32);
                let from_rect = fp.rect(ft.bounds);
                let from_frame_rect = a.from_doc.world_bounds(a.from_frame).map(|b| fp.rect(b)).unwrap_or(from_rect);
                let to_rect = l.place.rect(to.bounds);
                let off = |r: Rect, o: (f32, f32)| vec2(r.width() * o.0, r.height() * o.1);
                // Without a device a dissolve shows both frames whole; on one, the screen clips.
                let dissolve_both = l.device.is_none() && matches!(a.transition, Transition::Dissolve);
                let clip = painter.with_clip_rect(if dissolve_both { l.screen.union(from_frame_rect) } else { l.screen });
                let from_rect = from_rect.translate(off(from_frame_rect, f.from_off));
                let to_rect = to_rect.translate(off(l.screen, f.to_off));
                let tint = Color32::WHITE.gamma_multiply(f.to_alpha);
                let visible = clip.clip_rect().intersect(to_rect);
                if tint.a() > 0 && visible.is_positive() && !(f.from_on_top && from_rect.contains_rect(visible)) {
                    p.visible_frame = Some(p.current);
                }
                let draw_from = |p: &egui::Painter| {
                    if f.from_alpha > 0.0 {
                        p.image(ft.tex.id(), from_rect, uv, Color32::WHITE.gamma_multiply(f.from_alpha));
                    }
                };
                let draw_to = |p: &egui::Painter| {
                    p.image(to.tex.id(), to_rect, uv, tint);
                };
                if f.from_on_top {
                    draw_to(&clip);
                    draw_from(&clip);
                } else {
                    draw_from(&clip);
                    draw_to(&clip);
                }
                drawn = true;
            }
        }
    }
    // A Smart Animate that couldn't render its frame shows the screen it lands on.
    let to_tex = if !drawn && smart { p.texture(ctx, &l.disp, p.current, px, now) } else { to_tex };
    if !drawn && let Some(to) = &to_tex {
        let on_clip = painter.with_clip_rect(l.clip);
        // A frame too big for one texture at device scale is drawn from a smaller one: the part in
        // view is drawn from a texture at device scale instead. The detail REPLACES that part of the
        // whole-frame texture (the base is drawn only around it): both start from a transparent
        // pixmap, so drawn over it a translucent layer would count twice.
        let shown = l.clip.intersect(l.place.rect(to.bounds));
        let mut detail = None;
        if shown.is_positive() {
            let (a, b) = (l.place.page(shown.min), l.place.page(shown.max));
            let visible = figcraft_geom::Rect::new(a.x, a.y, b.x, b.y);
            // A zoom, a resize or any other change of the view moves it too: the detail is rendered
            // once it is still (a frame is asked for then, as nothing else may draw one).
            let changed = p.last_view.replace((visible, px)).is_some_and(|(v, s)| !same_view(v, visible) || s != px);
            if changed {
                ctx.request_repaint();
            }
            // A Motion timeline playing is motion too: each of its frames would be stale before
            // its detail arrived. Once it holds its end, the detail is rendered.
            let moving = changed || p.fling.is_some() || p.drag_scroll.is_some() || p.wheel.is_some() || p.next_timeline_frame().is_some();
            detail = p.detail_texture(ctx, &l.disp, p.current, px, to.bounds, visible, moving, now);
        }
        // One shift for both, so the detail (on the frame texture's pixel grid) stays in line.
        let base = l.place.rect(to.bounds);
        let shift = to_pixel(base.min, ppp);
        let detail = detail.map(|d| (sized(l.place.rect(d.bounds).translate(shift), &d.tex, ppp), d));
        let hole = detail.as_ref().map(|(r, _)| l.clip.intersect(*r));
        let whole = sized(base.translate(shift), &to.tex, ppp);
        if on_clip.clip_rect().intersect(whole).is_positive() {
            p.visible_frame = Some(p.current);
        }
        for part in base_parts(l.clip, hole) {
            painter.with_clip_rect(part).image(to.tex.id(), whole, uv, Color32::WHITE);
        }
        if let Some((r, d)) = detail {
            on_clip.image(d.tex.id(), r, uv, Color32::WHITE);
        }
    }
    // Overlays (each with its background and opening transition); closing ones run it backwards.
    let mut ovs: Vec<(f64, OverlayState)> =
        p.overlays.iter().map(|o| (if o.dur > 0.0 { ((now - o.opened) / o.dur).clamp(0.0, 1.0) } else { 1.0 }, o.clone())).collect();
    let mut placed: Vec<(NodeId, Place, Rect)> = l.overlays.clone();
    for ((at, o), pl) in p.closing.iter().zip(l.closing.iter()) {
        if now - at >= o.dur {
            continue;
        }
        ovs.insert(0, (1.0 - ((now - at) / o.dur.max(1e-3)).clamp(0.0, 1.0), o.clone()));
        placed.insert(0, *pl);
    }
    let on_screen = painter.with_clip_rect(l.screen);
    for ((raw, o), (id, place, orect)) in ovs.iter().zip(placed.iter()) {
        let raw = *raw;
        if raw < 1.0 {
            ctx.request_repaint();
        }
        let e = o.easing.eval(raw) as f32;
        let f = if matches!(o.transition, Transition::Instant) {
            transition_frames(Transition::Dissolve, 1.0)
        } else {
            transition_frames(o.transition, e)
        };
        if let Some(bgc) = o.background {
            let c = crate::theme::doc_c32(ctx, bgc);
            on_screen.rect_filled(l.screen, CornerRadius::ZERO, c.gamma_multiply(raw as f32));
        }
        if let Some(tex) = p.texture(ctx, &l.disp, *id, px, now) {
            let r = place.rect(tex.bounds);
            let r = sized(r.translate(to_pixel(r.min, ppp)), &tex.tex, ppp).translate(vec2(orect.width() * f.to_off.0, orect.height() * f.to_off.1));
            on_screen.image(tex.tex.id(), r, uv, Color32::WHITE.gamma_multiply(f.to_alpha));
        }
    }
    // Finished closing animations go (after drawing, so they stayed paired with the layout).
    p.closing.retain(|(at, o)| now - at < o.dur);
    // Hotspot flash after a click on nothing.
    if now < p.flash_until {
        let (root, place, clip) = l.active(p.current);
        let a = ((p.flash_until - now) / FLASH_SECS) as f32;
        let t = crate::theme::Tokens::get(ctx);
        // Against the presentation's backdrop (the design under it can be any colour).
        let mark = crate::theme::accent_over(&t, t.canvas);
        for (_, r) in hotspots(&l.disp, root, &place, clip) {
            painter.rect_filled(r, CornerRadius::same(4), mark.gamma_multiply(0.25 * a));
            // A contrasting halo outside the line keeps it visible over any colour the design has.
            painter.rect_stroke(r, CornerRadius::same(4), Stroke::new(3.5, crate::theme::ink_on(mark).gamma_multiply(a)), StrokeKind::Outside);
            painter.rect_stroke(r, CornerRadius::same(4), Stroke::new(1.5, mark.gamma_multiply(a)), StrokeKind::Outside);
        }
        ctx.request_repaint();
    }
}

/// One frame of a Smart Animate at eased progress `e`, drawn from both screens; whether it drew.
/// A frame that renders slowly lowers the next ones' resolution, and the transition's clock starts
/// once its first frame is ready.
fn smart_frame(p: &mut Presenter, painter: &egui::Painter, ctx: &egui::Context, l: &Layout, e: f64, now: f64) -> bool {
    let Some(a) = &p.anim else { return false };
    let px = l.scale * f64::from(ctx.pixels_per_point());
    let t0 = web_time::Instant::now();
    let tmp = smart_interpolate(&a.from_doc, a.from_frame, &l.disp, p.current, e);
    let bounds = figcraft_render::export_bounds(&tmp, p.current);
    // Both screens' layers are rendered every frame: at the full device resolution a heavy pair
    // takes long enough that a quick motion (a spring settles most of its travel in a fraction of a
    // second) would show only a frame or two of it. The in-between frames come at the resolution
    // that renders in time; the screen it lands on is drawn sharp.
    let detail = p.anim_detail;
    // Its code shaders play on through the transition, as on the screen it lands on.
    let (live, clock) = p.frame_clock(ctx, &tmp, p.current, now);
    // Inside one screen (a component changing to another variant, say) most of it stands still.
    let inside = a.from_frame == p.current;
    // Its image covers one area for as long as the moving layers stay in it: sized anew for each
    // frame, it couldn't be patched once a layer reaches past an unclipped screen's edge.
    let mut afresh = false;
    let patched = (inside && !a.whole && clock.is_none()).then_some(bounds).flatten().and_then(|b| {
        let kept = p.anim_patch.as_ref().filter(|_| a.shown).map(|k| k.area);
        let slack = 1e-3 / px;
        let area = match kept.filter(|k| k.inflate(slack, slack).contains_rect(b)) {
            Some(area) => area,
            None => {
                afresh = true;
                patched_area(ctx, kept, b, figcraft_render::export_bounds(&l.disp, p.current)?, px)
            }
        };
        patched_frame(&mut p.anim_patch, ctx, &tmp, p.current, area, texture_scale(ctx, area, px), afresh)
    });
    let mut drawn = false;
    if let Some((tex, area)) = &patched {
        #[cfg(test)]
        if let Some(pix) = p.anim_patch.as_ref().and_then(|k| k.kept.image()) {
            p.uploaded.push((None, crate::render_worker::screen_image(pix, tmp.color_profile)));
        }
        // Placed as the screen it lands on is, so nothing shifts when it does.
        let ppp = f64::from(ctx.pixels_per_point());
        let r = l.place.rect(*area);
        let r = sized(r.translate(to_pixel(r.min, ppp)), tex, ppp);
        let clip = painter.with_clip_rect(l.clip);
        clip.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        if e > 0.0 && clip.clip_rect().intersect(r).is_positive() {
            p.visible_frame = Some(p.current);
        }
        drawn = true;
    } else if let Some(b) = bounds
        && let Some(pix) = figcraft_render::render_node_at(&tmp, p.current, texture_scale(ctx, b, px) * detail, live)
    {
        let img = crate::render_worker::screen_image(&pix, tmp.color_profile);
        #[cfg(test)]
        p.uploaded.push((None, img.clone()));
        let tex = match &mut p.anim_tex {
            Some(t) => {
                t.set(img, egui::TextureOptions::LINEAR);
                t.clone()
            }
            None => {
                let t = ctx.load_texture("present-anim", img, egui::TextureOptions::LINEAR);
                p.anim_tex = Some(t.clone());
                t
            }
        };
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        // Clipped as the frames before it and the screen it lands on are, so what the screen shows
        // outside its bounds (a shadow, say) stays in view.
        let clip = painter.with_clip_rect(if inside { l.clip } else { l.screen });
        let rect = l.place.rect(b);
        clip.image(tex.id(), rect, uv, Color32::WHITE);
        if e > 0.0 && clip.clip_rect().intersect(rect).is_positive() {
            p.visible_frame = Some(p.current);
        }
        drawn = true;
    }
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    #[cfg(test)]
    let ms = p.anim_cost.map_or(ms, |cost| cost(detail));
    p.render_ms = ms;
    if patched.is_none() {
        p.anim_detail = next_anim_detail(detail, ms);
    }
    // Too much of the screen changes, or drawing it holds the motion up: the rest of the
    // transition is rendered whole. A frame that starts the image afresh is a whole render, whose
    // time says nothing about the next ones.
    if let Some(a) = p.anim.as_mut() {
        a.whole = patched.is_none() || (!afresh && ms > patched_frame_ms(a.dur));
    }
    // The transition starts once its first frame is ready: the time that frame took (with the work
    // of the click that started it) would otherwise be cut from the start of the motion, where a
    // spring moves fastest. A drag sets its own progress.
    if let Some(a) = p.anim.as_mut()
        && !a.shown
    {
        a.shown = true;
        if a.follow.is_none() {
            a.start = now + ms / 1000.0;
        }
    }
    drawn
}

/// What [`patched_frame`] keeps from one frame to the next.
pub(super) struct Patched {
    pub(super) kept: figcraft_render::Retained,
    tex: egui::TextureHandle,
    /// The page area the image covers.
    area: figcraft_geom::Rect,
}

/// How far past a layer that left the kept image the next one reaches, in device pixels: a spring
/// overshooting or a layer turning past the screen's edge starts it afresh now and then, not at
/// each frame.
const PATCHED_MARGIN_PX: f64 = 64.0;

/// The page area the image of a [`patched_frame`] covers from a frame with `bounds` on: with the
/// screen it `lands` on, or with the area `kept` so far and a margin when the motion left that.
/// Its corner is whole device pixels from the landed screen's, so both are drawn on the same ones.
fn patched_area(
    ctx: &egui::Context,
    kept: Option<figcraft_geom::Rect>,
    bounds: figcraft_geom::Rect,
    lands: figcraft_geom::Rect,
    px: f64,
) -> figcraft_geom::Rect {
    let mut area = bounds.union(lands);
    if let Some(kept) = kept {
        let margin = PATCHED_MARGIN_PX / texture_scale(ctx, area, px);
        area = kept.union(bounds.inflate(margin, margin));
    }
    let scale = texture_scale(ctx, area, px);
    let out = |from: f64, to: f64| from - ((from - to) * scale - 1e-6).ceil() / scale;
    figcraft_geom::Rect::new(out(lands.x0, area.x0), out(lands.y0, area.y0), area.x1, area.y1)
}

/// One frame of a Smart Animate inside the screen `id` at the full pixel scale: the last one with
/// only the layers that moved drawn again, so the rest of the screen stays as sharp as it was.
/// Returns its texture and the page area that covers, `area` on whole pixels. `None` when most of
/// the screen changed, unless the image starts `afresh`, for the next frames to start from.
fn patched_frame(
    last: &mut Option<Patched>,
    ctx: &egui::Context,
    doc: &Document,
    id: NodeId,
    area: figcraft_geom::Rect,
    scale: f64,
    afresh: bool,
) -> Option<(egui::TextureHandle, figcraft_geom::Rect)> {
    // Past this scale the pixel size of an area is capped, and the image wouldn't reach its edges.
    if scale > 64.0 {
        return None;
    }
    let page = doc.page_of(id)?;
    // The kept image starts on a whole device pixel of the page, the screen's own texture at the
    // screen's corner: moved onto one, the screen is drawn with the same pixels in both.
    let onto = |v: f64| ((v * scale).ceil() + 1e-4) / scale - v;
    let (dx, dy) = (onto(area.x0), onto(area.y0));
    let mut doc = doc.clone();
    let above = doc.node(id)?.parent.map_or(Affine::IDENTITY, |up| doc.world_transform(up));
    let n = doc.node_mut(id)?;
    n.transform = above.inverse() * Affine::translate((dx, dy)) * above * n.transform;
    let (w, h) = figcraft_render::area_pixels(area, scale);
    let view = figcraft_render::View { origin: (area.x0 + dx, area.y0 + dy), scale, width: w as u32, height: h as u32 };
    // Transparent, as the screen's own texture is: the prototype's background shows through a
    // screen, not the design page's.
    let opts = figcraft_render::Options { solo: Some(id), background: Some(figcraft_color::Color::TRANSPARENT), ..Default::default() };
    let profile = doc.color_profile;
    let doc = std::sync::Arc::new(doc);
    let (mut kept, tex) = last.take().map_or_else(Default::default, |k| (k.kept, Some(k.tex)));
    let view = if afresh {
        kept.render(&doc, page, &view, &opts)?.0
    } else {
        match kept.begin(&doc, page, &view, &opts, view.height)? {
            figcraft_render::Begun::Done(view, ..) => view,
            figcraft_render::Begun::Steps(_) => return None,
        }
    };
    let pix = kept.image()?;
    let parts = kept.patched().and_then(|areas| crate::render_worker::screen_patches(pix, areas, profile));
    let tex = match (tex, parts) {
        (Some(mut t), Some(parts)) => {
            for (at, part) in parts {
                t.set_partial(at, part, egui::TextureOptions::LINEAR);
            }
            t
        }
        (Some(mut t), None) => {
            t.set(crate::render_worker::screen_image(pix, profile), egui::TextureOptions::LINEAR);
            t
        }
        (None, _) => ctx.load_texture("present-anim-patched", crate::render_worker::screen_image(pix, profile), egui::TextureOptions::LINEAR),
    };
    let drawn = view.page_rect();
    let drawn = figcraft_geom::Rect::new(drawn.x0 - dx, drawn.y0 - dy, drawn.x1 - dx, drawn.y1 - dy);
    *last = Some(Patched { kept, tex: tex.clone(), area });
    Some((tex, drawn))
}

/// The most milliseconds a [`patched_frame`] of a transition of `dur` seconds may take: a twelfth
/// of it, so a quick motion keeps its in-between frames (longer, and it plays smoother rendered
/// whole at a lower resolution) while a slow one, whose steps are small, stays sharp. Never more
/// than a tenth of a second, as input waits for the frame.
pub(super) fn patched_frame_ms(dur: f64) -> f64 {
    (dur * 1000.0 / 12.0).clamp(30.0, 100.0)
}

/// Milliseconds a smart-animate frame may take to build and render, so the transition plays at
/// close to the display's rate with room left for the rest of the frame.
pub(super) const ANIM_FRAME_MS: f64 = 12.0;

/// The lowest fraction of the device resolution a smart-animate frame is rendered at.
pub(super) const ANIM_DETAIL_MIN: f64 = 0.4;

/// The resolution (a fraction of the device's) for the next smart-animate frame, after one at
/// `detail` took `ms`: the rendered area follows the time, so the side scales with its square
/// root towards [`ANIM_FRAME_MS`], never past the device resolution nor below
/// [`ANIM_DETAIL_MIN`]. A frame with no usable time keeps `detail`.
///
/// Only the rasterising shrinks with the resolution: building the in-between screen (matching
/// and tweening the layers) costs the same at any size. When that work alone, or the work left at
/// the floor, is over the budget, the resolution stays at the floor and the frames come less
/// often than the display's rate; the motion still plays in real time, in fewer steps.
pub(super) fn next_anim_detail(detail: f64, ms: f64) -> f64 {
    let detail = if detail.is_finite() { detail.clamp(ANIM_DETAIL_MIN, 1.0) } else { 1.0 };
    if !ms.is_finite() || ms <= 0.0 {
        return detail;
    }
    (detail * (ANIM_FRAME_MS / ms).sqrt()).clamp(ANIM_DETAIL_MIN, 1.0)
}

/// How far `at` is from the nearest device pixel.
fn to_pixel(at: Pos2, ppp: f64) -> Vec2 {
    let ppp = ppp as f32;
    (at.to_vec2() * ppp).round() / ppp - at.to_vec2()
}

/// `r` at the size of texture `tex` when that holds one pixel per device pixel (its sides round
/// up), so drawn from a whole device pixel linear filtering copies its pixels instead of blending
/// neighbours, as the canvas does (#3049). Else `r` (a capped texture).
fn sized(r: Rect, tex: &egui::TextureHandle, ppp: f64) -> Rect {
    let size = tex.size_vec2() / ppp as f32;
    let over = (size - r.size()) * ppp as f32;
    if over.min_elem() > -1e-3 && over.max_elem() < 1.0 { Rect::from_min_size(r.min, size) } else { r }
}

/// The parts of `clip` outside `hole` (up to four disjoint rectangles; `clip` itself with no hole).
pub(super) fn base_parts(clip: Rect, hole: Option<Rect>) -> Vec<Rect> {
    let Some(h) = hole.filter(|h| h.is_positive()) else {
        return vec![clip];
    };
    let h = h.intersect(clip);
    if !h.is_positive() {
        return vec![clip];
    }
    [
        Rect::from_min_max(clip.min, egui::pos2(clip.max.x, h.min.y)),
        Rect::from_min_max(egui::pos2(clip.min.x, h.max.y), clip.max),
        Rect::from_min_max(egui::pos2(clip.min.x, h.min.y), egui::pos2(h.min.x, h.max.y)),
        Rect::from_min_max(egui::pos2(h.max.x, h.min.y), egui::pos2(clip.max.x, h.max.y)),
    ]
    .into_iter()
    .filter(|r| r.is_positive())
    .collect()
}

/// Whether two views of the page are the same up to the rounding of converting them back from the
/// screen.
fn same_view(a: figcraft_geom::Rect, b: figcraft_geom::Rect) -> bool {
    const EPS: f64 = 1e-3;
    (a.x0 - b.x0).abs() < EPS && (a.y0 - b.y0).abs() < EPS && (a.x1 - b.x1).abs() < EPS && (a.y1 - b.y1).abs() < EPS
}
