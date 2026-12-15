use super::{Arc, CanvasState, Done, FigApp, Job, NodeId, Worker};

#[derive(Clone, PartialEq)]
pub(super) struct JobKey {
    pub(super) doc: usize,
    page: NodeId,
    origin: (i64, i64),
    scale: i64,
    size: (u32, u32),
    outline: bool,
    outline_extras: figcraft_render::Outline,
    outlined: Vec<NodeId>,
    pub(super) skip: Vec<NodeId>,
    solo: Option<NodeId>,
    /// Text lays out anew when fonts arrive (system fonts load in the background).
    fonts: u64,
    proof: bool,
    dots: Option<figcraft_render::Dots>,
    dark_sections: bool,
    pub(super) highlighter_generation: Option<u64>,
    live: figcraft_render::Live,
    /// The GPU canvas preference ([`figcraft_engine::Prefs::gpu_canvas`]): turning it on asks for
    /// a new frame like any other change the renderer sees.
    gpu: bool,
}

/// Whether a finished render goes on screen: an image of the file and page shown (`shown`), and
/// not a coarse preview over a refined image of the same or a newer request, or one that already
/// shows the whole view asked for at its zoom (the same zoom elsewhere on the page is no such
/// image).
pub(crate) fn shows(c: &CanvasState, done: &Done, shown: Option<(u64, NodeId)>) -> bool {
    if shown != Some((done.uid, done.page)) {
        return false;
    }
    let (refined, view, seq) = if let Some(generation) = done.highlighter_generation {
        if c.requested_highlighter() != Some(generation) {
            return false;
        }
        let current = c.shown_highlighter().filter(|p| Some(p.of) == shown);
        (current.is_some_and(|p| !p.coarse), current.map(|p| &p.view), current.map_or(0, |p| p.seq))
    } else {
        (!c.tex_coarse && c.tex_of == shown, c.tex_view.as_ref(), c.tex_seq)
    };
    if done.coarse && refined && done.seq <= seq {
        return false;
    }
    let refined_here =
        refined && view.zip(c.want_view.as_ref()).is_some_and(|(have, want)| have.scale.to_bits() == want.scale.to_bits() && covers(have, want));
    !(done.coarse && refined_here)
}

/// Whether `outer` shows all of the page that `inner` does.
fn covers(outer: &figcraft_render::View, inner: &figcraft_render::View) -> bool {
    let (o, i) = (outer.page_rect(), inner.page_rect());
    // Rounding in the snapped origin, well under a device pixel.
    let eps = 1e-6 / inner.scale.max(1e-9);
    o.x0 <= i.x0 + eps && o.y0 <= i.y0 + eps && o.x1 >= i.x1 - eps && o.y1 >= i.y1 - eps
}

