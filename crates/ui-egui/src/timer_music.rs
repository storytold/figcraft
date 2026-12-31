//! Music while a board's timer runs: the loops, made here from a few notes each (no recordings),
//! and the frame-by-frame step that starts and stops them through the platform's sound output as
//! the open boards' timers run, pause, run out and stop. The settings are `board.timerMusic`.

use crate::controls::EditorUi as _;
use std::sync::Arc;

use egui::{RichText, Ui};
use figcraft_engine::timer_music::{Cue, MusicPlayer, Track};
use serde_json::json;

use crate::FigApp;
use crate::i18n::{tr, tr_noop};
use crate::icons::Icon;
use crate::theme::{Tokens, semibold};
use crate::widgets;

/// Samples a second the loops are made at (the sound output resamples to its own).
pub const RATE: u32 = 48_000;

/// The loops' names, translated where shown.
const NAMES: [&str; 3] = [tr_noop("Calm"), tr_noop("Focus"), tr_noop("Upbeat")];

/// The music's state for the whole app: one loop plays at most, whichever window shows.
#[derive(Default)]
pub struct TimerMusicUi {
    player: MusicPlayer,
    /// Loops already made, kept while the app runs.
    made: Vec<(Track, Arc<[f32]>)>,
}

impl TimerMusicUi {
    fn loop_of(&mut self, track: Track) -> Arc<[f32]> {
        if let Some((_, pcm)) = self.made.iter().find(|(t, _)| *t == track) {
            return pcm.clone();
        }
        let pcm: Arc<[f32]> = make(track, RATE).into();
        self.made.push((track, pcm.clone()));
        pcm
    }

    /// The sound output couldn't play the music meant to be heard now.
    pub fn is_silent(&self) -> bool {
        self.player.is_silent()
    }
}

/// Start, change or stop the music for this frame: it plays while a timer counts down on any open
/// board and your settings let it be heard. Wakes the app when the soonest timer runs out, so the
/// music stops then even while nothing else draws (the wake runs the logic-only tick of a hidden
/// window too). Runs from that tick and after every UI pass.
pub fn sync(app: &mut FigApp, ctx: &egui::Context) {
    let now = figcraft_engine::cmd::facilitate::now_ms();
    let left = figcraft_engine::timer_music::running_left(app.session.docs.iter().map(|d| d.doc.as_ref()), now);
    let settings = app.session.prefs.timer_music;
    match app.timer_music.player.step(left.is_some() && app.services.sound(), &settings) {
        Some(Cue::Play { track, volume }) => {
            let pcm = app.timer_music.loop_of(track);
            if !app.services.loop_play(pcm, RATE, volume) {
                app.timer_music.player.refused();
            }
        }
        Some(Cue::Volume(volume)) => app.services.loop_volume(volume),
        Some(Cue::Stop) => app.services.loop_stop(),
        None => {}
    }
    // An output that failed after it started: as if it had refused the loop.
    if app.timer_music.player.playing() && app.services.loop_failed() {
        app.services.loop_stop();
        app.timer_music.player.refused();
    }
    if let Some(left) = left.filter(|_| app.timer_music.player.playing()) {
        crate::repaint_in(ctx, (left as f64 + 5.0) / 1000.0);
    }
}

/// The music part of the timer's popover: which loop, how loud, and mute. Each change is
/// `board.timerMusic`, kept with your preferences.
pub fn settings(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let m = app.session.prefs.timer_music;
    ui.caption(RichText::new(tr("Music")).font(semibold(12.0)));
    let mut change = None;
    let names = NAMES.map(tr);
    let active = Track::ALL.iter().position(|t| *t == m.track).unwrap_or(0);
    if let Some(i) = widgets::segmented_text(ui, &names, active).filter(|i| *i != active)
        && let Some(track) = Track::ALL.get(i)
    {
        change = Some(json!({"track": track.id()}));
    }
    ui.horizontal(|ui| {
        let (icon, tip) = if m.muted { (Icon::SoundOff, tr("Unmute music")) } else { (Icon::Sound, tr("Mute music")) };
        if crate::icons::button(ui, icon, 24.0, m.muted, tip).clicked() {
            change = Some(json!({"muted": !m.muted}));
        }
        let id = egui::Id::unique("board_timer_music_volume");
        let shown = if m.muted { 0.0 } else { m.volume };
        if let Some((v, _)) = widgets::slider(ui, id, 0.0..=1.0, None, Some(shown), 180.0, tr("Music volume")) {
            // Double-click: back to the usual volume. Moving it while muted unmutes.
            let volume = v.unwrap_or(figcraft_engine::timer_music::TimerMusic::default().volume);
            change = Some(json!({"volume": volume, "muted": false}));
        }
    });
    if !app.services.sound() || app.timer_music.is_silent() {
        widgets::note(ui, tr("There is no sound output here: the timer runs without music."), t.text_secondary);
    } else {
        widgets::note(ui, tr("Plays on this computer while the timer runs; others choose their own."), t.text_secondary);
    }
    if let Some(p) = change {
        app.run("board.timerMusic", p);
    }
}

