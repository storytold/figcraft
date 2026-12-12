//! The GPU canvas: a vello scene drawn into one of two textures (double buffered, so the window
//! can paint the last frame while the next one is drawn) and the read-back that screenshots and
//! the parity tests use.
//!
//! P1+P2 scope: a page is encoded once into a vello scene (shapes, vectors, booleans, text, image
//! and pattern fills, gradients, per-paint blend, per-node opacity/blend) and drawn straight into
//! the target. Visible effects the GPU pipeline handles (uniform layer blur and drop shadow) are
//! split out of the main scene by [`scene::build`], blurred with a wgpu compute pass, then composited
//! back into the frame. Everything else (inner shadow, progressive blur, glass, noise, texture,
//! shader, masks, plus-darker, backdrop blur) falls through to the CPU when [`present`] refuses
//! the frame.

use std::sync::{Arc, Mutex, OnceLock};

use figcraft_color::BlendMode;
use figcraft_doc::{Document, NodeId};
use figcraft_render::{Pixmap, View};
use vello::kurbo::Rect;
use vello::peniko::{BlendMode as PenikoBM, Fill, ImageBrush, ImageData, ImageSampler, Mix};
use vello::{AaConfig, AaSupport, RenderParams, Renderer, RendererOptions, Scene};
use wgpu::{Device, Queue, Texture, TextureFormat, TextureUsages, TextureView};

use crate::fx;
use crate::scene::EffectPlanKind;

/// vello draws into `Rgba8Unorm` (premultiplied, sRGB-encoded bytes) — what tiny-skia's pixmap
/// holds, and what egui can show without a conversion.
pub const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;

/// A canvas-sized vello target on the window's device.
pub struct CanvasGpu {
    pub(crate) renderer: Renderer,
    targets: [Target; 2],
    /// The target the next frame is drawn into.
    next: usize,
    /// The target the last frame was drawn into.
    last: usize,
    /// Bumped when the targets are reallocated: the window registers new textures for a new
    /// generation and frees the old ones.
    generation: u64,
    /// The pixels the frame being drawn fills: the canvas's own size, or the top-left part of it
    /// when an interaction frame is drawn at fewer pixels each way (see [`present`]). The target is
    /// always the canvas's size, so a preview frame costs no reallocation, and what it drew is the
    /// top-left `frame` region.
    frame: (u32, u32),
    /// The region the last frame filled (what [`Self::read`] reads).
    last_frame: (u32, u32),
}

struct Target {
    texture: Texture,
    view: TextureView,
    size: (u32, u32),
}

impl CanvasGpu {
    /// The canvas of `width` × `height` device pixels, or `None` when vello can't run on `device`.
    pub fn new(device: &Device, width: u32, height: u32) -> Option<Self> {
        let width = width.clamp(1, max_side(device));
        let height = height.clamp(1, max_side(device));
        let renderer = Renderer::new(
            device,
            RendererOptions {
                use_cpu: false,
                // The canvas uses area anti-aliasing only: fewer pipelines to compile at start-up.
                antialiasing_support: AaSupport { area: true, msaa8: false, msaa16: false },
                num_init_threads: None,
                pipeline_cache: None,
            },
        )
        .ok()?;
        Some(Self {
            renderer,
            targets: [target(device, width, height), target(device, width, height)],
            next: 0,
            last: 0,
            generation: 1,
            frame: (width, height),
            last_frame: (width, height),
        })
    }

    /// The size in device pixels.
    pub fn size(&self) -> (u32, u32) {
        self.targets.first().map_or((1, 1), |t| t.size)
    }

    /// The pixels the frame being drawn fills (the canvas's size, or its top-left part for a
    /// frame drawn at fewer pixels each way).
    fn frame_size(&self) -> (u32, u32) {
        self.frame
    }

