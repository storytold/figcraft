//! A direct request from the composer. Never include chat history, selections or attachments.
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use base64::Engine as _;
use figcraft_agent::images::Error;
use serde_json::json;

use crate::FigApp;
use crate::i18n::{tr, trf};

pub(super) struct Job {
    window: u64,
    doc: u64,
    conversation: Option<String>,
    page: figcraft_doc::NodeId,
    centre: (f64, f64),
    prompt: String,
    result: Receiver<Result<(String, u32, u32), Error>>,
}

fn editable(app: &FigApp) -> bool {
    !app.control_synthetic
        && !app.chat.read_only
        && app.ui.right_tab != crate::RightTab::Inspect
        && app.ui.view_only.is_none()
        && app.session.ds().is_ok_and(|d| d.preview.is_none() && app.session.live_read_only(d.uid).is_none())
}

pub(super) fn start(app: &mut FigApp) {
    if app.chat.image_job.is_some() || !editable(app) {
        app.toast(tr("Open an editable file to generate an image."));
        return;
    }
    let Some(provider) = app.chat.agents.active().filter(|p| p.offers_images()).cloned() else { return };
    let (Ok(ds), Ok(page)) = (app.session.ds(), app.session.page()) else { return };
    let (doc, centre) = (ds.uid, (ds.view.cx, ds.view.cy));
    let prompt = app.chat.draft.trim().to_owned();
    let window = app.windows.current;
    let (tx, result) = channel();
    let (text, wake) = (prompt.clone(), app.ui_context.clone());
    let spawned = std::thread::Builder::new().name("generate-image".into()).spawn(move || {
        let reply = provider.generate_image(&text).and_then(|data| {
            let bytes = base64::engine::general_purpose::STANDARD.decode(&data).map_err(|_| Error::NoImage)?;
            let (w, h) = figcraft_render::images::dimensions(&bytes).ok_or(Error::NoImage)?;
            if !(1..=4096).contains(&w) || !(1..=4096).contains(&h) {
                return Err(Error::Large);
            }
            Ok((data, w, h))
        });
        let _ = tx.send(reply);
        if let Some(ctx) = wake {
            ctx.request_repaint_of(crate::windows::viewport(window));
            // The main window also retires a job whose window was closed in the meantime.
            if window != 0 {
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
        }
    });
    if spawned.is_err() {
        app.toast(tr("Could not start image generation."));
        return;
    }
    app.chat.image_job = Some(Job { window, doc, conversation: app.chat.conv(), page, centre, prompt, result });
    app.toast(tr("Generating the image…"));
}

fn failure(e: Error) -> String {
    match e {
        Error::Status(status) => trf("The image provider refused the request (HTTP {status}).", &[("status", &status)]),
        Error::Prompt => tr("Enter an image description of up to 4,000 characters.").to_owned(),
        Error::Endpoint => tr("Use an HTTPS image endpoint or a local server.").to_owned(),
        Error::NoModel => tr("Choose an image model under Advanced.").to_owned(),
        Error::Request => tr("Could not reach the image provider.").to_owned(),
        Error::NoImage => tr("The provider returned no readable inline image.").to_owned(),
        Error::Large => tr("The image exceeds 4,096 pixels on a side or the response exceeds 16 MiB.").to_owned(),
    }
}

pub(super) fn poll(app: &mut FigApp) {
    let Some(job) = &app.chat.image_job else { return };
    // Every window polls the shared composer. Leave the reply queued for the window
    // that requested it, even if another window draws first.
    if app.windows.current != job.window && app.windows.exists(job.window) {
        return;
    }
    // Never fold placement into an unrelated gesture.
    if app.session.ds().is_ok_and(|d| d.interaction.is_some()) {
        return;
    }
    let reply = match job.result.try_recv() {
        Ok(r) => r,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => Err(Error::Request),
    };
    let Some(job) = app.chat.image_job.take() else { return };
    let (data, w, h) = match reply {
        Ok(image) => image,
        Err(e) => return app.toast(failure(e)),
    };
    if app.windows.current != job.window
        || !editable(app)
        || app.session.ds().ok().map(|d| d.uid) != Some(job.doc)
        || app.session.page().ok() != Some(job.page)
    {
        app.toast(tr("The original page is no longer active and editable. The image was not placed."));
        return;
    }
    let (x, y) = (job.centre.0 - f64::from(w) / 2.0, job.centre.1 - f64::from(h) / 2.0);
    if app.run("image.place", json!({"data":data,"x":x,"y":y,"width":w,"height":h})).is_some() {
        if app.chat.conv() == job.conversation && app.chat.draft.trim() == job.prompt {
            app.chat.draft.clear();
        }
        app.toast(tr("Placed the generated image."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_model_is_opt_in_and_the_composer_names_the_action() {
        use crate::component_swap_default_tests::tree;
        let mut u = crate::layers_drag_tests::Ui::new(figcraft_engine::Session::new());
        u.app.chat.ensure_loaded(None);
        let mut config = json!({"name":"Local","model":"chat","baseUrl":"http://127.0.0.1:1/v1"});
        u.app.chat.agents.providers.push(serde_json::from_value(config.clone()).unwrap());
        u.app.chat.draft = "A mountain".into();
        u.app.ui.left_tab = crate::LeftTab::Agent;
        u.ctx.enable_accesskit();
        u.frame(vec![]);
        let offered = |u: &mut crate::layers_drag_tests::Ui| {
            tree(u).iter().any(|n| n.role() == egui::accesskit::Role::Button && n.label() == Some("Generate image"))
        };
        assert!(!offered(&mut u));
        config["imageModel"] = json!("illustration");
        u.app.chat.agents.providers[0] = serde_json::from_value(config).unwrap();
        u.frame(vec![]);
        assert!(offered(&mut u));
    }

    fn request(answer: serde_json::Value) -> FigApp {
        request_model(answer, "illustration", None)
    }

    fn request_model(answer: serde_json::Value, model: &str, format: Option<&str>) -> FigApp {
        use std::io::Write;
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            use std::time::{Duration, Instant};
            listener.set_nonblocking(true).unwrap();
            let until = Instant::now() + Duration::from_secs(10);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
                    Err(e) => panic!("waiting for the image request: {e}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let (line, body) = crate::chat_tests::read_request(&stream);
            let answer = answer.to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            )
            .unwrap();
            (line, serde_json::from_slice::<serde_json::Value>(&body).unwrap())
        });
        let mut provider = figcraft_agent::Provider::new("Local", figcraft_agent::ApiKind::OpenAiCompletions, &base);
        provider.model = "chat".into();
        provider.image_model = model.into();
        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        app.chat.ensure_loaded(None);
        app.chat.agents.providers.push(provider);
        app.chat.draft = "  A mountain  ".into();
        start(&mut app);
        assert!(app.chat.image_job.is_some());
        let (line, body) = server.join().unwrap();
        assert!(line.starts_with("POST /v1/images/generations "));
        assert_eq!(body["model"], model);
        assert_eq!(body.get("response_format"), format.map(|s| json!(s)).as_ref());
        assert_eq!(body["prompt"], "A mountain");
        assert!(body.get("messages").is_none());
        app
    }

    fn finish(app: &mut FigApp) {
        use std::time::{Duration, Instant};
        let until = Instant::now() + Duration::from_secs(10);
        while app.chat.image_job.is_some() && Instant::now() < until {
            poll(app);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(app.chat.image_job.is_none());
    }

    fn image() -> serde_json::Value {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(4, 3).write_to(&mut png, image::ImageFormat::Png).unwrap();
        json!({"data":[{"b64_json":base64::engine::general_purpose::STANDARD.encode(png.into_inner())}]})
    }

    #[test]
    fn one_generated_image_is_one_undo_step_and_a_later_draft_survives() {
        let mut app = request(image());
        let before = app.session.doc().unwrap().nodes().count();
        app.chat.draft = "A lake".into();
        finish(&mut app);
        assert_eq!(app.session.doc().unwrap().nodes().count(), before + 1);
        assert_eq!(app.chat.draft, "A lake");
        app.session.undo().unwrap();
        assert_eq!(app.session.doc().unwrap().nodes().count(), before);
    }

    #[test]
    fn a_second_window_cannot_consume_the_requested_inline_picture() {
        let mut app = request_model(image(), "dall-e-3", Some("b64_json"));
        // Ensure the result is ready before the other window draws.
        let (tx, ready) = channel();
        let job = app.chat.image_job.as_mut().unwrap();
        tx.send(job.result.recv_timeout(std::time::Duration::from_secs(10)).unwrap()).unwrap();
        job.result = ready;
        let ctx = crate::framework::headless_context();
        ctx.set_embed_viewports(false);
        let before = app.session.doc().unwrap().nodes().count();
        let main = app.session.active;
        let other = crate::windows::open(&mut app, &ctx, None, None, None).unwrap();
        app.session.execute("doc.switch", &json!({"index": main})).unwrap();
        crate::windows::as_window(&mut app, other, poll).unwrap();
        assert!(app.chat.image_job.is_some());
        finish(&mut app);
        assert_eq!(app.session.doc().unwrap().nodes().count(), before + 1);
    }

    #[test]
    fn a_url_only_response_or_a_file_switch_places_nothing() {
        for switched in [false, true] {
            let mut app = request(if switched { image() } else { json!({"data":[{"url":"https://example.invalid/image"}]}) });
            if switched {
                app.session.execute("file.new", &json!({})).unwrap();
            }
            let before = app.session.doc().unwrap().nodes().count();
            finish(&mut app);
            assert_eq!(app.session.doc().unwrap().nodes().count(), before);
            assert_eq!(app.chat.draft.trim(), "A mountain");
            assert!(app.ui.toast.as_ref().is_some_and(|(m, _)| m.contains(if switched { "original page" } else { "inline image" })));
        }
    }
}
