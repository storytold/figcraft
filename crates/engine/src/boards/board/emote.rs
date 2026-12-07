//! Emotes: short-lived reaction bursts at a point of a board, seen by everyone in a live session
//! and kept nowhere (not in the document, not an undo step, not saved).

use figcraft_doc::NodeId;
use serde_json::{Value, json};
use web_time::Instant;

use super::require;
use crate::params::{req_num, req_string};
use crate::{DocState, Result, Session, bad};

/// How long a burst shows (seconds).
pub const EMOTE_SECS: f64 = 1.5;
/// The most bursts a document keeps at once: the oldest go first.
const MAX_BURSTS: usize = 64;

/// The reactions an emote shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emote {
    Heart,
    ThumbsUp,
    Laugh,
    Fire,
    Clap,
}

impl Emote {
    pub const ALL: [Emote; 5] = [Emote::Heart, Emote::ThumbsUp, Emote::Laugh, Emote::Fire, Emote::Clap];

    pub fn id(self) -> &'static str {
        match self {
            Emote::Heart => "heart",
            Emote::ThumbsUp => "thumbsUp",
            Emote::Laugh => "laugh",
            Emote::Fire => "fire",
            Emote::Clap => "clap",
        }
    }

    pub fn from_id(s: &str) -> Option<Emote> {
        Emote::ALL.into_iter().find(|e| e.id().eq_ignore_ascii_case(s))
    }

    pub fn label(self) -> &'static str {
        match self {
            Emote::Heart => "Heart",
            Emote::ThumbsUp => "Thumbs up",
            Emote::Laugh => "Laugh",
            Emote::Fire => "Fire",
            Emote::Clap => "Clap",
        }
    }
}

/// One burst on a page of a document: yours (`by` none) or someone's in the live session.
#[derive(Clone, Debug)]
pub struct EmoteBurst {
    pub emote: Emote,
    pub page: NodeId,
    pub x: f64,
    pub y: f64,
    pub at: Instant,
    pub by: Option<String>,
}

impl EmoteBurst {
    /// Seconds since it started.
    pub fn age(&self) -> f64 {
        self.at.elapsed().as_secs_f64()
    }
}

/// Keep `burst` on `ds` to show, letting the finished ones go.
pub(crate) fn record(ds: &mut DocState, burst: EmoteBurst) {
    ds.emotes.retain(|b| b.age() < EMOTE_SECS);
    if ds.emotes.len() >= MAX_BURSTS {
        ds.emotes.remove(0);
    }
    ds.emotes.push(burst);
}

/// `board.emote {kind, x, y}`.
pub(super) fn emote_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.emote";
    require(s, cmd)?;
    let kind = req_string(cmd, p, "kind")?;
    let known = || Emote::ALL.map(Emote::id).join("|");
    let emote = Emote::from_id(&kind).ok_or_else(|| bad(cmd, format!("unknown emote `{kind}` ({})", known())))?;
    let (x, y) = (req_num(cmd, p, "x")?, req_num(cmd, p, "y")?);
    let page = s.page()?;
    let shared = s.live_emote(emote.id(), page, x, y);
    record(s.ds_mut()?, EmoteBurst { emote, page, x, y, at: Instant::now(), by: None });
    Ok(json!({"kind": emote.id(), "x": x, "y": y, "shared": shared}))
}
