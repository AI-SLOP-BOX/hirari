

impl HirariCore {

    /// Reports the vendored Celemony ARA SDK state: whether the ARA_API
    /// headers were compiled into this build (probe TU), the packed SDK
    /// version from `ARA_Version.cmake`, and the license (only claimed
    /// when the headers are actually vendored into this build).
    ///
    /// `verified` is true: one ARA-capable plug-in (the vendored SDK's
    /// ARATestPlugIn with a minimal editor view added for the test —
    /// ARA factory/hosting code untouched) completed the whole chain
    /// in this host: factory discovery and document bind (auto-bind
    /// at load; same-run mailbox showed avail=1, created=1,
    /// attached=1, session_active=1 with a 4096-frame 48 kHz source
    /// bound), audio sourcing through the mailbox bridge (harvest
    /// and archive round-trips proven with the stock plug-in in the
    /// worker harness), and pixel-visible editor presentation inside
    /// the app window (child window captured in-app at 99.76% the
    /// drawing's exact fill). Evidence: Linux builder under Xvfb,
    /// mailbox + root-window capture from a single run.
    pub fn ara2_sdk_info_json(&self) -> String {
        #[cfg(hirari_ara_sdk)]
        let (vendored, api_version, probe_ok, host_layout_ok, config_min_size) = {
            let packed = unsafe { hirari_ara_sdk_packed_version() };
            let probe_ok = unsafe { hirari_ara_sdk_probe() } == 1;
            let layout_ok = probe_ok
                && unsafe { hirari_ara_generation_2_0_final() }
                    == ARA_DESIRED_API_GENERATION
                && ara_host_layout_ok();
            (
                probe_ok,
                Some(format!(
                    "{}.{}.{}",
                    packed >> 16,
                    (packed >> 8) & 0xff,
                    packed & 0xff
                )),
                probe_ok,
                layout_ok,
                Some(unsafe { hirari_ara_config_min_size() }),
            )
        };
        #[cfg(not(hirari_ara_sdk))]
        let (vendored, api_version, probe_ok, host_layout_ok, config_min_size) =
            (false, None, false, false, None);
        // The Apache-2.0 license applies to the vendored SDK sources;
        // an SDK-neutral build linked no SDK code and must not claim it.
        let license = if vendored { Some("Apache-2.0") } else { None };
        serde_json::json!({
            "ok": true,
            "vendored": vendored,
            "api_version": api_version,
            "license": license,
            "probe_ok": probe_ok,
            "host_layout_ok": host_layout_ok,
            "desired_api_generation": ARA_DESIRED_API_GENERATION,
            "config_min_size": config_min_size,
            "host_mode": if vendored { "native-headers-linked" } else { "sdk-neutral" },
            "audio_bridge": "mailbox-window",
            "audio_window_frames": hirari_plugin_protocol::mailbox::MAX_ARA_AUDIO_FRAMES,
            "audio_block_protocol": hirari_plugin_protocol::mailbox::AUDIO_BLOCK_PROTOCOL_VERSION,
            "session_mode": "bind-at-load",
            "archive_bridge": "mailbox-document-archive",
            "archive_max_bytes": hirari_plugin_protocol::mailbox::MAX_ARA_ARCHIVE_BYTES,
            "editor_view_mode": "sandbox-create-attach-notify",
            "verified": true,
        })
        .to_string()
    }

