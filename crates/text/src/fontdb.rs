//! The font database: embedded craft-fonts faces plus (on desktop) the system's fonts.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

use figcraft_geom::BezPath;
use skrifa::instance::{LocationRef, NormalizedCoord, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::{FileRef, TableProvider};
use skrifa::string::StringId;
use skrifa::{GlyphId, MetadataProvider};

use crate::color::{ColorLayer, Rasters};

/// A font from the optional craft-fonts build input (empty unless built with `CRAFT_FONTS_DIR`).
pub struct CraftFont {
    pub family: &'static str,
    pub style: &'static str,
    pub bytes: &'static [u8],
}

include!(concat!(env!("OUT_DIR"), "/craft_fonts.rs"));

#[derive(Clone)]
pub enum FontBytes {
    Static(&'static [u8]),
    Shared(Arc<Vec<u8>>),
}

impl FontBytes {
    pub fn data(&self) -> &[u8] {
        match self {
            FontBytes::Static(b) => b,
            FontBytes::Shared(v) => v.as_slice(),
        }
    }
}

static NEXT_FACE: AtomicU32 = AtomicU32::new(1);

/// One variation axis of a variable font (user-space values).
#[derive(Clone, Debug, PartialEq)]
pub struct Axis {
    /// The 4-char OpenType tag (`wght`, `wdth`, `slnt`, `ital`, `opsz`, or a custom one).
    pub tag: String,
    /// The axis name from the font (falls back to a readable name for registered tags).
    pub name: String,
    pub min: f64,
    pub default: f64,
    pub max: f64,
    /// The font asks apps not to show this axis.
    pub hidden: bool,
}

impl Axis {
    pub fn clamp(&self, v: f64) -> f64 {
        if v.is_finite() { v.clamp(self.min, self.max) } else { self.default }
    }
}

/// A named instance of a variable font ("Semi Bold", "Condensed Light"…): one user value per axis.
#[derive(Clone, Debug, PartialEq)]
pub struct NamedInstance {
    pub name: String,
    pub coords: Vec<f64>,
    /// The instance's PostScript name, when the font gives it one.
    pub postscript: Option<String>,
}

/// Which face a family and style draw in, as a file records it ([`figcraft_doc::FontRecord`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FaceIdentity {
    /// The face's PostScript name, or a variable face's named instance's.
    pub postscript: Option<String>,
    /// The font's version string ("Version 4.001").
    pub version: Option<String>,
}

/// Normalized variation coordinates to draw a glyph with (empty = the font's default instance).
pub type Coords = Arc<[NormalizedCoord]>;

/// Readable names for the registered axes (used when the font doesn't name them).
pub fn axis_label(tag: &str) -> &str {
    match tag {
        "wght" => "Weight",
        "wdth" => "Width",
        "slnt" => "Slant",
        "ital" => "Italic",
        "opsz" => "Optical size",
        other => other,
    }
}

/// One loaded font face.
pub struct Face {
    pub id: u32,
    pub family: String,
    pub style: String,
    /// The face's PostScript name ("HelveticaNeue-Bold").
    pub postscript: Option<String>,
    /// The font's version string ("Version 4.001").
    pub version: Option<String>,
    pub weight: u16,
    pub italic: bool,
    pub bytes: FontBytes,
    pub index: u32,
    /// 0 for a built-in or installed face; else the order it was loaded in with `text.loadFont`
    /// ([`FontDb::add_loaded`]). A loaded face wins over any other of its family and style, the
    /// latest load over earlier ones, and a built-in face over an installed one (#2888,
    /// [`Face::precedence`]).
    pub loaded: u32,
    pub upem: f64,
    /// Ascent and descent in font units, both positive.
    pub ascent: f64,
    pub descent: f64,
    pub line_gap: f64,
    /// How high the font says its tallest glyph reaches, in font units (`head`'s bounds).
    pub top: f64,
    pub cap_height: f64,
    pub x_height: f64,
    pub underline_pos: f64,
    pub underline_thickness: f64,
    pub strike_pos: f64,
    /// Synthesised superscript and subscript (the OS/2 table's values, or the usual ones without
    /// it): the glyph size as a fraction of the em, and the baseline shift up in font units
    /// (negative for a subscript, which sits below).
    pub superscript: (f64, f64),
    pub subscript: (f64, f64),
    pub shaper: harfrust::ShaperData,
    /// OpenType GSUB and GPOS feature tags the face provides (e.g. `smcp`, `kern`), sorted.
    layout_features: Vec<[u8; 4]>,
    /// Variation axes (empty for static fonts) and named instances.
    pub axes: Vec<Axis>,
    pub instances: Vec<NamedInstance>,
    /// The `trak` table's normal track: (size in points, tracking in font units), by size.
    track: Vec<(f64, f64)>,
    /// See [`Face::names_small_o`].
    small_o: OnceLock<bool>,
    charmap: HashMap<u32, u32>,
    outlines: Mutex<HashMap<(u32, Coords), Arc<BezPath>>>,
    advances: Mutex<HashMap<(u32, Coords), f64>>,
    /// Colour glyph tables (see [`crate::color`]): bitmap strikes and/or COLR layers.
    pub(crate) bitmap_strikes: bool,
    pub(crate) colr: bool,
    pub(crate) rasters: Mutex<Rasters>,
    pub(crate) layers: Mutex<HashMap<u32, Option<Arc<Vec<ColorLayer>>>>>,
}

impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Face({} {} #{})", self.family, self.style, self.id)
    }
}

impl Face {
    /// The tracking the font's `trak` table gives text of `size` (pixels per glyph; 0 without a
    /// table): Apple's platform text engine adds it on its own, FigCraft's doesn't.
    pub fn tracking(&self, size: f64) -> f64 {
        let (Some(first), Some(last)) = (self.track.first(), self.track.last()) else { return 0.0 };
        if !size.is_finite() || self.upem <= 0.0 {
            return 0.0;
        }
        let units = if size <= first.0 {
            first.1
        } else if size >= last.0 {
            last.1
        } else {
            self.track
                .windows(2)
                .find_map(|w| match w {
                    [a, b] if size >= a.0 && size <= b.0 && b.0 > a.0 => Some(a.1 + (b.1 - a.1) * (size - a.0) / (b.0 - a.0)),
                    _ => None,
                })
                .unwrap_or(0.0)
        };
        // Between two sizes it goes by whole units, as Apple's engine does.
        units.trunc() * size / self.upem
    }

    pub fn from_bytes(bytes: FontBytes, index: u32, family_override: Option<&str>, style_override: Option<&str>) -> Option<Face> {
        let data = bytes.data();
        let f = skrifa::FontRef::from_index(data, index).ok()?;
        let (family, style) = names(&f);
        let family = family_override.map(str::to_string).or(family)?;
        let style = style_override.map(str::to_string).or(style).unwrap_or_else(|| "Regular".into());
        let m = f.metrics(Size::unscaled(), LocationRef::default());
        let attrs = f.attributes();
        let hb = harfrust::FontRef::from_index(data, index).ok()?;
        let shaper = harfrust::ShaperData::new(&hb);
        let upem = f64::from(m.units_per_em.max(1));
        let ascent = f64::from(m.ascent);
        let descent = -f64::from(m.descent);
        let has_table = |tag: &[u8; 4]| f.data_for_tag(skrifa::Tag::new(tag)).is_some();
        let tags =
            |l: skrifa::raw::tables::layout::FeatureList| l.feature_records().iter().map(|r| r.feature_tag().to_be_bytes()).collect::<Vec<_>>();
        let mut layout_features: Vec<[u8; 4]> = f.gsub().ok().and_then(|g| g.feature_list().ok()).map(tags).unwrap_or_default();
        layout_features.extend(f.gpos().ok().and_then(|g| g.feature_list().ok()).map(tags).unwrap_or_default());
        // The shaper applies an old-style `kern` table under the `kern` feature too.
        if has_table(b"kern") {
            layout_features.push(*b"kern");
        }
        layout_features.sort_unstable();
        layout_features.dedup();
        let charmap: HashMap<u32, u32> = f.charmap().mappings().map(|(c, g)| (c, g.to_u32())).collect();
        let (axes, instances) = variation_info(&f);
        // As the platform's text engine and the shaper: a `trak` table counts only next to a `STAT` one.
        let track = f.data_for_tag(skrifa::Tag::new(b"trak")).filter(|_| has_table(b"STAT")).map(|t| normal_track(t.as_bytes())).unwrap_or_default();
        let bitmap_strikes = has_table(b"sbix") || has_table(b"CBDT") || has_table(b"EBDT");
        let colr = has_table(b"COLR");
        let under = m.underline.map(|d| (f64::from(d.offset), f64::from(d.thickness))).unwrap_or((-upem * 0.1, upem * 0.06));
        let strike = m.strikeout.map(|d| f64::from(d.offset)).unwrap_or(ascent * 0.3);
        // Superscript and subscript sizes and offsets: the OS/2 table's, else the usual 0.65 em,
        // 0.35 em up and 0.14 em down (what common fonts carry); a zero counts as unset, as some
        // fonts leave these fields.
        let os2 = f.os2().ok();
        let script = |size: Option<i16>, offset: Option<i16>, up: bool, usual_offset: f64| -> (f64, f64) {
            let size = size.map(f64::from).filter(|v| *v > 0.0).map_or(0.65, |v| v / upem);
            let offset = offset.map(f64::from).filter(|v| *v != 0.0).unwrap_or(usual_offset * upem);
            (size, if up { offset } else { -offset })
        };
        let superscript = script(os2.as_ref().map(|t| t.y_superscript_y_size()), os2.as_ref().map(|t| t.y_superscript_y_offset()), true, 0.35);
        let subscript = script(os2.as_ref().map(|t| t.y_subscript_y_size()), os2.as_ref().map(|t| t.y_subscript_y_offset()), false, 0.14);
        let weight = {
            let w = attrs.weight.value();
            if w.is_finite() && w > 0.0 { w.round() as u16 } else { figcraft_doc::style_weight(&style) }
        };
        Some(Face {
            id: NEXT_FACE.fetch_add(1, Ordering::Relaxed),
            italic: !matches!(attrs.style, skrifa::attribute::Style::Normal) || style.to_ascii_lowercase().contains("italic"),
            weight,
            postscript: name_string(&f, StringId::POSTSCRIPT_NAME),
            version: name_string(&f, StringId::VERSION_STRING),
            family,
            style,
            index,
            loaded: 0,
            upem,
            ascent,
            descent,
            line_gap: f64::from(m.leading),
            top: m.bounds.map_or(ascent, |b| f64::from(b.y_max)),
            cap_height: m.cap_height.map(f64::from).filter(|v| *v > 0.0).unwrap_or(ascent * 0.72),
            x_height: m.x_height.map(f64::from).filter(|v| *v > 0.0).unwrap_or(ascent * 0.5),
            underline_pos: under.0,
            underline_thickness: under.1.max(upem * 0.02),
            strike_pos: strike,
            superscript,
            subscript,
            shaper,
            layout_features,
            track,
            axes,
            instances,
            small_o: OnceLock::new(),
            charmap,
            bytes,
            outlines: Mutex::new(HashMap::new()),
            advances: Mutex::new(HashMap::new()),
            bitmap_strikes,
            colr,
            rasters: Mutex::new(Rasters::default()),
            layers: Mutex::new(HashMap::new()),
        })
    }

    /// How this face ranks against others of its family and style, higher first: a loaded face
    /// (the latest load first), then a built-in one (static bytes), then an installed one. An
    /// installed version must not silently change bundled metrics on another computer (#2888);
    /// `text.loadFont` can still explicitly choose that version (#2092).
    fn precedence(&self) -> (u32, bool) {
        (self.loaded, matches!(self.bytes, FontBytes::Static(_)))
    }

    /// Whether the face's GSUB or GPOS table has feature `tag` (e.g. `b"smcp"`, `b"kern"`).
    pub fn has_feature(&self, tag: &[u8; 4]) -> bool {
        self.layout_features.binary_search(tag).is_ok()
    }

    /// Whether the font names a glyph `o`: fonts can leave their glyphs' names out (`post` table,
    /// version 3). Fonts with PostScript outlines count as naming theirs.
    pub(crate) fn names_small_o(&self) -> bool {
        *self.small_o.get_or_init(|| {
            let Ok(f) = skrifa::FontRef::from_index(self.bytes.data(), self.index) else { return false };
            let named =
                |g: u32| f.post().ok().and_then(|p| p.glyph_name(skrifa::raw::types::GlyphId16::new(u16::try_from(g).ok()?)).map(|n| n == "o"));
            f.glyf().is_err() || named(self.glyph_for('o')) == Some(true)
        })
    }

