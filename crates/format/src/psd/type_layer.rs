//! Horizontal type for PSD. TySh uses the Adobe file-format specification.
//! EngineData field layout follows the public psd-tools conformance samples
//! tests/psd_files/{text,layer_effects,pen-text}.psd. Resource indices are local to each layer.

use craft_psd::TaggedBlock;
use craft_psd::descriptor::{Descriptor, Id, UnicodeString, Value};
use craft_psd::engine_data::{self, Value as E};
use craft_psd::text::envelope::{TySh, write_tysh};
use figcraft_doc::color::Color;
use figcraft_doc::{LetterSpacing, LineHeight, TextCase, TextDecoration, TextPosition, TextStyle};

pub(super) struct TypeRun {
    pub units: usize,
    pub font: usize,
    pub style: TextStyle,
    pub color: Color,
}

pub(super) struct TypeLayer<'a> {
    pub text: &'a str,
    pub fonts: Vec<String>,
    pub runs: Vec<TypeRun>,
    pub justification: u8,
    pub box_text: bool,
    pub transform: [f64; 6],
    pub bounds: [f64; 4],
}

impl TypeLayer<'_> {
    pub(super) fn block(&self, index: i32) -> Option<TaggedBlock> {
        let [left, top, right, bottom] = self.bounds;
        let [a, b, c, d, _, _] = self.transform;
        if self.text.is_empty()
            || self.text.len() > 65_536
            || self.text.contains('\0')
            || self.fonts.iter().any(|font| font.trim().is_empty() || font.contains('\0'))
            || self.runs.iter().any(|run| !(0.01..=10_000.0).contains(&run.style.font_size))
            || !self.transform.iter().all(|v| v.is_finite())
            || !self.bounds.iter().all(|v| v.is_finite())
            || right <= left
            || bottom <= top
            || (a * d - b * c).abs() < f64::EPSILON
        {
            return None;
        }
        // The engine's final paragraph mark participates in run lengths, but is not
        // authored text. A real newline at the end must survive this distinction.
        let text = self.text.replace("\r\n", "\r").replace('\n', "\r");
        let engine = self.engine_data(&text)?;
        let descriptor = named_descriptor("TxLr")
            .with("Txt ", Value::Text(UnicodeString::new_nul(&text)))
            .with("textGridding", enumeration("textGridding", "None"))
            .with("Ornt", enumeration("Ornt", "Hrzn"))
            .with("AntA", enumeration("Annt", "AnSm"))
            .with("bounds", self.rectangle("bounds"))
            .with("boundingBox", self.rectangle("boundingBox"))
            .with("TextIndex", Value::Integer(index))
            .with("EngineData", Value::RawData(engine));
        let mut bytes = write_tysh(&TySh { transform: self.transform, text: descriptor, warp: None, bounds: [0.0; 4] }).ok()?;
        // Include the alignment in the block length, including when a UTF-16
        // string contains a byte that needs escaping in the engine document.
        bytes.resize(bytes.len().next_multiple_of(4), 0);
        Some(TaggedBlock::new(*b"TySh", bytes))
    }

    fn rectangle(&self, class: &str) -> Value {
        let mut rect = named_descriptor(class);
        for (key, value) in ["Left", "Top ", "Rght", "Btom"].into_iter().zip(self.bounds) {
            rect = rect.with(key, Value::UnitFloat { unit: *b"#Pnt", value });
        }
        Value::Descriptor(rect)
    }

    fn engine_data(&self, text: &str) -> Option<Vec<u8>> {
        let story = format!("{text}\r");
        // Bound the paragraph table before allocating a dictionary for every run.
        let paragraphs = story.split_inclusive('\r').count();
        if paragraphs > 1024 {
            return None;
        }
        let lengths = story.split_inclusive('\r').map(|p| E::Int(p.encode_utf16().count() as i64)).collect();
        let paragraph = self.paragraph_properties();
        let paragraph_run = dict([
            ("DefaultRunData", paragraph_sheet(E::dict())),
            ("RunArray", E::Array(vec![paragraph_sheet(paragraph.clone()); paragraphs])),
            ("RunLengthArray", E::Array(lengths)),
            ("IsJoinable", E::Int(1)),
        ]);
        let styles: Vec<_> = self.runs.iter().map(|run| character_style(run).map(style_sheet)).collect::<Option<_>>()?;
        let mut styles_lengths: Vec<_> = self.runs.iter().map(|run| E::Int(run.units as i64)).collect();
        if self.runs.iter().map(|run| run.units).sum::<usize>() + 1 != story.encode_utf16().count() {
            return None;
        }
        let E::Int(last) = styles_lengths.last_mut()? else { return None };
        *last += 1;
        let style = character_style(self.runs.first()?)?;
        let style_run = dict([
            ("DefaultRunData", style_sheet(E::dict())),
            ("RunArray", E::Array(styles)),
            ("RunLengthArray", E::Array(styles_lengths)),
            ("IsJoinable", E::Int(2)),
        ]);
        let engine = dict([
            ("Editor", dict([("Text", E::String(story))])),
            ("ParagraphRun", paragraph_run),
            ("StyleRun", style_run),
            ("GridInfo", grid()),
            ("AntiAlias", E::Int(3)),
            ("UseFractionalGlyphWidths", E::Bool(true)),
            ("Rendered", self.geometry()),
        ]);
        let resources = self.resources(style, paragraph);
        let root = dict([("EngineDict", engine), ("ResourceDict", resources.clone()), ("DocumentResources", resources)]);
        Some(engine_data::write(&root))
    }

    fn geometry(&self) -> E {
        let kind = E::Int(i64::from(self.box_text));
        let base = dict([
            ("ShapeType", kind.clone()),
            ("TransformPoint0", numbers([1.0, 0.0])),
            ("TransformPoint1", numbers([0.0, 1.0])),
            ("TransformPoint2", numbers([0.0, 0.0])),
        ]);
        let position = if self.box_text { ("BoxBounds", numbers(self.bounds)) } else { ("PointBase", numbers([0.0, 0.0])) };
        let cookie = dict([("ShapeType", kind.clone()), position, ("Base", base)]);
        let shape = dict([
            ("ShapeType", kind),
            ("Procession", E::Int(0)),
            ("Lines", dict([("WritingDirection", E::Int(0)), ("Children", E::Array(Vec::new()))])),
            ("Cookie", dict([("Photoshop", cookie)])),
        ]);
        let shapes = dict([("WritingDirection", E::Int(0)), ("Children", E::Array(vec![shape]))]);
        dict([("Version", E::Int(1)), ("Shapes", shapes)])
    }

    fn paragraph_properties(&self) -> E {
        dict([
            ("Justification", E::Int(i64::from(self.justification))),
            ("FirstLineIndent", E::Real(0.0)),
            ("StartIndent", E::Real(0.0)),
            ("EndIndent", E::Real(0.0)),
            ("SpaceBefore", E::Real(0.0)),
            ("SpaceAfter", E::Real(0.0)),
            ("AutoHyphenate", E::Bool(false)),
            ("WordSpacing", numbers([0.8, 1.0, 1.33])),
            ("LetterSpacing", numbers([0.0; 3])),
            ("GlyphSpacing", numbers([1.0; 3])),
            ("AutoLeading", E::Real(1.2)),
            ("LeadingType", E::Int(0)),
            ("KinsokuOrder", E::Int(0)),
            ("EveryLineComposer", E::Bool(false)),
        ])
    }

    fn resources(&self, style: E, paragraph: E) -> E {
        let normal = E::String("Normal".to_owned());
        let normal_style = dict([("Name", normal.clone()), ("StyleSheetData", style)]);
        let normal_paragraph = dict([("Name", normal), ("DefaultStyleSheet", E::Int(0)), ("Properties", paragraph)]);
        let spacing = (1..=4).map(|n| dict([("InternalName", E::String(format!("Photoshop6MojiKumiSet{n}")))])).collect();
        let punctuation = dict([
            ("Name", E::String("Standard".to_owned())),
            ("NoStart", E::String("，。！？、：；）】》」』".to_owned())),
            ("NoEnd", E::String("（【《「『".to_owned())),
            ("Keep", E::String("……".to_owned())),
            ("Hanging", E::String("，。".to_owned())),
        ]);
        dict([
            ("KinsokuSet", E::Array(vec![punctuation])),
            ("MojiKumiSet", E::Array(spacing)),
            ("TheNormalStyleSheet", E::Int(0)),
            ("TheNormalParagraphSheet", E::Int(0)),
            ("ParagraphSheetSet", E::Array(vec![normal_paragraph])),
            ("StyleSheetSet", E::Array(vec![normal_style])),
            ("FontSet", E::Array(self.fonts.iter().map(|font| font_record(font, 1)).chain([font_record("AdobeInvisFont", 0)]).collect())),
            ("SuperscriptSize", E::Real(0.583)),
            ("SuperscriptPosition", E::Real(0.333)),
            ("SubscriptSize", E::Real(0.583)),
            ("SubscriptPosition", E::Real(0.333)),
            ("SmallCapSize", E::Real(0.7)),
        ])
    }
}

