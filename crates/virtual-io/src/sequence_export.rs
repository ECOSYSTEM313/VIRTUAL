//! Source-edit interchange. Does not claim to bake VIRTUAL's GPU effects or buses.
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use virtual_core::sequence::{
    ClipKind, ShowSequence, find_sequence, is_audio, nesting_problem, track_label,
};
use virtual_core::sequence_look::TransitionKind;

fn time(frame: u64, rate: f64) -> Value {
    json!({"OTIO_SCHEMA":"RationalTime.1", "value":frame, "rate":rate})
}
fn range(start: u64, duration: u64, rate: f64) -> Value {
    json!({"OTIO_SCHEMA":"TimeRange.1", "start_time":time(start,rate), "duration":time(duration,rate)})
}
fn file_url(path: &Path) -> String {
    let mut result = String::from("file://");
    for byte in path.to_string_lossy().replace('\\', "/").bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~:".contains(&byte) {
            result.push(char::from(byte));
        } else {
            result.push_str(&format!("%{byte:02X}"));
        }
    }
    result
}

/// Every video track, then every audio track when the sequence has audio
/// clips. Times are frame counts at the sequence's exact rate. `sources` are
/// the files of the pool assets the clips use, by asset. A nested sequence,
/// found among `others`, becomes a stack inside its track.
pub fn sequence_otio(
    sequence: &ShowSequence,
    others: &[ShowSequence],
    sources: &[(u64, PathBuf)],
) -> Result<Value, String> {
    nesting_problem(sequence, others).map_err(str::to_owned)?;
    let rate = sequence.rate();
    Ok(
        json!({"OTIO_SCHEMA":"Timeline.1", "name":sequence.name, "global_start_time":time(0,rate.fps()),
        "metadata":{"virtual":{"export":"source_edits_only", "effects_baked":false,
            "rate":{"numerator":rate.numerator,"denominator":rate.denominator},
            "drop_frame":rate.drop_frame()}},
        "tracks":stack("tracks", sequence, others, sources)?}),
    )
}

