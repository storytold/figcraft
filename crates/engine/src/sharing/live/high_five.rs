//! High-fives between cursors in a live session: waving your pointer quickly side to side next to
//! someone's cursor raises a hand to them ([`Signal::HIGH_FIVE`]), which everyone sees at your
//! cursor; when they raise theirs back within [`HIGH_FIVE_WAIT`] seconds both hands play the
//! high-five, then fade. The host decides whether two hands met in time, on its clock, and tells
//! everyone (the sender too) with the hand it passes on, so every app shows the same high-fives
//! however late or bunched up the signals reach it. Hands are presence: never in the document,
//! the log or the undo history.

use std::collections::{BTreeMap, VecDeque};

use serde_json::{Value, json};
use web_time::{Duration, Instant};

use super::{ClientMsg, EngineError, Result, Session, Signal, Status, presence_page};
use crate::bad;

/// How long a raised hand waits for one raised back (seconds) before it fades: the host's window
/// ([`Signal::HIGH_FIVE_WAIT_MS`]), which it alone measures to decide a high-five.
#[allow(clippy::cast_precision_loss)]
pub const HIGH_FIVE_WAIT: f64 = Signal::HIGH_FIVE_WAIT_MS as f64 / 1000.0;
/// How long the high-five plays once both hands are up (seconds) before they fade.
pub const HIGH_FIVE_CLAP: f64 = 0.8;
/// How long a hand takes to fade out (seconds; reduced motion: it goes at once).
pub const HIGH_FIVE_FADE: f64 = 0.5;
/// The farthest a cursor may be from your pointer for a wave to raise a hand to it (screen
/// pixels).
pub const WAVE_NEAR: f64 = 160.0;
/// The direction changes that make a wave (left-right-left-right: three).
const WAVE_TURNS: usize = 3;
/// The time those turns must fit in (seconds).
const WAVE_SECS: f64 = 1.0;
/// The shortest stroke of a wave (screen pixels): smaller wobbles don't count.
const WAVE_STROKE: f64 = 16.0;

fn secs(now: Instant, then: Instant) -> f64 {
    now.saturating_duration_since(then).as_secs_f64()
}

/// A hand someone raised to someone else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hand {
    /// The client it is raised to.
    pub to: u32,
    /// When it went up.
    pub at: Instant,
    /// When it met the other person's hand: the high-five.
    pub clap: Option<Instant>,
}

impl Hand {
    /// What it shows at `now`: whether that is the high-five, and for how long it has (seconds);
    /// `None` once it has faded.
    pub fn stage(&self, now: Instant) -> Option<(bool, f64)> {
        match self.clap {
            Some(c) => Some((true, secs(now, c))).filter(|(_, age)| *age < HIGH_FIVE_CLAP + HIGH_FIVE_FADE),
            None => Some((false, secs(now, self.at))).filter(|(_, age)| *age < HIGH_FIVE_WAIT + HIGH_FIVE_FADE),
        }
    }

    /// How opaque it is at `now`: whole until its time is up, then fading (`reduce`: gone at once).
    pub fn alpha(&self, now: Instant, reduce: bool) -> f32 {
        let Some((clapped, age)) = self.stage(now) else { return 0.0 };
        let hold = if clapped { HIGH_FIVE_CLAP } else { HIGH_FIVE_WAIT };
        if age < hold {
            1.0
        } else if reduce {
            0.0
        } else {
            (1.0 - (age - hold) / HIGH_FIVE_FADE) as f32
        }
    }
}

/// The hands up in a session, by who raised them (you among them, under your client id), when
/// each person last raised one (the rate limit, kept apart from the hands that show), and the wave
/// your pointer is making.
#[derive(Default)]
pub struct Hands {
    by: BTreeMap<u32, Hand>,
    raised: BTreeMap<u32, Instant>,
    wave: Wave,
    /// Whose cursor the wave is being made next to.
    wave_to: Option<u32>,
}

impl Hands {
    /// The hand `who` has up, while it shows.
    pub fn get(&self, who: u32, now: Instant) -> Option<&Hand> {
        self.by.get(&who).filter(|h| h.stage(now).is_some())
    }

    /// Every hand that shows at `now`, by who raised it.
    pub fn showing(&self, now: Instant) -> impl Iterator<Item = (u32, &Hand)> {
        self.by.iter().filter(move |(_, h)| h.stage(now).is_some()).map(|(w, h)| (*w, h))
    }

