//! The show check: what has to be right before the doors open. The machine
//! checks what it can see; the crew signs off the rest.

use std::collections::BTreeSet;
use std::time::{SystemTime, UNIX_EPOCH};

use virtual_io::{ChecklistItemProject, MAX_CHECKLIST};
use virtual_media::{CLIPS_PER_DECK, ClipAddress, ClipBank, DeckId};

use super::theme::ThemePalette;
use super::{PerformanceMetrics, UiAction, UiState, Workspace, widgets};

/// A starting point for the crew's own list.
const STANDARD: [&str; 8] = [
    "Output seen on the right display, test card through the whole signal path",
    "Every clip of the show launched once",
    "Audio input moves the meters at show level",
    "Every controller mapping tried",
    "Blackout and freeze tried",
    "Cue list run through in rehearsal",
    "Sleep, updates and notifications turned off",
    "Show saved, packed and copied to the spare",
];

#[derive(Default)]
pub(crate) struct PreflightState {
    pub open: bool,
    /// Failed checks the operator goes on with. Forgotten once they pass.
    accepted: BTreeSet<&'static str>,
    pub items: Vec<ChecklistItemProject>,
}

impl PreflightState {
    pub fn new(items: Vec<ChecklistItemProject>) -> Self {
        Self {
            items,
            ..Default::default()
        }
    }

    /// What nobody has put right, accepted or signed.
    fn standing(&self, checks: &[Check]) -> Vec<String> {
        let mut problems: Vec<_> = checks
            .iter()
            .filter(|check| !self.accepted.contains(check.id))
            .filter_map(|check| check.problem.clone())
            .collect();
        let unsigned = self.unsigned();
        if unsigned > 0 {
            problems.push(format!("{unsigned} to sign off"));
        }
        problems
    }

    /// Trouble that clears and comes back has to be accepted again.
    fn forget_passed(&mut self, checks: &[Check]) {
        self.accepted.retain(|id| {
            checks
                .iter()
                .any(|check| check.id == *id && check.problem.is_some())
        });
    }

    fn unsigned(&self) -> usize {
        self.items
            .iter()
            .filter(|item| item.signed.is_none())
            .count()
    }
}

pub(super) struct Check {
    pub id: &'static str,
    pub name: &'static str,
    /// What is wrong, if anything is.
    pub problem: Option<String>,
    /// More about it, for the window.
    detail: String,
    /// Where it is put right.
    place: Option<Workspace>,
}

pub(super) fn output_ready(state: &UiState, metrics: &PerformanceMetrics<'_>) -> bool {
    state.output_enabled
        && !metrics.output_displays.is_empty()
        && metrics.output_health.status == "Healthy"
}

