//! Normal desktop clipboard paste. External access is available only from the real user paste
//! path. Engine execution, automation and the browser accept explicit pixels and never use
//! profile credentials or perform an implicit download.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use crate::{
    FigApp,
    i18n::{tr, trf, trn},
};

#[cfg(not(target_arch = "wasm32"))]
mod appearances;
#[cfg(not(target_arch = "wasm32"))]
mod desktop;
#[cfg(not(target_arch = "wasm32"))]
mod remote_appearances;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use desktop::{State, poll, preferences};

pub fn paste(
    app: &mut FigApp,
    bytes: Vec<u8>,
    source: Option<figcraft_engine::cmd::edit::DesignClipboardMetadata>,
    text: String,
    at: Option<(f64, f64)>,
) {
    let mut params = json!({"data": STANDARD.encode(&bytes)});
    if let Some(source) = &source {
        params["fileKey"] = json!(source.file);
    }
    if let Some((x, y)) = at {
        params["x"] = json!(x);
        params["y"] = json!(y);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(source) = source {
        return desktop::start(app, app.services.design_image_dir(), source, bytes, params, text);
    }
    finish(app, params, text, Some(crate::i18n::tr_noop("The clipboard has no usable source file or image connection.")));
}

fn finish(app: &mut FigApp, params: Value, text: String, issue: Option<&str>) {
    let Some(r) = app.run_user("edit.pasteDesignLayers", params) else { return };
    app.ui.last_copy = Some(text);
    app.ui.last_copy_generation = app.session.clipboard.layers_generation;
    let missing: Vec<_> = r["missingImages"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !missing.is_empty() {
        let layers = missing.join(", ");
        let mut note = trf("Pasted design layers; the clipboard didn't carry the images of: {layers}", &[("layers", &layers)]);
        // The notifications the control channel reads stay in English.
        let mut english = format!("Pasted design layers; the clipboard didn't carry the images of: {layers}");
        if let Some(issue) = issue {
            let why = tr(issue);
            note.push(' ');
            note.push_str(why);
            english.push(' ');
            english.push_str(issue);
            if let Some(report) = &mut app.ui.import_report {
                report.notes.push(issue.to_owned());
                report.shown.push(why.to_string());
                report.note_count += 1;
            }
        }
        app.toast_translated(note, english);
    } else if let Some(n) = r["warnings"].as_array().map(Vec::len).filter(|n| *n != 0) {
        app.toast(trn("Pasted design layers; {n} kinds of content were left out", n, &[]));
    }
}
