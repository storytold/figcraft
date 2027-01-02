use super::{Context, FigApp, Tokens, i18n, json, tr, window};
use crate::controls::EditorUi as _;

/// Values collected by a menu or Actions command before dispatching it to the engine.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuInput {
    Link(String),
    Offset(f64),
    /// How much Simplify vector simplifies, 0 (least) to 100 (most); see [`simplify_tolerance`].
    Simplify {
        amount: f64,
        /// Includes a valid number being typed before the field settles.
        preview: f64,
    },
    MoveToPage,
    /// Board ▸ Save as template: the name typed, and whether it asks to replace your template of
    /// that name.
    SaveTemplate {
        name: String,
        confirm: bool,
    },
    /// The frame Motion keys the selected frame's layers towards (`motion.fromStates`).
    MotionFromStates,
    /// What to export `page`'s timeline (at `fps`) in the file `doc` (a document uid) as a GIF
    /// of (`motion.export {format: "gif", node, fps, loop}`): `node`, one of its animated `frames`
    /// when there are several, a lower rate when `fps` is faster than a GIF plays, and whether the
    /// GIF repeats (`looping`, at first as the timeline does).
    GifExport {
        doc: u64,
        page: figcraft_doc::NodeId,
        fps: u32,
        frames: Vec<figcraft_doc::NodeId>,
        node: Option<figcraft_doc::NodeId>,
        looping: bool,
    },
    /// The quality and frame rate to export `page`'s timeline in the file `doc` (a document uid) at as a
    /// `format` (`mp4`, `webm`) video (`motion.export {format, page, fps, quality}`): the timeline's own to
    /// start with, which the export leaves as it is; of `node` alone, a top-level frame at its own
    /// size, when there is one. The browser version has no video encoder.
    #[cfg(not(target_arch = "wasm32"))]
    VideoExport {
        doc: u64,
        page: figcraft_doc::NodeId,
        format: &'static str,
        fps: u32,
        quality: u8,
        node: Option<figcraft_doc::NodeId>,
    },
}

/// The rates [`MenuInput::GifExport`] offers for a timeline at `fps`: the fastest that keeps whole
/// frames of it, then the fastest a GIF plays, when that is another.
pub fn gif_rates(fps: u32) -> Vec<u32> {
    use figcraft_engine::cmd::animation::{MAX_GIF_FPS, gif_fps_for};
    let whole = gif_fps_for(fps);
    if whole == MAX_GIF_FPS { vec![whole] } else { vec![whole, MAX_GIF_FPS] }
}

/// The selected frame `motion.fromStates` keys from: the one selected layer, when it is a top-level
/// frame.
fn state_frame(app: &FigApp) -> Option<figcraft_doc::NodeId> {
    let doc = app.session.doc().ok()?;
    match app.session.selection()[..] {
        [id] if doc.top_level_frame(id) == Some(id) => Some(id),
        _ => None,
    }
}

/// The amount Simplify vector opens with: the tolerance the command uses when given none.
pub const SIMPLIFY_DEFAULT: f64 = 50.0;

/// The `vector.simplify` tolerance for a Simplify amount from 0 to 100: 0.05 at the least, 0.5 at
/// the default 50 and 5 at the most, each step scaling it by the same factor so the low end stays
/// fine-grained. An amount out of range is clamped; one that isn't a number reads as the default.
pub fn simplify_tolerance(amount: f64) -> f64 {
    let amount = if amount.is_finite() { amount.clamp(0.0, 100.0) } else { SIMPLIFY_DEFAULT };
    0.05 * 10f64.powf(amount / 50.0)
}

/// After `motion.fromStates`: the keyed layers are selected, so the timeline (which lists the
/// selection) opens on their new tracks, and a toast says what was keyed and how many layers had
/// no match.
fn states_keyed(app: &mut FigApp, out: &serde_json::Value) {
    let count = |k: &str| out[k].as_u64().unwrap_or(0);
    if out["keyedLayers"].as_array().is_some_and(|ids| !ids.is_empty()) {
        app.run("select.set", json!({"ids": out["keyedLayers"]}));
    }
    crate::motion::set_open(app, true);
    app.toast_tr(|| {
        let keyed = i18n::trf("Layers keyed: {count}", &[("count", &count("layers"))]);
        match count("unmatched") {
            0 => keyed,
            n => format!("{keyed} · {}", i18n::trf("Without a match: {count}", &[("count", &n)])),
        }
    });
}