pub(super) fn checks(
    state: &UiState,
    clips: &ClipBank,
    metrics: &PerformanceMetrics<'_>,
) -> Vec<Check> {
    let (mut missing, mut loading) = (Vec::new(), 0);
    for deck in DeckId::ALL {
        for slot in 0..CLIPS_PER_DECK {
            if let Some(found) = clips.slot(ClipAddress { deck, slot }) {
                if let Some(error) = &found.error {
                    missing.push(format!("{}{}: {error}", deck.label(), slot + 1));
                } else if found.movie.is_none() && found.pending_path.is_some() {
                    loading += 1;
                }
            }
        }
    }
    let absent: Vec<_> = metrics
        .midi
        .devices
        .iter()
        .filter(|device| device.wanted && !device.connected)
        .map(|device| device.label.as_str())
        .collect();
    let cues = super::cues::problems(state, clips);
    let stages: Vec<_> = DeckId::ALL
        .into_iter()
        .filter(|deck| super::keying::shows_a_stage(&state.deck_packages[deck.index()]))
        .map(|deck| deck.label())
        .collect();
    let mut unread = state.unread_effect_files();
    for deck in DeckId::ALL {
        if let Some(problem) = &state.patch_problems[deck.index()] {
            unread.push(format!("Deck {} patch: {problem}", deck.label()));
        }
    }
    let effects = [
        (state.effect_reload_failed, &state.effect_reload_status),
        (
            state.deck_effect_reload_failed,
            &state.deck_effect_reload_status,
        ),
        (
            state.effect_registry_errors > 0,
            &state.effect_registry_status,
        ),
    ]
    .into_iter()
    .filter(|(failed, _)| *failed)
    .map(|(_, status)| status.as_str())
    .collect::<Vec<_>>()
    .join("\n");
    let check = |id, name, bad: bool, problem: String, detail: String, place| Check {
        id,
        name,
        problem: bad.then_some(problem),
        detail,
        place,
    };
    vec![
        check(
            "output",
            "Program output",
            !output_ready(state, metrics),
            "output not ready".to_owned(),
            format!(
                "{} · {}",
                metrics.output_health.current_display, metrics.output_health.status
            ),
            Some(Workspace::Setup),
        ),
        check(
            "missing",
            "Clip media",
            !missing.is_empty(),
            format!("{} missing clip(s)", missing.len()),
            missing.join("\n"),
            Some(Workspace::Performance),
        ),
        check(
            "loading",
            "Clips loaded",
            loading > 0,
            format!("{loading} clip(s) loading"),
            String::new(),
            Some(Workspace::Performance),
        ),
        check(
            "cues",
            "Cue list",
            !cues.is_empty(),
            format!("{} cue problem(s)", cues.len()),
            cues.iter()
                .map(|(id, problem)| {
                    let number = state.cues.list.get(*id).map_or("", |cue| &cue.number);
                    format!("Cue {number}: {problem}")
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Some(Workspace::Cues),
        ),
        check(
            "midi",
            "MIDI controllers",
            !absent.is_empty(),
            format!("{} MIDI device(s) absent", absent.len()),
            absent.join("\n"),
            Some(Workspace::Setup),
        ),
        check(
            "audio",
            "Audio input",
            metrics.audio_required && !metrics.audio_connected,
            "audio input disconnected".to_owned(),
            metrics.audio_status.to_owned(),
            Some(Workspace::Audio),
        ),
        check(
            "effects",
            "Effect packages",
            !effects.is_empty(),
            "effect package rejected".to_owned(),
            effects,
            Some(Workspace::Setup),
        ),
        check(
            "effect-files",
            "Effect files",
            !unread.is_empty(),
            format!("{} effect file(s) unreadable", unread.len()),
            unread.join("\n"),
            Some(Workspace::Performance),
        ),
        check(
            "keying",
            "Key views",
            !stages.is_empty(),
            format!("deck {} shows a key stage", stages.join(", ")),
            "Set View to Result in the deck's Keying Studio.".to_owned(),
            Some(Workspace::Performance),
        ),
        check(
            "saved",
            "Show saved",
            metrics.project_dirty,
            "unsaved changes".to_owned(),
            String::new(),
            None,
        ),
        check(
            "saving",
            "Save finished",
            state.save_status.pending > 0,
            "saving".to_owned(),
            String::new(),
            None,
        ),
        check(
            "save-failed",
            "Save succeeded",
            state.save_status.error.is_some(),
            "save failed".to_owned(),
            state
                .save_status
                .error
                .as_ref()
                .map(|(path, error)| format!("{}: {error}", path.display()))
                .unwrap_or_default(),
            None,
        ),
    ]
}

/// What still stands between this and a show, in a few words each.
pub(super) fn problems(
    state: &UiState,
    clips: &ClipBank,
    metrics: &PerformanceMetrics<'_>,
) -> Vec<String> {
    state.preflight.standing(&checks(state, clips, metrics))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

fn ago(signed: u64, now: u64) -> String {
    match now.saturating_sub(signed) / 60 {
        0 => "signed just now".to_owned(),
        minutes @ 1..60 => format!("signed {minutes} min ago"),
        minutes @ 60..1440 => format!("signed {} h ago", minutes / 60),
        minutes => format!("signed {} day(s) ago", minutes / 1440),
    }
}

pub(super) fn draw_window(
    ctx: &egui::Context,
    state: &mut UiState,
    clips: &ClipBank,
    metrics: &PerformanceMetrics<'_>,
    palette: ThemePalette,
    actions: &mut Vec<UiAction>,
) {
    let checks = checks(state, clips, metrics);
    state.preflight.forget_passed(&checks);
    if !state.preflight.open {
        return;
    }
    let ready = state.preflight.standing(&checks).is_empty();
    let mut open = true;
    egui::Window::new("Show check")
        .open(&mut open)
        .default_width(520.0)
        .default_pos(egui::pos2(24.0, 80.0))
        .vscroll(true)
        .show(ctx, |ui| {
            for check in &checks {
                draw_check(ui, state, check, palette);
            }
            ui.separator();
            draw_items(ui, state, palette);
            ui.separator();
            ui.horizontal(|ui| {
                widgets::lamp(
                    ui,
                    if ready {
                        palette.success
                    } else {
                        palette.warning
                    },
                    if ready { "Ready for show" } else { "Not ready" },
                );
                if ui
                    .add_enabled(!state.show_mode, egui::Button::new("Save report…"))
                    .on_hover_text("Write these results to a JSON file for the event's records")
                    .clicked()
                {
                    actions.push(UiAction::SavePreflightReport(report(
                        state, &checks, metrics, ready,
                    )));
                }
            });
        });
    state.preflight.open = open;
}

fn draw_check(ui: &mut egui::Ui, state: &mut UiState, check: &Check, palette: ThemePalette) {
    let accepted = state.preflight.accepted.contains(check.id);
    ui.horizontal(|ui| {
        let (color, text) = match &check.problem {
            None => (palette.success, "OK".to_owned()),
            Some(problem) if accepted => (palette.idle, format!("{problem} · accepted")),
            Some(problem) => (palette.danger, problem.clone()),
        };
        widgets::label_cell(ui, check.name, 130.0);
        let line = widgets::lamp(ui, color, &text);
        if !check.detail.is_empty() {
            line.on_hover_text(&check.detail);
        }
        if check.problem.is_none() {
            return;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = if accepted { "Take back" } else { "Accept" };
            if ui
                .small_button(label)
                .on_hover_text("Go on with this as it is. Asked again if it clears and comes back.")
                .clicked()
            {
                if accepted {
                    state.preflight.accepted.remove(check.id);
                } else {
                    state.preflight.accepted.insert(check.id);
                }
            }
            if let Some(place) = check.place.filter(|_| !state.show_mode)
                && ui.small_button("Go there").clicked()
            {
                state.workspace = place;
            }
        });
    });
}

fn draw_items(ui: &mut egui::Ui, state: &mut UiState, palette: ThemePalette) {
    let editable = !state.show_mode;
    let items = &mut state.preflight.items;
    widgets::title(ui, "Signed off by hand");
    let now = now();
    let mut remove = None;
    for (index, item) in items.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            ui.horizontal(|ui| {
                let mut signed = item.signed.is_some();
                if ui.checkbox(&mut signed, "").changed() {
                    item.signed = signed.then_some(now);
                }
                if editable {
                    if ui
                        .small_button("×")
                        .on_hover_text("Remove this line")
                        .clicked()
                    {
                        remove = Some(index);
                    }
                    let stamp = if item.signed.is_some() { 130.0 } else { 0.0 };
                    ui.add(
                        egui::TextEdit::singleline(&mut item.text)
                            .hint_text("What has to be checked")
                            .desired_width((ui.available_width() - stamp).max(80.0)),
                    );
                    super::cues::fit(&mut item.text, 256);
                } else {
                    ui.label(&item.text);
                }
                if let Some(signed) = item.signed {
                    ui.small(egui::RichText::new(ago(signed, now)).color(palette.success));
                }
            });
        });
    }
    if let Some(index) = remove {
        items.remove(index);
    }
    if !editable {
        return;
    }
    ui.horizontal(|ui| {
        if ui
            .add_enabled(items.len() < MAX_CHECKLIST, egui::Button::new("Add line"))
            .clicked()
        {
            items.push(ChecklistItemProject::default());
        }
        if items.is_empty()
            && ui
                .button("Add the usual ones")
                .on_hover_text("Start from a list most shows need")
                .clicked()
        {
            items.extend(STANDARD.map(|text| ChecklistItemProject {
                text: text.to_owned(),
                signed: None,
            }));
        }
        if ui
            .add_enabled(
                items.iter().any(|item| item.signed.is_some()),
                egui::Button::new("Clear signatures"),
            )
            .on_hover_text("For the next night: the list stays, every line is open again")
            .clicked()
        {
            for item in items {
                item.signed = None;
            }
        }
    });
}

