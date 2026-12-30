//! A video fill's play, scrub and time controls in the fill picker. They preview the video on the
//! canvas, one frame at a time through the video decoder, on a display copy of the document: the
//! document, its undo history and the file don't change, and the preview ends when the picker
//! closes or shows another paint.

use crate::controls::EditorUi as _;
use std::sync::Arc;

use egui::Ui;
use figcraft_color::{ImagePaint, PaintKind, Playhead};
use figcraft_doc::{Document, NodeId};

use super::colorpicker::PickerTarget;
use crate::FigApp;
use crate::i18n::{tr, trf};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular};
use crate::widgets;

/// The picker's preview of a video fill.
#[derive(Clone)]
pub struct VideoPreview {
    /// The layers and the paint previewed (the picker's target).
    ids: Vec<NodeId>,
    fills: bool,
    index: usize,
    /// The video previewed: another file starts over.
    image: String,
    /// Seconds in while paused; while playing, seconds in at `since`.
    at: f64,
    /// The UI clock when it started playing; `None` while paused.
    since: Option<f64>,
    /// True while a scrubber drag is open, holding the playback clock until release.
    scrubbing: bool,
    /// The display copy showing: the document it was made from, the seconds it shows and the copy.
    shown: Option<(Arc<Document>, f64, Arc<Document>)>,
    /// The same for Motion's evaluated page, kept so an unchanged frame hands the renderer the
    /// same document.
    over_motion: Option<(Arc<Document>, f64, Arc<Document>)>,
    /// Drawn by the picker this frame; one it didn't draw has ended.
    pub(crate) seen: bool,
}

impl VideoPreview {
    fn new(ids: &[NodeId], fills: bool, index: usize, image: &str) -> Self {
        Self {
            ids: ids.to_vec(),
            fills,
            index,
            image: image.to_string(),
            at: 0.0,
            since: None,
            scrubbing: false,
            shown: None,
            over_motion: None,
            seen: true,
        }
    }

    fn previews(&self, ids: &[NodeId], fills: bool, index: usize, image: &str) -> bool {
        self.ids == ids && self.fills == fills && self.index == index && self.image == image
    }

    /// Seconds in at UI clock `now` for a video `total` seconds long, and whether it plays on:
    /// it starts over at its end when it loops, else it stops there.
    fn time(&self, now: f64, total: f64, looping: bool) -> (f64, bool) {
        let Some(since) = self.since else { return (self.at.clamp(0.0, total), false) };
        if self.scrubbing {
            return (self.at.clamp(0.0, total), true);
        }
        let raw = (self.at + (now - since).max(0.0)).max(0.0);
        match () {
            _ if looping => (raw.rem_euclid(total), true),
            _ if raw >= total => (total, false),
            _ => (raw, true),
        }
    }
}

/// The middle of the frame showing `at` seconds into a video `total` seconds long whose frames
/// show `frame` seconds each: one time per frame, so a copy is made only when the frame changes.
fn frame_secs(at: f64, total: f64, frame: f64) -> f64 {
    let last = ((total / frame).ceil() - 1.0).max(0.0);
    let i = (at / frame).floor().clamp(0.0, last);
    ((i + 0.5) * frame).min(total)
}

/// `base` with the previewed paints held `secs` into their video.
fn display(base: &Document, p: &VideoPreview, secs: f64) -> Arc<Document> {
    let mut d = base.clone();
    for id in &p.ids {
        let Ok(n) = d.get_mut(*id) else { continue };
        let paints = if p.fills { &mut n.fills } else { &mut n.strokes };
        if let Some(PaintKind::Image(img)) = paints.get_mut(p.index).map(|p| &mut p.kind)
            && img.image == p.image
        {
            img.video.playhead = Some(Playhead { offset: secs, playing: false });
        }
    }
    Arc::new(d)
}

/// What the canvas draws for `base` while a video preview shows a frame other than the still one.
pub(crate) fn canvas_doc(app: &FigApp, base: &Arc<Document>) -> Option<Arc<Document>> {
    let p = app.ui.video_preview.as_ref()?;
    let (made_from, secs, shown) = p.shown.as_ref()?;
    // An edit since the picker last drew: the same frame, on the edited document.
    Some(if Arc::ptr_eq(made_from, base) { shown.clone() } else { display(base, p, *secs) })
}

/// Motion's page evaluated at its playhead (`motion`) with the video preview's frame on it, when
/// the preview shows a frame other than the still one; else `motion` as it is.
pub(crate) fn over_motion(app: &mut FigApp, motion: Arc<Document>) -> Arc<Document> {
    let Some(p) = app.ui.video_preview.as_mut() else { return motion };
    let Some(secs) = p.shown.as_ref().map(|s| s.1) else {
        p.over_motion = None;
        return motion;
    };
    if let Some((from, at, doc)) = &p.over_motion
        && Arc::ptr_eq(from, &motion)
        && *at == secs
    {
        return doc.clone();
    }
    let doc = display(&motion, p, secs);
    p.over_motion = Some((motion, secs, doc.clone()));
    doc
}