    /// `who` may raise a hand at `now`: their last one went up at least
    /// [`Signal::HIGH_FIVE_GAP_MS`] ago.
    pub(crate) fn may_raise(&self, who: u32, now: Instant) -> bool {
        self.raised.get(&who).is_none_or(|at| now.saturating_duration_since(*at) >= Duration::from_millis(Signal::HIGH_FIVE_GAP_MS))
    }

    /// `from` raised a hand to `to` at `now`, waiting for one raised back, and may raise the next
    /// one a gap later. Whether two hands meet isn't decided here: the host decides it on its
    /// clock ([`meet`](Self::meet)).
    pub(crate) fn raise(&mut self, from: u32, to: u32, now: Instant) {
        self.show(from, to, now);
        self.raised.insert(from, now);
    }

    /// `from`'s hand to `to` shows from `now`, waiting (as the host passed it on: the gap is the
    /// host's to keep).
    fn show(&mut self, from: u32, to: u32, now: Instant) {
        self.by.retain(|_, h| h.stage(now).is_some());
        self.by.insert(from, Hand { to, at: now, clap: None });
    }

    /// The host says `from`'s hand to `to` met the one `to` raised back: both play the high-five
    /// from `now` (when it arrived here; only the animation runs on this clock), `to`'s hand shown
    /// raised to `from` even when this app never got it (it joined later, or that hand faded here
    /// before the verdict arrived).
    pub(crate) fn meet(&mut self, from: u32, to: u32, now: Instant) {
        self.by.retain(|_, h| h.stage(now).is_some());
        self.by.insert(from, Hand { to, at: now, clap: Some(now) });
        let at = self.by.get(&to).filter(|h| h.to == from).map_or(now, |h| h.at);
        self.by.insert(to, Hand { to: from, at, clap: Some(now) });
    }

    /// Whether `to` has a hand up for `from` here, still waiting: raising `from`'s back answers it
    /// (the host confirms the high-five).
    pub fn waiting_for(&self, to: u32, from: u32, now: Instant) -> bool {
        self.get(to, now).is_some_and(|h| h.to == from && h.clap.is_none() && secs(now, h.at) < HIGH_FIVE_WAIT)
    }

    /// `who` left: their hand and the hands raised to them go, and their rate limit (others keep
    /// theirs, as the host does).
    pub(crate) fn forget(&mut self, who: u32) {
        self.by.retain(|w, h| *w != who && h.to != who);
        self.raised.remove(&who);
    }

    pub(crate) fn clear(&mut self) {
        self.by.clear();
        self.raised.clear();
        self.wave = Wave::default();
    }
}

/// Recognises a wave in the pointer's movement: [`WAVE_TURNS`] changes of horizontal direction
/// within [`WAVE_SECS`], each stroke at least [`WAVE_STROKE`] long and no steeper than level.
#[derive(Default)]
pub struct Wave {
    origin: Option<Instant>,
    /// The latest sample's time (seconds since `origin`).
    last: Option<f64>,
    /// Where the stroke under way started, and its farthest point so far `(x, y, t)`.
    start: (f64, f64),
    far: (f64, f64, f64),
    /// The stroke's direction (−1 left, 1 right; 0: none yet).
    dir: f64,
    /// When the recent turns were.
    turns: VecDeque<f64>,
}

impl Wave {
    /// The pointer at `(x, y)` (screen pixels) `t` seconds into the session; true when that
    /// completes a wave (it starts over then).
    pub fn feed(&mut self, t: f64, x: f64, y: f64) -> bool {
        if !(t.is_finite() && x.is_finite() && y.is_finite()) {
            return false;
        }
        if self.last.replace(t).is_none_or(|l| t - l > WAVE_SECS || t < l) {
            *self = Wave { origin: self.origin, last: Some(t), start: (x, y), far: (x, y, t), ..Wave::default() };
            return false;
        }
        if self.dir == 0.0 {
            if (x - self.start.0).abs() >= WAVE_STROKE {
                self.dir = (x - self.start.0).signum();
                self.far = (x, y, t);
            }
            return false;
        }
        if (x - self.far.0) * self.dir > 0.0 {
            self.far = (x, y, t);
            return false;
        }
        if (self.far.0 - x) * self.dir < WAVE_STROKE {
            return false;
        }
        // It turned at its farthest point: a stroke ended there.
        let (fx, fy, ft) = self.far;
        let level = (fy - self.start.1).abs() <= (fx - self.start.0).abs();
        if level {
            self.turns.push_back(ft);
        } else {
            self.turns.clear();
        }
        self.start = (fx, fy);
        self.far = (x, y, t);
        self.dir = -self.dir;
        self.turns.retain(|at| t - at <= WAVE_SECS);
        if self.turns.len() >= WAVE_TURNS {
            *self = Wave { origin: self.origin, ..Wave::default() };
            return true;
        }
        false
    }

