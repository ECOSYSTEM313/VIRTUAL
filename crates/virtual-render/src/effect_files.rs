//! Pictures and lookup tables that effects read, loaded in the background.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

use virtual_graph::EffectFiles;
use virtual_media::FfmpegVideoDecoder;

use crate::lut::ColorLut;

/// Draws a file stays loaded after the last effect that read it.
const KEPT_FOR: u64 = 600;
/// How often files are checked for changes on disk.
const CHECK_EVERY: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum EffectFileKind {
    Picture,
    Lut,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EffectFileStatus {
    Loading,
    Ready,
    /// Why it could not be read. The last version that could stays in use.
    Failed(String),
}

type Key = (EffectFileKind, PathBuf);

struct Entry {
    view: Option<wgpu::TextureView>,
    status: EffectFileStatus,
    last_used: u64,
}

struct Loaded {
    key: Key,
    result: Result<wgpu::TextureView, String>,
}

enum Command {
    Watch(Key),
    Forget(Key),
}

/// The files of one device's effects. An effect whose file is missing or
/// still loading runs without it.
pub(crate) struct FileStore {
    entries: HashMap<Key, Entry>,
    draws: u64,
    commands: Option<Sender<Command>>,
    loaded: Receiver<Loaded>,
    worker: Option<JoinHandle<()>>,
    /// Bound where there is no picture: transparent.
    pub no_picture: wgpu::TextureView,
    /// Bound where there is no table: changes nothing.
    pub no_lut: wgpu::TextureView,
}

impl FileStore {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let (commands, commands_rx) = mpsc::channel();
        let (loaded_tx, loaded) = mpsc::channel();
        let no_picture = upload_picture(device, queue, [1, 1], &[0; 4]);
        let no_lut = upload_lut(
            device,
            queue,
            &ColorLut {
                title: String::new(),
                size: 2,
                values: (0..8_u8)
                    .map(|corner| [0, 1, 2].map(|channel| f32::from(corner >> channel & 1)))
                    .collect(),
            },
        );
        let (device, queue) = (device.clone(), queue.clone());
        let worker = thread::Builder::new()
            .name("virtual-effect-files".to_owned())
            .spawn(move || load_files(&device, &queue, &commands_rx, &loaded_tx))
            .expect("spawn effect file worker");
        Self {
            entries: HashMap::new(),
            draws: 0,
            commands: Some(commands),
            loaded,
            worker: Some(worker),
            no_picture,
            no_lut,
        }
    }

    fn send(&self, command: Command) {
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }

    fn take(&mut self, loaded: Loaded) {
        let Some(entry) = self.entries.get_mut(&loaded.key) else {
            return;
        };
        match loaded.result {
            Ok(view) => {
                entry.view = Some(view);
                entry.status = EffectFileStatus::Ready;
            }
            Err(error) => entry.status = EffectFileStatus::Failed(error),
        }
    }

    /// Call once per draw: takes in finished files and lets unused ones go.
    pub fn advance(&mut self) {
        while let Ok(loaded) = self.loaded.try_recv() {
            self.take(loaded);
        }
        self.draws += 1;
        let oldest = self.draws.saturating_sub(KEPT_FOR);
        let unused: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.last_used < oldest)
            .map(|(key, _)| key.clone())
            .collect();
        for key in unused {
            self.entries.remove(&key);
            self.send(Command::Forget(key));
        }
    }

    /// Start loading what `files` names, and keep it loaded.
    pub fn want(&mut self, files: &EffectFiles) {
        for (kind, path) in named(files) {
            let key = (kind, path.clone());
            if let Some(entry) = self.entries.get_mut(&key) {
                entry.last_used = self.draws;
                continue;
            }
            self.send(Command::Watch(key.clone()));
            self.entries.insert(
                key,
                Entry {
                    view: None,
                    status: EffectFileStatus::Loading,
                    last_used: self.draws,
                },
            );
        }
    }

    /// Wait for everything wanted so far. For renders that are not live.
    pub fn finish_loading(&mut self) {
        while self
            .entries
            .values()
            .any(|entry| entry.status == EffectFileStatus::Loading)
        {
            match self.loaded.recv() {
                Ok(loaded) => self.take(loaded),
                Err(_) => break,
            }
        }
    }

    pub fn view(&self, kind: EffectFileKind, path: Option<&PathBuf>) -> Option<&wgpu::TextureView> {
        // A lookup by reference would need a key type of its own.
        self.entries.get(&(kind, path?.clone()))?.view.as_ref()
    }

    pub fn status(&self, kind: EffectFileKind, path: &Path) -> Option<&EffectFileStatus> {
        let entry = self.entries.get(&(kind, path.to_path_buf()))?;
        Some(&entry.status)
    }
}

