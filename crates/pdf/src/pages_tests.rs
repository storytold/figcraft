//! A PDF's pages as pictures (`pages::page_pictures`): one per page in order, at the page's size,
//! up to a page cap and a byte budget; damaged, encrypted and partly undrawable files refused with
//! their reason.

use super::*;
use crate::pages::{PagesError, page_pictures};
use figcraft_color::{Color, Paint};

const NO_BUDGET: usize = usize::MAX;

/// A PDF of one page per `(width, height, colour)`, exported from frames filled with the colour.
fn pdf_of(pages: &[(f64, f64, &str)]) -> Vec<u8> {
    let mut d = Document::new("pages");
    let p = d.first_page().unwrap_or(NodeId(0));
    let frames: Vec<NodeId> = pages
        .iter()
        .enumerate()
        .map(|(i, (w, h, hex))| {
            let f = d.create(p, figcraft_doc::NodeKind::Frame, "F", i as f64 * 1000.0, 0.0, *w, *h).unwrap();
            d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::from_hex(hex).unwrap())];
            f
        })
        .collect();
    export_pdf(&d, &frames, &PdfOptions::default()).unwrap()
}

/// A PDF of `objects` (numbered from 1, the first the catalog) with an xref table, and `trailer`
/// added to its trailer dictionary.
fn pdf_from(objects: &[Vec<u8>], trailer: &str) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend(o);
        out.extend(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer\n<</Size {}/Root 1 0 R{trailer}>>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).bytes());
    out
}

/// The catalog, page tree and one 10 × 10 page of a one-page PDF, then `more`.
fn one_page(page_extra: &str, more: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    let mut objects = vec![
        b"<</Type/Catalog/Pages 2 0 R>>".to_vec(),
        b"<</Type/Pages/Kids[3 0 R]/Count 1>>".to_vec(),
        format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]{page_extra}>>").into_bytes(),
    ];
    objects.extend(more);
    objects
}

/// The middle pixel of a PNG.
fn middle(png: &[u8]) -> [u8; 4] {
    let p = figcraft_render::Pixmap::decode_png(png).unwrap();
    let c = p.pixel(p.width() / 2, p.height() / 2).unwrap();
    [c.red(), c.green(), c.blue(), c.alpha()]
}

#[test]
fn every_page_comes_in_order_at_its_size() {
    let pdf = pdf_of(&[(200.0, 100.0, "ff0000"), (120.0, 300.0, "00ff00"), (50.0, 50.0, "0000ff")]);
    let got = page_pictures(&pdf, 10, NO_BUDGET).unwrap();
    assert_eq!(got.total, 3);
    let sizes: Vec<(f64, f64)> = got.pages.iter().map(|p| (p.width.round(), p.height.round())).collect();
    assert_eq!(sizes, [(200.0, 100.0), (120.0, 300.0), (50.0, 50.0)]);
    let colours: Vec<[u8; 4]> = got.pages.iter().map(|p| middle(&p.png)).collect();
    assert_eq!(colours, [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]]);
    // Drawn finer than one pixel a point, so a page stays sharp zoomed in.
    let first = figcraft_render::Pixmap::decode_png(&got.pages[0].png).unwrap();
    assert!(f64::from(first.width()) > got.pages[0].width);
}

#[test]
fn pages_past_the_cap_are_counted_not_drawn() {
    let pdf = pdf_of(&[(40.0, 40.0, "ff0000"), (40.0, 40.0, "00ff00"), (40.0, 40.0, "0000ff")]);
    let got = page_pictures(&pdf, 2, NO_BUDGET).unwrap();
    assert_eq!((got.pages.len(), got.total), (2, 3));
    assert_eq!(middle(&got.pages[1].png), [0, 255, 0, 255]);
}

