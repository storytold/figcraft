use moxcms::{ColorProfile, Layout, TransformOptions};

use crate::cmyk::{from_srgb, icc_profile, to_srgb};

/// Every CMYK (or RGB) combination on a coarse grid, as bytes: the ends, dark and light values,
/// and values between the profile's grid points (every 255/8 on the CMYK side).
fn grid(channels: usize) -> Vec<u8> {
    let steps = [0u8, 3, 12, 20, 40, 96, 128, 200, 230, 245, 252, 255];
    (0..steps.len().pow(channels as u32))
        .flat_map(|mut n| {
            (0..channels)
                .map(|_| {
                    let v = steps[n % steps.len()];
                    n /= steps.len();
                    v
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

fn unit(v: u8) -> f32 {
    f32::from(v) / 255.0
}

fn max_diff(a: &[u8], b: &[u8]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0)
}

#[test]
fn naive_conversion_round_trips() {
    for rgb in grid(3).chunks_exact(3) {
        let back = to_srgb(from_srgb(unit(rgb[0]), unit(rgb[1]), unit(rgb[2])));
        let back: Vec<u8> = back.iter().map(|v| (v * 255.0).round() as u8).collect();
        assert!(max_diff(rgb, &back) <= 1, "{rgb:?} came back as {back:?}");
    }
}

#[test]
fn the_profile_reads_back_as_the_naive_conversion() {
    let profile = ColorProfile::new_from_slice(&icc_profile()).expect("a profile another engine reads");
    let srgb = ColorProfile::new_srgb();
    // CMYK → sRGB through the profile lands where the naive inverse does.
    let to_rgb = profile.create_transform_8bit(Layout::Rgba, &srgb, Layout::Rgb, TransformOptions::default()).expect("CMYK → sRGB");
    let cmyk = grid(4);
    let mut rgb = vec![0; cmyk.len() / 4 * 3];
    to_rgb.transform(&cmyk, &mut rgb).expect("transform");
    let naive: Vec<u8> =
        cmyk.chunks_exact(4).flat_map(|c| to_srgb([unit(c[0]), unit(c[1]), unit(c[2]), unit(c[3])]).map(|v| (v * 255.0).round() as u8)).collect();
    assert!(max_diff(&rgb, &naive) <= 2, "CMYK → sRGB is off by {}", max_diff(&rgb, &naive));
    // sRGB → CMYK through the profile prints the colour it came from.
    let to_cmyk = srgb.create_transform_8bit(Layout::Rgb, &profile, Layout::Rgba, TransformOptions::default()).expect("sRGB → CMYK");
    let rgb = grid(3);
    let mut cmyk = vec![0; rgb.len() / 3 * 4];
    to_cmyk.transform(&rgb, &mut cmyk).expect("transform");
    let back: Vec<u8> =
        cmyk.chunks_exact(4).flat_map(|c| to_srgb([unit(c[0]), unit(c[1]), unit(c[2]), unit(c[3])]).map(|v| (v * 255.0).round() as u8)).collect();
    assert!(max_diff(&rgb, &back) <= 2, "sRGB → CMYK → sRGB is off by {}", max_diff(&rgb, &back));
}

#[test]
fn the_profile_keeps_dark_colours() {
    // Dark greys (black ink only) and dark saturated colours, between the profile's grid points,
    // read back through the profile as the colours the naive conversion made them from.
    let profile = ColorProfile::new_from_slice(&icc_profile()).expect("a profile another engine reads");
    let to_rgb =
        profile.create_transform_8bit(Layout::Rgba, &ColorProfile::new_srgb(), Layout::Rgb, TransformOptions::default()).expect("CMYK → sRGB");
    let mut rgb = Vec::new();
    for v in [1u8, 3, 6, 9, 12, 17, 23, 29, 35, 50] {
        rgb.extend([[v, v, v], [v, 0, 0], [0, v, v / 2], [v, v / 3, 0]].concat());
    }
    let cmyk: Vec<u8> = rgb.chunks_exact(3).flat_map(|c| from_srgb(unit(c[0]), unit(c[1]), unit(c[2])).map(|v| (v * 255.0).round() as u8)).collect();
    let mut back = vec![0; rgb.len()];
    to_rgb.transform(&cmyk, &mut back).expect("transform");
    for ((want, got), ink) in rgb.chunks_exact(3).zip(back.chunks_exact(3)).zip(cmyk.chunks_exact(4)) {
        assert!(max_diff(want, got) <= 1, "{want:?} printed as {ink:?} reads back as {got:?}");
    }
}

#[test]
fn the_profile_has_every_tag_an_output_profile_needs() {
    let p = icc_profile();
    let be = |at: usize| u32::from_be_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]]) as usize;
    assert_eq!(be(0), p.len(), "the header gives the profile's size");
    assert_eq!(&p[12..16], b"prtr");
    let count = be(128);
    let tags: Vec<(&[u8], usize, usize)> = (0..count).map(|i| 132 + 12 * i).map(|t| (&p[t..t + 4], be(t + 4), be(t + 8))).collect();
    // ICC.1 (v4): the tags an output profile with a CMYK device space must carry.
    for sig in [b"desc", b"cprt", b"wtpt", b"A2B0", b"A2B1", b"A2B2", b"B2A0", b"B2A1", b"B2A2", b"gamt"] {
        assert!(tags.iter().any(|(s, _, _)| s == sig), "no {} tag", String::from_utf8_lossy(sig));
    }
    for (sig, offset, size) in &tags {
        assert!(offset % 4 == 0 && offset + size <= p.len(), "{} lies outside the profile", String::from_utf8_lossy(sig));
    }
}
