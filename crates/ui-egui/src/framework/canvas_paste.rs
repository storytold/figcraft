//! The text-input limit in craft-ui protects editors. The canvas imports SVG and CSS documents as layers
//! and needs their complete source. Keep it only for the viewport and pass of its event.

use crate::widgets::style_picker::STYLE_CLIP;
use craft_ui::runtime::egui::input::INPUT_TEXT_LIMIT;
use egui::{Context, Event, RawInput, Ui, ViewportIdMap};

#[derive(Default)]
pub(super) struct CanvasPaste {
    // (byte length of the event after the character limit, original document), in input order.
    documents: ViewportIdMap<Vec<(String, Option<String>)>>,
}

impl egui::Plugin for CanvasPaste {
    fn debug_name(&self) -> &'static str {
        "FigCraft canvas paste"
    }

    fn input_hook(&mut self, _ctx: &Context, input: &mut RawInput) {
        for event in &mut input.events {
            let Event::Paste(text) = event else { continue };
            if text.len() < INPUT_TEXT_LIMIT {
                continue;
            }
            let Some((end, _)) = text.char_indices().nth(INPUT_TEXT_LIMIT) else {
                // Record exact-length events too: a later document may have the same prefix.
                self.documents.entry(input.viewport_id).or_default().push((text.clone(), None));
                continue;
            };
            let capture =
                text.starts_with(STYLE_CLIP) || figcraft_engine::looks_like_svg(text) || figcraft_engine::cmd::edit::has_design_css_prefix(text);
            let prefix = text[..end].to_owned();
            let original = capture.then(|| std::mem::replace(text, prefix.clone()));
            self.documents.entry(input.viewport_id).or_default().push((prefix, original));
        }
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        self.documents.remove(&ui.ctx().viewport_id());
    }
}

/// Called only for a paste event that actually reached the canvas shortcut handler.
pub(crate) fn full_canvas_event(app: &crate::FigApp, ctx: &Context, text: &str) -> (Option<String>, bool) {
    let recover = || {
        if text.len() < INPUT_TEXT_LIMIT {
            return None;
        }
        let plugin = ctx.plugin_opt::<CanvasPaste>()?;
        let mut plugin = plugin.lock();
        let documents = plugin.documents.get_mut(&ctx.viewport_id())?;
        let at = documents.iter().position(|(prefix, _)| prefix == text)?;
        documents.remove(at).1
    };
    let Some(original) = recover() else { return (None, true) };
    if original.starts_with(STYLE_CLIP)
        || figcraft_engine::looks_like_svg(&original)
        || (!app.session.doc().is_ok_and(figcraft_engine::board::is_board) && figcraft_engine::cmd::edit::looks_like_design_css(&original))
    {
        (Some(original), true)
    } else {
        (None, false)
    }
}
