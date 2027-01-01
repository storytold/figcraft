//! System clipboard transfer for local styles and their referenced images.

use std::collections::{BTreeMap, BTreeSet};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use figcraft_color::{Paint, PaintKind};
use figcraft_doc::{Document, Style, StyleKind};
use figcraft_engine::cmd::edit::design_images as image_limits;
use serde_json::{Value, json};

use crate::FigApp;
use crate::i18n::{tr, tr_noop};

/// What Copy style puts on the system clipboard before the style's JSON. It starts as our clipboard
/// marker does, so a paste never makes a text layer of it.
pub(crate) const STYLE_CLIP: &str = "figcraft://clipboard/style\n";

/// Copy style `s` to the system clipboard as a definition any file can paste ([`paste_style`]).
pub(super) fn copy_style(app: &mut FigApp, s: &Style, doc: &Document) {
    // Injected input never replaces what the user copied, layers included.
    if app.control_synthetic {
        return;
    }
    // Its variable bindings name this file's variables: the copy keeps their resolved values.
    let def = Style { bound: Default::default(), ..s.clone() };
    let mut images = BTreeMap::new();
    let mut keys = BTreeSet::new();
    figcraft_doc::paint_images(style_paints(&def.kind), &mut keys);
    let mut remaining = image_limits::MAX_TOTAL;
    if keys.len() > image_limits::MAX_COUNT {
        app.show_error_tr(|| tr("Could not copy the style's image data."));
        return;
    }
    for key in keys {
        let limit = remaining.min(image_limits::MAX_BYTES);
        let Some(data) = doc.images.get(&key).filter(|d| d.byte_len() <= limit as u64).and_then(|d| d.bytes()).filter(|b| b.len() <= limit) else {
            app.show_error_tr(|| tr("Could not copy the style's image data."));
            return;
        };
        remaining -= data.len();
        images.insert(key, STANDARD.encode(&*data));
    }
    if let Ok(text) = serde_json::to_string(&StyleClip { def, images }) {
        app.clipboard_set_text(&format!("{STYLE_CLIP}{text}"));
        // The system clipboard no longer holds our layers: a paste that can't read it pastes none.
        app.ui.last_copy = None;
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StyleClip {
    #[serde(flatten)]
    def: Style,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    images: BTreeMap<String, String>,
}

fn style_paints(kind: &StyleKind) -> &[Paint] {
    match kind {
        StyleKind::Paint { paints } => paints,
        StyleKind::Text { style, .. } => style.fills.as_deref().unwrap_or_default(),
        _ => &[],
    }
}

/// A recognized marker always consumes the paste, even if the clipboard text was truncated.
pub(crate) fn paste_style(app: &mut FigApp, text: &str) -> bool {
    let Some(payload) = text.strip_prefix(STYLE_CLIP) else { return false };
    if crate::menus::dev_mode_refuses(app, "style.create") {
        return true;
    }
    let clip = (payload.len() <= 2 * image_limits::MAX_TOTAL).then(|| serde_json::from_str(payload).ok()).flatten();
    let Some(StyleClip { mut def, images }) = clip else {
        app.show_error_tr(|| tr("Could not read the copied style."));
        return true;
    };
    // The undo history keeps the English name of a step, as for the engine's own commands.
    let result = app.session.grouped(tr_noop("Paste style"), |session| {
        import_images(session.doc_mut()?, &mut def.kind, images)?;
        session.execute("style.create", &create_params(&def))
    });
    match result {
        Ok(created) => {
            if let (Ok(ds), Some(id)) = (app.session.ds(), created["id"].as_str()) {
                app.ui.pasted_styles.retain(|uid, _| app.session.docs.iter().any(|ds| ds.uid == *uid));
                let ids = app.ui.pasted_styles.entry(ds.uid).or_default();
                ids.insert(id.to_owned());
            }
        }
        Err(e) => app.failed("style.create", &e),
    }
    true
}

fn import_images(doc: &mut Document, kind: &mut StyleKind, mut images: BTreeMap<String, String>) -> figcraft_engine::Result<()> {
    let paints = match kind {
        StyleKind::Paint { paints } => paints.as_mut_slice(),
        StyleKind::Text { style, .. } => style.fills.as_deref_mut().unwrap_or_default(),
        _ => &mut [],
    };
    let mut hashes = BTreeMap::<String, String>::new();
    let mut remaining = image_limits::MAX_TOTAL;
    let invalid = || figcraft_engine::EngineError::Other(tr_noop("Could not read the copied style.").into());
    if images.len() > image_limits::MAX_COUNT {
        return Err(invalid());
    }
    let mut import = |key: &mut String| -> figcraft_engine::Result<()> {
        if let Some(hash) = hashes.get(key) {
            key.clone_from(hash);
            return Ok(());
        }
        let Some(encoded) = images.remove(key) else {
            // A clipboard from an older version carries only the key.
            return doc.images.get(key).filter(|d| d.bytes_available()).map(|_| ()).ok_or_else(invalid);
        };
        let limit = remaining.min(image_limits::MAX_BYTES);
        if encoded.len() > limit.div_ceil(3) * 4 {
            return Err(invalid());
        }
        let bytes = STANDARD.decode(encoded).map_err(|_| invalid())?;
        if bytes.len() > limit {
            return Err(invalid());
        }
        remaining -= bytes.len();
        let (hash, _, _) = figcraft_engine::cmd::create::add_readable_image(doc, bytes).map_err(figcraft_engine::EngineError::Other)?;
        hashes.insert(std::mem::replace(key, hash.clone()), hash);
        Ok(())
    };
    for paint in paints {
        if let PaintKind::Image(img) = &mut paint.kind {
            let linked = img.rendition.as_ref().is_some_and(|r| r.original == img.image);
            import(&mut img.image)?;
            if let Some(r) = &mut img.rendition {
                if linked {
                    r.original.clone_from(&img.image);
                }
                import(&mut r.image)?;
            }
        }
    }
    if !images.is_empty() {
        return Err(invalid());
    }
    Ok(())
}

fn create_params(def: &Style) -> Value {
    let value = match &def.kind {
        StyleKind::Paint { paints } => json!(paints),
        StyleKind::Effect { effects } => json!(effects),
        StyleKind::Grid { grids } => json!(grids),
        StyleKind::Animation { animation } => json!(animation),
        // `style.create` takes a text style's character and paragraph values in one object.
        StyleKind::Text { style, paragraph } => {
            let mut v = json!(style);
            if let (Some(m), Value::Object(p)) = (v.as_object_mut(), json!(paragraph)) {
                m.extend(p);
            }
            v
        }
    };
    json!({"type": def.kind.type_name(), "name": def.name, "description": def.description, "value": value})
}
