//! The presenter's sharp detail (see [`super::Presenter::detail_texture`]), rendered off the UI
//! thread on the desktop: a render of up to the texture cap would hold up the frame it is asked
//! in. The newest request wins: it replaces one still waiting, never queues. The browser has no thread for it
//! and renders inline.

use figcraft_doc::{Document, NodeId};

/// What to render: `rect` (page units) of the frame `id` at `scale` pixels a unit, `live.time`
/// seconds into its animated GIFs, with its code shaders reading `live`.
pub(super) struct Ask {
    pub doc: Document,
    pub id: NodeId,
    pub rect: figcraft_geom::Rect,
    pub scale: f64,
    pub live: figcraft_render::Live,
}

/// A detail asked for: its request number, frame, key (see `FrameTex`) and the page area it covers.
#[derive(Clone, Copy)]
pub(super) struct Asked {
    pub seq: u64,
    pub id: NodeId,
    pub key: (u64, u64, u64),
    pub bounds: figcraft_geom::Rect,
    /// The text layout generation when it was asked for.
    pub fonts: u64,
}

/// The image for the request numbered `seq`; `None` when it could not be rendered.
pub(super) struct Answer {
    pub seq: u64,
    pub image: Option<egui::ColorImage>,
}

fn render(ask: &Ask) -> Option<egui::ColorImage> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let pix = figcraft_render::render_area_at(&ask.doc, &[ask.id], ask.rect, ask.scale, ask.live)?;
        Some(crate::render_worker::screen_image(&pix, ask.doc.color_profile))
    }))
    .ok()
    .flatten()
}

/// The one request waiting for the worker (a newer one replaces it, so a render slower than the
/// requests holds at most one waiting document), and whether the worker is gone.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Pending {
    next: Option<(u64, Ask)>,
    closed: bool,
}

#[cfg(not(target_arch = "wasm32"))]
type Slot = std::sync::Arc<(std::sync::Mutex<Pending>, std::sync::Condvar)>;

#[cfg(not(target_arch = "wasm32"))]
fn lock(slot: &Slot) -> std::sync::MutexGuard<'_, Pending> {
    slot.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(super) struct DetailWorker {
    submitted: u64,
    /// The newest request whose answer was taken.
    answered: u64,
    #[cfg(not(target_arch = "wasm32"))]
    slot: Slot,
    #[cfg(not(target_arch = "wasm32"))]
    rx: std::sync::mpsc::Receiver<Answer>,
    #[cfg(target_arch = "wasm32")]
    done: Option<Answer>,
}

impl DetailWorker {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(ctx: &egui::Context) -> Self {
        Self::with_render(ctx, render)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn with_render(ctx: &egui::Context, render: impl Fn(&Ask) -> Option<egui::ColorImage> + Send + 'static) -> Self {
        let slot = Slot::default();
        let (done, rx) = std::sync::mpsc::channel();
        let (ctx, viewport, asks) = (ctx.clone(), ctx.viewport_id(), slot.clone());
        let spawned = std::thread::Builder::new().name("figcraft-present-detail".into()).stack_size(figcraft_render::RENDER_STACK).spawn(move || {
            loop {
                let (seq, ask) = {
                    let mut pending = lock(&asks);
                    loop {
                        if pending.closed {
                            return;
                        }
                        if let Some(next) = pending.next.take() {
                            break next;
                        }
                        pending = asks.1.wait(pending).unwrap_or_else(std::sync::PoisonError::into_inner);
                    }
                };
                if done.send(Answer { seq, image: render(&ask) }).is_err() {
                    return;
                }
                ctx.request_repaint_of(viewport);
            }
        });
        // Without the thread no detail comes: the capped whole-frame texture shows alone.
        if let Err(e) = spawned {
            log::error!("presenter detail thread: {e}");
        }
        Self { submitted: 0, answered: 0, slot, rx }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn new(_ctx: &egui::Context) -> Self {
        Self { submitted: 0, answered: 0, done: None }
    }

    /// Ask for a render; returns the number its [`Answer`] carries.
    pub fn submit(&mut self, ask: Ask) -> u64 {
        self.submitted += 1;
        #[cfg(not(target_arch = "wasm32"))]
        {
            lock(&self.slot).next = Some((self.submitted, ask));
            self.slot.1.notify_one();
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.done = Some(Answer { seq: self.submitted, image: render(&ask) });
        }
        self.submitted
    }

    /// Whether request `seq`'s answer is still to come (as of the last poll).
    pub fn waiting(&self, seq: u64) -> bool {
        self.answered < seq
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

#[cfg(not(target_arch = "wasm32"))]
impl Drop for DetailWorker {
    /// The thread ends after the render it is in, and the request waiting for it is dropped.
    fn drop(&mut self) {
        let mut pending = lock(&self.slot);
        pending.closed = true;
        pending.next = None;
        drop(pending);
        self.slot.1.notify_one();
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// Requests made while a render is busy wait in one place: the newest replaces the older ones,
    /// which are never rendered.
    #[test]
    fn requests_made_while_a_render_is_busy_keep_only_the_newest() {
        let (started_tx, started) = mpsc::channel();
        let (go, go_rx) = mpsc::channel::<()>();
        let mut worker = DetailWorker::with_render(&egui::Context::default(), move |ask: &Ask| {
            let _ = started_tx.send(ask.live.time);
            let _ = go_rx.recv();
            None
        });
        let doc = Document::new("detail");
        let ask = |time| Ask {
            doc: doc.clone(),
            id: doc.pages[0],
            rect: figcraft_geom::Rect::new(0.0, 0.0, 10.0, 10.0),
            scale: 1.0,
            live: figcraft_render::Live { time, pointer: None },
        };
        worker.submit(ask(1.0));
        assert_eq!(started.recv_timeout(Duration::from_secs(60)), Ok(1.0), "the first render is busy");
        for t in [2.0, 3.0, 4.0] {
            worker.submit(ask(t));
        }
        assert!(lock(&worker.slot).next.as_ref().is_some_and(|(seq, a)| *seq == 4 && a.live.time == 4.0), "only the newest waits");
        go.send(()).unwrap();
        go.send(()).unwrap();
        assert_eq!(started.recv_timeout(Duration::from_secs(60)), Ok(4.0), "the newest is rendered next");
        let seqs: Vec<u64> = (0..2).filter_map(|_| worker.rx.recv_timeout(Duration::from_secs(60)).ok()).map(|a| a.seq).collect();
        assert_eq!(seqs, [1, 4], "the requests it replaced are never answered");
        assert!(started.try_recv().is_err(), "nor rendered");
    }
}