    /// Draw the next frame into the canvas's top-left `width` × `height` (an interaction frame at
    /// fewer pixels each way): the target keeps the canvas's size, so a preview and the frame
    /// after it reallocate nothing.
    pub(crate) fn set_frame(&mut self, width: u32, height: u32) {
        let (cw, ch) = self.size();
        self.frame = (width.clamp(1, cw), height.clamp(1, ch));
    }

    /// The last frame's texture (egui registers this view once per generation).
    pub fn view(&self) -> Option<&TextureView> {
        self.targets.get(self.last).map(|t| &t.view)
    }

    /// Which buffer the last frame is in.
    pub fn slot(&self) -> u8 {
        self.last as u8
    }

    /// The generation of the textures (changes when they are reallocated).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Make the canvas `width` × `height` device pixels (reallocates on a resize).
    pub fn resize(&mut self, device: &Device, width: u32, height: u32) {
        let side = max_side(device);
        let width = width.clamp(1, side);
        let height = height.clamp(1, side);
        if (width, height) == self.size() {
            return;
        }
        self.targets = [target(device, width, height), target(device, width, height)];
        self.next = 0;
        self.last = 0;
        self.frame = (width, height);
        self.last_frame = (width, height);
        self.generation = self.generation.wrapping_add(1);
    }

    /// Draw `scene` over `background` into the next target; returns its texture view. The scene is
    /// drawn into the frame's own region (the target's top-left when the frame is a preview): what
    /// is outside it keeps the frame before, and is never shown.
    pub fn render(&mut self, device: &Device, queue: &Queue, scene: &Scene, background: figcraft_color::Color) -> Option<TextureView> {
        let (width, height) = self.frame_size();
        let params = RenderParams { base_color: crate::scene::pcolor(background), width, height, antialiasing_method: AaConfig::Area };
        let count = self.targets.len();
        let target = self.targets.get_mut(self.next)?;
        match self.renderer.render_to_texture(device, queue, scene, &target.view, &params) {
            Ok(()) => {
                let view = target.view.clone();
                self.last = self.next;
                self.last_frame = (width, height);
                self.next = (self.next + 1) % count;
                Some(view)
            }
            Err(e) => {
                log::warn!("the GPU canvas couldn't draw: {e}");
                None
            }
        }
    }

    /// The last frame's pixels, premultiplied (screenshots, exports and the parity tests).
    pub fn read(&self, device: &Device, queue: &Queue) -> Option<Pixmap> {
        let target = self.targets.get(self.last)?;
        read(device, queue, &target.texture, self.last_frame)
    }
}

/// The longest texture side `device` can make (the canvas caps it at 16,384 too: egui's own
/// canvas limit).
fn max_side(device: &Device) -> u32 {
    device.limits().max_texture_dimension_2d.clamp(1, 16_384)
}

fn target(device: &Device, width: u32, height: u32) -> Target {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("figcraft canvas"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        // vello writes through storage textures; egui samples the result, screenshots copy it.
        usage: TextureUsages::STORAGE_BINDING
            | TextureUsages::TEXTURE_BINDING
            | TextureUsages::COPY_SRC
            | TextureUsages::COPY_DST
            | TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    Target { texture, view, size: (width, height) }
}

/// Read `texture`'s pixels back (tests, screenshots and exports).
pub(crate) fn read(device: &Device, queue: &Queue, texture: &Texture, (width, height): (u32, u32)) -> Option<Pixmap> {
    let unpadded = width.checked_mul(4)?;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded = unpadded.div_ceil(align).checked_mul(align)?;
    let size = u64::from(padded).checked_mul(u64::from(height))?;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("figcraft canvas read-back"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("figcraft canvas read-back") });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(height) },
        },
        wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
    );
    queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    rx.recv().ok()?.ok()?;
    let mapped = slice.get_mapped_range().ok()?;
    let mut pix = Pixmap::new(width, height)?;
    let row = unpadded as usize;
    let dst = pix.data_mut();
    for y in 0..height as usize {
        let src = mapped.get(y * padded as usize..y * padded as usize + row)?;
        let out = dst.get_mut(y * row..(y + 1) * row)?;
        out.copy_from_slice(src);
    }
    drop(mapped);
    buffer.unmap();
    Some(pix)
}

