//! Draws generators on the graphics card.
//!
//! Each deck's worker thread owns one [`Painter`] and hands finished textures
//! to the mixer, which shows them without another copy. All painters share
//! the device and one set of pipelines. Anything that goes wrong comes back
//! as an error, after which the worker goes on with the processor.

use std::any::Any;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};
use virtual_generate::{
    CAMERA_DISTANCE, Drawing, FieldPicture, Lines, MAX_STEPS_PER_LINE, PALETTE_ENTRIES, Painted,
    Picture, Shade,
};
use virtual_media::{GeneratorPainter, PainterFactory};

const LIGHT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const CHEMICALS: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;
/// Finished bytes are written as they are and read as sRGB, like uploads.
const WRITTEN: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const SHOWN: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Glow is worked out on a picture this many times smaller.
const GLOW_SHRINK: u32 = 4;
/// Enough `vec4`s for any field: the cell table and spectrum are largest.
const FIELD_DATA: usize = 1088;
/// Frames the card may be behind before the worker waits for it.
const MOST_AHEAD: u32 = 2;
/// A card silent for this long counts as gone.
const PATIENCE: Duration = Duration::from_secs(2);
const SEGMENT_BYTES: usize = size_of::<[f32; 12]>();

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameUniform {
    size: [f32; 4],
    turn: [[f32; 4]; 3],
    center: [f32; 4],
    lens: [f32; 4],
    trace: [f32; 4],
    echoes: [[f32; 4]; 6],
    finish: [f32; 4],
    place: [f32; 4],
    aspect: [f32; 4],
    shade: [[f32; 4]; 4],
    palette: [[f32; 4]; PALETTE_ENTRIES],
}

/// A finished picture. Once nobody else holds it, its painter draws over it.
pub(crate) struct GeneratorTexture {
    texture: wgpu::Texture,
    target: wgpu::TextureView,
    pub(crate) view: wgpu::TextureView,
    pub(crate) extent: [u32; 2],
}

/// Makes painters for the decks of one device.
#[derive(Clone)]
pub struct GeneratorCanvas {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Built by the first deck that needs it.
    pipelines: Arc<OnceLock<Result<Arc<Pipelines>, String>>>,
}

impl GeneratorCanvas {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self {
            device: device.clone(),
            queue: queue.clone(),
            pipelines: Arc::default(),
        }
    }

    pub fn painter(&self) -> Result<Box<dyn GeneratorPainter>, String> {
        let pipelines = self
            .pipelines
            .get_or_init(|| guarded(&self.device, || Pipelines::new(&self.device)).map(Arc::new))
            .clone()?;
        guarded(&self.device, || {
            Painter::new(self.device.clone(), self.queue.clone(), pipelines)
        })
        .map(|painter| Box::new(painter) as _)
    }

    /// For [`virtual_media::DeckDecoder::set_generator_painter`].
    pub fn factory(&self) -> PainterFactory {
        let canvas = self.clone();
        Arc::new(move || canvas.painter())
    }
}

/// Runs `work` and turns whatever the device complains about into an error.
/// Error scopes belong to the calling thread, so other decks and the mixer
/// keep their own.
fn guarded<T>(device: &wgpu::Device, work: impl FnOnce() -> T) -> Result<T, String> {
    let scopes = [
        wgpu::ErrorFilter::Validation,
        wgpu::ErrorFilter::OutOfMemory,
        wgpu::ErrorFilter::Internal,
    ]
    .map(|filter| device.push_error_scope(filter));
    let result = work();
    let mut problem = None;
    for scope in scopes.into_iter().rev() {
        if let Some(error) = pollster::block_on(scope.pop()) {
            problem.get_or_insert(error.to_string());
        }
    }
    problem.map_or(Ok(result), Err)
}

struct Pipelines {
    frame_layout: wgpu::BindGroupLayout,
    picture_layout: wgpu::BindGroupLayout,
    blur_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    keep: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    plasma: wgpu::RenderPipeline,
    liquid: wgpu::RenderPipeline,
    julia: wgpu::RenderPipeline,
    cells: wgpu::RenderPipeline,
    reaction: wgpu::RenderPipeline,
    stain: wgpu::RenderPipeline,
    react: wgpu::RenderPipeline,
    mirror: wgpu::RenderPipeline,
    shrink: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    finish: wgpu::RenderPipeline,
}

