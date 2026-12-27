//! The fallback fonts text draws missing characters with: each family reads the one face nearest
//! the run's style (Noto Sans CJK is seven files of 16–20 MB, read whole until now), families
//! naming the faces of one file share its bytes, and the faces are worked out once per style until
//! fonts change, not for every text shaped.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{Face, FontBytes, FontDb, LocalFont, Pending};

/// A synthetic TrueType font: printable ASCII as outline-less glyphs 500 of 1000 units wide.
fn synthetic_font(family: &str) -> Vec<u8> {
    synthetic_font_with_advance(family, 500)
}

/// Original, outline-less ASCII face with controlled metrics; no installed font is needed.
pub(super) fn synthetic_font_with_advance(family: &str, advance: u16) -> Vec<u8> {
    synthetic_font_with(family, advance, &[], &[])
}

/// A feature of a synthetic font: its tag and its one lookup, as (lookup type, subtable).
pub(crate) type SyntheticFeature = (&'static [u8; 4], (u16, Vec<u8>));

/// The glyph of printable ASCII `c` in a synthetic font.
pub(crate) fn synthetic_gid(c: char) -> u16 {
    c as u16 - 0x20 + 1
}

/// A single substitution lookup: the chars `from` to the glyphs `delta` further on.
pub(crate) fn single_subst(from: std::ops::RangeInclusive<char>, delta: i16) -> (u16, Vec<u8>) {
    let (first, last) = (synthetic_gid(*from.start()), synthetic_gid(*from.end()));
    // Format 1 with the delta; coverage format 2, one range.
    (1, [1u16, 6, delta as u16, 2, 1, first, last, 0].iter().flat_map(|x| x.to_be_bytes()).collect())
}

/// A pair kerning lookup: `x` font units after `left` when `right` follows.
pub(crate) fn kern_pair(left: char, right: char, x: i16) -> (u16, Vec<u8>) {
    // Format 1, x advance of the first glyph; coverage format 1 (one glyph); one pair set.
    (2, [1u16, 12, 4, 0, 1, 18, 1, 1, synthetic_gid(left), 1, synthetic_gid(right), x as u16].iter().flat_map(|x| x.to_be_bytes()).collect())
}

/// [`synthetic_font_with_advance`] with `gsub` and `gpos` features.
pub(crate) fn synthetic_font_with(family: &str, advance: u16, gsub: &[SyntheticFeature], gpos: &[SyntheticFeature]) -> Vec<u8> {
    synthetic_font_mapping(family, advance, gsub, gpos, None)
}

/// [`synthetic_font`] that also maps `extra` (any plane) to the glyph of '!', through a format 12
/// cmap subtable beside the BMP one.
fn synthetic_font_mapping(family: &str, advance: u16, gsub: &[SyntheticFeature], gpos: &[SyntheticFeature], extra: Option<char>) -> Vec<u8> {
    let be16 = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_be_bytes());
    let glyphs: u16 = 1 + (0x7E - 0x20 + 1);
    let mut head = Vec::new();
    for x in [0x0001_0000u32, 0x0001_0000, 0, 0x5F0F_3CF5] {
        head.extend_from_slice(&x.to_be_bytes());
    }
    be16(&mut head, 0); // flags
    be16(&mut head, 1000); // unitsPerEm
    head.extend_from_slice(&[0; 16]); // created, modified
    for x in [0u16, (-200i16) as u16, 500, 800, 0, 8, 2, 0, 0] {
        be16(&mut head, x); // bbox, macStyle, lowestRecPPEM, direction hint, short loca, glyph format
    }
    let mut hhea = 0x0001_0000u32.to_be_bytes().to_vec();
    for x in [800u16, (-200i16) as u16, 0, 500, 0, 0, 500, 1, 0, 0, 0, 0, 0, 0, 0, glyphs] {
        be16(&mut hhea, x);
    }
    let mut maxp = 0x0001_0000u32.to_be_bytes().to_vec();
    be16(&mut maxp, glyphs);
    for x in [0u16, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0] {
        be16(&mut maxp, x);
    }
    let mut hmtx = Vec::new();
    for _ in 0..glyphs {
        be16(&mut hmtx, advance);
        be16(&mut hmtx, 0);
    }
    let loca = vec![0; 2 * (usize::from(glyphs) + 1)];
    let glyf = vec![0; 4];
    let cmap = synthetic_cmap(extra);
    let strings = [(1u16, family.to_string()), (2, "Regular".into()), (6, family.replace(' ', "") + "-Regular")];
    let mut name = Vec::new();
    be16(&mut name, 0);
    be16(&mut name, strings.len() as u16);
    be16(&mut name, 6 + 12 * strings.len() as u16);
    let mut storage = Vec::new();
    for (id, s) in &strings {
        let utf16: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for x in [3u16, 1, 0x409, *id, utf16.len() as u16, storage.len() as u16] {
            be16(&mut name, x);
        }
        storage.extend(utf16);
    }
    name.extend(storage);
    let mut post = 0x0003_0000u32.to_be_bytes().to_vec();
    post.extend_from_slice(&[0; 28]);
    let tables: Vec<([u8; 4], Vec<u8>)> = [
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
        (b"name", name),
        (b"post", post),
    ]
    .into_iter()
    .chain([(b"GSUB", gsub), (b"GPOS", gpos)].into_iter().filter(|(_, f)| !f.is_empty()).map(|(tag, f)| (tag, layout_table(f))))
    .map(|(tag, data)| (*tag, data))
    .collect();
    sfnt(tables)
}