/// Ask the render thread for the frame the canvas needs, when it needs a new one. Returns how
/// long until a preview on screen should ask for its sharp frame (the UI wakes for it); `None`
/// when there is nothing to wait for.
#[allow(clippy::too_many_arguments)]
pub(super) fn request_render(
    app: &mut FigApp,
    worker: &mut Worker,
    ctx: &egui::Context,
    ppp: f32,
    max_texture_side: u32,
    dots: Option<figcraft_render::Dots>,
    preview: Option<Arc<figcraft_doc::Document>>,
    holding: bool,
) -> Option<std::time::Duration> {
    // Redraw layers while dragging off: a move shows the document it started from, so only the
    // selection outline follows the pointer and nothing is rendered until the drag ends.
    let held = if app.session.prefs.live_drag || preview.is_some() {
        None
    } else {
        app.session.ds().ok().and_then(crate::selection_cache::moved).map(|(base, _)| base)
    };
    // A dragged layer drawn as a sprite: the render is of the document the drag started from, without it.
    // Motion's preview draws every layer at the playhead, the dragged ones too, so it takes no sprite.
    // Children of an auto layout frame still gliding ([`super::reflow`]) are drawn from the live
    // document, which the sprite's start document doesn't show: no sprite until they settle.
    let gliding = app.session.ds().is_ok_and(|ds| app.canvas.reflow.shown(&ds.doc).is_some());
    let sprite = if preview.is_some() || held.is_some() || gliding {
        app.canvas.sprite = None;
        None
    } else {
        super::drag_sprite::sync(app, ctx, ppp, max_texture_side)
    };
    let live = app.motion_live(ctx);
    let Ok(ds) = app.session.ds() else { return None };
    let rect = app.canvas.rect;
    let (mut ox, mut oy) = ds.view.origin();
    let (scale, visible_w, visible_h) = if let Some(k) = ds.view.pixel_preview_scale() {
        // Pixel preview: render `k` pixels per page unit from a whole-pixel origin, shown magnified
        // without smoothing.
        (ox, oy) = ((ox * k).floor() / k, (oy * k).floor() / k);
        let z = ds.view.zoom.max(1e-9) / k;
        (k, (f64::from(rect.width()) / z).ceil() as u32 + 2, (f64::from(rect.height()) / z).ceil() as u32 + 2)
    } else {
        (ds.view.zoom * f64::from(ppp), (rect.width() * ppp).ceil().max(1.0) as u32, (rect.height() * ppp).ceil().max(1.0) as u32)
    };
    // A drag's sprite renders the document the drag started from, without the dragged layers;
    // otherwise the edited text (an IME composition included) or a highlighter stroke is drawn live.
    // Motion hands the page evaluated at the playhead here, for the pixels only.
    let (doc, skip, highlighter_generation) = match (sprite, preview) {
        (Some((doc, skip)), _) => (doc, skip, None),
        // Text being composed with Motion open is evaluated too, or the letters follow the
        // keyboard while the animation stands still until they are committed.
        (None, Some(motion)) => match app.preedit_view() {
            Some(text) => (
                Arc::new(figcraft_doc::anim::motion::evaluate_measured(
                    &text.doc,
                    ds.page,
                    app.ui.motion.playhead_ms,
                    &figcraft_engine::cmd::animation::LaidOutText,
                )),
                vec![],
                None,
            ),
            None => (motion, vec![], None),
        },
        (None, None) => match held {
            Some(base) => (base, vec![], None),
            None => {
                let (doc, generation) = app.canvas_document(ds);
                // Children of an auto layout frame a drag rearranged glide to their new places.
                match app.canvas.reflow.shown(&doc) {
                    Some(glided) => (glided, vec![], generation),
                    None => (doc, vec![], generation),
                }
            }
        },
    };
    let outlined = if ds.view.outlines_selection { ds.selection.clone() } else { vec![] };
    let proof = ds.view.proof_srgb && !doc.color_profile.is_srgb();
    // The GPU rasterizer is a desktop feature and off unless the preferences ask for it. Only a
    // window that has the wgpu renderer can show the texture it draws: a detached editor window
    // swaps in its own `CanvasState` whose `render_state` stays empty (only the root window is
    // given one), so it must stay on the CPU — a GPU frame there could not be registered and would
    // present as an empty image instead of rendering the page.
    #[cfg(not(target_arch = "wasm32"))]
    let gpu = app.session.prefs.gpu_canvas && app.canvas.render_state.is_some();
    #[cfg(target_arch = "wasm32")]
    let gpu = false;
    let outline_extras = figcraft_render::Outline { hidden: ds.view.outline_hidden, bounds: ds.view.outline_bounds, light: false };
    let dark_sections = crate::theme::Tokens::get(ctx).dark;
    // Render beyond the visible viewport. During a pan the previous texture then still covers
    // the screen while the worker renders newly exposed content. Request a new buffer before the
    // visible area reaches its edge, rather than exposing an empty strip each pointer move.
    let margin = overscan_margin(visible_w, visible_h, max_texture_side);
    let origin = (ox, oy);
    let visible = (visible_w, visible_h);
    let requested = (ox - f64::from(margin) / scale, oy - f64::from(margin) / scale);
    let size = (visible_w.saturating_add(margin * 2).min(max_texture_side), visible_h.saturating_add(margin * 2).min(max_texture_side));
    let key = JobKey {
        doc: Arc::as_ptr(&doc) as usize,
        page: ds.page,
        origin: ((requested.0 * 1000.0) as i64, (requested.1 * 1000.0) as i64),
        scale: (scale * 10000.0) as i64,
        size,
        outline: ds.view.outlines,
        outline_extras,
        outlined: outlined.clone(),
        skip: skip.clone(),
        solo: ds.focused(),
        fonts: figcraft_text::layout_generation(),
        proof,
        dots,
        dark_sections,
        highlighter_generation,
        live,
        gpu,
    };
    let view = figcraft_render::View { origin: requested, scale, width: size.0, height: size.1 };
    let mut nothing_new = app.canvas.submitted.as_ref() == Some(&key);
    if let Some(previous) = &app.canvas.submitted {
        let previous_origin = (previous.origin.0 as f64 / 1000.0, previous.origin.1 as f64 / 1000.0);
        let same_content = JobKey { origin: previous.origin, size: previous.size, ..key.clone() } == *previous;
        let covers = cached_render_covers(previous_origin, previous.size, origin, visible, scale);
        nothing_new = nothing_new || (same_content && covers);
    }
    // What is on screen is a preview from an interaction (the zoom or a drag was moving faster
    // than a full frame): once nothing new is asked for — the pointer is up and nothing has been
    // asked for a while — draw the sharp frame, even though this job's key matches the preview's.
    // A full frame takes a few previews' worth of time, so a drag that steps slowly keeps its
    // previews instead.
    let quiet = app.canvas.last_submitted.is_none_or(|at| at.elapsed().as_secs_f64() * 1000.0 >= crate::render_worker::GPU_REFINE_AFTER_MS);
    let sharpen = nothing_new && !holding && !worker.in_flight() && app.canvas.tex_coarse;
    let refine = sharpen && quiet && app.canvas.refined.as_ref() != Some(&key);
    if nothing_new && !refine {
        // A preview waits for the quiet time: wake the UI when it is over, and this frame asks again.
        if sharpen && !quiet {
            let waited = app.canvas.last_submitted.map_or(0.0, |at| at.elapsed().as_secs_f64() * 1000.0);
            let left = (crate::render_worker::GPU_REFINE_AFTER_MS - waited).max(1.0);
            return Some(std::time::Duration::from_millis(left.ceil() as u64));
        }
        return None;
    }
    let job = Job {
        doc,
        page: ds.page,
        view: view.clone(),
        outline: ds.view.outlines,
        outline_extras,
        outlined,
        skip,
        solo: key.solo,
        proof,
        dots,
        dark_sections,
        uid: ds.uid,
        highlighter_generation,
        live,
        zoom_preview: ds.view.pixel_preview_scale().is_none(),
        refine,
        gpu,
        at: web_time::Instant::now(),
    };
    app.canvas.want_view = Some(job.view.clone());
    if job.skip.is_empty() {
        super::drag_sprite::released_at(&mut app.canvas, job.at);
    }
    worker.submit(job);
    app.canvas.last_submitted = Some(web_time::Instant::now());
    if refine {
        app.canvas.refined = Some(key);
    } else {
        app.canvas.submitted = Some(key);
        app.canvas.refined = None;
    }
    None
}