    /// The face's GSUB and GPOS feature tags.
    pub fn feature_tags(&self) -> Vec<String> {
        self.layout_features.iter().map(|t| String::from_utf8_lossy(t).into_owned()).collect()
    }

    pub fn has_char(&self, c: char) -> bool {
        self.charmap.get(&(c as u32)).is_some_and(|g| *g != 0)
    }

    /// Whether the face has grapheme cluster `cl`: each of its characters but the joiners and
    /// variation selectors shaping hides.
    pub fn covers(&self, cl: &[char]) -> bool {
        cl.iter()
            .all(|&c| self.has_char(c) || matches!(c, '\u{034F}' | '\u{200C}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}'))
    }

    /// The characters the face has a glyph for, in no particular order.
    pub fn chars(&self) -> impl Iterator<Item = char> + '_ {
        self.charmap.iter().filter(|(_, g)| **g != 0).filter_map(|(c, _)| char::from_u32(*c))
    }

    pub fn glyph_for(&self, c: char) -> u32 {
        self.charmap.get(&(c as u32)).copied().unwrap_or(0)
    }

    pub fn hb(&self) -> Option<harfrust::FontRef<'_>> {
        harfrust::FontRef::from_index(self.bytes.data(), self.index).ok()
    }

    /// Glyph outline in font units, y down, at the default instance.
    pub fn outline(&self, gid: u32) -> Arc<BezPath> {
        self.outline_at(gid, &no_coords())
    }

    /// Glyph outline in font units, y down, at variation `coords`.
    pub fn outline_at(&self, gid: u32, coords: &Coords) -> Arc<BezPath> {
        let key = (gid, coords.clone());
        if let Some(p) = self.outlines.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key) {
            return p.clone();
        }
        let mut pen = FlipPen(BezPath::new());
        if let Ok(f) = skrifa::FontRef::from_index(self.bytes.data(), self.index)
            && let Some(g) = f.outline_glyphs().get(GlyphId::new(gid))
        {
            let _ = g.draw(DrawSettings::unhinted(Size::unscaled(), LocationRef::new(coords)), &mut pen);
        }
        let p = Arc::new(pen.0);
        let mut cache = self.outlines.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if cache.len() > 20_000 {
            cache.clear();
        }
        cache.insert(key, p.clone());
        p
    }

    /// Horizontal advance in font units at the default instance.
    pub fn advance(&self, gid: u32) -> f64 {
        self.advance_at(gid, &no_coords())
    }

    /// What a variable font's shaping rounds off glyph `gid`'s advance at variation `coords`: the
    /// part of its change from the default instance under a font unit. The shaper rounds both points a
    /// glyph's advance lies between, [`Self::advance_at`] (`at`) their distance.
    pub fn advance_fraction(&self, gid: u32, coords: &Coords, at: bool) -> f64 {
        use skrifa::raw::TableProvider;
        let gid = GlyphId::new(gid);
        let Ok(f) = skrifa::FontRef::from_index(self.bytes.data(), self.index) else { return 0.0 };
        if let Ok(hvar) = f.hvar() {
            return hvar.advance_delta(gid, coords).map_or(0.0, |d| d.to_f64() - f64::from(d.to_i32()));
        }
        // Without that table the glyph's own variations move the points its advance lies between.
        let moved = || f.gvar().ok()?.phantom_point_deltas(&f.glyf().ok()?, &f.loca(None).ok()?, coords, gid).ok()?;
        moved().map_or(0.0, |[left, right, ..]| {
            let rounded = if at { (right.x - left.x).to_i32() } else { right.x.to_i32().saturating_sub(left.x.to_i32()) };
            (right.x.to_f64() - left.x.to_f64()) - f64::from(rounded)
        })
    }

    /// Horizontal advance in font units at variation `coords`.
    pub fn advance_at(&self, gid: u32, coords: &Coords) -> f64 {
        let key = (gid, coords.clone());
        if let Some(a) = self.advances.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key) {
            return *a;
        }
        let adv = skrifa::FontRef::from_index(self.bytes.data(), self.index)
            .ok()
            .and_then(|f| f.glyph_metrics(Size::unscaled(), LocationRef::new(coords)).advance_width(GlyphId::new(gid)))
            .map(f64::from)
            .filter(|a| a.is_finite())
            .unwrap_or(self.upem * 0.5);
        let mut cache = self.advances.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if cache.len() > 50_000 {
            cache.clear();
        }
        cache.insert(key, adv);
        adv
    }

    /// Whether the face is a variable font.
    pub fn is_variable(&self) -> bool {
        !self.axes.is_empty()
    }

    pub fn axis(&self, tag: &str) -> Option<&Axis> {
        self.axes.iter().find(|a| a.tag == tag)
    }

    /// The named instance called `style` (case, spaces and hyphens ignored).
    pub fn instance(&self, style: &str) -> Option<&NamedInstance> {
        let want = norm_style(style);
        self.instances.iter().find(|i| norm_style(&i.name) == want)
    }

    /// This face draws `style` as asked: it is that style or a named instance of it, or it has the
    /// weight the name implies (a variable face, within its range) and its slant (an upright
    /// variable face through its `ital` or `slnt` axis, as [`axis_values`](Self::axis_values) sets it).
    pub fn draws_style(&self, style: &str) -> bool {
        if norm_style(&self.style) == norm_style(style) || self.instance(style).is_some() {
            return true;
        }
        let want_w = i32::from(figcraft_doc::style_weight(style));
        let want_i = style.to_ascii_lowercase().contains("italic");
        let w = self.axis("wght").map_or(i32::from(self.weight), |a| a.clamp(f64::from(want_w)).round() as i32);
        let slants = self.axis("ital").is_some_and(|a| a.max >= 1.0) || self.axis("slnt").is_some_and(|a| a.min < 0.0);
        w == want_w && (self.italic == want_i || (want_i && slants))
    }

    /// The user-space axis values `style` asks of this face, one per axis in axis order (empty for
    /// static fonts). Starts from the named instance matching the style name (else the weight and
    /// italic the name implies, with an optical size that follows the font size), then applies the
    /// style's custom values; every value is clamped to its axis.
    pub fn axis_values(&self, style: &figcraft_doc::TextStyle) -> Vec<f64> {
        if self.axes.is_empty() {
            return Vec::new();
        }
        let mut v: Vec<f64> = self.axes.iter().map(|a| a.default).collect();
        if let Some(inst) = self.instance(&style.font_style) {
            for (slot, c) in v.iter_mut().zip(&inst.coords) {
                *slot = *c;
            }
        } else {
            let own_style = norm_style(&self.style) == norm_style(&style.font_style);
            let italic = style.font_style.to_ascii_lowercase().contains("italic") && !self.italic;
            for (slot, a) in v.iter_mut().zip(&self.axes) {
                match a.tag.as_str() {
                    "wght" if !own_style => *slot = f64::from(figcraft_doc::style_weight(&style.font_style)),
                    "ital" if italic => *slot = 1.0,
                    "slnt" if italic => *slot = a.min,
                    "opsz" if style.font_size.is_finite() => *slot = style.font_size,
                    _ => {}
                }
            }
        }
        for (slot, a) in v.iter_mut().zip(&self.axes) {
            if let Some(x) = style.variations.get(&a.tag) {
                *slot = *x;
            }
            *slot = a.clamp(*slot);
        }
        v
    }

    /// Normalized coordinates for user-space `values` (one per axis; empty = default instance).
    pub fn coords(&self, values: &[f64]) -> Coords {
        if self.axes.is_empty() || values.len() != self.axes.len() {
            return no_coords();
        }
        let Ok(f) = skrifa::FontRef::from_index(self.bytes.data(), self.index) else { return no_coords() };
        let settings: Vec<(skrifa::Tag, f32)> = self.axes.iter().zip(values).filter_map(|(a, v)| Some((tag_of(&a.tag)?, *v as f32))).collect();
        let loc = f.axes().location(settings);
        let c = loc.coords();
        if c.iter().all(|x| *x == NormalizedCoord::ZERO) { no_coords() } else { Coords::from(c) }
    }
}

/// The default instance's coordinates.
pub fn no_coords() -> Coords {
    Coords::from([])
}

fn tag_of(s: &str) -> Option<skrifa::Tag> {
    <[u8; 4]>::try_from(s.as_bytes()).ok().map(|b| skrifa::Tag::new(&b))
}

fn norm_style(s: &str) -> String {
    s.to_lowercase().replace([' ', '-', '_'], "")
}

/// A family name without spaces, hyphens and underscores (lower-case already).
fn squash(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_')).collect()
}

/// `s` is only words of a weight or slope (or a weight number): what a legacy family name adds to
/// the typographic one ("Medium", "Semi Bold", "600"). Not widths: a condensed cut is usually a
/// family of its own ("Roboto Condensed"), so a missing one isn't taken for its wider sibling.
fn style_words(s: &str) -> bool {
    const WORDS: [&str; 23] = [
        "thin",
        "hairline",
        "extralight",
        "ultralight",
        "light",
        "book",
        "regular",
        "normal",
        "roman",
        "medium",
        "semibold",
        "demibold",
        "bold",
        "extrabold",
        "ultrabold",
        "black",
        "heavy",
        "italic",
        "oblique",
        "semi",
        "demi",
        "extra",
        "ultra",
    ];
    let mut words = s.split_whitespace().peekable();
    words.peek().is_some()
        && words.all(|w| {
            let w = w.to_lowercase();
            WORDS.contains(&w.as_str()) || w.parse::<u16>().is_ok_and(|n| (1..=1000).contains(&n))
        })
}

/// A style name that says italic.
fn italic_name(s: &str) -> bool {
    s.to_lowercase().contains("italic")
}

/// `f` is `style` by name: its own, or one of its named instances.
fn has_style(f: &Face, style: &str) -> bool {
    norm_style(&f.style) == norm_style(style) || f.instance(style).is_some()
}

/// A style name's weight before its file is read: the usual names, and Hiragino's "W3" (300).
fn pending_weight(style: &str) -> i32 {
    let w = norm_style(style).strip_prefix('w').and_then(|n| n.parse::<i32>().ok()).filter(|n| (0..=9).contains(n));
    w.map_or(i32::from(figcraft_doc::style_weight(style)), |n| n * 100)
}

/// How far a face named `have` is from `style`, judged by name before its file is read: 0 for the
/// same name, else 1 and the difference in weight, and 1000 more when one slants and the other
/// doesn't, as [`FontDb::best`] weighs the faces read (DejaVu Sans names its slanted faces
/// Oblique: a regular run's fallback is Book, not Oblique).
fn style_distance(style: &str) -> impl Fn(&str) -> i32 {
    let slants = |s: &str| italic_name(s) || s.to_lowercase().contains("oblique");
    let (want, want_w, want_slant) = (norm_style(style), pending_weight(style), slants(style));
    move |have: &str| {
        let slant = if slants(have) == want_slant { 0 } else { 1000 };
        if norm_style(have) == want { 0 } else { 1 + (pending_weight(have) - want_w).abs() + slant }
    }
}

/// The axes (user-space ranges) and named instances of a variable font.
fn variation_info(f: &skrifa::FontRef) -> (Vec<Axis>, Vec<NamedInstance>) {
    let all = f.axes();
    let axes: Vec<Axis> = all
        .iter()
        .filter_map(|a| {
            let tag = String::from_utf8(a.tag().to_be_bytes().to_vec()).ok().filter(|t| figcraft_doc::valid_axis_tag(t))?;
            let (min, default, max) = (f64::from(a.min_value()), f64::from(a.default_value()), f64::from(a.max_value()));
            if !(min.is_finite() && default.is_finite() && max.is_finite()) || min > max {
                return None;
            }
            let name = name_string(f, a.name_id()).unwrap_or_else(|| axis_label(&tag).to_string());
            Some(Axis { tag, name, min, default: default.clamp(min, max), max, hidden: a.is_hidden() })
        })
        .collect();
    // A dropped axis would misalign instance coordinates: expose no variations then.
    if axes.len() != all.len() {
        return (Vec::new(), Vec::new());
    }
    let mut instances: Vec<NamedInstance> = Vec::new();
    for inst in f.named_instances().iter().take(512) {
        let Some(name) = name_string(f, inst.subfamily_name_id()) else { continue };
        let coords: Vec<f64> = inst.user_coords().map(f64::from).collect();
        if coords.len() != axes.len() || coords.iter().any(|c| !c.is_finite()) || instances.iter().any(|i| norm_style(&i.name) == norm_style(&name)) {
            continue;
        }
        let postscript = inst.postscript_name_id().and_then(|id| name_string(f, id));
        instances.push(NamedInstance { name, coords, postscript });
    }
    (axes, instances)
}