/// Menus and Actions cannot pass a value themselves. Gather it here, then run the regular
/// command so the same validation and undo behaviour apply as for programmatic callers.
pub(super) fn menu_input_dialog(app: &mut FigApp, ctx: &Context) {
    let Some(mut input) = app.ui.menu_input.take() else {
        // The template name field takes the keyboard once each time the dialog opens.
        ctx.data_mut(|d| d.remove::<bool>(template_name_id()));
        return;
    };
    let t = Tokens::get(ctx);
    let title = match &input {
        MenuInput::Link(_) => i18n::command("text.link", "Create link"),
        MenuInput::Offset(_) => i18n::command("vector.offset", "Offset path"),
        MenuInput::Simplify { .. } => i18n::command("vector.simplify", "Simplify vector"),
        MenuInput::MoveToPage => i18n::command("object.moveToPage", "Move to page"),
        MenuInput::SaveTemplate { .. } => i18n::command("board.saveTemplate", "Save as template"),
        MenuInput::MotionFromStates => i18n::command("motion.fromStates", "Keyframes from two states"),
        MenuInput::GifExport { .. } => tr("Export as GIF").into(),
        #[cfg(not(target_arch = "wasm32"))]
        MenuInput::VideoExport { format: "webm", .. } => tr("Export as WebM video").into(),
        #[cfg(not(target_arch = "wasm32"))]
        MenuInput::VideoExport { .. } => tr("Export as MP4 video").into(),
    };
    let mut open = true;
    let mut action: Option<(&str, serde_json::Value)> = None;
    type GifAt = (u64, figcraft_doc::NodeId, Option<figcraft_doc::NodeId>, Option<u32>, bool);
    let mut gif_at: Option<GifAt> = None;
    #[cfg(not(target_arch = "wasm32"))]
    type VideoAt = (u64, figcraft_doc::NodeId, &'static str, u32, u8, Option<figcraft_doc::NodeId>);
    #[cfg(not(target_arch = "wasm32"))]
    let mut video_at: Option<VideoAt> = None;
    let simplify = matches!(input, MenuInput::Simplify { .. });
    let dialog = if simplify {
        let bar = crate::toolbar::covered(crate::toolbar::kind(app), app, ctx, app.canvas.rect);
        super::floating(&title, ctx)
            .id(egui::Id::unique("simplify_dialog"))
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(bar.center_top() - egui::vec2(0.0, 8.0))
            .auto_sized()
    } else {
        window(&title, ctx)
    };
    dialog.open(&mut open).show(ctx, |ui| {
        if !simplify {
            ui.set_width(320.0);
        }
        match &mut input {
            MenuInput::Link(url) => {
                ui.horizontal(|ui| {
                    let field = crate::widgets::text_input(ui, egui::Id::unique("menu_input_link"), url, 250.0, "https://");
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let ok = !url.trim().is_empty();
                    if (crate::widgets::button(ui, tr("Done"), true, ok).clicked() || enter) && ok {
                        action = Some(("text.link", json!({"url": url.trim()})));
                    }
                });
            }
            MenuInput::Offset(offset) => {
                ui.horizontal(|ui| {
                    let id = egui::Id::unique("menu_input_offset");
                    if let Some(crate::widgets::FieldEdit::Set(v) | crate::widgets::FieldEdit::Scrub(v, _)) =
                        crate::widgets::number_field(ui, id, crate::widgets::Lead::None, Some(*offset), "", 120.0, 1.0)
                    {
                        *offset = v.clamp(-100_000.0, 100_000.0);
                    }
                    if crate::widgets::button(ui, tr("Offset"), true, true).clicked() {
                        action = Some(("vector.offset", json!({"offset": *offset})));
                    }
                });
            }
            MenuInput::SaveTemplate { name, confirm } => {
                if *confirm {
                    let ask = crate::i18n::trf("You have a template called “{name}”. Replace it?", &[("name", &name.trim())]);
                    crate::widgets::label(ui, &ask, t.text);
                    ui.horizontal(|ui| {
                        if crate::widgets::button(ui, tr("Replace"), true, true).clicked() {
                            action = Some(("board.saveTemplate", json!({"name": name.trim(), "replace": true})));
                        }
                        if crate::widgets::button(ui, tr("Cancel"), false, true).clicked() {
                            *confirm = false;
                        }
                    });
                } else {
                    crate::widgets::label(ui, tr("Template name"), t.text_secondary);
                    ui.horizontal(|ui| {
                        let id = template_name_id();
                        let field = crate::widgets::text_input(ui, id, name, 250.0, tr("Template name"));
                        crate::a11y::text(&field, tr("Template name"), name);
                        if !ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false)) {
                            field.request_focus();
                            ui.data_mut(|d| d.insert_temp(id, true));
                        }
                        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let ok = !name.trim().is_empty();
                        if (crate::widgets::button(ui, tr("Save"), true, ok).clicked() || enter) && ok {
                            if figcraft_engine::board_own_templates::has(&app.session, name) {
                                *confirm = true;
                            } else {
                                action = Some(("board.saveTemplate", json!({"name": name.trim()})));
                            }
                        }
                    });
                }
            }
            MenuInput::Simplify { amount, preview } => {
                ui.horizontal(|ui| {
                    let id = egui::Id::unique("menu_input_simplify");
                    // A double-click on the slider takes it back to the default.
                    if let Some((v, _)) = crate::widgets::slider(ui, id, 0.0..=100.0, None, Some(*preview), 150.0, tr("Simplify")) {
                        *amount = v.unwrap_or(SIMPLIFY_DEFAULT);
                    }
                    if let Some(crate::widgets::FieldEdit::Set(v) | crate::widgets::FieldEdit::Scrub(v, _)) =
                        crate::widgets::number_field(ui, id.with("field"), crate::widgets::Lead::Named(tr("Simplify")), Some(amount.round()), "", 56.0, 1.0)
                    {
                        *amount = if v.is_finite() { v.clamp(0.0, 100.0) } else { SIMPLIFY_DEFAULT };
                    }
                    let draft = crate::widgets::number_draft(ui, id.with("field"), amount.round());
                    let next = draft.filter(|v| v.is_finite()).unwrap_or(*amount).clamp(0.0, 100.0);
                    if *preview != next {
                        *preview = next;
                        ctx.request_repaint();
                    }
                    if crate::widgets::button(ui, tr("Accept"), true, true).clicked() {
                        action = Some(("vector.simplify", json!({"tolerance": simplify_tolerance(*preview)})));
                    }
                });
            }
            MenuInput::MoveToPage => {
                let mut choices = 0;
                if let Ok(ds) = app.session.ds() {
                    for &page in &ds.doc.pages {
                        if page == ds.page || ds.doc.is_divider(page) {
                            continue;
                        }
                        if let Some(node) = ds.doc.node(page)
                            && crate::widgets::button(ui, &node.name, false, true).clicked()
                        {
                            action = Some(("object.moveToPage", json!({"page": page})));
                        }
                        choices += 1;
                    }
                }
                if choices == 0 {
                    crate::widgets::label(ui, tr("No other pages"), t.text_secondary);
                }
            }
            MenuInput::MotionFromStates => match (state_frame(app), app.session.ds()) {
                (Some(from), Ok(ds)) => {
                    crate::widgets::label(ui, tr("Animate the selected frame's layers to the frame:"), t.text_secondary);
                    let frames: Vec<_> = ds.doc.top_frames(ds.page).into_iter().filter(|f| *f != from).collect();
                    // A page of many frames scrolls instead of growing the dialog past the window.
                    egui::ScrollArea::vertical().id_salt("motion_from_states").max_height(320.0).show(ui, |ui| {
                        for to in &frames {
                            if let Some(node) = ds.doc.node(*to)
                                && crate::widgets::button(ui, &node.name, false, true).clicked()
                            {
                                action = Some(("motion.fromStates", json!({"from": from, "to": to})));
                            }
                        }
                    });
                    if frames.is_empty() {
                        crate::widgets::label(ui, tr("No other frames on this page"), t.text_secondary);
                    }
                }
                _ => crate::widgets::label(ui, tr("Select the frame to animate from"), t.text_secondary),
            },
            MenuInput::GifExport { doc, page, fps, frames, node, looping } => {
                // Named from the file the export started in, whichever is in front now.
                let file = app.session.docs.iter().find(|d| d.uid == *doc).map(|d| &d.doc);
                let name = |f: figcraft_doc::NodeId| file.and_then(|d| d.node(f)).map_or_else(|| f.0.to_string(), |n| n.name.clone());
                if frames.len() > 1 {
                    crate::widgets::label(ui, tr("Frames with animation on this page:"), t.text_secondary);
                    egui::ScrollArea::vertical().id_salt("gif_export_frames").max_height(240.0).show(ui, |ui| {
                        for f in frames.iter() {
                            if crate::widgets::button(ui, &name(*f), *node == Some(*f), true).clicked() {
                                *node = Some(*f);
                            }
                        }
                    });
                    // The frame picked, in words as well as the highlight.
                    let picked = match node {
                        Some(f) => i18n::trf("Frame to export: {name}", &[("name", &name(*f))]),
                        None => tr("Pick the frame to export").to_string(),
                    };
                    crate::widgets::label(ui, &picked, t.text_secondary);
                }
                // How this GIF plays, whatever the timeline does.
                crate::widgets::label(ui, tr("Playback"), t.text_secondary);
                if let Some(i) = crate::widgets::segmented_text(ui, &[tr("Play once"), tr("Loop")], usize::from(*looping)) {
                    *looping = i == 1;
                }
                let chosen = frames.len() <= 1 || node.is_some();
                let max = figcraft_engine::cmd::animation::MAX_GIF_FPS;
                let rates = if *fps > max {
                    let why = i18n::trf(
                        "A GIF plays at most {max} frames a second, so it can't keep every frame of this {fps} fps timeline. Export it at a lower rate; the frames in between are left out.",
                        &[("max", &max), ("fps", &*fps)],
                    );
                    ui.caption(egui::RichText::new(why).color(t.text_secondary));
                    gif_rates(*fps).into_iter().map(Some).collect()
                } else {
                    vec![None]
                };
                ui.horizontal(|ui| {
                    for rate in rates {
                        let label = match rate {
                            Some(r) => i18n::trf("Export at {fps} fps", &[("fps", &r)]),
                            None => tr("Export GIF").to_string(),
                        };
                        if crate::widgets::button(ui, &label, true, chosen).clicked() && chosen {
                            gif_at = Some((*doc, *page, *node, rate, *looping));
                        }
                    }
                });
            }
            #[cfg(not(target_arch = "wasm32"))]
            MenuInput::VideoExport { doc, page, format, fps, quality, node } => {
                let mut number = |name, id, value, max| {
                    ui.horizontal(|ui| {
                        crate::widgets::label(ui, name, t.text_secondary);
                        match crate::widgets::number_field(ui, id, crate::widgets::Lead::Named(name), Some(value), "", 56.0, 1.0) {
                            Some(crate::widgets::FieldEdit::Set(v) | crate::widgets::FieldEdit::Scrub(v, _)) if v.is_finite() => v.round().clamp(1.0, max),
                            _ => value,
                        }
                    }).inner
                };
                let max_fps = f64::from(figcraft_doc::anim::motion::TimelineSettings::MAX_FPS);
                *fps = number(tr("Frames per second"), egui::Id::unique("menu_input_video_fps"), f64::from(*fps), max_fps) as u32;
                *quality = number(tr("Quality"), egui::Id::unique("menu_input_video_quality"), f64::from(*quality), 100.0) as u8;
                if crate::widgets::button(ui, tr("Export video"), true, true).clicked() {
                    video_at = Some((*doc, *page, *format, *fps, *quality, *node));
                }
            }
        }
    });
    #[cfg(not(target_arch = "wasm32"))]
    if let Some((doc, page, format, fps, quality, node)) = video_at {
        crate::menus::export_video_at(app, doc, page, format, fps, quality, node);
        return;
    }
    if let Some((doc, page, node, rate, looping)) = gif_at {
        crate::menus::export_motion_gif_at(app, doc, page, node, rate, looping);
    } else if let Some((id, params)) = action {
        let from_states = id == "motion.fromStates";
        let saved = app.run(id, params);
        if let Some(out) = &saved
            && from_states
        {
            states_keyed(app, out);
        }
        // A refused name (too long, a built-in's) stays in the dialog to change.
        if let (Some(out), MenuInput::SaveTemplate { name, .. }) = (&saved, &input) {
            // An image left out is said, not hidden behind "Saved".
            let warnings = || out.get("warnings").and_then(serde_json::Value::as_array).into_iter().flatten().filter_map(serde_json::Value::as_str);
            // Where the preferences aren't kept (the browser), it lasts only while this runs.
            let session = || (out["kept"] == "session").then(|| tr("It lasts until FigCraft closes: preferences aren't kept here").to_string());
            app.toast_tr(|| {
                std::iter::once(crate::i18n::trf("Saved “{name}” as a template", &[("name", &name.trim())]))
                    .chain(session())
                    .chain(warnings().map(str::to_string))
                    .collect::<Vec<_>>()
                    .join(". ")
            });
        } else if saved.is_none() && matches!(input, MenuInput::SaveTemplate { .. }) {
            if let MenuInput::SaveTemplate { name, confirm } = &mut input {
                // A name another window saved since this one read its templates is asked about too.
                *confirm = !*confirm && figcraft_engine::board_own_templates::has(&app.session, name);
            }
            app.ui.menu_input = Some(input);
        }
    } else if open {
        app.ui.menu_input = Some(input);
    }
}

/// The Save as template dialog's name field.
fn template_name_id() -> egui::Id {
    egui::Id::unique("menu_input_template_name")
}