/// One frame drawn on the GPU, on its way to the window.
#[derive(Clone)]
pub struct Frame {
    /// The view the texture shows.
    pub view: View,
    /// The texture it is in (one of the two buffers).
    pub texture: TextureView,
    /// Which buffer, and which generation of them.
    pub slot: u8,
    pub generation: u64,
    /// The texture's size in device pixels.
    pub texture_size: (u32, u32),
    /// The part of the texture this frame fills, from 0 to 1 on each axis. It is all of it for a
    /// full frame; an interaction frame (fewer pixels each way) fills the top-left part.
    pub uv: [f32; 4],
}

/// The canvas the window shares with its render thread: the device, queue and the two buffers
/// (built on the first frame drawn, off the UI thread).
struct Backend {
    device: Arc<Device>,
    queue: Arc<Queue>,
    /// The blur compute pipeline, built once per device. `None` on devices without compute shaders,
    /// which is a clean reason to refuse effect frames and fall back to the CPU.
    fx: Option<fx::GaussianBlur>,
    canvas: Mutex<Option<CanvasGpu>>,
}

fn backend_slot() -> &'static OnceLock<Option<Arc<Backend>>> {
    static BACKEND: OnceLock<Option<Arc<Backend>>> = OnceLock::new();
    &BACKEND
}

fn backend() -> Option<&'static Arc<Backend>> {
    backend_slot().get().and_then(Option::as_ref)
}

/// Give the canvas the window's GPU (once; later calls do nothing). Returns whether the GPU
/// canvas is available.
pub fn install(device: &Device, queue: &Queue) -> bool {
    static INSTALLED: OnceLock<bool> = OnceLock::new();
    *INSTALLED.get_or_init(|| {
        let fx = fx::GaussianBlur::new(device);
        backend_slot()
            .set(Some(Arc::new(Backend { device: Arc::new(device.clone()), queue: Arc::new(queue.clone()), fx, canvas: Mutex::new(None) })))
            .is_ok()
    })
}

/// Why the last [`present`] left the frame to the CPU; `None` when it drew it.
fn refusal_slot() -> &'static Mutex<Option<&'static str>> {
    static LAST: Mutex<Option<&'static str>> = Mutex::new(None);
    &LAST
}

/// Why the last [`present`] left the frame to the CPU (for `ui.inspect`); `None` when it drew it.
pub fn last_refusal() -> Option<&'static str> {
    refusal_slot().lock().ok().and_then(|r| *r)
}

fn refusal(reason: &'static str) -> Option<Frame> {
    if let Ok(mut r) = refusal_slot().lock() {
        *r = Some(reason);
    }
    None
}