struct FlipPen(BezPath);

impl OutlinePen for FlipPen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to((f64::from(x), -f64::from(y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to((f64::from(x), -f64::from(y)));
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.0.quad_to((f64::from(cx0), -f64::from(cy0)), (f64::from(x), -f64::from(y)));
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.curve_to((f64::from(cx0), -f64::from(cy0)), (f64::from(cx1), -f64::from(cy1)), (f64::from(x), -f64::from(y)));
    }
    fn close(&mut self) {
        self.0.close_path();
    }
}

fn name_string(f: &skrifa::FontRef, id: StringId) -> Option<String> {
    let s: String = f.localized_strings(id).english_or_first()?.chars().collect();
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// The normal (0) horizontal track of a `trak` table: (size, tracking in font units) by size. Empty
/// when the table is missing, damaged or has no normal track. A short size or value array invalidates
/// the entire track.
fn normal_track(t: &[u8]) -> Vec<(f64, f64)> {
    let u16_at = |o: usize| t.get(o..o.checked_add(2)?).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let i16_at = |o: usize| t.get(o..o.checked_add(2)?).map(|b| i16::from_be_bytes([b[0], b[1]]));
    let fixed_at = |o: usize| t.get(o..o.checked_add(4)?).map(|b| f64::from(i32::from_be_bytes([b[0], b[1], b[2], b[3]])) / 65536.0);
    let Some(horiz) = u16_at(6).map(usize::from).filter(|o| *o > 0) else { return Vec::new() };
    let (Some(tracks), Some(sizes)) = (u16_at(horiz).map(usize::from), u16_at(horiz + 2).map(usize::from)) else { return Vec::new() };
    let Some(size_table) = t.get(horiz + 4..horiz + 8).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize) else { return Vec::new() };
    let sizes = sizes.min(256);
    for k in 0..tracks.min(64) {
        let entry = horiz + 8 + k * 8;
        if fixed_at(entry) != Some(0.0) {
            continue;
        }
        let Some(values) = u16_at(entry + 6).map(usize::from) else { return Vec::new() };
        let out: Vec<(f64, f64)> = (0..sizes)
            .filter_map(|i| Some((fixed_at(size_table.checked_add(i.checked_mul(4)?)?)?, f64::from(i16_at(values.checked_add(i * 2)?)?))))
            .filter(|(s, _)| s.is_finite())
            .collect();
        return if out.len() == sizes && out.windows(2).all(|w| w[0].0 < w[1].0) { out } else { Vec::new() };
    }
    Vec::new()
}

/// (family, style) preferring the typographic names.
fn names(f: &skrifa::FontRef) -> (Option<String>, Option<String>) {
    let family = name_string(f, StringId::TYPOGRAPHIC_FAMILY_NAME).or_else(|| name_string(f, StringId::FAMILY_NAME));
    let style = name_string(f, StringId::TYPOGRAPHIC_SUBFAMILY_NAME).or_else(|| name_string(f, StringId::SUBFAMILY_NAME));
    (family, style)
}

/// Families tried, in order, for characters a text's own font lacks. Every script face craft-fonts
/// can embed (Noto Sans Arabic, Thai, Lao, Hebrew, the Indic faces, Georgian) is here after the Latin faces,
/// so a web build that embeds one (`FIGCRAFT_EMBED_SCRIPTS`, #1902) draws that script in an Inter
/// document: the browser has no other fonts. The symbol fonts come last: Apple Symbols (macOS),
/// Segoe UI Symbol (Windows) and the Noto symbol and math fonts (Linux), for signs such as ⌖ and ⤒
/// that no text face has. Last is SF Pro (installed, else the macOS system font it names): Apple's
/// symbols are private-use characters (U+100000 on) that a face such as SF Compact may lack (#3567).
const FALLBACK_FAMILIES: [&str; 43] = [
    "Inter",
    "Helvetica Neue",
    "Arial",
    "Segoe UI",
    "DejaVu Sans",
    "Noto Sans",
    "BIZ UDPGothic",
    "Noto Sans JP",
    "Hiragino Sans",
    "PingFang SC",
    "Hiragino Sans GB",
    "Heiti SC",
    "Noto Sans CJK SC",
    "Microsoft YaHei",
    "Apple SD Gothic Neo",
    "Malgun Gothic",
    "Noto Sans CJK KR",
    "Noto Sans KR",
    "Noto Sans Arabic",
    "Noto Sans Thai",
    "Noto Sans Thai UI",
    "Leelawadee UI",
    "Thonburi",
    "Tahoma",
    "Noto Sans Lao",
    "Noto Sans Hebrew",
    "Noto Sans Devanagari",
    "Noto Sans Bengali",
    "Noto Sans Gurmukhi",
    "Noto Sans Gujarati",
    "Noto Sans Oriya",
    "Noto Sans Tamil",
    "Noto Sans Telugu",
    "Noto Sans Kannada",
    "Noto Sans Malayalam",
    "Noto Sans Georgian",
    "Apple Symbols",
    "Segoe UI Symbol",
    "Noto Sans Symbols",
    "Noto Sans Symbols 2",
    "Noto Sans Symbols2",
    "Noto Sans Math",
    "SF Pro",
];

/// A system font file entry not yet loaded.
#[derive(Clone, Debug)]
struct Pending {
    path: std::path::PathBuf,
    index: u32,
    style: String,
    /// The face's PostScript name.
    postscript: Option<String>,
    /// A font the browser named ([`LocalFont`]), by its number there: its bytes are asked for
    /// ([`take_wanted_local_fonts`]) when text uses it, not read from `path`.
    local: Option<usize>,
    /// The face has variation axes (an `fvar` table); unknown, so false, for a browser font.
    variable: bool,
}

/// A font installed on this computer that the browser named (Local Font Access, the web build):
/// known by name until text uses it, then its bytes are asked for ([`take_wanted_local_fonts`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalFont {
    /// Its number for the browser layer, which keeps the font's handle.
    pub id: usize,
    pub family: String,
    pub style: String,
    pub postscript: String,
}

#[derive(Default)]
pub struct FontDb {
    faces: Vec<Arc<Face>>,
    /// Lower-case family → (display family, face indices).
    families: BTreeMap<String, (String, Vec<usize>)>,
    /// System faces known by name but not loaded (lower-case family → entries).
    pending: BTreeMap<String, (String, Vec<Pending>)>,
    /// System faces read from disk (file, face index), so a rescan only offers new ones.
    loaded_files: std::collections::BTreeSet<(std::path::PathBuf, u32)>,
    /// Font files added as bytes (hash and length → families), so loading one again adds nothing.
    loaded_bytes: std::collections::HashMap<(u64, usize), Vec<String>>,
    /// Loads so far ([`Face::loaded`]).
    load_seq: u32,
    system_scanned: bool,
    /// Browser fonts text asked for and not yet taken by the browser layer.
    wanted: Vec<usize>,
    /// Browser fonts asked for whose bytes haven't come.
    asked: std::collections::BTreeSet<usize>,
    /// Bumped whenever families may have come or gone, so `names` is made again.
    generation: u64,
    /// Name lookups worked out as of a generation ([`key`](Self::key), [`resolve`](Self::resolve)).
    names: std::sync::Mutex<Names>,
    /// [`fallbacks_for`](Self::fallbacks_for)'s answers as of a generation.
    fallback_lists: FallbackLists,
    /// Font files read, by path: the faces of one file that several families name (Noto Sans CJK SC
    /// and KR are faces of the same collections) share its bytes.
    files: HashMap<std::path::PathBuf, std::sync::Weak<Vec<u8>>>,
    /// The user's stand-ins for missing families, by squashed lower-case family
    /// ([`set_stand_in`](Self::set_stand_in)), tried before the built-in ones ([`stand_ins`]).
    user_stand_ins: BTreeMap<String, StandIn>,
    /// Why entries of [`STAND_INS_ENV`] were ignored.
    stand_in_notes: Vec<String>,
}

/// The environment variable that sets stand-ins for missing families, read once when the font
/// database starts: `Missing Family=Installed A,Installed B;Other=Installed C` (each missing family
/// with the installed families to draw it with, best first).
pub const STAND_INS_ENV: &str = "FIGCRAFT_FONT_STAND_INS";
/// The most missing families given stand-ins.
pub const MAX_STAND_INS: usize = 256;
/// The most families one missing family names to draw with.
pub const MAX_STAND_IN_FAMILIES: usize = 16;
/// The longest family name taken, in characters.
const MAX_FAMILY_NAME: usize = 256;

/// The user's stand-ins for one missing family: its text draws in the first of `uses` that is
/// installed, ahead of the built-in stand-ins and the default face. Only what draws changes: the
/// family stays missing and the text keeps naming it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StandIn {
    /// The missing family, as the user spelt it (trimmed).
    pub family: String,
    /// Families to draw it with, best first (trimmed, each once).
    pub uses: Vec<String>,
    /// Set by [`STAND_INS_ENV`] (else by a command).
    pub from_env: bool,
}

/// `name` trimmed, if it can name a family: not empty, not too long, no control characters.
fn family_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a family name is empty".into());
    }
    if name.chars().count() > MAX_FAMILY_NAME {
        return Err(format!("a family name is longer than {MAX_FAMILY_NAME} characters"));
    }
    if name.chars().any(char::is_control) {
        return Err(format!("{:?} has control characters", name));
    }
    Ok(name.to_string())
}

/// The key a user's stand-in is kept under: the family in lower case, without spaces, hyphens and
/// underscores, so "SF Pro" and "sf-pro" are one entry, as they are one family when text draws.
pub fn stand_in_key(family: &str) -> String {
    squash(&family.trim().to_lowercase())
}

/// The entries of a [`STAND_INS_ENV`] value: (missing family, families to draw it with), and why
/// the parts that aren't `Family=A,B` were ignored. Names aren't checked here, empty ones are kept
/// so that [`FontDb::set_stand_in`] refuses them with a note.
pub fn parse_stand_ins(text: &str) -> (Vec<(String, Vec<String>)>, Vec<String>) {
    let mut entries = Vec::new();
    let mut notes = Vec::new();
    for part in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        match part.split_once('=') {
            Some((family, uses)) => entries.push((family.trim().to_string(), uses.split(',').map(|u| u.trim().to_string()).collect())),
            None => notes
                .push(format!("{STAND_INS_ENV}: {:?} isn't `Missing Family=Installed Family,…`, ignored", part.chars().take(64).collect::<String>())),
        }
    }
    (entries, notes)
}

/// [`FontDb::fallbacks_for`]'s faces by the style asked for, for the families known in one
/// generation: every text shaped asks for them, and they change only when fonts do.
#[derive(Default)]
struct FallbackLists {
    generation: u64,
    by_style: HashMap<String, Vec<Arc<Face>>>,
}

/// The most styles whose fallback faces are kept (a file naming more starts the list again).
const MAX_FALLBACK_STYLES: usize = 64;
/// Most faces loaded from one font collection given as bytes (the largest real collections,
/// the CJK ones, hold a few dozen).
const MAX_COLLECTION_FACES: u32 = 64;

/// [`FontDb::key`]'s and [`FontDb::resolve`]'s answers for the families known in one generation.
#[derive(Default)]
struct Names {
    generation: u64,
    /// Each family's key by its squashed name (none yet: not made since the generation began).
    squashed: Option<std::collections::HashMap<String, String>>,
    /// (family, style) asked for ? (key, style) to draw with; at most [`MAX_RESOLVED`].
    resolved: std::collections::HashMap<(String, String), (String, String)>,
}

/// The most name lookups kept (a file naming more starts the list again).
const MAX_RESOLVED: usize = 4096;

/// What a later walk of the font folders found ([`rescan_system_fonts`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rescan {
    /// Families that were unknown before.
    pub added: Vec<String>,
    /// Every family that gained faces: the new ones and those with styles installed since.
    pub changed: Vec<String>,
}

