//! Ports a router kept open as the app quit ([`figcraft_engine::Prefs::kept_ports`]), in the
//! preferences file that every app window saves.
//!
//! Invariants:
//! - A save never drops one ([`merged`]): a window that read the preferences before the port was
//!   recorded knows nothing of it, and this record is the only word the person gets about it.
//! - Only the start that tells of one takes it out ([`forget`]).

use std::path::Path;

use figcraft_engine::live::Kept;
use figcraft_engine::{Prefs, Session};
use serde_json::{Value, json};

use crate::services::{config_dir, lock_state, read_state, write_state};

/// The ones to save with `prefs`: its own, and those in the file `on_disk`.
pub(crate) fn merged(prefs: &Prefs, on_disk: &Value) -> Vec<Kept> {
    let mut all = prefs.kept_ports.clone();
    for kept in recorded(on_disk) {
        if !all.contains(&kept) {
            all.push(kept);
        }
    }
    all
}

/// The app starts with the preferences in `session`: the person is told of the ports they hold, and
/// those are taken out of the file.
pub(crate) fn tell(session: &mut Session) {
    let told = session.prefs.kept_ports.clone();
    session.live_kept_ports();
    if let Some(dir) = config_dir() {
        forget(&dir, &told);
    }
}

/// The person is told of `told` now: take them out of the preferences in `dir`. One recorded since
/// stays. Where it can't be written they stay too, and are told again at the next start.
pub(crate) fn forget(dir: &Path, told: &[Kept]) {
    if told.is_empty() {
        return;
    }
    let written = lock_state(dir).and_then(|_lock| {
        let mut state = read_state(dir);
        let left: Vec<Kept> = recorded(&state).into_iter().filter(|k| !told.contains(k)).collect();
        let Some(prefs) = state.get_mut("prefs").and_then(Value::as_object_mut) else { return Ok(()) };
        prefs.insert("kept_ports".into(), json!(left));
        write_state(dir, &state)
    });
    if let Err(e) = written {
        log::warn!("preferences: couldn't take the told ports out in {}: {e}", dir.display());
    }
}

/// Those in the preferences file `on_disk` that can be read.
fn recorded(on_disk: &Value) -> Vec<Kept> {
    let all = on_disk.pointer("/prefs/kept_ports").and_then(Value::as_array);
    all.into_iter().flatten().filter_map(|k| serde_json::from_value(k.clone()).ok()).collect()
}
