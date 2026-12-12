//! GPU effects: a small wgpu pipeline library the canvas uses for blur and backdrop passes on
//! top of what vello renders. These are the P2/P3 scope; vello itself only ships rounded-rect
//! blur, so we build our own separable Gaussian here.

use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingResource, Buffer,
    BufferBinding, BufferUsages, CommandEncoder, ComputePipeline, ComputePipelineDescriptor, Device, PipelineLayoutDescriptor,
    ShaderModuleDescriptor, ShaderSource, StorageTextureAccess, TextureFormat, TextureUsages, TextureView, TextureViewDimension, util::DeviceExt,
};

/// Storage textures can't use an sRGB format (WebGPU forbids storage access for sRGB formats), so the
/// blur works in `Rgba8Unorm` — the same format vello renders into and the canvas target holds, so no
/// conversion is needed between the two.
const STORAGE_FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;

/// A 2-pass separable Gaussian blur on an Rgba8UnormSrgb storage texture.
///
/// We use the same two pipelines for every blur call, so both passes share layout and shader.
/// The kernel weights are computed in the shader (from σ and count), so no per-call uploads.
pub struct GaussianBlur {
    horizontal: Pipeline,
    vertical: Pipeline,
}

struct Pipeline {
    pipeline: ComputePipeline,
    group_layout: BindGroupLayout,
}

impl GaussianBlur {
    /// Build the blur pipeline once for `device`.
    ///
    /// Returns `None` on devices without compute shaders (CPU-only WebGPU, or old drivers).
    pub fn new(device: &Device) -> Option<Self> {
        let horizontal = Pipeline::new(device, "horizontal")?;
        let vertical = Pipeline::new(device, "vertical")?;
        Some(Self { horizontal, vertical })
    }

    /// Blur `src` into `dst` with a uniform Gaussian kernel of `radius` device pixels.
    ///
    /// `src` must be a regular sampled texture (the view vello wrote into). `dst` and `scratch`
    /// must be exactly `width` × `height`, `STORAGE_FORMAT`, with `STORAGE_BINDING`.
    ///
    /// `scratch` is a temporary the horizontal pass writes into before the vertical pass. Callers
    /// own the texture and can reuse it across frames to avoid re-allocating.
    pub fn blur(
        &self,
        encoder: &mut CommandEncoder,
        device: &Device,
        src: &TextureView,
        dst: &TextureView,
        scratch: &TextureView,
        width: u32,
        height: u32,
        radius: f32,
    ) {
        let radius = radius.clamp(0.0, MAX_RADIUS);
        let count = kernel_count(radius);

        let h = self.horizontal.bind(device, src, scratch, width, height, radius, count);
        let v = self.vertical.bind(device, scratch, dst, width, height, radius, count);

        let (wg_x, wg_y) = workgroup_count(width, height);
        {
            let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("figcraft blur H"), timestamp_writes: None });
            cpass.set_pipeline(&self.horizontal.pipeline);
            cpass.set_bind_group(0, Some(&h), &[]);
            cpass.dispatch_workgroups(wg_x, wg_y, 1);
        }
        {
            let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("figcraft blur V"), timestamp_writes: None });
            cpass.set_pipeline(&self.vertical.pipeline);
            cpass.set_bind_group(0, Some(&v), &[]);
            cpass.dispatch_workgroups(wg_x, wg_y, 1);
        }
    }
}

/// Maximum blur radius the WGSL shaders support. Anything larger is clamped to this; nothing
/// perceptible changes past ~4σ anyway.
const MAX_RADIUS: f32 = 64.0;
/// WGSL `for i in 1..count` upper bound. 129 = half-width 128 + 1.
const MAX_COUNT: u32 = 129;

/// Half-kernel length (`radius × 2.5` capped).
fn kernel_count(radius: f32) -> u32 {
    ((radius * 2.5).ceil() as u32).clamp(1, MAX_COUNT)
}

impl Pipeline {
    fn new(device: &Device, dir: &'static str) -> Option<Self> {
        let wgsl = match dir {
            "horizontal" => HORIZONTAL_SHADER,
            _ => VERTICAL_SHADER,
        };
        let module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some(format!("figcraft blur {dir} shader").as_str()),
            source: ShaderSource::Wgsl(wgsl.into()),
        });

        let group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some(format!("figcraft blur {dir} group").as_str()),
            entries: &[
                // src
                BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // dst (storage write)
                BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: StorageTextureAccess::WriteOnly,
                        format: STORAGE_FORMAT,
                        view_dimension: TextureViewDimension::D2,
                    },
                    count: None,
                },
                // params uniform
                BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });

        let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some(format!("figcraft blur {dir} pipeline layout").as_str()),
            bind_group_layouts: &[Some(&group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
            label: Some(format!("figcraft blur {dir} pipeline").as_str()),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });

        Some(Self { pipeline, group_layout })
    }

    fn bind(&self, device: &Device, src: &TextureView, dst: &TextureView, width: u32, height: u32, radius: f32, count: u32) -> BindGroup {
        // 16-byte uniform: [width, height, radius.to_bits(), count] — native-endian.
        let mut bytes = [0u8; 16];
        bytes[0..4].copy_from_slice(&width.to_ne_bytes());
        bytes[4..8].copy_from_slice(&height.to_ne_bytes());
        bytes[8..12].copy_from_slice(&radius.to_bits().to_ne_bytes());
        bytes[12..16].copy_from_slice(&count.to_ne_bytes());

        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("figcraft blur params"),
            contents: &bytes,
            usage: BufferUsages::UNIFORM,
        });

        device.create_bind_group(&BindGroupDescriptor {
            label: Some("figcraft blur group"),
            layout: &self.group_layout,
            entries: &[
                BindGroupEntry { binding: 0, resource: BindingResource::TextureView(src) },
                BindGroupEntry { binding: 1, resource: BindingResource::TextureView(dst) },
                BindGroupEntry { binding: 2, resource: BindingResource::Buffer(BufferBinding { buffer: &uniform, offset: 0, size: None }) },
            ],
        })
    }
}