static DB: OnceLock<RwLock<FontDb>> = OnceLock::new();
/// Set by [`scan_system_fonts_on_demand`].
static ON_DEMAND: AtomicBool = AtomicBool::new(false);
/// Set by [`opt_out_of_system_fonts`].
static OPTED_OUT: AtomicBool = AtomicBool::new(false);
/// Done once per process: concurrent callers wait for the one scan.
static SCANNED: OnceLock<()> = OnceLock::new();
/// Directory walks done (at most one).
#[cfg(not(target_arch = "wasm32"))]
static SCANS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The process-wide font database (embedded fonts loaded on first use; system fonts indexed first
/// when [`scan_system_fonts_on_demand`] was called).
pub fn db() -> &'static RwLock<FontDb> {
    if ON_DEMAND.load(Ordering::Relaxed) {
        scan_system_fonts();
    }
    raw_db()
}

/// Initialize and return the shared database, loading valid embedded faces exactly once.
fn raw_db() -> &'static RwLock<FontDb> {
    DB.get_or_init(|| {
        let mut db = FontDb::default();
        for f in CRAFT_FONTS.iter() {
            if let Some(face) = Face::from_bytes(FontBytes::Static(f.bytes), 0, Some(f.family), Some(f.style)) {
                db.add(face);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(v) = std::env::var_os(STAND_INS_ENV) {
            db.load_stand_ins(&v.to_string_lossy());
        }
        RwLock::new(db)
    })
}

impl FontDb {
    pub fn add(&mut self, face: Face) -> Arc<Face> {
        self.generation += 1;
        let key = face.family.to_lowercase();
        let display = face.family.clone();
        let face = Arc::new(face);
        self.faces.push(face.clone());
        let idx = self.faces.len() - 1;
        self.families.entry(key).or_insert_with(|| (display, Vec::new())).1.push(idx);
        face
    }

    /// [`add`](Self::add) a face loaded explicitly (`text.loadFont`): it wins over the other faces
    /// of its family and style, and over those loaded before it.
    pub fn add_loaded(&mut self, mut face: Face) -> Arc<Face> {
        self.load_seq += 1;
        face.loaded = self.load_seq;
        self.add(face)
    }

    /// Add font file bytes (all faces of a collection). Returns the faces added.
    pub fn add_bytes(&mut self, bytes: Vec<u8>) -> Vec<Arc<Face>> {
        self.add_bytes_with(bytes, false)
    }

    fn add_bytes_with(&mut self, bytes: Vec<u8>, loaded: bool) -> Vec<Arc<Face>> {
        let shared = Arc::new(bytes);
        let count = match FileRef::new(shared.as_slice()) {
            // A collection's header may name any number of faces, each a few bytes pointing at
            // the same tables, and every face keeps its own character map: at most
            // [`MAX_COLLECTION_FACES`] of them are loaded.
            Ok(FileRef::Collection(c)) => c.len().min(MAX_COLLECTION_FACES),
            Ok(FileRef::Font(_)) => 1,
            Err(_) => 0,
        };
        (0..count)
            .filter_map(|i| Face::from_bytes(FontBytes::Shared(shared.clone()), i, None, None))
            .map(|f| if loaded { self.add_loaded(f) } else { self.add(f) })
            .collect()
    }

    /// The family and style of the face whose PostScript name is `ps` (ignoring case), loaded or
    /// only scanned.
    pub fn postscript_face(&self, ps: &str) -> Option<(String, String)> {
        let is = |p: &Option<String>| p.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(ps));
        if let Some(f) = self.faces.iter().find(|f| is(&f.postscript)) {
            return Some((f.family.clone(), f.style.clone()));
        }
        self.pending.values().find_map(|(display, entries)| entries.iter().find(|e| is(&e.postscript)).map(|e| (display.clone(), e.style.clone())))
    }

    /// Family display names, sorted (loaded and known system families).
    pub fn families(&self) -> Vec<String> {
        let mut v: Vec<String> = self.families.values().map(|(d, _)| d.clone()).collect();
        for (k, (d, _)) in &self.pending {
            if !self.families.contains_key(k) {
                v.push(d.clone());
            }
        }
        v.sort_by_key(|a| a.to_lowercase());
        v.dedup();
        v
    }

    /// The [`families`](Self::families) with a variable face, read or only scanned.
    pub fn variable_families(&self) -> Vec<String> {
        self.families_where(|faces, pending| faces.iter().any(|f| f.is_variable()) || pending.iter().any(|e| e.variable))
    }

    /// Some fonts the browser named aren't read yet, so whether they are variable isn't known
    /// ([`variable_families`](Self::variable_families) leaves them out until text uses them).
    pub fn has_unread_browser_fonts(&self) -> bool {
        self.pending.values().any(|(_, v)| v.iter().any(|e| e.local.is_some()))
    }

    /// The [`families`](Self::families) with a face installed on this computer or loaded from a
    /// file, not only faces the app embeds.
    pub fn installed_families(&self) -> Vec<String> {
        self.families_where(|faces, pending| !pending.is_empty() || faces.iter().any(|f| matches!(f.bytes, FontBytes::Shared(_))))
    }

    /// The [`families`](Self::families) `keep` keeps, given each one's faces read and those waiting.
    fn families_where(&self, keep: impl Fn(&[&Arc<Face>], &[Pending]) -> bool) -> Vec<String> {
        let mut v = self.families();
        v.retain(|family| {
            let key = family.to_lowercase();
            let idx = self.families.get(&key).map(|(_, idx)| idx.as_slice()).unwrap_or_default();
            let faces: Vec<&Arc<Face>> = idx.iter().filter_map(|i| self.faces.get(*i)).collect();
            let pending = self.pending.get(&key).map(|(_, v)| v.as_slice()).unwrap_or_default();
            keep(&faces, pending)
        });
        v
    }

    /// Style names of a family, by weight then italic.
    pub fn styles(&mut self, family: &str) -> Vec<String> {
        self.style_weights(family).into_iter().map(|(name, _)| name).collect()
    }

    /// [`styles`](Self::styles) with the weight each is listed by: the face's own (Segoe UI
    /// Semilight is 350), a named instance's `wght`, or for a face not read yet its name's.
    pub fn style_weights(&mut self, family: &str) -> Vec<(String, u16)> {
        self.load_family(family, None);
        let key = self.key(family);
        // (weight, italic, order in the font, name): named instances keep the font's order.
        let mut v: Vec<(u16, bool, usize, String)> =
            self.waiting_local(&key).map(|e| (pending_weight(&e.style).clamp(1, 1000) as u16, italic_name(&e.style), 0, e.style.clone())).collect();
        let idx = self.families.get(&key).map(|(_, idx)| idx.as_slice()).unwrap_or_default();
        for f in idx.iter().filter_map(|i| self.faces.get(*i)) {
            if f.instances.is_empty() {
                v.push((f.weight, f.italic, 0, f.style.clone()));
                continue;
            }
            // A variable font offers its named instances as styles.
            let wght = f.axes.iter().position(|a| a.tag == "wght");
            for (k, inst) in f.instances.iter().enumerate() {
                let w = wght.and_then(|i| inst.coords.get(i)).map(|w| w.round().clamp(1.0, 1000.0) as u16).unwrap_or(f.weight);
                v.push((w, f.italic || italic_name(&inst.name), k, inst.name.clone()));
            }
        }
        // A family installed as one family per weight offers those weights too, upright and italic
        // as that family's faces are ("Foo Bold" with Regular and Italic faces: Bold and Bold
        // Italic, the names `resolve` finds them by). A face read gives its own weight, one not
        // read the name's; the families aren't read for this.
        for (k, style) in self.split_families(&key) {
            let named = pending_weight(&style).clamp(1, 1000) as u16;
            let italic = italic_name(&style);
            let read = self.families.get(&k).map(|(_, idx)| idx.as_slice()).unwrap_or_default().iter().filter_map(|i| self.faces.get(*i));
            let unread = self.pending.get(&k).into_iter().flat_map(|(_, entries)| entries).map(|e| (named, italic_name(&e.style)));
            let faces: Vec<(u16, bool)> = read.map(|f| (f.weight, f.italic)).chain(unread).collect();
            if faces.is_empty() {
                v.push((named, italic, 0, style));
                continue;
            }
            for (w, slanted) in faces {
                let name = if slanted && !italic { format!("{style} Italic") } else { style.clone() };
                v.push((w, slanted || italic, 0, name));
            }
        }
        v.sort();
        let mut seen = std::collections::HashSet::new();
        v.retain(|x| seen.insert(norm_style(&x.3)));
        v.into_iter().map(|x| (x.3, x.0)).collect()
    }

    /// The key `family` is known under: itself in any case; for a name designs use for Apple's
    /// system font (SF Pro, SF UI Text, …) the system font when no font of that name is installed;
    /// else a family spelled the same but for spaces, hyphens and underscores ("SFPro", "Font
    /// Awesome"). Unknown: `family` in lower case.
    pub fn key(&self, family: &str) -> String {
        let k = family.trim().to_lowercase();
        if self.known(&k) {
            return k;
        }
        if let Some(target) = apple_alias(&k).filter(|t| self.known(t)) {
            return target.to_string();
        }
        let mut names = self.names();
        let squashed = names.squashed.get_or_insert_with(|| {
            let mut map = std::collections::HashMap::new();
            for key in self.families.keys().chain(self.pending.keys()) {
                map.entry(squash(key)).or_insert_with(|| key.clone());
            }
            map
        });
        squashed.get(&squash(&k)).cloned().unwrap_or(k)
    }

    /// The name lookups of this generation (those of an earlier one are dropped).
    fn names(&self) -> std::sync::MutexGuard<'_, Names> {
        let mut names = self.names.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if names.generation != self.generation {
            *names = Names { generation: self.generation, ..Names::default() };
        }
        names
    }

    fn known(&self, key: &str) -> bool {
        self.families.contains_key(key) || self.pending.contains_key(key)
    }

    /// Family `family` is installed: by that name ([`key`](Self::key)), or under the other way
    /// its fonts name it ([`resolve`](Self::resolve)).
    pub fn has_family(&self, family: &str) -> bool {
        let k = self.key(family);
        self.known(&k) || self.split_request(family, "Regular").is_some() || !self.split_families(&k).is_empty()
    }

    /// The family key and style to draw `family` + `style` with. Fonts name a family two ways: by
    /// its typographic name ("Economia", style "Medium") and, for apps that only know four styles
    /// a family, by a legacy name per weight ("Economia Medium", style "Regular"); fonts without
    /// typographic names are installed under the legacy ones only. A design may use either, so
    /// either finds the other: a family named with style words finds the family without them,
    /// and a style the family lacks finds the family named with it. Else `family`'s key as is.
    pub fn resolve(&self, family: &str, style: &str) -> (String, String) {
        let asked = (family.to_string(), style.to_string());
        if let Some(found) = self.names().resolved.get(&asked) {
            return found.clone();
        }
        let found = self.resolve_now(family, style);
        let mut names = self.names();
        if names.resolved.len() >= MAX_RESOLVED {
            names.resolved.clear();
        }
        names.resolved.insert(asked, found.clone());
        found
    }

    fn resolve_now(&self, family: &str, style: &str) -> (String, String) {
        let k = self.key(family);
        // Most families have no family named after them and a weight: nothing more to look at.
        if self.known(&k) && (!self.has_weight_families(&k) || self.style_known(&k, style)) {
            return (k, style.to_string());
        }
        if let Some(found) = self.weight_family(&k, style) {
            return found;
        }
        if self.known(&k) {
            return (k, style.to_string());
        }
        self.split_request(family, style).unwrap_or((k, style.to_string()))
    }

    /// Some family is named `key` and then more words ("economia medium" for "economia").
    fn has_weight_families(&self, key: &str) -> bool {
        let prefix = format!("{key} ");
        let after = |k: Option<&String>| k.is_some_and(|k| k.starts_with(&prefix));
        after(self.families.range(prefix.clone()..).next().map(|(k, _)| k)) || after(self.pending.range(prefix.clone()..).next().map(|(k, _)| k))
    }

    /// Family `key` has a face (or an indexed one) named `style`.
    fn style_known(&self, key: &str, style: &str) -> bool {
        let faces = self.families.get(key).map(|(_, idx)| idx.as_slice()).unwrap_or_default();
        faces.iter().filter_map(|i| self.faces.get(*i)).any(|f| has_style(f, style))
            || self.pending.get(key).is_some_and(|(_, entries)| entries.iter().any(|e| norm_style(&e.style) == norm_style(style)))
    }

    /// The legacy family for `style` of family `key` ("economia medium" for Medium; for Medium
    /// Italic, "economia medium italic", else "economia medium" Italic).
    fn weight_family(&self, key: &str, style: &str) -> Option<(String, String)> {
        let upright: Vec<&str> = style.split_whitespace().filter(|w| !matches!(w.to_lowercase().as_str(), "italic" | "oblique")).collect();
        if upright.is_empty() || !style_words(&upright.join(" ")) || norm_style(&upright.join("")) == "regular" {
            return None;
        }
        let whole = self.key(&format!("{key} {style}"));
        if self.known(&whole) {
            return Some((whole, "Regular".into()));
        }
        let weight = self.key(&format!("{key} {}", upright.join(" ")));
        self.known(&weight).then(|| (weight, if italic_name(style) { "Italic" } else { "Regular" }.into()))
    }

    /// `family` named with style words ("Economia Medium") when only the family without them is
    /// known: that family, with those words for its style (and `style` after them unless it is
    /// Regular).
    fn split_request(&self, family: &str, style: &str) -> Option<(String, String)> {
        let words: Vec<&str> = family.split_whitespace().collect();
        (1..words.len()).rev().find_map(|i| {
            let (base, rest) = (words[..i].join(" "), words[i..].join(" "));
            let k = self.key(&base);
            (style_words(&rest) && self.known(&k)).then(|| {
                let style = match norm_style(style).as_str() {
                    "" | "regular" | "normal" => rest,
                    _ => format!("{rest} {style}"),
                };
                (k, style)
            })
        })
    }

    /// Known families named `key` and then style words ("economia medium" for "economia"): with
    /// those words as the family's display name spells them ("Medium").
    fn split_families(&self, key: &str) -> Vec<(String, String)> {
        let prefix = format!("{key} ");
        let mut out: Vec<(String, String)> = Vec::new();
        let after = |k: &&String| k.starts_with(&prefix);
        let families = self.families.range(prefix.clone()..).map(|(k, (d, _))| (k, d)).take_while(|(k, _)| after(k));
        let pending = self.pending.range(prefix.clone()..).map(|(k, (d, _))| (k, d)).take_while(|(k, _)| after(k));
        for (k, display) in families.chain(pending) {
            let rest = display.chars().skip(prefix.chars().count()).collect::<String>();
            if style_words(&rest) && !out.iter().any(|(o, _)| o == k) {
                out.push((k.clone(), rest.trim().to_string()));
            }
        }
        out
    }

    /// Read a system family's faces from disk; with `only`, just the face nearest that style (the
    /// rest stay pending).
    fn load_family(&mut self, family: &str, only: Option<&str>) {
        let key = self.key(family);
        match only {
            None => {
                if let Some((display, entries)) = self.pending.remove(&key) {
                    self.read_faces(&key, &display, entries, false);
                }
            }
            Some(style) => {
                let cost = style_distance(style);
                let nearest = self.pending.get(&key).and_then(|(_, v)| v.iter().enumerate().min_by_key(|(_, e)| cost(&e.style)).map(|(i, _)| i));
                if let Some(i) = nearest {
                    self.read_pending(&key, i);
                }
            }
        }
    }

    /// Read pending face `i` of family `key` (the rest stay pending; a browser font is asked for).
    fn read_pending(&mut self, key: &str, i: usize) {
        let Some((display, pending)) = self.pending.get_mut(key) else { return };
        if i >= pending.len() {
            return;
        }
        let (display, one) = (display.clone(), pending.remove(i));
        if pending.is_empty() {
            self.pending.remove(key);
        }
        self.read_faces(key, &display, vec![one], true);
    }

    /// Read `entries`, taken from family `key`'s pending ones, under the family name the scan gave
    /// them (`display`: a hidden family's public name). The browser's go back to wait, and with
    /// `ask` are asked for ([`keep_local`](Self::keep_local)).
    fn read_faces(&mut self, key: &str, display: &str, entries: Vec<Pending>, ask: bool) {
        self.generation += 1;
        let entries = self.keep_local(key, display, entries, ask);
        for e in entries {
            let Some(bytes) = self.file_bytes(&e.path) else { continue };
            if let Some(face) = Face::from_bytes(FontBytes::Shared(bytes), e.index, Some(display), Some(&e.style)) {
                self.add(face);
                self.loaded_files.insert((e.path, e.index));
            }
        }
    }

    /// Font file `path`'s bytes: those its faces read already hold while the file keeps their
    /// length, else read now (a CJK collection is 15–20 MB, and several families name its faces).
    fn file_bytes(&mut self, path: &std::path::Path) -> Option<Arc<Vec<u8>>> {
        if let Some(bytes) = self.files.get(path).and_then(std::sync::Weak::upgrade)
            && std::fs::metadata(path).is_ok_and(|m| u64::try_from(bytes.len()).is_ok_and(|n| n == m.len()))
        {
            return Some(bytes);
        }
        let bytes = Arc::new(std::fs::read(path).ok()?);
        self.files.insert(path.to_path_buf(), Arc::downgrade(&bytes));
        Some(bytes)
    }

    /// The best face for `family` + `style` (exact style name, else nearest weight/italic).
    pub fn find(&mut self, family: &str, style: &str) -> Option<Arc<Face>> {
        let (family, style) = self.resolve(family, style);
        let (family, style) = (family.as_str(), style.as_str());
        self.load_family(family, None);
        // A font the browser named is read one style at a time. Keep discovering its installed
        // styles even when a face already has that style; precedence decides which face draws.
        let key = self.key(family);
        let installed = self.waiting_local(&key).any(|e| norm_style(&e.style) == norm_style(style));
        if installed || (self.waiting_local(&key).next().is_some() && !self.best(family, style).is_some_and(|f| has_style(&f, style))) {
            self.load_family(family, Some(style));
        }
        self.best(family, style)
    }

    /// [`find`](Self::find), but a system family not loaded yet reads only its face nearest
    /// `style`: a fallback for missing characters needs one face, not every file of a CJK family
    /// (10–20 MB each). The family's other faces load when it is used by name.
    pub fn find_one(&mut self, family: &str, style: &str) -> Option<Arc<Face>> {
        let (family, style) = self.resolve(family, style);
        let (family, style) = (family.as_str(), style.as_str());
        if !self.families.contains_key(&self.key(family)) {
            self.load_family(family, Some(style));
        }
        self.best(family, style)
    }

    /// The loaded face of `family` nearest `style`.
    fn best(&self, family: &str, style: &str) -> Option<Arc<Face>> {
        let (_, idx) = self.families.get(&self.key(family))?;
        let mut faces: Vec<&Arc<Face>> = idx.iter().filter_map(|i| self.faces.get(*i)).collect();
        // The face that ranks first comes first ([`Face::precedence`]): of faces as near, the
        // first wins, and a style by name, its own or a named instance's, beats a nearer weight.
        faces.sort_by_key(|f| std::cmp::Reverse(f.precedence()));
        let want = norm_style(style);
        if let Some(f) =
            faces.iter().filter(|f| has_style(f, style)).min_by_key(|f| (std::cmp::Reverse(f.precedence()), norm_style(&f.style) != want))
        {
            return Some((*f).clone());
        }
        let want_w = i32::from(figcraft_doc::style_weight(style));
        let want_i = style.to_lowercase().contains("italic");
        // A variable face covers its whole weight range, and an italic or slant axis can slant it.
        let cost = |f: &Arc<Face>| {
            let w = f.axis("wght").map(|a| a.clamp(f64::from(want_w)).round() as i32).unwrap_or(i32::from(f.weight));
            let slants = f.axis("ital").is_some() || f.axis("slnt").is_some_and(|a| a.min < 0.0);
            let style_cost = if f.italic == want_i {
                0
            } else if want_i && slants {
                500
            } else {
                1000
            };
            (w - want_w).abs() + style_cost
        };
        faces.into_iter().min_by_key(|f| cost(f)).cloned()
    }

    /// Which face draws `family` + `style` when this database has that very style, the face's own
    /// or a variable face's named instance; `None` when it has only a near style or none.
    pub fn identity(&mut self, family: &str, style: &str) -> Option<FaceIdentity> {
        let (family, style) = self.resolve(family, style);
        let f = self.find(&family, &style)?;
        let postscript = if norm_style(&f.style) == norm_style(&style) { f.postscript.clone() } else { f.instance(&style)?.postscript.clone() };
        Some(FaceIdentity { postscript, version: f.version.clone() })
    }

    /// The face to draw `family` + `style` with: the family's own, else for a well-known family
    /// that isn't installed a close stand-in in the same style ([`stand_ins`]), else the default.
    pub fn find_or_stand_in(&mut self, family: &str, style: &str) -> Option<Arc<Face>> {
        self.find(family, style).or_else(|| self.stand_in(family, style))
    }

    /// The face that draws `family` + `style` when the family isn't installed: the first installed
    /// family the user named for it ([`set_stand_in`](Self::set_stand_in)), else a close stand-in in
    /// the same style ([`stand_ins`]), else the default family's face nearest that style.
    pub fn stand_in(&mut self, family: &str, style: &str) -> Option<Arc<Face>> {
        let key = family.trim().to_lowercase();
        let user = self.user_stand_ins.get(&squash(&key)).map(|s| s.uses.clone()).unwrap_or_default();
        user.iter()
            .map(String::as_str)
            .chain(stand_ins(&key).iter().copied())
            .find_map(|f| self.find(f, style))
            .or_else(|| self.default_face_in(style))
    }

    /// Draw missing `family` with the first installed one of `uses` (best first), ahead of the
    /// built-in stand-ins, replacing what was set for it. The names are trimmed and each kept once;
    /// whether they are installed isn't checked (one that isn't is passed over when text draws).
    /// Refused, with the reason, for an empty, overlong or control-character name, no family to
    /// draw with, `family` itself among them, or more than [`MAX_STAND_IN_FAMILIES`] of them or
    /// [`MAX_STAND_INS`] missing families.
    pub fn set_stand_in(&mut self, family: &str, uses: &[String]) -> Result<StandIn, String> {
        self.put_stand_in(family, uses, false)
    }

    fn put_stand_in(&mut self, family: &str, uses: &[String], from_env: bool) -> Result<StandIn, String> {
        let family = family_name(family)?;
        let key = stand_in_key(&family);
        let mut list: Vec<String> = Vec::new();
        for u in uses {
            let u = family_name(u)?;
            if stand_in_key(&u) == key {
                return Err(format!("{family:?} can't stand in for itself"));
            }
            if !list.iter().any(|l| stand_in_key(l) == stand_in_key(&u)) {
                list.push(u);
            }
        }
        if list.is_empty() {
            return Err(format!("name at least one family to draw {family:?} with"));
        }
        if list.len() > MAX_STAND_IN_FAMILIES {
            return Err(format!("at most {MAX_STAND_IN_FAMILIES} families can stand in for one"));
        }
        if !self.user_stand_ins.contains_key(&key) && self.user_stand_ins.len() >= MAX_STAND_INS {
            return Err(format!("at most {MAX_STAND_INS} families can have stand-ins"));
        }
        let entry = StandIn { family, uses: list, from_env };
        self.user_stand_ins.insert(key, entry.clone());
        Ok(entry)
    }

    /// Take [`STAND_INS_ENV`]'s value ([`parse_stand_ins`]): each valid entry is set, the others
    /// are ignored with a note ([`stand_in_notes`](Self::stand_in_notes)).
    pub fn load_stand_ins(&mut self, text: &str) {
        let (entries, mut notes) = parse_stand_ins(text);
        for (family, uses) in entries {
            if let Err(why) = self.put_stand_in(&family, &uses, true) {
                notes.push(format!("{STAND_INS_ENV}: {why}, ignored"));
            }
        }
        self.stand_in_notes.extend(notes);
    }

    /// Drop the user's stand-ins for `family`: it draws in the built-in stand-in again. What was set.
    pub fn clear_stand_in(&mut self, family: &str) -> Option<StandIn> {
        self.user_stand_ins.remove(&stand_in_key(family))
    }

    /// Drop all the user's stand-ins. What was set.
    pub fn clear_stand_ins(&mut self) -> Vec<StandIn> {
        std::mem::take(&mut self.user_stand_ins).into_values().collect()
    }

    /// The user's stand-ins, by family.
    pub fn user_stand_ins(&self) -> Vec<StandIn> {
        self.user_stand_ins.values().cloned().collect()
    }

    /// The user's stand-in for `family` (any spelling), if one is set.
    pub fn user_stand_in(&self, family: &str) -> Option<StandIn> {
        self.user_stand_ins.get(&stand_in_key(family)).cloned()
    }

    /// Put back what [`user_stand_in`](Self::user_stand_in) returned for `family` (to take back a
    /// change that didn't go through): that entry as it was, or none.
    pub fn restore_stand_in(&mut self, family: &str, was: Option<StandIn>) {
        let key = stand_in_key(family);
        match was {
            Some(entry) => self.user_stand_ins.insert(key, entry),
            None => self.user_stand_ins.remove(&key),
        };
    }

    /// Why entries of [`STAND_INS_ENV`] were ignored.
    pub fn stand_in_notes(&self) -> &[String] {
        &self.stand_in_notes
    }

    /// For each entry of [`STAND_INS_ENV`] none of whose families is installed (yet: the entry is
    /// kept, so one installed later draws), a note that the built-in stand-in or default draws it.
    /// Ask once the installed fonts are indexed.
    pub fn unavailable_stand_in_notes(&self) -> Vec<String> {
        self.user_stand_ins
            .values()
            .filter(|s| s.from_env && !s.uses.iter().any(|u| self.has_family(u)))
            .map(|s| {
                format!(
                    "{STAND_INS_ENV}: none of {:?} for {:?} is installed, so the built-in stand-in or the default face draws it",
                    s.uses, s.family
                )
            })
            .collect()
    }

    /// The family of the face that draws `family` + `style` when the family isn't installed
    /// ([`stand_in`](Self::stand_in)), so the user can be told what they see; `None` with no face
    /// at all. Styles of one family can come from different families: a weight installed as a
    /// family of its own ("Roboto Medium") stands in for that weight only.
    pub fn stand_in_family(&mut self, family: &str, style: &str) -> Option<String> {
        self.stand_in(family, style).map(|f| f.family.clone())
    }

    /// The default face (Inter Regular if embedded, else any system sans).
    pub fn default_face(&mut self) -> Option<Arc<Face>> {
        self.default_face_in("Regular")
    }

    /// The first default family's face nearest `style`, so a missing family set in Bold draws bold
    /// (#3447).
    fn default_face_in(&mut self, style: &str) -> Option<Arc<Face>> {
        for fam in ["Inter", "Helvetica Neue", "Helvetica", "Arial", "Segoe UI", "Roboto", "DejaVu Sans", "Liberation Sans", "Noto Sans"] {
            if let Some(f) = self.find(fam, style) {
                return Some(f);
            }
        }
        // None of those: the first font read, in its face nearest `style`.
        let first = self.faces.first()?;
        self.best(&first.family, style).or_else(|| Some(first.clone()))
    }

    /// Faces to try for characters the primary face lacks.
    pub fn fallbacks(&mut self) -> Vec<Arc<Face>> {
        self.fallbacks_for("Regular")
    }

    /// [`fallbacks`](Self::fallbacks), each family's face nearest `style`, so the characters a
    /// bold run takes from a fallback font (Hangul in Inter Bold) come out bold too. Worked out
    /// once per style until fonts change: every text shaped asks.
    pub fn fallbacks_for(&mut self, style: &str) -> Vec<Arc<Face>> {
        if self.fallback_lists.generation == self.generation
            && let Some(faces) = self.fallback_lists.by_style.get(style)
        {
            return faces.clone();
        }
        let faces: Vec<Arc<Face>> = FALLBACK_FAMILIES.iter().filter_map(|fam| self.fallback_face(fam, style)).collect();
        // Reading a face starts a generation: the lists are kept as of the one after it.
        let lists = &mut self.fallback_lists;
        if lists.generation != self.generation || lists.by_style.len() >= MAX_FALLBACK_STYLES {
            *lists = FallbackLists { generation: self.generation, by_style: HashMap::new() };
        }
        lists.by_style.insert(style.to_string(), faces.clone());
        faces
    }

    /// The face of fallback family `family` nearest `style`. A fallback draws the few characters a
    /// run's own font lacks, so it reads one face per style asked for rather than every file of
    /// the family (Noto Sans CJK is seven files of 16–20 MB, Hiragino Sans ten): a face not read
    /// yet is read only when its style is nearer than every face read already. Used by name, the
    /// family reads its other faces too ([`find`](Self::find)).
    fn fallback_face(&mut self, family: &str, style: &str) -> Option<Arc<Face>> {
        let (family, style) = self.resolve(family, style);
        let key = self.key(&family);
        // A file that can't be read leaves the family without that face: the next nearest is tried
        // (each turn reads or asks for one face at most once).
        let waiting = self.pending.get(&key).map_or(0, |(_, v)| v.len());
        for _ in 0..waiting {
            let Some(i) = self.nearer_pending(&key, &style) else { break };
            self.read_pending(&key, i);
        }
        self.best(&family, &style)
    }

    /// The face of family `key` not read yet whose style name is nearer `style` than those of the
    /// faces read already (by name, as [`load_family`](Self::load_family) picks one). None while
    /// the nearest is a browser font asked for already: it is on its way.
    fn nearer_pending(&self, key: &str, style: &str) -> Option<usize> {
        let cost = style_distance(style);
        let read = self.families.get(key).map(|(_, idx)| idx.as_slice()).unwrap_or_default();
        let nearest_read = read.iter().filter_map(|i| self.faces.get(*i)).map(|f| if has_style(f, style) { 0 } else { cost(&f.style) }).min();
        let asked = |e: &Pending| e.local.is_some_and(|id| self.asked.contains(&id));
        let (_, pending) = self.pending.get(key)?;
        // Of two as near, the one asked for already.
        let (i, nearest, on_its_way) = pending.iter().enumerate().map(|(i, e)| (i, cost(&e.style), asked(e))).min_by_key(|(_, c, a)| (*c, !*a))?;
        (!on_its_way && nearest_read.is_none_or(|r| nearest < r)).then_some(i)
    }

    /// Colour emoji faces, for characters no other fallback covers. Kept out of
    /// [`fallbacks`](Self::fallbacks) because the files are large (Apple Color Emoji is ~180 MB)
    /// and only texts that actually show emoji need them; each family reads one face.
    pub fn emoji_fallbacks(&mut self) -> Vec<Arc<Face>> {
        let mut out = Vec::new();
        for fam in EMOJI_FAMILIES {
            if let Some(f) = self.find_one(fam, "Regular") {
                out.push(f);
            }
        }
        out
    }

    pub fn face_count(&self) -> usize {
        self.faces.len()
    }

    /// Of `entries` (taken from a family's pending ones), those to read from disk: the browser's
    /// go back to wait (under `display`), and with `ask` are asked for ([`take_wanted_local_fonts`]).
    fn keep_local(&mut self, key: &str, display: &str, entries: Vec<Pending>, ask: bool) -> Vec<Pending> {
        self.generation += 1;
        let (local, files): (Vec<Pending>, Vec<Pending>) = entries.into_iter().partition(|e| e.local.is_some());
        if local.is_empty() {
            return files;
        }
        for id in local.iter().filter_map(|e| e.local).filter(|_| ask) {
            if self.asked.insert(id) {
                self.wanted.push(id);
            }
        }
        self.pending.entry(key.to_string()).or_insert_with(|| (display.to_string(), Vec::new())).1.extend(local);
        files
    }

    /// The browser fonts of family `key` not read yet.
    fn waiting_local(&self, key: &str) -> impl Iterator<Item = &Pending> {
        self.pending.get(key).into_iter().flat_map(|(_, v)| v).filter(|e| e.local.is_some())
    }

    /// `family` is known only by the names the browser gave its fonts: no face of it is read.
    pub fn local_only(&self, family: &str) -> bool {
        let key = self.key(family);
        !self.families.contains_key(&key) && self.waiting_local(&key).next().is_some()
    }

    /// Offer the fonts the browser named: they join the families by name (a family the app has
    /// keeps its faces, and the installed ones wait beside them). The families that were unknown.
    pub fn add_local(&mut self, fonts: Vec<LocalFont>) -> Vec<String> {
        self.generation += 1;
        let before: std::collections::BTreeSet<String> = self.families().into_iter().collect();
        let mut found: BTreeMap<String, (String, Vec<Pending>)> = BTreeMap::new();
        for f in fonts.into_iter().filter(|f| !f.family.trim().is_empty()) {
            let family = f.family.trim().to_string();
            let e = Pending {
                path: std::path::PathBuf::new(),
                index: 0,
                style: f.style,
                postscript: Some(f.postscript).filter(|p| !p.is_empty()),
                local: Some(f.id),
                variable: false,
            };
            found.entry(family.to_lowercase()).or_insert_with(|| (family, Vec::new())).1.push(e);
        }
        self.merge_scan(found);
        self.families().into_iter().filter(|f| !before.contains(f)).collect()
    }

    /// The bytes of browser font `id` came (empty: it couldn't be read): its face joins the family
    /// under the name and style it was offered with. The family, or `None` when they aren't a font
    /// (it is dropped then) or nothing waits for them.
    pub fn load_local(&mut self, id: usize, bytes: Vec<u8>) -> Option<String> {
        self.asked.remove(&id);
        let (key, i) = self.pending.iter().find_map(|(k, (_, v))| v.iter().position(|e| e.local == Some(id)).map(|i| (k.clone(), i)))?;
        self.generation += 1;
        let (display, entries) = self.pending.get_mut(&key)?;
        let (display, e) = (display.clone(), entries.remove(i));
        if entries.is_empty() {
            self.pending.remove(&key);
        }
        // In a collection, the face with its PostScript name.
        let index = faces_in(&bytes).into_iter().find(|f| f.3.is_some() && f.3 == e.postscript).map_or(0, |f| f.0);
        let face = Face::from_bytes(FontBytes::Shared(Arc::new(bytes)), index, Some(&display), Some(&e.style))?;
        self.add(face);
        Some(display)
    }

    /// Offer the families of a later walk of the font folders: new families become pending, a
    /// family not loaded yet takes the walk's files, and a loaded family keeps its faces and gets
    /// the files it hasn't read (styles installed since) as pending, read when it is next used.
    fn merge_rescan(&mut self, found: BTreeMap<String, (String, Vec<Pending>)>) -> Rescan {
        self.generation += 1;
        let mut out = Rescan::default();
        for (k, (display, entries)) in found {
            if self.families.contains_key(&k) {
                let waiting = self.pending.get(&k).map(|(_, v)| v.clone()).unwrap_or_default();
                let new: Vec<Pending> = entries
                    .into_iter()
                    .filter(|e| {
                        !self.loaded_files.contains(&(e.path.clone(), e.index)) && !waiting.iter().any(|w| w.path == e.path && w.index == e.index)
                    })
                    .collect();
                if !new.is_empty() {
                    out.changed.push(display.clone());
                    self.pending.entry(k).or_insert_with(|| (display, Vec::new())).1.extend(new);
                }
                continue;
            }
            if !self.pending.contains_key(&k) {
                out.added.push(display.clone());
            }
            out.changed.push(display.clone());
            self.pending.insert(k, (display, entries));
        }
        out
    }

    /// Index the system font directories (desktop only): family names are read now, faces loaded
    /// when first used. Safe to call more than once.
    pub fn scan_system(&mut self) {
        if self.system_scanned {
            return;
        }
        self.system_scanned = true;
        let mut found = BTreeMap::new();
        scan_installed_fonts(&mut found);
        self.merge_scan(found);
    }

    /// Offer the families of the first walk of the font folders. A family already embedded keeps
    /// its faces, and the installed ones wait beside them: the styles it lacks (#1246: release
    /// builds embed Poppins Regular, Italic and Bold, so an installed Poppins SemiBold went unseen)
    /// and those it has. Colliding installed faces remain available, but embedded metrics win
    /// unless another version is explicitly loaded (#2888, #2092).
    fn merge_scan(&mut self, found: BTreeMap<String, (String, Vec<Pending>)>) {
        self.generation += 1;
        for (k, entry) in found {
            self.pending.entry(k).or_insert(entry);
        }
    }
}

