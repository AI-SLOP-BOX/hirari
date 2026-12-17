//! DawProject archive writer and project XML builder, split out of dawproject.rs.
use super::*;

pub(in crate::dawproject) struct EmbeddedMedia {
    source: PathBuf,
    archive_path: String,
}

/// Export a native project document to a DAWproject 1.0 archive.
///
/// Supported audio media is embedded in the archive. Relative source paths resolve from
/// the directory containing `source_project` and — mirroring native
/// load/save — must canonical-resolve (after following symlinks) inside
/// that directory; absolute source paths are allowed by design. The
/// embedded filename's extension is taken from the resolved target, not
/// from a symlink's name, so `link.wav` -> `real.flac` embeds as `.flac`.
/// Destination replacement is atomic after the complete ZIP archive has
/// been flushed and synced.
pub fn export_dawproject_file(
    document: &ProjectDocument,
    source_project: &Path,
    destination: &Path,
) -> Result<DawProjectExportReport> {
    document.validate().context("project cannot be exported")?;
    if destination.as_os_str().is_empty() {
        bail!("DAWproject destination must not be empty");
    }
    let source_root = crate::support_parent_dir::parent_or_dot(source_project);
    let (project_xml, media) = build_project_xml(document, source_root)?;
    let metadata_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<MetaData><Title>{}</Title></MetaData>",
        escape_xml(&document.metadata.name)
    );
    let parent = crate::support_parent_dir::parent_or_dot(destination);
    fs::create_dir_all(parent)
        .with_context(|| format!("could not create export directory {}", parent.display()))?;
    let temporary = temporary_path(destination);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .with_context(|| format!("could not create temporary export {}", temporary.display()))?;
    if let Err(error) = write_archive(&mut file, &project_xml, &metadata_xml, &media) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    file.flush().context("could not flush DAWproject archive")?;
    file.sync_all()
        .context("could not sync DAWproject archive")?;
    drop(file);
    if destination.exists() {
        let backup = temporary_path(destination).with_extension("dawproject.previous");
        fs::rename(destination, &backup)
            .with_context(|| format!("could not preserve {}", destination.display()))?;
        if let Err(error) = fs::rename(&temporary, destination) {
            let _ = fs::rename(&backup, destination);
            let _ = fs::remove_file(&temporary);
            return Err(error).context("could not publish DAWproject archive");
        }
        let _ = fs::remove_file(backup);
    } else {
        fs::rename(&temporary, destination)
            .with_context(|| format!("could not publish {}", destination.display()))?;
    }
    Ok(DawProjectExportReport {
        track_count: document.tracks.len(),
        audio_clip_count: document.regions.len(),
        midi_note_count: document.midi_notes.len(),
        embedded_media_count: media.len(),
        unsupported_plugin_count: document.plugin_instances.len(),
    })
}

