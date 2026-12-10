//! The text-input limit in craft-ui protects editors. The canvas imports SVG and CSS documents as layers
//! and needs their complete source. Keep it only for the viewport and pass of its event.

use craft_ui::runtime::egui::input::INPUT_TEXT_LIMIT;
use egui::{Context, Event, RawInput, Ui, ViewportIdMap};

#[derive(Default)]
pub(super) struct CanvasPaste {
    // (byte length of the event after the character limit, original document), in input order.
    documents: ViewportIdMap<Vec<(usize, String)>>,
}

impl egui::Plugin for CanvasPaste {
    fn debug_name(&self) -> &'static str {
        "FigCraft canvas paste"
    }

    fn input_hook(&mut self, _ctx: &Context, input: &mut RawInput) {
        for event in &mut input.events {
            if let Event::Paste(text) = event
                && text.len() > INPUT_TEXT_LIMIT
                && (figcraft_engine::looks_like_svg(text) || figcraft_engine::cmd::edit::has_design_css_prefix(text))
                && let Some((end, _)) = text.char_indices().nth(INPUT_TEXT_LIMIT)
            {
                // Move the original out of the field's event; leave exactly what the runtime
                // would give the field, including when the cutoff falls after non-ASCII text.
                let prefix = text[..end].to_owned();
                self.documents.entry(input.viewport_id).or_default().push((end, std::mem::replace(text, prefix)));
            }
        }
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        self.documents.remove(&ui.ctx().viewport_id());
    }
}

/// Called only for a paste event that actually reached the canvas shortcut handler.
pub(crate) fn full_canvas_event(app: &crate::FigApp, ctx: &Context, text: &str) -> Option<String> {
    if text.len() < INPUT_TEXT_LIMIT {
        return None;
    }
    let plugin = ctx.plugin_opt::<CanvasPaste>()?;
    let mut plugin = plugin.lock();
    let documents = plugin.documents.get_mut(&ctx.viewport_id())?;
    let at = documents.iter().position(|(end, full)| *end == text.len() && full.starts_with(text))?;
    let original = documents.remove(at).1;
    if figcraft_engine::looks_like_svg(text)
        || (!app.session.doc().is_ok_and(figcraft_engine::board::is_board) && figcraft_engine::cmd::edit::looks_like_design_css(&original))
    {
        Some(original)
    } else {
        None
    }
}
