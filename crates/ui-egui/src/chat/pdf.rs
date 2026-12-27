//! Render a short PDF locally. The provider receives only the page images left in the composer.

use std::{path::PathBuf, sync::Arc, task::Poll};

use craft_pdf::raster::{Options, RenderCache, render};
use image::ImageEncoder as _;

use super::{Chat, IMAGE_SIDE, MAX_IMAGES};
use crate::i18n::{tr, trf};
use crate::{FigApp, Picked};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_PAGES: usize = 3;

fn model(chat: &Chat) -> Option<(usize, String, String)> {
    let p = chat.agents.active()?;
    (p.vision && !chat.running && chat.queue.is_empty()).then(|| (chat.agents.active, p.base_url.clone(), p.model.clone()))
}

pub(super) fn choose(app: &mut FigApp, ctx: &egui::Context) {
    let Some(provider) = model(&app.chat) else {
        app.chat.error = Some(tr("Wait for the current request to finish before choosing a PDF.").into());
        return;
    };
    let available = MAX_IMAGES.saturating_sub(app.chat.images.len());
    if available == 0 {
        app.chat.error = Some(no_room());
        return;
    }
    let conv = app.chat.conv();
    let turn = app.chat.pdf_epoch;
    let ctx = ctx.clone();
    app.start_pick(
        |services| {
            let path = services.pick_open(tr("Choose PDF pages…"), &["pdf"]);
            Box::pin(async move { Some(read(path.await?, available).await) })
        },
        true,
        move |app, picked| {
            // A pinned dialog can temporarily bring its original document to the front.
            if app.dialog_front != app.session.ds().ok().map(|d| d.uid) || app.chat.conv() != conv {
                return;
            }
            if app.chat.pdf_epoch != turn || model(&app.chat).as_ref() != Some(&provider) {
                app.chat.error = Some(tr("The request or model changed. Choose the PDF again.").into());
                return;
            }
            attach(&mut app.chat, &ctx, picked);
        },
    );
}

fn no_room() -> String {
    tr("Make room for all the PDF pages. Each page takes one image slot.").into()
}

fn attach(chat: &mut Chat, ctx: &egui::Context, picked: Picked) {
    let pages = match picked {
        Picked::Several(pages) => pages,
        Picked::Unreadable(why) => {
            chat.error = Some(why);
            return;
        }
        _ => return,
    };
    // A paste or drop can use a slot while the worker is rendering.
    let before = chat.images.len();
    if pages.len() > MAX_IMAGES.saturating_sub(before) {
        chat.error = Some(no_room());
        return;
    }
    for page in pages {
        match page {
            Ok((name, png)) => chat.attach_png(ctx, name, &png),
            Err(why) => chat.error = Some(why),
        }
        if chat.error.is_some() {
            chat.images.truncate(before);
            return;
        }
    }
}

fn unreadable() -> String {
    tr("Could not render every PDF page. No pages were attached.").into()
}

// Keep the picker pending until the worker finishes, so at most one PDF is being rendered.
async fn read(path: PathBuf, available: usize) -> Picked {
    let wake = std::future::poll_fn(|cx| Poll::Ready(cx.waker().clone())).await;
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::Builder::new().name("pdf-pages".into()).spawn(move || {
        let pages = std::panic::catch_unwind(|| {
            let bytes =
                figcraft_engine::file_access::read_capped(&path, MAX_BYTES).map_err(|_| tr("Choose a readable PDF up to 8 MiB.").to_owned())?;
            render_pages(bytes, &path.file_name().unwrap_or_default().to_string_lossy(), available)
        });
        let _ = tx.send(pages.unwrap_or_else(|_| Err(unreadable())).unwrap_or_else(Picked::Unreadable));
        wake.wake();
    });
    if worker.is_err() {
        return Picked::Unreadable(unreadable());
    }
    std::future::poll_fn(|_| match rx.try_recv() {
        Ok(picked) => Poll::Ready(picked),
        Err(std::sync::mpsc::TryRecvError::Empty) => Poll::Pending,
        Err(_) => Poll::Ready(Picked::Unreadable(unreadable())),
    })
    .await
}

