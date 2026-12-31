//! Present the 3D front-end stage into the acquired swap image.
//!
//! The scene renders at the extent it opened with (the world host has no resize; the game window keeps its extent
//! too). When the swap image has another size, the display route presents the frame into an intermediate image of the
//! frame's size and swap's format (the same route as before), and one full-screen pass samples it so that it covers
//! the swap image: the frame keeps its aspect, is scaled by max(sw / fw, sh / fh) and centred; the overflow is
//! cropped. HOST POLICY (labelled): the retail window renders its stage at the new aspect (more scene, not a crop);
//! this keeps the stage visible until the world host can resize its targets.

use d2r_render::display_capture::FramePresenter;

const SHADER: &str = r#"
struct P { off: vec2<f32>, scale: vec2<f32> };
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
@group(0) @binding(2) var<uniform> p: P;
struct V { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> V {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: V;
    o.pos = vec4<f32>(xy * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(xy.x, 1.0 - xy.y);
    return o;
}
@fragment fn fs(v: V) -> @location(0) vec4<f32> {
    return textureSample(t, s, p.off + v.uv * p.scale);
}
"#;

/// The source rect (uv offset, uv scale) of a `frame`-sized image that covers `swap` (aspect kept, centred).
pub fn cover(frame: [u32; 2], swap: [u32; 2]) -> ([f32; 2], [f32; 2]) {
    let (fw, fh, sw, sh) = (frame[0].max(1) as f32, frame[1].max(1) as f32, swap[0].max(1) as f32, swap[1].max(1) as f32);
    let k = (sw / fw).max(sh / fh);
    let scale = [(sw / k / fw).min(1.), (sh / k / fh).min(1.)];
    ([(1. - scale[0]) / 2., (1. - scale[1]) / 2.], scale)
}

struct Pass {
    image: wgpu::Texture,
    pipeline: wgpu::RenderPipeline,
    params: wgpu::Buffer,
    group: wgpu::BindGroup,
    swap_extent: Option<[u32; 2]>,
}

#[derive(Default)]
pub struct Fit {
    pass: Option<Pass>,
    logged: bool,
}

impl Fit {
    /// Presents `frame` into `swap`: directly when the sizes match, else through the cover pass. True when the swap
    /// image holds the stage.
    pub fn present(&mut self, op: &mut FramePresenter, device: &wgpu::Device, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, frame: &wgpu::Texture, swap: &wgpu::Texture) -> bool {
        if frame.size() == swap.size() {
            return op.present(device, queue, encoder, frame, swap).is_some();
        }
        let format = swap.format();
        if self.pass.as_ref().is_none_or(|p| p.image.size() != frame.size() || p.image.format() != format) {
            self.pass = Some(pass(device, format, frame.size()));
        }
        let p = self.pass.as_mut().expect("made above");
        if op.present(device, queue, encoder, frame, &p.image).is_none() {
            return false;
        }
        let extent = [swap.width(), swap.height()];
        if p.swap_extent != Some(extent) {
            let (off, scale) = cover([frame.width(), frame.height()], extent);
            let mut bytes = [0; 16];
            for (dst, value) in bytes.chunks_exact_mut(4).zip([off[0], off[1], scale[0], scale[1]]) {
                dst.copy_from_slice(&value.to_le_bytes());
            }
            queue.write_buffer(&p.params, 0, &bytes);
            p.swap_extent = Some(extent);
        }
        let target = swap.create_view(&Default::default());
        let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("d2r-client realm stage fit"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_pipeline(&p.pipeline);
        rp.set_bind_group(0, &p.group, &[]);
        rp.draw(0..3, 0..1);
        drop(rp);
        if !self.logged {
            eprintln!("d2r-client realm: the stage frame {:?} covers the resized window {:?} (scaled, centre crop)", [frame.width(), frame.height()], [swap.width(), swap.height()]);
            self.logged = true;
        }
        true
    }
}

fn pass(device: &wgpu::Device, format: wgpu::TextureFormat, size: wgpu::Extent3d) -> Pass {
    let image = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("d2r-client realm stage fit"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        texture_binding_view_dimension: None,
        view_formats: &[],
    });
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("d2r-client realm stage fit"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("d2r-client realm stage fit"),
        layout: None,
        vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("d2r-client realm stage fit"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let params = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("d2r-client realm stage fit"),
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let source = image.create_view(&Default::default());
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("d2r-client realm stage fit"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&source) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
            wgpu::BindGroupEntry { binding: 2, resource: params.as_entire_binding() },
        ],
    });
    Pass { image, pipeline, params, group, swap_extent: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_covers_the_window_with_its_aspect() {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        // same aspect: the whole frame
        let (off, scale) = cover([1600, 900], [1920, 1080]);
        assert!(near(off[0], 0.) && near(off[1], 0.) && near(scale[0], 1.) && near(scale[1], 1.), "{off:?} {scale:?}");
        let (off, scale) = cover([1600, 900], [2400, 1350]);
        assert_eq!((off, scale), ([0., 0.], [1., 1.]), "150% physical extent");
        // a wider window: full width, the middle rows
        let (off, scale) = cover([1600, 900], [1920, 900]);
        assert!(near(scale[0], 1.));
        assert!((scale[1] - 1600. / 1920.).abs() < 1e-6 && (off[1] - (1. - scale[1]) / 2.).abs() < 1e-6);
        // a taller window: full height, the middle columns
        let (off, scale) = cover([1600, 900], [1000, 900]);
        assert!(near(scale[1], 1.));
        assert!((scale[0] - 1000. / 1600.).abs() < 1e-6 && off[0] > 0.);
    }

    /// DX12 check using one image with marker rows, changing the destination extent on the same presenter.
    #[test]
    #[ignore = "needs a Dx12 adapter (GPU run)"]
    fn the_cover_pass_on_the_gpu() {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::DX12;
        let instance = wgpu::Instance::new(desc);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("adapter");
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { label: Some("stage fit test"), ..Default::default() })).expect("device");
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let texture = |w: u32, h: u32, usage: wgpu::TextureUsages| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("stage fit test"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage,
                texture_binding_view_dimension: None,
                view_formats: &[],
            })
        };
        let frame = texture(160, 90, wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING);
        let mut pixels = vec![0u8; 160 * 90 * 4];
        for y in 0..90 {
            for x in 0..160 {
                let c: [u8; 4] = if y < 5 { [0, 255, 0, 255] } else if x < 80 { [255, 0, 0, 255] } else { [0, 0, 255, 255] };
                pixels[(y * 160 + x) * 4..][..4].copy_from_slice(&c);
            }
        }
        queue.write_texture(frame.as_image_copy(), &pixels, wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(160 * 4), rows_per_image: None }, frame.size());
        let mut fit = Fit::default();
        let mut op = FramePresenter::default();
        for (w, h, top) in [
            (160, 90, [0, 255, 0, 255]),
            (192, 90, [255, 0, 0, 255]),
            (100, 90, [0, 255, 0, 255]),
            (240, 135, [0, 255, 0, 255]),
            (160, 90, [0, 255, 0, 255]),
        ] {
            let swap = texture(w, h, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST);
            let mut encoder = device.create_command_encoder(&Default::default());
            assert!(fit.present(&mut op, &device, &queue, &mut encoder, &frame, &swap), "presented {w}x{h}");
            let pitch = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let read = device.create_buffer(&wgpu::BufferDescriptor { label: None, size: u64::from(pitch * h), usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
            encoder.copy_texture_to_buffer(swap.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &read, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(pitch), rows_per_image: None } }, swap.size());
            queue.submit([encoder.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            read.slice(..).map_async(wgpu::MapMode::Read, move |r| { let _ = tx.send(r); });
            device.poll(wgpu::PollType::wait_indefinitely()).expect("readback poll");
            rx.recv().expect("map callback").expect("map success");
            let data = read.slice(..).get_mapped_range().expect("mapped");
            let at = |x, y| <[u8; 4]>::try_from(&data[(y * pitch + x * 4) as usize..][..4]).unwrap();
            assert_eq!(at(w / 16, 0), top, "top marker at {w}x{h}");
            assert_eq!(at(w * 15 / 16, h / 2), [0, 0, 255, 255]);
            assert_eq!(at(w / 16, h - 1), [255, 0, 0, 255]);
        }
        let errors: Vec<String> = pollster::block_on(scope.pop()).into_iter().map(|e| e.to_string()).collect();
        assert!(errors.is_empty(), "{errors:?}");
    }
}
