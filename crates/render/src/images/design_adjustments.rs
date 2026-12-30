//! CPU implementation of the independently published, calibrated OpenPencil image model.
//! Reference: <https://github.com/open-pencil/open-pencil/pull/2241> at b146681d4d183c046c8d9d5bca971f6d5379e8d4.
//! The author describes small 8-bit deviations near black. This implementation evaluates
//! the model in sRGB coordinates, using unassociated colour and preserving pixel coverage.
//! See NOTICE for attribution and the permission notice.
use std::sync::OnceLock;

#[derive(Clone, Copy)]
pub(super) struct DesignAdjustments {
    exposure: f64,
    contrast_weight: f64,
    saturation: f64,
    warm: f64,
    magenta: f64,
    highlights: f64,
    shadows: f64,
}

type Rgb = [f64; 3];

fn luma([r, g, b]: Rgb) -> f64 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

// A lookup includes alpha because a partially covered channel can lie between two opaque byte levels.
fn gamma_decode(pixel: [u8; 4]) -> Rgb {
    static LINEAR: OnceLock<Vec<f64>> = OnceLock::new();
    let table = LINEAR.get_or_init(|| {
        (0..65536)
            .map(|i| {
                let alpha = (i / 256).max(1);
                (f64::from(i % 256) / f64::from(alpha)).min(1.0).powf(2.2)
            })
            .collect()
    });
    let row = usize::from(pixel[3]) * 256;
    [pixel[0], pixel[1], pixel[2]].map(|c| table[row + usize::from(c)])
}

impl DesignAdjustments {
    /// Input order follows the seven controls. Contrast is its archive weight (0.3 of panel
    /// contrast), and positive tint means magenta.
    pub(super) fn new(values: [f64; 7]) -> Self {
        let [exposure, contrast_weight, saturation, warm, magenta, highlights, shadows] = values;
        Self { exposure, contrast_weight, saturation, warm, magenta, highlights, shadows }
    }

    /// Full straight colour is adjusted before quantization to the premultiplied backing store.
    pub(super) fn straight_pixel(&self, [r, g, b, alpha]: [u8; 4]) -> [u8; 3] {
        if alpha == 0 {
            return [0; 3];
        }
        let opaque = self.pixel([r, g, b, 255]).unwrap_or([0; 3]);
        opaque.map(|v| ((u32::from(v) * u32::from(alpha) + 127) / 255) as u8)
    }

    pub(super) fn pixel(&self, pixel: [u8; 4]) -> Option<[u8; 3]> {
        let alpha = pixel[3];
        if alpha == 0 {
            return None;
        }
        let original = gamma_decode(pixel);
        let mut rgb = original;
        if self.contrast_weight != 0.0 || self.magenta != 0.0 || self.warm != 0.0 {
            rgb = self.balance(rgb);
        }
        let strength = self.exposure + self.selective_exposure(luma(original));
        if strength != 0.0 {
            rgb = compress(rgb, strength);
        }
        if self.saturation != 0.0 {
            let gray = luma(rgb);
            let chroma_scale = if self.saturation > 0.0 {
                let lo = rgb.into_iter().fold(1.0_f64, f64::min);
                let hi = rgb.into_iter().fold(0.0_f64, f64::max);
                // A grey pixel is invariant. A non-grey pixel has a channel on each side of luma.
                if lo < gray && hi > gray {
                    let edge = (gray / (gray - lo)).min((1.0 - gray) / (hi - gray));
                    (1.0 + self.saturation * (edge - 1.0)).min(2.0)
                } else {
                    1.0
                }
            } else {
                1.0 + self.saturation
            };
            rgb = rgb.map(|v| gray + chroma_scale * (v - gray));
        }
        Some(rgb.map(|v| (f64::from(alpha) * v.clamp(0.0, 1.0).powf(1.0 / 2.2)).round() as u8))
    }

