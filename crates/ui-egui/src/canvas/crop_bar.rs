//! Crop mode's bar, floating over the image being cropped (`image.crop`): an aspect-ratio menu
//! (`image.cropRatio`; resizing the layer then keeps that ratio until Free is chosen), a slider
//! that zooms the image within the crop (`image.cropZoom`) and Resize to fit, which sizes the
//! layer to the whole image (`image.resizeToFit`). Each change is one undo step.

use egui::{Id, Rect, UiBuilder, pos2, vec2};
use figcraft_engine::cmd::image::{CROP_ZOOM_MAX, crop_zoom_of};
use serde_json::json;

use crate::FigApp;
use crate::board_bar::{OPEN_W, PART_END, bar, button_part, divider, menu_button, place};
use crate::i18n::{tr, tr_noop};
use crate::theme::Tokens;
use crate::widgets;

/// The aspect ratios the menu offers: the `ratio` `image.cropRatio` takes (`None`: Free, which
/// keeps none), and the name the menu shows.
pub(crate) const RATIOS: [(Option<&str>, &str); 5] =
    [(None, tr_noop("Free")), (Some("original"), tr_noop("Original")), (Some("1:1"), "1:1"), (Some("4:3"), "4:3"), (Some("16:9"), "16:9")];

/// The ratio menu's width: its longest name ("Original") and the chevron.
const RATIO_W: f32 = 92.0;
/// The zoom slider's width.
const SLIDER_W: f32 = 120.0;
const HEIGHT: f32 = 40.0;

/// The bar over the image in crop mode, while the file can be edited.
pub(crate) fn show(app: &mut FigApp, ctx: &egui::Context) {
    if app.session.active_read_only().is_some() {
        return;
    }
    let (Some((id, rect, around)), Some((_, index))) = (crate::handles::crop_mode_image(app), app.ui.crop) else { return };
    let t = Tokens::get(ctx);
    let size = vec2(8.0 + RATIO_W + PART_END + SLIDER_W + PART_END + OPEN_W, HEIGHT);
    let at = place(around, size, app.canvas.rect);
    egui::Area::new(Id::unique("crop_bar")).fixed_pos(at).order(egui::Order::Middle).show(ctx, |ui| {
        let r = bar(ui, size, &t);
        let cy = r.center().y;
        let x = r.min.x + 8.0;
        let name = RATIOS.iter().find(|(k, _)| *k == app.ui.crop_ratio).map_or("", |(_, n)| tr(n));
        let tip = tr("Aspect ratio");
        let resp = menu_button(ui, (pos2(x, cy), RATIO_W), "crop_ratio", (tip, &format!("{tip} {name}")), name, &t);
        crate::right::menu_popup(&resp).show(|ui| {
            for (key, label) in RATIOS {
                if crate::right::menu_check(ui, app.ui.crop_ratio == key, tr(label), "") {
                    // A ratio is kept from when the layer takes it.
                    if key.is_none_or(|ratio| app.run("image.cropRatio", json!({"ids": [id], "index": index, "ratio": ratio})).is_some()) {
                        app.ui.crop_ratio = key;
                    }
                    ui.close();
                }
            }
        });
        let x = divider(x + RATIO_W);
        let zoom = crop_zoom_of(rect).clamp(1.0, CROP_ZOOM_MAX);
        let field = Rect::from_min_size(pos2(x, cy - 12.0), vec2(SLIDER_W, 24.0));
        let slid = ui
            .scope_builder(UiBuilder::new().max_rect(field), |ui| {
                widgets::slider(ui, Id::unique("crop_zoom"), 1.0..=CROP_ZOOM_MAX, None, Some(zoom), SLIDER_W, tr("Zoom"))
            })
            .inner;
        if let Some((v, done)) = slid {
            // A double-click goes back to the image just covering the layer.
            let params = json!({"ids": [id], "index": index, "zoom": v.unwrap_or(1.0)});
            if done {
                app.run("image.cropZoom", params);
                let _ = app.session.commit_interaction();
            } else {
                // A drag is one undo step.
                let _ = app.session.begin_interaction("Zoom image in crop");
                let _ = app.session.execute("image.cropZoom", &params);
            }
        }
        let x = divider(x + SLIDER_W);
        let fit = ("image.resizeToFit", json!({"ids": [id], "index": index}));
        // The box takes the image's own shape, so no chosen ratio holds any more.
        if button_part(app, ui, ("crop_fit", tr("Resize to fit")), fit, pos2(x, cy), &t) {
            app.ui.crop_ratio = None;
        }
    });
}