/// Leave a 96-pixel reserve so the next render starts before a pan reaches a cached edge.
fn cached_render_covers(buffer_origin: (f64, f64), buffer_size: (u32, u32), view_origin: (f64, f64), view_size: (u32, u32), scale: f64) -> bool {
    if !scale.is_finite() || scale <= 0.0 {
        return false;
    }
    let guard_x = 96.0_f64.min(f64::from(buffer_size.0.saturating_sub(view_size.0)) / 4.0) / scale;
    let guard_y = 96.0_f64.min(f64::from(buffer_size.1.saturating_sub(view_size.1)) / 4.0) / scale;
    view_origin.0 >= buffer_origin.0 + guard_x
        && view_origin.1 >= buffer_origin.1 + guard_y
        && view_origin.0 + f64::from(view_size.0) / scale <= buffer_origin.0 + f64::from(buffer_size.0) / scale - guard_x
        && view_origin.1 + f64::from(view_size.1) / scale <= buffer_origin.1 + f64::from(buffer_size.1) / scale - guard_y
}

/// Bound the extra rendered area to about 1.6 times the visible area. A fixed large margin can
/// multiply the pixel count several-fold on a narrow or small viewport.
fn overscan_margin(width: u32, height: u32, max_texture_side: u32) -> u32 {
    width.min(height).saturating_div(8).min(128).min(max_texture_side.saturating_sub(width.max(height)) / 2)
}