fn character_style(run: &TypeRun) -> Option<E> {
    let style = &run.style;
    let size = style.font_size;
    let leading = if style.line_height == LineHeight::Auto { 0.0 } else { style.line_height.resolve(size, 1.2) };
    let tracking = match style.letter_spacing {
        LetterSpacing::Pixels(pixels) => 1000.0 * pixels / size,
        LetterSpacing::Percent(percent) => percent * 10.0,
    };
    if ![leading, tracking].iter().all(|value| value.is_finite()) {
        return None;
    }
    let caps = match style.case {
        TextCase::SmallCaps => 1,
        TextCase::Upper => 2,
        _ => 0,
    };
    let baseline = match style.position {
        TextPosition::Superscript => 1,
        TextPosition::Subscript => 2,
        TextPosition::None => 0,
    };
    let fill = run.color.sanitized();
    Some(dict([
        ("Font", E::Int(run.font as i64)),
        ("FontSize", E::Real(size)),
        ("FauxBold", E::Bool(false)),
        ("FauxItalic", E::Bool(false)),
        ("AutoLeading", E::Bool(leading <= 0.0)),
        ("Leading", E::Real(leading)),
        ("HorizontalScale", E::Real(1.0)),
        ("VerticalScale", E::Real(1.0)),
        ("Tracking", E::Int(tracking.round() as i64)),
        ("AutoKerning", E::Bool(true)),
        ("Kerning", E::Int(0)),
        ("BaselineShift", E::Real(0.0)),
        ("FontCaps", E::Int(caps)),
        ("FontBaseline", E::Int(baseline)),
        ("Underline", E::Bool(style.decoration == TextDecoration::Underline)),
        ("Strikethrough", E::Bool(style.decoration == TextDecoration::Strikethrough)),
        ("Ligatures", E::Bool(true)),
        ("BaselineDirection", E::Int(1)),
        ("StyleRunAlignment", E::Int(2)),
        ("Language", E::Int(0)),
        ("NoBreak", E::Bool(false)),
        ("FillColor", rgba([fill.a, fill.r, fill.g, fill.b].map(f64::from))),
        ("StrokeColor", color([0.0; 3])),
        ("FillFlag", E::Bool(fill.a > 0.0)),
        ("StrokeFlag", E::Bool(false)),
        ("FillFirst", E::Bool(true)),
        ("OutlineWidth", E::Real(1.0)),
        ("CharacterDirection", E::Int(0)),
    ]))
}