pub(in crate::dawproject) fn build_project_xml(
    document: &ProjectDocument,
    source_root: &Path,
) -> Result<(String, HashMap<String, EmbeddedMedia>)> {
    let mut media = HashMap::new();
    let mut total_media_bytes = 0u64;
    let mut structure = String::new();
    let mut lanes = String::new();
    for track in &document.tracks {
        let track_id = format!("track-{}", track.id);
        let channel_id = format!("channel-{}", track.id);
        let regions = document
            .regions
            .iter()
            .filter(|region| region.track_id == track.id)
            .collect::<Vec<_>>();
        let notes = document
            .midi_notes
            .iter()
            .filter(|note| note.track_id == track.id)
            .collect::<Vec<_>>();
        let content_type = match (
            !regions.is_empty(),
            !notes.is_empty(),
            track.track_type.as_str(),
        ) {
            (true, true, _) => "audio notes",
            (true, false, _) => "audio",
            (false, true, _) => "notes",
            (false, false, "Instrument" | "Midi" | "MIDI") => "notes",
            _ => "audio",
        };
        let (device_xml, plugin_parameter_refs) = plugin_devices_xml(track, document);
        structure.push_str(&format!(
            "<Track id=\"{track_id}\" name=\"{}\" contentType=\"{content_type}\" loaded=\"true\"><Channel id=\"{channel_id}\" role=\"regular\" audioChannels=\"2\" solo=\"{}\"><Devices>{device_xml}</Devices><Mute id=\"mute-{}\" name=\"Mute\" value=\"{}\"/><Pan id=\"pan-{}\" name=\"Pan\" unit=\"normalized\" min=\"0\" max=\"1\" value=\"{:.9}\"/><Volume id=\"volume-{}\" name=\"Volume\" unit=\"linear\" min=\"0\" max=\"2\" value=\"{:.9}\"/></Channel></Track>",
            escape_xml(&track.name),
            track.solo,
            track.id,
            track.muted,
            track.id,
            normalized_pan(track.pan),
            track.id,
            track.volume
        ));
        lanes.push_str(&format!(
            "<Lanes id=\"lanes-{}\" track=\"{track_id}\" timeUnit=\"beats\">",
            track.id
        ));
        for region in regions {
            let source = resolve_region_path(source_root, region)?;
            let size = fs::metadata(&source)
                .with_context(|| format!("audio is unavailable: {}", source.display()))?
                .len();
            if size > MAX_MEDIA_FILE_BYTES {
                bail!("audio file exceeds the DAWproject 2 GiB per-file limit");
            }
            total_media_bytes = total_media_bytes.saturating_add(size);
            if total_media_bytes > MAX_TOTAL_MEDIA_BYTES {
                bail!("embedded audio exceeds the DAWproject 8 GiB total limit");
            }
            let extension = supported_audio_extension(source.to_string_lossy().as_ref()).context(
                "DAWproject export supports WAV, AIFF, FLAC, MP3, Ogg, AAC, and M4A media",
            )?;
            let archive_path = format!(
                "audio/track-{}_region-{}.{}",
                track.id, region.id, extension
            );
            let (channels, sample_rate, source_frames) = read_audio_info(&source)?;
            media.insert(
                archive_path.clone(),
                EmbeddedMedia {
                    source,
                    archive_path: archive_path.clone(),
                },
            );
            let clip_start = samples_to_beats(
                region.start,
                document.sample_rate,
                &document.tempo_events,
                f64::from(document.metadata.bpm),
            )?;
            let clip_end = samples_to_beats(
                region.start.saturating_add(region.length),
                document.sample_rate,
                &document.tempo_events,
                f64::from(document.metadata.bpm),
            )?;
            let clip_duration = (clip_end - clip_start).max(0.000_001);
            let source_offset = region.source_offset as f64 / f64::from(sample_rate);
            let source_duration = source_frames as f64 / f64::from(sample_rate);
            // DAWproject v1 carries fade lengths but no standard
            // fade-curve shape (batch 610): non-default shapes ride
            // as custom fadeInShape/fadeOutShape clip attributes
            // (only when set, so plain clips keep the historical
            // byte shape; re-import defaults to Linear when absent).
            let fade_in = region.fade_in_samples as f64 / document.sample_rate;
            let fade_out = region.fade_out_samples as f64 / document.sample_rate;
            let fade_in_shape_attr = if region.fade_in_shape != 0 {
                format!(" fadeInShape=\"{}\"", region.fade_in_shape.min(3))
            } else {
                String::new()
            };
            let fade_out_shape_attr = if region.fade_out_shape != 0 {
                format!(" fadeOutShape=\"{}\"", region.fade_out_shape.min(3))
            } else {
                String::new()
            };
            // DAWproject v1 carries no per-clip lock: a locked clip
            // rides as a custom locked="true" clip attribute (only
            // when set, so unlocked clips keep the historical byte
            // shape; re-import defaults to editable when absent).
            let locked_attr = if region.locked { " locked=\"true\"" } else { "" };
            // DAWproject v1 carries no per-clip reverse or repeat
            // count: a reversed clip rides as a custom
            // reverse="true" clip attribute and a repeated clip
            // as loopCount="<n>" (only when set, so forward,
            // single-pass clips keep the historical byte shape;
            // re-import defaults to forward / one pass when
            // absent). The exported clip duration stays a single
            // pass (region.length): loop_count repeats that pass
            // on the Hirari timeline and is not folded into the
            // duration other DAWs see.
            let reverse_attr = if region.reverse { " reverse=\"true\"" } else { "" };
            let loop_count_attr = if region.loop_count != 1 {
                format!(" loopCount=\"{}\"", region.loop_count)
            } else {
                String::new()
            };
            let mut region_warps = document
                .warp_markers
                .iter()
                .filter(|marker| marker.region_id == region.id)
                .collect::<Vec<_>>();
            region_warps.sort_by_key(|marker| marker.timeline_sample);
            let mut warp_xml = String::new();
            for marker in &region_warps {
                let time = samples_to_beats(
                    marker.timeline_sample,
                    document.sample_rate,
                    &document.tempo_events,
                    f64::from(document.metadata.bpm),
                )? - clip_start;
                let content_time = marker.source_sample as f64 / f64::from(sample_rate);
                warp_xml.push_str(&format!(
                    "<Warp time=\"{time:.9}\" contentTime=\"{content_time:.9}\"/>"
                ));
            }
            let audio_warps = format!(
                "<Warps id=\"warps-{}-{}\" timeUnit=\"beats\" contentTimeUnit=\"seconds\"><Audio id=\"audio-{}-{}\" timeUnit=\"seconds\" duration=\"{source_duration:.9}\" channels=\"{channels}\" sampleRate=\"{sample_rate}\"><File path=\"{archive_path}\"/></Audio>{warp_xml}</Warps>",
                track.id,
                region.id,
                track.id, region.id
            );
            // DAWproject v1 has no clip source-length attribute
            // and this writer never emits playStop: re-import
            // derives the span from playStop, else the last warp
            // content anchor, else the rate-scaled timeline
            // length. Write the span as a custom sourceLength
            // (seconds, like playStart) only when that derived
            // value would not reproduce it, so plain clips keep
            // the historical byte shape. A zero source_length is
            // the legacy sentinel the validator reads as the
            // timeline length, so compare that effective length.
            // The timeline validity gate mirrors import, which
            // refuses a sub-sample timeline span before either
            // derived rule, so an invalid timeline span also
            // counts as not reproducible.
            let effective_source_length = if region.source_length > 0 {
                region.source_length
            } else {
                region.length
            };
            let timeline_source_length = (region.length as f64 * f64::from(sample_rate)
                / document.sample_rate)
                .round();
            let derived_source_length = if !timeline_source_length.is_finite()
                || timeline_source_length < 1.0
                || timeline_source_length > u64::MAX as f64
            {
                None
            } else if let Some(last_warp_source) = region_warps
                .iter()
                .map(|marker| marker.source_sample)
                .max()
            {
                if last_warp_source > region.source_offset {
                    Some(last_warp_source - region.source_offset)
                } else {
                    Some(timeline_source_length as u64)
                }
            } else {
                Some(timeline_source_length as u64)
            };
            let source_length_attr = if derived_source_length == Some(effective_source_length) {
                String::new()
            } else {
                format!(
                    " sourceLength=\"{:.9}\"",
                    effective_source_length as f64 / f64::from(sample_rate)
                )
            };
            // DAWproject v1 carries no per-clip warp ratio: a
            // non-default ratio rides as a custom warpRatio
            // clip attribute (only when set, so plain clips
            // keep the historical byte shape; re-import
            // defaults to 1.0 when absent). The ratio is not
            // exactly derivable from the exported length and
            // source span: deriving a timeline length from a
            // source span rounds up (ceil), warp markers can
            // fix the timeline span independently of the
            // ratio, and validation only bounds the ratio
            // (plus its trim implication) instead of enforcing
            // length == ceil(source / (ratio * rate
            // conversion)). So a non-default ratio is always
            // written rather than suppressed as derived; the
            // import-side derivation it could be suppressed
            // against is exactly the 1.0 default.
            let warp_ratio_attr = if (region.warp_ratio - 1.0).abs() > f64::EPSILON
                && (0.5..=2.0).contains(&region.warp_ratio)
            {
                format!(" warpRatio=\"{:.9}\"", region.warp_ratio)
            } else {
                String::new()
            };
            let mut clip_lanes = String::new();
            if (region.clip_gain - 1.0).abs() > f32::EPSILON {
                clip_lanes.push_str(&format!(
                    "<Points id=\"clip-gain-{}-{}\" timeUnit=\"beats\" unit=\"linear\"><Target expression=\"gain\"/><RealPoint time=\"0\" value=\"{:.9}\" interpolation=\"hold\"/></Points>",
                    track.id, region.id, region.clip_gain
                ));
            }
            if region.pitch_semitones.abs() > f32::EPSILON {
                clip_lanes.push_str(&format!(
                    "<Points id=\"clip-transpose-{}-{}\" timeUnit=\"beats\" unit=\"semitones\"><Target expression=\"transpose\"/><RealPoint time=\"0\" value=\"{:.9}\" interpolation=\"hold\"/></Points>",
                    track.id, region.id, region.pitch_semitones
                ));
            }
            // The standard Clip id carries the region id
            // (`clip-<n>`, like `marker-<n>` / `track-<n>`) so a
            // non-sequential id survives the round trip; unlike the
            // custom attributes above it is always written.
            lanes.push_str(&format!(
                "<Clips id=\"clips-{}-{}\" timeUnit=\"beats\"><Clip id=\"clip-{}\" name=\"{}\" time=\"{clip_start:.9}\" duration=\"{clip_duration:.9}\" contentTimeUnit=\"seconds\" playStart=\"{source_offset:.9}\" enable=\"{}\" fadeTimeUnit=\"seconds\" fadeInTime=\"{fade_in:.9}\" fadeOutTime=\"{fade_out:.9}\"{fade_in_shape_attr}{fade_out_shape_attr}{locked_attr}{reverse_attr}{loop_count_attr}{source_length_attr}{warp_ratio_attr}>{audio_warps}<Lanes id=\"clip-lanes-{}-{}\" timeUnit=\"beats\">{clip_lanes}</Lanes></Clip></Clips>",
                track.id,
                region.id,
                region.id,
                escape_xml(&region.name),
                !region.muted,
                track.id,
                region.id
            ));
        }
        if !notes.is_empty() {
            let mut positioned = Vec::with_capacity(notes.len());
            for note in notes {
                let end_sample = note
                    .start_sample
                    .checked_add(note.length_samples)
                    .context("MIDI note end sample overflows")?;
                positioned.push((
                    samples_to_beats(
                        note.start_sample,
                        document.sample_rate,
                        &document.tempo_events,
                        f64::from(document.metadata.bpm),
                    )?,
                    samples_to_beats(
                        end_sample,
                        document.sample_rate,
                        &document.tempo_events,
                        f64::from(document.metadata.bpm),
                    )?,
                    note,
                ));
            }
            // Document note order is user/import order; the exported clip
            // reads chronologically, so sort by start (stable) to keep the
            // archive identical for equivalent documents.
            positioned.sort_by(|left, right| left.0.total_cmp(&right.0));
            let clip_start = positioned
                .iter()
                .map(|(start, _, _)| *start)
                .fold(f64::INFINITY, f64::min);
            let clip_end = positioned
                .iter()
                .map(|(_, end, _)| *end)
                .fold(f64::NEG_INFINITY, f64::max);
            lanes.push_str(&format!(
                "<Clips id=\"notes-clips-{}\" timeUnit=\"beats\"><Clip time=\"{clip_start:.9}\" duration=\"{:.9}\" contentTimeUnit=\"beats\"><Notes id=\"notes-{}\" timeUnit=\"beats\">",
                track.id,
                (clip_end - clip_start).max(0.000_001),
                track.id
            ));
            for (start, end, note) in positioned {
                // Notation authorship rides along only when set
                // (batch 462), so plain notes keep the historical
                // byte shape; other DAWs ignore the attributes.
                let voice_attr = if note.voice > 0 {
                    format!(" voice=\"{}\"", note.voice)
                } else {
                    String::new()
                };
                let grace_attr = if note.grace { " grace=\"true\"" } else { "" };
                // Batch 506: the remaining authored notation marks
                // ride the same way (only when set).
                let fermata_attr = if note.fermata {
                    " fermata=\"true\""
                } else {
                    ""
                };
                let volta_attr = if note.volta > 0 {
                    format!(" volta=\"{}\"", note.volta)
                } else {
                    String::new()
                };
                let breath_attr = if note.breath {
                    " breath=\"true\""
                } else {
                    ""
                };
                let slur_start_attr = if note.slur_start {
                    " slur-start=\"true\""
                } else {
                    ""
                };
                let slur_end_attr = if note.slur_end {
                    " slur-end=\"true\""
                } else {
                    ""
                };
                let hairpin_attr = if note.hairpin > 0 {
                    format!(" hairpin=\"{}\"", note.hairpin)
                } else {
                    String::new()
                };
                let ottava_attr = if note.ottava > 0 {
                    format!(" ottava=\"{}\"", note.ottava)
                } else {
                    String::new()
                };
                let ornament_attr = if note.ornament > 0 {
                    format!(" ornament=\"{}\"", note.ornament)
                } else {
                    String::new()
                };
                let arpeggio_attr = if note.arpeggio {
                    " arpeggio=\"true\""
                } else {
                    ""
                };
                let tremolo_attr = if note.tremolo > 0 {
                    format!(" tremolo=\"{}\"", note.tremolo)
                } else {
                    String::new()
                };
                let gliss_start_attr = if note.gliss_start {
                    " gliss-start=\"true\""
                } else {
                    ""
                };
                let gliss_end_attr = if note.gliss_end {
                    " gliss-end=\"true\""
                } else {
                    ""
                };
                let cue_attr = if note.cue { " cue=\"true\"" } else { "" };
                let harmonic_attr = if note.harmonic {
                    " harmonic=\"true\""
                } else {
                    ""
                };
                let fingering_attr = if note.fingering > 0 {
                    format!(" fingering=\"{}\"", note.fingering)
                } else {
                    String::new()
                };
                let let_ring_attr = if note.let_ring {
                    " let-ring=\"true\""
                } else {
                    ""
                };
                let slash_head_attr = if note.slash_head {
                    " slash-head=\"true\""
                } else {
                    ""
                };
                let string_number_attr = if note.string_number > 0 {
                    format!(" string-number=\"{}\"", note.string_number)
                } else {
                    String::new()
                };
                let parenthesized_attr = if note.parenthesized {
                    " parenthesized=\"true\""
                } else {
                    ""
                };
                lanes.push_str(&format!(
                    "<Note time=\"{:.9}\" duration=\"{:.9}\" channel=\"{}\" key=\"{}\" vel=\"{:.6}\" rel=\"0.5\"{voice_attr}{grace_attr}{fermata_attr}{volta_attr}{breath_attr}{slur_start_attr}{slur_end_attr}{hairpin_attr}{ottava_attr}{ornament_attr}{arpeggio_attr}{tremolo_attr}{gliss_start_attr}{gliss_end_attr}{cue_attr}{harmonic_attr}{fingering_attr}{let_ring_attr}{slash_head_attr}{string_number_attr}{parenthesized_attr}/>",
                    start - clip_start,
                    (end - start).max(0.000_001),
                    note.midi_channel,
                    note.pitch,
                    f64::from(note.velocity) / 127.0
                ));
            }
            lanes.push_str("</Notes></Clip></Clips>");
        }
        if !track.volume_automation.is_empty() {
            lanes.push_str(&format!(
                "<Points id=\"volume-automation-{}\" track=\"{track_id}\" timeUnit=\"beats\"><Target parameter=\"volume-{}\"/>{}</Points>",
                track.id,
                track.id,
                automation_points_xml(
                    &track.volume_automation,
                    document.sample_rate,
                    &document.tempo_events,
                    f64::from(document.metadata.bpm),
                    |value| f64::from(value),
                )?
            ));
        }
        if !track.pan_automation.is_empty() {
            lanes.push_str(&format!(
                "<Points id=\"pan-automation-{}\" track=\"{track_id}\" timeUnit=\"beats\"><Target parameter=\"pan-{}\"/>{}</Points>",
                track.id,
                track.id,
                automation_points_xml(
                    &track.pan_automation,
                    document.sample_rate,
                    &document.tempo_events,
                    f64::from(document.metadata.bpm),
                    |value| f64::from(normalized_pan(value)),
                )?
            ));
        }
        for lane in &track.plugin_automation {
            let Some(parameter_ref) =
                plugin_parameter_refs.get(&(lane.plugin_index, lane.parameter_id))
            else {
                continue;
            };
            let points = plugin_automation_points_xml(
                &lane.points,
                document.sample_rate,
                &document.tempo_events,
                f64::from(document.metadata.bpm),
            )?;
            lanes.push_str(&format!(
                "<Points id=\"plugin-automation-{}-{}-{}\" track=\"{track_id}\" timeUnit=\"beats\" unit=\"normalized\"><Target parameter=\"{parameter_ref}\"/>{points}</Points>",
                track.id, lane.plugin_index, lane.parameter_id
            ));
        }
        lanes.push_str("</Lanes>");
    }

    let tempo_events = ordered_tempo_events(document);
    let base_tempo = tempo_events
        .iter()
        .find(|event| event.beat == 0.0)
        .map_or(f64::from(document.metadata.bpm), |event| event.bpm);
    let signatures = ordered_time_signatures(document);
    let base_signature = signatures.iter().find(|event| event.beat == 0.0);
    let (numerator, denominator) = base_signature
        .map(|event| (event.numerator, event.denominator))
        .unwrap_or((4, 4));
    let mut tempo_points = String::new();
    if tempo_events.is_empty() {
        tempo_points.push_str(&format!(
            "<RealPoint time=\"0\" value=\"{:.9}\" interpolation=\"hold\"/>",
            f64::from(document.metadata.bpm)
        ));
    } else {
        for (index, event) in tempo_events.iter().enumerate() {
            if index == 0 && event.beat > 0.0 {
                tempo_points.push_str(&format!(
                    "<RealPoint time=\"0\" value=\"{:.9}\" interpolation=\"hold\"/>",
                    f64::from(document.metadata.bpm)
                ));
            }
            tempo_points.push_str(&format!(
                "<RealPoint time=\"{:.9}\" value=\"{:.9}\" interpolation=\"{}\"/>",
                event.beat,
                event.bpm,
                if event.ramp { "linear" } else { "hold" }
            ));
        }
    }
    let mut signature_points = String::new();
    if signatures.is_empty() {
        signature_points
            .push_str("<TimeSignaturePoint time=\"0\" numerator=\"4\" denominator=\"4\"/>");
    } else {
        for event in signatures {
            signature_points.push_str(&format!(
                "<TimeSignaturePoint time=\"{:.9}\" numerator=\"{}\" denominator=\"{}\"/>",
                event.beat, event.numerator, event.denominator
            ));
        }
    }
    let markers = document
        .markers
        .iter()
        .map(|marker| {
            // Standard marker attributes carry only id/time/name: a
            // non-empty color and a range end ride as custom
            // color/endBeat attributes (only when set, so plain
            // markers keep the historical byte shape; re-import
            // defaults to no color and a point marker when absent).
            let color_attr = if marker.color.is_empty() {
                String::new()
            } else {
                format!(" color=\"{}\"", escape_xml(&marker.color))
            };
            let end_beat_attr = match marker.end_beat {
                Some(end_beat) => format!(" endBeat=\"{end_beat:.9}\""),
                None => String::new(),
            };
            format!(
                "<Marker id=\"marker-{}\" time=\"{:.9}\" name=\"{}\"{color_attr}{end_beat_attr}/>",
                marker.id,
                marker.beat,
                escape_xml(&marker.label)
            )
        })
        .collect::<String>();
    let markers_xml = if markers.is_empty() {
        String::new()
    } else {
        format!("<Markers id=\"markers\" timeUnit=\"beats\">{markers}</Markers>")
    };
    // Batch 580: authored repeat sections ride as a custom
    // element (only when set, so plain exports stay unchanged).
    let repeats = document
        .repeat_sections
        .iter()
        .map(|section| {
            format!(
                "<RepeatSection id=\"repeat-{}\" start=\"{:.9}\" end=\"{:.9}\"/>",
                section.id, section.start_beat, section.end_beat
            )
        })
        .collect::<String>();
    let repeats_xml = if repeats.is_empty() {
        String::new()
    } else {
        format!("<RepeatSections id=\"repeat-sections\" timeUnit=\"beats\">{repeats}</RepeatSections>")
    };
    // Batch 584: the enabled transport cycle rides along as a
    // custom <Cycle> in the Transport section (only when set,
    // so plain exports stay byte-identical).
    let cycle_xml = if document.cycle_enabled
        && document.cycle_end_sample > document.cycle_start_sample
    {
        match (
            samples_to_beats(
                document.cycle_start_sample,
                document.sample_rate,
                &tempo_events,
                base_tempo,
            ),
            samples_to_beats(
                document.cycle_end_sample,
                document.sample_rate,
                &tempo_events,
                base_tempo,
            ),
        ) {
            (Ok(start), Ok(end)) if end > start => {
                format!("<Cycle timeUnit=\"beats\" start=\"{start:.9}\" end=\"{end:.9}\"/>")
            }
            _ => String::new(),
        }
    } else {
        String::new()
    };
    let project_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Project version=\"1.0\"><Application name=\"Hirari\" version=\"{}\"/><Transport><Tempo id=\"tempo-base\" name=\"Tempo\" unit=\"bpm\" min=\"20\" max=\"666\" value=\"{base_tempo:.9}\"/><TimeSignature id=\"time-signature-base\" name=\"Time Signature\" numerator=\"{numerator}\" denominator=\"{denominator}\"/>{cycle_xml}</Transport><Structure>{structure}</Structure><Arrangement id=\"arrangement\"><Lanes id=\"arrangement-lanes\" timeUnit=\"beats\">{lanes}</Lanes>{markers_xml}{repeats_xml}<TempoAutomation id=\"tempo-automation\" timeUnit=\"beats\"><Target parameter=\"tempo-base\"/>{tempo_points}</TempoAutomation><TimeSignatureAutomation id=\"time-signature-automation\" timeUnit=\"beats\"><Target parameter=\"time-signature-base\"/>{signature_points}</TimeSignatureAutomation></Arrangement></Project>",
        env!("CARGO_PKG_VERSION")
    );
    Ok((project_xml, media))
}

