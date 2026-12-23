//! Desktop PSD document conversion using craft-psd at the workspace's pinned revision.
//! The wire format follows Adobe Photoshop File Formats Specification (Nov. 2019),
//! <https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/>, Layer and Mask Information.

mod editable;
mod effects;
mod export_style;
mod import;
mod text_runs;
mod type_layer;

use std::fmt;

pub use craft_psd::Rect as MaskRect;
pub use craft_psd::builder::MaskSpec;
pub use craft_psd::{GroupSpec, LayerSpec, PixelData, PsdBuilder, TaggedBlock};
pub use editable::{Shape, shape_blocks, text_block};
pub use export_style::{GroupStyle, LayerStyles, append_group_styles};
pub use import::{Imported, ImportedLayer, read};

pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_DIMENSION: u32 = 8192;
pub const MAX_CANVAS_PIXELS: u64 = 24_000_000;
pub const MAX_TOTAL_PIXELS: u64 = 64_000_000;
pub const MAX_LAYERS: usize = 500;
pub const MAX_DEPTH: usize = 64;
pub const SCALES: [f64; 3] = [1.0, 2.0, 3.0];
pub const DEFAULT_SCALE: f64 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Cancelled,
    TimedOut,
    FileType,
    FileSize,
    Version,
    ColorMode,
    Dimensions,
    LayerCount,
    Nesting,
    Pixels,
    Corrupt,
    Empty,
    EmptyFrame,
    Read,
    Render,
    Encode,
    Write,
    ConfirmFileName,
    Target,
    ReadOnly,
    Busy,
    NoSelection,
    MultipleSelection,
    NotFrame,
}

impl Error {
    pub const fn message(self) -> &'static str {
        match self {
            Self::Cancelled => "PSD task cancelled",
            Self::TimedOut => "The PSD task timed out",
            Self::FileType => "Choose one local .psd file",
            Self::FileSize => "The PSD exceeds the file size limit",
            Self::Version => "Only PSD version 1 is supported",
            Self::ColorMode => "Only RGB 8-bit PSD documents are supported",
            Self::Dimensions => "The PSD dimensions are outside the supported range",
            Self::LayerCount => "There are too many layers for PSD transfer",
            Self::Nesting => "The PSD groups are nested too deeply",
            Self::Pixels => "The PSD exceeds the total pixel budget",
            Self::Corrupt => "The PSD is damaged or its layer data cannot be decoded",
            Self::Empty => "The PSD has no importable layers or composite",
            Self::EmptyFrame => "The selected layer has no content to export",
            Self::Read => "The PSD file could not be read",
            Self::Render => "The selected layer could not be rendered",
            Self::Encode => "The PSD could not be encoded",
            Self::Write => "The PSD could not be saved. Check the destination and available space",
            Self::ConfirmFileName => "A PSD with this name exists. Enter the full .psd name to confirm replacement",
            Self::Target => "The original document or page is no longer available",
            Self::ReadOnly => "The original document is read-only",
            Self::Busy => "Finish the current edit and try again",
            Self::NoSelection => "Select a layer to export",
            Self::MultipleSelection => "Select just one layer to export",
            Self::NotFrame => "Select a layer on the current page",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for Error {}

impl From<craft_psd::PsdError> for Error {
    fn from(error: craft_psd::PsdError) -> Self {
        match error {
            craft_psd::PsdError::UnsupportedVersion(_) => Self::Version,
            craft_psd::PsdError::LimitExceeded(_) | craft_psd::PsdError::OutOfMemory(_) => Self::Pixels,
            _ => Self::Corrupt,
        }
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Warning {
    pub layer: String,
    pub reason: &'static str,
}

impl Warning {
    pub fn new(layer: &str, reason: &'static str) -> Self {
        Self { layer: layer.to_owned(), reason }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    Read,
    Parse,
    Fonts,
    ImportLayers,
    RenderLayers,
    Encode,
    Save,
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Progress {
    pub stage: Stage,
    pub done: usize,
    pub total: usize,
}

pub fn dimensions(width: u32, height: u32) -> Result<u64, Error> {
    if !(1..=MAX_DIMENSION).contains(&width) || !(1..=MAX_DIMENSION).contains(&height) {
        return Err(Error::Dimensions);
    }
    let area = u64::from(width) * u64::from(height);
    if area > MAX_CANVAS_PIXELS {
        return Err(Error::Dimensions);
    }
    Ok(area)
}

const BLENDS: &[(figcraft_doc::color::BlendMode, craft_psd::BlendMode)] = {
    use craft_psd::BlendMode as P;
    use figcraft_doc::color::BlendMode as D;
    &[
        (D::PassThrough, P::PassThrough),
        (D::Normal, P::Normal),
        (D::Darken, P::Darken),
        (D::Multiply, P::Multiply),
        (D::ColorBurn, P::ColorBurn),
        (D::Lighten, P::Lighten),
        (D::Screen, P::Screen),
        (D::ColorDodge, P::ColorDodge),
        (D::Overlay, P::Overlay),
        (D::SoftLight, P::SoftLight),
        (D::HardLight, P::HardLight),
        (D::Difference, P::Difference),
        (D::Exclusion, P::Exclusion),
        (D::Hue, P::Hue),
        (D::Saturation, P::Saturation),
        (D::Color, P::Color),
        (D::Luminosity, P::Luminosity),
        (D::PlusDarker, P::LinearBurn),
        (D::PlusLighter, P::LinearDodge),
    ]
};

pub fn export_blend(blend: figcraft_doc::color::BlendMode, is_group: bool) -> craft_psd::BlendMode {
    if !is_group && blend == figcraft_doc::color::BlendMode::PassThrough {
        return craft_psd::BlendMode::Normal;
    }
    BLENDS.iter().find_map(|&(doc, psd)| (doc == blend).then_some(psd)).unwrap_or_default()
}

fn import_blend(blend: craft_psd::BlendMode) -> Option<figcraft_doc::color::BlendMode> {
    BLENDS.iter().find_map(|&(doc, psd)| (psd == blend).then_some(doc))
}