fn named_descriptor(class: &str) -> Descriptor {
    Descriptor { name: UnicodeString::new_nul(""), ..Descriptor::new(class) }
}

fn enumeration(kind: &str, value: &str) -> Value {
    Value::Enumerated { type_id: Id::new(kind), value: Id::new(value) }
}

fn dict<const N: usize>(fields: [(&str, E); N]) -> E {
    E::Dict(fields.into_iter().map(|(key, value)| (key.to_owned(), value)).collect())
}

fn numbers<const N: usize>(values: [f64; N]) -> E {
    E::Array(values.into_iter().map(E::Real).collect())
}

fn color([r, g, b]: [f64; 3]) -> E {
    rgba([1.0, r, g, b])
}

fn rgba(color: [f64; 4]) -> E {
    dict([("Type", E::Int(1)), ("Values", numbers(color.map(|value| value.clamp(0.0, 1.0))))])
}

fn font_record(name: &str, kind: i64) -> E {
    dict([("Name", E::String(name.to_owned())), ("Script", E::Int(0)), ("FontType", E::Int(kind)), ("Synthetic", E::Int(0))])
}

fn paragraph_sheet(properties: E) -> E {
    let sheet = dict([("DefaultStyleSheet", E::Int(0)), ("Properties", properties)]);
    let adjustments = dict([("Axis", numbers([1.0, 0.0, 1.0])), ("XY", numbers([0.0, 0.0]))]);
    dict([("ParagraphSheet", sheet), ("Adjustments", adjustments)])
}

fn style_sheet(properties: E) -> E {
    dict([("StyleSheet", dict([("StyleSheetData", properties)]))])
}

fn grid() -> E {
    dict([
        ("GridIsOn", E::Bool(false)),
        ("ShowGrid", E::Bool(false)),
        ("GridSize", E::Real(18.0)),
        ("GridLeading", E::Real(22.0)),
        ("GridColor", color([0.0; 3])),
        ("GridLeadingFillColor", color([0.0; 3])),
        ("AlignLineHeightToGridFlags", E::Bool(false)),
    ])
}