pub(in crate::dawproject) fn ordered_tempo_events(
    document: &ProjectDocument,
) -> Vec<crate::project_contracts::TempoEventContract> {
    let mut events = document.tempo_events.clone();
    events.sort_by(|left, right| left.beat.total_cmp(&right.beat));
    events
}

pub(in crate::dawproject) fn ordered_time_signatures(
    document: &ProjectDocument,
) -> Vec<crate::project_contracts::TimeSignatureEventContract> {
    let mut events = document.time_signature_events.clone();
    events.sort_by(|left, right| left.beat.total_cmp(&right.beat));
    events
}

pub(in crate::dawproject) fn write_archive<W: Write + Seek>(
    output: W,
    project_xml: &str,
    metadata_xml: &str,
    media: &HashMap<String, EmbeddedMedia>,
) -> Result<W> {
    let mut archive = ZipWriter::new(output);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(crate::project_archive::fixed_zip_time());
    archive.start_file("project.xml", options)?;
    archive.write_all(project_xml.as_bytes())?;
    archive.start_file("metadata.xml", options)?;
    archive.write_all(metadata_xml.as_bytes())?;
    let mut paths = media.keys().collect::<Vec<_>>();
    paths.sort();
    let mut buffer = vec![0u8; 1024 * 1024];
    for archive_path in paths {
        let entry = media.get(archive_path).context("media map changed")?;
        if archive_path != &entry.archive_path {
            bail!("DAWproject media path mismatch");
        }
        archive.start_file(archive_path, options)?;
        let mut input = File::open(&entry.source)
            .with_context(|| format!("could not read media {}", entry.source.display()))?;
        loop {
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            archive.write_all(&buffer[..count])?;
        }
    }
    archive.finish().context("could not finish DAWproject ZIP")
}

