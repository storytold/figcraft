//! The Prototype tab's video parts: a video layer's playback options (autoplay, loop, mute) and the
//! settings of video actions. Edits run `proto.videoPlayback` and `proto.action.set`.

use egui::Ui;
use figcraft_doc::proto::{Action, VideoOp};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::cmd::proto_video::has_video;
use serde_json::json;

use crate::FigApp;
use crate::i18n::tr;
use crate::proto_editor::{Slot, set_action};
use crate::right::{menu_item, menu_popup, row};
use crate::theme::Tokens;
use crate::widgets::{self, FieldEdit, Lead};

/// The layers with a video fill a video action on `node` can play: `node` itself first, then the
/// others in its top-level frame.
pub(crate) fn video_layers(doc: &Document, node: NodeId) -> Vec<NodeId> {
    let root = doc.top_level_frame(node).unwrap_or(node);
    let mut v: Vec<NodeId> = std::iter::once(node).chain(doc.subtree(root)).filter(|i| has_video(doc, *i)).collect();
    v.dedup();
    v.truncate(400);
    v
}

/// A video action of the kind labelled `label` on `node` (it keeps the video `cur` plays); `None`
/// when `label` isn't a video action or there's no video to play.
pub(crate) fn video_action(label: &str, doc: &Document, node: NodeId, cur: Option<&Action>) -> Option<Action> {
    let op = VideoOp::ALL.into_iter().find(|o| o.label() == label)?;
    let (dest, secs) = match cur {
        Some(Action::Video { dest, secs, .. }) if has_video(doc, *dest) => (*dest, *secs),
        _ => (video_layers(doc, node).first().copied()?, 0.0),
    };
    Some(Action::Video { dest, op, secs: if op.takes_secs() && secs == 0.0 { 5.0 } else { secs } })
}

/// A video action's settings: the video it plays, and the seconds a skip takes.
pub(crate) fn video_fields(app: &mut FigApp, ui: &mut Ui, doc: &Document, slot: &Slot, (dest, op, secs): (NodeId, VideoOp, f64)) {
    widgets::sublabels(ui, tr("Video"), None);
    row(ui, 32.0, |ui| {
        let name = doc.node(dest).map_or_else(|| tr("Missing layer").to_string(), |n| n.name.clone());
        let resp = widgets::dropdown(ui, &name, ui.available_width(), None);
        menu_popup(&resp).show(|ui| {
            for d in video_layers(doc, slot.node) {
                let n = doc.node(d).map(|n| n.name.as_str()).unwrap_or_default();
                let mark = if d == dest { format!("✓ {n}") } else { n.to_string() };
                if menu_item(ui, &mark, "") {
                    set_action(app, slot, Action::Video { dest: d, op, secs });
                    ui.close();
                }
            }
        });
    });
    if op.takes_secs() {
        row(ui, 32.0, |ui| {
            let label = if op == VideoOp::SkipTo { tr("Time") } else { tr("Skip by") };
            widgets::label(ui, label, Tokens::get(ui.ctx()).text_secondary);
            if let Some(FieldEdit::Set(v) | FieldEdit::Scrub(v, true)) =
                widgets::number_field(ui, slot.id("proto_video_secs"), Lead::None, Some(secs), "s", 96.0, 0.5)
                && v.is_finite()
            {
                set_action(app, slot, Action::Video { dest, op, secs: v.clamp(0.0, figcraft_doc::proto::MAX_VIDEO_SECS) });
            }
        });
    }
}

/// Playback of the selected layers' video fills in a presented prototype, when they all have one.
pub(crate) fn playback_section(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) {
    if sel.is_empty() || !sel.iter().all(|i| has_video(doc, *i)) {
        return;
    }
    let t = Tokens::get(ui.ctx());
    widgets::separator(ui);
    widgets::section_header(ui, tr("Video playback"), &[], false);
    let video = sel.first().and_then(|i| doc.node(*i)).and_then(|n| {
        n.fills.iter().find_map(|p| match &p.kind {
            figcraft_color::PaintKind::Image(img) if figcraft_render::images::is_video(&img.image, doc.images.get(&img.image)) => {
                Some(img.video.clone())
            }
            _ => None,
        })
    });
    let Some(v) = video else { return };
    for (on, label, key) in [(v.autoplay, tr("Autoplay"), "autoplay"), (v.looping, tr("Loop"), "loop"), (v.muted, tr("Mute"), "mute")] {
        row(ui, 28.0, |ui| {
            if widgets::checkbox(ui, on, label) {
                app.run("proto.videoPlayback", json!({"ids": sel, (key): !on}));
            }
        });
    }
    widgets::note(ui, tr("Videos play without sound in FigCraft: Mute is saved, but nothing is heard either way."), t.text_secondary);
}