    fn balance(&self, [r, g, b]: Rgb) -> Rgb {
        // Cube-root XYZ normalized to D65. A change in L* shifts all three roots equally,
        // while an a* shift changes just X's root, and a b* shift changes just Z's root.
        let x = ((0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / 0.95047).cbrt();
        let y = (0.2126729 * r + 0.7151522 * g + 0.0721750 * b).cbrt();
        let z = ((0.0193339 * r + 0.1191920 * g + 0.9503041 * b) / 1.08883).cbrt();
        let light = 116.0 * y - 16.0;
        let target = if self.contrast_weight > 0.0 {
            let t = ((light - 20.0) / 60.0).clamp(0.0, 1.0);
            let s = t * t * t * (10.0 + t * (-15.0 + 6.0 * t));
            100.0 * s - light
        } else {
            0.8 * (light - 50.0)
        };
        let offset = target * self.contrast_weight / 116.0;
        let x = 0.95047 * (x + offset + 0.06 * self.magenta).powi(3);
        let y = (y + offset).powi(3);
        let z = 1.08883 * (z + offset - 0.15 * self.warm).powi(3);
        [3.2404542 * x - 1.5371385 * y - 0.4985314 * z, -0.9692660 * x + 1.8760108 * y + 0.0415560 * z, 0.0556434 * x - 0.2040259 * y + 1.0572252 * z]
            .map(|v| v.clamp(0., 1.))
    }

    fn selective_exposure(&self, gray: f64) -> f64 {
        // Half-encoded grey in gamma 2.2 is the tonal pivot.
        const MID: f64 = 0.217637640824031;
        if gray > MID && self.highlights != 0.0 {
            let t = (gray - MID) / (1.0 - MID);
            let coefficients = [-0.35904, 1.04097, -0.98021, 0.02724, 0.58594];
            self.highlights * t * coefficients.into_iter().fold(0.0, |sum, v| sum * t + v)
        } else if gray < MID && self.shadows != 0.0 {
            let t = 1.0 - gray / MID;
            self.shadows * (0.14945 * t) * (1.09266 - 0.09266 * t.powf(1.79578))
        } else {
            0.0
        }
    }
}

// Evaluate the rational tone curve at the grey and the contracted channel. Their difference
// has a closed form, which avoids a second division followed by cancellation near grey.
fn compress(rgb: Rgb, stops: f64) -> Rgb {
    let gray = luma(rgb);
    let dark = (-stops).max(0.0);
    let gain = 100.0_f64.powf(stops);
    let white = 1.0 - dark / 16.0;
    let denominator = |v: f64| 1.0 + (gain - 1.0) * white * v;
    let gray_gain = gain * white / denominator(gray);
    let chroma = 1.0 - 3.75 * dark * gray * gray / (1.0 + 5.0 * dark);
    rgb.map(|v| {
        let diff = v - gray;
        (gray_gain * (gray + chroma * diff / denominator(gray + diff * 0.25))).clamp(0.0, 1.0)
    })
}

#[cfg(test)]
mod tests {
    use super::DesignAdjustments;

    #[test]
    fn authored_sample_colours_match_analytic_model_in_premultiplied_space() {
        // Synthetic colours. The expected bytes were calculated separately with NumPy's
        // matrix solve, explicit CIELab and direct evaluation of the two tone curves.
        for (src, settings, expected) in [
            ([34, 118, 81, 177], [0.43, -0.16, -0.61, 0.25, -0.33, 0.72, -0.57], [148, 161, 153]),
            ([170, 6, 133, 203], [-0.67, 0.21, 0.5, -0.9, 0.46, -0.7, 0.51], [51, 0, 51]),
            ([38, 116, 192, 255], [0., 0., -1., 0., 0., 0., 0.], [113, 113, 113]),
            ([82, 62, 22, 129], [0., -0.3, 0., 0., 0., 0., 0.], [81, 61, 21]),
            ([152, 169, 192, 240], [0., 0., 0., 0., 0., 1., 0.], [183, 196, 214]),
            ([12, 22, 4, 88], [0., 0., 0., 0., 0., 0., -1.], [9, 17, 2]),
        ] {
            assert_eq!(DesignAdjustments::new(settings).pixel(src), Some(expected), "{src:?} {settings:?}");
        }
        assert_eq!(DesignAdjustments::new([1.0; 7]).pixel([0; 4]), None);
    }

    #[test]
    fn neutral_is_identity_for_every_straight_and_partially_covered_gray() {
        let neutral = DesignAdjustments::new([0.; 7]);
        for coverage in 1..=255 {
            for gray in 0..=coverage {
                assert_eq!(neutral.pixel([gray, gray, gray, coverage]), Some([gray; 3]));
            }
        }
    }
}