/// The music button in the pill while a timer is shown: it opens the music settings, and shows
/// whether the music is muted.
pub fn button(app: &mut FigApp, ui: &mut Ui, cell: f32) {
    let muted = !app.session.prefs.timer_music.audible();
    let icon = if muted { Icon::SoundOff } else { Icon::Sound };
    let resp = crate::icons::button(ui, icon, cell, false, tr("Timer music"));
    crate::right::menu_popup(&resp).width(260.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(6.0, 8.0);
        ui.add_space(2.0);
        settings(app, ui);
    });
}

/// A loop of `track` at `rate` samples a second: one channel, peaks within ±0.8, and as long as a
/// whole number of bars, its tails wrapped round to the start so it repeats without a seam.
pub fn make(track: Track, rate: u32) -> Vec<f32> {
    let rate = rate.max(8_000);
    let song = song(track);
    let beat = 60.0 / song.bpm;
    let len = ((song.beats as f32 * beat) * rate as f32).round() as usize;
    let mut out = vec![0.0f32; len.max(1)];
    for n in &song.notes {
        voice(&mut out, rate, n.at * beat, n.len * beat, n.pitch, n.gain, n.voice);
    }
    let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak > 0.0 {
        let k = 0.8 / peak;
        out.iter_mut().for_each(|s| *s *= k);
    }
    out
}

#[derive(Clone, Copy)]
enum Voice {
    /// Soft sustained chords.
    Pad,
    /// A plucked string's quick fall.
    Pluck,
    Bass,
    /// A low thump and a tick of noise: the light beat.
    Kick,
    Tick,
}

struct Note {
    /// When it starts and how long it lasts, in beats.
    at: f32,
    len: f32,
    /// A MIDI note number (60 is middle C).
    pitch: u8,
    gain: f32,
    voice: Voice,
}

struct Song {
    bpm: f32,
    beats: u32,
    notes: Vec<Note>,
}

fn n(at: f32, len: f32, pitch: u8, gain: f32, voice: Voice) -> Note {
    Note { at, len, pitch, gain, voice }
}

/// The notes of each loop: four bars of four beats over four chords.
fn song(track: Track) -> Song {
    match track {
        Track::Calm => calm(),
        Track::Focus => focus(),
        Track::Upbeat => upbeat(),
    }
}

/// C major 7, A minor 7, F major 7, G6: one chord a bar, a few notes floating over it.
fn calm() -> Song {
    let chords: [[u8; 4]; 4] = [[48, 55, 64, 71], [45, 52, 60, 67], [41, 48, 57, 64], [43, 50, 59, 64]];
    let tune: [[u8; 2]; 4] = [[76, 79], [72, 76], [77, 72], [74, 71]];
    let mut notes = Vec::new();
    for (bar, (chord, tune)) in chords.iter().zip(tune).enumerate() {
        let at = bar as f32 * 4.0;
        notes.extend(chord.iter().map(|p| n(at, 4.0, *p, 0.16, Voice::Pad)));
        notes.push(n(at + 1.0, 1.5, tune[0], 0.12, Voice::Pluck));
        notes.push(n(at + 2.5, 1.5, tune[1], 0.10, Voice::Pluck));
    }
    Song { bpm: 70.0, beats: 16, notes }
}

/// A minor, F, C, G picked in eighths over a bass on the first and third beats.
fn focus() -> Song {
    let chords: [[u8; 3]; 4] = [[57, 60, 64], [53, 57, 60], [55, 60, 64], [55, 59, 62]];
    let roots = [45u8, 41, 48, 43];
    // Which chord note each eighth picks; the second half of the bar an octave up.
    let order = [0usize, 1, 2, 1, 0, 2, 1, 2];
    let mut notes = Vec::new();
    for (bar, (chord, root)) in chords.iter().zip(roots).enumerate() {
        let at = bar as f32 * 4.0;
        notes.extend(order.iter().enumerate().map(|(i, k)| n(at + i as f32 * 0.5, 0.9, chord[*k] + octave_up(i >= 4), 0.13, Voice::Pluck)));
        notes.push(n(at, 1.8, root, 0.32, Voice::Bass));
        notes.push(n(at + 2.0, 1.8, root, 0.26, Voice::Bass));
        notes.extend(chord.iter().map(|p| n(at, 4.0, *p, 0.05, Voice::Pad)));
    }
    Song { bpm: 88.0, beats: 16, notes }
}

