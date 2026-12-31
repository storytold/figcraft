//! A shared logger for tests that check warnings. A process has one global logger, so tests that
//! install their own race each other: this installs one logger and serializes captures.

use std::sync::{Mutex, Once};

static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());
static CAPTURING: Mutex<()> = Mutex::new(());

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        if let Ok(mut lines) = LINES.lock() {
            lines.push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

static LOG: Capture = Capture;

fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        log::set_logger(&LOG).expect("the test logger is installed once");
        log::set_max_level(log::LevelFilter::Warn);
    });
}

/// Run `f` with the shared test logger installed, returning its result with the warnings logged
/// while it ran. One capture runs at a time so captures do not mix.
pub fn capture<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
    install();
    let _slot = CAPTURING.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(mut lines) = LINES.lock() {
        lines.clear();
    }
    let out = f();
    let lines = LINES.lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default();
    (out, lines)
}