/// An interaction on screen (a preview drawn at fewer pixels while the pointer moves) gets one
/// sharp frame once nothing new is asked for — and only one, until the interaction moves again.
/// Also guards the GPU path: the preview is sharpened through the same `refine` job.
#[cfg(test)]
#[test]
fn a_preview_on_screen_asks_for_the_sharp_frame_once() {
    let doc = figcraft_doc::Document::new("preview");
    let mut app = FigApp::new(figcraft_engine::Session::with_document(doc), Box::new(crate::NoServices));
    app.canvas.rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(96.0, 72.0));
    let ctx = egui::Context::default();
    let mut worker = crate::render_worker::Worker::new(ctx.clone());
    let _ = request_render(&mut app, &mut worker, &ctx, 1.0, 16_383, None, None, false);
    assert!(app.canvas.submitted.is_some(), "the first frame is asked for");
    app.canvas.tex_coarse = true;
    // A pointer held down is still interacting (a drag): its previews are not sharpened.
    let _ = request_render(&mut app, &mut worker, &ctx, 1.0, 16_383, None, None, true);
    // Nothing new to draw for a while, and a preview on screen: the sharp frame is asked for.
    std::thread::sleep(std::time::Duration::from_millis(70));
    let _ = request_render(&mut app, &mut worker, &ctx, 1.0, 16_383, None, None, false);
    assert!(app.canvas.refined.is_some(), "the preview asks for the sharp frame");
}

#[cfg(test)]
#[test]
fn pan_uses_cached_pixels_until_the_refill_boundary() {
    let margin = overscan_margin(1000, 800, 16_383);
    assert_eq!(margin, 100);
    let buffer = (-f64::from(margin), -f64::from(margin));
    let size = (1000 + 2 * margin, 800 + 2 * margin);
    assert!(cached_render_covers(buffer, size, (0.0, 0.0), (1000, 800), 1.0));
    assert!(cached_render_covers(buffer, size, (50.0, 0.0), (1000, 800), 1.0));
    assert!(!cached_render_covers(buffer, size, (80.0, 0.0), (1000, 800), 1.0));
    assert!(!cached_render_covers(buffer, size, (-80.0, 0.0), (1000, 800), 1.0));
    assert!(cached_render_covers((-24.0, -24.0), (1048, 848), (10.0, 0.0), (1000, 800), 1.0));
    assert!(!cached_render_covers((-24.0, -24.0), (1048, 848), (19.0, 0.0), (1000, 800), 1.0));
}

#[cfg(test)]
#[test]
fn overscan_stays_within_texture_and_pixel_budget() {
    for (width, height, limit) in [(1000, 800, 16_383), (390, 844, 16_383), (2560, 1440, 16_383), (1000, 800, 1060)] {
        let margin = overscan_margin(width, height, limit);
        assert!(width + 2 * margin <= limit || width > limit);
        assert!(height + 2 * margin <= limit || height > limit);
        let rendered = u64::from(width + 2 * margin) * u64::from(height + 2 * margin);
        let visible = u64::from(width) * u64::from(height);
        assert!(rendered * 5 <= visible * 8); // At most 1.6× the visible pixels.
    }
}