/// The folders this platform keeps installed and activated fonts in, walked by the font scan.
fn system_font_dirs() -> Vec<std::path::PathBuf> {
    #[allow(unused_mut)]
    let mut v: Vec<std::path::PathBuf> = Vec::new();
    #[cfg(target_os = "macos")]
    {
        // Subfolders (`Supplemental`) are walked too.
        v.push("/System/Library/Fonts".into());
        v.push("/Library/Fonts".into());
        if let Some(h) = std::env::var_os("HOME") {
            let h = std::path::PathBuf::from(h);
            v.push(h.join("Library/Fonts"));
            // Adobe Fonts activates its fonts from here (hidden files named by number), without
            // installing them into a font folder.
            v.push(h.join("Library/Application Support/Adobe/CoreSync/plugins/livetype"));
        }
        // Fonts the system downloads (PingFang and other CJK faces on current versions) live in
        // its asset store; `Assets` is the older versions' store.
        for store in ["/System/Library/AssetsV2", "/System/Library/Assets"] {
            v.extend(font_asset_dirs(std::path::Path::new(store)));
        }
    }
    #[cfg(target_os = "windows")]
    {
        let windir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
        v.push(windir.join("Fonts"));
        if let Some(l) = std::env::var_os("LOCALAPPDATA") {
            v.push(std::path::PathBuf::from(l).join("Microsoft\\Windows\\Fonts"));
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        // The standard folders, the user's (`~/.fonts`, `$XDG_DATA_HOME/fonts`), `$XDG_DATA_DIRS`
        // and those fontconfig names (NixOS and Guix keep fonts only there).
        v.extend(craft_font_catalog::font_dirs(&craft_font_catalog::FontEnv::from_process()));
    }
    // Fonts any Craft app downloaded into the suite's font store (a download being installed is a
    // `.part` file, which the walk skips).
    #[cfg(not(target_arch = "wasm32"))]
    v.extend(craft_font_catalog::font_store_dir(&craft_font_catalog::FontEnv::from_process()));
    // Fontconfig usually lists folders already here (`/usr/share/fonts`): walk each once.
    let mut seen = std::collections::HashSet::new();
    v.retain(|d| seen.insert(d.clone()));
    v
}

/// The font folders (`com_apple_MobileAsset_Font*`, each holding `<id>.asset/AssetData/*.ttc`) in
/// the macOS asset store `store`: only these are walked, not the store's voices, dictionaries and
/// models.
#[cfg(any(target_os = "macos", test))]
fn font_asset_dirs(store: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Ok(rd) = std::fs::read_dir(store) else { return Vec::new() };
    rd.flatten().filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with("com_apple_MobileAsset_Font"))).map(|e| e.path()).collect()
}