fn shader_source() -> String {
    // Shared with the processor's painter, so they cannot drift apart.
    format!(
        "const CAMERA_DISTANCE: f32 = {CAMERA_DISTANCE:?};\n\
         const MAX_STEPS: f32 = {MAX_STEPS_PER_LINE:?};\n{}",
        include_str!("../shaders/generator.wgsl")
    )
}

impl Pipelines {
    fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("generator-shader"),
            source: wgpu::ShaderSource::Wgsl(shader_source().into()),
        });
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let uniform = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let texture = |filterable| wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let frame_layout = layout(
            "generator-frame-layout",
            &[entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, uniform)],
        );
        let picture_layout = layout(
            "generator-picture-layout",
            &[
                entry(0, fragment, texture(true)),
                entry(1, fragment, texture(true)),
                entry(2, fragment, texture(true)),
                entry(
                    3,
                    fragment,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(
                    4,
                    fragment,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(5, fragment, texture(false)),
            ],
        );
        let blur_layout = layout("generator-blur-layout", &[entry(0, fragment, uniform)]);
        let pipeline_layout = |groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("generator-pipeline-layout"),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let whole = pipeline_layout(&[Some(&frame_layout), Some(&picture_layout)]);
        let blurred = pipeline_layout(&[
            Some(&frame_layout),
            Some(&picture_layout),
            Some(&blur_layout),
        ]);
        let lines = pipeline_layout(&[Some(&frame_layout)]);
        let segments = wgpu::VertexBufferLayout {
            array_stride: SEGMENT_BYTES as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
        };
        let one = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let add = Some(wgpu::BlendState {
            color: one,
            alpha: one,
        });
        let build = |layout: &wgpu::PipelineLayout,
                     vertex: &str,
                     buffers: &[wgpu::VertexBufferLayout],
                     entry: &str,
                     format,
                     blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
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
        let simple = |entry, format, blend| build(&whole, "vs_whole", &[], entry, format, blend);
        Self {
            keep: simple("fs_keep", LIGHT, None),
            line: build(&lines, "vs_line", &[segments], "fs_line", LIGHT, add),
            plasma: simple("fs_plasma", LIGHT, add),
            liquid: simple("fs_liquid", LIGHT, add),
            julia: simple("fs_julia", LIGHT, add),
            cells: simple("fs_cells", LIGHT, add),
            reaction: simple("fs_reaction", LIGHT, add),
            stain: simple("fs_stain", CHEMICALS, None),
            react: simple("fs_react", CHEMICALS, None),
            mirror: simple("fs_mirror", LIGHT, None),
            shrink: simple("fs_shrink", LIGHT, None),
            blur: build(&blurred, "vs_whole", &[], "fs_blur", LIGHT, None),
            finish: simple("fs_finish", WRITTEN, None),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("generator-sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            frame_layout,
            picture_layout,
            blur_layout,
        }
    }
}

fn target(
    device: &wgpu::Device,
    label: &str,
    [width, height]: [u32; 2],
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

/// The light of this frame and the last one.
struct Light {
    extent: [u32; 2],
    views: [wgpu::TextureView; 2],
    /// Which of the two holds the newest picture.
    newest: usize,
}

struct Glow {
    /// A place to turn around in, the close glow and the wide one.
    views: [wgpu::TextureView; 3],
    /// Along rows and columns, close and wide.
    blurs: [wgpu::BindGroup; 4],
}

struct Chemicals {
    size: [usize; 2],
    views: [wgpu::TextureView; 2],
    groups: [wgpu::BindGroup; 2],
    newest: usize,
}

struct Reader {
    extent: [u32; 2],
    buffer: wgpu::Buffer,
}

struct Painter {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipelines: Arc<Pipelines>,
    frame: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    field_data: wgpu::Buffer,
    /// Stands in for textures a pass does not read.
    blank: wgpu::TextureView,
    blank_chemicals: wgpu::TextureView,
    segments: Option<wgpu::Buffer>,
    revision: Option<u64>,
    packed: Vec<[f32; 12]>,
    light: Option<Light>,
    mirrored: Option<wgpu::TextureView>,
    glow: Option<Glow>,
    chemicals: Option<Chemicals>,
    pictures: Vec<Arc<GeneratorTexture>>,
    reader: Option<Reader>,
    /// Frames handed to the card and not finished yet.
    ahead: Arc<AtomicU32>,
}

impl Painter {
    fn new(device: wgpu::Device, queue: wgpu::Queue, pipelines: Arc<Pipelines>) -> Self {
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let frame = buffer(
            "generator-frame",
            size_of::<FrameUniform>(),
            wgpu::BufferUsages::UNIFORM,
        );
        let field_data = buffer(
            "generator-field-data",
            FIELD_DATA * size_of::<[f32; 4]>(),
            wgpu::BufferUsages::STORAGE,
        );
        let frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("generator-frame"),
            layout: &pipelines.frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame.as_entire_binding(),
            }],
        });
        Self {
            blank: target(&device, "generator-blank", [1, 1], LIGHT),
            blank_chemicals: target(&device, "generator-blank-field", [1, 1], CHEMICALS),
            frame,
            frame_group,
            field_data,
            segments: None,
            revision: None,
            packed: Vec::new(),
            light: None,
            mirrored: None,
            glow: None,
            chemicals: None,
            pictures: Vec::new(),
            reader: None,
            ahead: Arc::default(),
            pipelines,
            queue,
            device,
        }
    }

    /// Waits until `done`, without the blocking wait of the device: that one
    /// would hold up the mixer's thread as well.
    fn wait(&self, done: impl Fn() -> bool) -> Result<(), String> {
        let started = Instant::now();
        while !done() {
            self.device
                .poll(wgpu::PollType::Poll)
                .map_err(|error| error.to_string())?;
            if done() {
                break;
            }
            if started.elapsed() > PATIENCE {
                return Err("the graphics card stopped answering".to_owned());
            }
            std::thread::sleep(Duration::from_micros(250));
        }
        Ok(())
    }

    fn draw(
        &mut self,
        picture: &Picture,
        read_back: bool,
    ) -> Result<(Arc<GeneratorTexture>, Painted), String> {
        let extent = picture.extent;
        let limit = self.device.limits().max_texture_dimension_2d;
        if extent.contains(&0) || extent.iter().any(|side| *side > limit) {
            return Err(format!("{}×{} is too large", extent[0], extent[1]));
        }
        let fresh_light = self.prepare(picture);
        let output = self.output(extent);
        self.write_frame(picture);
        let painted = match &picture.drawing {
            Drawing::Lines(lines) => {
                self.write_segments(lines)?;
                Painted {
                    drawn: lines.revealed as u32,
                    graphics_card: true,
                    ..Default::default()
                }
            }
            Drawing::Field(field) => {
                self.write_field(field);
                Painted {
                    grid: extent.map(|side| side as u16),
                    graphics_card: true,
                    ..Default::default()
                }
            }
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("generator"),
            });
        if let Drawing::Field(FieldPicture {
            shade: Shade::Reaction(reaction),
            ..
        }) = &picture.drawing
        {
            self.react(&mut encoder, reaction);
        }
        self.gather(&mut encoder, picture, fresh_light);
        self.complete(&mut encoder, picture, &output);
        if read_back {
            self.copy_out(&mut encoder, &output);
        }
        self.ahead.fetch_add(1, Ordering::AcqRel);
        let ahead = Arc::clone(&self.ahead);
        encoder.on_submitted_work_done(move || {
            ahead.fetch_sub(1, Ordering::AcqRel);
        });
        self.queue.submit([encoder.finish()]);
        Ok((output, painted))
    }

    /// Has every texture this picture needs. Returns whether there is no
    /// earlier light to build on.
    fn prepare(&mut self, picture: &Picture) -> bool {
        let extent = picture.extent;
        let device = &self.device;
        let resized = self
            .light
            .as_ref()
            .is_none_or(|light| light.extent != extent);
        if resized {
            self.light = Some(Light {
                extent,
                views: [(); 2].map(|()| target(device, "generator-light", extent, LIGHT)),
                newest: 0,
            });
            self.mirrored = None;
            self.glow = None;
        }
        if picture.wedges > 1 && self.mirrored.is_none() {
            self.mirrored = Some(target(device, "generator-mirrored", extent, LIGHT));
        }
        if picture.glow > 0.0 && self.glow.is_none() {
            self.glow = Some(self.make_glow(extent));
        }
        resized || picture.fresh
    }

    fn make_glow(&self, extent: [u32; 2]) -> Glow {
        let small = extent.map(|side| side.div_ceil(GLOW_SHRINK));
        let reach = (small[0].min(small[1]) as f32 / 90.0).max(1.0);
        let close = reach.round() as i32;
        let wide = (reach * 5.0).round() as i32;
        let blur = |direction: [i32; 2], reach: i32| {
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("generator-blur"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(
                &buffer,
                0,
                bytemuck::bytes_of(&[direction[0], direction[1], reach, 0]),
            );
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("generator-blur"),
                layout: &self.pipelines.blur_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            })
        };
        Glow {
            views: [(); 3].map(|()| target(&self.device, "generator-glow", small, LIGHT)),
            blurs: [
                blur([1, 0], close),
                blur([0, 1], close),
                blur([1, 0], wide),
                blur([0, 1], wide),
            ],
        }
    }

    /// A texture nobody is looking at any more, or a new one. The worker and
    /// the mixer hold on to a handful at most.
    fn output(&mut self, extent: [u32; 2]) -> Arc<GeneratorTexture> {
        self.pictures.retain(|picture| picture.extent == extent);
        if let Some(free) = self
            .pictures
            .iter_mut()
            .find_map(|picture| Arc::get_mut(picture).is_some().then(|| Arc::clone(picture)))
        {
            return free;
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("generator-picture"),
            size: wgpu::Extent3d {
                width: extent[0],
                height: extent[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SHOWN,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[WRITTEN],
        });
        let picture = Arc::new(GeneratorTexture {
            target: texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(WRITTEN),
                ..Default::default()
            }),
            view: texture.create_view(&wgpu::TextureViewDescriptor {
                usage: Some(wgpu::TextureUsages::TEXTURE_BINDING),
                ..Default::default()
            }),
            texture,
            extent,
        });
        self.pictures.push(Arc::clone(&picture));
        picture
    }

    fn write_frame(&self, picture: &Picture) {
        let [width, height] = picture.extent.map(|side| side as f32);
        let mut frame = FrameUniform {
            size: [width, height, picture.keep, picture.exposure],
            finish: [
                picture.glow,
                picture.wedges as f32,
                f32::from(picture.transparent),
                0.0,
            ],
            palette: picture.palette.map(|[r, g, b]| [r, g, b, 0.0]),
            ..Zeroable::zeroed()
        };
        match &picture.drawing {
            Drawing::Lines(lines) => {
                let camera = &lines.camera;
                frame.turn = camera.turn.rows().map(|row| [row.x, row.y, row.z, 0.0]);
                let center = camera.center;
                frame.center = [center.x, center.y, center.z, camera.inverse_radius];
                frame.lens = [
                    camera.pixels_per_unit,
                    camera.perspective,
                    camera.depth_fade,
                    lines.width,
                ];
                let trace = lines.trace;
                frame.trace = [trace.length, trace.heads as f32, trace.spread, trace.phase];
                for (slot, echo) in frame.echoes.iter_mut().flatten().zip(lines.echoes) {
                    *slot = echo;
                }
            }
            Drawing::Field(field) => {
                let (sin, cos) = field.spin.sin_cos();
                let [x, y] = field.aspect;
                let inverse_zoom = 1.0 / field.zoom;
                frame.place = [sin, cos, inverse_zoom, field.reveal];
                frame.aspect = [x, y, (x * x + y * y).sqrt() * inverse_zoom, 0.0];
                frame.shade = shade_numbers(&field.shade);
            }
        }
        self.queue
            .write_buffer(&self.frame, 0, bytemuck::bytes_of(&frame));
    }

    /// Fixed shapes stay on the card until they change; turning, zooming and
    /// colouring them needs no new data.
    fn write_segments(&mut self, lines: &Lines) -> Result<(), String> {
        if self.revision == Some(lines.revision) || lines.segments.is_empty() {
            return Ok(());
        }
        self.packed.clear();
        self.packed.extend(lines.segments.iter().map(|segment| {
            let (start, end, [from, to, offset]) = (segment.start, segment.end, segment.trace);
            [
                start.x,
                start.y,
                start.z,
                segment.t,
                end.x,
                end.y,
                end.z,
                segment.level,
                from,
                to,
                offset,
                segment.echo as f32,
            ]
        }));
        let bytes: &[u8] = bytemuck::cast_slice(&self.packed);
        let size = bytes.len() as u64;
        if size > self.device.limits().max_buffer_size {
            return Err("too many lines for the graphics card".to_owned());
        }
        if self
            .segments
            .as_ref()
            .is_none_or(|buffer| buffer.size() < size)
        {
            self.segments = Some(self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("generator-segments"),
                size: size.next_power_of_two(),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        if let Some(buffer) = &self.segments {
            self.queue.write_buffer(buffer, 0, bytes);
        }
        self.revision = Some(lines.revision);
        Ok(())
    }

    fn write_field(&self, field: &FieldPicture) {
        let mut data: Vec<[f32; 4]> = match &field.shade {
            Shade::Plasma(_) | Shade::Julia(_) => return,
            Shade::Liquid(liquid) => liquid.drops.clone(),
            Shade::Cells(cells) => cells
                .points
                .iter()
                .map(|[x, y, tone]| [*x, *y, *tone, 0.0])
                .chain(
                    cells
                        .spectrum
                        .chunks_exact(4)
                        .map(|bins| [bins[0], bins[1], bins[2], bins[3]]),
                )
                .collect(),
            Shade::Reaction(reaction) => reaction
                .stains
                .iter()
                .map(|stain| {
                    let [x, y] = stain.center.map(|side| side as f32);
                    [x, y, stain.radius, 0.0]
                })
                .collect(),
        };
        data.truncate(FIELD_DATA);
        self.queue
            .write_buffer(&self.field_data, 0, bytemuck::cast_slice(&data));
    }

    fn picture_group(
        &self,
        picture: &wgpu::TextureView,
        glow: Option<[&wgpu::TextureView; 2]>,
        chemicals: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let [close, wide] = glow.unwrap_or([&self.blank; 2]);
        let view = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("generator-picture"),
            layout: &self.pipelines.picture_layout,
            entries: &[
                view(0, picture),
                view(1, close),
                view(2, wide),
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.pipelines.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: self.field_data.as_entire_binding(),
                },
                view(5, chemicals),
            ],
        })
    }

    fn whole<'a>(
        &self,
        encoder: &'a mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        pipeline: &wgpu::RenderPipeline,
        group: &wgpu::BindGroup,
    ) -> wgpu::RenderPass<'a> {
        let mut pass = begin(encoder, view);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.frame_group, &[]);
        pass.set_bind_group(1, group, &[]);
        pass
    }

    /// Brings the chemicals up to this frame.
    fn react(&mut self, encoder: &mut wgpu::CommandEncoder, reaction: &virtual_generate::Reaction) {
        if self
            .chemicals
            .as_ref()
            .is_none_or(|chemicals| chemicals.size != reaction.size)
        {
            let size = reaction.size.map(|side| side as u32);
            let views =
                [(); 2].map(|()| target(&self.device, "generator-chemicals", size, CHEMICALS));
            let groups = [0, 1].map(|index| self.picture_group(&self.blank, None, &views[index]));
            self.chemicals = Some(Chemicals {
                size: reaction.size,
                views,
                groups,
                newest: 0,
            });
        }
        let Some(mut chemicals) = self.chemicals.take() else {
            return;
        };
        let mut run = |pipeline: &wgpu::RenderPipeline| {
            let from = chemicals.newest;
            chemicals.newest = 1 - from;
            self.whole(
                encoder,
                &chemicals.views[1 - from],
                pipeline,
                &chemicals.groups[from],
            )
            .draw(0..3, 0..1);
        };
        if reaction.fresh || !reaction.stains.is_empty() {
            run(&self.pipelines.stain);
        }
        for _ in 0..reaction.steps {
            run(&self.pipelines.react);
        }
        self.chemicals = Some(chemicals);
    }

    /// Adds this frame's light to what is left of the last one.
    fn gather(&mut self, encoder: &mut wgpu::CommandEncoder, picture: &Picture, fresh: bool) {
        let Some(mut light) = self.light.take() else {
            return;
        };
        let last = light.newest;
        light.newest = 1 - last;
        let chemicals = self
            .chemicals
            .as_ref()
            .map_or(&self.blank_chemicals, |chemicals| {
                &chemicals.views[chemicals.newest]
            });
        let group = self.picture_group(&light.views[last], None, chemicals);
        let pipelines = &self.pipelines;
        let mut pass = self.whole(encoder, &light.views[light.newest], &pipelines.keep, &group);
        if picture.keep > 0.0 && !fresh {
            pass.draw(0..3, 0..1);
        }
        match &picture.drawing {
            Drawing::Lines(lines) => {
                if let Some(segments) = &self.segments
                    && lines.revealed > 0
                {
                    let stretches = if lines.trace.length >= 1.0 {
                        1
                    } else {
                        lines.trace.heads * 2
                    };
                    pass.set_pipeline(&pipelines.line);
                    pass.set_vertex_buffer(0, segments.slice(..));
                    pass.draw(0..6 * stretches, 0..lines.revealed as u32);
                }
            }
            Drawing::Field(field) => {
                pass.set_pipeline(match field.shade {
                    Shade::Plasma(_) => &pipelines.plasma,
                    Shade::Liquid(_) => &pipelines.liquid,
                    Shade::Julia(_) => &pipelines.julia,
                    Shade::Cells(_) => &pipelines.cells,
                    Shade::Reaction(_) => &pipelines.reaction,
                });
                pass.draw(0..3, 0..1);
            }
        }
        drop(pass);
        self.light = Some(light);
    }

    /// Mirrors, adds the glow and writes the finished picture.
    fn complete(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        picture: &Picture,
        output: &GeneratorTexture,
    ) {
        let Some(light) = &self.light else {
            return;
        };
        let pipelines = &self.pipelines;
        let mut source = &light.views[light.newest];
        if let Some(mirrored) = self.mirrored.as_ref().filter(|_| picture.wedges > 1) {
            let group = self.picture_group(source, None, &self.blank_chemicals);
            self.whole(encoder, mirrored, &pipelines.mirror, &group)
                .draw(0..3, 0..1);
            source = mirrored;
        }
        let glow = self.glow.as_ref().filter(|_| picture.glow > 0.0);
        if let Some(Glow { views, blurs }) = glow {
            let group = self.picture_group(source, None, &self.blank_chemicals);
            self.whole(encoder, &views[1], &pipelines.shrink, &group)
                .draw(0..3, 0..1);
            let groups = [0, 1, 2]
                .map(|index| self.picture_group(&views[index], None, &self.blank_chemicals));
            // Twice along rows and columns looks round. The wide glow starts
            // from the close one.
            for (from, to, blur) in [
                (1, 0, 0),
                (0, 1, 1),
                (1, 0, 0),
                (0, 1, 1),
                (1, 0, 2),
                (0, 2, 3),
                (2, 0, 2),
                (0, 2, 3),
            ] {
                let mut pass = self.whole(encoder, &views[to], &pipelines.blur, &groups[from]);
                pass.set_bind_group(2, &blurs[blur], &[]);
                pass.draw(0..3, 0..1);
            }
        }
        let group = self.picture_group(
            source,
            glow.map(|glow| [&glow.views[1], &glow.views[2]]),
            &self.blank_chemicals,
        );
        self.whole(encoder, &output.target, &pipelines.finish, &group)
            .draw(0..3, 0..1);
    }

    fn copy_out(&mut self, encoder: &mut wgpu::CommandEncoder, output: &GeneratorTexture) {
        let [width, height] = output.extent;
        let stride = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        if self
            .reader
            .as_ref()
            .is_none_or(|reader| reader.extent != output.extent)
        {
            self.reader = Some(Reader {
                extent: output.extent,
                buffer: self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("generator-read-back"),
                    size: u64::from(stride) * u64::from(height),
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
            });
        }
        if let Some(reader) = &self.reader {
            encoder.copy_texture_to_buffer(
                output.texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &reader.buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(stride),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    fn read(&self, pixels: &mut [u8]) -> Result<(), String> {
        const WAITING: u32 = 0;
        const READY: u32 = 1;
        let Some(reader) = &self.reader else {
            return Err("nothing was copied".to_owned());
        };
        let state = Arc::new(AtomicU32::new(WAITING));
        let seen = Arc::clone(&state);
        reader
            .buffer
            .map_async(wgpu::MapMode::Read, .., move |result| {
                seen.store(
                    if result.is_ok() { READY } else { READY + 1 },
                    Ordering::Release,
                );
            });
        self.wait(|| state.load(Ordering::Acquire) != WAITING)?;
        if state.load(Ordering::Acquire) != READY {
            return Err("the picture could not be read back".to_owned());
        }
        {
            let mapped = reader.buffer.get_mapped_range(..);
            let row = reader.extent[0] as usize * 4;
            let stride = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize);
            for (to, from) in pixels.chunks_exact_mut(row).zip(mapped.chunks(stride)) {
                to.copy_from_slice(&from[..row]);
            }
        }
        reader.buffer.unmap();
        Ok(())
    }
}

impl GeneratorPainter for Painter {
    fn paint(
        &mut self,
        picture: &Picture,
        pixels: Option<&mut [u8]>,
    ) -> Result<(Arc<dyn Any + Send + Sync>, Painted), String> {
        // Never let a slow card fall further and further behind.
        self.wait(|| self.ahead.load(Ordering::Acquire) < MOST_AHEAD)?;
        let device = self.device.clone();
        let (output, painted) = guarded(&device, || self.draw(picture, pixels.is_some()))??;
        if let Some(pixels) = pixels {
            guarded(&device, || self.read(pixels))??;
        }
        Ok((output, painted))
    }
}

fn begin<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("generator"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// The order is the shader's.
fn shade_numbers(shade: &Shade) -> [[f32; 4]; 4] {
    let mut out = [[0.0; 4]; 4];
    match shade {
        Shade::Plasma(plasma) => {
            let [a, b, c, d, e] = plasma.phases;
            let [x, y, z] = plasma.offset;
            out[0] = [plasma.frequency, plasma.fold, plasma.detail, plasma.bass];
            out[1] = [x, y, z, e];
            out[2] = [a, b, c, d];
        }
        Shade::Liquid(liquid) => out[0] = [liquid.drops.len() as f32, liquid.rim, 0.0, 0.0],
        Shade::Julia(julia) => {
            out[0] = [julia.limit as f32, julia.size, julia.drift, 0.0];
            out[1] = [julia.c[0], julia.c[1], 0.0, 0.0];
        }
        Shade::Cells(cells) => out[0] = [cells.frequency, cells.wall, 0.0, 0.0],
        Shade::Reaction(reaction) => {
            let [width, height] = reaction.size.map(|side| side as f32);
            let stains = reaction.stains.len().min(FIELD_DATA) as f32;
            out[0] = [width, height, f32::from(reaction.fresh), stains];
            out[1] = [reaction.feed, reaction.kill, 0.0, 0.0];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shader_is_valid_without_a_graphics_card() {
        let module = naga::front::wgsl::parse_str(&shader_source()).expect("parse");
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("validate");
    }
}