/// A sequence's tracks, one above the other.
fn stack(
    name: &str,
    sequence: &ShowSequence,
    others: &[ShowSequence],
    sources: &[(u64, PathBuf)],
) -> Result<Value, String> {
    sequence.validate().map_err(str::to_owned)?;
    let fps = sequence.rate().fps();
    let mut tracks = Vec::new();
    let has_audio = sequence.clips.iter().any(|clip| is_audio(clip.track));
    for track in sequence
        .track_ids()
        .into_iter()
        .filter(|track| has_audio || !is_audio(*track))
    {
        let state = sequence.track(track).copied().unwrap_or_default();
        let mut clips: Vec<_> = sequence.clips.iter().filter(|c| c.track == track).collect();
        clips.sort_by_key(|c| c.start);
        let mut children = Vec::new();
        let mut cursor = 0;
        for clip in clips {
            if clip.start > cursor {
                children.push(json!({"OTIO_SCHEMA":"Gap.1", "name":"", "metadata":{}, "effects":[], "markers":[],
                    "source_range":range(0,clip.start-cursor,fps)}));
            }
            // Transitions sit between their clips, whose ranges stay as cut;
            // the offsets say how far each one reaches past the cut.
            if let Some(transition) = sequence.transition_into(clip) {
                let kind = match transition.kind {
                    TransitionKind::Dissolve => "SMPTE_Dissolve",
                    _ => "Custom_Transition",
                };
                children.push(
                    json!({"OTIO_SCHEMA":"Transition.1", "name":transition.kind.label(),
                    "transition_type":kind, "metadata":{"virtual":{"kind":transition.kind, "curve":transition.curve}},
                    "in_offset":time(transition.cut - transition.start, fps),
                    "out_offset":time(transition.end - transition.cut, fps)}),
                );
            }
            let mut details = json!({"clip_id":clip.id,"asset":clip.asset,"link":clip.link,
                "speed_percent":clip.speed,"source_frames":clip.source_used()});
            // OTIO has no standard form for fades, gain, motion and effects:
            // they travel as VIRTUAL's own metadata, for a person to rebuild.
            if clip.fade_in > 0 || clip.fade_out > 0 {
                details["fades"] = json!({"in":clip.fade_in,"out":clip.fade_out});
            }
            if clip.gain_cb != 0 {
                details["gain_db"] = json!(f64::from(clip.gain_cb) / 10.0);
            }
            if !clip.look.is_empty() {
                details["look"] = json!(clip.look);
            }
            cursor = clip.end();
            match clip.kind {
                ClipKind::Media => {}
                // OTIO has no adjustment layers. A gap keeps the time and
                // carries the settings.
                ClipKind::Adjustment => {
                    details["adjustment"] = json!(true);
                    children.push(json!({"OTIO_SCHEMA":"Gap.1", "name":clip.name,
                        "metadata":{"virtual":details}, "effects":[], "markers":[],
                        "source_range":range(0,clip.duration,fps)}));
                    continue;
                }
                ClipKind::Sequence(id) => {
                    let child = find_sequence(others, id)
                        .ok_or_else(|| format!("{}: its sequence is missing", clip.name))?;
                    let mut nested = stack(&clip.name, child, others, sources)?;
                    nested["source_range"] = range(clip.source_in, clip.duration, fps);
                    nested["metadata"] = json!({"virtual":details});
                    nested["enabled"] = json!(clip.enabled);
                    children.push(nested);
                    continue;
                }
            }
            let source = sources
                .iter()
                .find(|(id, _)| *id == clip.asset)
                .ok_or_else(|| format!("Missing source for {}", clip.name))?;
            if !source.1.is_absolute() {
                return Err("Export sources must be resolved absolute paths".into());
            }
            let reference = json!({"OTIO_SCHEMA":"ExternalReference.1", "target_url":file_url(&source.1), "metadata":{}, "available_range":null});
            // A retimed clip keeps its timeline length in source_range and
            // carries the rate as a time warp; the exact source span it
            // covers is in the metadata.
            let effects = if clip.speed == 100 {
                json!([])
            } else {
                json!([{"OTIO_SCHEMA":"LinearTimeWarp.1", "name":"Speed", "effect_name":"LinearTimeWarp",
                    "time_scalar":f64::from(clip.speed) / 100.0, "metadata":{}}])
            };
            children.push(json!({"OTIO_SCHEMA":"Clip.2", "name":clip.name,
                "metadata":{"virtual":details},
                "effects":effects, "markers":[], "enabled":clip.enabled,
                "source_range":range(clip.source_in,clip.duration,fps),
                "active_media_reference_key":"DEFAULT_MEDIA", "media_references":{"DEFAULT_MEDIA":reference}}));
        }
        if cursor < sequence.duration() {
            children.push(
                json!({"OTIO_SCHEMA":"Gap.1", "name":"", "metadata":{}, "effects":[], "markers":[],
                "source_range":range(0,sequence.duration()-cursor,fps)}),
            );
        }
        tracks.push(
            json!({"OTIO_SCHEMA":"Track.1", "name":track_label(track), "kind":if is_audio(track) { "Audio" } else { "Video" },
            "metadata":{"virtual":{"muted":state.muted,"locked":state.locked,"deck":state.deck}},
            "effects":[], "markers":[], "source_range":null, "children":children}),
        );
    }
    let markers: Vec<_> = sequence
        .markers
        .iter()
        .map(|m| {
            json!({"OTIO_SCHEMA":"Marker.2", "name":m.name,
        "color":virtual_core::sequence::MARKER_COLORS[usize::from(m.color)].to_uppercase(),
        "metadata":{}, "marked_range":range(m.frame,m.duration,fps)})
        })
        .collect();
    Ok(
        json!({"OTIO_SCHEMA":"Stack.1", "name":name, "source_range":null, "metadata":{}, "effects":[],
        "markers":markers, "children":tracks}),
    )
}

