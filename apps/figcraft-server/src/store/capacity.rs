//! Operator warnings for the store-wide limits. No file names or publisher details.
use super::Store;

#[derive(Default)]
pub(super) struct Capacity {
    files: Level,
    bytes: Level,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    #[default]
    Below,
    Near,
    Full,
}

impl Level {
    fn check(&mut self, key: &str, unit: &str, used: u64, limit: u64) {
        let next = if used >= limit {
            Self::Full
        } else if used >= limit - limit / 10 {
            Self::Near
        } else {
            Self::Below
        };
        if next > *self {
            let state = if next == Self::Full { "full" } else { "nearly_full" };
            log::warn!("event=storage_{state} setting={key} used={used} limit={limit} unit={unit}");
        }
        *self = next;
    }
}

impl Capacity {
    pub(super) fn check_bytes(&mut self, used: u64, limit: u64) {
        self.bytes.check("max_total_mb", "bytes", used, limit);
    }
}

impl Store {
    /// At startup and after publishing, removing or expiring files. Flushes also check log growth.
    pub(super) fn check_capacity(&mut self) {
        self.capacity.files.check("max_files", "files", self.files.len() as u64, self.cfg.max_files as u64);
        if self.cfg.hosting.open {
            let bytes = self.total_bytes();
            self.capacity.check_bytes(bytes, self.cfg.hosting.max_total_bytes);
        }
    }
}
