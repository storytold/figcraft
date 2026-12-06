use super::{Context, FigApp, Tokens, i18n, json, tr, window};

/// Values collected by a menu or Actions command before dispatching it to the engine.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuInput {
    Link(String),
    Offset(f64),
    MoveToPage,
    /// Board ▸ Save as template: the name typed, and whether it asks to replace your template of
    /// that name.
    SaveTemplate {
        name: String,
        confirm: bool,
    },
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
        MenuInput::MoveToPage => i18n::command("object.moveToPage", "Move to page"),
        MenuInput::SaveTemplate { .. } => i18n::command("board.saveTemplate", "Save as template"),
    };
    let mut open = true;
    let mut action: Option<(&str, serde_json::Value)> = None;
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
                            if figcraft_engine::board_own_templates::names(&app.session).any(|n| n.eq_ignore_ascii_case(name.trim())) {
                                *confirm = true;
                            } else {
                                action = Some(("board.saveTemplate", json!({"name": name.trim()})));
                            }
                        }
                    });
                }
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
        }
    });
    if let Some((id, params)) = action {
        let saved = app.run(id, params);
        // A refused name (too long, a built-in's) stays in the dialog to change.
        if let (Some(out), MenuInput::SaveTemplate { name, .. }) = (&saved, &input) {
            // An image left out is said, not hidden behind "Saved".
            let warnings = out.get("warnings").and_then(serde_json::Value::as_array).into_iter().flatten().filter_map(serde_json::Value::as_str);
            let msg = std::iter::once(crate::i18n::trf("Saved “{name}” as a template", &[("name", &name.trim())]))
                .chain(warnings.map(str::to_string))
                .collect::<Vec<_>>()
                .join(". ");
            app.toast(msg);
        } else if saved.is_none() && matches!(input, MenuInput::SaveTemplate { .. }) {
            if let MenuInput::SaveTemplate { confirm, .. } = &mut input {
                *confirm = false;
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
