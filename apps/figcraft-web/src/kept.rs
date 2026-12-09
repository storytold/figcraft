//! What the page keeps across reloads, in the browser's local storage: your name (Preferences ▸
//! Your name), so a reload or a later visit joins live sessions and comments as you, and your board
//! timer music (which loop, how loud, muted).

use figcraft_engine::Session;
use figcraft_engine::timer_music::TimerMusic;
use serde_json::{Value, json};

/// Put back the name the page kept, checked as one typed in Preferences: the page's
/// storage is anyone's to change.
pub fn restore_name(session: &mut Session, kept: Option<String>) {
    if let Some(name) = kept
        && let Err(e) = session.execute("pref.userName", &json!({"name": name}))
    {
        log::warn!("the kept name wasn't used: {e}");
    }
}

/// The timer music settings as the page keeps them.
pub fn timer_music(m: &TimerMusic) -> String {
    json!({"track": m.track.id(), "volume": m.volume, "muted": m.muted}).to_string()
}

/// Put back the timer music the page kept, checked as `board.timerMusic` checks it; anything it
/// refuses leaves the default.
pub fn restore_timer_music(session: &mut Session, kept: Option<String>) {
    let Some(kept) = kept.and_then(|k| serde_json::from_str::<Value>(&k).ok()).filter(Value::is_object) else { return };
    let before = session.prefs_unsaved;
    if let Err(e) = session.execute("board.timerMusic", &kept) {
        log::warn!("the kept timer music wasn't used: {e}");
    }
    // Read back, not changed: nothing new to keep.
    session.prefs_unsaved = before;
}

#[cfg(test)]
mod tests {
    use figcraft_engine::Session;
    use figcraft_engine::timer_music::TimerMusic;
    use serde_json::json;

    use super::{restore_name, restore_timer_music, timer_music};

    /// A mute kept by one page is there on the next; junk in the storage leaves the default.
    #[test]
    fn the_timer_music_survives_a_reload() {
        let mut before = Session::new();
        before.execute("board.timerMusic", &json!({"track": "upbeat", "volume": 0.3, "muted": true})).unwrap();
        let mut after = Session::new();
        restore_timer_music(&mut after, Some(timer_music(&before.prefs.timer_music)));
        assert_eq!(after.prefs.timer_music, before.prefs.timer_music);
        for junk in ["", "loud", "[1]", r#"{"track": "polka", "muted": true}"#] {
            let mut fresh = Session::new();
            restore_timer_music(&mut fresh, Some(junk.into()));
            assert_eq!(fresh.prefs.timer_music, TimerMusic::default(), "{junk}");
        }
    }

    /// What one page kept, the next one restores; junk in the storage is cleaned like typing.
    #[test]
    fn the_name_survives_a_reload() {
        let mut before = Session::new();
        before.execute("pref.userName", &json!({"name": "  Alice "})).unwrap();
        let kept = before.prefs.user_name.clone();
        let mut after = Session::new();
        restore_name(&mut after, Some(kept));
        assert_eq!(after.prefs.user_name, "Alice");
        let mut fresh = Session::new();
        restore_name(&mut fresh, None);
        assert_eq!(fresh.prefs.user_name, Session::new().prefs.user_name, "nothing kept: the default");
        restore_name(&mut fresh, Some(format!("Bob\u{7}{}", "x".repeat(500))));
        assert!(fresh.prefs.user_name.starts_with("Bobx") && fresh.prefs.user_name.chars().count() == 64);
    }
}
