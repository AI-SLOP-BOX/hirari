//! DawProject archive reader importing a project into Hirari, split out of dawproject.rs.
use super::*;

pub(in crate::dawproject) struct ImportAssetCleanup {
    path: PathBuf,
    keep: bool,
}

impl Drop for ImportAssetCleanup {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

/// Import DAWproject 1.0 arrangement data and embedded audio media into a native
/// Hirari project. The generated media directory is unique and stored beside
/// the destination project so the resulting document remains relocatable as a
/// pair. Hirari built-in devices and their normalized parameters are restored;
/// unsupported third-party devices are skipped and counted in the report.
pub fn import_dawproject_file(
    source: &Path,
    destination: &Path,
    sample_rate: f64,
) -> Result<DawProjectImportReport> {
    if source.as_os_str().is_empty() || destination.as_os_str().is_empty() {
        bail!("DAWproject source and destination must not be empty");
    }
    if !sample_rate.is_finite()
        || sample_rate.fract() != 0.0
        || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
    {
        bail!("target project sample rate is invalid");
    }
    let destination_parent = crate::support_parent_dir::parent_or_dot(destination);
    fs::create_dir_all(destination_parent).with_context(|| {
        format!(
            "could not create project directory {}",
            destination_parent.display()
        )
    })?;
    let import_id = uuid::Uuid::new_v4().simple().to_string();
    let asset_dir_name = format!(
        "{}-media-{import_id}",
        destination
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("project")
    );
    let asset_dir = destination_parent.join(&asset_dir_name);
    let mut asset_cleanup = ImportAssetCleanup {
        path: asset_dir.clone(),
        keep: false,
    };
    let input = File::open(source)
        .with_context(|| format!("could not open DAWproject {}", source.display()))?;
    let mut archive = ZipArchive::new(input).context("DAWproject is not a valid ZIP archive")?;
    if archive.len() > 65_536 {
        bail!("DAWproject contains too many archive entries");
    }
    let mut archive_names = std::collections::HashSet::with_capacity(archive.len());
    for name in archive.file_names() {
        let name = name
            .map_err(anyhow::Error::msg)
            .context("DAWproject archive entry is unreadable")?;
        if !archive_names.insert(name.into_owned()) {
            bail!("DAWproject contains a duplicate archive entry");
        }
    }
    let project_xml = read_zip_text(&mut archive, "project.xml", 64 * 1024 * 1024)?;
    let metadata_xml = read_zip_text_optional(&mut archive, "metadata.xml", 4 * 1024 * 1024)?;
    let title = metadata_xml
        .as_deref()
        .and_then(|xml| {
            let document = roxmltree::Document::parse(xml).ok()?;
            document
                .descendants()
                .find(|node| node.has_tag_name("Title"))
                .and_then(|node| node.text())
                .map(str::trim)
                .filter(|title| !title.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| {
            source
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("Imported DAWproject")
                .to_owned()
        });
    let xml =
        roxmltree::Document::parse(&project_xml).context("DAWproject project.xml is malformed")?;
    let root = xml.root_element();
    if !root.has_tag_name("Project") || root.attribute("version") != Some("1.0") {
        bail!("only DAWproject version 1.0 is supported");
    }
    let transport = root.children().find(|node| node.has_tag_name("Transport"));
    let base_bpm = transport
        .and_then(|node| node.children().find(|child| child.has_tag_name("Tempo")))
        .and_then(|node| node.attribute("value"))
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(120.0);
    if !(20.0..=300.0).contains(&base_bpm) {
        bail!("DAWproject tempo is outside Hirari's supported range (20–300 BPM)");
    }
    let (base_numerator, base_denominator) = transport
        .and_then(|node| {
            node.children()
                .find(|child| child.has_tag_name("TimeSignature"))
        })
        .map(|node| {
            let numerator = node
                .attribute("numerator")
                .and_then(|v| v.parse().ok())
                .unwrap_or(4);
            let denominator = node
                .attribute("denominator")
                .and_then(|v| v.parse().ok())
                .unwrap_or(4);
            (numerator, denominator)
        })
        .unwrap_or((4, 4));
    let tempo_events = parse_tempo_events(root, base_bpm)?;
    let time_signature_events =
        parse_time_signature_events(root, base_numerator, base_denominator)?;
    let arrangement = root
        .descendants()
        .find(|node| node.has_tag_name("Arrangement"))
        .context("DAWproject arrangement is missing")?;
    let structure = root
        .children()
        .find(|node| node.has_tag_name("Structure"))
        .context("DAWproject track structure is missing")?;
    let external_tracks = structure
        .descendants()
        .filter(|node| node.has_tag_name("Track"))
        .collect::<Vec<_>>();
    if external_tracks.len() > crate::project::MAX_PROJECT_TRACKS {
        bail!("DAWproject contains too many tracks");
    }
    #[path = "dawproject_import_tracks.rs"]
    mod tracks_;
    #[path = "dawproject_import_media.rs"]
    mod media_;

    let TrackBuildOutcome {
        track_ids,
        mut tracks,
        track_content,
        plugin_parameter_refs_by_track,
        unsupported_plugin_count,
        tempo_events,
        time_signature_events,
    } = build_tracks(
        &external_tracks,
        structure,
        base_bpm,
        base_numerator,
        base_denominator,
        tempo_events,
        time_signature_events,
    )?;

    let MediaImportOutcome {
        mut regions,
        mut warp_markers,
        midi_notes,
        embedded_media_count,
    } = import_content(
        &mut archive,
        arrangement,
        &external_tracks,
        &track_ids,
        &track_content,
        &mut tracks,
        &plugin_parameter_refs_by_track,
        &tempo_events,
        base_bpm,
        sample_rate,
        &asset_dir,
        &asset_dir_name,
        &destination_parent,
    )?;

    use media_::{import_content, MediaImportOutcome};
    use tracks_::{build_tracks, TrackBuildOutcome};

    let mut markers = Vec::new();
    for marker in arrangement
        .descendants()
        .filter(|node| node.has_tag_name("Marker"))
    {
        if markers.len() >= 65_536 {
            bail!("DAWproject contains too many arrangement markers");
        }
        let position = optional_number(&marker, "time").unwrap_or(0.0);
        let marker_unit = marker
            .parent()
            .and_then(|parent| parent.attribute("timeUnit"))
            .unwrap_or("beats");
        let beat = match marker_unit {
            "beats" => position,
            "seconds" if position >= 0.0 => {
                let sample = (position * sample_rate).round();
                if !sample.is_finite() || sample > u64::MAX as f64 {
                    bail!("DAWproject marker position exceeds the timeline range");
                }
                samples_to_beats(sample as u64, sample_rate, &tempo_events, base_bpm)?
            }
            other => bail!("unsupported DAWproject marker time unit: {other}"),
        };
        let label = marker.attribute("name").unwrap_or("Marker").trim();
        if !label.is_empty() {
            let label = bounded_utf8(label, 128);
            let beat = beat.max(0.0);
            // Custom color/endBeat attributes (see export): forgiving
            // parse — absent, unparseable, over-long, or non-ranging
            // values read as the defaults (no color / point marker),
            // matching files written by other DAWs. The end follows
            // the marker's own time unit, like the start above.
            let color = marker
                .attribute("color")
                .filter(|value| value.len() <= 32 && !value.contains('\0'))
                .unwrap_or_default()
                .to_owned();
            let end_beat = optional_number(&marker, "endBeat")
                .and_then(|end| match marker_unit {
                    "beats" => Some(end),
                    "seconds" if end >= 0.0 => {
                        let sample = (end * sample_rate).round();
                        (sample.is_finite() && sample <= u64::MAX as f64)
                            .then(|| sample as u64)
                            .and_then(|sample| {
                                samples_to_beats(sample, sample_rate, &tempo_events, base_bpm)
                                    .ok()
                            })
                    }
                    _ => None,
                })
                .filter(|end| *end > beat);
            // The exported id is `marker-<n>` (see export): keep it
            // when present and unused, otherwise fall back to the
            // next free id above the largest seen so far, mirroring
            // the repeat-section import below.
            let parsed_id = marker
                .attribute("id")
                .and_then(|id| id.strip_prefix("marker-"))
                .and_then(|id| id.parse::<u32>().ok())
                .filter(|id| *id > 0);
            let id = match parsed_id {
                Some(id) if !markers.iter().any(|existing: &MarkerContract| existing.id == id) => id,
                _ => markers
                    .iter()
                    .map(|existing: &MarkerContract| existing.id)
                    .max()
                    .unwrap_or(0)
                    .checked_add(1)
                    .context("marker id range exceeded")?,
            };
            markers.push(MarkerContract {
                id,
                label,
                beat,
                color,
                end_beat,
            });
        }
    }
    // Warp markers are sorted after the regions below: canonical order
    // groups them by region document order, and region ids were assigned
    // in file order, so sorting by numeric id here would break once the
    // regions themselves are reordered into track/start order.
    // Canonical Hirari marker order is (beat, id); a DAWproject lists
    // markers in file order, which need not agree.
    markers.sort_by(|a, b| a.beat.total_cmp(&b.beat).then_with(|| a.id.cmp(&b.id)));
    // Batch 580: authored repeat sections (custom element).
    // Lenient like the note attributes: invalid rows are
    // skipped, rows are canonicalized, and overlapping rows
    // after the first are dropped so the document validates.
    let mut repeat_sections: Vec<crate::project_contracts::RepeatSectionContract> = Vec::new();
    for node in arrangement
        .descendants()
        .filter(|node| node.has_tag_name("RepeatSection"))
    {
        if repeat_sections.len() >= 1024 {
            bail!("DAWproject contains too many repeat sections");
        }
        let Some(start) = optional_number(&node, "start") else {
            continue;
        };
        let Some(end) = optional_number(&node, "end") else {
            continue;
        };
        if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start {
            continue;
        }
        let parsed_id = node
            .attribute("id")
            .and_then(|id| id.strip_prefix("repeat-"))
            .and_then(|id| id.parse::<u32>().ok())
            .filter(|id| *id > 0);
        let id = match parsed_id {
            Some(id) if !repeat_sections.iter().any(|s| s.id == id) => id,
            _ => repeat_sections.iter().map(|s| s.id).max().unwrap_or(0) + 1,
        };
        repeat_sections.push(crate::project_contracts::RepeatSectionContract {
            id,
            start_beat: start,
            end_beat: end,
        });
    }
    repeat_sections.sort_by(|a, b| {
        a.start_beat
            .total_cmp(&b.start_beat)
            .then_with(|| a.end_beat.total_cmp(&b.end_beat))
            .then_with(|| a.id.cmp(&b.id))
    });
    {
        let mut accepted: Vec<crate::project_contracts::RepeatSectionContract> = Vec::new();
        for section in repeat_sections {
            if accepted
                .last()
                .is_some_and(|last| section.start_beat < last.end_beat)
            {
                continue;
            }
            accepted.push(section);
        }
        repeat_sections = accepted;
    }
    // Batch 584: transport cycle (custom element, beats or
    // seconds); the first valid range wins.
    let mut cycle_start_sample = 0u64;
    let mut cycle_end_sample = 0u64;
    let mut cycle_enabled = false;
    if let Some(cycle_node) = root
        .descendants()
        .find(|node| node.has_tag_name("Cycle"))
    {
        let unit = cycle_node.attribute("timeUnit").unwrap_or("beats");
        if let (Some(start), Some(end)) = (
            optional_number(&cycle_node, "start"),
            optional_number(&cycle_node, "end"),
        ) {
            let start_sample =
                timeline_position_to_samples(start, unit, sample_rate, &tempo_events, base_bpm)?;
            let end_sample =
                timeline_position_to_samples(end, unit, sample_rate, &tempo_events, base_bpm)?;
            if end_sample > start_sample {
                cycle_start_sample = start_sample;
                cycle_end_sample = end_sample;
                cycle_enabled = true;
            }
        }
    }
    // Canonical Hirari region order is track document order, then start.
    // A DAWproject lists clips in file order, which need not agree, and
    // the document validator would refuse the unsorted table.
    let track_positions = tracks
        .iter()
        .enumerate()
        .map(|(index, track)| (track.id, index))
        .collect::<std::collections::HashMap<u32, usize>>();
    regions.sort_by_key(|region| {
        (
            track_positions
                .get(&region.track_id)
                .copied()
                .unwrap_or(usize::MAX),
            region.start,
        )
    });
    let region_positions = regions
        .iter()
        .enumerate()
        .map(|(index, region)| (region.id, index))
        .collect::<std::collections::HashMap<u32, usize>>();
    warp_markers.sort_by_key(|marker| {
        (
            region_positions
                .get(&marker.region_id)
                .copied()
                .unwrap_or(usize::MAX),
            marker.timeline_sample,
        )
    });
    let document = ProjectDocument {
        schema_version: crate::project::PROJECT_SCHEMA_VERSION,
        contract_version: crate::project_contracts::PROJECT_CONTRACT_VERSION,
        project_id: uuid::Uuid::new_v4().to_string(),
        metadata: ProjectMetadata {
            name: title,
            version: crate::project::PROJECT_SCHEMA_VERSION,
            bpm: base_bpm as f32,
            tracks_count: tracks.len() as u32,
            key_root: 0,
            scale_type: 0,
        },
        sample_rate,
        master_gain: 1.0,
        cycle_start_sample,
        cycle_end_sample,
        cycle_enabled,
        punch_start_sample: None,
        punch_end_sample: None,
        punch_enabled: false,
        metronome_enabled: false,
        tracks,
        aux_track_ids: Vec::new(),
        regions,
        plugin_instances: Vec::new(),
        midi_learn_mappings: Vec::new(),
        midi_notes,
        chord_track: Vec::new(),
        midi_events: Vec::new(),
        tempo_events,
        time_signature_events,
        macro_mappings: Vec::new(),
        macro_values: Vec::new(),
        warp_markers,
        render_targets: Vec::new(),
        freeze_artifacts: Vec::new(),
        sidechain_routes: Vec::new(),
        feedback_routes: Vec::new(),
        audio_routes: Vec::new(),
        audio_input_assignments: Vec::new(),
        step_sequencer_patterns: Vec::new(),
        openutau_vocals: Vec::new(),
        comp_takes: Vec::new(),
        comp_segments: Vec::new(),
        track_stacks: Vec::new(),
        track_stack_base_volumes: Vec::new(),
        markers,
        repeat_sections,
        drum_lane_names: Vec::new(),
        arranger_sections: Vec::new(),
        groove_templates: Vec::new(),
        hitpoints: Vec::new(),
        clip_controller_events: Vec::new(),
        vca_groups: Vec::new(),
        hardware_inserts: Vec::new(),
        control_room: None,
        mix_snapshots: Vec::new(),
        ara2_document: None,
        key_signature_events: Vec::new(),
        track_versions: Vec::new(),
        audio_track_versions: Vec::new(),
        score_system_breaks: Vec::new(),
        score_page_breaks: Vec::new(),
        score_publication: Default::default(),
        workspace_layouts: Default::default(),
    };
    document
        .validate()
        .context("imported DAWproject cannot be represented as a Hirari project")?;
    document
        .save_atomic(&destination.to_string_lossy())
        .context("could not save imported Hirari project")?;
    asset_cleanup.keep = true;
    Ok(DawProjectImportReport {
        track_count: document.tracks.len(),
        audio_clip_count: document.regions.len(),
        midi_note_count: document.midi_notes.len(),
        embedded_media_count,
        unsupported_plugin_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav_bytes(frames: u32) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(44 + frames as usize * 2);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&48_000u32.to_le_bytes());
        bytes.extend_from_slice(&96_000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(frames * 2).to_le_bytes());
        bytes.resize(44 + frames as usize * 2, 0);
        bytes
    }

    fn clip_xml(name: &str, file: &str, time: &str) -> String {
        format!(
            "<Clips id=\"clips-{name}\" timeUnit=\"beats\"><Clip name=\"{name}\" time=\"{time}\" duration=\"0.2\" contentTimeUnit=\"seconds\" playStart=\"0\" enable=\"true\" fadeTimeUnit=\"seconds\" fadeInTime=\"0\" fadeOutTime=\"0\"><Warps id=\"warps-{name}\" timeUnit=\"beats\" contentTimeUnit=\"seconds\"><Audio id=\"audio-{name}\" timeUnit=\"seconds\" duration=\"0.1\" channels=\"1\" sampleRate=\"48000\"><File path=\"{file}\"/></Audio><Warp time=\"0\" contentTime=\"0\"/><Warp time=\"0.1\" contentTime=\"0.05\"/></Warps><Lanes id=\"clip-lanes-{name}\" timeUnit=\"beats\"></Lanes></Clip></Clips>"
        )
    }

    // Region ids are assigned in file order, but clips within a track
    // need not be listed chronologically. After regions are re-sorted
    // into canonical (track, start) order, warp markers must follow
    // region document order — sorting them by numeric region id used
    // to make the imported document fail validation.
    #[test]
    fn warp_markers_follow_region_document_order_after_import() {
        let root = std::env::temp_dir().join(format!(
            "hirari-dawproject-import-order-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let project_xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
             <Project version=\"1.0\"><Application name=\"OtherDAW\" version=\"1.0\"/>\
             <Transport><Tempo id=\"tempo-base\" name=\"Tempo\" unit=\"bpm\" min=\"20\" max=\"666\" value=\"120\"/><TimeSignature id=\"ts\" name=\"Time Signature\" numerator=\"4\" denominator=\"4\"/></Transport>\
             <Structure>\
             <Track id=\"t1\" name=\"First\" contentType=\"audio\" loaded=\"true\"><Channel id=\"c1\" role=\"regular\" audioChannels=\"2\" solo=\"false\"><Devices></Devices></Channel></Track>\
             </Structure>\
             <Arrangement id=\"arrangement\"><Lanes id=\"arrangement-lanes\" timeUnit=\"beats\">\
             <Lanes id=\"lanes-t1\" track=\"t1\" timeUnit=\"beats\">{}{}</Lanes>\
             </Lanes></Arrangement></Project>",
            clip_xml("Late", "audio/b.wav", "0.2"),
            clip_xml("Early", "audio/a.wav", "0"),
        );
        let archive_path = root.join("swap.dawproject");
        {
            let file = File::create(&archive_path).unwrap();
            let mut archive = ZipWriter::new(file);
            let options = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .last_modified_time(crate::project_archive::fixed_zip_time());
            archive.start_file("project.xml", options).unwrap();
            archive.write_all(project_xml.as_bytes()).unwrap();
            archive.start_file("metadata.xml", options).unwrap();
            archive.write_all(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><MetaData><Title>Swap</Title></MetaData>").unwrap();
            archive.start_file("audio/a.wav", options).unwrap();
            archive.write_all(&wav_bytes(4_800)).unwrap();
            archive.start_file("audio/b.wav", options).unwrap();
            archive.write_all(&wav_bytes(4_800)).unwrap();
            archive.finish().unwrap();
        }
        let destination = root.join("imported.hirari");
        let report = import_dawproject_file(&archive_path, &destination, 48_000.0)
            .expect("import must accept lanes listed out of track order");
        assert_eq!(report.audio_clip_count, 2);
        let document = ProjectDocument::load(destination.to_str().unwrap()).unwrap();
        let region_order: Vec<(u32, u32)> = document
            .regions
            .iter()
            .map(|region| (region.id, region.track_id))
            .collect();
        assert_eq!(region_order, vec![(2, 1), (1, 1)]);
        let warp_region_order: Vec<u32> = document
            .warp_markers
            .iter()
            .map(|marker| marker.region_id)
            .collect();
        assert_eq!(warp_region_order, vec![2, 2, 1, 1]);
        let _ = fs::remove_dir_all(&root);
    }
}
