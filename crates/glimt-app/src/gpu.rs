//! GPU backend selection (decisions.md D-002).
//!
//! macOS: Metal only. Windows: DX12 only, preferring a hardware adapter and
//! falling back to WARP (Microsoft's software rasterizer, always present on
//! Windows 10/11, reported by wgpu as `DeviceType::Cpu`). No Vulkan or GL
//! backends are compiled in, which keeps the binary smaller and avoids
//! probing extra drivers at startup.

use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
use std::sync::Arc;

/// Builds eframe's wgpu configuration. `force_software` selects the
/// software adapter even when a GPU exists (for testing the fallback).
pub fn configuration(force_software: bool) -> WgpuConfiguration {
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = backends();
    // Ignore WGPU_* env overrides of the power preference; a reader should
    // not spin up a discrete GPU.
    setup.power_preference = wgpu::PowerPreference::LowPower;
    setup.native_adapter_selector = Some(Arc::new(move |adapters, surface| {
        select_adapter(adapters, surface, force_software)
    }));
    if cfg!(windows) {
        // The default reserves memory in large blocks. This lowered the peak
        // in one comparison with WARP, but not reliably (D-014).
        let default = setup.device_descriptor.clone();
        setup.device_descriptor = Arc::new(move |adapter| wgpu::DeviceDescriptor {
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..default(adapter)
        });
    }
    WgpuConfiguration {
        wgpu_setup: WgpuSetup::CreateNew(setup),
        ..Default::default()
    }
}

fn backends() -> wgpu::Backends {
    if cfg!(target_os = "macos") {
        wgpu::Backends::METAL
    } else if cfg!(windows) {
        wgpu::Backends::DX12
    } else {
        wgpu::Backends::PRIMARY
    }
}

/// Lower rank = preferred. Integrated before discrete (lower power, faster
/// to wake), software last.
fn rank(device_type: wgpu::DeviceType, force_software: bool) -> u8 {
    use wgpu::DeviceType as D;
    let r = match device_type {
        D::IntegratedGpu => 0,
        D::DiscreteGpu => 1,
        D::VirtualGpu => 2,
        D::Other => 3,
        D::Cpu => 4,
    };
    match (force_software, device_type) {
        (true, D::Cpu) => 0,
        (true, _) => r + 10,
        _ => r,
    }
}

fn select_adapter(
    adapters: &[wgpu::Adapter],
    surface: Option<&wgpu::Surface<'_>>,
    force_software: bool,
) -> Result<wgpu::Adapter, String> {
    crate::phase("adapters_enumerated");
    let mut usable: Vec<&wgpu::Adapter> = adapters
        .iter()
        .filter(|a| surface.is_none_or(|s| a.is_surface_supported(s)))
        .collect();
    usable.sort_by_key(|a| rank(a.get_info().device_type, force_software));
    for a in adapters {
        let i = a.get_info();
        eprintln!(
            "glimt: adapter candidate: {} ({:?}, {:?})",
            i.name, i.backend, i.device_type
        );
    }
    usable.first().map(|a| (*a).clone()).ok_or_else(|| {
        format!(
            "no usable graphics adapter among {} candidates for backends {:?}",
            adapters.len(),
            backends()
        )
    })
}

/// `glimt --probe-gpu`: times wgpu initialisation without a window, to
/// separate GPU setup cost from window creation in startup measurements.
pub fn probe(force_software: bool) -> Result<String, String> {
    let t0 = std::time::Instant::now();
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: backends(),
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let t_instance = t0.elapsed();
    let adapters = pollster::block_on(instance.enumerate_adapters(backends()));
    let t_enum = t0.elapsed();
    let adapter = select_adapter(&adapters, None, force_software)?;
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .map_err(|e| format!("request_device failed: {e}"))?;
    let t_device = t0.elapsed();
    let (clear, fill) = draw_speed(&device, &queue)?;
    let info = adapter.get_info();
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
    Ok(format!(
        "gpu_probe adapter=\"{}\" backend={:?} type={:?} instance_ms={:.1} enumerate_ms={:.1} device_ms={:.1} clear_ms={clear:.2} fill_ms={fill:.2}",
        info.name,
        info.backend,
        info.device_type,
        ms(t_instance),
        ms(t_enum),
        ms(t_device)
    ))
}

/// Milliseconds to clear an image of 1920 x 1080, and to fill it with a
/// texture as well, without a window. Tells slow drawing from slow presenting.
fn draw_speed(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<(f64, f64), String> {
    const SHADER: &str = "
        @group(0) @binding(0) var image: texture_2d<f32>;
        @vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
            return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
        }
        @fragment fn fragment(@builtin(position) at: vec4f) -> @location(0) vec4f {
            return textureLoad(image, vec2i(at.xy), 0);
        }";
    const FRAMES: u32 = 10;
    let format = wgpu::TextureFormat::Bgra8Unorm;
    let texture = || {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 1920,
                    height: 1080,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default())
    };
    let (source, target) = (texture(), texture());
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: None,
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: None,
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(format.into())],
        }),
        multiview_mask: None,
        cache: None,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&source),
        }],
    });
    let run = |fill: bool| -> Result<f64, String> {
        let t = std::time::Instant::now();
        for _ in 0..FRAMES {
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                if fill {
                    pass.set_pipeline(&pipeline);
                    pass.set_bind_group(0, &group, &[]);
                    pass.draw(0..3, 0..1);
                }
            }
            queue.submit([encoder.finish()]);
            device
                .poll(wgpu::PollType::wait_indefinitely())
                .map_err(|e| format!("poll failed: {e}"))?;
        }
        Ok(t.elapsed().as_secs_f64() * 1e3 / f64::from(FRAMES))
    };
    // The first run includes compiling.
    run(true)?;
    Ok((run(false)?, run(true)?))
}

#[cfg(test)]
mod tests {
    use super::rank;
    use wgpu::DeviceType as D;

    #[test]
    fn hardware_preferred_software_last() {
        assert!(rank(D::IntegratedGpu, false) < rank(D::DiscreteGpu, false));
        assert!(rank(D::DiscreteGpu, false) < rank(D::Cpu, false));
    }

    #[test]
    fn force_software_puts_cpu_first() {
        assert!(rank(D::Cpu, true) < rank(D::IntegratedGpu, true));
        assert!(rank(D::Cpu, true) < rank(D::DiscreteGpu, true));
    }
}