fn report(
    state: &UiState,
    checks: &[Check],
    metrics: &PerformanceMetrics<'_>,
    ready: bool,
) -> serde_json::Value {
    let checks: Vec<_> = checks
        .iter()
        .map(|check| {
            serde_json::json!({
                "check": check.id,
                "passed": check.problem.is_none(),
                "accepted": state.preflight.accepted.contains(check.id),
                "problem": check.problem,
                "detail": check.detail,
            })
        })
        .collect();
    let health = &metrics.output_health;
    serde_json::json!({
        "format": "virtual-show-check",
        "version": 1,
        "application": env!("CARGO_PKG_VERSION"),
        "unix_seconds": now(),
        "ready": ready,
        "checks": checks,
        "checklist": state.preflight.items,
        "gpu": metrics.gpu_info,
        "frames_per_second": state.fps.fps(),
        "composition": state.composition_extent,
        "output": {
            "display": health.current_display,
            "size": health.surface_extent,
            "presented": health.presented,
            "skipped": health.skipped,
            "recoveries": health.recoveries,
            "timeouts": health.timeouts,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_say_how_old_they_are() {
        assert_eq!(ago(1000, 1010), "signed just now");
        assert_eq!(ago(1000, 1000 + 59 * 60), "signed 59 min ago");
        assert_eq!(ago(1000, 1000 + 60 * 60), "signed 1 h ago");
        assert_eq!(ago(1000, 1000 + 49 * 3600), "signed 2 day(s) ago");
        assert_eq!(ago(2000, 1000), "signed just now", "a clock set back");
    }

    #[test]
    fn every_failed_check_stands_until_it_is_accepted_and_again_if_it_returns() {
        const IDS: [&str; 3] = ["output", "missing", "saved"];
        let checks = |failed: Option<&str>| {
            IDS.map(|id| Check {
                id,
                name: "",
                problem: (failed == Some(id)).then(|| format!("{id} is wrong")),
                detail: String::new(),
                place: None,
            })
        };
        let mut state = PreflightState::default();
        assert!(state.standing(&checks(None)).is_empty());
        for id in IDS {
            assert_eq!(
                state.standing(&checks(Some(id))),
                [format!("{id} is wrong")]
            );
        }
        state.accepted.insert("missing");
        state.forget_passed(&checks(Some("missing")));
        assert!(state.standing(&checks(Some("missing"))).is_empty());
        assert_eq!(state.standing(&checks(Some("output"))).len(), 1);
        state.forget_passed(&checks(None));
        assert_eq!(state.standing(&checks(Some("missing"))).len(), 1);
    }

    #[test]
    fn unsigned_lines_are_counted() {
        let mut state = PreflightState::new(vec![
            ChecklistItemProject::default(),
            ChecklistItemProject {
                text: "Blackout".into(),
                signed: Some(5),
            },
        ]);
        assert_eq!(state.unsigned(), 1);
        state.items[0].signed = Some(6);
        assert_eq!(state.unsigned(), 0);
    }
}