#[test]
fn pages_stop_where_their_pictures_pass_the_budget() {
    let pdf = pdf_of(&[(40.0, 40.0, "ff0000"), (60.0, 60.0, "00ff00"), (80.0, 80.0, "0000ff")]);
    let all = page_pictures(&pdf, 10, NO_BUDGET).unwrap();
    let two = all.pages[0].png.len() + all.pages[1].png.len();
    let got = page_pictures(&pdf, 10, two).unwrap();
    assert_eq!((got.pages.len(), got.total), (2, 3));
    // A first page that alone passes it is refused, not placed empty-handed.
    assert_eq!(page_pictures(&pdf, 10, all.pages[0].png.len() - 1).unwrap_err(), PagesError::PageTooLarge(1));
}

#[test]
fn a_huge_page_is_drawn_smaller_than_its_points() {
    let pdf = pdf_of(&[(10_000.0, 500.0, "ff0000")]);
    let page = &page_pictures(&pdf, 1, NO_BUDGET).unwrap().pages[0];
    let p = figcraft_render::Pixmap::decode_png(&page.png).unwrap();
    assert!(p.width() <= crate::pages::MAX_SIDE_PX as u32 && page.width.round() == 10_000.0);
}

#[test]
fn damaged_files_are_refused() {
    let pdf = pdf_of(&[(40.0, 40.0, "ff0000")]);
    // The last names an encryption dictionary but is no PDF: damaged, not encrypted.
    for bad in [&b"not a pdf at all"[..], b"", &pdf[..pdf.len() / 3], b"%PDF-1.4 trailer <</Encrypt 4 0 R>> %%EOF"] {
        assert_eq!(page_pictures(bad, 5, NO_BUDGET).unwrap_err(), PagesError::Damaged);
    }
}

#[test]
fn a_page_whose_picture_fails_to_decode_is_refused() {
    let content = b"10 0 0 10 0 0 cm /Im0 Do";
    let mut stream = format!("<</Length {}>>\nstream\n", content.len()).into_bytes();
    stream.extend(content);
    stream.extend(b"\nendstream");
    let junk = b"not a jpeg at all, just junk bytes";
    let mut image = format!(
        "<</Type/XObject/Subtype/Image/Width 8/Height 8/ColorSpace/DeviceRGB/BitsPerComponent 8/Filter/DCTDecode/Length {}>>\nstream\n",
        junk.len()
    )
    .into_bytes();
    image.extend(junk);
    image.extend(b"\nendstream");
    let pdf = pdf_from(&one_page("/Resources<</XObject<</Im0 5 0 R>>>>/Contents 4 0 R", vec![stream, image]), "");
    assert_eq!(page_pictures(&pdf, 5, NO_BUDGET).unwrap_err(), PagesError::Incomplete(1));
}

#[test]
fn a_page_drawing_a_picture_the_file_lacks_is_refused() {
    // `/Im0` names object 5, which the file doesn't have; the second page names no `/Im0` at all.
    for resources in ["/Resources<</XObject<</Im0 5 0 R>>>>", "/Resources<<>>"] {
        let pdf = pdf_from(&one_page(&format!("{resources}/Contents 4 0 R"), vec![stream(b"10 0 0 10 0 0 cm /Im0 Do")]), "");
        assert_eq!(page_pictures(&pdf, 5, NO_BUDGET).unwrap_err(), PagesError::Incomplete(1), "{resources}");
    }
}

/// A form object drawing `body`, with `resources` (`/Resources<<…>>`, or none).
fn form(resources: &str, body: &str) -> Vec<u8> {
    let mut out = format!("<</Type/XObject/Subtype/Form/BBox[0 0 10 10]{resources}/Length {}>>\nstream\n", body.len()).into_bytes();
    out.extend(body.as_bytes());
    out.extend(b"\nendstream");
    out
}

/// A 1 × 1 grey picture object.
fn grey() -> Vec<u8> {
    b"<</Type/XObject/Subtype/Image/Width 1/Height 1/ColorSpace/DeviceGray/BitsPerComponent 8/Length 1>>\nstream\n\x80\nendstream".to_vec()
}

