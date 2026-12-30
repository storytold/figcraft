//! A local preview of a short recording. Only the resulting PNG enters the composer.

use std::path::PathBuf;
use std::sync::Arc;
use std::task::Poll;

use figcraft_format::video::{self, Clip, Player};

use super::{Chat, MAX_IMAGES};
use crate::i18n::{tr, trf};
use crate::{FigApp, Picked};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_SIDE: u32 = 1920;
const TILE: u32 = 512;

fn model(chat: &Chat) -> Option<(usize, String, String)> {
    let p = chat.agents.active()?;
    (p.vision && !chat.running && chat.queue.is_empty()).then(|| (chat.agents.active, p.base_url.clone(), p.model.clone()))
}

pub(super) fn choose(app: &mut FigApp, ctx: &egui::Context) {
    let Some(provider) = model(&app.chat) else {
        app.chat.error = Some(tr("Wait for the current request to finish before choosing a video.").into());
        return;
    };
    if app.chat.images.len() >= MAX_IMAGES {
        app.chat.error = Some(trf("At most {count} images go with one request.", &[("count", &MAX_IMAGES)]));
        return;
    }
    let conv = app.chat.conv();
    let turn = app.chat.turn_number;
    let ctx = ctx.clone();
    app.start_pick(
        |services| {
            let path = services.pick_open(tr("Choose video frames…"), &["mp4", "mov", "webm"]);
            Box::pin(async move { Some(sample_file(path.await?).await) })
        },
        true,
        move |app, picked| {
            // A pinned dialog can temporarily bring its original document to the front.
            if app.dialog_front != app.session.ds().ok().map(|d| d.uid) || app.chat.conv() != conv {
                return;
            }
            if app.chat.turn_number != turn || model(&app.chat).as_ref() != Some(&provider) {
                app.chat.error = Some(tr("The request or model changed. Choose the video again.").into());
                return;
            }
            match picked {
                Picked::Contents(name, bytes) => app.chat.attach_png(&ctx, name, &bytes),
                Picked::Unreadable(why) => app.chat.error = Some(why),
                _ => {}
            }
        },
    );
}

// Keep the pick pending during decoding. This limits the app to one decoder job
// and keeps the dialog's document and window checks in force.
async fn sample_file(path: PathBuf) -> Picked {
    let fail = || Picked::Unreadable(tr("Could not read the video frames.").into());
    let wake = std::future::poll_fn(|cx| Poll::Ready(cx.waker().clone())).await;
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::Builder::new().name("video-samples".into()).spawn(move || {
        let picked = std::panic::catch_unwind(|| {
            let Ok(bytes) = figcraft_engine::file_access::read_capped(&path, MAX_BYTES) else {
                return Picked::Unreadable(tr("Choose a readable video file up to 8 MiB.").into());
            };
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            match sheet(bytes) {
                Ok(png) => Picked::Contents(trf("{name} (3 frames)", &[("name", &name)]), png),
                Err(why) => Picked::Unreadable(why),
            }
        });
        let _ = tx.send(picked.unwrap_or_else(|_| fail()));
        wake.wake();
    });
    if worker.is_err() {
        return fail();
    }
    std::future::poll_fn(|_| match rx.try_recv() {
        Ok(picked) => Poll::Ready(picked),
        Err(std::sync::mpsc::TryRecvError::Empty) => Poll::Pending,
        Err(_) => Poll::Ready(fail()),
    })
    .await
}

fn sheet(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let invalid = || tr("Could not read the video frames.").to_owned();
    let limit = || tr("Choose a video up to 10 seconds, 300 frames and 1920 pixels per side.").to_owned();
    let (w, h) = video::size(&bytes).ok_or_else(invalid)?;
    if w.max(h) > MAX_SIDE {
        return Err(limit());
    }
    let clip = Clip::open(Arc::new(bytes)).ok_or_else(invalid)?;
    let (duration, step) = clip.timing();
    if !duration.is_finite() || duration <= 0.0 || !step.is_finite() || step <= 0.0 {
        return Err(invalid());
    }
    if duration > 10.0 || (duration / step).round() > 300.0 {
        return Err(limit());
    }
    let mut player = Player::new(clip).ok_or_else(invalid)?;
    let side = w.max(h).max(TILE);
    let (tw, th) = ((w * TILE / side).max(1), (h * TILE / side).max(1));
    let mut strip = image::RgbaImage::new(3 * tw, th);
    for i in 0..3 {
        // Sample the middle of each third so the last sample never wraps to the start.
        let frame = player.frame_at(duration * (f64::from(i) + 0.5) / 3.0).ok_or_else(invalid)?;
        if (frame.width, frame.height) != (w, h) {
            return Err(invalid());
        }
        let src = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(w, h, frame.rgba.as_slice()).ok_or_else(invalid)?;
        let tile = image::imageops::thumbnail(&src, tw, th);
        image::imageops::replace(&mut strip, &tile, i64::from(i * tw), 0);
    }
    let mut png = Vec::new();
    strip.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|_| invalid())?;
    Ok(png)
}

#[test]
fn rejects_long_or_unreadable_clips_instead_of_attaching_a_partial_preview() {
    // The local test encoder emits one frame per tenth of a second.
    let bytes = video::test_vp9_webm(&[60; 110]).unwrap();
    assert!(sheet(bytes).unwrap_err().contains("10 seconds"));
    assert!(sheet(vec![0, 1, 2]).is_err());
}

#[test]
fn a_finished_request_or_a_changed_model_discards_pending_samples() {
    let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let ctx = egui::Context::default();
    let mut provider = figcraft_agent::Provider::new("Preview", figcraft_agent::ApiKind::OpenAiCompletions, "");
    provider.vision = true;
    app.chat.agents.providers.push(provider);
    let png = sheet(video::test_vp9_webm(&[40, 100, 160]).unwrap()).unwrap();
    for change_model in [false, true] {
        choose(&mut app, &ctx);
        let dialog = app.pending_dialog.as_mut().unwrap();
        dialog.picked = Some(Picked::Contents("clip.webm".to_owned(), png.clone()));
        if change_model {
            app.chat.agents.providers[0].model = "another".into();
        } else {
            app.chat.begin_turn(&app.session);
            app.chat.running = false;
        }
        app.poll_dialog(&ctx);
        assert!(app.chat.images.is_empty());
        assert!(app.chat.error.take().is_some_and(|s| s.contains("Choose the video again")));
    }
}
