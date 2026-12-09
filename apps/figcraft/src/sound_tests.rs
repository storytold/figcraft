//! The timer music's loop as the sound output reads it: round and round without a gap, at the
//! output's own rate, with every volume change eased in rather than a click.

use std::sync::Arc;

use crate::sound::LoopSource;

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
