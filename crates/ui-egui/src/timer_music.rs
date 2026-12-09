//! Music while a board's timer runs: the loops, made here from a few notes each (no recordings),
//! and the frame-by-frame step that starts and stops them through the platform's sound output as
//! the open boards' timers run, pause, run out and stop. The settings are `board.timerMusic`.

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
/// music stops then even while nothing else draws.
pub fn sync(app: &mut FigApp, ctx: &egui::Context) {
    let now = figcraft_engine::cmd::facilitate::now_ms();
    let left = figcraft_engine::timer_music::running_left(app.session.docs.iter().map(|d| d.doc.as_ref()), now);
    let settings = app.session.prefs.timer_music;
    let Some(cue) = app.timer_music.player.step(left.is_some() && app.services.sound(), &settings) else {
        if let Some(left) = left.filter(|_| app.timer_music.player.playing()) {
            ctx.request_repaint_after(std::time::Duration::from_millis(left.saturating_add(5)));
        }
        return;
    };
    match cue {
        Cue::Play { track, volume } => {
            let pcm = app.timer_music.loop_of(track);
            if !app.services.loop_play(pcm, RATE, volume) {
                app.timer_music.player.refused();
            }
        }
        Cue::Volume(volume) => app.services.loop_volume(volume),
        Cue::Stop => app.services.loop_stop(),
    }
    if let Some(left) = left {
        ctx.request_repaint_after(std::time::Duration::from_millis(left.saturating_add(5)));
    }
}

/// The music part of the timer's popover: which loop, how loud, and mute. Each change is
/// `board.timerMusic`, kept with your preferences.
pub fn settings(app: &mut FigApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let m = app.session.prefs.timer_music;
    ui.label(RichText::new(tr("Music")).font(semibold(12.0)));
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
    let mut notes = Vec::new();
    match track {
        Track::Calm => {
            // C major 7, A minor 7, F major 7, G6: one chord a bar, a few notes floating over it.
            let chords: [[u8; 4]; 4] = [[48, 55, 64, 71], [45, 52, 60, 67], [41, 48, 57, 64], [43, 50, 59, 64]];
            let tune: [[u8; 2]; 4] = [[76, 79], [72, 76], [77, 72], [74, 71]];
            for (bar, (chord, tune)) in chords.iter().zip(tune).enumerate() {
                let at = bar as f32 * 4.0;
                for p in chord {
                    notes.push(n(at, 4.0, *p, 0.16, Voice::Pad));
                }
                notes.push(n(at + 1.0, 1.5, tune[0], 0.12, Voice::Pluck));
                notes.push(n(at + 2.5, 1.5, tune[1], 0.10, Voice::Pluck));
            }
            Song { bpm: 70.0, beats: 16, notes }
        }
        Track::Focus => {
            // A minor, F, C, G picked in eighths over a bass on the first and third beats.
            let chords: [[u8; 3]; 4] = [[57, 60, 64], [53, 57, 60], [55, 60, 64], [55, 59, 62]];
            let roots = [45u8, 41, 48, 43];
            let order = [0usize, 1, 2, 1, 0, 2, 1, 2];
            for (bar, (chord, root)) in chords.iter().zip(roots).enumerate() {
                let at = bar as f32 * 4.0;
                for (i, k) in order.iter().enumerate() {
                    let up = if i >= 4 { 12 } else { 0 };
                    notes.push(n(at + i as f32 * 0.5, 0.9, chord[*k] + up, 0.13, Voice::Pluck));
                }
                notes.push(n(at, 1.8, root, 0.32, Voice::Bass));
                notes.push(n(at + 2.0, 1.8, root, 0.26, Voice::Bass));
                for p in chord {
                    notes.push(n(at, 4.0, *p, 0.05, Voice::Pad));
                }
            }
            Song { bpm: 88.0, beats: 16, notes }
        }
        Track::Upbeat => {
            // F, G, E minor, A minor with a skipping bass, a light beat and a short tune.
            let chords: [[u8; 3]; 4] = [[65, 69, 72], [67, 71, 74], [64, 67, 71], [69, 72, 76]];
            let roots = [41u8, 43, 40, 45];
            let tune: [[u8; 4]; 4] = [[81, 79, 77, 76], [74, 76, 79, 76], [76, 74, 71, 72], [76, 77, 79, 81]];
            for (bar, ((chord, root), tune)) in chords.iter().zip(roots).zip(tune).enumerate() {
                let at = bar as f32 * 4.0;
                for beat in 0..4 {
                    let b = at + beat as f32;
                    notes.push(n(b, 0.45, root + if beat % 2 == 1 { 12 } else { 0 }, 0.28, Voice::Bass));
                    notes.push(n(b + 0.5, 0.4, root + 7, 0.18, Voice::Bass));
                    if beat % 2 == 0 {
                        notes.push(n(b, 0.5, 36, 0.5, Voice::Kick));
                    }
                    notes.push(n(b + 0.5, 0.15, 0, 0.12, Voice::Tick));
                    notes.push(n(b + 0.5, 0.5, chord[beat % 3], 0.09, Voice::Pluck));
                }
                for (i, p) in tune.iter().enumerate() {
                    notes.push(n(at + i as f32, 0.8, *p, 0.11, Voice::Pluck));
                }
            }
            Song { bpm: 112.0, beats: 16, notes }
        }
    }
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
    let count = ((len + tail) * sr) as usize;
    // A fixed noise for the tick, the same every time the loop is made.
    let mut seed: u32 = 0x9E37_79B9;
    let mut last = 0.0f32;
    for i in 0..count.min(total) {
        let t = i as f32 / sr;
        let s = match v {
            Voice::Pad => {
                let attack = (t / 0.5).min(1.0);
                let release = if t > len { (1.0 - (t - len) / tail).max(0.0) } else { 1.0 };
                let wave = (TAU * f * t).sin() + 0.3 * (TAU * f * 2.003 * t).sin() + 0.15 * (TAU * f * 0.997 * t).sin();
                wave * attack * release * 0.6
            }
            Voice::Pluck => {
                let env = (-t * 6.0).exp() * (t / 0.004).min(1.0);
                ((TAU * f * t).sin() + 0.4 * (TAU * f * 2.0 * t).sin() * (-t * 10.0).exp()) * env
            }
            Voice::Bass => {
                let env = (t / 0.01).min(1.0) * (-t * 2.5).exp() * if t > len { (1.0 - (t - len) / tail).max(0.0) } else { 1.0 };
                ((TAU * f * t).sin() + 0.25 * (TAU * f * 2.0 * t).sin()) * env
            }
            Voice::Kick => {
                // A falling pitch: 110 Hz down to 45.
                let phase = TAU * (45.0 * t + 65.0 * (1.0 - (-t * 30.0).exp()) / 30.0);
                phase.sin() * (-t * 9.0).exp()
            }
            Voice::Tick => {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let noise = seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
                // Only the hiss: each sample less the one before.
                let hiss = noise - last;
                last = noise;
                hiss * (-t * 60.0).exp() * 0.5
            }
        };
        let k = (start + i) % total;
        out[k] += s * gain;
    }
}