    /// [`feed`](Self::feed) at `now`.
    fn feed_at(&mut self, now: Instant, x: f64, y: f64) -> bool {
        let origin = *self.origin.get_or_insert(now);
        self.feed(secs(now, origin), x, y)
    }
}

impl Session {
    /// Why a high-five can't go out now, if it can't.
    pub fn high_five_blocker(&self) -> Option<&'static str> {
        let live = self.live();
        if live.status != Status::Live {
            Some("high-fives need a live session")
        } else if !live.high_fives {
            // Its `ready` said it reads signals, but it never said it takes high-fives.
            Some("the session's host runs an older version without high-fives")
        } else {
            None
        }
    }

    /// Raise your hand to `peer` (a client id in the session); true when theirs is up for you here,
    /// so yours answers it. The high-five itself is the host's to confirm: it plays when the host
    /// passes your hand back to you as met.
    pub fn live_high_five(&mut self, peer: u32) -> Result<bool> {
        const CMD: &str = "collab.highFive";
        if let Some(why) = self.high_five_blocker() {
            return Err(EngineError::Disabled(CMD.into(), why.into()));
        }
        let Some(live) = self.live_mut() else { return Err(EngineError::Disabled(CMD.into(), "high-fives need a live session".into())) };
        let Some(me) = live.info.as_ref().map(|i| i.me) else { return Err(bad(CMD, "you aren't in the session yet")) };
        if peer == me || !live.peers.contains_key(&peer) {
            return Err(bad(CMD, format!("nobody else in the session has id {peer} (see `collab.peers`)")));
        }
        let now = Instant::now();
        if !live.hands.may_raise(me, now) {
            return Err(bad(CMD, "your hand just went up: wait a moment before raising it again"));
        }
        let id = live.id;
        let answers = live.hands.waiting_for(peer, me, now);
        live.hands.raise(me, peer, now);
        self.live.send(id, [ClientMsg::Signal(Signal::high_five(peer))]);
        Ok(answers)
    }

    /// A raised hand the host passed on (`from` in the session, or you: the host passes yours back
    /// with its verdict), checked again: raised to someone else in it (you included). `met`: the
    /// host found it met the hand `to` raised back in time, on its clock; this app doesn't measure
    /// that again, nor the one-second gap, since hands passed on seconds apart can arrive here
    /// together (a busy network, a window in the background) and every app must show the same.
    /// Each is taken in the order the host sent them, yours too: what yours shows before it comes
    /// back is only feedback, and your next hand's gap counts from when you raised it.
    pub(super) fn live_hand_in(live: &mut super::Live, from: u32, to: u32, met: bool) {
        let me = live.info.as_ref().map(|i| i.me);
        let known = |id: u32| live.peers.contains_key(&id) || me == Some(id);
        if to == from || !known(from) || !known(to) {
            return;
        }
        let now = Instant::now();
        if met {
            live.hands.meet(from, to, now);
        } else {
            live.hands.show(from, to, now);
        }
    }

    /// Your cursor in the active document's session is at `at` (page coordinates; `None`: off the
    /// canvas). `screen` is where the pointer itself is on the screen (pixels) when it is a
    /// gesture sample: over the canvas with no button held and nothing else under way; `None`
    /// otherwise, which starts the wave over. Only `screen` makes waves, so a view that pans or
    /// zooms under a still pointer, or a drag, never does. A wave made all along next to someone's
    /// cursor you can see (within [`WAVE_NEAR`] pixels, on your page, with View ▸ Multiplayer
    /// cursors on) raises your hand to them; moving away from them, or nearer someone else, starts
    /// it over.
    pub fn live_pointer(&mut self, at: Option<(f64, f64)>, screen: Option<(f64, f64)>) {
        if self.branch_pointer(at, false) {
            return;
        }
        let page = self.page().ok();
        let shared = self.live_shared();
        let zoom = self.ds().map_or(1.0, |d| d.view.zoom);
        let zoom = if zoom.is_finite() && zoom > 0.0 { zoom } else { 1.0 };
        let cursors = self.ds().map_or(true, |d| d.view.multiplayer_cursors);
        let Some(live) = self.live_mut() else { return };
        live.cursor = at;
        let (Some((x, y)), Some((sx, sy))) = (at, screen) else {
            live.hands.wave = Wave::default();
            return;
        };
        if live.status != Status::Live || !live.high_fives {
            return;
        }
        // The nearest of the others' cursors on your page (before the document arrives, on
        // whatever page shows), when they show.
        let near = live
            .presence
            .iter()
            .filter(|(id, _)| cursors && live.peers.contains_key(id))
            .filter_map(|(id, p)| p.cursor.filter(|_| !shared || presence_page(p) == page).map(|(_, cx, cy)| (*id, (cx - x).hypot(cy - y) * zoom)))
            .filter(|(_, d)| *d <= WAVE_NEAR)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id);
        let Some(peer) = near else {
            live.hands.wave = Wave::default();
            return;
        };
        if live.hands.wave_to.replace(peer) != Some(peer) {
            live.hands.wave = Wave::default();
        }
        // Too soon after the last one: the wave is let go.
        if live.hands.wave.feed_at(Instant::now(), sx, sy) {
            let _ = self.live_high_five(peer);
        }
    }
}

