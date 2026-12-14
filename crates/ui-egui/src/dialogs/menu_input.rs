use super::{Context, FigApp, Tokens, i18n, json, tr, window};

/// Values collected by a menu or Actions command before dispatching it to the engine.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuInput {
    Link(String),
    Offset(f64),
    /// How much Simplify vector simplifies, 0 (least) to 100 (most); see [`simplify_tolerance`].
    Simplify(f64),
    MoveToPage,
    /// The frame Motion keys the selected frame's layers towards (`motion.fromStates`).
    MotionFromStates,
    /// The lower frame rate to export `page`'s timeline (at `fps`, faster than a GIF plays) as a
    /// GIF at (`motion.export {format: "gif", fps}`).
    GifRate {
        page: figcraft_doc::NodeId,
        fps: u32,
    },
}

/// The rates [`MenuInput::GifRate`] offers for a timeline at `fps`: the fastest that keeps whole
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
    let keyed = i18n::trf("Layers keyed: {count}", &[("count", &count("layers"))]);
    let toast = match count("unmatched") {
        0 => keyed,
        n => format!("{keyed} · {}", i18n::trf("Without a match: {count}", &[("count", &n)])),
    };
    app.toast(toast);
}

/// Menus and Actions cannot pass a value themselves. Gather it here, then run the regular
/// command so the same validation and undo behaviour apply as for programmatic callers.
pub(super) fn menu_input_dialog(app: &mut FigApp, ctx: &Context) {
    let Some(mut input) = app.ui.menu_input.take() else { return };
    let t = Tokens::get(ctx);
    let title = match &input {
        MenuInput::Link(_) => i18n::command("text.link", "Create link"),
        MenuInput::Offset(_) => i18n::command("vector.offset", "Offset path"),
        MenuInput::Simplify(_) => i18n::command("vector.simplify", "Simplify vector"),
        MenuInput::MoveToPage => i18n::command("object.moveToPage", "Move to page"),
        MenuInput::MotionFromStates => i18n::command("motion.fromStates", "Keyframes from two states"),
        MenuInput::GifRate { .. } => tr("Export as GIF").into(),
    };
    let mut open = true;
    let mut action: Option<(&str, serde_json::Value)> = None;
    let mut gif_at: Option<(figcraft_doc::NodeId, u32)> = None;
    window(&title, ctx).open(&mut open).show(ctx, |ui| {
        ui.set_width(320.0);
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
            MenuInput::Simplify(amount) => {
                ui.horizontal(|ui| {
                    let id = egui::Id::unique("menu_input_simplify");
                    // A double-click on the slider takes it back to the default.
                    if let Some((v, _)) = crate::widgets::slider(ui, id, 0.0..=100.0, None, Some(*amount), 150.0, tr("Simplify")) {
                        *amount = v.unwrap_or(SIMPLIFY_DEFAULT);
                    }
                    if let Some(crate::widgets::FieldEdit::Set(v) | crate::widgets::FieldEdit::Scrub(v, _)) =
                        crate::widgets::number_field(ui, id.with("field"), crate::widgets::Lead::None, Some(amount.round()), "", 56.0, 1.0)
                    {
                        *amount = if v.is_finite() { v.clamp(0.0, 100.0) } else { SIMPLIFY_DEFAULT };
                    }
                    if crate::widgets::button(ui, tr("Simplify"), true, true).clicked() {
                        action = Some(("vector.simplify", json!({"tolerance": simplify_tolerance(*amount)})));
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
            MenuInput::GifRate { page, fps } => {
                let max = figcraft_engine::cmd::animation::MAX_GIF_FPS;
                let why = i18n::trf(
                    "A GIF plays at most {max} frames a second, so it can't keep every frame of this {fps} fps timeline. Export it at a lower rate; the frames in between are left out.",
                    &[("max", &max), ("fps", &*fps)],
                );
                ui.label(egui::RichText::new(why).color(t.text_secondary));
                ui.horizontal(|ui| {
                    for rate in gif_rates(*fps) {
                        if crate::widgets::button(ui, &i18n::trf("Export at {fps} fps", &[("fps", &rate)]), false, true).clicked() {
                            gif_at = Some((*page, rate));
                        }
                    }
                });
            }
        }
    });
    if let Some((page, rate)) = gif_at {
        crate::menus::export_motion_gif_at(app, page, Some(rate));
    } else if let Some((id, params)) = action {
        let from_states = id == "motion.fromStates";
        if let Some(out) = app.run(id, params)
            && from_states
        {
            states_keyed(app, &out);
        }
    } else if open {
        app.ui.menu_input = Some(input);
    }
}
