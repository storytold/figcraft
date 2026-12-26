//! Image fills kept as PDFs. A `.sketch` file stores a vector picture placed as an image as a
//! one-page PDF in `images/`; FigCraft's image fills are pixels, so its first page becomes a PNG.
//! The browser build has no PDF rasteriser and shows the missing-image placeholder instead.

/// Pixels per point of a page that isn't small ([`SMALL_SIDE`]) or very large ([`MAX_SIDE`]).
#[cfg(not(target_arch = "wasm32"))]
const SCALE: f32 = 2.0;
/// A small page's longer side is drawn with at least this many pixels: icons are placed larger than
/// their page, and exported at 2x and 3x.
#[cfg(not(target_arch = "wasm32"))]
const SMALL_SIDE: f32 = 1024.0;
/// The longer side of the PNG, at most.
#[cfg(not(target_arch = "wasm32"))]
const MAX_SIDE: f32 = 4096.0;

/// Pixels per point of a page that repeats across its layer: always the same, so that the fill's
/// scale can make up for it ([`tiled`]).
pub(super) const TILE_SCALE: f32 = 4.0;
/// Added to the name of a picture that repeats, which is drawn on its own at [`TILE_SCALE`].
const TILED: &str = "#tiled";

/// The name to ask [`read`] for a picture that repeats across its layer, and the pixels per point
/// it comes with.
pub(super) fn tiled(name: &str) -> (String, f64) {
    if name.ends_with(".pdf") { (format!("{name}{TILED}"), f64::from(TILE_SCALE)) } else { (name.to_owned(), 1.0) }
}

/// The picture `name` of a file whose `images/` are read by `image`, as data FigCraft can show: a
/// PDF's first page as a PNG with its transparency kept, anything else, and a PDF that can't be
/// drawn, as it is.
pub(super) fn read(name: &str, image: impl Fn(&str) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    let (name, scale) = match name.strip_suffix(TILED) {
        Some(name) => (name, Some(TILE_SCALE)),
        None => (name, None),
    };
    let bytes = image(name)?;
    if !bytes.starts_with(b"%PDF-") {
        return Some(bytes);
    }
    Some(first_page(&bytes, scale).unwrap_or(bytes))
}

#[cfg(target_arch = "wasm32")]
fn first_page(_bytes: &[u8], _scale: Option<f32>) -> Option<Vec<u8>> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn first_page(bytes: &[u8], scale: Option<f32>) -> Option<Vec<u8>> {
    use craft_pdf::raster::{Options, RenderCache, render};
    let file = craft_pdf::open_slice(bytes, None).ok()?;
    let page = file.pages().first()?;
    let (w, h) = page.render_dimensions();
    let side = w.max(h);
    // The rasteriser refuses pages without a size.
    let scale = scale.unwrap_or_else(|| SCALE.max(SMALL_SIDE / side).min(MAX_SIDE / side));
    let options = Options { scale: [scale, scale], ..Default::default() };
    let drawn = render(page, &RenderCache::new(), &Default::default(), &options).ok()?;
    // Pictures the rasteriser draws are premultiplied; a PNG's colours aren't.
    let straight = drawn.bytes().chunks_exact(4).flat_map(|p| {
        let a = u32::from(p[3]);
        let colour = |c: u8| (u32::from(c) * 255 + a / 2).checked_div(a).map_or(0, |v| v.min(255) as u8);
        [colour(p[0]), colour(p[1]), colour(p[2]), p[3]]
    });
    let picture = image::RgbaImage::from_raw(drawn.width, drawn.height, straight.collect())?;
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}
