use super::FigApp;

impl FigApp {
    /// Put `text` on the system clipboard. Input injected through the control channel never
    /// replaces what the user copied: this also applies to images and named SVG below.
    pub(crate) fn clipboard_set_text(&mut self, text: &str) {
        if self.control_synthetic {
            return;
        }
        self.ui.last_design_copy = None;
        self.services.clipboard_set_text(text);
    }

    /// Mirror a design selection with its suggested file name.
    pub(crate) fn clipboard_set_svg(&mut self, svg: &str, name: &str) {
        if !self.control_synthetic {
            self.ui.last_design_copy = None;
            self.services.clipboard_set_svg(svg, name);
        }
    }

    /// Mirror native Figma clipboard HTML without replacing the user's clipboard on synthetic input.
    /// Returns whether the HTML was written; `false` falls back to the SVG or text mirror.
    pub(crate) fn clipboard_set_design(&mut self, html: &str, text: &str, svg: Option<(&str, &str)>) -> bool {
        !self.control_synthetic && self.services.clipboard_set_design(html, text, svg)
    }

    /// [`Self::clipboard_set_text`] for an image (straight RGBA).
    pub(crate) fn clipboard_set_png(&mut self, width: u32, height: u32, rgba: &[u8]) {
        if self.control_synthetic {
            return;
        }
        self.ui.last_design_copy = None;
        self.services.clipboard_set_png(width, height, rgba);
    }
}
