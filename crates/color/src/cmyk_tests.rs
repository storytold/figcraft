use moxcms::{ColorProfile, Layout, TransformOptions};

use crate::cmyk::{from_srgb, icc_profile, to_srgb};

/// Every CMYK (or RGB) combination on a coarse grid, as bytes.
fn grid(channels: usize) -> Vec<u8> {
    let steps = [0u8, 40, 96, 128, 200, 255];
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
    assert!(max_diff(&rgb, &naive) <= 3, "CMYK → sRGB is off by {}", max_diff(&rgb, &naive));
    // sRGB → CMYK through the profile prints the colour it came from.
    let to_cmyk = srgb.create_transform_8bit(Layout::Rgb, &profile, Layout::Rgba, TransformOptions::default()).expect("sRGB → CMYK");
    let rgb = grid(3);
    let mut cmyk = vec![0; rgb.len() / 3 * 4];
    to_cmyk.transform(&rgb, &mut cmyk).expect("transform");
    let back: Vec<u8> =
        cmyk.chunks_exact(4).flat_map(|c| to_srgb([unit(c[0]), unit(c[1]), unit(c[2]), unit(c[3])]).map(|v| (v * 255.0).round() as u8)).collect();
    assert!(max_diff(&rgb, &back) <= 3, "sRGB → CMYK → sRGB is off by {}", max_diff(&rgb, &back));
}