fn render_pages(bytes: Vec<u8>, name: &str, available: usize) -> Result<Picked, String> {
    let file = craft_pdf::open(Arc::new(bytes), None).map_err(|_| unreadable())?;
    let pages = file.pages();
    if !(1..=MAX_PAGES).contains(&pages.len()) {
        return Err(tr("Choose a PDF with 1 to 3 pages.").into());
    }
    if pages.len() > available {
        return Err(no_room());
    }
    let cache = RenderCache::new();
    let mut images = Vec::with_capacity(pages.len());
    for (i, page) in pages.iter().enumerate() {
        let (w, h) = page.render_dimensions();
        let scale = (IMAGE_SIDE as f32 / w.max(h)).min(2.0);
        let options = Options { scale: [scale; 2], background: [255; 4], max_coverage: Some(16 * 1024 * 1024), ..Default::default() };
        let raster = render(page, &cache, &Default::default(), &options).map_err(|_| unreadable())?;
        if !raster.diagnostics.is_empty() {
            return Err(unreadable());
        }
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(raster.bytes(), raster.width, raster.height, image::ExtendedColorType::Rgba8)
            .map_err(|_| unreadable())?;
        let label = trf("{name} · {page}/{total}", &[("name", &name), ("page", &(i + 1)), ("total", &pages.len())]);
        images.push(Ok((label, png)));
    }
    Ok(Picked::Several(images))
}

#[test]
fn rejects_bad_or_long_pdfs_and_never_queues_just_the_pages_that_fit() {
    use serde_json::json;
    assert!(render_pages(vec![0, 1, 2], "bad.pdf", MAX_IMAGES).is_err());
    // Original PDF generated in memory by the app's own frame exporter.
    let mut s = figcraft_engine::Session::new();
    for i in 0..=MAX_PAGES {
        s.execute("frame.create", &json!({"x":i*100,"y":0,"width":40,"height":40})).unwrap();
    }
    let (pdf, _) = figcraft_engine::cmd::file::frames_pdf(s.doc().unwrap(), s.page().unwrap(), &Default::default()).unwrap();
    assert!(matches!(render_pages(pdf, "long.pdf", MAX_IMAGES), Err(e) if e.contains("1 to 3")));

    let mut chat = Chat::default();
    let ctx = egui::Context::default();
    let mut png = Vec::new();
    image::RgbaImage::new(1, 1).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    chat.attach_png(&ctx, "keep".into(), &png);
    let valid = || Ok(("a".to_string(), png.clone()));
    attach(&mut chat, &ctx, Picked::Several(vec![valid(), Ok(("b".into(), vec![0]))]));
    assert!(chat.error.is_some() && chat.images.len() == 1 && chat.images[0].name == "keep");
    for _ in 1..MAX_IMAGES - 1 {
        chat.attach_png(&ctx, "existing".into(), &png);
    }
    let before = chat.images.len();
    attach(&mut chat, &ctx, Picked::Several(vec![valid(), valid()]));
    assert!(chat.error.is_some() && chat.images.len() == before);
}

#[test]
fn a_new_request_or_model_discards_pending_pages() {
    let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let ctx = egui::Context::default();
    let mut provider = figcraft_agent::Provider::new("Preview", figcraft_agent::ApiKind::OpenAiCompletions, "");
    provider.vision = true;
    app.chat.agents.providers.push(provider);
    for change_model in [false, true] {
        choose(&mut app, &ctx);
        app.pending_dialog.as_mut().unwrap().picked = Some(Picked::Unreadable("earlier request".into()));
        if change_model {
            app.chat.agents.providers[0].model = "another".into();
        } else {
            app.chat.begin_turn(&app.session);
            app.chat.running = false;
        }
        app.poll_dialog(&ctx);
        assert!(app.chat.error.take().is_some_and(|s| s.contains("Choose the PDF again")));
    }
}