/// Adds the faces of every font file under `dir` (up to six folders deep) to `out`, keyed by
/// lowercased family: files named `.ttf`, `.otf`, `.ttc` or `.otc`, and files without an extension
/// that start with a font signature.
fn scan_dir(dir: &std::path::Path, depth: usize, out: &mut BTreeMap<String, (String, Vec<Pending>)>) {
    if depth > 6 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        // The listing's own metadata (free on Windows); a symlink's target needs a lookup.
        let meta = match entry.file_type() {
            Ok(t) if !t.is_symlink() => entry.metadata(),
            _ => std::fs::metadata(&path),
        };
        let Ok(meta) = meta else { continue };
        if meta.is_dir() {
            scan_dir(&path, depth + 1, out);
            continue;
        }
        index_font_file(&path, &meta, out);
    }
}

fn index_font_file(path: &std::path::Path, meta: &std::fs::Metadata, out: &mut BTreeMap<String, (String, Vec<Pending>)>) {
    // Font-like names can also belong to pipes or devices; opening a pipe can block.
    // `meta` follows symlinks, so links to regular font files remain supported.
    if !meta.is_file() {
        return;
    }
    let ext = path.extension().and_then(std::ffi::OsStr::to_str).map(str::to_ascii_lowercase).unwrap_or_default();
    if !(matches!(ext.as_str(), "ttf" | "otf" | "ttc" | "otc") || (path.extension().is_none() && starts_like_a_font(path))) {
        return;
    }
    // Very large files are indexed all the same (Apple Color Emoji is ~180 MB and is where the
    // system's colour emoji live): `index_bytes` reads headers and name tables out of a zeroed
    // buffer, so only those parts are ever touched.
    if meta.len() > MAX_FONT_FILE {
        return;
    }
    let Some(bytes) = usize::try_from(meta.len()).ok().and_then(|l| index_bytes(path, l)) else { return };
    for (index, family, style, postscript, variable) in faces_in(&bytes) {
        out.entry(family.to_lowercase()).or_insert_with(|| (family.clone(), Vec::new())).1.push(Pending {
            path: path.to_path_buf(),
            index,
            style,
            postscript,
            local: None,
            variable,
        });
    }
}