/// Allocate a `FORMAT` mid-texture sized for one effect pass; caller creates its own view.
/// `COPY_SRC` lets vello copy it into its image atlas when the composite samples a registered one.
fn create_mid_texture(device: &Device, w: u32, h: u32, label: &str) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC | TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// Draw page `page` of `doc` through `view` on the GPU, when the page is in the scene builder's
/// feature set (P1: shapes, vectors, booleans, text, image/pattern fills, gradients, per-paint
/// blend, per-node opacity/blend); `None` leaves the frame to the CPU renderer.
///
/// `view` is what to show, and `canvas` is the window's device size: the two are the same for a
/// frame drawn at the screen's own resolution, and a smaller `view` (an interaction preview) fills
/// the canvas's top-left corner in [`Frame::uv`] instead — so a preview needs no reallocation and
/// no new texture registration.
pub fn present(doc: &Document, page: NodeId, view: &View, canvas: (u32, u32)) -> Option<Frame> {
    let Some(backend) = backend() else { return refusal("not installed") };
    // An animated image's frame changes under a document that did not: the CPU plays it.
    if figcraft_render::images::animation_clock(doc, page, 0.0).is_some() {
        return refusal("an animated image");
    }
    let background = crate::scene::background(doc, page);
    let Ok(mut slot) = backend.canvas.lock() else { return refusal("canvas is busy") };
    // The window's view and the canvas it is drawn into must fit the device's textures: a larger
    // one is a validation error (a panic in wgpu's default handler), so the CPU draws the frame.
    let side = max_side(&backend.device);
    if view.width > side || view.height > side {
        return refusal("a view larger than the device's textures");
    }
    let canvas_size = (canvas.0.clamp(1, side), canvas.1.clamp(1, side));
    if slot.is_none() {
        let Some(canvas) = CanvasGpu::new(&backend.device, canvas_size.0, canvas_size.1) else {
            return refusal("the GPU can't run the rasterizer");
        };
        *slot = Some(canvas);
    }
    let Some(canvas) = slot.as_mut() else { return refusal("the GPU can't run the rasterizer") };
    canvas.resize(&backend.device, canvas_size.0, canvas_size.1);
    canvas.set_frame(view.width, view.height);
    let build = match crate::scene::build(doc, page, view) {
        Ok(v) => v,
        Err(e) => return refusal(e.reason()),
    };
    let (cw, ch) = canvas.size();
    let (fw, fh) = canvas.frame_size();

    if !build.effect_plans.is_empty() {
        let Some(fx) = backend.fx.as_ref() else {
            return refusal("no compute shader (GPU effects need wgpu compute)");
        };

        // Draw the page in order: plain nodes straight into `main_scene`, each effect node's source
        // blurred, registered and composited at its place. The blurred outputs stay registered until
        // the final render below has copied them into vello's image atlas, then are unregistered —
        // on success and on error alike.
        let mut main_scene = Scene::new();
        let scale = view.scale.max(1.0);
        let mut registered: Vec<ImageData> = Vec::new();
        let drawn = render_effects_drawn_in_order(
            &backend.device,
            &backend.queue,
            fx,
            &mut canvas.renderer,
            &build,
            &mut main_scene,
            cw,
            ch,
            scale,
            &mut registered,
        );
        // Final render: main_scene (with composites) → canvas target.
        let rendered = drawn.ok().and_then(|()| canvas.render(&backend.device, &backend.queue, &main_scene, background));
        // Release every registration now the render has run (or failed).
        for image in registered.drain(..) {
            canvas.renderer.unregister_texture(image);
        }
        let Some(texture) = rendered else {
            return refusal("an effect frame failed to draw on the GPU");
        };
        let uv = [0.0, 0.0, fw as f32 / cw.max(1) as f32, fh as f32 / ch.max(1) as f32];
        let frame = Frame { view: view.clone(), texture, slot: canvas.slot(), generation: canvas.generation(), texture_size: (cw, ch), uv };
        if let Ok(mut r) = refusal_slot().lock() {
            *r = None;
        }
        return Some(frame);
    }

    let main_scene = build.main_scene;
    let Some(texture) = canvas.render(&backend.device, &backend.queue, &main_scene, background) else {
        return refusal("draw failed");
    };
    let uv = [0.0, 0.0, fw as f32 / cw.max(1) as f32, fh as f32 / ch.max(1) as f32];
    let frame = Frame { view: view.clone(), texture, slot: canvas.slot(), generation: canvas.generation(), texture_size: (cw, ch), uv };
    if let Ok(mut r) = refusal_slot().lock() {
        *r = None;
    }
    Some(frame)
}

/// Whether the GPU canvas is installed (a window with a device built it).
pub fn installed() -> bool {
    backend().is_some()
}