pub(in crate::dawproject) fn plugin_devices_xml(
    track: &ProjectTrack,
    document: &ProjectDocument,
) -> (String, HashMap<(u32, u32), String>) {
    let mut instances = document
        .plugin_instances
        .iter()
        .filter(|instance| instance.track_id == track.id)
        .collect::<Vec<_>>();
    instances.sort_by_key(|instance| instance.slot_index);
    let mut devices = String::new();
    let mut parameter_refs = HashMap::new();
    for instance in instances {
        let (tag, format_name) = match &instance.format {
            crate::project_contracts::PluginFormat::Clap => ("ClapPlugin", "CLAP"),
            crate::project_contracts::PluginFormat::Vst3 => ("Vst3Plugin", "VST3"),
            crate::project_contracts::PluginFormat::AudioUnit => ("AuPlugin", "AU"),
            crate::project_contracts::PluginFormat::BuiltIn => ("Device", "Built-in"),
        };
        let device_id = format!("plugin-device-{}-{}", track.id, instance.slot_index);
        let device_role = if instance.slot_index == 0
            && matches!(track.track_type.as_str(), "Instrument" | "Midi" | "MIDI")
        {
            "instrument"
        } else {
            "audioFX"
        };
        let display_name = if instance.plugin_id.trim().is_empty() {
            format!("{format_name} Plugin")
        } else {
            instance.plugin_id.clone()
        };
        devices.push_str(&format!(
            "<{tag} id=\"{device_id}\" deviceID=\"{}\" deviceName=\"{}\" deviceRole=\"{device_role}\" loaded=\"{}\" name=\"{}\">",
            escape_xml(&instance.plugin_id),
            escape_xml(&display_name),
            !instance.offline && !instance.quarantined,
            escape_xml(&display_name)
        ));
        let slot_values = track
            .plugin_parameter_values
            .get(instance.slot_index as usize)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut parameter_values = std::collections::BTreeMap::<u32, f32>::new();
        if instance.parameter_ids.is_empty() {
            for (parameter_id, value) in slot_values.iter().copied().enumerate() {
                if let Ok(parameter_id) = u32::try_from(parameter_id) {
                    parameter_values.insert(parameter_id, value);
                }
            }
        } else {
            for (index, id) in instance.parameter_ids.iter().enumerate() {
                let Some(parameter_id) = id.parse::<u32>().ok() else {
                    continue;
                };
                if let Some(value) = instance
                    .parameter_values
                    .get(index)
                    .copied()
                    .or_else(|| slot_values.get(index).copied())
                {
                    parameter_values.insert(parameter_id, value);
                }
            }
        }
        for lane in track
            .plugin_automation
            .iter()
            .filter(|lane| lane.plugin_index == instance.slot_index)
        {
            parameter_values
                .entry(lane.parameter_id)
                .or_insert_with(|| {
                    lane.points
                        .first()
                        .map(|point| point.normalized as f32)
                        .unwrap_or(0.0)
                });
        }
        devices.push_str("<Parameters>");
        for (parameter_id, value) in parameter_values {
            if i32::try_from(parameter_id).is_err() {
                continue;
            }
            let reference = format!(
                "plugin-parameter-{}-{}-{}",
                track.id, instance.slot_index, parameter_id
            );
            devices.push_str(&format!(
                "<RealParameter id=\"{reference}\" name=\"Parameter {parameter_id}\" parameterID=\"{parameter_id}\" unit=\"normalized\" min=\"0\" max=\"1\" value=\"{:.9}\"/>",
                value.clamp(0.0, 1.0)
            ));
            parameter_refs.insert((instance.slot_index, parameter_id), reference);
        }
        devices.push_str("</Parameters>");
        devices.push_str(&format!(
            "<Enabled id=\"plugin-enabled-{}-{}\" name=\"Enabled\" value=\"{}\"/></{tag}>",
            track.id, instance.slot_index, !instance.bypassed
        ));
    }
    (devices, parameter_refs)
}