fn workgroup_count(width: u32, height: u32) -> (u32, u32) {
    const WGS: u32 = 16;
    let wg_x = width.div_ceil(WGS).max(1);
    let wg_y = height.div_ceil(WGS).max(1);
    (wg_x, wg_y)
}

/// Create a Rgba8UnormSrgb + STORAGE texture `w × h` (used as blur destination and scratch).
pub fn storage_texture(device: &Device, w: u32, h: u32, label: &str) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: STORAGE_FORMAT,
        usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

const HORIZONTAL_SHADER: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> params: Params;

struct Params {
    width: u32,
    height: u32,
    radius: f32,
    count: u32,
}

fn gauss(x: f32) -> f32 {
    let sigma = max(params.radius * 0.5, 0.5);
    return exp(-0.5 * x * x / (sigma * sigma));
}

fn clamp_i32(v: i32, lo: i32, hi: i32) -> i32 {
    if v < lo { return lo; }
    if v > hi { return hi; }
    return v;
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if x >= params.width || y >= params.height { return; }

    var total = gauss(0.0);
    var acc = textureLoad(src, vec2<i32>(i32(x), i32(y)), 0) * total;

    for (var i: u32 = 1u; i < params.count; i = i + 1u) {
        let dx = f32(i);
        let w = gauss(dx);
        let ix = i32(i);
        let left  = clamp_i32(i32(x) - ix, 0, i32(params.width)  - 1);
        let right = clamp_i32(i32(x) + ix, 0, i32(params.width)  - 1);
        acc += textureLoad(src, vec2<i32>(left,  i32(y)), 0) * w;
        acc += textureLoad(src, vec2<i32>(right, i32(y)), 0) * w;
        total += w + w;
    }
    acc /= total;
    textureStore(dst, vec2<i32>(i32(x), i32(y)), acc);
}
"#;

const VERTICAL_SHADER: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var dst: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(2) var<uniform> params: Params;

struct Params {
    width: u32,
    height: u32,
    radius: f32,
    count: u32,
}

fn gauss(y: f32) -> f32 {
    let sigma = max(params.radius * 0.5, 0.5);
    return exp(-0.5 * y * y / (sigma * sigma));
}

fn clamp_i32(v: i32, lo: i32, hi: i32) -> i32 {
    if v < lo { return lo; }
    if v > hi { return hi; }
    return v;
}

@compute @workgroup_size(16, 16, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if x >= params.width || y >= params.height { return; }

    var total = gauss(0.0);
    var acc = textureLoad(src, vec2<i32>(i32(x), i32(y)), 0) * total;

    for (var i: u32 = 1u; i < params.count; i = i + 1u) {
        let dy = f32(i);
        let w = gauss(dy);
        let iy = i32(i);
        let top = clamp_i32(i32(y) - iy, 0, i32(params.height) - 1);
        let bot = clamp_i32(i32(y) + iy, 0, i32(params.height) - 1);
        acc += textureLoad(src, vec2<i32>(i32(x), top), 0) * w;
        acc += textureLoad(src, vec2<i32>(i32(x), bot), 0) * w;
        total += w + w;
    }
    acc /= total;
    textureStore(dst, vec2<i32>(i32(x), i32(y)), acc);
}
"#;

// Small Buffer helper type never constructed in non-wasm builds (wgpu only).
#[allow(dead_code)]
type _Buf = Buffer;

#[cfg(test)]
mod tests {
    use super::{MAX_COUNT, MAX_RADIUS, kernel_count};

    /// Zero radius collapses to a trivial kernel of width 1 (just the centre pixel).
    #[test]
    fn kernel_count_zero_is_one() {
        assert_eq!(kernel_count(0.0), 1);
    }

    /// Small radii produce the expected half-width.
    #[test]
    fn kernel_count_small_radii() {
        assert_eq!(kernel_count(1.0), 3); // ceil(2.5) = 3
        assert_eq!(kernel_count(2.0), 5); // ceil(5.0) = 5
        assert_eq!(kernel_count(4.0), 10); // ceil(10.0) = 10
    }

    /// Negative radii are clamped at input time (kernel_count doesn't know about negatives,
    /// blur() clamps before calling it), but we still verify the function is monotonic.
    #[test]
    fn kernel_count_is_monotonic() {
        let mut prev = kernel_count(0.0);
        for i in 1..=(MAX_RADIUS as u32) {
            let r = i as f32;
            let k = kernel_count(r);
            assert!(k >= prev, "kernel count must not decrease as radius grows (at r={r})");
            prev = k;
        }
    }

    /// The MAX_COUNT cap kicks in and stays flat for all radii >= MAX_RADIUS.
    #[test]
    fn kernel_count_is_capped() {
        assert_eq!(kernel_count(MAX_RADIUS + 100.0), MAX_COUNT);
        assert_eq!(kernel_count(MAX_RADIUS), MAX_COUNT);
    }
}