/// Map a figcraft blend mode onto vello's [`PenikoBM`].
///
/// Figcraft exposes every blend CSS compositing-and-blending level 1 spec mode (plus
/// PassThrough and the non-standard PlusDarker/PlusLighter). Vello's shader only supports the
/// subset the spec exposes; anything else falls back to `Mix::Normal`.
fn blend_for(b: BlendMode) -> PenikoBM {
    let mix = match b {
        BlendMode::Normal | BlendMode::PassThrough => Mix::Normal,
        BlendMode::Darken => Mix::Darken,
        BlendMode::Multiply => Mix::Multiply,
        BlendMode::ColorBurn => Mix::ColorBurn,
        BlendMode::Lighten => Mix::Lighten,
        BlendMode::Screen | BlendMode::PlusLighter => Mix::Screen,
        BlendMode::ColorDodge => Mix::ColorDodge,
        BlendMode::Overlay => Mix::Overlay,
        BlendMode::SoftLight => Mix::SoftLight,
        BlendMode::HardLight => Mix::HardLight,
        BlendMode::Difference => Mix::Difference,
        BlendMode::Exclusion => Mix::Exclusion,
        // Hue / Saturation / Color / Luminosity are separable — vello's GPU path doesn't have them.
        // PlusDarker is figcraft-specific and not in the CSS spec.
        _ => Mix::Normal,
    };
    PenikoBM::from(mix)
}

/// Draw an effect node's blurred image into `scene` at the node's place in draw order.
///
/// `image_data` is the node's blurred source (its own content for a LayerBlur, its shadow outline
/// for a DropShadow, the blurred backdrop for a BackgroundBlur), rendered by the caller so each
/// pass's pixels are registered before the next pass overwrites the shared target textures.
fn composite_one(scene: &mut Scene, plan: &crate::scene::EffectPlan, image_data: &ImageData, canvas_rect: &Rect, sampler: ImageSampler) {
    let brush = ImageBrush { image: image_data, sampler };
    match &plan.kind {
        EffectPlanKind::LayerBlur { .. } => {
            // The blurred content replaces the node: one isolated layer at its opacity and blend.
            scene.push_layer(Fill::NonZero, blend_for(plan.blend), plan.opacity, vello::kurbo::Affine::IDENTITY, canvas_rect);
            scene.draw_image(brush, vello::kurbo::Affine::IDENTITY);
            scene.pop_layer();
        }
        EffectPlanKind::DropShadow { blend: shadow_blend, shadow_opacity, .. } => {
            // The blurred shadow sits under the node's own content, in its own layer.
            scene.push_layer(Fill::NonZero, blend_for(*shadow_blend), *shadow_opacity, vello::kurbo::Affine::IDENTITY, canvas_rect);
            scene.draw_image(brush, vello::kurbo::Affine::IDENTITY);
            scene.pop_layer();
            scene.push_layer(Fill::NonZero, blend_for(plan.blend), plan.opacity, vello::kurbo::Affine::IDENTITY, canvas_rect);
            scene.append(&plan.content_scene, None);
            scene.pop_layer();
        }
        EffectPlanKind::BackgroundBlur { .. } => {
            // The blurred backdrop, clipped to the node's bounds, then the node's own content
            // (which Builder::node already isolated at the node's own opacity/blend) on top.
            let (x, y, w, h) = plan.page_bounds;
            let clip = Rect::new(x, y, x + w, y + h);
            scene.push_layer(Fill::NonZero, blend_for(plan.blend), plan.opacity, vello::kurbo::Affine::IDENTITY, &clip);
            scene.draw_image(brush, vello::kurbo::Affine::IDENTITY);
            scene.pop_layer();
            scene.append(&plan.content_scene, None);
        }
    }
}

