//! The timer music's loop as the sound output reads it: round and round without a gap, at the
//! output's own rate, with every volume change eased in rather than a click.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use crate::sound::{LoopSource, Shared, Wake, in_background};

fn shared() -> Shared {
    Arc::new(Mutex::new(LoopSource::new(vec![1.0f32; 100].into(), 100, 100, 1.0)))
}

/// A wake that says on `rx` that it was called.
fn wake() -> (Wake, mpsc::Receiver<()>) {
    let (tx, rx) = mpsc::channel();
    (
        Arc::new(move || {
            let _ = tx.send(());
        }),
        rx,
    )
}

/// An output that opens in the background and fails once the app was told it plays: the loop
/// says so and the app is woken to look.
#[test]
fn a_failure_while_opening_in_the_background_reaches_the_app() {
    // It fails to connect, or connects and fails to start the stream.
    for connects in [false, true] {
        let shared = shared();
        let (wake, woken) = wake();
        let _output = in_background(
            shared.clone(),
            wake,
            move || if connects { Ok(()) } else { Err("no server".to_string()) },
            |(), _| Err::<(), _>("no stream".to_string()),
            |()| Ok(()),
        )
        .expect("the thread starts");
        woken.recv_timeout(std::time::Duration::from_secs(10)).expect("the app is woken");
        assert!(shared.lock().unwrap().failed());
    }
}

/// Stopped while still connecting: the stream never starts, and nothing is reported as failed.
#[test]
fn a_stop_while_connecting_never_starts_the_stream() {
    let shared = shared();
    let (wake, woken) = wake();
    let (go, wait) = mpsc::channel::<()>();
    let (done, finished) = mpsc::channel::<()>();
    let started = Arc::new(AtomicBool::new(false));
    let started_too = started.clone();
    let output = in_background(
        shared.clone(),
        wake,
        move || wait.recv().map_err(|e| e.to_string()),
        move |(), _| {
            started_too.store(true, Ordering::SeqCst);
            Ok(())
        },
        // Dropped with the thread's work, whichever way it ends.
        move |()| {
            drop(done);
            Ok(())
        },
    )
    .expect("the thread starts");
    drop(output);
    go.send(()).unwrap();
    assert!(finished.recv().is_err(), "the thread ended");
    assert!(!started.load(Ordering::SeqCst), "never started");
    assert!(woken.try_recv().is_err() && !shared.lock().unwrap().failed());
}

/// Once the app stops the loop, an output that still asks for samples gets silence.
#[test]
fn a_stopped_loop_is_silent_at_once() {
    let shared = shared();
    let mut out = vec![0.0f32; 4000];
    shared.lock().unwrap().fill(&mut out, 1);
    assert!(out.iter().any(|s| *s > 0.5));
    shared.lock().unwrap().silence();
    shared.lock().unwrap().fill(&mut out, 1);
    assert!(out.iter().all(|s| *s == 0.0));
}

#[test]
fn the_loop_goes_on_from_its_start_at_any_output_rate() {
    let pcm: Arc<[f32]> = (0..100).map(|i| i as f32 / 100.0).collect::<Vec<_>>().into();
    let mut src = LoopSource::new(pcm.clone(), 100, 100, 1.0);
    let mut out = vec![0.0f32; 300];
    src.fill(&mut out, 1);
    // Past the volume's ease-in, the second time round is the first again.
    assert!((out[150] - out[250]).abs() < 1e-6, "{} {}", out[150], out[250]);
    // At twice the rate the loop takes twice as many output samples, each channel the same.
    let mut src = LoopSource::new(pcm, 100, 200, 1.0);
    let mut out = vec![0.0f32; 2 * 800];
    src.fill(&mut out, 2);
    assert!(out.chunks(2).all(|f| f[0] == f[1]));
    assert!((out[2 * 300] - out[2 * 700]).abs() < 1e-6);
}

#[test]
fn volume_changes_are_eased_in() {
    let pcm: Arc<[f32]> = vec![1.0f32; 1000].into();
    let mut src = LoopSource::new(pcm, 48_000, 48_000, 1.0);
    let mut out = vec![0.0f32; 4000];
    src.fill(&mut out, 1);
    let biggest_step = |o: &[f32]| o.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
    assert!(out[0] < 0.01 && out[3999] > 0.99, "starts from silence and reaches the volume");
    assert!(biggest_step(&out) < 0.01, "no click");
    src.set_volume(0.0);
    src.fill(&mut out, 1);
    assert!(out[3999] < 0.01 && biggest_step(&out) < 0.01, "and down to silence the same way");
    src.set_volume(f32::NAN);
    src.fill(&mut out, 1);
    assert!(out.iter().all(|s| s.is_finite()));
}