/// `collab.highFive {peer}`.
pub(super) fn high_five_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "collab.highFive";
    let peer = p
        .get("peer")
        .ok_or_else(|| bad(CMD, "give `peer`: a client id from `collab.peers`"))?
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .ok_or_else(|| bad(CMD, "`peer` must be a client id from `collab.peers`"))?;
    let answers = s.live_high_five(peer)?;
    let name = s.live().peers.get(&peer).map(|p| p.name.clone());
    Ok(json!({"peer": peer, "name": name, "answers": answers}))
}

/// The hand `who` has up, for `collab.peers` (`null`: none).
pub(super) fn hand_json(hands: &Hands, who: u32) -> Value {
    hands.get(who, Instant::now()).map_or(Value::Null, |h| json!({"to": h.to, "clapped": h.clap.is_some()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds `xs` one sample every `dt` seconds from `t0`; whether any completed a wave.
    fn wave(w: &mut Wave, t0: f64, dt: f64, xs: &[f64], y: impl Fn(usize) -> f64) -> bool {
        xs.iter().enumerate().fold(false, |hit, (i, x)| w.feed(t0 + dt * i as f64, *x, y(i)) || hit)
    }

    #[test]
    fn a_quick_side_to_side_wave_is_one() {
        let mut w = Wave::default();
        // Right, left, right, left: three turns in under a second.
        let xs = [0.0, 20.0, 40.0, 20.0, 0.0, 20.0, 40.0, 20.0, 0.0];
        assert!(wave(&mut w, 0.0, 0.08, &xs, |_| 100.0));
        // It starts over: the next sample alone isn't one.
        assert!(!w.feed(0.8, 20.0, 100.0));
    }

    #[test]
    fn slow_small_or_steep_movement_is_no_wave() {
        let xs = [0.0, 20.0, 40.0, 20.0, 0.0, 20.0, 40.0, 20.0, 0.0];
        // Too slow: the turns spread over more than a second.
        assert!(!wave(&mut Wave::default(), 0.0, 0.3, &xs, |_| 0.0));
        // Wobbles smaller than a stroke.
        let small = [0.0, 6.0, 12.0, 6.0, 0.0, 6.0, 12.0, 6.0, 0.0];
        assert!(!wave(&mut Wave::default(), 0.0, 0.05, &small, |_| 0.0));
        // Up and down as much as across: a scribble, not a wave.
        assert!(!wave(&mut Wave::default(), 0.0, 0.05, &xs, |i| i as f64 * 30.0));
        // Moving one way.
        let line: Vec<f64> = (0..20).map(|i| f64::from(i) * 20.0).collect();
        assert!(!wave(&mut Wave::default(), 0.0, 0.03, &line, |_| 0.0));
        // Not a number.
        assert!(!Wave::default().feed(f64::NAN, 0.0, 0.0));
    }

    #[test]
    fn a_pause_starts_the_wave_over() {
        let mut w = Wave::default();
        assert!(!wave(&mut w, 0.0, 0.08, &[0.0, 20.0, 40.0, 20.0, 0.0, 20.0, 40.0], |_| 0.0));
        // Over a second later: what came before doesn't count.
        assert!(!wave(&mut w, 2.0, 0.08, &[20.0, 0.0], |_| 0.0));
    }

    #[test]
    fn hands_raised_wait_until_the_host_says_they_met() {
        let mut h = Hands::default();
        let t0 = Instant::now();
        let at = |s: f64| t0 + Duration::from_secs_f64(s);
        h.raise(1, 2, t0);
        assert_eq!(h.get(1, at(1.0)).unwrap().stage(at(1.0)), Some((false, 1.0)));
        assert!(h.waiting_for(1, 2, at(1.0)) && !h.waiting_for(1, 3, at(1.0)));
        // Raised to someone else: still waiting.
        h.raise(3, 1, at(0.5));
        assert!(h.get(1, at(1.0)).unwrap().clap.is_none());
        // 2's hand raised back, here, isn't the high-five: the host decides that.
        h.raise(2, 1, at(2.0));
        assert!(h.get(1, at(2.0)).unwrap().clap.is_none() && h.get(2, at(2.0)).unwrap().clap.is_none());
        // The host says they met: both play the high-five.
        h.meet(2, 1, at(2.0));
        assert_eq!(h.get(1, at(2.0)).unwrap().clap, Some(at(2.0)));
        assert_eq!(h.get(2, at(2.0)).unwrap().clap, Some(at(2.0)));
        assert_eq!(h.get(2, at(2.2)).unwrap().alpha(at(2.2), false), 1.0);
        // Then they fade, and are gone.
        let fading = h.get(2, at(2.0 + HIGH_FIVE_CLAP + HIGH_FIVE_FADE / 2.0)).unwrap();
        assert!((fading.alpha(at(2.0 + HIGH_FIVE_CLAP + HIGH_FIVE_FADE / 2.0), false) - 0.5).abs() < 1e-3);
        assert_eq!(fading.alpha(at(2.0 + HIGH_FIVE_CLAP + HIGH_FIVE_FADE / 2.0), true), 0.0, "reduced motion: no fade");
        assert!(h.get(2, at(2.0 + HIGH_FIVE_CLAP + HIGH_FIVE_FADE)).is_none());
        assert_eq!(h.showing(at(2.0 + HIGH_FIVE_CLAP + HIGH_FIVE_FADE)).count(), 1, "3's hand still waits");
    }

    #[test]
    fn a_hand_waits_its_time_then_fades() {
        let mut h = Hands::default();
        let t0 = Instant::now();
        let at = |s: f64| t0 + Duration::from_secs_f64(s);
        h.raise(1, 2, t0);
        assert!(!h.waiting_for(1, 2, at(HIGH_FIVE_WAIT + 0.1)), "no longer waiting here");
        assert!(h.get(1, at(HIGH_FIVE_WAIT + HIGH_FIVE_FADE)).is_none());
        // A high-five the host found met plays even when the other hand never showed here (or
        // faded before the verdict arrived), raised to the one who met it.
        h.meet(3, 4, at(10.0));
        let theirs = *h.get(4, at(10.0)).unwrap();
        assert_eq!((theirs.to, theirs.clap), (3, Some(at(10.0))));
        assert_eq!(h.get(3, at(10.0)).unwrap().to, 4);
        // The waiting hand it met keeps when it went up.
        h.raise(5, 6, at(20.0));
        h.meet(6, 5, at(21.0));
        assert_eq!(h.get(5, at(21.0)).unwrap().at, at(20.0));
    }

    #[test]
    fn hands_go_up_at_most_once_a_gap() {
        let mut h = Hands::default();
        let t0 = Instant::now();
        let gap = Duration::from_millis(Signal::HIGH_FIVE_GAP_MS);
        assert!(h.may_raise(1, t0));
        h.raise(1, 2, t0);
        assert!(!h.may_raise(1, t0 + gap / 2));
        assert!(h.may_raise(2, t0 + gap / 2), "per person");
        assert!(h.may_raise(1, t0 + gap));
        // Leaving takes the hands by and to someone, and only the leaver's wait.
        h.raise(3, 1, t0);
        h.forget(1);
        assert_eq!(h.showing(t0).count(), 0);
        assert!(!h.may_raise(3, t0 + gap / 2), "3's hand went, its wait stays");
        assert!(h.may_raise(1, t0 + gap / 2));
        h.clear();
        assert!(h.may_raise(3, t0 + gap / 2));
    }
}
