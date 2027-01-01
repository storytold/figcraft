//! Archives whose images are kept beside them (#3180): written without them, joined back into the
//! archive a plain save writes.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::Arc;

use figcraft_doc::{Document, ImageData};

use super::*;

fn png(red: u8) -> Vec<u8> {
    let image = image::RgbaImage::from_fn(64, 64, |x, y| image::Rgba([red, x as u8 * 4, y as u8 * 4, 255]));
    let mut bytes = Vec::new();
    image.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
    bytes
}

/// A document with an image of its own and a version holding another.
fn with_history() -> (Document, Vec<Version>, String, String) {
    let mut doc = Document::new("Images");
    let own = add_image(&mut doc, png(10)).unwrap().0;
    let mut older = Document::new("Older");
    let old = add_image(&mut older, png(20)).unwrap().0;
    (doc, vec![Version::new("v1", "Before", "", 1, Arc::new(older))], own, old)
}

/// The joined archive and the images left out of it (`None`: the copy lists none).
fn join(copy: &[u8], images: &BTreeMap<String, Vec<u8>>) -> Option<(Vec<u8>, Vec<String>)> {
    let mut out = Cursor::new(Vec::new());
    let left_out = join_images_beside(Cursor::new(copy), |hash| images.get(hash).cloned(), &mut out).unwrap()?;
    Some((out.into_inner(), left_out))
}

fn bytes_of(images: &BTreeMap<String, ImageData>) -> BTreeMap<String, Vec<u8>> {
    images.iter().map(|(h, i)| (h.clone(), i.bytes().unwrap().to_vec())).collect()
}

#[test]
fn the_archive_leaves_its_images_out_and_joining_puts_them_back() {
    let (doc, versions, own, old) = with_history();
    let split = save_bytes_images_beside(&doc, &versions, &[]).unwrap();
    let whole = save_bytes_with_history(&doc, None, &versions, &[]).unwrap();
    assert!(split.images.contains_key(&own) && split.images.contains_key(&old));
    let image_bytes: usize = split.images.values().map(|i| i.bytes().unwrap().len()).sum();
    assert!(split.archive.len() + image_bytes / 2 < whole.len(), "the images aren't in the archive");

    let (joined, left_out) = join(&split.archive, &bytes_of(&split.images)).expect("the archive lists its images");
    assert!(left_out.is_empty());
    let loaded = load_bytes_with_versions(&joined).unwrap();
    assert!(loaded.issues.is_empty(), "{:?}", loaded.issues);
    assert_eq!(loaded.doc.images.get(&own).and_then(ImageData::bytes), doc.images.get(&own).and_then(ImageData::bytes));
    assert!(loaded.versions[0].images().contains_key(&old));
    assert!(!loaded.doc.images.contains_key(&old), "an image only the history uses stays with it");
    let mut z = zip::ZipArchive::new(Cursor::new(&joined)).unwrap();
    assert!(z.by_name(IMAGES_BESIDE).is_err(), "the list goes once the images are back");
}

#[test]
fn missing_or_altered_images_are_left_out_and_reported() {
    let (doc, versions, own, old) = with_history();
    let split = save_bytes_images_beside(&doc, &versions, &[]).unwrap();
    let mut images = bytes_of(&split.images);
    images.remove(&old);
    images.insert(own.clone(), png(99));
    let (joined, mut left_out) = join(&split.archive, &images).unwrap();
    left_out.sort();
    let mut expected = vec![own.clone(), old.clone()];
    expected.sort();
    assert_eq!(left_out, expected, "the caller learns what was left out");
    let loaded = load_bytes_with_versions(&joined).unwrap();
    assert!(!loaded.doc.images.contains_key(&own), "bytes that don't match their hash aren't taken");
    assert!(loaded.issues.iter().any(|i| i.contains(&own)), "{:?}", loaded.issues);
    assert!(loaded.versions[0].images().is_empty());
}

#[test]
fn list_entries_that_name_no_image_are_skipped() {
    let doc = Document::new("Empty");
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    version_store::write_archive(&mut z, &doc, None, &[], &[], None, document_limit).unwrap();
    let hash = image_hash(b"x");
    let list = format!(r#"{{"images":["../{hash}","document.json","images/not-a-hash","images/{hash}"]}}"#);
    version_store::write_deflated_bytes(&mut z, IMAGES_BESIDE, list.as_bytes()).unwrap();
    let copy = z.finish().unwrap().into_inner();
    let mut asked = Vec::new();
    let mut out = Cursor::new(Vec::new());
    let left_out = join_images_beside(
        Cursor::new(&copy),
        |h| {
            asked.push(h.to_string());
            Some(b"x".to_vec())
        },
        &mut out,
    )
    .unwrap();
    assert_eq!(left_out, Some(Vec::new()));
    assert_eq!(asked, std::slice::from_ref(&hash));
    let names: Vec<String> = zip::ZipArchive::new(Cursor::new(out.into_inner())).unwrap().file_names().map(|n| n.unwrap().into_owned()).collect();
    assert_eq!(names.iter().filter(|n| n.starts_with("images/")).collect::<Vec<_>>(), [&format!("images/{hash}")]);
    assert_eq!(names.iter().filter(|n| *n == "document.json").count(), 1);
}

#[test]
fn a_document_without_hashed_images_gets_the_plain_archive() {
    let mut doc = Document::new("Plain");
    let split = save_bytes_images_beside(&doc, &[], &[]).unwrap();
    assert!(split.images.is_empty());
    assert!(join(&split.archive, &BTreeMap::new()).is_none(), "nothing to put back");
    // An image whose key isn't a content hash stays in the archive.
    doc.images.insert("logo".into(), image_data(png(5)));
    let split = save_bytes_images_beside(&doc, &[], &[]).unwrap();
    assert!(split.images.is_empty());
    assert!(load_bytes(&split.archive).unwrap().0.images.contains_key("logo"));
}

#[test]
fn images_past_the_budget_are_not_put_back() {
    let (doc, versions, _, _) = with_history();
    let split = save_bytes_images_beside(&doc, &versions, &[]).unwrap();
    let images = bytes_of(&split.images);
    let total: u64 = images.values().map(|b| b.len() as u64).sum();
    let join = |budget: ImageBudget| {
        let mut out = Cursor::new(Vec::new());
        images_beside::join_within(Cursor::new(&split.archive), |h| images.get(h).cloned(), &mut out, budget)
    };
    assert!(join(ImageBudget { images: 2, bytes: total }).unwrap().is_some_and(|left_out| left_out.is_empty()), "within it: all put back");
    assert!(join(ImageBudget { images: 2, bytes: total - 1 }).is_err(), "past its bytes");
    assert!(join(ImageBudget { images: 1, bytes: total }).is_err(), "past its count");
}