pub(in crate::dawproject) fn plugin_automation_points_xml(
    points: &[crate::plugin_parameters::PluginAutomationPoint],
    sample_rate: f64,
    tempo_events: &[TempoEventContract],
    base_bpm: f64,
) -> Result<String> {
    let mut xml = String::with_capacity(points.len().saturating_mul(96));
    let mut flattened = Vec::with_capacity(points.len());
    for (index, point) in points.iter().enumerate() {
        if flattened.last().is_none() {
            flattened.push((point.sample, point.normalized));
        }
        let Some(next) = points.get(index + 1) else {
            continue;
        };
        if point.curve != 0.0 && next.sample.saturating_sub(point.sample) > 1 {
            const CURVE_SUBDIVISIONS: u64 = 8;
            for subdivision in 1..CURVE_SUBDIVISIONS {
                let sample = point.sample.saturating_add(
                    ((next.sample - point.sample) as f64 * subdivision as f64
                        / CURVE_SUBDIVISIONS as f64)
                        .round() as u64,
                );
                if sample <= point.sample || sample >= next.sample {
                    continue;
                }
                let amount = (sample - point.sample) as f64 / (next.sample - point.sample) as f64;
                let shaped = f64::from(crate::automation::curve_eval::shaped_amount(
                    amount as f32,
                    point.curve as f32,
                ));
                flattened.push((
                    sample,
                    point.normalized + (next.normalized - point.normalized) * shaped,
                ));
            }
        }
        flattened.push((next.sample, next.normalized));
        if flattened.len() > crate::project::MAX_PROJECT_REGIONS {
            bail!("flattened plug-in automation exceeds the DAWproject point limit");
        }
    }
    for (sample, value) in flattened {
        let beat = samples_to_beats(sample, sample_rate, tempo_events, base_bpm)?;
        xml.push_str(&format!(
            "<RealPoint time=\"{beat:.9}\" value=\"{:.9}\" interpolation=\"linear\"/>",
            value
        ));
    }
    Ok(xml)
}

