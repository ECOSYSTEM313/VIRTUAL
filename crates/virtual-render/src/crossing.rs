//! Transitions between two pictures on a deck. The whole four-deck picture is
//! composed once with each side in place and the results are mixed, so blend
//! modes, effects and the layers above are right for both clips.

use bytemuck::{Pod, Zeroable};

use crate::{DeckEffects, DeckTransform, MixerParams};

/// How the incoming picture is revealed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CrossingShape {
    #[default]
    Dissolve,
    WipeRight,
    WipeLeft,
    WipeDown,
    WipeUp,
}

/// Which picture a deck shows, and how, on one side of a transition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrossingSide {
    /// One of [`PICTURES`]: 0 is the deck's own decoder.
    pub picture: usize,
    pub level: f32,
    pub transform: DeckTransform,
    pub effects: DeckEffects,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeckCrossing {
    pub deck: usize,
    pub shape: CrossingShape,
    /// 0 shows only `from`, 1 only `to`.
    pub progress: f32,
    /// Width of a wipe's soft edge, as a fraction of the picture.
    pub softness: f32,
    pub from: CrossingSide,
    pub to: CrossingSide,
}

/// Pictures held per deck: its decoder's, and two for a transition or a cut
/// whose decoder is still starting.
pub const PICTURES: usize = 3;

/// Put one combination of sides on the mixer. Bit `n` of `sides` picks the
/// incoming side of crossing `n`.
pub(crate) fn place(
    crossings: &[DeckCrossing],
    sides: usize,
    params: &mut MixerParams,
    pictures: &mut [usize; 4],
) {
    for (index, crossing) in crossings.iter().enumerate() {
        let side = if sides >> index & 1 == 1 {
            &crossing.to
        } else {
            &crossing.from
        };
        params.levels[crossing.deck] = side.level;
        params.transforms[crossing.deck] = side.transform;
        params.effects[crossing.deck] = side.effects;
        // Both sides are pictures, whatever the deck is set to outside.
        params.adjustments[crossing.deck] = false;
        pictures[crossing.deck] = side.picture.min(PICTURES - 1);
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniform {
    decks: [[f32; 4]; 4],
    extent: [f32; 2],
    count: u32,
    _padding: u32,
}

/// Pipelines and targets for one output size.
pub(crate) struct CrossingTargets {
    pub extent: [u32; 2],
    pub side_view: wgpu::TextureView,
    sum_view: wgpu::TextureView,
    uniform: wgpu::Buffer,
    side_group: wgpu::BindGroup,
    sum_group: wgpu::BindGroup,
    side_pipeline: wgpu::RenderPipeline,
    sum_pipeline: wgpu::RenderPipeline,
}

/// Linear light with room to spare, and blendable on every adapter.
const SUM_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

impl CrossingTargets {
    pub fn new(device: &wgpu::Device, extent: [u32; 2], format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("deck-crossing"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/crossing.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("deck-crossing-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("deck-crossing-pipeline-layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry, format, blend, label| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let side_pipeline = pipeline(
            "fs_side",
            SUM_FORMAT,
            Some(wgpu::BlendState {
                color: add,
                alpha: add,
            }),
            "deck-crossing-side-pipeline",
        );
        let sum_pipeline = pipeline("fs_sum", format, None, "deck-crossing-sum-pipeline");
        let view = |format, label| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: extent[0],
                        height: extent[1],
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
        let side_view = view(format, "deck-crossing-side");
        let sum_view = view(SUM_FORMAT, "deck-crossing-sum");
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("deck-crossing-uniform"),
            size: size_of::<Uniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = |view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("deck-crossing-bind-group"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: uniform.as_entire_binding(),
                    },
                ],
            })
        };
        Self {
            extent,
            side_group: group(&side_view),
            sum_group: group(&sum_view),
            side_view,
            sum_view,
            uniform,
            side_pipeline,
            sum_pipeline,
        }
    }

    /// Add the composite in `side_view` to the sum. The uniform is shared, so
    /// every side has to be submitted before the next one is written.
    pub fn add_side(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        crossings: &[DeckCrossing],
        sides: usize,
    ) {
        let mut uniform = Uniform {
            decks: [[0.0; 4]; 4],
            extent: self.extent.map(|side| side as f32),
            count: crossings.len() as u32,
            _padding: 0,
        };
        for (index, (slot, crossing)) in uniform.decks.iter_mut().zip(crossings).enumerate() {
            *slot = [
                crossing.shape as u32 as f32,
                crossing.progress.clamp(0.0, 1.0),
                (sides >> index & 1) as f32,
                crossing.softness.max(1e-6),
            ];
        }
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        let load = if sides == 0 {
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
        } else {
            wgpu::LoadOp::Load
        };
        fullscreen(
            encoder,
            &self.sum_view,
            load,
            &self.side_pipeline,
            &self.side_group,
        );
    }

    pub fn finish(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        fullscreen(
            encoder,
            target,
            wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            &self.sum_pipeline,
            &self.sum_group,
        );
    }
}

fn fullscreen(
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("deck-crossing-pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod tests {
    #[test]
    fn crossing_shader_parses_and_validates_without_a_gpu_adapter() {
        let module = naga::front::wgsl::parse_str(include_str!("../shaders/crossing.wgsl"))
            .expect("crossing WGSL parses");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("crossing WGSL validates");
    }
}