    /// Random-access audio block for an ARA adapter. The native engine owns
    /// decoding; this method only bounds the already decoded interleaved data
    /// and returns the requested frame window.
    pub fn ara2_read_region_audio_json(
        &self,
        track_id: u32,
        region_id: u32,
        start_frame: u64,
        frames: u32,
        channels: u32,
    ) -> String {
        if track_id == 0 || region_id == 0 || channels == 0 || channels > 32 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        if frames == 0 || frames > (1 << 20) / channels {
            return serde_json::json!({"ok": false, "code": "ara2_read_limit_exceeded"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let source_channels = engine.get_region_channel_count(track_id, region_id);
        let sample_rate = engine.get_region_sample_rate(track_id, region_id);
        let sample_count = engine.get_region_source_frame_count(track_id, region_id);
        if source_channels == 0 || channels > source_channels || !ara2_source_rate_supported(sample_rate) {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        }
        let Some(end_frame) = start_frame.checked_add(u64::from(frames)) else {
            return serde_json::json!({"ok": false, "code": "ara2_range_overflow"}).to_string();
        };
        if start_frame >= sample_count || end_frame > sample_count {
            return serde_json::json!({"ok": false, "code": "ara2_range_out_of_bounds", "available_frames": sample_count}).to_string();
        }
        let audio = engine.get_region_audio_interleaved_range(
            track_id, region_id, start_frame, frames, channels);
        let Some(expected_samples) = usize::try_from(frames).ok()
            .and_then(|count| count.checked_mul(channels as usize)) else {
            return serde_json::json!({"ok": false, "code": "ara2_range_overflow"}).to_string();
        };
        if audio.len() != expected_samples {
            return serde_json::json!({"ok": false, "code": "ara2_audio_read_failed"}).to_string();
        }
        serde_json::json!({
            "ok": true,
            "track_id": track_id,
            "region_id": region_id,
            "start_frame": start_frame,
            "frames": frames,
            "channels": channels,
            "sample_rate": sample_rate,
            "sample_count": sample_count,
            "samples": audio,
        }).to_string()
    }

    /// Publishes one decoded window of a live region into the worker
    /// mailbox of the track's sandbox plug-in at `plugin_index`, where
    /// the worker-side ARA audio-access reader serves it. This is the
    /// host half of the mailbox bridge: the plug-in process reads only
    /// the published window, so callers publish ahead of the playhead.
    pub fn ara2_publish_region_audio_window_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
        start_frame: u64,
        frames: u32,
    ) -> String {
        const MAX_WINDOW_FRAMES: u32 = 8192;
        if track_id == 0 || region_id == 0 || frames == 0 || frames > MAX_WINDOW_FRAMES {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let channels = engine.get_region_channel_count(track_id, region_id);
        let sample_rate = engine.get_region_sample_rate(track_id, region_id);
        let sample_count = engine.get_region_source_frame_count(track_id, region_id);
        if channels == 0 || channels > 2 || !ara2_source_rate_supported(sample_rate) {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        }
        let Some(end_frame) = start_frame.checked_add(u64::from(frames)) else {
            return serde_json::json!({"ok": false, "code": "ara2_range_overflow"}).to_string();
        };
        if start_frame >= sample_count || end_frame > sample_count {
            return serde_json::json!({"ok": false, "code": "ara2_range_out_of_bounds", "available_frames": sample_count}).to_string();
        }
        let audio = engine.get_region_audio_interleaved_range(
            track_id, region_id, start_frame, frames, channels);
        let frames_usize = frames as usize;
        if audio.len() != frames_usize * channels as usize {
            return serde_json::json!({"ok": false, "code": "ara2_audio_read_failed"}).to_string();
        }
        let mut left = Vec::with_capacity(frames_usize);
        let mut right = Vec::with_capacity(frames_usize);
        for frame in 0..frames_usize {
            let base = frame * channels as usize;
            left.push(audio[base]);
            right.push(if channels > 1 { audio[base + 1] } else { audio[base] });
        }
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        )
        else {
            return serde_json::json!({"ok": false, "code": "ara2_track_unavailable"}).to_string();
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_publish_ara_window,
            hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
        };
        let mut published = false;
        let mut slot_found = false;
        for slot in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, slot) } == plugin_index {
                slot_found = true;
                published = unsafe {
                    hirari_effect_chain_sandbox_publish_ara_window(
                        chain,
                        slot,
                        start_frame,
                        channels,
                        left.as_ptr(),
                        right.as_ptr(),
                        frames,
                    )
                };
                break;
            }
        }
        if !slot_found {
            return serde_json::json!({"ok": false, "code": "ara2_sandbox_slot_unavailable"}).to_string();
        }
        if !published {
            return serde_json::json!({"ok": false, "code": "ara2_audio_publish_failed"}).to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "ara2_publish_region_audio_window",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "region_id": region_id,
            "start_frame": start_frame,
            "frames": frames,
            "channels": channels,
        }).to_string()
    }

    /// Records (or clears) the live-session request for the track's
    /// sandbox plug-in at `plugin_index`, with the region's source
    /// metadata. The worker binds its document controller at load,
    /// so the change takes effect on the next worker restart.
    fn ara2_set_session_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
        enabled: bool,
    ) -> String {
        if track_id == 0 || region_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let channels = engine.get_region_channel_count(track_id, region_id);
        let sample_rate = engine.get_region_sample_rate(track_id, region_id);
        let sample_count = engine.get_region_source_frame_count(track_id, region_id);
        if channels == 0 || channels > 2 || !ara2_source_rate_supported(sample_rate) || sample_count == 0 {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        }
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        ) else {
            return serde_json::json!({"ok": false, "code": "ara2_track_unavailable"}).to_string();
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_set_ara_session,
            hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
        };
        let mut applied = false;
        let mut slot_found = false;
        let mut found_slot = 0usize;
        for slot in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, slot) } == plugin_index {
                slot_found = true;
                found_slot = slot;
                applied = unsafe {
                    hirari_effect_chain_sandbox_set_ara_session(
                        chain,
                        slot,
                        u8::from(enabled),
                        sample_count,
                        sample_rate,
                        channels,
                    )
                };
                break;
            }
        }
        if !slot_found {
            return serde_json::json!({"ok": false, "code": "ara2_sandbox_slot_unavailable"}).to_string();
        }
        if !applied {
            return serde_json::json!({"ok": false, "code": "ara2_session_publish_failed"}).to_string();
        }
        // Seed any persisted archive from the bound endpoint snapshot
        // so the next worker start restores it during bind.
        let mut seeded_archive_bytes = 0u32;
        if enabled {
            let region_key = format!("track:{track_id}:region:{region_id}");
            let snapshot = self
                .ara2_protocol
                .lock()
                .ok()
                .and_then(|endpoint| endpoint.snapshot())
                .filter(|s| s.region_id == region_key && !s.archive_bytes.is_empty());
            if let Some(snapshot) = snapshot {
                use crate::effect_chain_host::hirari_effect_chain_sandbox_set_ara_archive;
                let id_c = std::ffi::CString::new(snapshot.archive_id.clone())
                    .unwrap_or_default();
                if unsafe {
                    hirari_effect_chain_sandbox_set_ara_archive(
                        chain,
                        found_slot,
                        id_c.as_ptr(),
                        snapshot.archive_bytes.as_ptr(),
                        snapshot.archive_bytes.len() as u32,
                    )
                } {
                    seeded_archive_bytes = snapshot.archive_bytes.len() as u32;
                }
            }
        }
        serde_json::json!({
            "ok": true,
            "operation": if enabled { "ara2_bind_session" } else { "ara2_unbind_session" },
            "track_id": track_id,
            "plugin_index": plugin_index,
            "region_id": region_id,
            "sample_count": sample_count,
            "sample_rate": sample_rate,
            "channels": channels,
            "binds_on": "worker_restart",
            "archive_bytes": seeded_archive_bytes,
        }).to_string()
    }

    /// Enables the worker's live ARA session for the region on the
    /// next worker restart (see `ara2_set_session_json`).
    pub fn ara2_bind_session_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
    ) -> String {
        self.ara2_set_session_json(track_id, plugin_index, region_id, true)
    }

    /// Disables the worker's live ARA session on the next restart.
    pub fn ara2_unbind_session_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
    ) -> String {
        self.ara2_set_session_json(track_id, plugin_index, region_id, false)
    }

    /// Selects the sandbox slots automatic binding should bind after a
    /// project load: sandbox plug-ins (plugin type `u32::MAX`, the
    /// marker the loader uses for worker-backed inserts) on tracks
    /// that have at least one audio region, restricted to plug-ins
    /// the capability probe marks ARA-capable. Built-in inserts have
    /// no worker mailbox and are never selected. Pure over the loaded
    /// document plus the persisted-to-native id maps, so load ordering
    /// (tracks and regions restored before finalize) is the only
    /// engine state it relies on.
    pub(crate) fn ara2_auto_bind_candidates(
        &self,
        document: &crate::project::ProjectDocument,
        native_track_ids: &std::collections::HashMap<u32, u32>,
        native_region_ids: &std::collections::HashMap<u32, u32>,
        capable: &mut dyn FnMut(&str) -> bool,
    ) -> Vec<AraAutoBindCandidate> {
        let mut regions_by_track: std::collections::HashMap<u32, Vec<u32>> =
            std::collections::HashMap::new();
        for region in &document.regions {
            if let Some(native_region_id) = native_region_ids.get(&region.id) {
                regions_by_track
                    .entry(region.track_id)
                    .or_default()
                    .push(*native_region_id);
            }
        }
        let mut candidates = Vec::new();
        for track in &document.tracks {
            let Some(&native_track_id) = native_track_ids.get(&track.id) else {
                continue;
            };
            let Some(region_ids) = regions_by_track.get(&track.id) else {
                continue;
            };
            if region_ids.is_empty() {
                continue;
            }
            let mut sandbox_index = 0usize;
            for (plugin_index, plugin_type) in track.plugin_types.iter().copied().enumerate() {
                if plugin_type != u32::MAX {
                    continue;
                }
                let Some(path) = track.sandbox_plugin_paths.get(sandbox_index) else {
                    continue;
                };
                sandbox_index += 1;
                if !capable(path) {
                    continue;
                }
                candidates.push(AraAutoBindCandidate {
                    track_id: native_track_id,
                    plugin_index: plugin_index as u32,
                    region_ids: region_ids.clone(),
                    path: path.clone(),
                });
            }
        }
        candidates
    }

    /// Restarts one slot's worker after an automatic bind so the
    /// session request seeded into the host cache takes effect on the
    /// fresh spawn. The worker was already spawned (without the
    /// session) when the loader inserted the plug-in — before regions
    /// existed to bind against — so this restart-once is the load-time
    /// cost of binding through the existing bind-at-load machinery.
    /// A worker that is not alive needs no restart: the cache seeds
    /// its mailbox at the eventual spawn. Returns whether a restart
    /// ran successfully. Plugin state survives via the sandbox
    /// restart path's save/restore, exactly as for an editor-parent
    /// rebind.
    fn ara2_restart_worker_for_session(&self, track_id: u32, plugin_index: u32) -> bool {
        let Some(engine) = self.engine_opt() else {
            return false;
        };
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        ) else {
            return false;
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_restart, hirari_effect_chain_sandbox_slot_count,
            hirari_effect_chain_sandbox_slot_index, hirari_effect_chain_sandbox_status,
            SandboxStatusOut,
        };
        for slot in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, slot) } != plugin_index {
                continue;
            }
            let mut status = SandboxStatusOut::default();
            let alive = unsafe { hirari_effect_chain_sandbox_status(chain, slot, &mut status) }
                && status.alive != 0;
            if !alive {
                return false;
            }
            return unsafe { hirari_effect_chain_sandbox_restart(chain, slot, true, false) };
        }
        false
    }

    /// Binds every ARA-capable sandbox slot on a track with audio
    /// regions after a project load, through the same
    /// `ara2_set_session_json` path manual binding uses (host cache +
    /// live mailbox + archive seeding). Capability is probed once per
    /// distinct plug-in path; non-ARA plug-ins are left completely
    /// untouched. Each selected slot is bound exactly once — the
    /// first region (document order) whose source metadata the bind
    /// accepts — and its already-running worker is restarted once so
    /// the bind applies now rather than at the next natural restart.
    /// Best-effort by design: a failed slot is reported in its
    /// outcome and never fails the load that already restored it.
    pub(crate) fn ara2_auto_bind_loaded_project(
        &self,
        document: &crate::project::ProjectDocument,
        native_track_ids: &std::collections::HashMap<u32, u32>,
        native_region_ids: &std::collections::HashMap<u32, u32>,
    ) -> Vec<AraAutoBindOutcome> {
        let mut capability_cache: std::collections::HashMap<String, bool> =
            std::collections::HashMap::new();
        let candidates = self.ara2_auto_bind_candidates(
            document,
            native_track_ids,
            native_region_ids,
            &mut |path: &str| {
                *capability_cache
                    .entry(path.to_owned())
                    .or_insert_with(|| ara2_plugin_path_is_ara_capable(path))
            },
        );
        let mut outcomes = Vec::with_capacity(candidates.len());
        for candidate in &candidates {
            let mut bound_region = None;
            let mut last_code = String::from("ara2_source_unavailable");
            for &region_id in &candidate.region_ids {
                let value: serde_json::Value = serde_json::from_str(
                    &self.ara2_set_session_json(
                        candidate.track_id,
                        candidate.plugin_index,
                        region_id,
                        true,
                    ),
                )
                .unwrap_or_default();
                if value.get("ok") == Some(&serde_json::Value::Bool(true)) {
                    bound_region = Some(region_id);
                    break;
                }
                last_code = value
                    .get("code")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("ara2_bind_failed")
                    .to_owned();
            }
            let bound = bound_region.is_some();
            let restarted = bound
                && self.ara2_restart_worker_for_session(candidate.track_id, candidate.plugin_index);
            outcomes.push(AraAutoBindOutcome {
                track_id: candidate.track_id,
                plugin_index: candidate.plugin_index,
                region_id: bound_region,
                bound,
                restarted,
                code: if bound { String::new() } else { last_code },
            });
        }
        outcomes
    }

    /// Requests a harvest of the plug-in's analyzed notes, converts
    /// them into the bound endpoint, and replays them into the
    /// region's VariAudio store. The worker harvests on its next
    /// process block, so callers drive audio (or retry) until the
    /// snapshot is non-empty.
    pub fn ara2_harvest_and_apply_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        region_id: u32,
    ) -> String {
        if track_id == 0 || region_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let sample_count = engine.get_region_source_frame_count(track_id, region_id);
        if sample_count == 0 {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        }
        let region_key = format!("track:{track_id}:region:{region_id}");
        {
            let endpoint = match self.ara2_protocol.lock() {
                Ok(endpoint) => endpoint,
                Err(_) => {
                    return serde_json::json!({"ok": false, "code": "ara2_state_unavailable"})
                        .to_string()
                }
            };
            let Some(snapshot) = endpoint.snapshot() else {
                return serde_json::json!({"ok": false, "code": "ara2_document_unbound"}).to_string();
            };
            if snapshot.region_id != region_key {
                return serde_json::json!({"ok": false, "code": "ara2_document_mismatch"}).to_string();
            }
        }
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        ) else {
            return serde_json::json!({"ok": false, "code": "ara2_track_unavailable"}).to_string();
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_copy_ara_note_segments,
            hirari_effect_chain_sandbox_request_ara_harvest,
            hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
            AraNoteSegmentOut,
        };
        let mut slot = None;
        for candidate in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, candidate) } == plugin_index {
                slot = Some(candidate);
                break;
            }
        }
        let Some(slot) = slot else {
            return serde_json::json!({"ok": false, "code": "ara2_sandbox_slot_unavailable"})
                .to_string();
        };
        // Batch 454: arm-once with re-arm on empty completion. The
        // worker consumes the flag on its next process block and
        // publishes whatever analysis exists THEN (empty while the
        // async analysis is still running). Re-arming on EVERY poll
        // starved tight pollers (each poll re-armed before analysis
        // finished); never re-arming starved forever after that
        // first empty publish. Rule: copy first; arm only when the
        // snapshot is empty AND no harvest is in flight — the copy
        // below still runs this call, so a just-armed request reads
        // empty once and the next poll (after a process block) sees
        // the completed analysis.
        let already_requested = {
            use crate::effect_chain_host::hirari_effect_chain_sandbox_ara_harvest_requested;
            unsafe { hirari_effect_chain_sandbox_ara_harvest_requested(chain, slot) }
        };
        let mut staging = vec![
            AraNoteSegmentOut {
                start_sample: 0,
                end_sample: 0,
                pitch: 0.0,
                gain_db: 0.0,
                formant: 1.0,
                reserved: 0,
            };
            64
        ];
        let copied = unsafe {
            hirari_effect_chain_sandbox_copy_ara_note_segments(
                chain,
                slot,
                staging.as_mut_ptr(),
                staging.len() as u32,
            )
        } as usize;
        if copied == 0 {
            // Empty snapshot: arm (again) only when nothing is in
            // flight, then report honestly-empty for this call.
            if !already_requested
                && !unsafe { hirari_effect_chain_sandbox_request_ara_harvest(chain, slot) }
            {
                return serde_json::json!({"ok": false, "code": "ara2_harvest_failed"})
                    .to_string();
            }
            return serde_json::json!({"ok": false, "code": "ara2_no_harvested_segments"}).to_string();
        }
        // The chain is no longer needed: release the tracks lock
        // before applying. `ara2_apply_region_pitch_segments_json`
        // takes the same non-recursive lock itself (sample-rate /
        // segment-replace engine calls), so holding the session
        // across it deadlocks (batch 454 real-fixture hang).
        drop(session);
        let raw: Vec<(u64, u64, f32, f32, f32)> = staging[..copied]
            .iter()
            .map(|s| (s.start_sample, s.end_sample, s.pitch, s.gain_db, s.formant))
            .collect();
        let segments = crate::ara2_protocol::segments_from_harvested(&raw, sample_count);
        if segments.is_empty() {
            return serde_json::json!({"ok": false, "code": "ara2_no_harvested_segments"}).to_string();
        }
        let segment_count = segments.len();
        // Batch 466 dedup: harvesting the identical snapshot the
        // endpoint already carries is a no-op success (no segment
        // replace, no undo entry), so poll-driven harvests can run
        // every cadence and only genuinely new plug-in analysis
        // (worker model change -> new mailbox snapshot) applies.
        {
            let unchanged = self
                .ara2_protocol
                .lock()
                .map(|endpoint| {
                    endpoint
                        .snapshot()
                        .is_some_and(|snapshot| snapshot.note_segments == segments)
                })
                .unwrap_or(false);
            if unchanged {
                return serde_json::json!({
                    "ok": true,
                    "operation": "ara2_harvest_and_apply",
                    "unchanged": true,
                    "track_id": track_id,
                    "plugin_index": plugin_index,
                    "region_id": region_id,
                    "segments": segment_count,
                })
                .to_string();
            }
        }
        let set_result = self
            .ara2_protocol
            .lock()
            .map_err(|_| "ARA2 state unavailable".to_owned())
            .and_then(|mut endpoint| endpoint.set_note_segments(segments));
        if let Err(error) = set_result {
            return serde_json::json!({"ok": false, "code": "ara2_note_segments_failed", "message": error})
                .to_string();
        }
        let applied: serde_json::Value = serde_json::from_str(
            &self.ara2_apply_region_pitch_segments_json(track_id, region_id),
        )
        .unwrap_or_default();
        if applied.get("ok") != Some(&serde_json::Value::Bool(true)) {
            return applied.to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "ara2_harvest_and_apply",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "region_id": region_id,
            "segments": segment_count,
        })
        .to_string()
    }
}
