//! Telling a movie from a photo that shares its container: MP4 and MOV files and HEIF and AVIF
//! stills all start with an `ftyp` box. The browser build refuses a movie by name
//! ([`crate::video`]); the desktop build tells them apart by their tracks.

/// Brands of HEIF and AVIF still pictures.
const STILL_BRANDS: [&[u8; 4]; 12] = [b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"hevm", b"hevs", b"mif1", b"msf1", b"avif", b"avis"];

/// Whether `bytes` start like an MP4 or MOV movie rather than a HEIF or AVIF photo: a movie's
/// brand after `ftyp`, or a top-level box a movie starts with.
pub fn is_movie(bytes: &[u8]) -> bool {
    match (bytes.get(4..8), bytes.get(8..12)) {
        (Some(b"ftyp"), Some(brand)) => !STILL_BRANDS.iter().any(|b| b.as_slice() == brand),
        (Some(b"moov" | b"mdat" | b"wide"), _) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::is_movie;

    #[test]
    fn a_movie_is_told_from_a_photo_in_the_same_container() {
        assert!(is_movie(b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2"));
        assert!(is_movie(b"\0\0\0\x14ftypqt  \0\0\0\0qt  "));
        assert!(is_movie(b"\0\0\0\x08moov"));
        assert!(!is_movie(b"\0\0\0\x18ftypheic\0\0\0\0mif1heic"));
        assert!(!is_movie(b"\0\0\0\x18ftypavif\0\0\0\0mif1avif"));
        assert!(!is_movie(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"));
        assert!(!is_movie(b"short"));
    }
}
