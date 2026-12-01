//! The presenter's sharp detail (see [`super::Presenter::detail_texture`]), rendered off the UI
//! thread on the desktop: a render of up to the texture cap would hold up the frame it is asked
//! in. The newest request wins (queued older ones are skipped). The browser has no thread for it
//! and renders inline.

use figcraft_doc::{Document, NodeId};

/// What to render: `rect` (page units) of the frame `id` at `scale` pixels a unit, `time` seconds
/// into its animated GIFs.
pub(super) struct Ask {
    pub doc: Document,
    pub id: NodeId,
    pub rect: figcraft_geom::Rect,
    pub scale: f64,
    pub time: f64,
}

/// A detail asked for: its request number, frame, key (see `FrameTex`) and the page area it covers.
#[derive(Clone, Copy)]
pub(super) struct Asked {
    pub seq: u64,
    pub id: NodeId,
    pub key: (u64, u64, u64),
    pub bounds: figcraft_geom::Rect,
}

/// The image for the request numbered `seq`; `None` when it could not be rendered.
pub(super) struct Answer {
    pub seq: u64,
    pub image: Option<egui::ColorImage>,
}

fn render(ask: &Ask) -> Option<egui::ColorImage> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let pix = figcraft_render::render_area_at(&ask.doc, &[ask.id], ask.rect, ask.scale, ask.time)?;
        Some(crate::render_worker::screen_image(&pix, ask.doc.color_profile))
    }))
    .ok()
    .flatten()
}

pub(super) struct DetailWorker {
    submitted: u64,
    /// The newest request whose answer was taken.
    answered: u64,
    #[cfg(not(target_arch = "wasm32"))]
    tx: std::sync::mpsc::Sender<(u64, Ask)>,
    #[cfg(not(target_arch = "wasm32"))]
    rx: std::sync::mpsc::Receiver<Answer>,
    #[cfg(target_arch = "wasm32")]
    done: Option<Answer>,
}

impl DetailWorker {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(ctx: &egui::Context) -> Self {
        let (tx, asks) = std::sync::mpsc::channel::<(u64, Ask)>();
        let (done, rx) = std::sync::mpsc::channel();
        let (ctx, viewport) = (ctx.clone(), ctx.viewport_id());
        let spawned = std::thread::Builder::new().name("figcraft-present-detail".into()).stack_size(figcraft_render::RENDER_STACK).spawn(move || {
            while let Ok(mut next) = asks.recv() {
                while let Ok(newer) = asks.try_recv() {
                    next = newer;
                }
                let (seq, ask) = next;
                if done.send(Answer { seq, image: render(&ask) }).is_err() {
                    break;
                }
                ctx.request_repaint_of(viewport);
            }
        });
        // Without the thread no detail comes: the capped whole-frame texture shows alone.
        if let Err(e) = spawned {
            log::error!("presenter detail thread: {e}");
        }
        Self { submitted: 0, answered: 0, tx, rx }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn new(_ctx: &egui::Context) -> Self {
        Self { submitted: 0, answered: 0, done: None }
    }

    /// Ask for a render; returns the number its [`Answer`] carries.
    pub fn submit(&mut self, ask: Ask) -> u64 {
        self.submitted += 1;
        #[cfg(not(target_arch = "wasm32"))]
        let _ = self.tx.send((self.submitted, ask));
        #[cfg(target_arch = "wasm32")]
        {
            self.done = Some(Answer { seq: self.submitted, image: render(&ask) });
        }
        self.submitted
    }

    /// The newest answer finished since the last poll.
    pub fn poll(&mut self) -> Option<Answer> {
        #[cfg(not(target_arch = "wasm32"))]
        let answer = self.rx.try_iter().last();
        #[cfg(target_arch = "wasm32")]
        let answer = self.done.take();
        self.answered = answer.as_ref().map_or(self.answered, |a| a.seq);
        answer
    }

    /// Block until the newest request is answered (tests), at most a minute; `None` when its answer
    /// was already taken.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub fn wait(&mut self) -> Option<Answer> {
        if self.answered == self.submitted {
            return None;
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while let Ok(a) = self.rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
            if a.seq == self.submitted {
                self.answered = a.seq;
                return Some(a);
            }
        }
        None
    }
}
