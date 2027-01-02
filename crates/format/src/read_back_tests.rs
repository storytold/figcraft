//! What is written is checked against the limits that reading it applies.

use std::sync::Arc;

use figcraft_doc::color::{ImageScaleMode, Paint};
use figcraft_doc::{Document, LibraryManifest, NodeKind, PublishedLibrary};

use super::*;
use crate::{Branch, BranchState, LeftOut, Version, add_image, load_limited, save_bytes_with_history};

/// A document with an image of its own.
fn document(shade: u8) -> Document {
    let mut doc = Document::new("Poster");
    let page = doc.first_page().unwrap();
    let layer = doc.create(page, NodeKind::Rectangle, "Photo", 0.0, 0.0, 10.0, 10.0).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(2, 2, image::Rgba([shade, 0, 0, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let (hash, _, _) = add_image(&mut doc, png.into_inner()).unwrap();
    doc.get_mut(layer).unwrap().fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
    doc
}

/// A file with one of everything reading may leave out, and a thumbnail.
fn file() -> Vec<u8> {
    let version = |id: &str, shade| Version::new(id, "Before", "", 1, Arc::new(document(shade)));
    let branch = Branch {
        id: "b1".into(),
        name: "Try".into(),
        time: 1,
        client: 1,
        state: BranchState::Active,
        base: Arc::new(document(1)),
        head: Arc::new(document(2)),
        versions: vec![version("v1", 3)],
    };
    let mut doc = document(4);
    let manifest = LibraryManifest { id: "kit".into(), ..Default::default() };
    doc.published = Some(Arc::new(PublishedLibrary { manifest, doc: Arc::new(document(5)) }));
    save_bytes_with_history(&doc, Some(&[0; 5000]), &[version("v1", 6), version("v2", 7)], &[branch]).unwrap()
}

/// The least limit with which `reads` everything.
fn least(reads: impl Fn(u64) -> bool) -> u64 {
    let (mut short, mut enough) = (0, 1 << 20);
    assert!(reads(enough) && !reads(short));
    while enough - short > 1 {
        let middle = (short + enough) / 2;
        *(if reads(middle) { &mut enough } else { &mut short }) = middle;
    }
    enough
}

#[test]
fn a_file_is_within_the_limits_exactly_when_reading_leaves_nothing_out() {
    let file = file();
    assert!(reads_in_full(&file));
    type Within = fn(u64) -> Limits;
    let cases: [Within; 3] = [
        |total| Limits { total, ..LIMITS },
        |bytes| Limits { images: ImageBudget { bytes, ..IMAGE_BUDGET }, ..LIMITS },
        |count| Limits { images: ImageBudget { images: count as usize, ..IMAGE_BUDGET }, ..LIMITS },
    ];
    for (i, limits) in cases.into_iter().enumerate() {
        let read = least(|n| load_limited(&file, limits(n).images, limits(n).total).is_ok_and(|l| l.left_out == LeftOut::default()));
        assert_eq!(least(|n| is_within(&file, limits(n))), read, "case {i}");
    }
}

#[test]
fn branches_count_unpacked_and_every_index_has_a_limit() {
    let file = file();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&file)).unwrap();
    let mut size = |name: &str| archive.by_name(name).unwrap().size();
    let documents = size("branches/b1/base.json") + size("branches/b1/head.json");
    assert!(least(|history| is_within(&file, Limits { history, ..LIMITS })) > documents);
    let longest = ["versions/index.json", "branches/index.json", "branches/b1/versions/index.json"].map(size).into_iter().max().unwrap();
    assert_eq!(least(|index| is_within(&file, Limits { index, ..LIMITS })), longest);
}

#[test]
fn a_document_reading_would_refuse_for_its_size_is_not_written() {
    let doc = document(1);
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let refused = crate::version_store::write_serialized_json_entry(&mut z, "document.json", &doc, &doc, 100);
    assert!(refused.as_ref().is_err_and(is_too_large));
    assert_eq!(refused, Err(FormatError::Io(TOO_LARGE.into())));

    // One that packs better than reading believes, as its directory would say.
    let mut bytes = crate::save_bytes(&doc, None).unwrap();
    let check = |bytes: &[u8]| check_document(std::io::Cursor::new(bytes), bytes.len() as u64, document_limit);
    assert_eq!(check(&bytes), Ok(()));
    let entry = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    assert_eq!(&bytes[entry + 46..][..13], b"document.json");
    bytes[entry + 24..][..4].copy_from_slice(&0x7fff_ffff_u32.to_le_bytes());
    assert_eq!(check(&bytes), Err(FormatError::Io(TOO_LARGE.into())));
    assert!(crate::load_bytes(&bytes).is_err());
}

/// Readers that take no document: writing one stops at their limit, or passes it and the finished
/// archive is refused.
const REFUSING: [DocumentLimit; 2] = [|_, _| 100, |packed, _| if packed == u64::MAX { u64::MAX } else { 100 }];

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_save_that_could_not_be_opened_again_fails_and_leaves_the_file_it_would_replace() {
    use crate::streaming_save::{Contents, save_file_within};
    let dir = std::env::temp_dir().join(format!("figcraft-too-large-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Poster.figcraft");
    let save = |shade, limit| {
        let doc = document(shade);
        save_file_within(Contents { doc: &doc, thumbnail_png: None, versions: &[], branches: &[] }, &path, &[], || Ok(()), limit)
    };
    save(1, document_limit).unwrap();
    let before = std::fs::read(&path).unwrap();
    for (i, limit) in REFUSING.into_iter().enumerate() {
        assert!(save(2, limit).as_ref().is_err_and(is_too_large), "case {i}");
        assert_eq!(std::fs::read(&path).unwrap(), before, "case {i}: the file is as it was");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "case {i}: nothing is left beside it");

        // Saves to memory, and recovery copies, are held to the same.
        let doc = document(2);
        assert!(crate::save_bytes_within(&doc, None, &[], &[], limit).as_ref().is_err_and(is_too_large), "case {i}");
        assert!(crate::save_bytes_images_beside_within(&doc, &[], &[], limit).err().as_ref().is_some_and(is_too_large), "case {i}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
