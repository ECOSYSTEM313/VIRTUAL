//! Packing a show off the render thread, and saving the show check's report.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};

use virtual_io::{PACK_MANIFEST, PackRequest, check_pack, pack_show};

use crate::ui::UiState;
use crate::{State, display_path};

pub(crate) struct PackJob {
    done: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    result: Receiver<String>,
}

impl PackJob {
    fn start(
        work: impl FnOnce(&mut dyn FnMut(u64, u64) -> bool) -> String + Send + 'static,
    ) -> std::io::Result<Self> {
        let (sender, result) = mpsc::sync_channel(1);
        let job = Self {
            done: Default::default(),
            total: Default::default(),
            cancel: Default::default(),
            result,
        };
        let (done, total, cancel) = (
            Arc::clone(&job.done),
            Arc::clone(&job.total),
            Arc::clone(&job.cancel),
        );
        std::thread::Builder::new()
            .name("virtual-show-pack".to_owned())
            .spawn(move || {
                let message = work(&mut |bytes, all| {
                    done.store(bytes, Ordering::Relaxed);
                    total.store(all, Ordering::Relaxed);
                    !cancel.load(Ordering::Relaxed)
                });
                let _ = sender.send(message);
            })?;
        Ok(job)
    }
}

/// Effect packages the show uses that this application does not ship, with
/// their folders, and the ids of any that are not installed here at all.
fn used_effects(ui: &UiState, bundled: &std::path::Path) -> (Vec<(String, PathBuf)>, Vec<String>) {
    let decks = ui.deck_packages.iter().chain(
        ui.cues
            .snapshots
            .iter()
            .flat_map(|snapshot| snapshot.mix.decks.iter().map(|deck| &deck.package)),
    );
    let masters = ui.master_effects.slots.iter().chain(
        ui.cues
            .snapshots
            .iter()
            .flat_map(|snapshot| &snapshot.mix.master.effects.slots),
    );
    let patched = decks.clone().filter_map(|slot| slot.patch.as_ref());
    let nodes = patched.flat_map(|patch| &patch.graph.nodes);
    let used: BTreeSet<&str> = decks
        .map(|slot| slot.package_id.as_str())
        .filter(|id| *id != virtual_render::PATCH_PACKAGE)
        .chain(nodes.filter_map(|node| node.kind.strip_prefix(virtual_graph::PATCH_EFFECT_PREFIX)))
        .chain(masters.map(|slot| slot.package_id.as_str()))
        .filter(|id| !id.is_empty())
        .collect();
    let (mut folders, mut unknown) = (Vec::new(), Vec::new());
    for id in used {
        let package = ui
            .effect_packages
            .iter()
            .chain(&ui.deck_effect_packages)
            .find(|package| package.id == id);
        match package.and_then(|package| package.manifest_path.parent()) {
            None => unknown.push(id.to_owned()),
            Some(folder) if !folder.starts_with(bundled) => {
                folders.push((id.to_owned(), folder.to_path_buf()));
            }
            Some(_) => {}
        }
    }
    (folders, unknown)
}

impl State {
    pub(crate) fn pack_show_dialog(&mut self) {
        if self.pack_job.is_some() {
            return;
        }
        let Some(parent) = rfd::FileDialog::new()
            .set_title("Choose Where to Put the Show Pack")
            .pick_folder()
        else {
            return;
        };
        let bundled = crate::effects::effect_resource_roots(&self.workspace)
            .into_iter()
            .next()
            .unwrap_or_default();
        let (effects, unknown) = used_effects(&self.ui, &bundled);
        let name = self
            .project_path
            .as_ref()
            .and_then(|path| path.file_stem())
            .map_or_else(
                || "show".to_owned(),
                |name| name.to_string_lossy().into_owned(),
            );
        let request = PackRequest {
            project: self.project_snapshot(),
            name,
            parent,
            effects,
        };
        self.start_pack_job("Packing the show…", move |progress| {
            match pack_show(&request, progress) {
                Err(error) => format!("Pack failed: {error}"),
                Ok(report) => {
                    let mut message = format!(
                        "Packed {} file(s), {:.1} MB, into {}",
                        report.files,
                        report.bytes as f64 / 1e6,
                        display_path(&report.folder)
                    );
                    if !report.missing.is_empty() {
                        let names: Vec<_> = report
                            .missing
                            .iter()
                            .map(|path| {
                                path.file_name()
                                    .unwrap_or(path.as_os_str())
                                    .to_string_lossy()
                            })
                            .collect();
                        message.push_str(&format!(
                            " · INCOMPLETE, {} missing: {}",
                            names.len(),
                            names.join(", ")
                        ));
                    }
                    if !unknown.is_empty() {
                        message.push_str(&format!(
                            " · effects not installed here: {}",
                            unknown.join(", ")
                        ));
                    }
                    message
                }
            }
        });
    }

