//! Show packs: a folder holding a show and every file it needs, which opens on
//! another machine as it is.
//!
//! A pack is built beside its destination and only takes its name once it is
//! complete, so a folder with the show's name is always a whole pack. Nothing
//! that exists is ever overwritten.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::project::{ProjectFile, media_paths, save_project_atomic};

pub const PACK_MANIFEST: &str = "show-pack.json";
const PACK_FORMAT: &str = "virtual-show-pack";
const COPY_CHUNK: usize = 1 << 20;

pub struct PackRequest {
    /// With absolute media paths, as the running application holds them.
    pub project: ProjectFile,
    /// Becomes the folder and the project file.
    pub name: String,
    /// The folder the pack is put in.
    pub parent: PathBuf,
    /// Effect packages the show uses that do not come with the application:
    /// their ids and folders.
    pub effects: Vec<(String, PathBuf)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PackFile {
    /// Relative to the pack, with forward slashes.
    path: String,
    bytes: u64,
    /// Finds damage in transit. It is not a signature.
    crc32: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PackManifest {
    format: String,
    version: u32,
    /// The project file. It may be edited after packing, so it has no checksum.
    project: String,
    files: Vec<PackFile>,
    /// Names of media that could not be found when packing.
    #[serde(default)]
    missing: Vec<String>,
    #[serde(default)]
    effects: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub struct PackReport {
    pub folder: PathBuf,
    pub files: usize,
    pub bytes: u64,
    /// Media the show names that was not there to copy.
    pub missing: Vec<PathBuf>,
}

#[derive(Debug, PartialEq)]
pub struct PackCheck {
    pub files: usize,
    pub problems: Vec<String>,
}

/// Copy a show and its files into a new folder. `progress` is told the bytes
/// done and in all, and stops the work by returning false.
pub fn pack_show(
    request: &PackRequest,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> Result<PackReport, String> {
    let name = safe_name(&request.name);
    let folder = request.parent.join(&name);
    if folder.exists() {
        return Err(format!("{} already exists", folder.display()));
    }
    let staging = request
        .parent
        .join(format!(".{name}.packing-{}", std::process::id()));
    fs::create_dir_all(&request.parent)
        .and_then(|()| fs::create_dir(&staging))
        .map_err(|error| format!("create {}: {error}", staging.display()))?;
    let result = fill(request, &name, &staging, progress).and_then(|mut report| {
        fs::rename(&staging, &folder)
            .map_err(|error| format!("finish {}: {error}", folder.display()))?;
        report.folder = folder;
        Ok(report)
    });
    if result.is_err() {
        // Made above by this call, so nothing else can be in it.
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

fn fill(
    request: &PackRequest,
    name: &str,
    staging: &Path,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> Result<PackReport, String> {
    let mut project = request.project.clone();
    // Takes name journals that stay on the machine that recorded them.
    project.takes.clear();
    let wanted: BTreeSet<PathBuf> = media_paths(&mut project).map(|path| path.clone()).collect();
    let (present, missing): (Vec<_>, Vec<_>) = wanted.into_iter().partition(|path| path.is_file());

    // (from, to within the pack)
    let mut copies: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut taken = BTreeSet::new();
    let mut moved = BTreeMap::new();
    for path in present {
        let relative = Path::new("media").join(unused_name(&path, &mut taken));
        moved.insert(path.clone(), relative.clone());
        copies.push((path, relative));
    }
    let mut effects = BTreeSet::new();
    for (id, source) in &request.effects {
        if effects.insert(id.clone()) {
            let into = Path::new("effects").join(safe_name(id));
            list_files(source, &into, &mut copies)
                .map_err(|error| format!("read effect {id}: {error}"))?;
        }
    }
    let total = copies
        .iter()
        .map(|(from, _)| fs::metadata(from).map_or(0, |file| file.len()))
        .sum();

    let mut done = 0;
    let mut files = Vec::with_capacity(copies.len());
    for (from, relative) in &copies {
        let to = staging.join(relative);
        let (bytes, crc32) = copy(from, &to, &mut |bytes| progress(done + bytes, total)).map_err(
            |error| match error.kind() {
                io::ErrorKind::Interrupted => "Packing cancelled".to_owned(),
                _ => format!("copy {}: {error}", from.display()),
            },
        )?;
        done += bytes;
        files.push(PackFile {
            path: slashes(relative),
            bytes,
            crc32,
        });
    }
    for path in media_paths(&mut project) {
        if let Some(relative) = moved.get(path) {
            path.clone_from(relative);
        }
    }
    let project_file = format!("{name}.virtual");
    save_project_atomic(staging.join(&project_file), &project)
        .map_err(|error| error.to_string())?;
    let manifest = PackManifest {
        format: PACK_FORMAT.to_owned(),
        version: 1,
        project: project_file,
        missing: missing.iter().map(|path| file_name(path)).collect(),
        effects: effects.into_iter().collect(),
        files,
    };
    let text = serde_json::to_vec_pretty(&manifest).map_err(|error| error.to_string())?;
    fs::write(staging.join(PACK_MANIFEST), text)
        .map_err(|error| format!("write the manifest: {error}"))?;
    Ok(PackReport {
        folder: PathBuf::new(),
        files: manifest.files.len(),
        bytes: done,
        missing,
    })
}

/// Read every file of a pack back and compare it with the manifest.
pub fn check_pack(
    folder: &Path,
    progress: &mut dyn FnMut(u64, u64) -> bool,
) -> Result<PackCheck, String> {
    let path = folder.join(PACK_MANIFEST);
    let text = fs::read(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
    let manifest: PackManifest =
        serde_json::from_slice(&text).map_err(|error| format!("read the manifest: {error}"))?;
    if manifest.format != PACK_FORMAT || manifest.version != 1 {
        return Err("This is not a show pack this version can read".to_owned());
    }
    let mut problems: Vec<String> = manifest
        .missing
        .iter()
        .map(|name| format!("{name} was already missing when the show was packed"))
        .collect();
    if !inside(&manifest.project) || !folder.join(&manifest.project).is_file() {
        problems.push("the project file is missing".to_owned());
    }
    let total = manifest.files.iter().map(|file| file.bytes).sum();
    let mut done = 0;
    for file in &manifest.files {
        let path = folder.join(&file.path);
        if !inside(&file.path) {
            problems.push(format!("{} points outside the pack", file.path));
        } else if !path.is_file() {
            problems.push(format!("{} is missing", file.path));
        } else {
            match read(&path, &mut io::sink(), &mut |bytes| {
                progress(done + bytes, total)
            }) {
                Ok((bytes, crc32)) if bytes == file.bytes && crc32 == file.crc32 => {}
                Ok(_) => problems.push(format!("{} is damaged", file.path)),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                    return Err("Check cancelled".to_owned());
                }
                Err(error) => problems.push(format!("{} cannot be read: {error}", file.path)),
            }
        }
        done += file.bytes;
    }
    Ok(PackCheck {
        files: manifest.files.len(),
        problems,
    })
}

fn copy(
    from: &Path,
    to: &Path,
    progress: &mut dyn FnMut(u64) -> bool,
) -> io::Result<(u64, String)> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut output = File::create_new(to)?;
    let result = read(from, &mut output, progress)?;
    output.sync_all()?;
    Ok(result)
}

/// Pass a file on to `output`, returning its length and checksum.
fn read(
    from: &Path,
    output: &mut dyn Write,
    progress: &mut dyn FnMut(u64) -> bool,
) -> io::Result<(u64, String)> {
    let mut input = File::open(from)?;
    let mut buffer = vec![0; COPY_CHUNK];
    let mut hasher = crc32fast::Hasher::new();
    let mut bytes = 0;
    loop {
        let count = match input.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            // A signal, not the operator's cancel.
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        output.write_all(&buffer[..count])?;
        hasher.update(&buffer[..count]);
        bytes += count as u64;
        if !progress(bytes) {
            return Err(io::ErrorKind::Interrupted.into());
        }
    }
    Ok((bytes, format!("{:08x}", hasher.finalize())))
}

/// Every plain file under `from`. Links are left out: they would not resolve
/// on another machine.
fn list_files(from: &Path, into: &Path, files: &mut Vec<(PathBuf, PathBuf)>) -> io::Result<()> {
    let mut entries = fs::read_dir(from)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let kind = entry.file_type()?;
        let into = into.join(entry.file_name());
        if kind.is_dir() {
            list_files(&entry.path(), &into, files)?;
        } else if kind.is_file() {
            files.push((entry.path(), into));
        }
    }
    Ok(())
}

/// The file's own name, numbered if another folder's file already has it.
/// Compared without case: the pack may be opened where case does not count.
fn unused_name(path: &Path, taken: &mut BTreeSet<String>) -> String {
    let name = file_name(path);
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (name.as_str(), String::new()),
    };
    let mut candidate = name.clone();
    let mut number = 2;
    while !taken.insert(candidate.to_lowercase()) {
        candidate = format!("{stem}-{number}{extension}");
        number += 1;
    }
    candidate
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || "unnamed".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// A name every system accepts for a folder.
fn safe_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '-'
            } else {
                c
            }
        })
        .take(100)
        .collect();
    let name = name.trim_matches([' ', '.']);
    if name.is_empty() { "show" } else { name }.to_owned()
}

fn slashes(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn inside(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{MediaAssetProject, load_project, resolve_media_paths};

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("virtual-pack-{name}-{}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, path: &str, text: &[u8]) -> PathBuf {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn show(folder: &Folder) -> PackRequest {
        let mut project = ProjectFile::default();
        let first = folder.file("a/Loop.mov", b"first");
        project.decks[0].clips[0] = Some(first.clone());
        project.decks[1].clips[3] = Some(folder.file("b/loop.MOV", b"second"));
        project.decks[2].clips[1] = Some(folder.0.join("gone/Lost.mov"));
        for (id, path) in [(1, first), (2, PathBuf::new())] {
            project.media.push(MediaAssetProject {
                id,
                name: "asset".into(),
                path,
                mark_in: 0.0,
                mark_out: None,
                bin: String::new(),
            });
        }
        folder.file("glow/effect.json", b"{}");
        folder.file("glow/shaders/glow.wgsl", b"//");
        PackRequest {
            project,
            name: "Friday: night".into(),
            parent: folder.0.join("packs"),
            effects: vec![("user.glow".into(), folder.0.join("glow"))],
        }
    }

    #[test]
    fn a_pack_opens_elsewhere_with_every_file_it_had() {
        let folder = Folder::new("move");
        let request = show(&folder);
        let mut last = (0, 0);
        let report = pack_show(&request, &mut |done, total| {
            last = (done, total);
            true
        })
        .unwrap();
        assert_eq!(report.folder, folder.0.join("packs/Friday- night"));
        assert_eq!(report.files, 4, "a file used twice is copied once");
        assert_eq!(last, (report.bytes, report.bytes));
        assert_eq!(report.missing, [folder.0.join("gone/Lost.mov")]);

        // Another machine: the pack has moved and the originals are gone.
        let elsewhere = folder.0.join("other drive");
        fs::rename(&report.folder, &elsewhere).unwrap();
        fs::remove_dir_all(folder.0.join("a")).unwrap();
        let mut project = load_project(elsewhere.join("Friday- night.virtual")).unwrap();
        resolve_media_paths(&mut project, &elsewhere);
        let read = |path: &Option<PathBuf>| fs::read(path.as_ref().unwrap()).unwrap();
        assert_eq!(read(&project.decks[0].clips[0]), b"first");
        assert_eq!(read(&project.decks[1].clips[3]), b"second");
        assert_eq!(
            Some(&project.media[0].path),
            project.decks[0].clips[0].as_ref()
        );
        assert!(
            elsewhere
                .join("effects/user.glow/shaders/glow.wgsl")
                .is_file()
        );

        let check = check_pack(&elsewhere, &mut |_, _| true).unwrap();
        assert_eq!(check.files, 4);
        assert_eq!(
            check.problems,
            ["Lost.mov was already missing when the show was packed"]
        );
        fs::write(elsewhere.join("media/Loop.mov"), b"fir5t").unwrap();
        fs::remove_file(elsewhere.join("media/loop-2.MOV")).unwrap();
        let check = check_pack(&elsewhere, &mut |_, _| true).unwrap();
        assert_eq!(
            check.problems[1..],
            ["media/Loop.mov is damaged", "media/loop-2.MOV is missing"]
        );
    }

    #[test]
    fn a_cancelled_or_repeated_pack_leaves_what_is_there_alone() {
        let folder = Folder::new("cancel");
        let request = show(&folder);
        let error = pack_show(&request, &mut |_, _| false).unwrap_err();
        assert_eq!(error, "Packing cancelled");
        assert_eq!(fs::read_dir(&request.parent).unwrap().count(), 0);

        let report = pack_show(&request, &mut |_, _| true).unwrap();
        let mine = report.folder.join("my notes.txt");
        fs::write(&mine, "keep").unwrap();
        assert!(pack_show(&request, &mut |_, _| true).is_err());
        assert_eq!(fs::read_to_string(mine).unwrap(), "keep");
    }

    #[test]
    fn a_manifest_cannot_reach_outside_its_folder() {
        for path in ["../secret", "/etc/hosts", "media/../../x", ""] {
            assert!(!inside(path), "{path}");
        }
        assert!(inside("media/clip.mov"));
    }
}
