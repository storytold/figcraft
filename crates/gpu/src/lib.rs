//! GPU work for the canvas: a GPU rasterizer draws a page's shapes into a texture egui can sample
//! ([`canvas`], [`scene`]) and a small set of GPU shaders run blur and backdrop passes on top
//! ([`fx`]). The renderer keeps its CPU paths for exports, tests, the browser and machines
//! without an adapter — the canvas installs this only when its window has a wgpu device.
//!
//! P2/P3 scope: [`scene::Builder`] draws shapes, vectors, booleans, text, image/pattern fills,
//! gradients, per-paint blend and per-node opacity/blend, and (new in P2/P3) uniform layer blur,
//! drop shadow (outline-based, offset + blur + tint + blend) and uniform background blur. Each
//! effect node is separated into its own sub-scene before vello renders; the GPU canvas blurs
//! that sub-scene on a wgpu compute pass, then composites the blurred image at the right place.
//! Every other effect type — inner shadow, progressive blur, noise, texture, glass, shader — and
//! every mask and plus-darker blend is still refused, so the frame falls back to the CPU.

pub mod canvas;
pub mod fx;
pub mod scene;

/// Give the canvas the window's GPU (once; later calls do nothing). Returns whether the GPU canvas
/// is available.
pub fn install(device: &wgpu::Device, queue: &wgpu::Queue) -> bool {
    canvas::install(device, queue)
}
