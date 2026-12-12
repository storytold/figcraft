//! Bounds and validation for GIFs used in comments and playback.

/// The most frames of an animated GIF that play.
pub const MAX_FRAMES: usize = 500;
/// The most decoded bytes an animated GIF's frames take (frames past it don't play).
pub const MAX_ANIMATION_BYTES: u64 = 128 << 20;

pub fn gif_limits() -> craft_gif::frames::FrameLimits {
    let mut limits = craft_gif::frames::FrameLimits::default();
    limits.max_frames = MAX_FRAMES;
    limits.max_bytes = MAX_ANIMATION_BYTES;
    limits.max_canvas_bytes = MAX_ANIMATION_BYTES;
    limits
}

/// Check that every frame of a GIF attachment can be displayed within the playback budget.
pub fn validate_gif(bytes: &[u8]) -> Result<(), String> {
    use craft_gif::frames::Stop;
    if !craft_gif::sniff(bytes) {
        return Ok(());
    }
    let info = craft_gif::scan(bytes, MAX_FRAMES + 1).ok_or("invalid GIF")?;
    if info.frames.len() > MAX_FRAMES {
        return Err("too many GIF frames".into());
    }
    if !info.complete {
        return Err("incomplete GIF".into());
    }
    if info.frames.len() > 1 && u32::from(info.width.max(info.height)) > 16_384 {
        return Err("GIF exceeds the animation size limit".into());
    }
    let animation = craft_gif::frames::read_frames(bytes, &gif_limits()).map_err(|e| e.to_string())?;
    match animation.stop {
        Stop::End => Ok(()),
        Stop::Damaged(reason) => Err(reason),
        Stop::FrameLimit | Stop::ByteLimit => Err("GIF exceeds the animation size limit".into()),
    }
}
