//! Emotes: short-lived reaction bursts at a point of a board, or of any file in a live session,
//! seen by everyone in that session and kept nowhere (not in the document, not an undo step, not
//! saved).

use figcraft_doc::NodeId;
use serde_json::{Value, json};
use web_time::Instant;

use super::require;
use crate::params::{req_num, req_string};
use crate::{DocState, EngineError, Result, Session, bad};

/// How long a burst shows (seconds).
pub const EMOTE_SECS: f64 = 1.5;
/// The most bursts a document keeps at once: the oldest go first.
const MAX_BURSTS: usize = 64;
/// The least time between two of your bursts (seconds): a held pointer streams at most this often,
/// so a live session isn't flooded.
pub const EMOTE_GAP: f64 = 0.15;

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

/// Keep `burst` on `ds` to show, letting the finished ones go. When too many show, the oldest goes,
/// but never your newest: it holds your next one back for [`EMOTE_GAP`], however many others arrive.
pub(crate) fn record(ds: &mut DocState, burst: EmoteBurst) {
    ds.emotes.retain(|b| b.age() < EMOTE_SECS);
    if ds.emotes.len() >= MAX_BURSTS {
        let mine = ds.emotes.iter().rposition(|b| b.by.is_none());
        if let Some(i) = (0..ds.emotes.len()).find(|&i| Some(i) != mine) {
            ds.emotes.remove(i);
        }
    }
    ds.emotes.push(burst);
}

/// The emote `p`'s `kind` names, for `cmd`.
fn emote_of(cmd: &str, p: &Value) -> Result<Emote> {
    let kind = req_string(cmd, p, "kind")?;
    let known = || Emote::ALL.map(Emote::id).join("|");
    Emote::from_id(&kind).ok_or_else(|| bad(cmd, format!("unknown emote `{kind}` ({})", known())))
}

/// Play `emote` at `(x, y)` on the page shown: here, and for the others in its live session. Sooner
/// than [`EMOTE_GAP`] after your last burst it plays nothing (`played` false) and says how many
/// seconds are left until one would (`retryIn`).
fn play(s: &mut Session, emote: Emote, x: f64, y: f64) -> Result<Value> {
    let page = s.page()?;
    let left = s.ds()?.emotes.iter().rev().find(|b| b.by.is_none()).map_or(0.0, |b| EMOTE_GAP - b.age());
    if left > 0.0 {
        return Ok(json!({"kind": emote.id(), "x": x, "y": y, "shared": false, "played": false, "retryIn": left}));
    }
    let shared = s.live_emote(emote.id(), page, x, y);
    record(s.ds_mut()?, EmoteBurst { emote, page, x, y, at: Instant::now(), by: None });
    Ok(json!({"kind": emote.id(), "x": x, "y": y, "shared": shared, "played": true}))
}

/// `board.emote {kind, x, y}`.
pub(super) fn emote_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.emote";
    require(s, cmd)?;
    let emote = emote_of(cmd, p)?;
    let (x, y) = (req_num(cmd, p, "x")?, req_num(cmd, p, "y")?);
    play(s, emote, x, y)
}

/// `collab.emote {kind, x?, y?}`: an emote in the live session of any file, design files too, at
/// the point given or else at your pointer in the session.
pub(crate) fn session_emote_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "collab.emote";
    let emote = emote_of(cmd, p)?;
    let (x, y) = match (p.get("x"), p.get("y")) {
        (None, None) => s.live().cursor.ok_or_else(|| bad(cmd, "give `x` and `y` (page coordinates): you have no pointer in the session"))?,
        _ => (req_num(cmd, p, "x")?, req_num(cmd, p, "y")?),
    };
    if let Some(why) = s.emote_blocker() {
        return Err(EngineError::Disabled(cmd.into(), why.into()));
    }
    play(s, emote, x, y)
}
