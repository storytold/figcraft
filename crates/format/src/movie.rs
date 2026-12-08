//! Telling a movie from a photo that shares its container: MP4 and MOV files and HEIF and AVIF
//! stills all start with an `ftyp` box. Both builds peek at the first bytes here; the desktop
//! build then tells them apart by their tracks ([`crate::video::Clip::open`]). The browser build
//! has no decoder and refuses a movie by this name ([`crate::video`]).

/// Whether `bytes` start like an MP4 or MOV file. HEIF and AVIF photos start with `ftyp` too:
/// those naming a photo brand first are told apart here, from the first 12 bytes, and any other
/// still by [`crate::video::Clip::open`] (a still has no H.264 track).
pub fn looks_like_movie(bytes: &[u8]) -> bool {
    match bytes.get(4..8) {
        Some(b"ftyp") => !matches!(bytes.get(8..12), Some(b"heic" | b"heix" | b"heim" | b"heis" | b"mif1" | b"avif" | b"avci")),
        Some(b"moov" | b"mdat" | b"free" | b"wide") => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::looks_like_movie;

    #[test]
    fn a_movie_is_told_from_a_photo_in_the_same_container() {
        assert!(looks_like_movie(b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2"));
        assert!(looks_like_movie(b"\0\0\0\x14ftypqt  \0\0\0\0qt  "));
        assert!(looks_like_movie(b"\0\0\0\x08moov"));
        assert!(looks_like_movie(b"\0\0\0\x08mdat"));
        assert!(looks_like_movie(b"\0\0\0\x08free"));
        assert!(looks_like_movie(b"\0\0\0\x08wide"));
        assert!(!looks_like_movie(b"\0\0\0\x18ftypheic\0\0\0\0mif1heic"));
        assert!(!looks_like_movie(b"\0\0\0\x18ftypheix\0\0\0\0mif1heix"));
        assert!(!looks_like_movie(b"\0\0\0\x18ftypmif1\0\0\0\0mif1heic"));
        assert!(!looks_like_movie(b"\0\0\0\x18ftypavif\0\0\0\0mif1avif"));
        assert!(!looks_like_movie(b"\0\0\0\x18ftypavci\0\0\0\0avci"));
        assert!(!looks_like_movie(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"));
        assert!(!looks_like_movie(b"short"));
    }
}
