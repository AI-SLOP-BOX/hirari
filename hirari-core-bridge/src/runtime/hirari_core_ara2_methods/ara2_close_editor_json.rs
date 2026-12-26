

impl HirariCore {


    pub fn ara2_close_editor_json(&self, track_id: u32, plugin_index: u32) -> String {
        if track_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"})
                .to_string();
        }
        // Transaction phase 1 — snapshot everything the close is
        // about to mutate, plus the entry attach state (used only
        // for the setter-failure report below, where nothing has
        // been mutated yet). A failed snapshot read (unreadable
        // parent offer) only downgrades the rollback claim; the
        // setter below remains the authority on slot validity.
        let attached_at_entry = self.ara2_editor_view_attached(track_id, plugin_index);
        let snapshot = self.ara2_editor_close_snapshot(track_id, plugin_index);
        // Transaction phase 2 — clear the parent offer. The setter
        // resolves engine/track/slot before applying anything, so
        // a failure here leaves the stash and the offer untouched.
        let parent_result = self.ara2_set_editor_parent_json(track_id, plugin_index, 0);
        let parent_value: serde_json::Value =
            serde_json::from_str(&parent_result).unwrap_or_default();
        if parent_value.get("ok").and_then(|value| value.as_bool()) != Some(true) {
            let code = parent_value
                .get("code")
                .and_then(|value| value.as_str())
                .unwrap_or("ara2_editor_close_failed");
            return serde_json::json!({
                "ok": false,
                "code": code,
                "operation": "ara2_close_editor",
                "track_id": track_id,
                "plugin_index": plugin_index,
                "parent_handle": 0,
                "was_attached": attached_at_entry,
                "detached": false,
                "restarted": false,
                "stash_removed": false,
                "close_preserved": true,
                // Nothing was mutated: liveness is the entry state.
                "editor_live": attached_at_entry,
            })
            .to_string();
        }
        // Re-read the attached bit AFTER the clear (round-31 P2-2
        // race): a worker that finished attaching between the entry
        // snapshot and the clear must take the restart path below
        // instead of reporting a detached close that never
        // happened. The clear only writes the mailbox offer; a
        // live-attached view stays attached until the restart, so
        // this read still sees it.
        let was_attached = self.ara2_editor_view_attached(track_id, plugin_index);
        // Remove the open intent before the restart so neither the
        // publish loop nor a concurrent save can resurrect the slot
        // while the worker reloads without a parent.
        let stash_removed = self
            .plugin_editor_open_stash
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&(track_id, plugin_index))
            .is_some();
        let pending_removed = self
            .plugin_editor_open_stash_pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&(track_id, plugin_index));
        let stash_removed = stash_removed || pending_removed;
        let mut restarted = false;
        if ara_editor_close_restart_needed(was_attached) {
            restarted = self.ara2_restart_worker_for_session(track_id, plugin_index);
            if !restarted {
                // Transaction rollback: the detach did not happen,
                // so the close must not half-apply. Restore the
                // stash snapshot (identity + pending) and the
                // previous parent offer; without this the cleared
                // stash/offer stranded a still-live (or dying)
                // worker whose save-time union silently resurrected
                // the open intent the user tried to close.
                {
                    let mut stash = self
                        .plugin_editor_open_stash
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    let mut pending = self
                        .plugin_editor_open_stash_pending
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    restore_ara_editor_close_stash(
                        &mut stash,
                        &mut pending,
                        (track_id, plugin_index),
                        &snapshot,
                    );
                }
                let parent_restored = match snapshot.parent_handle {
                    Some(0) => true,
                    Some(previous) => {
                        self.ara2_restore_editor_parent_offer(track_id, plugin_index, previous)
                    }
                    None => false,
                };
                // Liveness probe AFTER rollback (round-33 Trigger B):
                // the failed restart may have stopped/killed the old
                // worker on its way down (replay failure stops it;
                // spawn failure follows a stop), leaving offer+stash
                // restored but no live editor. Intent preserved and
                // editor live are different claims — report both.
                let editor_live =
                    self.ara2_editor_view_attached(track_id, plugin_index);
                let verdict = ara_editor_close_verdict(
                    was_attached,
                    false,
                    stash_removed,
                    parent_restored,
                    editor_live,
                );
                return serde_json::json!({
                    "ok": verdict.ok,
                    "code": "ara2_editor_close_restart_failed",
                    "operation": "ara2_close_editor",
                    "track_id": track_id,
                    "plugin_index": plugin_index,
                    "parent_handle": snapshot.parent_handle.unwrap_or(0),
                    "was_attached": was_attached,
                    "detached": verdict.detached,
                    "restarted": verdict.restarted,
                    "stash_removed": verdict.stash_removed,
                    "stash_restored": true,
                    "parent_restored": parent_restored,
                    "close_preserved": verdict.close_preserved,
                    "editor_live": verdict.editor_live,
                })
                .to_string();
            }
        }
        let verdict = ara_editor_close_verdict(was_attached, restarted, stash_removed, false, false);
        serde_json::json!({
            "ok": verdict.ok,
            "operation": "ara2_close_editor",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "parent_handle": 0,
            "was_attached": was_attached,
            "detached": verdict.detached,
            "restarted": verdict.restarted,
            "stash_removed": verdict.stash_removed,
            "close_preserved": verdict.close_preserved,
            "editor_live": verdict.editor_live,
        })
        .to_string()
    }

    /// Publishes the host window content scale (DPI scale factor)
    /// for the track's plug-in editor view. Mirrors the parent-handle
    /// publish (`ara2_set_editor_parent_json`): the sanitized scale
    /// is cached host-side and re-seeded into every fresh worker
    /// mapping before spawn, and written into a running worker's
    /// mailbox. Only finite scales in `0.25..=8.0` are accepted;
    /// anything else is rejected and the previously published scale
    /// is kept. Unlike the parent setter this never restarts the
    /// worker: the worker forwards the mailbox bits to
    /// `IPlugViewContentScaleSupport` views at attach time, so a
    /// live scale change takes visual effect on the next editor
    /// attach/restart without churn on every DPI move. Sizing
    /// ownership stays with the plug-in (it answers a scale change
    /// with `resizeView` when it cares); nothing is resized here.
    pub fn ara2_set_editor_content_scale_json(
        &self,
        track_id: u32,
        plugin_index: u32,
        scale: f64,
    ) -> String {
        if track_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"})
                .to_string();
        }
        // Validate in f64 before narrowing: the mailbox stores f32
        // bits, and a value that is finite in f64 but overflows f32
        // must be rejected, not saturated.
        if !scale.is_finite() || !(0.25..=8.0).contains(&scale) {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_editor_content_scale"})
                .to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        ) else {
            return serde_json::json!({"ok": false, "code": "ara2_track_unavailable"}).to_string();
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_set_ara_editor_content_scale,
            hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
        };
        let mut applied = false;
        let mut slot_found = false;
        let mut applied_scale = 0.0f32;
        for slot in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, slot) } == plugin_index {
                slot_found = true;
                applied = unsafe {
                    hirari_effect_chain_sandbox_set_ara_editor_content_scale(
                        chain,
                        slot,
                        scale as f32,
                        &mut applied_scale,
                    )
                };
                break;
            }
        }
        if !slot_found {
            return serde_json::json!({"ok": false, "code": "ara2_sandbox_slot_unavailable"})
                .to_string();
        }
        if !applied {
            return serde_json::json!({"ok": false, "code": "ara2_editor_content_scale_failed"})
                .to_string();
        }
        serde_json::json!({
            "ok": true,
            "operation": "ara2_set_editor_content_scale",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "content_scale": applied_scale,
            "restarted": false,
            "binds_on": "editor_attach",
        })
        .to_string()
    }

    /// Acknowledges the plug-in's pending editor resize request for
    /// the track's sandbox plug-in. Ack semantics match the worker's
    /// v14 `resizeView` writes: this clears ONLY the resize-dirty
    /// flag in the worker mailbox; the requested width/height stay
    /// as the last-known plug-in request (surfaced in the response
    /// and in `ara2_editor_view_state_json`) until the next
    /// `resizeView` overwrites them. Explicit by design — observing
    /// the size state never acks implicitly, so a host that wants
    /// to honour the request acks after validating it. Returns
    /// `ara2_editor_resize_ack_failed` when no live worker mailbox
    /// is mapped (a fresh mapping always starts with dirty clear).
    pub fn ara2_ack_editor_resize_json(&self, track_id: u32, plugin_index: u32) -> String {
        if track_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"})
                .to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let Some(session) = crate::track_session::TrackSession::open(
            crate::audio_engine_delegate_ext::host(engine),
            track_id,
        ) else {
            return serde_json::json!({"ok": false, "code": "ara2_track_unavailable"}).to_string();
        };
        let chain = session.chain();
        use crate::effect_chain_host::{
            hirari_effect_chain_sandbox_ack_ara_editor_resize,
            hirari_effect_chain_sandbox_ara_editor_size,
            hirari_effect_chain_sandbox_slot_count, hirari_effect_chain_sandbox_slot_index,
        };
        let mut acked = false;
        let mut slot_found = false;
        let mut found_slot = 0usize;
        for slot in 0..unsafe { hirari_effect_chain_sandbox_slot_count(chain) } {
            if unsafe { hirari_effect_chain_sandbox_slot_index(chain, slot) } == plugin_index {
                slot_found = true;
                found_slot = slot;
                acked = unsafe { hirari_effect_chain_sandbox_ack_ara_editor_resize(chain, slot) };
                break;
            }
        }
        if !slot_found {
            return serde_json::json!({"ok": false, "code": "ara2_sandbox_slot_unavailable"})
                .to_string();
        }
        if !acked {
            return serde_json::json!({"ok": false, "code": "ara2_editor_resize_ack_failed"})
                .to_string();
        }
        // Report the post-ack handshake so callers can confirm the
        // dirty flag cleared while the requested size was kept.
        let (mut preferred_width, mut preferred_height) = (0u32, 0u32);
        let (mut requested_width, mut requested_height) = (0u32, 0u32);
        let mut content_scale = 0.0f32;
        let mut resize_requested = 0u8;
        unsafe {
            let _ = hirari_effect_chain_sandbox_ara_editor_size(
                chain,
                found_slot,
                &mut preferred_width,
                &mut preferred_height,
                &mut requested_width,
                &mut requested_height,
                &mut content_scale,
                &mut resize_requested,
            );
        }
        serde_json::json!({
            "ok": true,
            "operation": "ara2_ack_editor_resize",
            "track_id": track_id,
            "plugin_index": plugin_index,
            "preferred_width": preferred_width,
            "preferred_height": preferred_height,
            "requested_width": requested_width,
            "requested_height": requested_height,
            "content_scale": content_scale,
            "resize_requested": resize_requested != 0,
        })
        .to_string()
    }

    /// Binds the ARA2 endpoint to a live engine region, taking its
    /// channel count, sample rate and source frame count from the
    /// engine — the metadata `ara2_bind_document_json` otherwise
    /// requires the caller to supply by hand.
    pub fn ara2_bind_region_document_json(
        &self,
        plugin_id: &str,
        track_id: u32,
        region_id: u32,
    ) -> String {
        if track_id == 0 || region_id == 0 || plugin_id.trim().is_empty() {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let channels = engine.get_region_channel_count(track_id, region_id);
        let sample_rate = engine.get_region_sample_rate(track_id, region_id);
        let sample_count = engine.get_region_source_frame_count(track_id, region_id);
        if channels == 0 || channels > 32 || !ara2_source_rate_supported(sample_rate) || sample_count == 0 {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        }
        let region_key = format!("track:{track_id}:region:{region_id}");
        let result = self.ara2_protocol.lock().map_err(|_| "ARA2 state unavailable".to_owned()).and_then(|mut endpoint| {
            endpoint.bind_document(plugin_id, &region_key, sample_rate, channels, sample_count)
        });
        match result {
            Ok(()) => serde_json::json!({
                "ok": true,
                "operation": "ara2_bind_region_document",
                "track_id": track_id,
                "region_id": region_id,
                "sample_rate": sample_rate,
                "channels": channels,
                "sample_count": sample_count,
            }).to_string(),
            Err(error) => serde_json::json!({"ok": false, "code": "ara2_bind_failed", "message": error}).to_string(),
        }
    }

    pub fn ara2_bind_document_json(
        &self,
        plugin_id: &str,
        region_id: &str,
        sample_rate: f64,
        channels: u32,
        sample_count: u64,
    ) -> String {
        let result = self.ara2_protocol.lock().map_err(|_| "ARA2 state unavailable".to_owned()).and_then(|mut endpoint| {
            endpoint.bind_document(plugin_id, region_id, sample_rate, channels, sample_count)
        });
        match result {
            Ok(()) => serde_json::json!({"ok": true, "operation": "ara2_bind_document"}).to_string(),
            Err(error) => serde_json::json!({"ok": false, "code": "ara2_bind_failed", "message": error}).to_string(),
        }
    }

    pub fn ara2_unbind_document_json(&self) -> String {
        match self.ara2_protocol.lock() {
            Ok(mut endpoint) => {
                endpoint.unbind_document();
                serde_json::json!({"ok": true, "operation": "ara2_unbind_document"}).to_string()
            }
            Err(_) => serde_json::json!({"ok": false, "code": "ara2_state_unavailable"}).to_string(),
        }
    }

    pub fn ara2_request_analysis_json(&self, request_json: &str) -> String {
        let result = serde_json::from_str::<crate::ara2_protocol::Ara2AnalysisRequest>(request_json)
            .map_err(|error| format!("invalid analysis request: {error}"))
            .and_then(|request| self.ara2_protocol.lock().map_err(|_| "ARA2 state unavailable".to_owned()).and_then(|mut endpoint| endpoint.request_analysis(request)));
        match result {
            Ok(()) => serde_json::json!({"ok": true, "operation": "ara2_request_analysis"}).to_string(),
            Err(error) => serde_json::json!({"ok": false, "code": "ara2_analysis_failed", "message": error}).to_string(),
        }
    }

    pub fn ara2_set_analysis_state_json(&self, id: &str, state_json: &str) -> String {
        let result = serde_json::from_str::<crate::ara2_protocol::Ara2AnalysisState>(state_json)
            .map_err(|error| format!("invalid analysis state: {error}"))
            .and_then(|state| self.ara2_protocol.lock().map_err(|_| "ARA2 state unavailable".to_owned()).and_then(|mut endpoint| endpoint.set_analysis_state(id, state)));
        match result {
            Ok(()) => serde_json::json!({"ok": true, "operation": "ara2_set_analysis_state"}).to_string(),
            Err(error) => serde_json::json!({"ok": false, "code": "ara2_analysis_state_failed", "message": error}).to_string(),
        }
    }

    pub fn ara2_set_note_segments_json(&self, segments_json: &str) -> String {
        let result = serde_json::from_str::<Vec<crate::ara2_protocol::Ara2NoteSegment>>(segments_json)
            .map_err(|error| format!("invalid note segments: {error}"))
            .and_then(|segments| self.ara2_protocol.lock().map_err(|_| "ARA2 state unavailable".to_owned()).and_then(|mut endpoint| endpoint.set_note_segments(segments)));
        match result {
            Ok(()) => serde_json::json!({"ok": true, "operation": "ara2_set_note_segments"}).to_string(),
            Err(error) => serde_json::json!({"ok": false, "code": "ara2_note_segments_failed", "message": error}).to_string(),
        }
    }

    /// Converts a region's VariAudio segments to ARA2 note segments:
    /// source seconds become source samples via the region's source
    /// rate, pitch is detected-plus-offset in semitones, formant the
    /// offset ratio. `None` when the region/source is unavailable.
    fn ara2_segments_for_region(
        &self,
        engine: &crate::AudioEngine,
        track_id: u32,
        region_id: u32,
    ) -> Option<Vec<crate::ara2_protocol::Ara2NoteSegment>> {
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).ok()?;
        let Some(region) = layout
            .as_array()
            .and_then(|tracks| {
                tracks
                    .iter()
                    .find(|track| track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(track_id)))
            })
            .and_then(|track| track.get("regions"))
            .and_then(serde_json::Value::as_array)
            .and_then(|regions| {
                regions
                    .iter()
                    .find(|region| region.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(region_id)))
            })
        else {
            return None;
        };
        let source_rate = region
            .get("source_sample_rate")
            .and_then(serde_json::Value::as_f64)
            .filter(|rate| ara2_source_rate_supported(*rate))
            .unwrap_or_else(|| engine.get_region_sample_rate(track_id, region_id));
        if !ara2_source_rate_supported(source_rate) {
            return None;
        }
        let mut segments: Vec<crate::ara2_protocol::Ara2NoteSegment> = Vec::new();
        if let Some(items) = region.get("audio_note_segments").and_then(|v| v.as_array()) {
            for (index, segment) in items.iter().enumerate() {
                let (Some(start_s), Some(end_s)) = (
                    segment.get("start").and_then(serde_json::Value::as_f64),
                    segment.get("end").and_then(serde_json::Value::as_f64),
                ) else {
                    continue;
                };
                let detected = segment
                    .get("detected_pitch_cents")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                let offset = segment
                    .get("pitch_offset_cents")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                let formant_offset = segment
                    .get("formant_offset_cents")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0);
                if !start_s.is_finite()
                    || !end_s.is_finite()
                    || start_s < 0.0
                    || end_s <= start_s
                    || !detected.is_finite()
                    || !offset.is_finite()
                    || !formant_offset.is_finite()
                {
                    continue;
                }
                let to_sample = |seconds: f64| -> Option<u64> {
                    let sample = (seconds * source_rate).round();
                    if !sample.is_finite() || sample < 0.0 || sample > u64::MAX as f64 {
                        return None;
                    }
                    Some(sample as u64)
                };
                let (Some(start_sample), Some(end_sample)) =
                    (to_sample(start_s), to_sample(end_s))
                else {
                    continue;
                };
                if end_sample <= start_sample {
                    continue;
                }
                segments.push(crate::ara2_protocol::Ara2NoteSegment {
                    id: format!("seg-{index}"),
                    start_sample,
                    end_sample,
                    pitch: ((detected + offset) / 100.0) as f32,
                    gain_db: 0.0,
                    formant: (2.0f64).powf(formant_offset / 1200.0) as f32,
                });
            }
        }
        Some(segments)
    }

    /// Best-effort ARA2 publication after a successful pitch analysis
    /// finalize: when the bound document is this region, mark the
    /// pitch analysis ready (if requested) and publish the fresh
    /// segments. Failures are silent — analysis success must not depend
    /// on the optional ARA bridge state.
    pub(crate) fn publish_ara2_pitch_analysis_if_bound(&self, track_id: u32, region_id: u32) {
        let expected = format!("track:{track_id}:region:{region_id}");
        let segments = {
            let Ok(endpoint) = self.ara2_protocol.lock() else {
                return;
            };
            let Some(document) = endpoint.snapshot() else {
                return;
            };
            if document.region_id != expected {
                return;
            }
            let Some(engine) = self.engine_opt() else {
                return;
            };
            self.ara2_segments_for_region(&engine, track_id, region_id)
        };
        let Some(segments) = segments else {
            return;
        };
        if let Ok(mut endpoint) = self.ara2_protocol.lock() {
            if endpoint.snapshot().is_some_and(|doc| doc.analyses.contains_key("pitch")) {
                let _ = endpoint.set_analysis_state("pitch", crate::ara2_protocol::Ara2AnalysisState::Ready);
            }
            let _ = endpoint.set_note_segments(segments);
        }
    }

    /// Publishes the region's VariAudio pitch segments as the bound
    /// ARA2 document's note segments (replacing any previous list).
    /// Requires a bound document (`ara2_bind_region_document_json`).
    pub fn ara2_publish_region_pitch_segments_json(
        &self,
        track_id: u32,
        region_id: u32,
    ) -> String {
        if track_id == 0 || region_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let Some(segments) = self.ara2_segments_for_region(&engine, track_id, region_id) else {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        };
        let count = segments.len();
        let result = self.ara2_protocol.lock().map_err(|_| "ARA2 state unavailable".to_owned())
            .and_then(|mut endpoint| endpoint.set_note_segments(segments));
        match result {
            Ok(()) => serde_json::json!({
                "ok": true,
                "operation": "ara2_publish_region_pitch_segments",
                "track_id": track_id,
                "region_id": region_id,
                "segments": count,
            }).to_string(),
            Err(error) => serde_json::json!({"ok": false, "code": "ara2_note_segments_failed", "message": error}).to_string(),
        }
    }

    /// Replays the bound document's ARA2 note segments back into the
    /// region's VariAudio store as one undo step: each segment's pitch
    /// becomes its detected pitch (offset zeroed) and its formant ratio
    /// becomes the formant offset. Anchors do not survive replay (the
    /// ARA contract carries segment-level pitch/formant only).
    pub fn ara2_apply_region_pitch_segments_json(
        &self,
        track_id: u32,
        region_id: u32,
    ) -> String {
        if track_id == 0 || region_id == 0 {
            return serde_json::json!({"ok": false, "code": "invalid_ara2_audio_request"}).to_string();
        }
        let Some(engine) = self.engine_opt() else {
            return serde_json::json!({"ok": false, "code": "engine_unavailable"}).to_string();
        };
        let snapshot = match self.ara2_protocol.lock() {
            Ok(endpoint) => endpoint.snapshot(),
            Err(_) => {
                return serde_json::json!({"ok": false, "code": "ara2_state_unavailable"}).to_string();
            }
        };
        let Some(document) = snapshot else {
            return serde_json::json!({"ok": false, "code": "ara2_document_unbound"}).to_string();
        };
        let expected_region = format!("track:{track_id}:region:{region_id}");
        if document.region_id != expected_region {
            return serde_json::json!({"ok": false, "code": "ara2_document_mismatch"}).to_string();
        }
        let source_rate = engine.get_region_sample_rate(track_id, region_id);
        if !ara2_source_rate_supported(source_rate) {
            return serde_json::json!({"ok": false, "code": "ara2_source_unavailable"}).to_string();
        }
        let mut segments: Vec<crate::ffi::NativeNoteSegment> = Vec::new();
        for segment in &document.note_segments {
            if segment.formant <= 0.0 || !segment.formant.is_finite() || !segment.pitch.is_finite() {
                continue;
            }
            let formant_offset = (1200.0 * f64::from(segment.formant).log2())
                .clamp(-crate::dsp_limits::MAX_FORMANT_CENTS, crate::dsp_limits::MAX_FORMANT_CENTS);
            segments.push(crate::ffi::NativeNoteSegment {
                startSeconds: segment.start_sample as f64 / source_rate,
                endSeconds: segment.end_sample as f64 / source_rate,
                detectedPitchCents: f64::from(segment.pitch) * 100.0,
                pitchOffsetCents: 0.0,
                formantOffsetCents: formant_offset,
                anchors: Vec::new(),
            });
        }
        let count = segments.len();
        if engine.replace_region_audio_note_segments_edit(track_id, region_id, &segments) {
            serde_json::json!({
                "ok": true,
                "operation": "ara2_apply_region_pitch_segments",
                "track_id": track_id,
                "region_id": region_id,
                "segments": count,
            }).to_string()
        } else {
            serde_json::json!({"ok": false, "code": "ara2_note_segments_failed"}).to_string()
        }
    }

    pub fn ara2_document_snapshot_json(&self) -> String {
        match self.ara2_protocol.lock() {
            Ok(endpoint) => serde_json::json!({"ok": true, "document": endpoint.snapshot()}).to_string(),
            Err(_) => serde_json::json!({"ok": false, "code": "ara2_state_unavailable"}).to_string(),
        }
    }

}
