//! Data the build packs with Brotli to keep the browser version's page small (#2720): the string
//! catalogs (`i18n`) and the default fonts (`theme`). Whatever is packed is unpacked the first
//! time it is used.

use brotli_decompressor::{BrotliDecompressStream, BrotliResult, BrotliState, StandardAlloc};

/// Unpack one whole Brotli stream into exactly `len` bytes. A stream that is damaged or cut off,
/// that unpacks to more or fewer bytes than `len`, or that has bytes after its end gives `None`.
pub(crate) fn unpack(packed: &[u8], len: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    out.try_reserve_exact(len).ok()?;
    out.resize(len, 0);
    let mut state = BrotliState::new(StandardAlloc::default(), StandardAlloc::default(), StandardAlloc::default());
    let (mut available_in, mut read, mut available_out, mut written, mut total) = (packed.len(), 0, len, 0, 0);
    let result = BrotliDecompressStream(&mut available_in, &mut read, packed, &mut available_out, &mut written, &mut out, &mut total, &mut state);
    (matches!(result, BrotliResult::ResultSuccess) && written == len && read == packed.len()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "hello hello hello" as one Brotli stream, made with the reference encoder.
    fn packed() -> Vec<u8> {
        let mut out = Vec::new();
        let params = brotli::enc::BrotliEncoderParams { quality: 11, ..Default::default() };
        brotli::BrotliCompress(&mut b"hello hello hello".as_slice(), &mut out, &params).unwrap();
        out
    }

    /// Only the whole stream with its exact length unpacks: no cut-off, no extra bytes, no wrong size.
    #[test]
    fn damaged_streams_are_refused() {
        let packed = packed();
        assert_eq!(unpack(&packed, 17).as_deref(), Some(&b"hello hello hello"[..]));
        for end in 0..packed.len() {
            assert!(unpack(&packed[..end], 17).is_none(), "cut off at byte {end}");
        }
        let mut trailing = packed.clone();
        trailing.push(0);
        assert!(unpack(&trailing, 17).is_none(), "bytes after the end");
        assert!(unpack(&packed, 16).is_none(), "declared size too small");
        assert!(unpack(&packed, 18).is_none(), "declared size too large");
        assert!(unpack(b"not a brotli stream", 4).is_none());
    }
}