/// A font file of these tables.
fn sfnt(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| *tag);
    let mut font = 0x0001_0000u32.to_be_bytes().to_vec();
    for x in [tables.len() as u16, 128, 3, 16] {
        font.extend_from_slice(&x.to_be_bytes());
    }
    let mut offset = 12 + 16 * tables.len();
    for (tag, data) in &tables {
        font.extend_from_slice(tag);
        font.extend_from_slice(&0u32.to_be_bytes());
        font.extend_from_slice(&(offset as u32).to_be_bytes());
        font.extend_from_slice(&(data.len() as u32).to_be_bytes());
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        font.extend_from_slice(data);
        font.resize(font.len().next_multiple_of(4), 0);
    }
    font
}

/// [`synthetic_font_with_advance`] with a weight axis (400 to 900) along which every letter grows
/// `wider` font units, by its outline's variations alone (no table of advance variations).
pub(crate) fn synthetic_variable_font(family: &str, advance: u16, wider: i8) -> Vec<u8> {
    let be = |words: &[u16]| words.iter().flat_map(|x| x.to_be_bytes()).collect::<Vec<u8>>();
    let base = synthetic_font_with_advance(family, advance);
    let word = |at: usize| u16::from_be_bytes([base[at], base[at + 1]]);
    let long = |at: usize| usize::from(word(at)) << 16 | usize::from(word(at + 2));
    let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..usize::from(word(4)))
        .map(|i| 12 + 16 * i)
        .map(|at| ([base[at], base[at + 1], base[at + 2], base[at + 3]], base[long(at + 8)..][..long(at + 12)].to_vec()))
        .collect();
    // One axis: its tag, then least, default and most as 16.16, no flags, the name's id.
    let mut fvar = be(&[1, 0, 16, 2, 1, 20, 0, 8]);
    fvar.extend_from_slice(b"wght");
    fvar.extend(be(&[400, 0, 400, 0, 900, 0, 0, 2]));
    // One variation a glyph, whole at the axis's end, for all four points round its advance: the
    // second (its right side) moves, none up or down.
    let mut each = be(&[1, 10, 7, 0xA000, 0x4000]);
    each.extend([0, 0x03, 0, wider.cast_unsigned(), 0, 0, 0x83, 0]);
    let glyphs = 1 + (0x7E - 0x20 + 1);
    let mut gvar = be(&[1, 0, 1, 0, 0, 20 + 2 * (glyphs + 1), glyphs, 0, 0, 20 + 2 * (glyphs + 1)]);
    gvar.extend(be(&(0..=glyphs).map(|i| i * each.len() as u16 / 2).collect::<Vec<_>>()));
    (0..glyphs).for_each(|_| gvar.extend(&each));
    tables.extend([(*b"fvar", fvar), (*b"gvar", gvar)]);
    sfnt(tables)
}