/// F, G, E minor, A minor with a skipping bass, a light beat and a short tune.
fn upbeat() -> Song {
    let chords: [[u8; 3]; 4] = [[65, 69, 72], [67, 71, 74], [64, 67, 71], [69, 72, 76]];
    let roots = [41u8, 43, 40, 45];
    let tune: [[u8; 4]; 4] = [[81, 79, 77, 76], [74, 76, 79, 76], [76, 74, 71, 72], [76, 77, 79, 81]];
    let mut notes = Vec::new();
    for (bar, ((chord, root), tune)) in chords.iter().zip(roots).zip(tune).enumerate() {
        let at = bar as f32 * 4.0;
        for beat in 0..4 {
            upbeat_beat(&mut notes, at + beat as f32, beat, chord[beat % 3], root);
        }
        notes.extend(tune.iter().enumerate().map(|(i, p)| n(at + i as f32, 0.8, *p, 0.11, Voice::Pluck)));
    }
    Song { bpm: 112.0, beats: 16, notes }
}

/// One beat of [`upbeat`] at `b` beats in: the bass skipping up an octave every other beat, the
/// kick on the first and third, a tick and a chord note on the off-beat.
fn upbeat_beat(notes: &mut Vec<Note>, b: f32, beat: usize, chord_note: u8, root: u8) {
    let even = beat.is_multiple_of(2);
    notes.push(n(b, 0.45, root + octave_up(!even), 0.28, Voice::Bass));
    notes.push(n(b + 0.5, 0.4, root + 7, 0.18, Voice::Bass));
    if even {
        notes.push(n(b, 0.5, 36, 0.5, Voice::Kick));
    }
    notes.push(n(b + 0.5, 0.15, 0, 0.12, Voice::Tick));
    notes.push(n(b + 0.5, 0.5, chord_note, 0.09, Voice::Pluck));
}

/// Twelve semitones when `up`.
fn octave_up(up: bool) -> u8 {
    if up { 12 } else { 0 }
}

/// The frequency of MIDI note `pitch`.
fn hz(pitch: u8) -> f32 {
    440.0 * 2f32.powf((f32::from(pitch) - 69.0) / 12.0)
}

/// Adds one note to `out`, starting `at` seconds in and lasting `len` seconds; what runs past the
/// end of the loop goes on at its start.
fn voice(out: &mut [f32], rate: u32, at: f32, len: f32, pitch: u8, gain: f32, v: Voice) {
    use std::f32::consts::TAU;
    let total = out.len();
    let sr = rate as f32;
    let start = (at * sr) as usize;
    let f = hz(pitch);
    // How long the sound rings on after the note (seconds).
    let tail = match v {
        Voice::Pad => 1.2,
        Voice::Pluck => 0.6,
        Voice::Bass => 0.2,
        Voice::Kick | Voice::Tick => 0.0,
    };
    // Fading out over the tail once the note is over.
    let release = |t: f32| if t > len { (1.0 - (t - len) / tail).max(0.0) } else { 1.0 };
    let count = ((len + tail) * sr) as usize;
    let mut noise = Hiss::default();
    for i in 0..count.min(total) {
        let t = i as f32 / sr;
        let s = match v {
            Voice::Pad => {
                let attack = (t / 0.5).min(1.0);
                let wave = (TAU * f * t).sin() + 0.3 * (TAU * f * 2.003 * t).sin() + 0.15 * (TAU * f * 0.997 * t).sin();
                wave * attack * release(t) * 0.6
            }
            Voice::Pluck => {
                let env = (-t * 6.0).exp() * (t / 0.004).min(1.0);
                ((TAU * f * t).sin() + 0.4 * (TAU * f * 2.0 * t).sin() * (-t * 10.0).exp()) * env
            }
            Voice::Bass => {
                let env = (t / 0.01).min(1.0) * (-t * 2.5).exp() * release(t);
                ((TAU * f * t).sin() + 0.25 * (TAU * f * 2.0 * t).sin()) * env
            }
            Voice::Kick => {
                // A falling pitch: 110 Hz down to 45.
                let phase = TAU * (45.0 * t + 65.0 * (1.0 - (-t * 30.0).exp()) / 30.0);
                phase.sin() * (-t * 9.0).exp()
            }
            Voice::Tick => noise.sample() * (-t * 60.0).exp() * 0.5,
        };
        let k = (start + i) % total;
        out[k] += s * gain;
    }
}

/// The tick's noise: fixed, the same every time the loop is made, and only its hiss (each sample
/// less the one before).
struct Hiss {
    seed: u32,
    last: f32,
}

impl Default for Hiss {
    fn default() -> Self {
        Self { seed: 0x9E37_79B9, last: 0.0 }
    }
}

impl Hiss {
    fn sample(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        let noise = self.seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
        let hiss = noise - self.last;
        self.last = noise;
        hiss
    }
}