#[test]
fn a_form_drawing_a_picture_the_file_lacks_is_refused() {
    // The page draws form 5, which draws `/Im0` from its own resources: object 6, or 9, which the
    // file doesn't have.
    let draws_form = || stream(b"10 0 0 10 0 0 cm /Fm0 Do");
    let page = "/Resources<</XObject<</Fm0 5 0 R>>>>/Contents 4 0 R";
    let own = |image: u32| form(&format!("/Resources<</XObject<</Im0 {image} 0 R>>>>"), "/Im0 Do");
    let found = pdf_from(&one_page(page, vec![draws_form(), own(6), grey()]), "");
    assert!(page_pictures(&found, 5, NO_BUDGET).is_ok());
    let lost = pdf_from(&one_page(page, vec![draws_form(), own(9), grey()]), "");
    assert_eq!(page_pictures(&lost, 5, NO_BUDGET).unwrap_err(), PagesError::Incomplete(1));
    // Resources of its own, empty, take the place of the page's: the page's `/Im0` isn't the form's.
    let page_has_it = "/Resources<</XObject<</Fm0 5 0 R/Im0 6 0 R>>>>/Contents 4 0 R";
    let empty = pdf_from(&one_page(page_has_it, vec![draws_form(), form("/Resources<<>>", "/Im0 Do"), grey()]), "");
    assert_eq!(page_pictures(&empty, 5, NO_BUDGET).unwrap_err(), PagesError::Incomplete(1));
    let inherits = pdf_from(&one_page(page_has_it, vec![draws_form(), form("", "/Im0 Do"), grey()]), "");
    assert!(page_pictures(&inherits, 5, NO_BUDGET).is_ok());
}

#[test]
fn a_shared_form_is_checked_with_each_page_that_draws_it() {
    // Form 5 has no resources of its own: it draws the `/Im0` of the page drawing it, and the
    // second page has none (or, for the sound file, has one too).
    let tree = |second: &str| {
        vec![
            b"<</Type/Catalog/Pages 2 0 R>>".to_vec(),
            b"<</Type/Pages/Kids[3 0 R 7 0 R]/Count 2>>".to_vec(),
            b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]/Resources<</XObject<</Fm0 5 0 R/Im0 6 0 R>>>>/Contents 4 0 R>>".to_vec(),
            stream(b"10 0 0 10 0 0 cm /Fm0 Do"),
            form("", "/Im0 Do"),
            grey(),
            format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]/Resources<</XObject<</Fm0 5 0 R{second}>>>>/Contents 4 0 R>>").into_bytes(),
        ]
    };
    assert_eq!(page_pictures(&pdf_from(&tree(""), ""), 5, NO_BUDGET).unwrap_err(), PagesError::Incomplete(2));
    assert_eq!(page_pictures(&pdf_from(&tree("/Im0 6 0 R"), ""), 5, NO_BUDGET).unwrap().pages.len(), 2);
}

#[test]
fn forms_nested_past_what_is_checked_are_refused() {
    // The page draws form 5, which draws form 6, and so on, `n` forms deep.
    let nested = |n: u32| {
        let mut objects = one_page("/Resources<</XObject<</F 5 0 R>>>>/Contents 4 0 R", vec![stream(b"/F Do")]);
        for k in 5..5 + n {
            let (resources, body) =
                if k + 1 < 5 + n { (format!("/Resources<</XObject<</F {} 0 R>>>>", k + 1), "/F Do") } else { (String::new(), "") };
            objects.push(form(&resources, body));
        }
        pdf_from(&objects, "")
    };
    let deepest = crate::pages::MAX_FORM_DEPTH as u32;
    assert!(page_pictures(&nested(deepest), 5, NO_BUDGET).is_ok());
    assert_eq!(page_pictures(&nested(deepest + 1), 5, NO_BUDGET).unwrap_err(), PagesError::FormsTooDeep);
}

/// A one-page PDF whose page names `xobjects` and draws `body`, with `objects` numbered from 5.
fn drawing(xobjects: &str, body: &[u8], objects: Vec<Vec<u8>>) -> Vec<u8> {
    let page = format!("/Resources<</XObject<<{xobjects}>>>>/Contents 4 0 R");
    pdf_from(&one_page(&page, [vec![stream(body)], objects].concat()), "")
}