/// A synthetic font's cmap: a Windows Unicode BMP subtable, format 4, 0x20..=0x7E → glyphs 1.. plus
/// the end segment; with `extra`, a full-repertoire one, format 12, mapping those and `extra`.
fn synthetic_cmap(extra: Option<char>) -> Vec<u8> {
    const FORMAT_4: [u16; 16] = [4, 32, 0, 4, 4, 1, 0, 0x7E, 0xFFFF, 0, 0x20, 0xFFFF, 0xFFE1, 1, 0, 0];
    let subtables = 1 + u16::from(extra.is_some());
    let records_end = 4 + 8 * subtables;
    let mut header = vec![0, subtables, 3, 1, 0, records_end];
    let mut format_12 = Vec::new();
    if let Some(c) = extra {
        header.extend([3, 10, 0, records_end + 32]);
        let (c, bang) = (u32::from(c), u32::from(synthetic_gid('!')));
        // Format 12 and reserved, length, language, two groups (first char, last char, first glyph).
        format_12 = [12 << 16, 16 + 12 * 2, 0, 2, 0x20, 0x7E, 1, c, c, bang].iter().flat_map(|x: &u32| x.to_be_bytes()).collect();
    }
    header.iter().chain(&FORMAT_4).flat_map(|x| x.to_be_bytes()).chain(format_12).collect()
}

/// A GSUB or GPOS table with `features` for the default script, each with its own lookup.
fn layout_table(features: &[SyntheticFeature]) -> Vec<u8> {
    let be16 = |v: &mut Vec<u8>, x: u16| v.extend_from_slice(&x.to_be_bytes());
    let mut features: Vec<_> = features.iter().collect();
    features.sort_by_key(|f| f.0);
    let n = features.len() as u16;
    let mut scripts = Vec::new();
    be16(&mut scripts, 1);
    scripts.extend_from_slice(b"DFLT");
    for x in [8u16, 4, 0, 0, 0xFFFF, n] {
        be16(&mut scripts, x); // Script record offset; Script: default LangSys; LangSys
    }
    (0..n).for_each(|i| be16(&mut scripts, i));
    let mut list = Vec::new();
    be16(&mut list, n);
    for (i, (tag, _)) in features.iter().enumerate() {
        list.extend_from_slice(*tag);
        be16(&mut list, 2 + 6 * n + 6 * i as u16);
    }
    for i in 0..n {
        for x in [0u16, 1, i] {
            be16(&mut list, x); // Feature: no params, one lookup, its own
        }
    }
    let mut lookups = Vec::new();
    be16(&mut lookups, n);
    let mut at = 2 + 2 * n;
    for (_, (_, sub)) in &features {
        be16(&mut lookups, at);
        at += 8 + sub.len() as u16;
    }
    for (_, (kind, sub)) in &features {
        for x in [*kind, 0, 1, 8] {
            be16(&mut lookups, x); // Lookup: type, no flags, one subtable right after
        }
        lookups.extend_from_slice(sub);
    }
    let mut table = Vec::new();
    let feature_at = 10 + scripts.len() as u16;
    for x in [1u16, 0, 10, feature_at, feature_at + list.len() as u16] {
        be16(&mut table, x);
    }
    table.extend(scripts);
    table.extend(list);
    table.extend(lookups);
    table
}

static NEXT: AtomicU64 = AtomicU64::new(0);

/// A folder of synthetic font files, removed afterwards.
struct Fonts(PathBuf);

