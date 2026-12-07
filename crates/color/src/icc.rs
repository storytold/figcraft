//! A minimal ICC profile writer, built from the ICC.1 specification: v4 matrix/TRC display
//! profiles (colorants, white point, chromatic adaptation and parametric sRGB curves) that tag
//! exported images with the document's colour profile, and a CMYK output profile of the naive
//! CMYK conversion that print PDFs name as their output intent.

use crate::profile::{D65, Mat3, apply, decode, encode, inverse, mul, xy_to_xyz};

/// The ICC profile connection space illuminant (D50).
const PCS_D50: [f64; 3] = [0.9642, 1.0, 0.8249];

/// The Bradford cone response matrix (for chromatic adaptation).
const BRADFORD: Mat3 = [[0.8951, 0.2664, -0.1614], [-0.7502, 1.7135, 0.0367], [0.0389, -0.0685, 1.0296]];

/// sRGB transfer curve as ICC parametric curve type 3: g, a, b, c, d.
const SRGB_CURVE: [f64; 5] = [2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045];

/// A big-endian byte writer.
#[derive(Default)]
struct Be(Vec<u8>);

impl Be {
    fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn sig(&mut self, s: &[u8; 4]) -> &mut Self {
        self.0.extend_from_slice(s);
        self
    }
    /// An `s15Fixed16Number`.
    fn fixed(&mut self, v: f64) -> &mut Self {
        let v = if v.is_finite() { (v * 65536.0).round().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32 } else { 0 };
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn zeros(&mut self, n: usize) -> &mut Self {
        self.0.resize(self.0.len() + n, 0);
        self
    }
}

/// `multiLocalizedUnicodeType` with one en-US record.
fn mluc(text: &str) -> Vec<u8> {
    let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
    let mut b = Be::default();
    b.sig(b"mluc").zeros(4).u32(1).u32(12).sig(b"enUS").u32(utf16.len() as u32).u32(28);
    b.0.extend_from_slice(&utf16);
    b.0
}

fn xyz(v: [f64; 3]) -> Vec<u8> {
    let mut b = Be::default();
    b.sig(b"XYZ ").zeros(4).fixed(v[0]).fixed(v[1]).fixed(v[2]);
    b.0
}

/// The Bradford matrix adapting XYZ under `src` white to XYZ under `dst` white.
pub(crate) fn bradford(src: [f64; 3], dst: [f64; 3]) -> Mat3 {
    let (s, d) = (apply(&BRADFORD, src), apply(&BRADFORD, dst));
    let ratio = |i: usize| if s[i].abs() < 1e-12 { 1.0 } else { d[i] / s[i] };
    let scale = [[ratio(0), 0.0, 0.0], [0.0, ratio(1), 0.0], [0.0, 0.0, ratio(2)]];
    let inv = inverse(&BRADFORD).unwrap_or(scale);
    mul(&inv, &mul(&scale, &BRADFORD))
}

/// A matrix/TRC RGB display profile: `to_xyz` maps linear RGB to XYZ under `white`; every channel
/// uses the sRGB curve.
pub(crate) fn matrix_trc_profile(description: &str, to_xyz: &Mat3, white: (f64, f64)) -> Vec<u8> {
    let chad = bradford(xy_to_xyz(white), PCS_D50);
    let colorants = mul(&chad, to_xyz);
    let column = |j: usize| [colorants[0][j], colorants[1][j], colorants[2][j]];
    let mut sf32 = Be::default();
    sf32.sig(b"sf32").zeros(4);
    for row in chad {
        for v in row {
            sf32.fixed(v);
        }
    }
    let mut para = Be::default();
    para.sig(b"para").zeros(4).u16(3).u16(0);
    for v in SRGB_CURVE {
        para.fixed(v);
    }
    let tags = [
        (b"desc", mluc(description)),
        (b"cprt", mluc("No copyright, use freely")),
        (b"wtpt", xyz(PCS_D50)),
        (b"chad", sf32.0),
        (b"rXYZ", xyz(column(0))),
        (b"gXYZ", xyz(column(1))),
        (b"bXYZ", xyz(column(2))),
        (b"rTRC", para.0.clone()),
        (b"gTRC", para.0.clone()),
        (b"bTRC", para.0),
    ];
    assemble(0x0430_0000, b"mntr", b"RGB ", b"XYZ ", &tags)
}

/// A profile from its header fields (version, class, colour space, connection space) and tags.
fn assemble(version: u32, class: &[u8; 4], space: &[u8; 4], pcs: &[u8; 4], tags: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    // Tag data follows the header and the tag table, each element 4-byte aligned.
    let mut offset = 128 + 4 + 12 * tags.len();
    let mut table = Be::default();
    table.u32(tags.len() as u32);
    let mut data = Vec::new();
    let mut written: Vec<(&[u8], usize)> = Vec::new();
    for (sig, bytes) in tags {
        // Tags with the same data share one copy of it, as ICC.1 allows.
        if let Some((_, at)) = written.iter().find(|(b, _)| *b == bytes.as_slice()) {
            table.sig(sig).u32(*at as u32).u32(bytes.len() as u32);
            continue;
        }
        written.push((bytes, offset));
        table.sig(sig).u32(offset as u32).u32(bytes.len() as u32);
        let padded = bytes.len().div_ceil(4) * 4;
        data.extend_from_slice(bytes);
        data.resize(data.len() + padded - bytes.len(), 0);
        offset += padded;
    }
    let mut h = Be::default();
    h.u32(offset as u32) // profile size
        .zeros(4) // preferred CMM
        .u32(version)
        .sig(class)
        .sig(space)
        .sig(pcs)
        .u16(2026)
        .u16(1)
        .u16(1)
        .zeros(6) // creation date and time
        .sig(b"acsp")
        .zeros(4 + 4 + 4 + 4 + 8) // platform, flags, manufacturer, model, attributes
        .u32(0) // perceptual rendering intent
        .fixed(PCS_D50[0])
        .fixed(PCS_D50[1])
        .fixed(PCS_D50[2])
        .zeros(4 + 16 + 28); // creator, profile id (not computed), reserved
    let mut out = h.0;
    out.extend_from_slice(&table.0);
    out.extend_from_slice(&data);
    out
}

/// Grid points per input channel of the CMYK → sRGB table (4 inputs).
const A2B_GRID: usize = 9;
/// Grid points per input channel of the XYZ → CMYK and gamut tables (3 inputs).
const B2A_GRID: usize = 17;
/// Entries of the linear → sRGB curves in front of the XYZ → CMYK table, and of the sRGB → linear
/// curves after the CMYK → sRGB table.
const CURVE_ENTRIES: usize = 1024;
/// XYZ as table values: `0..=1` covers XYZ `0..=65535 / 32768` (`0x8000` is 1.0).
const XYZ_RANGE: f64 = 65535.0 / 32768.0;

/// An ICC v4 output profile describing FigCraft's naive CMYK ([`crate::cmyk`]): CMYK maps back
/// to sRGB as `R = (1 − C)(1 − K)` (likewise G and B: the grid of a `lutAtoBType`, decoded by
/// its curves) and on to XYZ (its matrix); XYZ maps to linear sRGB (the
/// matrix of a `lutBtoAType`, so the grid after it lines up with the sRGB gamut), is encoded by
/// its curves and goes to CMYK with the formula the PDF writer uses. It describes that
/// arithmetic, not any press or paper, so it suits an output intent that tells a printer how the
/// CMYK was made.
pub(crate) fn naive_cmyk_profile(description: &str) -> Vec<u8> {
    let to_xyz = mul(&bradford(xy_to_xyz(D65), PCS_D50), &crate::ColorProfile::Srgb.to_xyz());
    let from_xyz = inverse(&to_xyz).unwrap_or(to_xyz);
    // The grid holds encoded sRGB, which multilinear interpolation reproduces exactly; its curves
    // decode it to linear light and the matrix takes that on to table values. A grid of XYZ would
    // brighten dark colours between grid points, the sRGB curve being steep there.
    let decode_curve: Vec<u16> = (0..CURVE_ENTRIES).map(|i| unit16(decode((i as f64 / (CURVE_ENTRIES - 1) as f64) as f32))).collect();
    let to_table = to_xyz.map(|row| row.map(|v| v / XYZ_RANGE));
    let a2b = lut_ab(b"mAB ", 4, 3, &to_table, &decode_curve, A2B_GRID, |v| {
        crate::cmyk::to_srgb([v[0], v[1], v[2], v[3]].map(|c| c as f32)).map(|c| unit16(f64::from(c))).to_vec()
    });
    // Table values → linear sRGB (clipped by the table), then the sRGB curve and a square root, so
    // the grid is dense near black: there K jumps to 1 and the inks between grid points would be
    // off by a quarter of the first cell.
    let to_linear = from_xyz.map(|row| row.map(|v| v * XYZ_RANGE));
    let srgb_curve: Vec<u16> = (0..CURVE_ENTRIES).map(|i| unit16(f64::from(encode(i as f64 / (CURVE_ENTRIES - 1) as f64)).sqrt())).collect();
    let b2a = lut_ab(b"mBA ", 3, 4, &to_linear, &srgb_curve, B2A_GRID, |v| {
        let [r, g, b] = [v[0], v[1], v[2]].map(|c| (c * c) as f32);
        crate::cmyk::from_srgb(r, g, b).map(|c| unit16(f64::from(c))).to_vec()
    });
    let gamt = lut16(3, B2A_GRID, 1, |v| {
        let out = apply(&from_xyz, [v[0], v[1], v[2]].map(|x| x * XYZ_RANGE)).iter().any(|l| crate::profile::outside(*l));
        vec![if out { u16::MAX } else { 0 }]
    });
    // An output profile carries a table per rendering intent (perceptual, relative colorimetric,
    // saturation). The conversion is the same arithmetic whatever the intent, so all three
    // directions share one table each.
    let tags = [
        (b"desc", mluc(description)),
        (b"cprt", mluc("No copyright, use freely")),
        (b"wtpt", xyz(PCS_D50)),
        (b"A2B0", a2b.clone()),
        (b"A2B1", a2b.clone()),
        (b"A2B2", a2b),
        (b"B2A0", b2a.clone()),
        (b"B2A1", b2a.clone()),
        (b"B2A2", b2a),
        (b"gamt", gamt),
    ];
    assemble(0x0430_0000, b"prtr", b"CMYK", b"XYZ ", &tags)
}

/// A `0..=1` value as a 16-bit table entry.
fn unit16(v: f64) -> u16 {
    if v.is_finite() { (v.clamp(0.0, 1.0) * 65535.0).round() as u16 } else { 0 }
}

/// The CLUT entries `f` gives for each point of a `grid`-point grid over `inputs` channels
/// (inputs in `0..=1`, the first varying slowest), `outputs` 16-bit values each.
fn clut(b: &mut Be, inputs: usize, grid: usize, outputs: usize, f: impl Fn(&[f64]) -> Vec<u16>) {
    let mut point = vec![0.0; inputs];
    for n in 0..grid.pow(inputs as u32) {
        let mut rest = n;
        for slot in point.iter_mut().rev() {
            *slot = (rest % grid) as f64 / (grid - 1) as f64;
            rest /= grid;
        }
        let mut out = f(&point);
        out.resize(outputs, 0);
        for v in out {
            b.u16(v);
        }
    }
}

/// A `lut16Type` table: identity matrix and curves around a CLUT (see [`clut`]).
fn lut16(inputs: usize, grid: usize, outputs: usize, f: impl Fn(&[f64]) -> Vec<u16>) -> Vec<u8> {
    let mut b = Be::default();
    b.sig(b"mft2").zeros(4);
    b.0.extend_from_slice(&[inputs as u8, outputs as u8, grid as u8, 0]);
    for i in 0..9 {
        b.fixed(if i % 4 == 0 { 1.0 } else { 0.0 });
    }
    b.u16(2).u16(2);
    for _ in 0..inputs {
        b.u16(0).u16(u16::MAX);
    }
    clut(&mut b, inputs, grid, outputs, f);
    for _ in 0..outputs {
        b.u16(0).u16(u16::MAX);
    }
    b.0
}

/// `curveType`: identity without entries.
fn curve(entries: &[u16]) -> Vec<u8> {
    let mut b = Be::default();
    b.sig(b"curv").zeros(4).u32(entries.len() as u32);
    for v in entries {
        b.u16(*v);
    }
    b.0.resize(b.0.len().div_ceil(4) * 4, 0);
    b.0
}

/// A `lutAtoBType` (`sig` `mAB `, device → PCS) or `lutBtoAType` (`mBA `, PCS → device) table:
/// identity B curves on the three PCS channels, `matrix` (no offset), `m_curve` on every channel,
/// a CLUT over the table's `inputs` (see [`clut`]) and identity A curves on the device channels.
fn lut_ab(sig: &[u8; 4], inputs: usize, outputs: usize, matrix: &Mat3, m_curve: &[u16], grid: usize, f: impl Fn(&[f64]) -> Vec<u16>) -> Vec<u8> {
    let device = if sig == b"mAB " { inputs } else { outputs };
    let identity = curve(&[]);
    let b_curves = identity.repeat(3);
    let mut m = Be::default();
    for v in matrix.as_flattened() {
        m.fixed(*v);
    }
    m.zeros(12);
    let m_curves = curve(m_curve).repeat(3);
    let mut table = Be::default();
    table.0.extend((0..16).map(|i| if i < inputs { grid as u8 } else { 0 }));
    table.0.extend_from_slice(&[2, 0, 0, 0]);
    clut(&mut table, inputs, grid, outputs, f);
    table.0.resize(table.0.len().div_ceil(4) * 4, 0);
    let a_curves = identity.repeat(device);
    // Offsets from the tag's start: the 32-byte header, then each part in evaluation order.
    let mut offset = 32;
    let mut at = |part: &[u8]| {
        let o = offset;
        offset += part.len();
        o as u32
    };
    let offsets = [at(&b_curves), at(&m.0), at(&m_curves), at(&table.0), at(&a_curves)];
    let mut b = Be::default();
    b.sig(sig).zeros(4);
    b.0.extend_from_slice(&[inputs as u8, outputs as u8, 0, 0]);
    for o in offsets {
        b.u32(o);
    }
    for part in [&b_curves, &m.0, &m_curves, &table.0, &a_curves] {
        b.0.extend_from_slice(part);
    }
    b.0
}