/// `n` forms numbered from `first`, each drawing the next with resources of its own, the last
/// drawing object `target` as `/T`.
fn chain(first: u32, n: u32, target: u32) -> Vec<Vec<u8>> {
    (first..first + n)
        .map(|k| match k + 1 < first + n {
            true => form(&format!("/Resources<</XObject<</F {} 0 R>>>>", k + 1), "/F Do"),
            false => form(&format!("/Resources<</XObject<</T {target} 0 R>>>>"), "/T Do"),
        })
        .collect()
}

#[test]
fn a_form_whose_resources_cant_be_read_is_refused() {
    // The form names resources at `99 0 R`, which the file lacks: the renderer gives it none, so
    // the page's `/Im0` doesn't stand in.
    let objects = vec![form("/Resources 99 0 R", "/Im0 Do"), grey()];
    assert_eq!(page_pictures(&drawing("/Fm0 5 0 R/Im0 6 0 R", b"/Fm0 Do", objects), 5, NO_BUDGET).unwrap_err(), PagesError::Incomplete(1));
}

#[test]
fn a_form_read_once_is_held_to_the_depth_it_is_drawn_at() {
    let deepest = crate::pages::MAX_FORM_DEPTH as u32;
    // Form 5, drawn on its own first, then at the end of a chain of forms: it is the `n + 1`th deep.
    let reused = |n: u32| drawing("/A 5 0 R/F 6 0 R", b"/A Do /F Do", [vec![form("/Resources<<>>", "")], chain(6, n, 5)].concat());
    assert!(page_pictures(&reused(deepest - 1), 5, NO_BUDGET).is_ok());
    assert_eq!(page_pictures(&reused(deepest), 5, NO_BUDGET).unwrap_err(), PagesError::FormsTooDeep);
    // Form 5 reaches 4 deep itself (5 to 8): at the end of a chain, its last form passes the limit.
    let below = |n: u32| {
        let reach = [chain(5, 3, 8), vec![form("/Resources<<>>", "")]].concat();
        drawing("/B 5 0 R/F 9 0 R", b"/B Do /F Do", [reach, chain(9, n, 5)].concat())
    };
    assert!(page_pictures(&below(deepest - 4), 5, NO_BUDGET).is_ok());
    assert_eq!(page_pictures(&below(deepest - 3), 5, NO_BUDGET).unwrap_err(), PagesError::FormsTooDeep);
}

#[test]
fn objects_the_renderer_doesnt_draw_are_refused() {
    let no_subtype = b"<</Type/XObject/Length 0>>\nstream\n\nendstream".to_vec();
    let no_box = b"<</Type/XObject/Subtype/Form/Length 0>>\nstream\n\nendstream".to_vec();
    for object in [no_subtype, no_box] {
        let pdf = drawing("/X 5 0 R", b"/X Do", vec![object.clone()]);
        assert_eq!(page_pictures(&pdf, 5, NO_BUDGET).unwrap_err(), PagesError::Incomplete(1), "{}", String::from_utf8_lossy(&object));
    }
}

#[test]
fn content_that_unpacks_past_the_budget_is_refused() {
    use std::io::Write as _;
    // Three pages of 400 KB of drawing instructions each, a few hundred bytes compressed.
    let ops = b"q Q\n".repeat(100_000);
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    packed.write_all(&ops).unwrap();
    let packed = packed.finish().unwrap();
    let mut content = format!("<</Filter/FlateDecode/Length {}>>\nstream\n", packed.len()).into_bytes();
    content.extend(&packed);
    content.extend(b"\nendstream");
    let page = |c: u32| format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]/Contents {c} 0 R>>").into_bytes();
    let objects = [b"<</Type/Catalog/Pages 2 0 R>>".to_vec(), b"<</Type/Pages/Kids[3 0 R 4 0 R 5 0 R]/Count 3>>".to_vec(), page(6), page(7), page(8)];
    let pdf = pdf_from(&[&objects[..], &[content.clone(), content.clone(), content]].concat(), "");
    assert!(pdf.len() < ops.len() / 10, "compressed: {}", pdf.len());
    let read = |budget: usize| crate::pages::pictures_within(&pdf, 5, NO_BUDGET, budget);
    assert_eq!(read(1 << 20).unwrap_err(), PagesError::TooMuchContent);
    assert_eq!(read(2 << 20).unwrap().pages.len(), 3);
}