fn scan_installed_fonts(out: &mut BTreeMap<String, (String, Vec<Pending>)>) {
    let dirs = system_font_dirs();
    for dir in &dirs {
        scan_dir(dir, 0, out);
    }
    for path in files_outside_dirs(font_manager_files(), &dirs) {
        if let Ok(meta) = std::fs::metadata(&path) {
            index_font_file(&path, &meta, out);
        }
    }
}

/// A file without an extension is a font when it starts with a font signature (font services such
/// as Adobe Fonts keep their fonts in files named by number).
fn starts_like_a_font(path: &std::path::Path) -> bool {
    use std::io::Read;
    let mut magic = [0u8; 4];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut magic)).is_ok() && matches!(&magic, &[0, 1, 0, 0] | b"OTTO" | b"true" | b"ttcf")
}

fn files_outside_dirs(files: Vec<std::path::PathBuf>, dirs: &[std::path::PathBuf]) -> std::collections::BTreeSet<std::path::PathBuf> {
    files.into_iter().filter(|file| file.is_absolute() && !dirs.iter().any(|dir| file.starts_with(dir))).collect()
}

#[cfg(target_os = "macos")]
fn font_manager_files() -> Vec<std::path::PathBuf> {
    std::panic::catch_unwind(|| {
        objc2::rc::autoreleasepool(|_| {
            core_text::font_collection::create_for_all_families()
                .get_descriptors()
                .map(|descriptors| descriptors.iter().filter_map(|descriptor| descriptor.font_path()).collect())
                .unwrap_or_default()
        })
    })
    .unwrap_or_default()
}

#[cfg(not(target_os = "macos"))]
fn font_manager_files() -> Vec<std::path::PathBuf> {
    Vec::new()
}

/// The largest font file read (CJK collections run to ~120 MB, Apple Color Emoji ~180 MB).
pub const MAX_FONT_FILE: u64 = 256 * 1024 * 1024;

/// The parts of a font file the scan reads: headers, table directories and `name` tables, at their
/// offsets in a zeroed buffer of the file's length (reading whole files was most of the scan).
fn index_bytes(path: &std::path::Path, len: usize) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = vec![0u8; len];
    let mut fill = |buf: &mut Vec<u8>, at: usize, n: usize| -> Option<()> {
        let dst = buf.get_mut(at..at.checked_add(n)?)?;
        file.seek(SeekFrom::Start(u64::try_from(at).ok()?)).ok()?;
        file.read_exact(dst).ok()
    };
    let be = |b: &[u8], at: usize, n: usize| b.get(at..at.checked_add(n)?).map(|s| s.iter().fold(0usize, |v, x| v << 8 | usize::from(*x)));
    fill(&mut buf, 0, 12)?;
    let fonts: Vec<usize> = if buf.get(..4) == Some(b"ttcf") {
        let n = be(&buf, 8, 4)?.min(64);
        fill(&mut buf, 12, 4 * n)?;
        (0..n).filter_map(|i| be(&buf, 12 + 4 * i, 4)).collect()
    } else {
        vec![0]
    };
    'faces: for at in fonts {
        let Some(tables) = fill(&mut buf, at, 12).and_then(|()| be(&buf, at.checked_add(4)?, 2)) else { continue };
        let Some(dir) = at.checked_add(12) else { continue };
        if fill(&mut buf, dir, 16 * tables).is_none() {
            continue;
        }
        for t in 0..tables {
            let Some(rec) = dir.checked_add(16 * t) else { continue 'faces };
            let (Some(tag_end), Some(off_at), Some(len_at)) = (rec.checked_add(4), rec.checked_add(8), rec.checked_add(12)) else { continue 'faces };
            if buf.get(rec..tag_end) == Some(b"name")
                && let (Some(off), Some(n)) = (be(&buf, off_at, 4), be(&buf, len_at, 4))
            {
                let _ = fill(&mut buf, off, n);
            }
        }
    }
    Some(buf)
}

/// (index, family, style, PostScript name) of each face in a font file: outline fonts and colour fonts (Apple Color
/// Emoji draws most emoji from `sbix`, Noto Color Emoji has no outlines at all).
fn faces_in(bytes: &[u8]) -> Vec<(u32, String, String, Option<String>, bool)> {
    let count = match FileRef::new(bytes) {
        Ok(FileRef::Collection(c)) => c.len(),
        Ok(FileRef::Font(_)) => 1,
        Err(_) => 0,
    };
    (0..count.min(64))
        .filter_map(|i| {
            let f = skrifa::FontRef::from_index(bytes, i).ok()?;
            [b"glyf", b"CFF ", b"CFF2", b"sbix", b"CBDT", b"EBDT", b"COLR"]
                .iter()
                .any(|t| f.data_for_tag(skrifa::Tag::new(t)).is_some())
                .then_some(())?;
            let (family, style) = names(&f);
            let family = public_family(&family?)?;
            let variable = f.data_for_tag(skrifa::Tag::new(b"fvar")).is_some();
            Some((i, family, style.unwrap_or_else(|| "Regular".into()), name_string(&f, StringId::POSTSCRIPT_NAME), variable))
        })
        .collect()
}

/// The name a font's family is offered under: its own, a public name for Apple's hidden system
/// families that designs use (`.SF Compact` → SF Compact), none for other hidden (`.`) families.
fn public_family(family: &str) -> Option<String> {
    let Some(hidden) = family.strip_prefix('.') else { return Some(family.to_string()) };
    match hidden {
        "SF Compact" | "SF Compact Rounded" => Some(hidden.to_string()),
        "SF NS Rounded" => Some("SF Pro Rounded".into()),
        // Apple's serif, also published as a download; macOS installs it as `.New York`.
        "New York" => Some(hidden.to_string()),
        _ => None,
    }
}

/// The family Apple's system fonts are installed under, for the names designs use for them
/// (lowercase): SF Pro and SF UI are the variable `SFNS.ttf` ("System Font"), its text and display
/// cuts its optical sizes, as are the names CSS gives the system font (`system-ui`,
/// `-apple-system`, `BlinkMacSystemFont`, `.AppleSystemUIFont`).
pub fn apple_alias(key: &str) -> Option<&'static str> {
    Some(match key.trim_start_matches('.') {
        "sf pro" | "sf pro text" | "sf pro display" | "sf ui text" | "sf ui display" | "sf ns" | "sf ns text" | "sf ns display" | "san francisco"
        | "system-ui" | "-apple-system" | "blinkmacsystemfont" | "applesystemuifont" => "system font",
        "sf compact text" | "sf compact display" => "sf compact",
        _ => return None,
    })
}

/// Installed families of similar design and width to draw a well-known UI family with when it
/// isn't installed (`key` lowercase), best first (#1237): the platform UI and code families that
/// designs use most and other systems lack, and CJK families ([`cjk_stand_ins`]). Text still names
/// the family it asked for, which stays reported as missing.
fn stand_ins(key: &str) -> &'static [&'static str] {
    const MONO: &[&str] = &["Cascadia Mono", "Consolas", "SF Mono", "Menlo", "DejaVu Sans Mono", "Liberation Mono", "Courier New"];
    let key = key.trim_start_matches('.');
    if ["sf mono", "menlo", "monaco"].iter().any(|m| key.starts_with(m)) {
        MONO
    } else if key.starts_with("sf pro") || key.starts_with("sf compact") || apple_alias(key).is_some() {
        &["Inter", "Pretendard"]
    } else if key.starts_with("google sans") {
        &["Roboto", "Inter"]
    } else if key.starts_with("euclid") {
        &["DM Sans", "Inter"]
    } else {
        cjk_stand_ins(key)
    }
}

