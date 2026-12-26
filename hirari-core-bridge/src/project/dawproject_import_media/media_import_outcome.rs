use super::*;

pub(in crate::dawproject) struct MediaImportOutcome {
    pub regions: Vec<ProjectRegion>,
    pub warp_markers: Vec<WarpMarkerContract>,
    pub midi_notes: Vec<MidiNoteContract>,
    pub embedded_media_count: usize,
}

#[allow(clippy::too_many_arguments)]
pub(in crate::dawproject) fn import_content(
    archive: &mut ZipArchive<File>,
    arrangement: roxmltree::Node<'_, '_>,
    external_tracks: &[roxmltree::Node<'_, '_>],
    track_ids: &HashMap<String, u32>,
    track_content: &[(String, String)],
    tracks: &mut Vec<ProjectTrack>,
    plugin_parameter_refs_by_track: &HashMap<String, HashMap<String, (u32, u32)>>,
    tempo_events: &[TempoEventContract],
    base_bpm: f64,
    sample_rate: f64,
    asset_dir: &Path,
    asset_dir_name: &str,
    destination_parent: &Path,
) -> Result<MediaImportOutcome> {

    let mut regions = Vec::new();
    let mut warp_markers = Vec::new();
    let mut midi_notes = Vec::new();
let mut media_path_by_source = HashMap::<String, String>::new();
    let mut total_media_bytes = 0u64;
    let mut embedded_media_count = 0usize;
    let mut automation_point_count = 0usize;
    include!("dawproject_import_media_content.rs")
}
