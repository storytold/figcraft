//! Guard malformed progressive RGB sampling (#1490) while allowing a valid progressive
//! CMYK image whose black component has finer sampling than its colour components (#1492).

use crate::images;

// The fixtures live with the header check in `figcraft-format` (`jpeg.rs`), which tests it there.
include!("../../format/src/jpeg_fixtures.rs");

#[test]
fn the_jpeg_as_written_decodes() {
    let p = images::decode(TINY_PROGRESSIVE).expect("decoded");
    assert_eq!((p.width(), p.height()), (8, 8));
}

/// These malformed RGB headers used to panic in the decoder.
#[test]
fn a_progressive_jpeg_sampling_a_component_finer_than_its_first_is_refused_from_its_header() {
    for hv in [0x22, 0x21, 0x12] {
        assert!(images::decode(&with_second_sampled(hv)).is_none(), "second component {hv:#x}");
    }
    let mut third = TINY_PROGRESSIVE.to_vec();
    third[SECOND_SAMPLING + 3] = 0x22;
    assert!(images::decode(&third).is_none());
}

#[test]
fn baseline_frames_and_other_files_are_left_to_the_decoder() {
    // A well-formed baseline frame with its black sampled finer than its cyan: the decoder takes it.
    let p = images::decode(TINY_BASELINE_CMYK).expect("decoded");
    assert_eq!((p.width(), p.height()), (8, 8));
    assert!(images::decode(&TINY_PROGRESSIVE[..19]).is_none());
}

#[test]
fn progressive_cmyk_with_finer_black_renders_and_has_a_thumbnail() {
    use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

    for (w, h) in [(8_u16, 8_u16), (300, 200)] {
        let cyan = [255, 0, 0, 0].repeat(usize::from(w) * usize::from(h));
        let mut bytes = Vec::new();
        let mut encoder = Encoder::new(&mut bytes, 90);
        encoder.set_sampling_factor(SamplingFactor::F_2_2);
        encoder.set_progressive(true);
        encoder.encode(&cyan, w, h, ColorType::Cmyk).unwrap();
        assert!(figcraft_format::jpeg::finer_than_first(&bytes));
        let image = images::decode(&bytes).expect("progressive CMYK on the canvas");
        assert_eq!((image.width(), image.height()), (u32::from(w), u32::from(h)));
        let thumb = figcraft_format::thumbnail::decode_thumbnail(&bytes, 64).expect("progressive CMYK thumbnail");
        for pixels in [image.data(), thumb.rgba.as_slice()] {
            assert!(pixels.chunks_exact(4).all(|p| p[0] < p[1] && p[0] < p[2] && p[3] == 255), "expected opaque cyan");
        }
    }
}