    pub(crate) fn check_show_pack_dialog(&mut self) {
        if self.pack_job.is_some() {
            return;
        }
        let Some(folder) = rfd::FileDialog::new()
            .set_title("Choose a Show Pack Folder to Check")
            .pick_folder()
        else {
            return;
        };
        if !folder.join(PACK_MANIFEST).is_file() {
            self.project_status = format!("{} is not a show pack", display_path(&folder));
            return;
        }
        self.start_pack_job("Checking the show pack…", move |progress| match check_pack(
            &folder, progress,
        ) {
            Err(error) => format!("Check failed: {error}"),
            Ok(check) if check.problems.is_empty() => {
                format!("Show pack is whole · {} file(s) compared", check.files)
            }
            Ok(check) => format!(
                "Show pack has {} problem(s): {}",
                check.problems.len(),
                check.problems.join(" · ")
            ),
        });
    }

    fn start_pack_job(
        &mut self,
        doing: &str,
        work: impl FnOnce(&mut dyn FnMut(u64, u64) -> bool) -> String + Send + 'static,
    ) {
        match PackJob::start(work) {
            Ok(job) => {
                self.project_status = doing.to_owned();
                self.ui.pack_progress = Some((0, 0));
                self.pack_job = Some(job);
            }
            Err(error) => self.project_status = format!("Could not start: {error}"),
        }
    }

    pub(crate) fn cancel_show_pack(&mut self) {
        if let Some(job) = &self.pack_job {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn poll_show_pack(&mut self) {
        let Some(job) = &self.pack_job else {
            return;
        };
        self.ui.pack_progress = Some((
            job.done.load(Ordering::Relaxed),
            job.total.load(Ordering::Relaxed),
        ));
        let message = match job.result.try_recv() {
            Ok(message) => message,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => "The show pack worker stopped".to_owned(),
        };
        self.project_status = message;
        self.ui.pack_progress = None;
        self.pack_job = None;
    }

    pub(crate) fn save_preflight_report(&mut self, report: &serde_json::Value) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Save Show Check Report")
            .add_filter("JSON", &["json"])
            .set_file_name("show-check.json")
            .save_file()
        else {
            return;
        };
        let result = serde_json::to_vec_pretty(report)
            .map_err(std::io::Error::from)
            .and_then(|text| std::fs::write(&path, text));
        self.project_status = match result {
            Ok(()) => format!("Saved {}", display_path(&path)),
            Err(error) => format!("Save report failed: {error}"),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_effects_the_application_does_not_ship_go_into_a_pack() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let roots = crate::effects::effect_resource_roots(&root);
        let registry = crate::effects::discover_effect_registry(&roots);
        let (master, deck) = crate::effects::partition_effect_packages(registry.effects);
        let mut ui = UiState::default();
        (ui.effect_packages, ui.deck_effect_packages) = (master, deck);
        let shipped = ui.deck_effect_packages[0].id.clone();
        let mut mine = ui.deck_effect_packages[0].clone();
        mine.id = "mine".into();
        mine.manifest_path = "/effects/mine/effect.json".into();
        ui.deck_effect_packages.push(mine);
        ui.deck_packages[0].package_id = shipped;
        ui.deck_packages[1].package_id = "lost".into();
        // Only a snapshot uses this one, and it still has to travel.
        let mut mix = crate::mix::Mix::capture(&ui, &Default::default());
        mix.decks[3].package.package_id = "mine".into();
        ui.cues.snapshots.push(crate::mix::Snapshot {
            id: 1,
            name: String::new(),
            scope: Default::default(),
            mix,
        });
        let (folders, unknown) = used_effects(&ui, &roots[0]);
        assert_eq!(folders, [("mine".to_owned(), "/effects/mine".into())]);
        assert_eq!(unknown, ["lost"]);
    }
}