/// Below this length, the readout shows tenths of a second, or a short clip reads `0:00 / 0:00`.
const TENTHS_BELOW: f64 = 10.0;

/// `m:ss` (`h:mm:ss` from an hour), whole seconds; `m:ss.t` with `tenths`. Rounded down, so the
/// time never reads past the frame showing.
pub(crate) fn clock_text(secs: f64, tenths: bool) -> String {
    let t = if secs.is_finite() { (secs.max(0.0) * 10.0).floor() as u64 } else { 0 };
    let (s, d) = (t / 10, t % 10);
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    match () {
        _ if h > 0 => format!("{h}:{m:02}:{s:02}"),
        _ if tenths => format!("{m}:{s:02}.{d}"),
        _ => format!("{m}:{s:02}"),
    }
}

/// The play/pause button, the scrubber and the time readout for video fill `img`, when the picker
/// edits a layer's paint and the video plays here (the browser version has no decoder).
pub(crate) fn controls(app: &mut FigApp, ui: &mut Ui, target: &PickerTarget, img: &ImagePaint, t: &Tokens) {
    let PickerTarget::Paint { fills, index, ids } = target else { return };
    let Ok(ds) = app.session.ds() else { return };
    let base = ds.doc.clone();
    let Some((total, frame)) = figcraft_render::images::video_timing(&img.image, base.images.get(&img.image)) else { return };
    let now = app.clock.now();
    let mut p = match app.ui.video_preview.take() {
        Some(p) if p.previews(ids, *fills, *index, &img.image) => p,
        _ => VideoPreview::new(ids, *fills, *index, &img.image),
    };
    p.seen = true;
    let (mut at, mut playing) = p.time(now, total, img.video.looping);
    if p.since.is_some() && !playing {
        // It ran to its end and stops there.
        (p.at, p.since) = (at, None);
    }
    widgets::start_row(ui, 16.0, |ui| {
        let (icon, tip) = if playing { (Icon::Pause, tr("Pause")) } else { (Icon::Play, tr("Play")) };
        if icons::button(ui, icon, 24.0, false, tip).clicked() {
            if playing {
                (p.at, p.since) = (at, None);
            } else {
                // Played again from its end, it starts over.
                p.at = if at >= total - frame / 2.0 { 0.0 } else { at };
                p.since = Some(now);
            }
            playing = !playing;
            (at, _) = p.time(now, total, img.video.looping);
        }
        let tenths = total < TENTHS_BELOW;
        let readout = trf("{time} / {duration}", &[("time", &clock_text(at, tenths)), ("duration", &clock_text(total, tenths))]);
        let font = regular(11.0);
        let text_w = ui.fonts_mut(|f| f.layout_no_wrap(readout.clone(), font.clone(), t.text).size().x);
        ui.spacing_mut().slider_width = (ui.available_width() - text_w - 16.0 - ui.spacing().item_spacing.x * 2.0).max(40.0);
        let mut v = at;
        let name = tr("Video position");
        let was_scrubbing = p.scrubbing;
        let edit = crate::controls::track(ui, name, &mut v, 0.0..=total);
        let r = edit.response.on_hover_text(name);
        if edit.events.began() {
            p.scrubbing = true;
        } else if edit.events.ended().is_some() {
            p.scrubbing = false;
        }
        if r.changed() {
            p.at = v.clamp(0.0, total);
            p.since = playing.then_some(now);
            at = p.at;
        } else if was_scrubbing && !p.scrubbing {
            p.since = playing.then_some(now);
        }
        ui.caption(egui::RichText::new(readout).font(font).color(t.text_secondary));
    });
    // The canvas shows the still first frame until the preview moves off it.
    let moved = playing || at > 0.0;
    p.shown = moved.then(|| {
        let secs = frame_secs(at, total, frame);
        match p.shown.take() {
            Some(s) if Arc::ptr_eq(&s.0, &base) && s.1 == secs => s,
            _ => (base.clone(), secs, display(&base, &p, secs)),
        }
    });
    if playing && !p.scrubbing {
        let next = ((at / frame).floor() + 1.0) * frame - at;
        crate::repaint_in(ui.ctx(), next.min(total - at).max(0.0));
    }
    app.ui.video_preview = Some(p);
}

/// Called around the picker's frame: a preview the picker didn't draw this frame has ended, and
/// the canvas goes back to the document.
pub(crate) fn end_unseen(app: &mut FigApp, ctx: &egui::Context) {
    if app.ui.video_preview.as_ref().is_some_and(|p| !p.seen) {
        app.ui.video_preview = None;
        ctx.request_repaint();
    }
}

/// Mark the preview unseen before the picker draws (see [`end_unseen`]).
pub(crate) fn begin(app: &mut FigApp) {
    if let Some(p) = &mut app.ui.video_preview {
        p.seen = false;
    }
}

#[cfg(test)]
#[path = "video_fill_tests.rs"]
mod tests;