/// Installed sans families of the same language as a missing CJK family (#1223), told by the
/// region tag its name ends with (Noto Sans SC, Source Han Sans TW) or its own name. Without one,
/// the default Latin face drew the Latin letters and each ideograph came from the first fallback
/// font with it, a Japanese design for a Chinese text.
fn cjk_stand_ins(key: &str) -> &'static [&'static str] {
    const SC: &[&str] = &[
        "Noto Sans SC",
        "Noto Sans CJK SC",
        "Source Han Sans SC",
        "Source Han Sans CN",
        "PingFang SC",
        "Microsoft YaHei",
        "Hiragino Sans GB",
        "Heiti SC",
    ];
    const TC: &[&str] =
        &["Noto Sans TC", "Noto Sans CJK TC", "Source Han Sans TC", "Source Han Sans TW", "PingFang TC", "Microsoft JhengHei", "Heiti TC"];
    const HK: &[&str] = &[
        "Noto Sans HK",
        "Noto Sans CJK HK",
        "Source Han Sans HK",
        "PingFang HK",
        "Noto Sans TC",
        "Noto Sans CJK TC",
        "PingFang TC",
        "Microsoft JhengHei",
    ];
    const JP: &[&str] = &[
        "Noto Sans JP",
        "Noto Sans CJK JP",
        "Source Han Sans JP",
        "Hiragino Sans",
        "Hiragino Kaku Gothic ProN",
        "Yu Gothic",
        "Meiryo",
        "BIZ UDPGothic",
    ];
    const KR: &[&str] = &["Noto Sans KR", "Noto Sans CJK KR", "Source Han Sans KR", "Apple SD Gothic Neo", "Malgun Gothic"];
    match key.rsplit(' ').next().unwrap_or_default() {
        "sc" | "cn" | "gb" | "yahei" | "dengxian" | "simhei" | "simsun" => SC,
        "tc" | "tw" | "jhenghei" | "mingliu" | "pmingliu" => TC,
        "hk" => HK,
        "jp" | "meiryo" => JP,
        "kr" => KR,
        _ => &[],
    }
}

/// Convenience: find a face with the global db.
/// The family and style of the installed face whose PostScript name is `ps`.
pub fn postscript_face(ps: &str) -> Option<(String, String)> {
    if ps.is_empty() {
        return None;
    }
    db().read().unwrap_or_else(std::sync::PoisonError::into_inner).postscript_face(ps)
}

/// The system colour emoji families, in the order they are tried (macOS, Windows, Linux).
pub const EMOJI_FAMILIES: [&str; 3] = ["Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji"];

pub fn find_face(family: &str, style: &str) -> Option<Arc<Face>> {
    let mut db = db().write().unwrap_or_else(std::sync::PoisonError::into_inner);
    db.find_or_stand_in(family, style)
}

/// [`FontDb::identity`] with the global db.
pub fn face_identity(family: &str, style: &str) -> Option<FaceIdentity> {
    db().write().unwrap_or_else(std::sync::PoisonError::into_inner).identity(family, style)
}

/// [`FontDb::stand_in_family`] with the global db: the family missing `family` + `style` draws in.
pub fn stand_in_family(family: &str, style: &str) -> Option<String> {
    db().write().unwrap_or_else(std::sync::PoisonError::into_inner).stand_in_family(family, style)
}

/// [`FontDb::set_stand_in`] with the global db; text is laid out again in what now draws.
pub fn set_stand_in(family: &str, uses: &[String]) -> Result<StandIn, String> {
    let set = db().write().unwrap_or_else(std::sync::PoisonError::into_inner).set_stand_in(family, uses)?;
    crate::clear_layout_cache();
    Ok(set)
}

/// [`FontDb::clear_stand_in`] with the global db (`None`: every one, [`FontDb::clear_stand_ins`]);
/// text is laid out again when one was set. What was set.
pub fn clear_stand_ins(family: Option<&str>) -> Vec<StandIn> {
    let mut db = db().write().unwrap_or_else(std::sync::PoisonError::into_inner);
    let cleared = match family {
        Some(f) => db.clear_stand_in(f).into_iter().collect(),
        None => db.clear_stand_ins(),
    };
    drop(db);
    if !cleared.is_empty() {
        crate::clear_layout_cache();
    }
    cleared
}

/// The global db's user stand-ins ([`FontDb::user_stand_ins`]) and why entries of
/// [`STAND_INS_ENV`] were ignored, or (once the installed fonts are indexed) name no installed
/// family.
pub fn user_stand_ins() -> (Vec<StandIn>, Vec<String>) {
    let known = installed_fonts_known();
    let db = db().read().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut notes = db.stand_in_notes().to_vec();
    if known {
        notes.extend(db.unavailable_stand_in_notes());
    }
    (db.user_stand_ins(), notes)
}

/// [`FontDb::user_stand_in`] with the global db.
pub fn user_stand_in(family: &str) -> Option<StandIn> {
    db().read().unwrap_or_else(std::sync::PoisonError::into_inner).user_stand_in(family)
}

/// [`FontDb::restore_stand_in`] with the global db; text is laid out again in what now draws.
pub fn restore_stand_in(family: &str, was: Option<StandIn>) {
    db().write().unwrap_or_else(std::sync::PoisonError::into_inner).restore_stand_in(family, was);
    crate::clear_layout_cache();
}

/// All family names known to the global db.
pub fn family_names() -> Vec<String> {
    db().read().unwrap_or_else(std::sync::PoisonError::into_inner).families()
}

/// [`FontDb::variable_families`] of the global db.
pub fn variable_families() -> Vec<String> {
    db().read().unwrap_or_else(std::sync::PoisonError::into_inner).variable_families()
}

/// [`FontDb::has_unread_browser_fonts`] of the global db.
pub fn has_unread_browser_fonts() -> bool {
    db().read().unwrap_or_else(std::sync::PoisonError::into_inner).has_unread_browser_fonts()
}

/// [`FontDb::installed_families`] of the global db.
pub fn installed_families() -> Vec<String> {
    db().read().unwrap_or_else(std::sync::PoisonError::into_inner).installed_families()
}

/// The global db has `family` (embedded, loaded or indexed; any case).
pub fn has_family(family: &str) -> bool {
    db().read().unwrap_or_else(std::sync::PoisonError::into_inner).has_family(family)
}

/// Style names of a family in the global db.
pub fn family_styles(family: &str) -> Vec<String> {
    db().write().unwrap_or_else(std::sync::PoisonError::into_inner).styles(family)
}

/// [`family_styles`] with the weight each is listed by (see [`FontDb::style_weights`]).
pub fn family_style_weights(family: &str) -> Vec<(String, u16)> {
    db().write().unwrap_or_else(std::sync::PoisonError::into_inner).style_weights(family)
}

/// Scan system fonts into the global db (desktop; a no-op on the web, or with
/// `FIGCRAFT_NO_SYSTEM_FONTS` set). Runs once per process: a concurrent caller waits for that scan.
/// The directory walk runs without holding the database lock; results are merged in one short write.
pub fn scan_system_fonts() {
    SCANNED.get_or_init(|| {
        #[cfg(not(target_arch = "wasm32"))]
        if !system_fonts_opted_out() {
            SCANS.fetch_add(1, Ordering::Relaxed);
            let mut found: BTreeMap<String, (String, Vec<Pending>)> = BTreeMap::new();
            scan_installed_fonts(&mut found);
            let mut w = raw_db().write().unwrap_or_else(std::sync::PoisonError::into_inner);
            w.system_scanned = true;
            w.merge_scan(found);
            drop(w);
            crate::clear_layout_cache();
        }
    });
}

/// Walk the system font folders again, for fonts installed while the app runs (the first scan is
/// once per process): the families that were unknown before, and every family that gained faces.
/// Before the first scan this is that scan; a no-op on the web or with `FIGCRAFT_NO_SYSTEM_FONTS`.
pub fn rescan_system_fonts() -> Rescan {
    #[cfg(not(target_arch = "wasm32"))]
    if !system_fonts_opted_out() {
        if SCANNED.get().is_none() {
            let before: std::collections::BTreeSet<String> =
                raw_db().read().unwrap_or_else(std::sync::PoisonError::into_inner).families().into_iter().collect();
            scan_system_fonts();
            let added: Vec<String> = family_names().into_iter().filter(|f| !before.contains(f)).collect();
            return Rescan { changed: added.clone(), added };
        }
        let mut found: BTreeMap<String, (String, Vec<Pending>)> = BTreeMap::new();
        scan_installed_fonts(&mut found);
        let rescan = raw_db().write().unwrap_or_else(std::sync::PoisonError::into_inner).merge_rescan(found);
        if !rescan.changed.is_empty() {
            crate::clear_layout_cache();
        }
        return rescan;
    }
    Rescan::default()
}

/// Load font file bytes (every face of a collection) into the global db, for a font that isn't
/// installed. Returns the families of its faces (none: not a font file); the same file again
/// returns them without adding its faces twice.
pub fn load_font_bytes(bytes: Vec<u8>) -> Vec<String> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    let key = (h.finish(), bytes.len());
    let mut db = db().write().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(families) = db.loaded_bytes.get(&key) {
        return families.clone();
    }
    let faces = db.add_bytes_with(bytes, true);
    let mut families: Vec<String> = faces.iter().map(|f| f.family.clone()).collect();
    families.dedup();
    if !families.is_empty() {
        db.loaded_bytes.insert(key, families.clone());
        drop(db);
        crate::clear_layout_cache();
    }
    families
}

/// Offer the fonts installed on this computer that the browser named ([`LocalFont`]): they join
/// the font list by name, and their bytes are asked for ([`take_wanted_local_fonts`]) when text
/// uses them. The families that were unknown.
pub fn add_local_fonts(fonts: Vec<LocalFont>) -> Vec<String> {
    let added = db().write().unwrap_or_else(std::sync::PoisonError::into_inner).add_local(fonts);
    // Text that fell back while its family was unknown is laid out again (and asks for it).
    crate::clear_layout_cache();
    added
}

/// The browser fonts text asked for since the last call, each once ([`load_local_font`] takes
/// their bytes).
pub fn take_wanted_local_fonts() -> Vec<usize> {
    std::mem::take(&mut db().write().unwrap_or_else(std::sync::PoisonError::into_inner).wanted)
}

/// Browser font `id`'s bytes (empty: they couldn't be read, and it is dropped): the family its
/// face joined, if they were a font.
pub fn load_local_font(id: usize, bytes: Vec<u8>) -> Option<String> {
    let family = db().write().unwrap_or_else(std::sync::PoisonError::into_inner).load_local(id, bytes);
    if family.is_some() {
        crate::clear_layout_cache();
    }
    family
}

/// `family` is known only by the names the browser gave its fonts (none read yet).
pub fn local_only(family: &str) -> bool {
    db().read().unwrap_or_else(std::sync::PoisonError::into_inner).local_only(family)
}

/// `FIGCRAFT_NO_SYSTEM_FONTS` is set (and not `0`), or the process opted out
/// ([`opt_out_of_system_fonts`]): renders use only the embedded fonts.
#[cfg(not(target_arch = "wasm32"))]
fn system_fonts_opted_out() -> bool {
    OPTED_OUT.load(Ordering::Relaxed) || std::env::var_os("FIGCRAFT_NO_SYSTEM_FONTS").is_some_and(|v| !v.is_empty() && v != "0")
}

/// Use only the embedded fonts for the rest of the process, as `FIGCRAFT_NO_SYSTEM_FONTS` does
/// (headless runs with `--no-system-fonts`): no call scans the system fonts after this.
pub fn opt_out_of_system_fonts() {
    OPTED_OUT.store(true, Ordering::Relaxed);
}

/// Every font text can use is known: the system fonts were indexed, or there are none to index
/// (opted out, or the web). Until then a family the scan would find counts as missing.
pub fn installed_fonts_known() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    if !system_fonts_opted_out() {
        return system_fonts_scanned();
    }
    true
}

/// Index the system fonts the first time the font database is used (headless apps: a run that
/// lays out no text never pays for the scan). The desktop app scans in the background instead.
pub fn scan_system_fonts_on_demand() {
    ON_DEMAND.store(true, Ordering::Relaxed);
}

/// Whether the system fonts were indexed ([`scan_system_fonts`] finished; always false on the web).
pub fn system_fonts_scanned() -> bool {
    raw_db().read().unwrap_or_else(std::sync::PoisonError::into_inner).system_scanned
}

/// The first of `families` (embedded or system) whose regular face draws `c`, for a UI toolkit
/// that needs a font for a script its own fonts lack.
pub fn face_with_char(c: char, families: &[&str]) -> Option<Arc<Face>> {
    let mut db = db().write().unwrap_or_else(std::sync::PoisonError::into_inner);
    families.iter().filter_map(|f| db.find_one(f, "Regular")).find(|f| f.has_char(c))
}

#[cfg(test)]
#[path = "fontdb_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "fontdb_local_tests.rs"]
mod local_tests;

#[cfg(test)]
#[path = "fontdb_names_tests.rs"]
mod names_tests;

#[cfg(test)]
#[path = "fontdb_fallback_tests.rs"]
pub(crate) mod fallback_tests;

#[cfg(test)]
#[path = "fontdb_precedence_tests.rs"]
mod precedence_tests;
