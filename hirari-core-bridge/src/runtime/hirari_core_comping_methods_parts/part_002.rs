

impl HirariCore {


    pub fn set_comp_segments_diagnostic_json(&self, snapshot: &str) -> String {
        let segments = match serde_json::from_str::<Vec<(u32, u64, u64, u32)>>(snapshot) {
            Ok(value) => value,
            Err(_) => {
                return serde_json::to_string(&crate::bridge_error::BridgeError::new(
                    "invalid_comp_segments_json",
                    "comp segments must be an array of [take_id,start,length,crossfade] tuples",
                ))
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
            }
        };
        if self.set_comp_segments(&segments) {
            return format!("{{\"ok\":true,\"segment_count\":{}}}", segments.len());
        }
        let result = crate::bridge_error::BridgeError::new(
            "invalid_comp_segments",
            "segments overlap, reference an unknown take, or have invalid bounds",
        );
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    /// Returns the take and fade distance selected at a timeline sample.
    pub fn resolve_comp_at(&self, sample: u64) -> (u32, u32) {
        self.comping
            .lock()
            .map(|comp| comp.resolve_active_take_at(sample))
            .unwrap_or((0, 0))
    }

    pub fn render_comped_audio(&self, take_audio: &[(u32, &[f32])]) -> Vec<f32> {
        self.comping
            .lock()
            .map(|comp| comp.render_audio(take_audio))
            .unwrap_or_default()
    }

    /// Renders the current comp into a NEW audio region (non-destructive
    /// flatten): the source takes and comp segments are left untouched.
    ///
    /// `render_audio` returns one mono, absolute-timeline-positioned buffer
    /// per call, so each channel is rendered separately and interleaved into
    /// a float WAV that is committed through the same
    /// `PreparedRegionAudio` pipeline as recordings and render-in-place.
    /// The region is placed on `track_id` (or, when 0, on the first comp
    /// segment take's track) at the first comp segment's start, spanning to
    /// the last segment's end; silent gaps between segments are preserved.
    ///
    /// Take audio is rebuilt take-relative from each take region's source
    /// frames (`source_offset` + timeline-local offset, mirroring the comp
    /// mask mapping). Regions whose source rate differs from the timeline
    /// rate, or that carry reverse/warp/pitch processing (which the raw
    /// source read would not reproduce), are refused rather than flattened
    /// incorrectly. The insert runs inside one undo transaction, following
    /// `import_rendered_track`; on any failure the transaction is aborted
    /// and the rendered file removed. Returns the placed frame count.
    pub fn flatten_comp_to_region(
        &self,
        track_id: u32,
        project_path: Option<&str>,
    ) -> Option<u64> {
        self.flatten_comp_to_region_impl(track_id, project_path)
            .ok()
            .map(|flattened| flattened.frames)
    }

    /// Diagnostic twin of [`Self::flatten_comp_to_region`]: on success it
    /// reports the placed track/region/start/frames, on refusal the stable
    /// error `code` (see `flatten_comp_to_region_impl`).
    pub fn flatten_comp_to_region_diagnostic_json(
        &self,
        track_id: u32,
        project_path: Option<&str>,
    ) -> String {
        match self.flatten_comp_to_region_impl(track_id, project_path) {
            Ok(flattened) => format!(
                "{{\"ok\":true,\"operation\":\"flatten_comp_to_region\",\
                 \"track_id\":{},\"region_id\":{},\"start_sample\":{},\"frames\":{}}}",
                flattened.track_id, flattened.region_id, flattened.start_sample, flattened.frames
            ),
            Err(code) => {
                let message = match code {
                    "no_comp_segments" => "no comp segments to flatten",
                    "no_comp_track" => "the comp has no track to flatten onto",
                    "comp_track_not_found" => "flatten target track was not found",
                    "take_without_regions" => "a comp take has no linked audio regions",
                    "take_region_not_found" => "a comp take region was not found in the layout",
                    "comp_flatten_sample_rate_mismatch" => {
                        "a comp take region does not match the timeline sample rate"
                    }
                    "comp_flatten_channel_mismatch" => {
                        "comp take regions disagree on channel count"
                    }
                    "comp_flatten_processed_region_unsupported" => {
                        "a comp take region carries reverse, warp, or pitch processing"
                    }
                    "undo_transaction_active" => "finish the current edit before flattening",
                    "project_busy" => "the project is busy",
                    _ => "the comp could not be flattened",
                };
                serde_json::to_string(
                    &crate::bridge_error::BridgeError::new(code, message)
                        .object(format!("track:{track_id}"))
                        .at_generation(self.project_generation()),
                )
                .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
            }
        }
    }

    fn flatten_comp_to_region_impl(
        &self,
        track_id: u32,
        project_path: Option<&str>,
    ) -> Result<FlattenedCompRegion, &'static str> {
        use crate::region_jobs::{PreparedRegionAudio, recording_track_identity};

        let _project = self
            .project_transaction
            .lock()
            .map_err(|_| "project_busy")?;
        let engine = self.engine_opt().ok_or("engine_unavailable")?;
        if engine.is_undo_transaction_active() {
            return Err("undo_transaction_active");
        }
        let timeline_rate = engine.get_sample_rate();
        if !timeline_rate.is_finite()
            || timeline_rate.fract() != 0.0
            || !(1.0..=384_000.0).contains(&timeline_rate)
        {
            return Err("comp_flatten_sample_rate_mismatch");
        }

        let (takes, mut segments) = {
            let comp = self.comping.lock().map_err(|_| "invalid_comp_state")?;
            (comp.takes.clone(), comp.current_comp.clone())
        };
        if segments.is_empty() {
            return Err("no_comp_segments");
        }
        if !(comping::CompingOrchestrator {
            takes: takes.clone(),
            current_comp: segments.clone(),
        })
        .audit_comping()
        {
            return Err("invalid_comp_state");
        }
        segments.sort_by_key(|segment| segment.start);
        let comp_start = segments.first().map_or(0, |segment| segment.start);
        let comp_end = segments
            .iter()
            .map(|segment| segment.start.saturating_add(segment.len))
            .max()
            .unwrap_or(comp_start);
        if comp_end <= comp_start {
            return Err("invalid_comp_state");
        }

        // Distinct referenced takes, in first-use order.
        let mut take_ids: Vec<u32> = Vec::new();
        for segment in &segments {
            if !take_ids.contains(&segment.take_id) {
                take_ids.push(segment.take_id);
            }
        }
        let referenced_takes: Vec<&comping::Take> = take_ids
            .iter()
            .filter_map(|id| takes.iter().find(|take| take.id == *id))
            .collect();
        if referenced_takes.len() != take_ids.len() {
            return Err("invalid_comp_state");
        }
        if referenced_takes
            .iter()
            .any(|take| take.regions.is_empty())
        {
            return Err("take_without_regions");
        }

        let layout: Vec<serde_json::Value> = serde_json::from_str(&self.get_project_layout_json())
            .map_err(|_| "take_region_not_found")?;
        let layout_region = |region_track: u32, region_id: u32| -> Option<serde_json::Value> {
            layout
                .iter()
                .find(|track| track["id"].as_u64() == Some(u64::from(region_track)))
                .and_then(|track| track["regions"].as_array())
                .and_then(|regions| {
                    regions
                        .iter()
                        .find(|region| region["id"].as_u64() == Some(u64::from(region_id)))
                        .cloned()
                })
        };

        let target_track = if track_id != 0 {
            track_id
        } else {
            segments
                .first()
                .and_then(|segment| {
                    referenced_takes
                        .iter()
                        .find(|take| take.id == segment.take_id)
                })
                .and_then(|take| take.regions.first())
                .map(|region| region.track_id)
                .ok_or("no_comp_track")?
        };
        if !layout
            .iter()
            .any(|track| track["id"].as_u64() == Some(u64::from(target_track)))
        {
            return Err("comp_track_not_found");
        }

        // Channel/rate agreement across every referenced take region, plus
        // refusal of processed regions whose raw source read would differ
        // from what comp playback hears.
        let mut channels: Option<u32> = None;
        for take in &referenced_takes {
            for take_region in &take.regions {
                let region_channels =
                    engine.get_region_channel_count(take_region.track_id, take_region.region_id);
                if region_channels == 0 || region_channels > 32 {
                    return Err("take_audio_read_failed");
                }
                match channels {
                    None => channels = Some(region_channels),
                    Some(existing) if existing != region_channels => {
                        return Err("comp_flatten_channel_mismatch");
                    }
                    _ => {}
                }
                let source_rate =
                    engine.get_region_sample_rate(take_region.track_id, take_region.region_id);
                if !source_rate.is_finite() || (source_rate - timeline_rate).abs() >= 0.5 {
                    return Err("comp_flatten_sample_rate_mismatch");
                }
                let layout_entry = layout_region(take_region.track_id, take_region.region_id)
                    .ok_or("take_region_not_found")?;
                let warp_ratio = layout_entry["warp_ratio"].as_f64().unwrap_or(1.0);
                let pitch = layout_entry["pitch_semitones"].as_f64().unwrap_or(0.0);
                if layout_entry["reverse"].as_bool().unwrap_or(false)
                    || (warp_ratio - 1.0).abs() > 1.0e-6
                    || pitch.abs() > 1.0e-6
                {
                    return Err("comp_flatten_processed_region_unsupported");
                }
            }
        }
        let channels = channels.ok_or("take_without_regions")?;
        let channels_usize = channels as usize;

        // Rebuild each take's timeline-rate, take-relative audio per channel.
        const MAX_TAKE_FRAMES: u64 = 64 * 1024 * 1024;
        const READ_CHUNK_FRAMES: u64 = 8192;
        let mut take_buffers: Vec<Vec<Vec<f32>>> = Vec::with_capacity(referenced_takes.len());
        for take in &referenced_takes {
            let take_len = take.end_sample.saturating_sub(take.start_sample);
            if take_len == 0 || take_len > MAX_TAKE_FRAMES {
                return Err("invalid_comp_state");
            }
            let take_len_usize =
                usize::try_from(take_len).map_err(|_| "invalid_comp_state")?;
            let mut buffers = vec![vec![0.0f32; take_len_usize]; channels_usize];
            for take_region in &take.regions {
                let layout_entry =
                    layout_region(take_region.track_id, take_region.region_id)
                        .ok_or("take_region_not_found")?;
                let region_start = layout_entry["start"]
                    .as_u64()
                    .ok_or("take_region_not_found")?;
                let region_len = layout_entry["len"].as_u64().unwrap_or(0);
                let source_offset = layout_entry["source_offset"].as_u64().unwrap_or(0);
                let region_end = region_start
                    .checked_add(region_len)
                    .ok_or("invalid_comp_state")?;
                let overlap_start = region_start.max(take.start_sample);
                let overlap_end = region_end.min(take.end_sample);
                if overlap_start >= overlap_end {
                    continue;
                }
                let mut source_frame = source_offset
                    .checked_add(overlap_start - region_start)
                    .ok_or("invalid_comp_state")?;
                let mut written: u64 = 0;
                let overlap_len = overlap_end - overlap_start;
                while written < overlap_len {
                    let frames = (overlap_len - written).min(READ_CHUNK_FRAMES);
                    let audio = engine.get_region_audio_interleaved_range(
                        take_region.track_id,
                        take_region.region_id,
                        source_frame,
                        frames as u32,
                        channels,
                    );
                    if audio.len() != frames as usize * channels_usize {
                        return Err("take_audio_read_failed");
                    }
                    let base = usize::try_from(overlap_start - take.start_sample + written)
                        .map_err(|_| "invalid_comp_state")?;
                    for frame in 0..frames as usize {
                        for channel in 0..channels_usize {
                            buffers[channel][base + frame] =
                                audio[frame * channels_usize + channel];
                        }
                    }
                    source_frame += frames;
                    written += frames;
                }
            }
            take_buffers.push(buffers);
        }

        // Render one channel at a time through the existing comp renderer;
        // every channel must produce the same absolute-length buffer.
        let frames_total = comp_end - comp_start;
        let mut rendered_channels: Vec<Vec<f32>> = Vec::with_capacity(channels_usize);
        for channel in 0..channels_usize {
            let take_audio: Vec<(u32, &[f32])> = referenced_takes
                .iter()
                .zip(&take_buffers)
                .map(|(take, buffers)| (take.id, buffers[channel].as_slice()))
                .collect();
            let rendered = self.render_comped_audio(&take_audio);
            if rendered.len() as u64 != comp_end {
                return Err("comp_flatten_render_failed");
            }
            let start = usize::try_from(comp_start).map_err(|_| "comp_flatten_render_failed")?;
            rendered_channels.push(rendered[start..].to_vec());
        }

        // Write the flattened take where rendered audio lives, then commit
        // it onto the target track inside a single undo transaction.
        let directory = Self::create_render_in_place_directory(project_path)
            .map_err(|_| "comp_flatten_storage_failed")?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "comp_flatten_storage_failed")?
            .as_nanos();
        let path = directory.join(format!(
            "comp-flatten-{}-{stamp}.wav",
            std::process::id()
        ));
        let write_result = (|| -> Result<std::path::PathBuf, &'static str> {
            let mut writer = crate::recording_stream::StreamingRecordingWriter::create_float32(
                &path,
                timeline_rate as u32,
                channels as u16,
            )
            .map_err(|_| "comp_flatten_storage_failed")?;
            let frames_usize =
                usize::try_from(frames_total).map_err(|_| "comp_flatten_render_failed")?;
            let mut interleaved = vec![0.0f32; frames_usize * channels_usize];
            for (channel, rendered) in rendered_channels.iter().enumerate() {
                for (frame, sample) in rendered.iter().enumerate() {
                    interleaved[frame * channels_usize + channel] = *sample;
                }
            }
            writer
                .append_interleaved(&interleaved)
                .map_err(|_| "comp_flatten_storage_failed")?;
            writer
                .finalize()
                .map_err(|_| "comp_flatten_storage_failed")
        })();
        let path = match write_result {
            Ok(path) => path,
            Err(code) => {
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_dir(&directory);
                return Err(code);
            }
        };
        let path_str = match path.to_str() {
            Some(path_str) => path_str.to_owned(),
            None => {
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_dir(&directory);
                return Err("comp_flatten_storage_failed");
            }
        };

        let host = crate::get_unified_engine(engine).host();
        let identity = recording_track_identity(host, target_track);
        let prepared = match PreparedRegionAudio::decode(&path_str) {
            Some(prepared) if identity != 0 => prepared,
            _ => {
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_dir(&directory);
                return Err("comp_flatten_insert_failed");
            }
        };
        self.begin_undo_transaction("Flatten Comp");
        if !engine.is_undo_transaction_active() {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_dir(&directory);
            return Err("comp_flatten_insert_failed");
        }
        let region_id = prepared.commit(host, target_track, identity, &path_str, comp_start);
        match region_id {
            Some(region_id) if self.end_undo_transaction() => Ok(FlattenedCompRegion {
                track_id: target_track,
                region_id,
                start_sample: comp_start,
                frames: frames_total,
            }),
            _ => {
                let _ = self.abort_undo_transaction();
                let _ = std::fs::remove_file(&path);
                let _ = std::fs::remove_dir(&directory);
                Err("comp_flatten_insert_failed")
            }
        }
    }

    pub fn midi_events_json(&self) -> String {
        self.midi_events
            .lock()
            .ok()
            .and_then(|events| serde_json::to_string(&*events).ok())
            .unwrap_or_else(|| "[]".to_owned())
    }

}
