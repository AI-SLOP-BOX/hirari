//! Lane imports for the DAWproject import: automation passes and media/clip decode,
//! split out of dawproject_import.rs.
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
    for (external_id, _) in track_content.iter() {
        let track_id = track_ids[external_id];
        let track_index = usize::try_from(track_id - 1).context("imported track index overflow")?;
        let external_track = external_tracks
            .iter()
            .find(|track| track.attribute("id") == Some(external_id.as_str()))
            .context("DAWproject track lookup failed")?;
        let Some(lane) = arrangement.descendants().find(|node| {
            node.has_tag_name("Lanes") && node.attribute("track") == Some(external_id.as_str())
        }) else {
            continue;
        };
        if let Some(channel) = external_track
            .children()
            .find(|node| node.has_tag_name("Channel"))
        {
            let parameter_id = |name: &str| {
                channel
                    .children()
                    .find(|node| node.has_tag_name(name))
                    .and_then(|node| node.attribute("id"))
                    .map(str::to_owned)
            };
            let volume_id = parameter_id("Volume");
            let pan_id = parameter_id("Pan");
            for points in lane
                .descendants()
                .filter(|node| node.has_tag_name("Points"))
            {
                let target_id = points
                    .children()
                    .find(|node| node.has_tag_name("Target"))
                    .and_then(|node| node.attribute("parameter"));
                let is_volume = target_id.is_some() && target_id == volume_id.as_deref();
                let is_pan = target_id.is_some() && target_id == pan_id.as_deref();
                let plugin_parameter = target_id.and_then(|target_id| {
                    plugin_parameter_refs_by_track
                        .get(external_id)
                        .and_then(|references| references.get(target_id))
                        .copied()
                });
                if !is_volume && !is_pan && plugin_parameter.is_none() {
                    continue;
                }
                let unit = points.attribute("timeUnit").unwrap_or("beats");
                let parameter_unit = if is_pan {
                    channel
                        .children()
                        .find(|node| node.has_tag_name("Pan"))
                        .and_then(|node| node.attribute("unit"))
                        .unwrap_or("normalized")
                } else {
                    channel
                        .children()
                        .find(|node| node.has_tag_name("Volume"))
                        .and_then(|node| node.attribute("unit"))
                        .unwrap_or("linear")
                };
                let mut imported_plugin_points = Vec::new();
                for point in points
                    .children()
                    .filter(|node| node.has_tag_name("RealPoint"))
                {
                    let point_time = required_number(&point, "time")?;
                    let time = timeline_position_to_samples(
                        point_time,
                        unit,
                        sample_rate,
                        &tempo_events,
                        base_bpm,
                    )?;
                    let mut value = required_number(&point, "value")? as f32;
                    if plugin_parameter.is_some() {
                        if points.attribute("unit").unwrap_or("normalized") != "normalized" {
                            let min = points
                                .attribute("min")
                                .and_then(|value| value.parse::<f32>().ok())
                                .unwrap_or(0.0);
                            let max = points
                                .attribute("max")
                                .and_then(|value| value.parse::<f32>().ok())
                                .unwrap_or(1.0);
                            if !min.is_finite() || !max.is_finite() || max <= min {
                                continue;
                            }
                            value = (value - min) / (max - min);
                        }
                        let automation = crate::plugin_parameters::PluginAutomationPoint {
                            sample: time,
                            normalized: f64::from(value.clamp(0.0, 1.0)),
                            curve: 0.0,
                        };
                        automation_point_count = automation_point_count.saturating_add(1);
                        if automation_point_count > crate::project::MAX_PROJECT_REGIONS {
                            bail!("DAWproject contains too many automation points");
                        }
                        imported_plugin_points.push(automation);
                        continue;
                    }
                    if is_pan {
                        if parameter_unit == "normalized" {
                            value = value * 2.0 - 1.0;
                        }
                        value = value.clamp(-1.0, 1.0);
                    } else {
                        if parameter_unit == "decibel" {
                            value = 10.0f32.powf(value / 20.0);
                        }
                        value = value.clamp(0.0, 2.0);
                    }
                    let automation = AutomationPointContract {
                        time: time as f64,
                        value,
                        curve: crate::project_contracts::Curve::Shortcut(0.0),
                    };
                    automation_point_count = automation_point_count.saturating_add(1);
                    if automation_point_count > crate::project::MAX_PROJECT_REGIONS {
                        bail!("DAWproject contains too many track automation points");
                    }
                    if is_volume {
                        tracks[track_index].volume_automation.push(automation);
                    } else {
                        tracks[track_index].pan_automation.push(automation);
                    }
                }
                if let Some((plugin_index, parameter_id)) = plugin_parameter {
                    if !imported_plugin_points.is_empty() {
                        let lane = tracks[track_index]
                            .plugin_automation
                            .iter_mut()
                            .find(|lane| {
                                lane.plugin_index == plugin_index
                                    && lane.parameter_id == parameter_id
                            });
                        if let Some(lane) = lane {
                            lane.points.extend(imported_plugin_points);
                        } else {
                            tracks[track_index].plugin_automation.push(
                                crate::plugin_parameters::PluginAutomationLane {
                                    plugin_index,
                                    parameter_id,
                                    points: imported_plugin_points,
                                },
                            );
                        }
                    }
                }
            }
            tracks[track_index]
                .volume_automation
                .sort_by(|left, right| left.time.total_cmp(&right.time));
            tracks[track_index]
                .volume_automation
                .dedup_by(|left, right| {
                    if (left.time - right.time).abs() <= f64::EPSILON {
                        left.value = right.value;
                        true
                    } else {
                        false
                    }
                });
            tracks[track_index]
                .pan_automation
                .sort_by(|left, right| left.time.total_cmp(&right.time));
            tracks[track_index].pan_automation.dedup_by(|left, right| {
                if (left.time - right.time).abs() <= f64::EPSILON {
                    left.value = right.value;
                    true
                } else {
                    false
                }
            });
            for lane in &mut tracks[track_index].plugin_automation {
                lane.points.sort_by_key(|point| point.sample);
                lane.points.dedup_by(|left, right| {
                    if left.sample == right.sample {
                        left.normalized = right.normalized;
                        true
                    } else {
                        false
                    }
                });
            }
        }
        for clips in lane.descendants().filter(|node| node.has_tag_name("Clips")) {
            let clips_unit = clips.attribute("timeUnit").unwrap_or("beats");
            for clip in clips.children().filter(|node| node.has_tag_name("Clip")) {
                // Read media owned by this clip only. DAWproject may nest a
                // content clip inside an arrangement clip; searching all
                // descendants here imports the same nested audio twice.
                let clip_lanes = clip.children().find(|node| node.has_tag_name("Lanes"));
                let warp_container = clip
                    .children()
                    .find(|node| node.has_tag_name("Warps"))
                    .or_else(|| {
                        clip_lanes.and_then(|lanes| {
                            lanes.children().find(|node| node.has_tag_name("Warps"))
                        })
                    });
                let audio = clip
                    .children()
                    .find(|node| node.has_tag_name("Audio"))
                    .or_else(|| {
                        clip_lanes.and_then(|lanes| {
                            lanes.children().find(|node| node.has_tag_name("Audio"))
                        })
                    })
                    .or_else(|| {
                        warp_container.and_then(|warps| {
                            warps.children().find(|node| node.has_tag_name("Audio"))
                        })
                    });
                if let Some(audio) = audio {
                    let file_node = audio.children().find(|node| node.has_tag_name("File"));
                    if let Some(file_node) = file_node {
                        if regions.len() >= crate::project::MAX_PROJECT_REGIONS {
                            bail!("DAWproject contains too many audio clips");
                        }
                        let archive_path = file_node
                            .attribute("path")
                            .context("audio file path is missing")?;
                        validate_archive_media_path(archive_path)?;
                        let relative_media_path = if let Some(path) =
                            media_path_by_source.get(archive_path)
                        {
                            path.clone()
                        } else {
                            let entry = archive.by_name(archive_path).with_context(|| {
                                format!("embedded audio is missing: {archive_path}")
                            })?;
                            let size = entry.size();
                            if size == 0 || size > MAX_MEDIA_FILE_BYTES {
                                bail!("embedded audio size is outside supported limits: {archive_path}");
                            }
                            total_media_bytes = total_media_bytes
                                .checked_add(size)
                                .context("embedded audio size overflow")?;
                            if total_media_bytes > MAX_TOTAL_MEDIA_BYTES {
                                bail!("embedded media exceeds Hirari's 8 GiB import limit");
                            }
                            if !asset_dir.exists() {
                                fs::create_dir(&asset_dir).with_context(|| {
                                    format!(
                                        "could not create media directory {}",
                                        asset_dir.display()
                                    )
                                })?;
                            }
                            let extension = supported_audio_extension(archive_path)
                                .context("DAWproject media uses an unsupported audio extension")?;
                            let file_name =
                                format!("media-{:05}.{extension}", embedded_media_count + 1);
                            let destination_media = asset_dir.join(&file_name);
                            let mut output = OpenOptions::new()
                                .write(true)
                                .create_new(true)
                                .open(&destination_media)?;
                            let copied = std::io::copy(&mut entry.take(size + 1), &mut output)?;
                            output.sync_all()?;
                            if copied != size {
                                bail!("embedded audio size did not match its archive entry");
                            }
                            let (_, _, frames) = read_audio_info(&destination_media)?;
                            if frames == 0 {
                                bail!("embedded audio contains no frames");
                            }
                            embedded_media_count += 1;
                            let relative_path = format!("{asset_dir_name}/{file_name}");
                            media_path_by_source
                                .insert(archive_path.to_owned(), relative_path.clone());
                            relative_path
                        };
                        let media_file = destination_parent.join(&relative_media_path);
                        let (channels, source_rate, source_frames) = read_audio_info(&media_file)?;
                        if channels == 0 || source_rate == 0 || source_frames == 0 {
                            bail!("embedded audio metadata is invalid: {archive_path}");
                        }
                        let start_value = required_number(&clip, "time")?;
                        let duration = required_number(&clip, "duration")?;
                        if duration <= 0.0 {
                            bail!("DAWproject audio clip duration must be positive");
                        }
                        let start_sample = timeline_position_to_samples(
                            start_value,
                            clips_unit,
                            sample_rate,
                            &tempo_events,
                            base_bpm,
                        )?;
                        let end_sample = timeline_position_to_samples(
                            start_value + duration,
                            clips_unit,
                            sample_rate,
                            &tempo_events,
                            base_bpm,
                        )?;
                        let fade_unit = clip.attribute("fadeTimeUnit").unwrap_or("seconds");
                        let fade_in = optional_number(&clip, "fadeInTime")
                            .unwrap_or(0.0)
                            .clamp(0.0, duration);
                        let fade_out = optional_number(&clip, "fadeOutTime")
                            .unwrap_or(0.0)
                            .clamp(0.0, duration);
                        let fade_in_samples = duration_to_samples(
                            start_value,
                            fade_in,
                            fade_unit,
                            sample_rate,
                            &tempo_events,
                            base_bpm,
                        )?;
                        let fade_out_samples = duration_to_samples(
                            start_value + duration - fade_out,
                            fade_out,
                            fade_unit,
                            sample_rate,
                            &tempo_events,
                            base_bpm,
                        )?;
                        // Batch 610: fade-curve shapes ride as
                        // custom clip attributes (only when
                        // non-default on export); absent or
                        // unparseable reads as the default Linear
                        // shape, out-of-range clamps to 0..=3 like
                        // the note roles.
                        let fade_in_shape = clip
                            .attribute("fadeInShape")
                            .and_then(|value| value.parse::<u8>().ok())
                            .map(|value| value.min(3))
                            .unwrap_or(0);
                        let fade_out_shape = clip
                            .attribute("fadeOutShape")
                            .and_then(|value| value.parse::<u8>().ok())
                            .map(|value| value.min(3))
                            .unwrap_or(0);
                        // Custom locked attribute (see export):
                        // absent or unparseable reads as editable,
                        // matching clips written by other DAWs.
                        let locked = clip
                            .attribute("locked")
                            .and_then(parse_bool)
                            .unwrap_or(false);
                        // Custom reverse/loopCount attributes (see
                        // export): absent or unparseable reads as
                        // forward / a single pass, and a loop count
                        // outside the contract range 1..=1024 also
                        // reads as a single pass, matching clips
                        // written by other DAWs.
                        let reverse = clip
                            .attribute("reverse")
                            .and_then(parse_bool)
                            .unwrap_or(false);
                        let loop_count = clip
                            .attribute("loopCount")
                            .and_then(|value| value.parse::<u32>().ok())
                            .filter(|value| (1..=1024).contains(value))
                            .unwrap_or(1);
                        // Custom warpRatio attribute (see
                        // export): absent or unparseable reads
                        // as the 1.0 default, and a finite value
                        // outside the contract range 0.5..=2.0
                        // (the document validator's bounds) also
                        // reads as 1.0 instead of rejecting the
                        // clip, matching clips written by other
                        // DAWs. No further geometry check is
                        // applied: the region built below has
                        // base_source_offset == source_offset, so
                        // the validator's trim implication of the
                        // ratio is trivially satisfied, and the
                        // clip length/source span are carried
                        // verbatim rather than re-derived from
                        // the ratio.
                        let warp_ratio = clip
                            .attribute("warpRatio")
                            .and_then(|value| value.parse::<f64>().ok())
                            .filter(|value| value.is_finite() && (0.5..=2.0).contains(value))
                            .unwrap_or(1.0);
                        let source_offset_seconds =
                            optional_number(&clip, "playStart").unwrap_or(0.0).max(0.0);
                        let source_offset =
                            (source_offset_seconds * f64::from(source_rate)).round() as u64;
                        let timeline_length = end_sample.saturating_sub(start_sample).max(1);
                        // A repeat count whose total timeline span
                        // would overflow is unrepresentable (the
                        // document validator refuses it), so it
                        // reads as a single pass like any other
                        // invalid count above.
                        let loop_count = if timeline_length
                            .checked_mul(u64::from(loop_count))
                            .and_then(|total| start_sample.checked_add(total))
                            .is_some()
                        {
                            loop_count
                        } else {
                            1
                        };
                        let timeline_source_length = (timeline_length as f64
                            * f64::from(source_rate)
                            / f64::from(sample_rate))
                        .round();
                        // The timeline span's validity is checked
                        // in the derived fallback below, not here:
                        // an explicit custom sourceLength (see
                        // below) outranks the derivation and does
                        // not need a representable timeline span.
                        // The exported clip id is `clip-<n>` (see
                        // export): keep it when present and unused,
                        // otherwise fall back to one above the
                        // largest id seen so far, mirroring the
                        // marker import. Files from other DAWs (no
                        // id, a foreign id, or a duplicate) read
                        // forgivingly through the same fallback.
                        let parsed_id = clip
                            .attribute("id")
                            .and_then(|id| id.strip_prefix("clip-"))
                            .and_then(|id| id.parse::<u32>().ok())
                            .filter(|id| *id > 0);
                        let id = match parsed_id {
                            Some(id)
                                if !regions
                                    .iter()
                                    .any(|existing: &ProjectRegion| existing.id == id) =>
                            {
                                id
                            }
                            _ => regions
                                .iter()
                                .map(|existing: &ProjectRegion| existing.id)
                                .max()
                                .unwrap_or(0)
                                .checked_add(1)
                                .context("region id range exceeded")?,
                        };
                        let warp_time_unit = warp_container
                            .and_then(|node| node.attribute("timeUnit"))
                            .unwrap_or(clips_unit);
                        let warp_content_time_unit = warp_container
                            .and_then(|node| node.attribute("contentTimeUnit"))
                            .or_else(|| clip.attribute("contentTimeUnit"))
                            .unwrap_or("seconds");
                        let warp_nodes = if let Some(container) = warp_container {
                            container
                                .children()
                                .filter(|node| node.has_tag_name("Warp"))
                                .collect::<Vec<_>>()
                        } else {
                            clip.children()
                                .filter(|node| node.has_tag_name("Warp"))
                                .collect::<Vec<_>>()
                        };
                        // A DAWproject warp map is a non-linear time mapping.
                        // Keep the source pitch stable when the Hirari renderer
                        // applies those anchors; varispeed would change pitch
                        // whenever the source/timeline slope differs from 1.
                        let pitch_preserve_warp = warp_nodes.len() >= 2;
                        // Custom Hirari sourceLength (seconds, see
                        // export): the exact source span, written
                        // only when the derivation below cannot
                        // reproduce it. It outranks every derived
                        // rule (playStop, then the last warp
                        // anchor, then the timeline span). Forgiving
                        // parse like the other custom clip
                        // attributes: absent, unparseable,
                        // non-finite, sub-sample, longer than the
                        // embedded media, overflowing the source
                        // range, or too short to cover a warp
                        // anchor reads as absent and the derived
                        // rules apply. Those bounds mirror the
                        // validator for the region built below,
                        // whose base_length is the file frame
                        // count, whose base_source_offset equals
                        // source_offset, and whose warp anchors
                        // must lie inside the source span.
                        let explicit_source_length =
                            optional_number(&clip, "sourceLength").and_then(|seconds| {
                                let samples = (seconds * f64::from(source_rate)).round();
                                if !samples.is_finite()
                                    || samples < 1.0
                                    || samples > u64::MAX as f64
                                {
                                    return None;
                                }
                                let samples = samples as u64;
                                if samples > source_frames {
                                    return None;
                                }
                                let Some(source_end) = source_offset.checked_add(samples)
                                else {
                                    return None;
                                };
                                if warp_content_time_unit == "seconds" {
                                    for warp in &warp_nodes {
                                        let Some(content_time) =
                                            optional_number(warp, "contentTime")
                                        else {
                                            continue;
                                        };
                                        let marker_source =
                                            (content_time * f64::from(source_rate)).round();
                                        if !marker_source.is_finite()
                                            || marker_source < 0.0
                                            || marker_source > u64::MAX as f64
                                        {
                                            continue;
                                        }
                                        if marker_source as u64 > source_end {
                                            return None;
                                        }
                                    }
                                }
                                Some(samples)
                            });
                        let source_length = if let Some(explicit) = explicit_source_length {
                            explicit
                        } else {
                            if !timeline_source_length.is_finite()
                                || timeline_source_length < 1.0
                                || timeline_source_length > u64::MAX as f64
                            {
                                bail!("DAWproject audio clip source duration is out of range");
                            }
                            // The clip duration lives on the arrangement timeline;
                            // it is not a reliable source span after time-warping.
                            // Prefer explicit playStop, then the last warp content
                            // anchor, and use the old rate-derived span only for
                            // clips that carry neither source bound.
                            let source_stop_seconds = if let Some(play_stop) =
                                optional_number(&clip, "playStop")
                            {
                                play_stop
                            } else if !warp_nodes.is_empty() {
                                if warp_content_time_unit != "seconds" {
                                    bail!("unsupported DAWproject warp content unit: {warp_content_time_unit}");
                                }
                                let mut last_content_time = source_offset_seconds;
                                for warp in &warp_nodes {
                                    last_content_time = last_content_time
                                        .max(required_number(warp, "contentTime")?);
                                }
                                if last_content_time > source_offset_seconds {
                                    last_content_time
                                } else {
                                    source_offset_seconds
                                        + timeline_source_length / f64::from(source_rate)
                                }
                            } else {
                                source_offset_seconds
                                    + timeline_source_length / f64::from(source_rate)
                            };
                            if !source_stop_seconds.is_finite()
                                || source_stop_seconds <= source_offset_seconds
                            {
                                bail!("DAWproject audio clip source range is invalid");
                            }
                            let derived_source_length =
                                ((source_stop_seconds - source_offset_seconds)
                                    * f64::from(source_rate))
                                .round();
                            if !derived_source_length.is_finite()
                                || derived_source_length < 1.0
                                || derived_source_length > u64::MAX as f64
                            {
                                bail!("DAWproject audio clip source duration is out of range");
                            }
                            derived_source_length as u64
                        };
                        let warp_base = match warp_time_unit {
                            unit if unit == clips_unit => start_value,
                            "seconds" => start_sample as f64 / sample_rate,
                            "beats" => samples_to_beats(
                                start_sample,
                                sample_rate,
                                &tempo_events,
                                base_bpm,
                            )?,
                            other => bail!("unsupported DAWproject warp timeline unit: {other}"),
                        };
                        for (warp_index, warp) in warp_nodes.into_iter().enumerate() {
                            if warp_markers.len() >= crate::project::MAX_PROJECT_WARP_MARKERS {
                                bail!("DAWproject contains too many audio warp markers");
                            }
                            let warp_time = required_number(&warp, "time")?;
                            let content_time = required_number(&warp, "contentTime")?;
                            if warp_time < 0.0 || content_time < 0.0 {
                                bail!("DAWproject warp marker is outside the audio clip");
                            }
                            let marker_timeline = timeline_position_to_samples(
                                warp_base + warp_time,
                                warp_time_unit,
                                sample_rate,
                                &tempo_events,
                                base_bpm,
                            )?;
                            let marker_source = match warp_content_time_unit {
                                "seconds" => content_time * f64::from(source_rate),
                                other => bail!("unsupported DAWproject warp content unit: {other}"),
                            }
                            .round();
                            if !marker_source.is_finite()
                                || marker_source < 0.0
                                || marker_source > u64::MAX as f64
                            {
                                bail!("DAWproject warp content position is out of range");
                            }
                            warp_markers.push(WarpMarkerContract {
                                marker_id: format!("dawproject:{id}:warp:{warp_index}"),
                                region_id: id,
                                source_sample: marker_source as u64,
                                timeline_sample: marker_timeline,
                                algorithm: "linear-anchor-map".into(),
                                pitch_semitones: 0.0,
                                transient: false,
                                analysis_generation: 0,
                                cache_generation: 0,
                            });
                        }
                        regions.push(ProjectRegion {
                            id,
                            track_id,
                            name: clip.attribute("name").unwrap_or("Audio Clip").to_owned(),
                            path: relative_media_path,
                            start: start_sample,
                            length: timeline_length,
                            source_length,
                            source_sample_rate: source_rate,
                            source_offset,
                            base_source_offset: source_offset,
                            base_length: source_frames,
                            base_start: Some(start_sample),
                            muted: clip
                                .attribute("enable")
                                .and_then(parse_bool)
                                .is_some_and(|enabled| !enabled),
                            // Custom locked="true" attribute above
                            // (editable when the file carries none).
                            locked,
                            clip_gain: parse_clip_expression_value(clip, "gain", "linear")?
                                .map(|value| value.clamp(0.0, 2.0))
                                .unwrap_or(1.0),
                            fade_in_samples,
                            fade_out_samples,
                            // Batch 610: shapes from the custom
                            // clip attributes above (0 = Linear
                            // when the file carries none).
                            fade_in_shape,
                            fade_out_shape,
                            // Custom warpRatio attribute above
                            // (1.0 when the file carries none or
                            // an unusable one).
                            warp_ratio,
                            pitch_preserve_warp,
                            pitch_semitones: parse_clip_expression_value(
                                clip,
                                "transpose",
                                "semitones",
                            )?
                            .map(|value| value.clamp(-24.0, 24.0))
                            .unwrap_or(0.0),
                            reverse,
                            loop_count,
                            sync_group: 0,
                            // DAWproject import has no processing-step concept;
                            // an empty history keeps the field honest.
                            processing_history: Vec::new(),
                            range_edits: Vec::new(),
                            audio_note_segments: Vec::new(),
                        });
                    }
                }
                if let Some(notes) = clip.descendants().find(|node| node.has_tag_name("Notes")) {
                    let note_unit = notes.attribute("timeUnit").unwrap_or(clips_unit);
                    let clip_start = required_number(&clip, "time")?;
                    for note in notes.children().filter(|node| node.has_tag_name("Note")) {
                        if midi_notes.len() >= crate::project::MAX_PROJECT_REGIONS {
                            bail!("DAWproject contains too many MIDI notes");
                        }
                        let note_start = required_number(&note, "time")?;
                        let note_duration = required_number(&note, "duration")?;
                        if note_duration <= 0.0 {
                            bail!("DAWproject MIDI note duration must be positive");
                        }
                        let clip_start_sample = timeline_position_to_samples(
                            clip_start,
                            clips_unit,
                            sample_rate,
                            &tempo_events,
                            base_bpm,
                        )?;
                        let clip_start_in_note_unit = match note_unit {
                            "beats" => samples_to_beats(
                                clip_start_sample,
                                sample_rate,
                                &tempo_events,
                                base_bpm,
                            )?,
                            "seconds" => clip_start_sample as f64 / sample_rate,
                            other => bail!("unsupported DAWproject MIDI note time unit: {other}"),
                        };
                        let note_start_sample = timeline_position_to_samples(
                            clip_start_in_note_unit + note_start,
                            note_unit,
                            sample_rate,
                            &tempo_events,
                            base_bpm,
                        )?;
                        let note_end_sample = timeline_position_to_samples(
                            clip_start_in_note_unit + note_start + note_duration,
                            note_unit,
                            sample_rate,
                            &tempo_events,
                            base_bpm,
                        )?;
                        let start_sample = note_start_sample;
                        let end_sample = note_end_sample;
                        let velocity = optional_number(&note, "vel").unwrap_or(1.0).clamp(0.0, 1.0);
                        let channel = note
                            .attribute("channel")
                            .and_then(|value| value.parse::<u8>().ok())
                            .unwrap_or(0)
                            .min(15);
                        let pitch = note
                            .attribute("key")
                            .and_then(|value| value.parse::<u8>().ok())
                            .context("DAWproject MIDI note key is invalid")?;
                        // Notation authorship (batch 462): forgiving
                        // parse (clamped to the contract range,
                        // garbage reads as the plain default) since
                        // these attributes are Hirari extensions
                        // other DAWs never write.
                        let voice = note
                            .attribute("voice")
                            .and_then(|value| value.parse::<u8>().ok())
                            .map(|value| value.min(3))
                            .unwrap_or(0);
                        let grace = note.attribute("grace").is_some_and(|value| {
                            value == "true" || value == "1"
                        });
                        // Batch 506: fermata/slur/hairpin/ottava/
                        // breath authorship, same forgiving parse.
                        let truthy = |name: &str| {
                            note.attribute(name)
                                .is_some_and(|value| value == "true" || value == "1")
                        };
                        let fermata = truthy("fermata");
                        // Batch 566: volta ending role 0..=2.
                        let volta = note
                            .attribute("volta")
                            .and_then(|value| value.parse::<u8>().ok())
                            .map(|value| value.min(2))
                            .unwrap_or(0);
                        let breath = truthy("breath");
                        let slur_start = truthy("slur-start");
                        let slur_end = truthy("slur-end");
                        let role = |name: &str| {
                            note.attribute(name)
                                .and_then(|value| value.parse::<u8>().ok())
                                .map(|value| value.min(4))
                                .unwrap_or(0)
                        };
                        let hairpin = role("hairpin");
                        // Batch 600: ottava roles reach 8 (15ma/15mb).
                        let ottava = note
                            .attribute("ottava")
                            .and_then(|value| value.parse::<u8>().ok())
                            .map(|value| value.min(8))
                            .unwrap_or(0);
                        // Batch 513: ornament clamps to 0..=7 (the
                        // shared role closure caps at 4).
                        let ornament = note
                            .attribute("ornament")
                            .and_then(|value| value.parse::<u8>().ok())
                            .map(|value| value.min(7))
                            .unwrap_or(0);
                        // Batch 515: arpeggio mark, same truthy parse.
                        let arpeggio = note
                            .attribute("arpeggio")
                            .is_some_and(|value| value == "true" || value == "1");
                        // Batch 516: tremolo slashes 0..=3.
                        let tremolo = role("tremolo").min(3);
                        let gliss_start = truthy("gliss-start");
                        let gliss_end = truthy("gliss-end");
                        let cue = truthy("cue");
                        let harmonic = truthy("harmonic");
                        let fingering = note
                            .attribute("fingering")
                            .and_then(|value| value.parse::<u8>().ok())
                            .map(|value| value.min(5))
                            .unwrap_or(0);
                        let let_ring = truthy("let-ring");
                        let slash_head = truthy("slash-head");
                        let string_number = note
                            .attribute("string-number")
                            .and_then(|value| value.parse::<u8>().ok())
                            .map(|value| value.min(6))
                            .unwrap_or(0);
                        let parenthesized = truthy("parenthesized");
                        let id_velocity = (velocity * 127.0).round().clamp(1.0, 127.0) as u8;
                        midi_notes.push(MidiNoteContract {
                            region_id: 0,
                            track_id,
                            pitch,
                            midi_channel: channel,
                            articulation: 0,
                            velocity: id_velocity,
                            start_sample,
                            length_samples: end_sample.saturating_sub(start_sample).max(1),
                            lyric: String::new(),
                            phoneme: String::new(),
                            pitch_curve_cents: Vec::new(),
                            vibrato_depth_cents: 0,
                            vibrato_rate_millihz: 5_000,
                            portamento_samples: 0,
                            probability: 100,
                            repeat_count: 1,
                            take_id: 0,
                            voice,
                            grace,
                            stem_up: None,
                            fermata,
                            volta,
                            slur_start,
                            slur_end,
                            hairpin,
                            breath,
                            ottava,
                            ornament,
                            arpeggio,
                            tremolo,
                            gliss_start,
                            gliss_end,
                            cue,
                            harmonic,
                            fingering,
                            let_ring,
                            slash_head,
                            string_number,
                            parenthesized,
                            note_expression: Vec::new(),
                        });
                    }
                }
            }
        }
    }

    Ok(MediaImportOutcome { regions, warp_markers, midi_notes, embedded_media_count })
}