/// A content stream object drawing `content`.
fn stream(content: &[u8]) -> Vec<u8> {
    let mut out = format!("<</Length {}>>\nstream\n", content.len()).into_bytes();
    out.extend(content);
    out.extend(b"\nendstream");
    out
}

#[test]
fn a_page_whose_content_is_missing_is_refused_and_a_blank_one_placed() {
    // `/Contents 4 0 R` names an object the file doesn't have.
    let dangling = pdf_from(&one_page("/Contents 4 0 R", vec![]), "");
    assert_eq!(page_pictures(&dangling, 5, NO_BUDGET).unwrap_err(), PagesError::Incomplete(1));
    // Content in two streams draws whole; a page with no content entry is a blank page.
    let red = || vec![stream(b"q"), stream(b"1 0 0 rg 0 0 10 10 re f Q")];
    let split = pdf_from(&one_page("/Contents[4 0 R 5 0 R]", red()), "");
    assert_eq!(middle(&page_pictures(&split, 5, NO_BUDGET).unwrap().pages[0].png), [255, 0, 0, 255]);
    // The same with a missing stream between the two.
    let gap = pdf_from(&one_page("/Contents[4 0 R 9 0 R 5 0 R]", red()), "");
    assert_eq!(page_pictures(&gap, 5, NO_BUDGET).unwrap_err(), PagesError::Incomplete(1));
    let blank = pdf_from(&one_page("", vec![]), "");
    assert_eq!(middle(&page_pictures(&blank, 5, NO_BUDGET).unwrap().pages[0].png), [255, 255, 255, 255]);
}

#[test]
fn a_page_tree_naming_a_missing_page_is_refused() {
    let page = |parent: u32| format!("<</Type/Page/Parent {parent} 0 R/MediaBox[0 0 10 10]>>").into_bytes();
    let tree = |kids: &str, count: u32| format!("<</Type/Pages/Kids[{kids}]/Count {count}>>").into_bytes();
    let catalog = b"<</Type/Catalog/Pages 2 0 R>>".to_vec();
    // A sound tree with a branch: both pages come in.
    let nested = pdf_from(
        &[catalog.clone(), tree("3 0 R", 2), [b"<</Type/Pages/Parent 2 0 R".as_slice(), b"/Kids[4 0 R 5 0 R]/Count 2>>"].concat(), page(3), page(3)],
        "",
    );
    assert_eq!(page_pictures(&nested, 5, NO_BUDGET).unwrap().pages.len(), 2);
    // `9 0 R` between the two pages names an object the file doesn't have.
    let gap = pdf_from(&[catalog.clone(), tree("3 0 R 9 0 R 4 0 R", 3), page(2), page(2)], "");
    assert_eq!(page_pictures(&gap, 5, NO_BUDGET).unwrap_err(), PagesError::Damaged);
    // A branch between the two pages whose list of pages is missing, or isn't a list.
    for branch in ["<</Type/Pages/Parent 2 0 R/Count 1>>", "<</Type/Pages/Parent 2 0 R/Kids 7/Count 1>>"] {
        let lost = pdf_from(&[catalog.clone(), tree("3 0 R 4 0 R 5 0 R", 3), page(2), branch.as_bytes().to_vec(), page(2)], "");
        assert_eq!(page_pictures(&lost, 5, NO_BUDGET).unwrap_err(), PagesError::Damaged, "{branch}");
    }
}

#[test]
fn a_catalog_naming_a_missing_page_tree_is_refused() {
    // `9 0 R` is no object, though a page with content is in the file.
    let mut objects = one_page("/Contents 4 0 R", vec![stream(b"1 0 0 rg 0 0 10 10 re f")]);
    objects[0] = b"<</Type/Catalog/Pages 9 0 R>>".to_vec();
    assert_eq!(page_pictures(&pdf_from(&objects, ""), 5, NO_BUDGET).unwrap_err(), PagesError::Damaged);
}