/// What an exported timeline carries only as VIRTUAL metadata, which other
/// applications ignore; `None` when nothing is lost on them.
pub fn otio_omissions(sequence: &ShowSequence) -> Option<String> {
    let count = |test: &dyn Fn(&virtual_core::sequence::SequenceClip) -> bool| {
        sequence.clips.iter().filter(|clip| test(clip)).count()
    };
    let parts: Vec<String> = [
        (count(&|clip| !clip.look.is_empty()), "clip look(s)"),
        (
            count(&|clip| clip.fade_in > 0 || clip.fade_out > 0),
            "clip(s) with fades",
        ),
        (count(&|clip| clip.is_adjustment()), "adjustment layer(s)"),
        (count(&|clip| clip.gain_cb != 0), "clip gain(s)"),
        (
            count(&|clip| {
                sequence
                    .transition_into(clip)
                    .is_some_and(|transition| transition.kind != TransitionKind::Dissolve)
            }),
            "dip(s) or wipe(s)",
        ),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, what)| format!("{count} {what}"))
    .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

pub fn export_sequence_otio(
    path: &Path,
    sequence: &ShowSequence,
    others: &[ShowSequence],
    sources: &[(u64, PathBuf)],
) -> Result<(), String> {
    use std::io::Write;
    let resolved: Result<Vec<_>, String> = sources
        .iter()
        .map(|(id, source)| {
            source
                .canonicalize()
                .and_then(|path| {
                    if path.is_file() {
                        Ok((*id, path))
                    } else {
                        Err(std::io::Error::other("Timeline source is not a file"))
                    }
                })
                .map_err(|error| error.to_string())
        })
        .collect();
    let value = sequence_otio(sequence, others, &resolved?)?;
    // Unique sibling + rename: a failed write does not truncate an existing export.
    let temporary = path.with_extension(format!("otio-{}.tmp", crate::new_project_id()));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)
            .map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(&mut file, &value).map_err(|e| e.to_string())?;
        file.flush().map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&temporary, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use virtual_core::sequence::SequenceClip;
    #[test]
    fn export_keeps_gaps_trims_markers_and_escaped_source_urls() {
        let mut sequence = ShowSequence::default();
        sequence.clips.push(SequenceClip {
            id: 1,
            track: 0,
            asset: 1,
            legacy_slot: None,
            kind: Default::default(),
            name: "Shot".into(),
            start: 30,
            duration: 60,
            source_in: 12,
            link: 0,
            legacy_linked_audio: false,
            speed: 100,
            gain_cb: 0,
            fade_in: 0,
            fade_out: 0,
            look: Default::default(),
            transition: None,
            enabled: false,
        });
        let doc = sequence_otio(&sequence, &[], &[(1, PathBuf::from("/tmp/shot #1.mov"))]).unwrap();
        let children = &doc["tracks"]["children"][0]["children"];
        assert_eq!(children[0]["OTIO_SCHEMA"], "Gap.1");
        assert_eq!(children[0]["source_range"]["duration"]["value"], 30);
        assert_eq!(children[1]["source_range"]["start_time"]["value"], 12);
        assert_eq!(
            children[1]["media_references"]["DEFAULT_MEDIA"]["target_url"],
            "file:///tmp/shot%20%231.mov"
        );
        // Disabled clips keep their place and are flagged, not dropped.
        assert_eq!(children[1]["enabled"], false);
        assert_eq!(
            doc["tracks"]["children"][0]["metadata"]["virtual"]["muted"],
            false
        );
        assert_eq!(doc["tracks"]["children"].as_array().unwrap().len(), 4);
        assert!(sequence_otio(&sequence, &[], &[]).is_err());
    }

    #[test]
    fn transitions_export_between_their_clips_and_looks_are_reported_not_lost() {
        use virtual_core::sequence_look::LookParam;
        let shot = |id: u64, start: u64| -> SequenceClip {
            serde_json::from_value(json!({"id":id, "track":0, "asset":1, "name":"Shot",
                "start":start, "duration":60, "source_in":100}))
            .unwrap()
        };
        let mut sequence = ShowSequence {
            clips: vec![shot(1, 0), shot(2, 60)],
            ..Default::default()
        };
        let sources = [1, 2].map(|id| (id, PathBuf::from("/tmp/shot.mov")));
        assert_eq!(otio_omissions(&sequence), None);
        sequence
            .set_transition(2, TransitionKind::Dissolve, 15, &|_| None)
            .unwrap();
        assert_eq!(otio_omissions(&sequence), None);
        let doc = sequence_otio(&sequence, &[], &sources).unwrap();
        let children = doc["tracks"]["children"][0]["children"].as_array().unwrap();
        assert_eq!(children.len(), 3);
        assert_eq!(children[1]["OTIO_SCHEMA"], "Transition.1");
        assert_eq!(children[1]["transition_type"], "SMPTE_Dissolve");
        assert_eq!(children[1]["in_offset"]["value"], 7);
        assert_eq!(children[1]["out_offset"]["value"], 8);
        // The clips keep the ranges they were cut to.
        assert_eq!(children[2]["source_range"]["start_time"]["value"], 100);
        assert_eq!(children[2]["source_range"]["duration"]["value"], 60);
        // What OTIO cannot say is kept as metadata and named to the user.
        sequence.clips[0].fade_in = 10;
        sequence.clips[1].look.set(LookParam::Scale, 0, 0.5);
        sequence.clips[1].transition.as_mut().unwrap().kind = TransitionKind::WipeLeft;
        let omitted = otio_omissions(&sequence).unwrap();
        assert_eq!(
            omitted,
            "1 clip look(s), 1 clip(s) with fades, 1 dip(s) or wipe(s)"
        );
        let doc = sequence_otio(&sequence, &[], &sources).unwrap();
        let children = &doc["tracks"]["children"][0]["children"];
        assert_eq!(children[1]["transition_type"], "Custom_Transition");
        assert_eq!(children[0]["metadata"]["virtual"]["fades"]["in"], 10);
        assert_eq!(
            children[2]["metadata"]["virtual"]["look"][0]["param"],
            "scale"
        );
    }

    #[test]
    fn audio_clips_export_on_their_own_tracks_at_the_exact_rate() {
        use virtual_core::sequence::AUDIO_TRACK_BASE;
        let mut sequence = ShowSequence {
            fps_denominator: 1001,
            ..Default::default()
        };
        let video = SequenceClip {
            id: 3,
            track: 1,
            asset: 2,
            legacy_slot: None,
            kind: Default::default(),
            name: "Take".into(),
            start: 30,
            duration: 60,
            source_in: 15,
            link: 4,
            legacy_linked_audio: false,
            speed: 100,
            gain_cb: 0,
            fade_in: 0,
            fade_out: 0,
            look: Default::default(),
            transition: None,
            enabled: true,
        };
        // An L-cut: the audio runs ten frames longer than its picture.
        let audio = SequenceClip {
            id: 5,
            track: AUDIO_TRACK_BASE + 1,
            duration: 70,
            ..video.clone()
        };
        sequence.clips = vec![video, audio];
        sequence.add_track(false).unwrap();
        let sources = [(2, PathBuf::from("/tmp/take.mov"))];
        let doc = sequence_otio(&sequence, &[], &sources).unwrap();
        let tracks = doc["tracks"]["children"].as_array().unwrap();
        // Five video tracks and four audio tracks.
        assert_eq!(tracks.len(), 9);
        assert_eq!(
            (&tracks[4]["name"], &tracks[4]["kind"]),
            (&json!("V5"), &json!("Video"))
        );
        assert_eq!(tracks[4]["metadata"]["virtual"]["deck"], Value::Null);
        assert_eq!(tracks[1]["metadata"]["virtual"]["deck"], 1);
        assert_eq!(
            (&tracks[6]["name"], &tracks[6]["kind"]),
            (&json!("A2"), &json!("Audio"))
        );
        let (picture, sound) = (&tracks[1]["children"][1], &tracks[6]["children"][1]);
        assert_eq!(picture["source_range"]["duration"]["value"], 60);
        assert_eq!(sound["source_range"]["duration"]["value"], 70);
        assert_eq!(
            sound["source_range"]["start_time"],
            picture["source_range"]["start_time"]
        );
        assert_eq!(sound["media_references"], picture["media_references"]);
        assert_eq!(sound["metadata"]["virtual"]["link"], 4);
        // 29.97 is written as the exact ratio and as OTIO's floating rate.
        let rate = &doc["metadata"]["virtual"]["rate"];
        assert_eq!(
            (&rate["numerator"], &rate["denominator"]),
            (&json!(30_000), &json!(1001))
        );
        assert_eq!(doc["metadata"]["virtual"]["drop_frame"], true);
        let written = picture["source_range"]["duration"]["rate"]
            .as_f64()
            .unwrap();
        assert!((written - 30_000.0 / 1001.0).abs() < 1e-9);
        // Normal speed has no effect; a reversed half-speed clip has a time warp.
        assert_eq!(picture["effects"], json!([]));
        sequence.clips[0].speed = -50;
        sequence
            .markers
            .push(virtual_core::sequence::SequenceMarker {
                frame: 10,
                name: "Chorus".into(),
                duration: 20,
                color: 4,
            });
        let warped = sequence_otio(&sequence, &[], &sources).unwrap();
        let clip = &warped["tracks"]["children"][1]["children"][1];
        assert_eq!(clip["effects"][0]["OTIO_SCHEMA"], "LinearTimeWarp.1");
        assert_eq!(clip["effects"][0]["time_scalar"], -0.5);
        assert_eq!(clip["source_range"]["duration"]["value"], 60);
        assert_eq!(clip["metadata"]["virtual"]["source_frames"], 30);
        let marker = &warped["tracks"]["markers"][0];
        assert_eq!(marker["color"], "RED");
        assert_eq!(marker["marked_range"]["duration"]["value"], 20);
        // The picture track pads to the sequence end, which the audio sets.
        assert_eq!(
            tracks[1]["children"][2]["source_range"]["duration"]["value"],
            10
        );
    }

    #[test]
    fn nested_sequences_export_as_stacks_and_adjustments_keep_their_time() {
        use virtual_core::sequence_look::LookParam;
        let shot = |id: u64, start: u64, asset: u64| -> SequenceClip {
            serde_json::from_value(json!({"id":id, "track":0, "asset":asset, "name":"Shot",
                "start":start, "duration":60, "source_in":10}))
            .unwrap()
        };
        let child = ShowSequence {
            id: 8,
            fps: 24,
            clips: vec![shot(1, 0, 3)],
            ..Default::default()
        };
        let mut nest = shot(1, 0, 0);
        nest.kind = ClipKind::Sequence(8);
        let mut layer = shot(2, 60, 0);
        layer.kind = ClipKind::Adjustment;
        layer.look.set(LookParam::Contrast, 0, 1.5);
        let parent = ShowSequence {
            clips: vec![nest, layer, shot(3, 120, 3)],
            ..Default::default()
        };
        let sources = [(3, PathBuf::from("/tmp/shot.mov"))];
        let doc = sequence_otio(&parent, std::slice::from_ref(&child), &sources).unwrap();
        let children = doc["tracks"]["children"][0]["children"].as_array().unwrap();
        assert_eq!(children.len(), 3);
        assert_eq!(children[0]["OTIO_SCHEMA"], "Stack.1");
        assert_eq!(children[0]["source_range"]["start_time"]["value"], 10);
        // The nested sequence keeps the rate it was cut at.
        let inner = &children[0]["children"][0]["children"][0];
        assert_eq!(inner["source_range"]["duration"]["rate"], 24.0);
        assert_eq!(children[1]["OTIO_SCHEMA"], "Gap.1");
        assert_eq!(children[1]["source_range"]["duration"]["value"], 60);
        assert_eq!(children[1]["metadata"]["virtual"]["adjustment"], true);
        assert!(
            otio_omissions(&parent)
                .unwrap()
                .contains("1 adjustment layer(s)")
        );
        assert!(sequence_otio(&parent, &[], &sources).is_err());
    }
}
