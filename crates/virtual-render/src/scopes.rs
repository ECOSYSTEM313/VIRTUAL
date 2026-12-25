//! A small copy of the finished program for measuring it on the processor.

use crate::{
    PROGRAM_FORMAT, PresentationOptions, ProgramPresenter, ProgramReadback, ProgramTarget,
    ReadbackFrame,
};

/// Width of the copy. Its height follows the program's shape.
const WIDTH: u32 = 320;

pub struct ProgramTap {
    presenter: ProgramPresenter,
    program_extent: [u32; 2],
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    readback: ProgramReadback,
}

impl ProgramTap {
    pub fn new(device: &wgpu::Device, program: &ProgramTarget) -> Self {
        let program_extent = program.extent();
        let [width, height] = program_extent;
        let extent = [WIDTH, (WIDTH * height).div_ceil(width).clamp(1, 4 * WIDTH)];
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("virtual-program-tap"),
            size: wgpu::Extent3d {
                width: extent[0],
                height: extent[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PROGRAM_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Self {
            presenter: ProgramPresenter::new(device, program, PROGRAM_FORMAT),
            program_extent,
            view: texture.create_view(&Default::default()),
            texture,
            readback: ProgramReadback::new(device, extent),
        }
    }

    /// Whether the copy still has the program's shape. A program of another
    /// size needs a new tap.
    pub fn fits(&self, program: &ProgramTarget) -> bool {
        self.program_extent == program.extent()
    }

    /// Records a copy of the program as it stands in `encoder`.
    pub fn capture(&mut self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder) {
        let extent = self.readback.extent();
        self.presenter.draw(
            queue,
            encoder,
            &self.view,
            extent,
            PresentationOptions::default(),
        );
        self.readback.capture(encoder, &self.texture);
    }

    /// Hands out the copies that have arrived since.
    pub fn poll(&mut self, device: &wgpu::Device, deliver: impl FnMut(ReadbackFrame<'_>)) {
        self.readback.poll(device, deliver);
    }
}
