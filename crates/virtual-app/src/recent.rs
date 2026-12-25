//! The File menu's recently opened and saved shows, shared across projects.
use std::path::{Path, PathBuf};

const LIMIT: usize = 10;
/// Paths are short; anything larger is not a file this app wrote.
const MAX_BYTES: u64 = 256 * 1024;

#[derive(Debug, Default)]
pub(crate) struct RecentProjects {
    paths: Vec<PathBuf>,
    /// `None` keeps the list for this session only.
    file: Option<PathBuf>,
}

impl RecentProjects {
    pub(crate) fn load_default() -> Self {
        let file = std::env::var_os("HOME").map(|home| {
            let folder = if cfg!(target_os = "macos") {
                "Library/Application Support/VIRTUAL"
            } else {
                ".config/virtual"
            };
            PathBuf::from(home)
                .join(folder)
                .join("recent-projects.json")
        });
        file.map(Self::load).unwrap_or_default()
    }

    fn load(file: PathBuf) -> Self {
        let small = std::fs::metadata(&file).is_ok_and(|metadata| metadata.len() <= MAX_BYTES);
        let mut paths: Vec<PathBuf> = small
            .then(|| std::fs::read(&file).ok())
            .flatten()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        paths.truncate(LIMIT);
        Self {
            paths,
            file: Some(file),
        }
    }

    pub(crate) fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    /// Move `path` to the top. Only a change touches the disk, so saving the
    /// same show repeatedly during a set never does.
    pub(crate) fn note(&mut self, path: &Path) {
        if self.paths.first().is_some_and(|first| first == path) {
            return;
        }
        self.paths.retain(|known| known != path);
        self.paths.insert(0, path.to_path_buf());
        self.paths.truncate(LIMIT);
        self.store();
    }

    pub(crate) fn forget(&mut self, path: &Path) {
        self.paths.retain(|known| known != path);
        self.store();
    }

    pub(crate) fn clear(&mut self) {
        self.paths.clear();
        self.store();
    }

    /// A lost list is an inconvenience, so failure is logged, not shown.
    fn store(&self) {
        let Some(file) = &self.file else { return };
        let result = (|| -> std::io::Result<()> {
            if let Some(folder) = file.parent() {
                std::fs::create_dir_all(folder)?;
            }
            let temporary = file.with_extension("json.tmp");
            std::fs::write(&temporary, serde_json::to_vec_pretty(&self.paths)?)?;
            std::fs::rename(&temporary, file)
        })();
        if let Err(error) = result {
            log::warn!("cannot store recent projects: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_show_is_first_once_and_the_list_survives_a_restart() {
        let folder =
            std::env::temp_dir().join(format!("virtual-recent-{}", virtual_io::new_project_id()));
        let file = folder.join("recent-projects.json");
        let mut recent = RecentProjects::load(file.clone());
        assert!(recent.paths().is_empty());
        for index in 0..12 {
            recent.note(Path::new(&format!("/show/{index}.virtual")));
        }
        recent.note(Path::new("/show/5.virtual"));
        assert_eq!(recent.paths().len(), LIMIT);
        assert_eq!(recent.paths()[0], Path::new("/show/5.virtual"));
        recent.forget(Path::new("/show/11.virtual"));
        let reloaded = RecentProjects::load(file.clone());
        assert_eq!(reloaded.paths(), recent.paths());
        assert_eq!(reloaded.paths().len(), LIMIT - 1);
        std::fs::write(&file, b"not json").unwrap();
        assert!(RecentProjects::load(file).paths().is_empty());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