/// Effects compositing pipeline — walks the page's nodes in draw order and, at each effect node,
/// renders its source, blurs it, registers the result and composites it before moving on. Walking
/// in order keeps an effect behind the siblings that come after it, and lets a BackgroundBlur's
/// backdrop snapshot include every node — effect or plain — drawn before it.
///
/// The textures it registers are pushed into `registered` and outlive this call: the final
/// render (which copies them into vello's atlas) happens after it, so the caller unregisters them
/// once that render is done — on success and on error alike.
#[allow(clippy::too_many_arguments)]
fn render_effects_drawn_in_order(
    device: &Device,
    queue: &Queue,
    fx: &fx::GaussianBlur,
    renderer: &mut Renderer,
    build: &crate::scene::Build,
    out: &mut Scene,
    cw: u32,
    ch: u32,
    scale: f64,
    registered: &mut Vec<ImageData>,
) -> Result<(), &'static str> {
    let params = RenderParams {
        base_color: crate::scene::pcolor(figcraft_color::Color::new(0.0, 0.0, 0.0, 0.0)),
        width: cw,
        height: ch,
        antialiasing_method: AaConfig::Area,
    };
    let sampler = ImageSampler {
        x_extend: vello::peniko::Extend::Pad,
        y_extend: vello::peniko::Extend::Pad,
        quality: vello::peniko::ImageQuality::Medium,
        alpha: 1.0,
    };

    // Two scratch sources (rendered effect input / backdrop) and two blur targets, used only within
    // one effect's turn: render → blur → register → composite, then move to the next effect, so no
    // unconsumed result is ever overwritten. Separate from the shared horizontal-blur scratch.
    let a0 = create_mid_texture(device, cw, ch, "figcraft fx source 0");
    let b0 = create_mid_texture(device, cw, ch, "figcraft fx blur 0");
    let a1 = create_mid_texture(device, cw, ch, "figcraft fx source 1");
    let b1 = create_mid_texture(device, cw, ch, "figcraft fx blur 1");
    let scratch = create_mid_texture(device, cw, ch, "figcraft fx scratch");
    let a0v = a0.create_view(&wgpu::TextureViewDescriptor::default());
    let b0v = b0.create_view(&wgpu::TextureViewDescriptor::default());
    let a1v = a1.create_view(&wgpu::TextureViewDescriptor::default());
    let b1v = b1.create_view(&wgpu::TextureViewDescriptor::default());
    let scratchv = scratch.create_view(&wgpu::TextureViewDescriptor::default());
    let canvas_rect = Rect::new(0.0, 0.0, cw as f64, ch as f64);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("figcraft effects") });

    // Ping between the two blur targets so the one this effect registered is never reused by the
    // next.
    let mut flip = false;
    for entry in &build.ordered_entries {
        let Some(plan) = build.effect_plans.iter().find(|p| p.node_id == entry.id) else {
            // A plain node: draw it now so a later BackgroundBlur snapshot includes it.
            out.append(&entry.scene, None);
            continue;
        };

        let (source, blur_radius_du, source_view) = match &plan.kind {
            EffectPlanKind::LayerBlur { radius_du } => (&plan.content_scene, *radius_du, &a0v),
            EffectPlanKind::DropShadow { shadow_scene, blur_radius_du, .. } => (shadow_scene.as_ref(), *blur_radius_du, &a0v),
            // The backdrop is everything drawn before this node.
            EffectPlanKind::BackgroundBlur { blur_radius_du } => (&*out, *blur_radius_du, &a1v),
        };
        let (blur_tex, blur_view) = if flip { (&b1, &b1v) } else { (&b0, &b0v) };
        flip = !flip;

        renderer.render_to_texture(device, queue, source, source_view, &params).map_err(|_| "render effect source failed")?;
        let r = (blur_radius_du * scale).max(0.0) as f32;
        fx.blur(&mut encoder, device, source_view, blur_view, &scratchv, cw, ch, r);
        queue.submit([std::mem::replace(
            &mut encoder,
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("figcraft effects") }),
        )
        .finish()]);

        let image_data = renderer.register_texture(blur_tex.clone());
        registered.push(image_data.clone());
        composite_one(out, plan, &image_data, &canvas_rect, sampler);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CSS level-1 blend modes map directly to peniko Mix variants.
    #[test]
    fn blend_for_css_level1_maps_correctly() {
        assert_eq!(blend_for(BlendMode::Normal).mix, Mix::Normal);
        assert_eq!(blend_for(BlendMode::Darken).mix, Mix::Darken);
        assert_eq!(blend_for(BlendMode::Multiply).mix, Mix::Multiply);
        assert_eq!(blend_for(BlendMode::Screen).mix, Mix::Screen);
        assert_eq!(blend_for(BlendMode::Overlay).mix, Mix::Overlay);
        assert_eq!(blend_for(BlendMode::Difference).mix, Mix::Difference);
        assert_eq!(blend_for(BlendMode::Exclusion).mix, Mix::Exclusion);
        assert_eq!(blend_for(BlendMode::HardLight).mix, Mix::HardLight);
        assert_eq!(blend_for(BlendMode::SoftLight).mix, Mix::SoftLight);
    }

    /// Figcraft-specific / modes vello can't do on the GPU fall back to Normal.
    #[test]
    fn blend_for_unsupported_falls_back_to_normal() {
        assert_eq!(blend_for(BlendMode::PassThrough).mix, Mix::Normal);
        assert_eq!(blend_for(BlendMode::PlusDarker).mix, Mix::Normal);
        assert_eq!(blend_for(BlendMode::Hue).mix, Mix::Normal);
        assert_eq!(blend_for(BlendMode::Saturation).mix, Mix::Normal);
        assert_eq!(blend_for(BlendMode::Color).mix, Mix::Normal);
        assert_eq!(blend_for(BlendMode::Luminosity).mix, Mix::Normal);
    }

    /// PlusLighter maps to Screen (figcraft calls it PlusLighter, vello's CSS name is Screen).
    #[test]
    fn plus_lighter_maps_to_screen() {
        assert_eq!(blend_for(BlendMode::PlusLighter).mix, Mix::Screen);
    }

    // ── Device-backed checks (ignored; need a GPU) ──────────────────────────────────────────────

    fn install_for_test() -> Option<(Device, Queue)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).ok()?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
        install(&device, &queue);
        Some((device, queue))
    }

    /// A page with one red square in the middle; `blur` adds a LayerBlur to it.
    fn page_with_square(blur: Option<f64>) -> (Document, NodeId) {
        use figcraft_color::Paint;
        use figcraft_doc::{Blur, Effect, EffectKind, NodeKind};
        let mut doc = Document::new("test");
        let page = doc.add_page("p");
        let rect = doc.create(page, NodeKind::Rectangle, "R", 100.0, 100.0, 100.0, 100.0).unwrap();
        {
            let n = doc.node_mut(rect).unwrap();
            n.fills = vec![Paint::solid(figcraft_color::Color::new(1.0, 0.0, 0.0, 1.0))];
            if let Some(r) = blur {
                n.effects.push(Effect { visible: true, kind: EffectKind::LayerBlur(Blur::uniform(r)) });
            }
        }
        (doc, page)
    }

    /// Count pixels that are neither the page background nor a solid red inside the square: a hard
    /// square has none (its edges are one pixel of anti-aliasing), a blurred one has many.
    fn soft_pixels(pix: &Pixmap) -> usize {
        let data = pix.data();
        let mut soft = 0;
        for px in data.chunks_exact(4) {
            let (r, g, b, a) = (px[0], px[1], px[2], px[3]);
            let red = r > 200 && g > 200 && b > 200; // page background (near-white)
            let solid = a > 250 && r > 200 && g < 40 && b < 40; // the square's own red
            if !red && !solid && a > 8 {
                soft += 1;
            }
        }
        soft
    }

    /// A LayerBlur actually softens the square's edges on the GPU: far more intermediate-colour
    /// pixels than the hard-edged square has. Also checks a DropShadow and a BackgroundBlur, all in
    /// one test so they share the one device (install is process-global and runs once).
    #[test]
    #[ignore = "needs a GPU"]
    fn effects_render_on_the_gpu() {
        let Some((device, queue)) = install_for_test() else {
            eprintln!("no adapter; skipping");
            return;
        };

        // LayerBlur: the blurred square has many soft edge pixels, the hard one almost none.
        let hard = soft_of(&device, &queue, &page_with_square(None).0, page_with_square(None).1);
        let blurred = soft_of(&device, &queue, &page_with_square(Some(8.0)).0, page_with_square(Some(8.0)).1);
        eprintln!("soft pixels: hard square = {hard}, layer blur = {blurred}");
        assert!(blurred > hard * 3 + 500, "a blur should soften far more pixels than a hard edge ({blurred} vs {hard})");

        // DropShadow: soft shadow pixels around the square the plain square does not have.
        let plain = page_with_effect(None, false);
        let base = soft_of(&device, &queue, &plain.0, plain.1);
        let shadow =
            figcraft_doc::Shadow { color: figcraft_color::Color::new(0.0, 0.0, 0.0, 0.6), offset: (0.0, 18.0), radius: 16.0, ..Default::default() };
        let shadowed = page_with_effect(Some(figcraft_doc::EffectKind::DropShadow(shadow)), false);
        let with_shadow = soft_of(&device, &queue, &shadowed.0, shadowed.1);
        eprintln!("soft pixels: plain = {base}, drop shadow = {with_shadow}");
        assert!(with_shadow > base + 800, "a drop shadow should add soft pixels around the square ({with_shadow} vs {base})");

        // BackgroundBlur: the backdrop seen through the top node is softened.
        let sharp = page_with_effect(None, true);
        let sharp_soft = soft_of(&device, &queue, &sharp.0, sharp.1);
        let bg = page_with_effect(Some(figcraft_doc::EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(10.0))), true);
        let bg_soft = soft_of(&device, &queue, &bg.0, bg.1);
        eprintln!("soft pixels: sharp backdrop = {sharp_soft}, background blur = {bg_soft}");
        assert!(bg_soft > sharp_soft + 400, "a background blur should soften the backdrop through the node ({bg_soft} vs {sharp_soft})");
    }

    /// Draw `doc`'s page through `present` at 300×300 and return how many non-background,
    /// non-solid-red pixels it filled (the "soft" edge of an effect).
    fn soft_of(device: &Device, queue: &Queue, doc: &Document, page: NodeId) -> usize {
        let view = View { origin: (0.0, 0.0), scale: 1.0, width: 300, height: 300 };
        assert!(present(doc, page, &view, (300, 300)).is_some(), "the GPU refused the frame");
        let pix = backend().unwrap().canvas.lock().unwrap().as_ref().unwrap().read(device, queue).unwrap();
        soft_pixels(&pix)
    }

    /// A page with one red square and, optionally, one more node on top carrying `effect` (no fill,
    /// so a BackgroundBlur shows the backdrop through it).
    fn page_with_effect(effect: Option<figcraft_doc::EffectKind>, cover: bool) -> (Document, NodeId) {
        use figcraft_color::Paint;
        use figcraft_doc::{Effect, NodeKind};
        let mut doc = Document::new("test");
        let page = doc.add_page("p");
        let red = doc.create(page, NodeKind::Rectangle, "Red", 80.0, 80.0, 100.0, 100.0).unwrap();
        doc.node_mut(red).unwrap().fills = vec![Paint::solid(figcraft_color::Color::new(1.0, 0.0, 0.0, 1.0))];
        if let Some(kind) = effect {
            // A cover over the square's lower-right edge; effects on it blur what is behind. The
            // cover is left transparent (no fill) so the backdrop shows through it.
            let top = if cover {
                let t = doc.create(page, NodeKind::Rectangle, "Top", 120.0, 120.0, 100.0, 100.0).unwrap();
                doc.node_mut(t).unwrap().fills = Vec::new();
                t
            } else {
                red
            };
            doc.node_mut(top).unwrap().effects.push(Effect { visible: true, kind });
        }
        (doc, page)
    }
}