/// A PDF whose page tree loops beside a readable page: `kids` of the root (object 2), with page 3
/// and branches 4 and 5 of `branch4` and `branch5`'s kids.
fn looped_pdf(kids: &str, branch4: &str, branch5: &str) -> Vec<u8> {
    let branch = |kids: &str| format!("<</Type/Pages/Parent 2 0 R/Kids[{kids}]/Count 1>>").into_bytes();
    let objects = [
        b"<</Type/Catalog/Pages 2 0 R>>".to_vec(),
        format!("<</Type/Pages/Kids[{kids}]/Count 2>>").into_bytes(),
        b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]>>".to_vec(),
        branch(branch4),
        branch(branch5),
    ];
    pdf_from(&objects, "")
}

#[test]
fn a_page_tree_that_loops_is_refused() {
    // A branch naming the root above it; two branches naming each other, one also named by the
    // root, so a walk that skips what it has seen would miss the loop.
    for (kids, branch4, branch5) in [("3 0 R 4 0 R", "2 0 R", ""), ("3 0 R 4 0 R 5 0 R", "5 0 R", "4 0 R")] {
        assert_eq!(page_pictures(&looped_pdf(kids, branch4, branch5), 5, NO_BUDGET).unwrap_err(), PagesError::Damaged, "{kids}");
    }
    // A branch named twice without a loop is the reader's to skip, not a damaged file.
    let twice = looped_pdf("3 0 R 4 0 R 5 0 R", "5 0 R", "3 0 R");
    assert!(page_pictures(&twice, 5, NO_BUDGET).is_ok());
}

/// RC4 of `data` under `key`.
fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut s: Vec<u8> = (0..=255).collect();
    let mut j = 0usize;
    for i in 0..256 {
        j = (j + usize::from(s[i]) + usize::from(key[i % key.len()])) % 256;
        s.swap(i, j);
    }
    let (mut i, mut j) = (0usize, 0usize);
    data.iter()
        .map(|b| {
            i = (i + 1) % 256;
            j = (j + usize::from(s[i])) % 256;
            s.swap(i, j);
            b ^ s[(usize::from(s[i]) + usize::from(s[j])) % 256]
        })
        .collect()
}

/// A one-page PDF under the standard security handler (40-bit RC4); `empty_user_password`: one a
/// reader opens without asking, else one whose password isn't empty.
fn encrypted(empty_user_password: bool) -> Vec<u8> {
    use md5::Digest as _;
    const PAD: [u8; 32] = [
        0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08, 0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E,
        0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
    ];
    let (owner, id) = ([0x11u8; 32], [0x33u8; 16]);
    let user = if empty_user_password {
        // Algorithms 2 and 4 of the standard security handler, revision 2, for the empty password.
        let mut h = md5::Md5::new();
        h.update(PAD);
        h.update(owner);
        h.update((-4i32).to_le_bytes());
        h.update(id);
        rc4(&h.finalize()[..5], &PAD)
    } else {
        vec![0x22; 32]
    };
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02X}")).collect::<String>();
    let dict = format!("<</Filter/Standard/V 1/R 2/O<{}>/U<{}>/P -4>>", hex(&owner), hex(&user));
    pdf_from(&one_page("", vec![dict.into_bytes()]), &format!("/Encrypt 4 0 R/ID[<{0}><{0}>]", hex(&id)))
}

#[test]
fn encrypted_files_are_refused_as_such_with_or_without_a_password() {
    // The reader opens the one without a password: it is refused for its encryption, not a failure.
    assert!(craft_pdf::open_slice(&encrypted(true), None).is_ok_and(|f| f.is_encrypted()));
    assert!(craft_pdf::open_slice(&encrypted(false), None).is_err());
    for empty in [false, true] {
        let err = page_pictures(&encrypted(empty), 5, NO_BUDGET).unwrap_err();
        assert_eq!(err, PagesError::Encrypted, "empty user password: {empty}");
        assert!(err.to_string().contains("encrypt"));
    }
}
