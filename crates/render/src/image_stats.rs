//! What the decoded-image cache did, for tests and the timing test
//! ([`crate::real_file_bench_tests`]): test builds count decodes and time the cache's work. Other
//! builds do nothing here.

/// The cache's steps that are timed.
#[derive(Clone, Copy)]
pub(crate) enum Step {
    /// Decoding an image's bytes.
    Decode = 0,
    /// The adjustments and colour conversion after a decode.
    Finish = 1,
    /// Averaging a decode down to the size asked for.
    Shrink = 2,
    /// Averaging a larger copy down instead of decoding.
    FromLarger = 3,
}

#[cfg(not(test))]
mod imp {
    use super::Step;

    #[inline]
    pub(crate) fn time<T>(_: Step, f: impl FnOnce() -> T) -> T {
        f()
    }

    #[inline]
    pub(crate) fn decoded(_: &str) {}
}

pub(crate) use imp::*;

#[cfg(test)]
mod imp {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use std::sync::{Mutex, OnceLock};

    use super::Step;

    /// Per step: how many times, and nanoseconds summed over threads.
    static TIMES: [(AtomicU64, AtomicU64); 4] = [const { (AtomicU64::new(0), AtomicU64::new(0)) }; 4];

    fn decodes() -> &'static Mutex<HashMap<String, u32>> {
        static D: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
        D.get_or_init(|| Mutex::new(HashMap::new()))
    }

    pub(crate) fn time<T>(step: Step, f: impl FnOnce() -> T) -> T {
        let started = std::time::Instant::now();
        let out = f();
        let (n, ns) = &TIMES[step as usize];
        n.fetch_add(1, Relaxed);
        ns.fetch_add(u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX), Relaxed);
        out
    }

    pub(crate) fn decoded(hash: &str) {
        *decodes().lock().unwrap().entry(hash.to_string()).or_default() += 1;
    }

    /// Per [`Step`]: how many times so far, and the nanoseconds it took summed over threads.
    pub(crate) fn times() -> [(u64, u64); 4] {
        TIMES.each_ref().map(|(n, ns)| (n.load(Relaxed), ns.load(Relaxed)))
    }

    /// How many different images have been decoded so far.
    pub(crate) fn images_decoded() -> usize {
        decodes().lock().unwrap().len()
    }

    /// How many times image `hash` has been decoded.
    pub(crate) fn decodes_of(hash: &str) -> u32 {
        decodes().lock().unwrap().get(hash).copied().unwrap_or(0)
    }
}