impl Fonts {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("fig-fallback-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// Write a font file named `file`.
    fn file(&self, file: &str) -> PathBuf {
        self.write(file, synthetic_font("Synthetic"))
    }

    /// Write `bytes` as a font file named `file`.
    fn write(&self, file: &str, bytes: Vec<u8>) -> PathBuf {
        let path = self.0.join(file);
        std::fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Offer `family`'s faces as the font scan would: by style, from their files.
fn scanned(db: &mut FontDb, family: &str, faces: &[(&str, &Path)]) {
    let entries = faces.iter().map(|(style, path)| Pending {
        path: path.to_path_buf(),
        index: 0,
        style: (*style).into(),
        postscript: None,
        local: None,
        variable: false,
    });
    db.merge_scan(BTreeMap::from([(family.to_lowercase(), (family.to_string(), entries.collect()))]));
}

/// The styles of `family` not read yet.
fn waiting(db: &FontDb, family: &str) -> Vec<String> {
    db.pending.get(&family.to_lowercase()).map(|(_, v)| v.iter().map(|e| e.style.clone()).collect()).unwrap_or_default()
}

fn named(faces: &[Arc<Face>]) -> Vec<(String, String)> {
    faces.iter().map(|f| (f.family.clone(), f.style.clone())).collect()
}

const CJK: &str = "Noto Sans CJK SC";

#[test]
fn a_fallback_family_reads_only_the_face_nearest_each_style() {
    let fonts = Fonts::new();
    let styles = ["Thin", "Light", "DemiLight", "Regular", "Medium", "Bold", "Black"];
    let files: Vec<PathBuf> = styles.iter().map(|s| fonts.file(&format!("{s}.ttf"))).collect();
    let faces: Vec<(&str, &Path)> = styles.iter().copied().zip(files.iter().map(PathBuf::as_path)).collect();
    let mut db = FontDb::default();
    scanned(&mut db, CJK, &faces);
    let regular = db.fallbacks();
    assert_eq!(named(&regular), [(CJK.to_string(), "Regular".to_string())]);
    assert_eq!(waiting(&db, CJK), ["Thin", "Light", "DemiLight", "Medium", "Bold", "Black"], "one file read, not seven");
    // A bold run reads the bold face, once.
    let bold = db.fallbacks_for("Bold");
    assert_eq!(named(&bold), [(CJK.to_string(), "Bold".to_string())]);
    db.fallbacks_for("Bold");
    assert_eq!(waiting(&db, CJK), ["Thin", "Light", "DemiLight", "Medium", "Black"]);
    // A style no nearer than a face read already reads nothing: SemiBold is as far from Medium.
    db.fallbacks_for("SemiBold");
    assert_eq!(waiting(&db, CJK).len(), 5);
    // Used by name, the family reads the rest.
    assert!(db.find(CJK, "Light").is_some());
    assert!(waiting(&db, CJK).is_empty());
}

#[test]
fn fallback_faces_are_worked_out_once_until_fonts_change() {
    let fonts = Fonts::new();
    let regular = fonts.file("Regular.ttf");
    let mut db = FontDb::default();
    scanned(&mut db, CJK, &[("Regular", regular.as_path())]);
    let first = db.fallbacks();
    let generation = db.generation;
    // Every text shaped asks again: the same faces, with nothing looked up or read.
    for _ in 0..3 {
        let again = db.fallbacks();
        assert!(first.len() == again.len() && first.iter().zip(&again).all(|(a, b)| Arc::ptr_eq(a, b)));
    }
    assert_eq!(db.generation, generation, "nothing read or looked up again");
    // A fallback family installed since joins in its place.
    scanned(&mut db, "Noto Sans Arabic", &[("Regular", fonts.file("Arabic.ttf").as_path())]);
    let families: Vec<String> = db.fallbacks().iter().map(|f| f.family.clone()).collect();
    assert_eq!(families, [CJK, "Noto Sans Arabic"]);
}

#[test]
fn apple_symbols_fall_back_to_sf_pro_or_the_system_font_it_names() {
    // #3567: Apple's symbols are private-use characters (U+100000 on) an SF Compact face may lack;
    // the macOS system font (SF Pro by its own name) has them, after every other fallback.
    const DELETE: char = '\u{100000}';
    let fonts = Fonts::new();
    let symbols = |file: &str| fonts.write(file, synthetic_font_mapping("Synthetic", 500, &[], &[], Some(DELETE)));
    let mut db = FontDb::default();
    scanned(&mut db, "Apple Symbols", &[("Regular", fonts.file("Symbols.ttf").as_path())]);
    scanned(&mut db, "System Font", &[("Regular", symbols("SFNS.ttf").as_path())]);
    scanned(&mut db, "SF Compact", &[("Regular", fonts.file("SFCompact.ttf").as_path())]);
    // The glyph shaping `face` gives the symbol.
    let shaped = |face: &Face| {
        let hb = face.hb().unwrap();
        let mut buf = harfrust::UnicodeBuffer::new();
        buf.push_str(&DELETE.to_string());
        buf.guess_segment_properties();
        face.shaper.shaper(&hb).build().shape(buf, harfrust::ShapeOptions::new()).glyph_infos().first().map(|g| g.glyph_id)
    };
    let compact = db.find("SF Compact", "Regular").unwrap();
    assert_eq!(shaped(&compact), Some(0), "SF Compact lacks the symbol");
    // The face the layout draws the symbol with, and its glyph.
    let drawn = |db: &mut FontDb| {
        let face = crate::layout::pick_cluster_face(&[DELETE], &compact, &[], &db.fallbacks(), |f, c| f.has_char(c), |f| f.has_color()).clone();
        (face.family.clone(), shaped(&face).unwrap_or(0))
    };
    let (family, gid) = drawn(&mut db);
    assert_eq!(family, "System Font");
    assert_ne!(gid, 0, "the symbol draws, not the missing glyph");
    // An installed SF Pro is used by its own name.
    scanned(&mut db, "SF Pro", &[("Regular", symbols("SF-Pro.ttf").as_path())]);
    let (family, gid) = drawn(&mut db);
    assert_eq!(family, "SF Pro");
    assert_ne!(gid, 0);
}

#[test]
fn families_naming_the_faces_of_one_file_share_its_bytes() {
    // Noto Sans CJK SC and KR are faces of the same collections.
    let fonts = Fonts::new();
    let file = fonts.file("NotoSansCJK-Regular.ttc");
    let mut db = FontDb::default();
    scanned(&mut db, CJK, &[("Regular", file.as_path())]);
    scanned(&mut db, "Noto Sans CJK KR", &[("Regular", file.as_path())]);
    let faces = db.fallbacks();
    let shared = |a: &Arc<Face>, b: &Arc<Face>| matches!((&a.bytes, &b.bytes), (FontBytes::Shared(a), FontBytes::Shared(b)) if Arc::ptr_eq(a, b));
    let [sc, kr] = faces.as_slice() else { panic!("{:?}", named(&faces)) };
    assert_eq!((sc.family.as_str(), kr.family.as_str()), (CJK, "Noto Sans CJK KR"));
    assert!(shared(sc, kr), "the file is read once");
    // A file that changed length since is read again.
    let mut grown = std::fs::read(&file).unwrap();
    grown.extend_from_slice(&[0; 4]);
    std::fs::write(&file, grown).unwrap();
    scanned(&mut db, "Noto Sans KR", &[("Regular", file.as_path())]);
    let faces = db.fallbacks();
    let kr2 = faces.iter().find(|f| f.family == "Noto Sans KR").unwrap();
    assert!(!shared(sc, kr2));
}

#[test]
fn a_face_that_cant_be_read_gives_way_to_the_next_nearest() {
    let fonts = Fonts::new();
    let missing = fonts.0.join("Regular.ttf");
    let medium = fonts.file("Medium.ttf");
    let mut db = FontDb::default();
    let bold = fonts.file("Bold.ttf");
    scanned(&mut db, "DejaVu Sans", &[("Regular", missing.as_path()), ("Bold", bold.as_path()), ("Medium", medium.as_path())]);
    assert_eq!(named(&db.fallbacks()), [("DejaVu Sans".to_string(), "Medium".to_string())]);
    assert_eq!(waiting(&db, "DejaVu Sans"), ["Bold"]);
}

#[test]
fn a_run_reads_the_face_that_slants_as_it_does() {
    // DejaVu Sans names its upright face Book and its slanted ones Oblique: a regular run reads
    // Book, not Oblique, and a bold italic one Bold Oblique, not Bold.
    let fonts = Fonts::new();
    let styles = ["Bold", "Bold Oblique", "ExtraLight", "Oblique", "Book"];
    let files: Vec<PathBuf> = styles.iter().map(|s| fonts.file(&format!("DejaVuSans-{s}.ttf"))).collect();
    let faces: Vec<(&str, &Path)> = styles.iter().copied().zip(files.iter().map(PathBuf::as_path)).collect();
    let mut db = FontDb::default();
    scanned(&mut db, "DejaVu Sans", &faces);
    assert_eq!(named(&db.fallbacks()), [("DejaVu Sans".to_string(), "Book".to_string())]);
    db.fallbacks_for("Bold Italic");
    assert_eq!(waiting(&db, "DejaVu Sans"), ["Bold", "ExtraLight", "Oblique"]);
}

#[test]
fn a_browser_fallback_font_is_asked_for_once_per_style() {
    let local =
        |id: usize, style: &str| LocalFont { id, family: "Noto Sans Thai".into(), style: style.into(), postscript: format!("NotoSansThai-{style}") };
    let mut db = FontDb::default();
    db.add_local(vec![local(1, "Bold"), local(2, "Regular")]);
    // Nothing draws until the bytes come; the regular face is asked for, not the bold one.
    assert!(db.fallbacks().is_empty());
    assert_eq!(std::mem::take(&mut db.wanted), [2]);
    let generation = db.generation;
    db.fallbacks();
    db.fallbacks();
    assert!(db.wanted.is_empty(), "asked for once");
    assert_eq!(db.generation, generation);
    // A bold run asks for the bold face.
    db.fallbacks_for("Bold");
    assert_eq!(std::mem::take(&mut db.wanted), [1]);
    assert_eq!(db.load_local(2, synthetic_font("Noto Sans Thai")).as_deref(), Some("Noto Sans Thai"));
    assert_eq!(named(&db.fallbacks()), [("Noto Sans Thai".to_string(), "Regular".to_string())]);
    assert!(db.wanted.is_empty());
}
