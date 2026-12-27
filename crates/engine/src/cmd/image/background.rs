//! Clear the solid backdrop of a still PNG without touching other users of the same image.

use std::io::Cursor;

use image::ImageDecoder;
use serde_json::{Value, json};

use crate::{EngineError, Result, Session, bad};

const CMD: &str = "image.removeSolidBackground";

fn disabled(why: &str) -> EngineError {
    EngineError::Disabled(CMD.into(), why.into())
}

pub(super) fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let [id] = crate::params::req_targets(CMD, s, p)?[..] else { return Err(disabled("select one layer with an image fill")) };
    let doc = s.doc()?;
    let node = doc.get(id)?;
    let index = super::top_image_fill(node).ok_or_else(|| disabled("select a layer with a visible image fill"))?;
    let mut paint = crate::cmd::lists::displayed_fills(node).and_then(|fills| fills.get(index)).cloned().ok_or_else(|| bad(CMD, "missing fill"))?;
    let bytes =
        super::image_key(&paint).and_then(|k| doc.images.get(k)).and_then(|data| data.bytes()).ok_or_else(|| bad(CMD, "missing image data"))?;
    let mut pixels = still_png(&bytes)?;
    let removed = clear_border(&mut pixels)?;
    let png = figcraft_render::encode_png(&pixels).map_err(EngineError::Other)?;
    let doc = s.doc_mut()?;
    let (key, _, _) = crate::cmd::create::add_readable_image(doc, png).map_err(|e| bad(CMD, e))?;
    super::set_image(&mut paint, &key);
    super::put_fill(doc, id, index, paint)?;
    Ok(json!({"id":id, "index":index, "removed":removed}))
}

fn still_png(bytes: &[u8]) -> Result<figcraft_render::Pixmap> {
    // Check the encoded dimensions before decoding. A visited pixel is cleared on enqueue,
    // so the work list can hold at most one u32 per pixel.
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(64 * 1024 * 1024);
    let decoder = image::codecs::png::PngDecoder::with_limits(Cursor::new(bytes), limits).map_err(|_| disabled("choose a readable still PNG"))?;
    if decoder.is_apng().map_err(|e| bad(CMD, e.to_string()))? {
        return Err(disabled("animated PNGs are not supported"));
    }
    let (w, h) = decoder.dimensions();
    if w.max(h) > 8192 || u64::from(w) * u64::from(h) > 8_000_000 {
        return Err(disabled("choose a PNG up to 8 million pixels and 8192 pixels per side"));
    }
    drop(decoder);
    figcraft_render::images::decode(bytes).ok_or_else(|| disabled("the image cannot be decoded"))
}

fn clear_border(image: &mut figcraft_render::Pixmap) -> Result<usize> {
    let width = image.width() as usize;
    let (pixels, _) = image.data_mut().as_chunks_mut::<4>();
    let color = pixels[0];
    let border = pixels.chunks_exact(width).all(|row| row[0] == color && row[width - 1] == color)
        && pixels[..width].iter().chain(&pixels[pixels.len() - width..]).all(|p| *p == color);
    if color[3] != 255 || !border {
        return Err(disabled("the image needs the same solid colour along all four edges"));
    }
    // A uniform perimeter is connected to its first pixel. Four-way neighbours keep the
    // inside of a diagonal outline intact.
    let mut stack = vec![0u32];
    pixels[0] = [0; 4];
    let mut removed = 0;
    while let Some(i) = stack.pop() {
        let i = i as usize;
        removed += 1;
        let mut visit = |j: usize| {
            if let Some(pixel) = pixels.get_mut(j)
                && *pixel == color
            {
                *pixel = [0; 4];
                stack.push(j as u32);
            }
        };
        if !i.is_multiple_of(width) {
            visit(i - 1);
        }
        if !(i + 1).is_multiple_of(width) {
            visit(i + 1);
        }
        if i >= width {
            visit(i - width);
        }
        visit(i + width);
    }
    if pixels.iter().all(|p| p[3] == 0) {
        return Err(disabled("removing this background would leave the image empty"));
    }
    Ok(removed)
}
