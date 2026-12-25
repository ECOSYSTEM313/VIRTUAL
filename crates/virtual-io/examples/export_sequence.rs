//! Export source edits from a saved VIRTUAL project without opening the GUI.
use std::path::PathBuf;
use virtual_io::{export_sequence_otio, load_project, resolve_media_paths};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let project_path = PathBuf::from(
        args.next()
            .ok_or("usage: export_sequence show.virtual output.otio")?,
    );
    let output_path = PathBuf::from(args.next().ok_or("missing output.otio path")?);
    let mut project = load_project(&project_path)?;
    resolve_media_paths(
        &mut project,
        project_path.parent().unwrap_or(std::path::Path::new(".")),
    );
    // The files of the pool, by asset.
    let sources: Vec<_> = project
        .media
        .iter()
        .filter(|asset| !asset.path.as_os_str().is_empty())
        .map(|asset| (asset.id, asset.path.clone()))
        .collect();
    let others = &project.other_sequences;
    let nested = virtual_core::sequence::sequences_inside(&project.sequence, others);
    for sequence in std::iter::once(&project.sequence).chain(nested) {
        virtual_media::validate_sequence_sources(sequence, &sources)?;
    }
    export_sequence_otio(&output_path, &project.sequence, others, &sources)?;
    println!("Exported {}", output_path.display());
    Ok(())
}
