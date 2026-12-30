//! FigCraft's naive CMYK: a deterministic, profile-free conversion between sRGB and CMYK, and the
//! ICC output profile that describes it (for a print PDF's output intent).

/// sRGB → CMYK (all `0..=1`): `K = 1 − max(R, G, B)`, `C = (1 − R − K) / (1 − K)` (likewise M
/// and Y). Out-of-range channels count as their nearest valid value, NaN as 0.
pub fn from_srgb(r: f32, g: f32, b: f32) -> [f32; 4] {
    let (r, g, b) = (unit(r), unit(g), unit(b));
    let k = 1.0 - r.max(g).max(b);
    if k >= 1.0 - 1e-6 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let ink = |v: f32| ((1.0 - v - k) / (1.0 - k)).clamp(0.0, 1.0);
    [ink(r), ink(g), ink(b), k]
}

/// CMYK → sRGB, the inverse of [`from_srgb`]: `R = (1 − C)(1 − K)` (likewise G and B).
pub fn to_srgb(cmyk: [f32; 4]) -> [f32; 3] {
    let [c, m, y, k] = cmyk.map(unit);
    [c, m, y].map(|v| (1.0 - v) * (1.0 - k))
}

fn unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}

/// The description an output intent names the profile by.
pub const PROFILE_NAME: &str = "FigCraft naive CMYK (uncalibrated)";

/// An ICC v4 CMYK output profile of [`from_srgb`] / [`to_srgb`] (generated, not copied from
/// anywhere). It records how the CMYK values were made, not how any press prints them.
pub fn icc_profile() -> Vec<u8> {
    crate::icc::naive_cmyk_profile(PROFILE_NAME)
}