pub(in crate::dawproject) fn automation_points_xml(
    points: &[AutomationPointContract],
    sample_rate: f64,
    tempo_events: &[crate::project_contracts::TempoEventContract],
    base_bpm: f64,
    normalize: impl Fn(f32) -> f64,
) -> Result<String> {
    let mut xml = String::with_capacity(points.len().saturating_mul(96));
    for point in points {
        if point.time > u64::MAX as f64 {
            bail!("automation point time exceeds the project timeline range");
        }
        let beat = samples_to_beats(point.time as u64, sample_rate, tempo_events, base_bpm)?;
        xml.push_str(&format!(
            "<RealPoint time=\"{beat:.9}\" value=\"{:.9}\" interpolation=\"linear\"/>",
            normalize(point.value)
        ));
    }
    Ok(xml)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(
        track_id: u32,
        pitch: u8,
        start_sample: u64,
    ) -> crate::project_contracts::MidiNoteContract {
        crate::project_contracts::MidiNoteContract {
            track_id,
            region_id: 0,
            pitch,
            midi_channel: 0,
            articulation: 0,
            velocity: 100,
            start_sample,
            length_samples: 4_800,
            lyric: String::new(),
            phoneme: String::new(),
            pitch_curve_cents: Vec::new(),
            vibrato_depth_cents: 0,
            vibrato_rate_millihz: 5_000,
            portamento_samples: 0,
            probability: 100,
            repeat_count: 1,
            take_id: 0,
            voice: 0,
            grace: false,
            stem_up: None,
            fermata: false,
            volta: 0,
            slur_start: false,
            slur_end: false,
            hairpin: 0,
            breath: false,
            ottava: 0,
            ornament: 0,
            arpeggio: false,
            tremolo: 0,
            gliss_start: false,
            gliss_end: false,
            cue: false,
            harmonic: false,
            fingering: 0,
            let_ring: false,
            slash_head: false,
            string_number: 0,
            parenthesized: false,
            note_expression: Vec::new(),
        }
    }

    #[test]
    fn exports_are_byte_reproducible_and_notes_read_chronologically() {
        let root = std::env::temp_dir().join(format!(
            "hirari-dawproject-deterministic-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let layout = r#"[{"id":7,"name":"Vocal","type":"Midi","regions":[]}]"#;
        let mut document =
            ProjectDocument::from_layout_json("Det", 120.0, 48_000.0, layout).unwrap();
        // Deliberately out of chronological order in the document.
        document.midi_notes = vec![note(7, 60, 9_600), note(7, 64, 0)];
        let source = root.join("song.hirari");
        let first = root.join("one.dawproject");
        let second = root.join("two.dawproject");
        export_dawproject_file(&document, &source, &first).unwrap();
        export_dawproject_file(&document, &source, &second).unwrap();
        assert_eq!(
            fs::read(&first).unwrap(),
            fs::read(&second).unwrap(),
            "identical content must export byte-identically"
        );

        let mut archive = ZipArchive::new(File::open(&first).unwrap()).unwrap();
        for index in 0..archive.len() {
            let entry = archive.by_index(index).unwrap();
            let stamp = entry.last_modified().expect("entries carry a timestamp");
            assert_eq!(
                (stamp.year(), stamp.month(), stamp.day()),
                (1980, 1, 1),
                "entry {} must not embed wall-clock time",
                entry.name().unwrap_or_default()
            );
        }
        let mut project_xml = String::new();
        archive
            .by_name("project.xml")
            .unwrap()
            .read_to_string(&mut project_xml)
            .unwrap();
        let early = project_xml.find("key=\"64\"").expect("early note present");
        let late = project_xml.find("key=\"60\"").expect("late note present");
        assert!(
            early < late,
            "notes must be written chronologically: {project_xml}"
        );
        // Batches 462/506: plain notes carry no notation-authorship
        // attributes (historical byte shape preserved).
        assert!(
            !project_xml.contains("voice=")
                && !project_xml.contains("grace=")
                && !project_xml.contains("fermata=")
                && !project_xml.contains("breath=")
                && !project_xml.contains("slur-")
                && !project_xml.contains("hairpin=")
                && !project_xml.contains("ottava=")
                && !project_xml.contains("ornament=")
                && !project_xml.contains("arpeggio=")
                && !project_xml.contains("tremolo=")
                && !project_xml.contains("gliss-")
                && !project_xml.contains("cue=")
                && !project_xml.contains("harmonic=")
                && !project_xml.contains("fingering=")
                && !project_xml.contains("let-ring=")
                && !project_xml.contains("slash-head=")
                && !project_xml.contains("string-number=")
                && !project_xml.contains("parenthesized="),
            "plain notes must not serialize notation attributes: {project_xml}"
        );
        let _ = fs::remove_dir_all(root);
    }
}