impl Drop for FileStore {
    fn drop(&mut self) {
        self.commands = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn named(files: &EffectFiles) -> impl Iterator<Item = (EffectFileKind, &PathBuf)> {
    let picture = files.picture.iter().map(|p| (EffectFileKind::Picture, p));
    picture.chain(files.lut.iter().map(|path| (EffectFileKind::Lut, path)))
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

fn load_files(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    commands: &Receiver<Command>,
    loaded: &Sender<Loaded>,
) {
    let mut watched: HashMap<Key, Option<(SystemTime, u64)>> = HashMap::new();
    let load = |key: Key| {
        let result = match key.0 {
            EffectFileKind::Picture => load_picture(device, queue, &key.1),
            EffectFileKind::Lut => {
                ColorLut::load(&key.1).map(|lut| upload_lut(device, queue, &lut))
            }
        };
        loaded.send(Loaded { key, result }).is_ok()
    };
    loop {
        match commands.recv_timeout(CHECK_EVERY) {
            Ok(Command::Watch(key)) => {
                watched.insert(key.clone(), stamp(&key.1));
                if !load(key) {
                    return;
                }
            }
            Ok(Command::Forget(key)) => {
                watched.remove(&key);
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let mut changed = Vec::new();
                for (key, seen) in &mut watched {
                    let now = stamp(&key.1);
                    // A file on a drive that went away stays as it was.
                    if now.is_some() && now != *seen {
                        *seen = now;
                        changed.push(key.clone());
                    }
                }
                if !changed.into_iter().all(load) {
                    return;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn load_picture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    path: &Path,
) -> Result<wgpu::TextureView, String> {
    let frame = FfmpegVideoDecoder::open(path)
        .and_then(|mut decoder| decoder.next_frame())
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "it holds no picture".to_owned())?;
    let extent = frame.pixels.extent;
    let most = device.limits().max_texture_dimension_2d;
    if extent.iter().any(|side| *side == 0 || *side > most) {
        return Err(format!("{} × {} pixels is too large", extent[0], extent[1]));
    }
    Ok(upload_picture(
        device,
        queue,
        extent,
        frame.pixels.data.as_slice(),
    ))
}

fn upload_picture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    [width, height]: [u32; 2],
    rgba: &[u8],
) -> wgpu::TextureView {
    upload(
        device,
        queue,
        "virtual-effect-picture",
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        wgpu::TextureDimension::D2,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        rgba,
    )
}

fn upload_lut(device: &wgpu::Device, queue: &wgpu::Queue, lut: &ColorLut) -> wgpu::TextureView {
    let side = lut.size as u32;
    upload(
        device,
        queue,
        "virtual-effect-lut",
        wgpu::Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: side,
        },
        wgpu::TextureDimension::D3,
        wgpu::TextureFormat::Rgba16Float,
        bytemuck::cast_slice(&lut.texels()),
    )
}

fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    size: wgpu::Extent3d,
    dimension: wgpu::TextureDimension,
    format: wgpu::TextureFormat,
    data: &[u8],
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let texel = format.block_copy_size(None).unwrap_or(4);
    queue.write_texture(
        texture.as_image_copy(),
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.width * texel),
            rows_per_image: Some(size.height),
        },
        size,
    );
    texture.create_view(&Default::default())
}
