use super::{Context, FigApp, Tokens, i18n, json, tr, window};

/// Values collected by a menu or Actions command before dispatching it to the engine.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuInput {
    Link(String),
    /// The address of a web page to open as a design.
    WebPage(String),
    Offset(f64),
    MoveToPage,
}

/// Menus and Actions cannot pass a value themselves. Gather it here, then run the regular
/// command so the same validation and undo behaviour apply as for programmatic callers.
pub(super) fn menu_input_dialog(app: &mut FigApp, ctx: &Context) {
    let Some(mut input) = app.ui.menu_input.take() else { return };
    let t = Tokens::get(ctx);
    let title = match &input {
        MenuInput::Link(_) => i18n::command("text.link", "Create link"),
        MenuInput::WebPage(_) => i18n::command("file.openWebPage", "Open web page"),
        MenuInput::Offset(_) => i18n::command("vector.offset", "Offset path"),
        MenuInput::MoveToPage => i18n::command("object.moveToPage", "Move to page"),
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
            MenuInput::WebPage(url) => {
                crate::widgets::label(ui, tr("The page opens as a new file. Scripts don't run, and images become placeholders."), t.text_secondary);
                ui.horizontal(|ui| {
                    let field = crate::widgets::text_input(ui, egui::Id::unique("menu_input_web_page"), url, 250.0, "https://");
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let ok = !url.trim().is_empty();
                    if (crate::widgets::button(ui, tr("Open"), true, ok).clicked() || enter) && ok {
                        action = Some(("file.openWebPage", json!({"url": url.trim(), "background": true})));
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
        if id == "file.openWebPage" {
            // Fetched and converted on a thread of its own, so the window stays responsive:
            // [`web_page_progress`] shows how it goes and opens the page when it is done.
            cancel_web_page(app);
            let url = params["url"].as_str().unwrap_or_default().to_string();
            if let Some(job) = app.run_user(id, params).and_then(|r| r["job"].as_u64()) {
                app.ui.web_page_job = Some(WebPageJob { job, url, converting: false, sheets: 0 });
            }
            return;
        }
        app.run(id, params);
    } else if open {
        app.ui.menu_input = Some(input);
    }
}

/// A web page being opened in the background (File ▸ Open web page…).
#[derive(Clone, Debug, PartialEq)]
pub struct WebPageJob {
    /// The engine's job number.
    pub job: u64,
    pub url: String,
    /// Fetched: its style sheets are being read and its layers made.
    pub converting: bool,
    /// Style sheets read so far.
    pub sheets: u64,
}

/// How often a page being opened is checked on.
const WEB_PAGE_POLL: std::time::Duration = std::time::Duration::from_millis(150);

/// Stop opening the web page in the background, if one is; whether one was.
pub(crate) fn cancel_web_page(app: &mut FigApp) -> bool {
    let Some(job) = app.ui.web_page_job.take() else { return false };
    // A job that already ended has nothing to stop.
    let _ = app.session.execute("file.openWebPage", &json!({"job": job.job, "cancel": true}));
    true
}

/// Check on the web page being opened in the background, showing how it goes with a way to
/// cancel it. A finished page opens here, on the window's own thread, with its import report.
pub(super) fn web_page_progress(app: &mut FigApp, ctx: &Context) {
    let Some(mut job) = app.ui.web_page_job.take() else { return };
    // A failure shows as any command's does.
    let Some(result) = app.run_user("file.openWebPage", json!({"job": job.job})) else { return };
    if result.get("index").is_some() {
        app.ui.home = false;
        return;
    }
    job.converting = result["state"] == "converting";
    job.sheets = result["sheets"].as_u64().unwrap_or(0);
    let t = Tokens::get(ctx);
    let mut open = true;
    let mut cancel = false;
    window(&i18n::command("file.openWebPage", "Open web page"), ctx).open(&mut open).show(ctx, |ui| {
        ui.set_width(320.0);
        crate::widgets::label(ui, &job.url, t.text);
        ui.horizontal(|ui| {
            ui.spinner();
            let status = if job.converting { tr("Converting the page…") } else { tr("Fetching the page…") };
            crate::widgets::label(ui, status, t.text_secondary);
        });
        if job.sheets > 0 {
            crate::widgets::label(ui, &i18n::trf("Style sheets read: {n}", &[("n", &job.sheets)]), t.text_secondary);
        }
        cancel = crate::widgets::button(ui, tr("Cancel"), false, true).clicked();
    });
    app.ui.web_page_job = Some(job);
    if cancel || !open {
        cancel_web_page(app);
    } else {
        ctx.request_repaint_after(WEB_PAGE_POLL);
    }
}
