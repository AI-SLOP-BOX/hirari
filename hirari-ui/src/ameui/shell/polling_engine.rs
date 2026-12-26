//! Engine-bound shell methods for the AmeUI app, split out of ameui/mod.rs.
use crate::ameui::*;
use crate::ui_shared::arrange_model::try_parse_comping_takes;

impl HirariAmeApp {
    /// Follow-playhead auto-scroll: while playing (and enabled on the
    /// ARRANGE page), keep the playhead inside the visible timeline
    /// window, advancing the scroll when it crosses the right 90% band
    /// (or sits behind the left edge) with a clamped 15% lead-in.
    pub(in crate::ameui) fn auto_scroll_playhead(&self, playhead: f64) {
        if !self.arrange_auto_scroll.get() || self.workspace_screen.get() != "ARRANGE" {
            return;
        }
        let geometry = self.arrange_geometry;
        let total_width = self.arrange_bounds.2;
        if geometry.px_per_beat <= 0.0 || total_width <= geometry.header_width + 1.0 {
            return;
        }
        let visible = f64::from((total_width - geometry.header_width) / geometry.px_per_beat);
        if !visible.is_finite() || visible <= 0.0 {
            return;
        }
        let scroll = f64::from(self.arrange_scroll_beats.get());
        if !(playhead > scroll + visible * 0.9 || playhead < scroll) {
            return;
        }
        let target = (playhead - visible * 0.15).max(0.0);
        let timeline_end = f64::from(self.timeline_end_beats.get().max(1.0));
        let max_scroll = (timeline_end - visible).max(0.0);
        let clamped = target.clamp(0.0, max_scroll);
        if (clamped - scroll).abs() > 0.001 {
            self.arrange_scroll_beats.set(clamped as f32);
        }
    }

    /// Poll-driven ARA harvest (batch 466): asks the core to
    /// harvest+apply the bound session's latest plug-in analysis.
    /// The core dedups unchanged snapshots (no undo entry, no
    /// status churn), so this is cheap steady-state; a genuinely
    /// new analysis (plug-in model change) applies once and
    /// reports here. Unbound/inactive sessions are silent.
    fn poll_ara_harvest(&self, core: &hirari_core_bridge::HirariCore) {
        let response = core.ara2_harvest_bound_session_json();
        let value: serde_json::Value = serde_json::from_str(&response).unwrap_or_default();
        let applied = value.get("ok") == Some(&serde_json::Value::Bool(true))
            && value.get("unchanged") != Some(&serde_json::Value::Bool(true));
        if applied {
            if let Some(count) = value.get("segments").and_then(serde_json::Value::as_u64) {
                self.status
                    .set(format!("ARA HARVEST APPLIED: {count} SEGMENTS"));
            }
            // Batch 480: keep the persisted archive in step with
            // newly applied analysis (best-effort; the harvest
            // status above already reported the apply).
            let _ = core.ara2_store_bound_session_archive_json();
        }
    }

    /// Batch 491: harvests the finished core archive worker and
    /// reports exactly what the synchronous archive reported.
    fn poll_project_archive_harvest(&self, core: &hirari_core_bridge::HirariCore) {
        let Some(result) = core.poll_project_archive() else {
            return;
        };
        let Some(request) = self.archive_request.get() else {
            return;
        };
        self.archive_request.set(None);
        match result {
            Ok(count) => {
                self.status.set(format!(
                    "PROJECT ARCHIVED: {count} file(s) in {}",
                    request.dir_display
                ));
                self.set_transport_feedback(format!(
                    "Archived {count} file(s) to {}",
                    request.dir_display
                ));
            }
            Err(error) => {
                self.status.set("ARCHIVE FAILED".to_owned());
                self.set_transport_feedback(format!(
                    "Project archive failed for {}: {error}",
                    request.dir_display
                ));
            }
        }
    }

    /// Batch 492: harvests the finished core export worker and
    /// reports exactly what the synchronous export reported.
    fn poll_project_export_harvest(&self, core: &hirari_core_bridge::HirariCore) {
        let Some(result) = core.poll_project_export() else {
            return;
        };
        let Some(request) = self.pending_export.get() else {
            return;
        };
        self.pending_export.set(None);
        match result {
            Ok(count) => self.set_transport_feedback(format!(
                "Exported {count} notes to {}",
                request.path_display
            )),
            Err(error) => self.set_transport_feedback(format!(
                "{} export failed for {}: {error}",
                request.kind_label, request.path_display
            )),
        }
    }

    /// Batch 493: harvests the finished core import worker and
    /// reports its diagnostic exactly like the synchronous drain.
    fn poll_project_import_harvest(&self, core: &hirari_core_bridge::HirariCore) {
        let Some(result) = core.poll_project_import() else {
            return;
        };
        let Some(kind_label) = self.note_import_request.get() else {
            return;
        };
        self.note_import_request.set(None);
        match result {
            Ok(diagnostic) => self.report_note_import_result(core, &diagnostic, kind_label),
            Err(error) => {
                self.set_transport_feedback(format!("{kind_label} import failed: {error}"))
            }
        }
    }

    pub(in crate::ameui) fn poll_engine(&mut self) {
        let Some(core) = self.core.clone() else {
            return;
        };
        // The recovery/crash notice is UI-state only: surface it even
        // while a load, backup restore, or freeze owns the poll's
        // early returns below (the timed autosave stays after them).
        self.poll_recovery_notice();
        // Batch 490: harvest the async project save before the
        // load poll (a save and a load never run concurrently).
        self.poll_project_save_harvest(&core);
        self.poll_project_archive_harvest(&core);
        self.poll_project_export_harvest(&core);
        self.poll_project_import_harvest(&core);
        if self.poll_project_load(&core) {
            return;
        }
        if self.poll_backup_restore(&core) {
            return;
        }
        if self.poll_freeze(&core) {
            return;
        }
        if core.take_freeze_history_rejection() {
            self.set_transport_feedback(
                "Could not restore track freeze. Check the cache file and sample rate.".to_owned(),
            );
        }
        self.poll_transport_recording(&core);
        // External-sync chase: applies the host follower's locked
        // position onto the playhead (no-op unless the follower is
        // enabled, running, and locked; see
        // `apply_host_external_sync_poll`). Runs after the recording
        // transport poll so queued user transport commands settle
        // first, and before the playing/playhead mirrors below read
        // this tick's chased position.
        core.apply_host_external_sync_poll();
        self.poll_render();
        self.poll_moufu();
        self.publish_ara_editor_parent(&core);
        // Content scale republishes only on window scale change
        // (the publisher dedups against its last published value).
        self.publish_ara_editor_content_scale(&core);
        self.poll_autosave(&core);
        self.poll_track_stacks();
        if self.show_midi.get() {
            self.poll_midi_learn(&core);
        } else if self.midi_input_started {
            self.stop_midi_learn(&core);
            self.midi_status.set("MIDI INPUT OFF".to_owned());
        }
        // Round-17 P1-3: the comping snapshot used to be generated and
        // parsed twice (takes + crossfade) on EVERY tick. It now rides
        // the 10-tick block below beside the gated arrange refresh.
        for outcome in drain_dialog_outcomes(&self.pending_video_load) {
            match dialog_picked_path(outcome) {
                Ok(Some(path)) => {
                    // Round-15 P3-14: remember the pick as the placeable
                    // asset even when the preview decoder rejects it
                    // (no decoder on Linux), so PLACE AT PLAYHEAD can
                    // use it. This drain is the only site that knows
                    // the picked path.
                    self.video_asset
                        .set(Some(path.to_string_lossy().into_owned()));
                    if core.load_video(&path.to_string_lossy()) {
                        self.status.set(format!(
                            "VIDEO LOADED: {}",
                            std::path::Path::new(&path)
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.to_string_lossy().into_owned())
                        ));
                    } else {
                        self.status.set("VIDEO LOAD FAILED".to_owned());
                    }
                }
                Ok(None) => {}
                Err(error) => self.status.set(format!("VIDEO LOAD FAILED: {error}")),
            }
        }
        // Library preview: poll_preview_audio_decode triggers the
        // engine one-shot when an async decode completes. Failures are
        // consumed exactly once, so surface them instead of dropping
        // them (the PLAY button only queued the decode).
        if let Err(error) = core.poll_preview_audio_decode() {
            self.status.set(format!("PREVIEW FAILED: {error}"));
        }
        self.poll_video();
        // Diagnostics counters accumulate from the engine every tick.
        self.watchdog_trips.set(
            self.watchdog_trips
                .get()
                .saturating_add(core.take_watchdog_trips()),
        );
        self.playing.set(core.is_playing());
        self.audio_ready.set(core.is_audio_device_ready());
        self.io_latency_ms
            .set((core.io_latency_seconds() * 1000.0) as f32);
        self.loop_enabled.set(core.is_loop_enabled());
        self.metronome_enabled.set(core.is_metronome_enabled());
        self.tempo.set(core.get_tempo());
        self.sample_rate.set(core.get_sample_rate());
        self.device_sample_rate
            .set(core.audio_device_sample_rate().unwrap_or(0.0));
        let playhead = core.samples_to_beats(core.get_playhead());
        self.playhead_beats.set(playhead);
        if self.playing.get() {
            self.auto_scroll_playhead(playhead);
        }

        self.mixer_peaks.set(core.get_mixer_levels_v());
        let loudness = core.get_master_loudness();
        self.integrated_lufs.set(loudness.integrated);
        self.true_peak_l.set(loudness.true_peak_l);
        self.true_peak_r.set(loudness.true_peak_r);
        // The core meter publishes true peaks as linear amplitude. Convert
        // only for the dBTP label; the meter fill itself remains 0..1 linear.
        let peak = loudness
            .true_peak_l
            .abs()
            .max(loudness.true_peak_r.abs())
            .clamp(0.0, 1.0);
        self.master_peak.set(peak);
        // Peak-hold envelopes over the real peaks (Cubase-style meter
        // behavior): hold the max for ~1.8s, then fall ~9.5 dB/s. The
        // envelope only remembers measured amplitudes; it never invents one.
        const HOLD_FRAMES: u32 = 54;
        const FALL_PER_FRAME: f32 = 0.30 * 0.033;
        let strip_count = self.mixer_peaks.get().len() / 2;
        let mut holds = self.mixer_peak_holds.get();
        let mut ages = self.mixer_peak_hold_ages.get();
        holds.resize(strip_count, 0.0);
        ages.resize(strip_count, HOLD_FRAMES);
        let peaks_now = self.mixer_peaks.get();
        for (strip, hold) in holds.iter_mut().enumerate() {
            let current = peaks_now
                .get(strip * 2)
                .copied()
                .unwrap_or(0.0)
                .max(peaks_now.get(strip * 2 + 1).copied().unwrap_or(0.0));
            let (updated, age) =
                update_peak_hold(*hold, ages[strip], current, HOLD_FRAMES, FALL_PER_FRAME);
            *hold = updated;
            ages[strip] = age;
        }
        self.mixer_peak_holds.set(holds);
        self.mixer_peak_hold_ages.set(ages);
        let master_peaks = [loudness.true_peak_l.abs(), loudness.true_peak_r.abs()];
        let mut master_holds = self.master_peak_holds.get();
        let mut master_ages = self.master_peak_hold_ages.get();
        master_holds.resize(2, 0.0);
        master_ages.resize(2, HOLD_FRAMES);
        for (channel, current) in master_peaks.iter().enumerate() {
            let current = current.clamp(0.0, 1.0);
            let (updated, age) = update_peak_hold(
                master_holds[channel],
                master_ages[channel],
                current,
                HOLD_FRAMES,
                FALL_PER_FRAME,
            );
            master_holds[channel] = updated;
            master_ages[channel] = age;
        }
        self.master_peak_holds.set(master_holds);
        self.master_peak_hold_ages.set(master_ages);
        self.master_gain.set(core.master_gain());
        self.plots.publish_meters(&[peak, peak]);
        let bands = core.get_fft_bands();
        if !bands.is_empty() {
            self.plots.publish_spectrum(&bands);
        }

        self.tick = self.tick.wrapping_add(1);
        if self.tick % 3 == 2 {
            self.poll_waveforms(&core);
        }
        // Refresh the more expensive full layout a few times per second.
        if self.tick % 10 == 1 {
            // Round-17 P1-3: the polled entry gates on the cheap
            // (layout, state) revision token and skips the five
            // whole-project JSON reads entirely when nothing changed;
            // post-action callers keep the forced
            // `refresh_arrange_state` above-board path.
            self.refresh_arrange_state_polled(&core);
            // Comping mirror on the same 10-tick cadence (was every
            // tick). Consumer trace: `comping_takes` and
            // `comp_crossfade` feed only the comping card (take list
            // and crossfade slider seed); the arrange canvas comp
            // lanes ride the tracks mirror via `attach_comp_takes` in
            // `try_read_arrangement`, and the card's segment rows are
            // parsed straight from the core at view-build time. The
            // arrange publish does not set these two states, so the
            // mirror poll stays — cadenced, not removed. On a tick
            // where the arrange gate opens, the snapshot is read
            // twice (once for the clip lanes, once here for the
            // card); on skipped ticks only this read runs.
            let snapshot = core.comping_snapshot_json();
            match try_parse_comping_takes(&snapshot) {
                Ok(takes) => {
                    self.clear_poll_mirror_error("comping takes");
                    self.comping_takes.set(takes);
                    if let Some(crossfade) = parse_comping_crossfade(&snapshot) {
                        self.comp_crossfade.set(crossfade);
                    }
                }
                Err(err) => {
                    self.note_poll_mirror_error("comping takes", err.to_string());
                }
            }
            // ARA auto-harvest on the same cadence (batch 466):
            // applies only when the plug-in published new analysis.
            self.poll_ara_harvest(&core);
            // Key-signature timeline mirror (batch 478): notation
            // spelling resolves per-onset from this table.
            match serde_json::from_str::<
                Vec<hirari_core_bridge::project_contracts::KeySignatureEventContract>,
            >(&core.key_signature_events_json())
            {
                Ok(events) => {
                    self.clear_poll_mirror_error("key signature events");
                    self.key_signature_events.set(events);
                }
                Err(err) => {
                    self.note_poll_mirror_error("key signature events", err.to_string());
                }
            }
            self.control_room_dim.set(core.control_room_dimmed());
            self.control_room_dim_db.set(core.control_room_dim_db());
            self.talkback_enabled
                .set(core.control_room_talkback_enabled());
            self.test_tone_enabled.set(core.is_test_tone_enabled());
            self.low_latency_mode.set(core.low_latency_mode());
            // Enumerated MIDI endpoints first (batch 423): the index
            // mirror below positions the engine source within the
            // CURRENT entry list built from this refresh. Enumeration
            // opens the host MIDI client (ALSA seq/CoreMIDI walk), so
            // it only runs while the AUDIO card can paint/press it
            // (batch 425 gate); other screens reuse the last mirror.
            let endpoints = if self.workspace_screen.get() == "AUDIO"
                || !self.ext_sync_endpoints_filled.get()
            {
                // (425 gate + 443 filled latch: enumerate on the
                // AUDIO card, and until the first enumeration has
                // run — an empty result fills the latch too, so the
                // bootstrap does not re-open the host client every
                // tick on device-less machines. The SRC cycler only
                // paints on AUDIO, so a stale mirror elsewhere is
                // harmless until the next visit.)
                let endpoints = parse_midi_input_endpoints(&core.list_midi_devices_json());
                self.ext_sync_midi_endpoints.set(endpoints.clone());
                self.ext_sync_endpoints_filled.set(true);
                endpoints
            } else {
                self.ext_sync_midi_endpoints.get()
            };
            match parse_external_sync_status(&core.external_sync_status_json()) {
                Some((protocol, source, enabled, readout)) => {
                    self.clear_poll_mirror_error("external sync status");
                    self.ext_sync_protocol.set(protocol);
                    if let Some(source) = source {
                        let entries = sync_source_entries(&endpoints);
                        if let Some(position) = entries.iter().position(|entry| *entry == source) {
                            self.ext_sync_source.set(position as u32);
                        }
                    }
                    self.ext_sync_enabled.set(enabled);
                    self.ext_sync_readout.set(readout);
                }
                None => {
                    // Keep the last good mirror (above), but surface the
                    // failure once per episode instead of silently
                    // painting stale sync state forever (round-35 P3).
                    // Today the status JSON is hardcoded ok:true with
                    // spellings the parser covers exhaustively, so this
                    // is defense-in-depth against future enum/shape drift.
                    self.note_poll_mirror_error(
                        "external sync status",
                        "status JSON unparseable".to_owned(),
                    );
                }
            }
            // VariAudio segments of the selected audio clip mirror here
            // so the AUDIO EDIT segment cycler reads state, not the engine.
            match self.selected_clip.get().filter(|(_, rid)| *rid > 0) {
                Some((tid, rid)) => {
                    let segments = core.region_audio_note_segments(tid, rid as u32);
                    let cursor = self
                        .variaudio_cursor
                        .get()
                        .min(segments.len().saturating_sub(1));
                    self.variaudio_cursor.set(cursor);
                    self.variaudio_segments.set(segments.clone());
                    let anchors = segments
                        .get(cursor)
                        .map(|segment| {
                            core.region_audio_note_segment_anchors(tid, rid as u32, segment.0)
                        })
                        .unwrap_or_default();
                    let anchor_cursor = self
                        .variaudio_anchor_cursor
                        .get()
                        .min(anchors.len().saturating_sub(1));
                    self.variaudio_anchor_cursor.set(anchor_cursor);
                    self.variaudio_anchors.set(anchors);
                }
                None => {
                    if !self.variaudio_segments.get().is_empty() {
                        self.variaudio_segments.set(Vec::new());
                        self.variaudio_cursor.set(0);
                        self.variaudio_anchors.set(Vec::new());
                        self.variaudio_anchor_cursor.set(0);
                    }
                }
            }
            self.refresh_backup_candidates(&core);
            match serde_json::from_str::<hirari_core_bridge::control_room::ControlRoomState>(
                &core.control_room_json(),
            ) {
                Ok(state) => {
                    self.clear_poll_mirror_error("control room");
                    self.control_room_speakers.set(state.monitor_outputs);
                    self.control_room_speaker_gains
                        .set(state.monitor_output_gains);
                    self.control_room_speaker_index
                        .set(state.active_output as u32);
                    self.control_room_cues.set(state.cues);
                    self.control_room_active_cue.set(state.active_cue);
                }
                Err(err) => {
                    self.note_poll_mirror_error("control room", err.to_string());
                }
            }
            let devices = parse_audio_devices(&core.list_audio_devices_json());
            self.device_count.set(devices.len() as u32);
            self.audio_devices.set(devices);
            match HirariAmeApp::try_parse_vca_groups(&core.get_vca_snapshot_json()) {
                Ok(groups) => {
                    self.clear_poll_mirror_error("vca groups");
                    self.vca_groups.set(groups);
                }
                Err(err) => {
                    self.note_poll_mirror_error("vca groups", err.to_string());
                }
            }
        }
        // Library imports complete asynchronously; same ticket poll.
        if self.show_sends.get() {
            match parse_audio_routes(&core.audio_routes_json()) {
                Ok(routes) => {
                    self.clear_poll_mirror_error("send routes");
                    let source_id = self
                        .tracks
                        .get()
                        .get(self.send_source.get() as usize)
                        .map(|t| t.id)
                        .unwrap_or(0);
                    let dest_id = self
                        .tracks
                        .get()
                        .iter()
                        .filter(|t| t.kind == "Bus" || t.kind == "Aux")
                        .nth(self.send_dest.get() as usize)
                        .map(|t| t.id)
                        .unwrap_or(0);
                    let route = routes.iter().find(|route| {
                        route
                            .get("send")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(false)
                            && route.get("source_id").and_then(serde_json::Value::as_u64)
                                == Some(u64::from(source_id))
                            && route
                                .get("destination_id")
                                .and_then(serde_json::Value::as_u64)
                                == Some(u64::from(dest_id))
                    });
                    if let Some(route) = route {
                        self.send_enabled.set(true);
                        if let Some(gain) = route.get("gain").and_then(serde_json::Value::as_f64) {
                            self.send_gain.set(gain.clamp(0.0, 1.0) as f32);
                        }
                        self.send_pre.set(
                            route
                                .get("pre_fader")
                                .and_then(serde_json::Value::as_bool)
                                .unwrap_or(false),
                        );
                    } else {
                        self.send_enabled.set(false);
                    }
                }
                Err(err) => {
                    self.note_poll_mirror_error("send routes", err);
                }
            }
        }
        if let Some(ticket) = self
            .library_ticket
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
        {
            if self.pending_import.is_none() {
                self.pending_import = Some(ticket);
            } else {
                // A second import cannot be staged while one is pending.
                // Finish it now and run the same success path as the polled
                // ticket; re-queue it while the engine is still processing so
                // the completion is not lost.
                match core.complete_region_import(ticket.0) {
                    0 => {
                        *self
                            .library_ticket
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner()) = Some(ticket);
                    }
                    1 => {
                        self.status.set(format!(
                            "IMPORTED: {}",
                            std::path::Path::new(&ticket.1)
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned())
                                .unwrap_or_else(|| ticket.1.clone())
                        ));
                        let report = self.status.clone();
                        engine_checked(
                            core.register_preview_audio(&ticket.1).is_ok(),
                            "Preview registration",
                            move |_| {
                                report
                                    .set(format!("{} · PREVIEW REGISTRATION FAILED", report.get()));
                            },
                        );
                        self.refresh_arrange_state(&core);
                    }
                    _ => self.status.set("IMPORT FAILED".to_owned()),
                }
            }
        }
        // Dropped-file imports complete asynchronously; poll the ticket
        // each tick like the import poller.
        if let Some((ticket, path, imported_track)) = self.pending_import.take() {
            match core.complete_region_import(ticket) {
                0 => self.pending_import = Some((ticket, path, imported_track)),
                1 => {
                    let imported_label = std::path::Path::new(&path)
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.clone());
                    self.status.set(format!("IMPORTED: {imported_label}"));
                    let report = self.status.clone();
                    engine_checked(
                        core.register_preview_audio(&path).is_ok(),
                        "Preview registration",
                        move |_| {
                            report.set(format!("{} · PREVIEW REGISTRATION FAILED", report.get()));
                        },
                    );
                    self.refresh_arrange_state(&core);
                }
                _ => self.status.set("IMPORT FAILED".to_owned()),
            }
        }
        // Ranged-marker export folder pick: render one WAV per ranged
        // cycle marker into the chosen directory (collision-safe names).
        for outcome in drain_dialog_outcomes(&self.pending_marker_export) {
            self.marker_export_dialog_open.set(false);
            match dialog_picked_path(outcome) {
                Ok(Some(directory)) => {
                    match crate::ameui::cards::export_ranged_markers_to_directory(&core, &directory)
                    {
                        Ok(count) => {
                            self.status.set(format!("EXPORTED {count} MARKER RANGE(S)"));
                            self.set_transport_feedback(format!(
                                "Exported {count} ranged marker(s) to {}",
                                directory.display()
                            ));
                        }
                        Err(message) => {
                            self.status.set("MARKER EXPORT FAILED".to_owned());
                            self.set_transport_feedback(message);
                        }
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    self.status.set(format!("MARKER EXPORT FAILED: {error}"));
                    self.set_transport_feedback(format!("Marker export failed: {error}"));
                }
            }
        }
        // Library folder scans run on a worker thread: indexing reads and
        // hashes every audio file, which would freeze the UI for a large
        // library. The poll only queues the request and applies the newest
        // completed index (a fast, lock-held-only-microseconds phase).
        for outcome in drain_dialog_outcomes(&self.pending_library) {
            match dialog_picked_path(outcome) {
                Ok(Some(path)) => {
                    self.status.set("LIBRARY SCANNING…".to_owned());
                    match core.queue_library_scan(&path.to_string_lossy()) {
                        Ok(_generation) => {}
                        Err(_) => self.status.set("LIBRARY SCAN FAILED".to_owned()),
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    self.status.set(format!("LIBRARY SCAN FAILED: {error}"));
                    self.set_transport_feedback(format!("Library scan failed: {error}"));
                }
            }
        }
        match core.apply_completed_library_scan() {
            Ok(Some(count)) => {
                self.library_assets
                    .set(parse_preview_catalog(&core.preview_audio_catalog_json()));
                self.status.set(format!("LIBRARY SCANNED: {} items", count));
            }
            Ok(None) => {}
            Err(error) => {
                self.status.set("LIBRARY SCAN FAILED".to_owned());
                self.set_transport_feedback(format!("Library scan failed: {error}"));
            }
        }
        // Preset dialog results (path + save flag + target) execute
        // here, each outcome paired with its launch-time intent.
        for (save, track_id, plugin_index, outcome) in
            drain_pending_preset_outcomes(&self.pending_preset)
        {
            match dialog_picked_path(outcome) {
                Ok(Some(path)) => {
                    // Round-10 R10: the launch-time intent may be
                    // stale by completion — the track may have been
                    // deleted (or its plugin chain shrunk) while the
                    // dialog was up. Verify against the tracks
                    // mirror before applying; a changed target
                    // rejects without touching the engine.
                    let track_changed = !self.tracks.get().iter().any(|track| {
                        track.id == track_id && (plugin_index as usize) < track.plugin_types.len()
                    });
                    if track_changed {
                        self.status.set("PRESET REJECTED: TRACK CHANGED".to_owned());
                    } else {
                        let accepted = if save {
                            core.save_plugin_preset(track_id, plugin_index, &path.to_string_lossy())
                        } else {
                            core.load_plugin_preset(track_id, plugin_index, &path.to_string_lossy())
                        };
                        self.status.set(if accepted {
                            format!(
                                "PRESET {}",
                                std::path::Path::new(&path)
                                    .file_name()
                                    .map(|name| name.to_string_lossy().into_owned())
                                    .unwrap_or_default()
                            )
                        } else {
                            "PRESET REJECTED".to_owned()
                        });
                    }
                }
                Ok(None) => {}
                Err(error) => self.status.set(format!("PRESET REJECTED: {error}")),
            }
        }
        self.poll_project_dialogs();
        // OpenUtau dialog picks resolve into the path states the card's
        // launch/import/tuning buttons read (captions as before).
        for outcome in drain_dialog_outcomes(&self.openutau_source) {
            match dialog_picked_path(outcome) {
                Ok(Some(path)) => {
                    let name = path
                        .file_name()
                        .map(|v| v.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    self.openutau_source_path.set(Some(path));
                    self.openutau_caption.set(format!("SCORE: {name}"));
                }
                Ok(None) => {}
                Err(error) => self
                    .openutau_caption
                    .set(format!("SCORE PICK FAILED: {error}")),
            }
        }
        for outcome in drain_dialog_outcomes(&self.openutau_render) {
            match dialog_picked_path(outcome) {
                Ok(Some(path)) => {
                    let name = path
                        .file_name()
                        .map(|v| v.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    self.openutau_render_path.set(Some(path));
                    self.openutau_caption.set(format!("RENDER: {name}"));
                }
                Ok(None) => {}
                Err(error) => self
                    .openutau_caption
                    .set(format!("RENDER PICK FAILED: {error}")),
            }
        }
        // OpenUtau import: source is the UST/USTX path, render is the
        // rendered stem; both are required by the engine's import path.
        // Like the MIDI/MusicXML import drains in `poll_project_dialogs`,
        // a locked arrange refuses the queued import at drain time and
        // consumes it: the import would add a vocal track + region, so
        // letting it through would bypass the lock the other imports
        // honour. The card caption the queue set ("VOCAL IMPORT QUEUED")
        // is corrected alongside the shared transport feedback.
        if let Some((source, render)) = self.pending_openutau.borrow_mut().take() {
            if self.arrange_locked.get() {
                self.openutau_caption.set("Arrange is locked".to_owned());
                self.set_transport_feedback("Arrange is locked".to_owned());
            } else {
                let diagnostic = core.openutau_import_diagnostic_json(
                    &source.to_string_lossy(),
                    &render.to_string_lossy(),
                );
                let ok = serde_json::from_str::<serde_json::Value>(&diagnostic)
                    .ok()
                    .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
                    == Some(true);
                if !ok {
                    self.openutau_caption
                        .set(format!("IMPORT REJECTED: {diagnostic}"));
                } else {
                    let track_id = core.add_track(4);
                    if track_id == 0 || !core.add_region(track_id, &render.to_string_lossy(), 0.0) {
                        self.openutau_caption.set(
                            "OPENUTAU IMPORT FAILED: COULD NOT CREATE VOCAL REGION".to_owned(),
                        );
                    } else {
                        self.openutau_caption.set(format!(
                            "VOCAL IMPORTED: {} · SOURCE KEPT: {}",
                            render
                                .file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or("render"),
                            source
                                .file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or("score"),
                        ));
                        let report = self.openutau_caption.clone();
                        engine_checked(
                            core.register_openutau_vocal(
                                &source.to_string_lossy(),
                                &render.to_string_lossy(),
                            )
                            .is_ok(),
                            "Preview registration",
                            move |_| {
                                report
                                    .set(format!("{} · PREVIEW REGISTRATION FAILED", report.get()));
                            },
                        );
                        self.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                    }
                }
            }
        }
        // MusicXML export: engine takes care of layout + instrument names.
        // Batch 492: both file exports run on the core export
        // worker; completion feedback lands at harvest time.
        for outcome in drain_dialog_outcomes(&self.pending_musicxml) {
            match dialog_picked_path(outcome) {
                Ok(Some(path)) => {
                    match core.start_project_export(
                        hirari_core_bridge::ProjectExportKind::MusicXml,
                        &path.to_string_lossy(),
                    ) {
                        Ok(()) => {
                            self.pending_export.set(Some(
                                crate::ameui::shell::close_guard::PendingExport {
                                    kind_label: "MusicXML",
                                    path_display: path.display().to_string(),
                                },
                            ));
                        }
                        Err(error) => self.set_transport_feedback(format!(
                            "MusicXML export failed for {}: {error}",
                            path.display()
                        )),
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    self.set_transport_feedback(format!("MusicXML export failed: {error}"))
                }
            }
        }
        // MIDI export dialog result: write the .mid through the engine.
        for outcome in drain_dialog_outcomes(&self.pending_midi) {
            match dialog_picked_path(outcome) {
                Ok(Some(path)) => {
                    match core.start_project_export(
                        hirari_core_bridge::ProjectExportKind::Midi,
                        &path.to_string_lossy(),
                    ) {
                        Ok(()) => {
                            self.pending_export.set(Some(
                                crate::ameui::shell::close_guard::PendingExport {
                                    kind_label: "MIDI",
                                    path_display: path.display().to_string(),
                                },
                            ));
                        }
                        Err(error) => self.set_transport_feedback(format!(
                            "MIDI export failed for {}: {error}",
                            path.display()
                        )),
                    }
                }
                Ok(None) => {}
                Err(error) => self.set_transport_feedback(format!("MIDI export failed: {error}")),
            }
        }
        // MIDI import dialog result: run the engine import into the
        // picked file's tracks. Skipped ENTIRELY while the save dialog
        // is open, like the project-dialog drains; on a pick the WHOLE
        // slot is consumed (round-10 R2 hygiene, as for open/save).
        if !self.save_dialog_open.get() {
            let mut imported = false;
            for (handle, outcomes) in drain_dialog_outcome_groups(&self.pending_midi_import) {
                if imported {
                    break;
                }
                for outcome in outcomes {
                    if imported {
                        break;
                    }
                    match dialog_picked_path(outcome) {
                        Ok(Some(path)) => {
                            discard_dialog_queue(&handle);
                            clear_dialog_slot(&self.pending_midi_import);
                            imported = true;
                            if self.arrange_locked.get() {
                                self.set_transport_feedback("Arrange is locked".to_owned());
                            } else {
                                // Batch 493: parse + publish run on
                                // the core import worker; the harvest
                                // below reports the diagnostic.
                                match core.start_project_import(
                                    hirari_core_bridge::ProjectImportKind::Midi,
                                    &path.to_string_lossy(),
                                ) {
                                    Ok(()) => self.note_import_request.set(Some("MIDI")),
                                    Err(error) => self.set_transport_feedback(format!(
                                        "MIDI import failed: {error}"
                                    )),
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            self.set_transport_feedback(format!("MIDI import failed: {error}"))
                        }
                    }
                }
            }
        }
        // MusicXML import dialog result: same shape as the MIDI import
        // drain above, through the score importer.
        if !self.save_dialog_open.get() {
            let mut imported = false;
            for (handle, outcomes) in drain_dialog_outcome_groups(&self.pending_musicxml_import) {
                if imported {
                    break;
                }
                for outcome in outcomes {
                    if imported {
                        break;
                    }
                    match dialog_picked_path(outcome) {
                        Ok(Some(path)) => {
                            discard_dialog_queue(&handle);
                            clear_dialog_slot(&self.pending_musicxml_import);
                            imported = true;
                            if self.arrange_locked.get() {
                                self.set_transport_feedback("Arrange is locked".to_owned());
                            } else {
                                match core.start_project_import(
                                    hirari_core_bridge::ProjectImportKind::MusicXml,
                                    &path.to_string_lossy(),
                                ) {
                                    Ok(()) => self.note_import_request.set(Some("MusicXML")),
                                    Err(error) => self.set_transport_feedback(format!(
                                        "MusicXML import failed: {error}"
                                    )),
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            self.set_transport_feedback(format!("MusicXML import failed: {error}"))
                        }
                    }
                }
            }
        }
        // REAPER migration import dialog result: run the core import
        // and publish the completion report overlay. Same guards and
        // whole-slot consumption as the MIDI/MusicXML drains above.
        if !self.save_dialog_open.get() {
            let mut imported = false;
            for (handle, outcomes) in drain_dialog_outcome_groups(&self.pending_daw_import) {
                if imported {
                    break;
                }
                for outcome in outcomes {
                    if imported {
                        break;
                    }
                    match dialog_picked_path(outcome) {
                        Ok(Some(path)) => {
                            discard_dialog_queue(&handle);
                            clear_dialog_slot(&self.pending_daw_import);
                            imported = true;
                            if self.arrange_locked.get() {
                                self.set_transport_feedback("Arrange is locked".to_owned());
                            } else {
                                let diagnostic = core
                                    .import_reaper_project_diagnostic_json(&path.to_string_lossy());
                                self.report_reaper_import_result(
                                    &core,
                                    &diagnostic,
                                    &path.to_string_lossy(),
                                );
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            self.set_transport_feedback(format!("REAPER import failed: {error}"))
                        }
                    }
                }
            }
        }
        // Export-queue execution dialog result: arm an async queue run
        // into the picked folder. The drive below starts the front job
        // on the render worker and returns immediately; each later job
        // starts from the settle path in `poll_render`, one job at a
        // time, so this poll never renders audio itself. (The sync
        // `execute_export_queue_json` remains the CLI caller's path.)
        for outcome in drain_dialog_outcomes(&self.pending_export_queue) {
            match dialog_picked_path(outcome) {
                Ok(Some(path)) => {
                    let total = parse_export_queue_snapshot(&core.export_queue_snapshot_json())
                        .map(|(count, _)| count as usize)
                        .unwrap_or(0);
                    if total == 0 {
                        let message =
                            format!("Export queue finished: 0 file(s) in {}", path.display());
                        self.render_caption.set(message.clone());
                        self.set_transport_feedback(message);
                    } else {
                        // Dropped (with the run it would orphan) while
                        // an earlier run's job is still in flight.
                        self.begin_export_queue_run(&core, path, total);
                    }
                }
                Ok(None) => {}
                Err(error) => self.set_transport_feedback(format!("Export queue failed: {error}")),
            }
        }
        // Archive destination pick: collect the project file and every
        // referenced media asset into the picked folder (sources are
        // never modified; the engine reports the collected file
        // count). Skipped ENTIRELY while the save dialog is open, like
        // the project-dialog drains: outcomes wait untouched in their
        // handles. On a pick the WHOLE slot is consumed (round-10 R2
        // hygiene, as for open/save): the rest of this handle's queue
        // is discarded and every later pending handle is cleared, so
        // no second pick can replay after the archive.
        if !self.save_dialog_open.get() {
            let mut archived = false;
            for (handle, outcomes) in drain_dialog_outcome_groups(&self.pending_archive) {
                if archived {
                    break;
                }
                for outcome in outcomes {
                    if archived {
                        break;
                    }
                    match dialog_picked_path(outcome) {
                        Ok(Some(path)) => {
                            discard_dialog_queue(&handle);
                            clear_dialog_slot(&self.pending_archive);
                            archived = true;
                            let project_path = self
                                .project_path
                                .borrow()
                                .clone()
                                .filter(|path| !path.trim().is_empty());
                            match project_path {
                                Some(project_path) => {
                                    // Batch 491: collection + copy run
                                    // on the core archive worker; the
                                    // harvest below reports the outcome.
                                    match core.start_archive_project(
                                        &project_path,
                                        &path.to_string_lossy(),
                                    ) {
                                        Ok(()) => {
                                            self.archive_request.set(Some(
                                                crate::ameui::shell::close_guard::ArchiveRequest {
                                                    dir_display: path.display().to_string(),
                                                },
                                            ));
                                            self.status.set("ARCHIVING PROJECT…".to_owned());
                                        }
                                        Err(error) => {
                                            // Checked failure feedback;
                                            // the project mirror (path,
                                            // dirty state) is untouched.
                                            self.status.set("ARCHIVE FAILED".to_owned());
                                            self.set_transport_feedback(format!(
                                                "Project archive failed for {}: {error}",
                                                path.display()
                                            ));
                                        }
                                    }
                                }
                                None => {
                                    self.status.set("ARCHIVE FAILED".to_owned());
                                    self.set_transport_feedback(
                                        "Project archive failed: save the project first".to_owned(),
                                    );
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            self.status.set("ARCHIVE FAILED".to_owned());
                            self.set_transport_feedback(format!("Project archive failed: {error}"));
                        }
                    }
                }
            }
        }
        // Save-as-Template dialog result: write a snapshot of the live
        // project to the picked path WITHOUT adopting it. Isolation
        // mechanism: the core autosave writer builds and publishes the
        // same project document as `save_project` but skips the
        // recording acknowledgement (a template snapshot is not the
        // project's durable save), and — unlike the UI `save_to_path`
        // wrapper behind Save/Save As — nothing here touches
        // `project_path`, the dirty baseline, or any pending project
        // transition. The template file is an independent snapshot;
        // the current project stays exactly as it was, dirty or
        // clean, and a failed write leaves it untouched. Skipped
        // ENTIRELY while the save dialog is open (outcomes wait
        // untouched in their handles), and a pick consumes the WHOLE
        // slot (round-10 R2 hygiene, as for open/save/archive):
        // the rest of this handle's queue is discarded and every
        // later pending handle is cleared, so no second pick can
        // replay. Overwrite confirmation is the OS dialog's; the
        // only fix-up is the `.hirari` extension the Save As drain
        // also applies to extensionless picks.
        if !self.save_dialog_open.get() {
            let mut saved_template = false;
            for (handle, outcomes) in drain_dialog_outcome_groups(&self.pending_template) {
                if saved_template {
                    break;
                }
                for outcome in outcomes {
                    if saved_template {
                        break;
                    }
                    match dialog_picked_path(outcome) {
                        Ok(Some(mut path)) => {
                            discard_dialog_queue(&handle);
                            clear_dialog_slot(&self.pending_template);
                            saved_template = true;
                            if path.extension().is_none() {
                                path.set_extension("hirari");
                            }
                            if core.save_project_autosave(&path.to_string_lossy()) {
                                self.status
                                    .set(format!("TEMPLATE SAVED: {}", path.display()));
                                self.set_transport_feedback(format!(
                                    "Template saved to {}",
                                    path.display()
                                ));
                            } else {
                                self.status.set("TEMPLATE SAVE FAILED".to_owned());
                                self.set_transport_feedback(format!(
                                    "Could not save template to {}",
                                    path.display()
                                ));
                            }
                        }
                        Ok(None) => {}
                        Err(error) => {
                            self.status.set("TEMPLATE SAVE FAILED".to_owned());
                            self.set_transport_feedback(format!("Template save failed: {error}"));
                        }
                    }
                }
            }
        }
        // Per-poll queue advance: starts the next job only when no
        // bounce is active (a settle in this poll's `poll_render`
        // already confirmed the finished job); otherwise a no-op.
        self.drive_export_queue(&core);
        // Export-queue snapshot mirror (count + last error readout).
        if self.tick % 10 == 1 {
            if let Some((count, readout)) =
                parse_export_queue_snapshot(&core.export_queue_snapshot_json())
            {
                self.export_queue_count.set(count);
                self.export_queue_readout.set(readout);
            }
        }
        self.poll_audio_export_dialog(&core);
        self.poll_recording_recovery(&core);
        self.refresh_canvas_scene_revisions();
    }

    /// Poll-time seen-snapshot consumption for `canvas_scene_revision`
    /// (#111): compares the live snapshot against the cells the old
    /// `&self` dirty query consumed, bumps the arrange/piano scene
    /// revisions on change, and only then records the seen state.
    /// Skipped (without consuming) while a project transition owns the
    /// engine, so the first post-load poll still bumps.
    ///
    /// Round 9 A3: the arrange move/slip drag previews are tracked
    /// here because their pointer handlers live in `canvas_impl`
    /// (outside this change's ownership) and cannot bump the revision
    /// cell directly; the poll cadence (30 Hz) is acceptable for a
    /// drag preview. The piano pointer, by contrast, bumps its
    /// revision directly in `on_piano_pointer` (A3-1).
    ///
    /// Round 10 extends the same treatment to the other arrange
    /// painter inputs (trim/marquee/auto-edit/arranger/warp drags,
    /// mixer peaks, playing) whose seen-state has no `dirty_*` cell;
    /// see `FreshDims`. The note/clip selections are XOR folds now
    /// (R11), so a middle-member swap bumps too.
    pub(in crate::ameui) fn refresh_canvas_scene_revisions(&mut self) {
        if self.project_transition_active() {
            return;
        }
        let selected_notes = self.selected_notes.get();
        let selected_clips = self.selected_clips.get();
        // Round-10 dims with no dedicated `dirty_*` cell (see
        // `FreshDims`): computed live here, seen-state kept beside
        // this snapshot in the thread-local side table.
        let fresh = FreshDims {
            trim: (
                self.trim_clip,
                self.trim_clip
                    .map(|_| beats_milli(self.trim_delta_beats))
                    .unwrap_or(0),
            ),
            marquee: self
                .arrange_marquee
                .map(|(x1, y1, x2, y2)| (px_milli(x1), px_milli(y1), px_milli(x2), px_milli(y2))),
            auto_edit: match &self.auto_edit {
                Some(edit) => (
                    edit.track_id,
                    edit.lane,
                    edit.point_index,
                    beats_milli(edit.delta_beats),
                    value_milli(edit.delta_value),
                ),
                None => (0, 0, None, 0, 0),
            },
            arranger_drag: match &self.arranger_lane_drag {
                Some(drag) => (
                    drag.edge,
                    beats_milli(drag.start_beat),
                    beats_milli(drag.end_beat),
                ),
                None => (0, 0, 0),
            },
            warp: match &self.warp_working {
                Some(drag) => (Some((drag.track_id, drag.clip_id)), drag.hitpoint_mode),
                None => (None, false),
            },
            move_destination: if self.move_clip.is_some() {
                self.move_destination
            } else {
                None
            },
            move_copy: self.move_clip.is_some() && self.move_copy,
            mixer_peaks: {
                let peaks = self.mixer_peaks.get();
                (
                    peaks
                        .iter()
                        .map(|level| (level * 1000.0).round() as i64)
                        .sum(),
                    peaks.len(),
                )
            },
            playing: self.playing.get(),
        };
        let seen_fresh = seen_fresh_dims(self);
        let current = SceneSnapshot {
            playhead: self.playhead_beats.get(),
            zoom: self.arrange_zoom.get(),
            scroll: self.arrange_scroll_beats.get(),
            selected: self.selected_clip.get(),
            piano: (self.piano_track.get(), self.dirty_piano.get().1),
            layout: self.dirty_layout.get(),
            drum_mode: self.drum_mode.get(),
            note_selection: (
                self.selected_note.get(),
                selected_notes.len(),
                // XOR fold of every selected index (round 10 R11):
                // a middle-member swap with the same len/first/last
                // still changes the fold.
                selected_notes
                    .iter()
                    .fold(0usize, |fold, index| fold ^ *index),
            ),
            cycle: (self.cycle_start_beats.get(), self.cycle_end_beats.get()),
            selected_clips: (selected_clips.len(), xor_fold_clips(&selected_clips)),
            move_drag: (
                self.move_clip,
                self.move_clip
                    .map(|_| beats_milli(self.move_delta_beats))
                    .unwrap_or(0),
                fresh.move_destination,
                fresh.move_copy,
            ),
            slip_drag: (
                self.slip_clip,
                self.slip_clip
                    .map(|_| beats_milli(self.slip_delta_beats))
                    .unwrap_or(0),
            ),
            piano_track: self.piano_track.get(),
            playing: fresh.playing,
            trim: fresh.trim,
            marquee: fresh.marquee,
            auto_edit: fresh.auto_edit,
            arranger_drag: fresh.arranger_drag,
            warp: fresh.warp,
            mixer_peaks: fresh.mixer_peaks,
        };
        let seen_note_selection = self.dirty_note_selection.get();
        let seen_selected_clips = self.dirty_selected_clips.get();
        let seen_move_drag = self.dirty_move_drag.get();
        let seen = SceneSnapshot {
            playhead: self.dirty_playhead.get(),
            zoom: self.dirty_zoom.get(),
            scroll: self.dirty_scroll.get(),
            selected: self.dirty_selected.get(),
            piano: self.dirty_piano.get(),
            layout: self.dirty_layout_seen.get(),
            drum_mode: self.dirty_drum_mode.get(),
            // The cell's last two slots now carry the round-10 XOR
            // fold (see the store below); slot three is the fold.
            note_selection: (
                seen_note_selection.0,
                seen_note_selection.1,
                seen_note_selection.2.unwrap_or(usize::MAX),
            ),
            cycle: self.dirty_cycle.get(),
            selected_clips: (
                seen_selected_clips.0,
                seen_selected_clips.1.unwrap_or(i32::MAX),
            ),
            move_drag: (
                seen_move_drag.0,
                seen_move_drag.1,
                seen_fresh.move_destination,
                seen_fresh.move_copy,
            ),
            slip_drag: self.dirty_slip_drag.get(),
            piano_track: self.dirty_piano.get().0,
            playing: seen_fresh.playing,
            trim: seen_fresh.trim,
            marquee: seen_fresh.marquee,
            auto_edit: seen_fresh.auto_edit,
            arranger_drag: seen_fresh.arranger_drag,
            warp: seen_fresh.warp,
            mixer_peaks: seen_fresh.mixer_peaks,
        };
        let (arrange_changed, piano_changed) = scene_revision_bumps(&seen, &current);
        if arrange_changed {
            self.arrange_scene_revision
                .set(self.arrange_scene_revision.get().wrapping_add(1));
        }
        if piano_changed {
            self.piano_scene_revision
                .set(self.piano_scene_revision.get().wrapping_add(1));
        }
        self.dirty_playhead.set(current.playhead);
        self.dirty_zoom.set(current.zoom);
        self.dirty_scroll.set(current.scroll);
        self.dirty_selected.set(current.selected);
        self.dirty_piano.set(current.piano);
        self.dirty_layout_seen.set(current.layout);
        self.dirty_drum_mode.set(current.drum_mode);
        self.dirty_note_selection.set((
            current.note_selection.0,
            current.note_selection.1,
            Some(current.note_selection.2),
            Some(current.note_selection.2),
        ));
        self.dirty_cycle.set(current.cycle);
        self.dirty_selected_clips
            .set((current.selected_clips.0, Some(current.selected_clips.1)));
        self.dirty_move_drag
            .set((current.move_drag.0, current.move_drag.1));
        self.dirty_slip_drag.set(current.slip_drag);
        store_seen_fresh_dims(self, &fresh);
    }
}

impl HirariAmeApp {
    /// One-time recovery/crash notice surfacing (UI-state only). Split
    /// from the timed autosave so `poll_engine` can run it before the
    /// load/backup/freeze early returns; the timed write itself stays
    /// behind those returns.
    fn poll_recovery_notice(&self) {
        if !self.recovery_seen.get() {
            if let Some(path) = self.recovery_notice.as_ref() {
                self.recovery_seen.set(true);
                self.status
                    .set(format!("AUTOSAVE RECOVERY AVAILABLE: {}", path.display()));
                log::warn!("recovery autosave surfaced to the UI: {}", path.display());
                // Opt-in for automation/dev runs: load the recovery
                // project immediately instead of waiting for the
                // Recover button (same transition the button starts).
                if std::env::var_os("HIRARI_AUTO_RECOVER").is_some() {
                    let path = path.clone();
                    self.request_project_transition(ProjectTransition::Recover(path));
                }
            } else if let Some(report) = self.crash_notice.as_ref() {
                self.recovery_seen.set(true);
                self.status
                    .set("LAST SESSION CRASHED — see the log directory".to_owned());
                log::warn!("crash report surfaced to the UI: {}", report.display());
            }
        }
    }

    /// Parses a VCA-group snapshot into the rack card's
    /// `(id, gain, member track ids)` tuples. An associated helper so
    /// the mixer-snapshot restore site (a closure without `&self`)
    /// can share the exact same fallible parse.
    pub(crate) fn try_parse_vca_groups(
        json: &str,
    ) -> Result<Vec<(u32, f32, Vec<u32>)>, serde_json::Error> {
        serde_json::from_str::<Vec<hirari_core_bridge::project_contracts::VcaGroupContract>>(json)
            .map(|groups| {
                groups
                    .into_iter()
                    .map(|group| (group.id, group.gain, group.track_ids))
                    .collect()
            })
    }
}

/// Whether a poll tick may attempt the timed autosave (round-15
/// P3-12): always false while the persisted interval is `0` (off),
/// otherwise true once `now` reaches the scheduled due instant.
/// Extracted as a pure function so the gating — including the
/// disabled case — is testable without an app or a clock race.
fn autosave_poll_due(interval_secs: u64, now: std::time::Instant, due: std::time::Instant) -> bool {
    interval_secs > 0 && now >= due
}

impl HirariAmeApp {
    /// Timed session autosave. The autosave targets a fixed file next
    /// to the crash/log directory, so after a crash the user has one
    /// known place to look and `diagnostics::rotate_previous_autosave`
    /// preserved the crashed session's copy on the next startup.
    /// The due instant only advances when a write is actually
    /// attempted; while an export is busy it is reset to now so the
    /// next tick retries instead of waiting a full interval.
    ///
    /// Round-15 P3-12: the interval is the persisted preference
    /// (`autosave_interval_secs`, mirrored into `autosave_interval`
    /// state at startup and by the settings card), replacing the
    /// hardcoded 300s. `0` disables the timed write entirely — no
    /// new autosave is produced, so edits made while disabled have
    /// no crash recovery (the card says so); an autosave file left
    /// by an earlier enabled session is still rotated/recovered at
    /// the next startup, untouched by this switch. A changed
    /// interval takes effect at the next scheduling point: the
    /// already-scheduled due instant stands, and the write after it
    /// schedules with the new interval (enabling from off writes on
    /// the next poll when dirty, since the due instant is past).
    fn poll_autosave(&self, core: &HirariCore) {
        let interval_secs = self.autosave_interval_secs.get();
        let now = std::time::Instant::now();
        if !autosave_poll_due(interval_secs, now, self.autosave_due.get()) {
            return;
        }
        if self.audio_export_busy() {
            self.autosave_due.set(now);
            return;
        }
        if self.project_dirty() {
            self.autosave_due
                .set(now + std::time::Duration::from_secs(interval_secs));
            self.write_autosave(core, &crate::diagnostics::autosave_path());
        }
    }
}

/// Live inputs the arrange/piano canvas scenes are drawn from, as
/// compared against the last seen snapshot (the old dirty-query cells).
/// The round-9 A3 fields are cheap tuples: the note selection is the
/// primary index plus the extras' len/XOR-fold, the multi-clip
/// selection is len + XOR-folded member ids, and each drag preview is
/// the dragged clip plus its beat delta rounded to 1e-3 (zeroed while
/// inactive, so a stale delta alone never bumps). Round 10 adds the
/// remaining arrange painter inputs in the same milli style: trim
/// drag, marquee rect (px * 1e3), automation edit, arranger-lane
/// drag, warp presence/mode, mixer-peak sum, piano track and the
/// playing flag.
#[derive(Clone)]
struct SceneSnapshot {
    playhead: f64,
    zoom: f32,
    scroll: f32,
    selected: Option<(u32, i32)>,
    piano: (u32, u64),
    layout: u64,
    drum_mode: bool,
    note_selection: (Option<usize>, usize, usize),
    cycle: (f32, f32),
    selected_clips: (usize, i32),
    move_drag: (Option<(u32, i32)>, i32, Option<u32>, bool),
    slip_drag: (Option<(u32, i32)>, i32),
    piano_track: u32,
    playing: bool,
    trim: (Option<(u32, i32)>, i32),
    marquee: Option<(i32, i32, i32, i32)>,
    auto_edit: (u32, u32, Option<usize>, i32, i32),
    arranger_drag: (u8, i32, i32),
    warp: (Option<(u32, i32)>, bool),
    mixer_peaks: (i64, usize),
}

/// Round-10 seen state for the dims that have no dedicated `dirty_*`
/// cell in `mod.rs` (the struct definition sits outside this change's
/// ownership): trim/marquee/auto-edit/arranger/warp drags, the move
/// destination/copy folded into `move_drag`, mixer peaks and
/// `playing`. Kept in a thread-local side table keyed by the app's
/// address and validated against its scene revisions (a reused
/// address starts at revision 0, below any stored post-poll pair, so
/// it reads as the sentinel and bumps on its first poll).
#[derive(Clone)]
struct FreshDims {
    trim: (Option<(u32, i32)>, i32),
    marquee: Option<(i32, i32, i32, i32)>,
    auto_edit: (u32, u32, Option<usize>, i32, i32),
    arranger_drag: (u8, i32, i32),
    warp: (Option<(u32, i32)>, bool),
    move_destination: Option<u32>,
    move_copy: bool,
    mixer_peaks: (i64, usize),
    playing: bool,
}

impl FreshDims {
    fn sentinel() -> Self {
        Self {
            trim: (Some((u32::MAX, i32::MAX)), i32::MAX),
            marquee: Some((i32::MAX, i32::MAX, i32::MAX, i32::MAX)),
            auto_edit: (u32::MAX, u32::MAX, Some(usize::MAX), i32::MAX, i32::MAX),
            arranger_drag: (u8::MAX, i32::MAX, i32::MAX),
            warp: (Some((u32::MAX, i32::MAX)), false),
            move_destination: Some(u32::MAX),
            move_copy: true,
            mixer_peaks: (i64::MAX, usize::MAX),
            playing: true,
        }
    }
}

thread_local! {
    static SCENE_SEEN_FRESH: std::cell::RefCell<
        std::collections::HashMap<usize, (u64, u64, FreshDims)>,
    > = std::cell::RefCell::new(std::collections::HashMap::new());
}

fn seen_fresh_dims(app: &HirariAmeApp) -> FreshDims {
    let key = app as *const HirariAmeApp as usize;
    SCENE_SEEN_FRESH.with(|cell| {
        let seen = cell.borrow();
        match seen.get(&key) {
            Some((arrange, piano, dims))
                if *arrange <= app.arrange_scene_revision.get()
                    && *piano <= app.piano_scene_revision.get() =>
            {
                dims.clone()
            }
            _ => FreshDims::sentinel(),
        }
    })
}

fn store_seen_fresh_dims(app: &HirariAmeApp, dims: &FreshDims) {
    let key = app as *const HirariAmeApp as usize;
    SCENE_SEEN_FRESH.with(|cell| {
        cell.borrow_mut().insert(
            key,
            (
                app.arrange_scene_revision.get(),
                app.piano_scene_revision.get(),
                dims.clone(),
            ),
        );
    });
}

/// Beat delta at 1e-3 resolution for drag-preview comparison.
fn beats_milli(beats: f32) -> i32 {
    (beats * 1000.0).round() as i32
}

/// Pixel coordinate at 1e-3 resolution for marquee comparison.
fn px_milli(px: f64) -> i32 {
    (px * 1000.0).round() as i32
}

/// Automation value delta at 1e-3 resolution for edit comparison.
fn value_milli(value: f32) -> i32 {
    (value * 1000.0).round() as i32
}

/// XOR fold of multi-selected clip ids (round 10 R11): the track id
/// rides in the high bits so the same clip id on another track still
/// folds differently, and a middle-member swap changes the fold even
/// when len and endpoints are unchanged.
fn xor_fold_clips(clips: &[(u32, i32)]) -> i32 {
    clips.iter().fold(0, |fold, &(track_id, clip_id)| {
        fold ^ clip_id ^ (track_id as i32).rotate_left(16)
    })
}

/// Which scene revisions must bump moving from `seen` to `current`. The
/// arrange scene depends on playhead/zoom/scroll/selection/layout plus
/// (round 9 A3) the cycle range, the multi-clip selection and the
/// move/slip drag previews, and (round 10) the trim/marquee/
/// auto-edit/arranger/warp drag previews, the move destination/copy
/// folded into `move_drag`, the mixer-peak sum (so the stopped meter
/// decay keeps bumping until it reaches zero), the piano track and
/// the playing flag; the piano scene (and notation, which shares its
/// revision cell even though it draws no playhead) on
/// playhead/track/note-counter/layout plus drum mode and the note
/// selection — layout included because notes are republished with
/// arrangement refreshes.
fn scene_revision_bumps(seen: &SceneSnapshot, current: &SceneSnapshot) -> (bool, bool) {
    let layout_changed = seen.layout != current.layout;
    let arrange_changed = seen.playhead != current.playhead
        || seen.zoom != current.zoom
        || seen.scroll != current.scroll
        || seen.selected != current.selected
        || seen.cycle != current.cycle
        || seen.selected_clips != current.selected_clips
        || seen.move_drag != current.move_drag
        || seen.slip_drag != current.slip_drag
        || seen.piano_track != current.piano_track
        || seen.playing != current.playing
        || seen.trim != current.trim
        || seen.marquee != current.marquee
        || seen.auto_edit != current.auto_edit
        || seen.arranger_drag != current.arranger_drag
        || seen.warp != current.warp
        || seen.mixer_peaks != current.mixer_peaks
        || layout_changed;
    let piano_changed = seen.playhead != current.playhead
        || seen.piano != current.piano
        || seen.drum_mode != current.drum_mode
        || seen.note_selection != current.note_selection
        || layout_changed;
    (arrange_changed, piano_changed)
}

/// One step of the Cubase-style peak-hold envelope: a new peak snaps the
/// hold and restarts its age; after `hold_frames` of quiet the hold falls
/// by `fall_per_frame` but never below the current level.
fn update_peak_hold(
    hold: f32,
    age: u32,
    current: f32,
    hold_frames: u32,
    fall_per_frame: f32,
) -> (f32, u32) {
    if current >= hold {
        (current, 0)
    } else {
        let age = age.saturating_add(1);
        let hold = if age >= hold_frames {
            (hold - fall_per_frame).max(current)
        } else {
            hold
        };
        (hold, age)
    }
}

/// Parses `audio_routes_json` into the route list the SENDS card
/// mirrors. A malformed payload or a non-array top level is an error
/// so the caller keeps its last good send state.
fn parse_audio_routes(json: &str) -> Result<Vec<serde_json::Value>, String> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|err| err.to_string())?;
    match value {
        serde_json::Value::Array(routes) => Ok(routes),
        _ => Err("audio routes payload is not an array".to_owned()),
    }
}

/// Parses `export_queue_snapshot_json` into the EXPORT card's queue
/// count plus readout line.
fn parse_export_queue_snapshot(json: &str) -> Option<(u32, String)> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value["ok"].as_bool() != Some(true) {
        return None;
    }
    let count = value["jobs"].as_array()?.len() as u32;
    let mut readout = format!("QUEUE · {count} JOB{}", if count == 1 { "" } else { "S" });
    if let Some(error) = value["last_error"].as_str() {
        readout.push_str(&format!(" · {error}"));
    }
    Some((count, readout))
}

impl HirariAmeApp {
    /// SRC-button paint label derived from the mirrored readout, not
    /// solely from the cycler index state. The index state only ever
    /// holds on-table positions: an off-table stored source (e.g.
    /// `MidiPort(99)` restored at startup) leaves it at its previous
    /// value, which would paint a stale table label such as INTERNAL.
    /// The readout carries the engine's raw source name as its second
    /// ` · `-separated segment, so an off-table source paints its raw
    /// label (`MIDI 99` / `AUDIO 3` / `NET 1234`) here; on-table
    /// sources (and the pre-first-poll default readout, which has no
    /// source segment) fall back to the table label for the index.
    pub(in crate::ameui) fn ext_sync_source_paint_label(
        readout: &str,
        endpoints: &[(u32, String)],
    ) -> String {
        let segment = readout.split(" · ").nth(1);
        if let Some(name) = segment {
            // Enumerated endpoint: paint its real device name.
            if let Some(hirari_core_bridge::sync_transport::SyncSource::MidiPort(id)) =
                parse_ext_sync_source(name)
            {
                if let Some((_, label)) = endpoints.iter().find(|(eid, _)| *eid == id) {
                    return label.clone();
                }
            }
            if let Some(label) = ext_sync_source_off_table_label(name) {
                return label;
            }
            if name == "Internal" {
                return "INTERNAL".to_owned();
            }
        }
        "INTERNAL".to_owned()
    }

    /// The engine's external-sync truth `(protocol index, source,
    /// enabled)` re-read right now from `external_sync_status_json`.
    /// Press handlers that change only OTHER fields (protocol, FPS,
    /// enable) rebuild their candidate from this instead of the
    /// painted cycler indexes, so an off-table source survives those
    /// presses in the engine and the settings file instead of being
    /// silently overwritten by the stale painted index.
    pub(in crate::ameui) fn engine_ext_sync_state(
        core: &HirariCore,
    ) -> Option<(u32, hirari_core_bridge::sync_transport::SyncSource, bool)> {
        parse_ext_sync_engine_state(&core.external_sync_status_json())
    }
}

/// Parses `external_sync_status_json` into the AUDIO card's cycler
/// indexes plus a readout line. Unknown (off-table) sources keep the
/// current cycler position (`None`) while still updating
/// protocol/enabled/readout; the readout's raw source segment is the
/// paint/press truth for those sources (see
/// `HirariAmeApp::ext_sync_source_paint_label` and
/// `HirariAmeApp::engine_ext_sync_state`).
fn parse_external_sync_status(
    json: &str,
) -> Option<(
    u32,
    Option<hirari_core_bridge::sync_transport::SyncSource>,
    bool,
    String,
)> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value["ok"].as_bool() != Some(true) {
        return None;
    }
    let protocol = match value["protocol"].as_str()? {
        "MidiClock" => 0,
        "Mtc" => 1,
        "Ltc" => 2,
        _ => return None,
    };
    let source_name = value["source"].as_str().unwrap_or_default();
    let enabled = value["enabled"].as_bool().unwrap_or(false);
    let running = value["running"].as_bool().unwrap_or(false);
    let beat = value["beat"].as_f64().unwrap_or(0.0);
    let mut readout = format!(
        "{} · {} · {} · beat {:.1}",
        EXT_SYNC_PROTOCOLS[protocol as usize].1,
        source_name,
        if running {
            "RUNNING"
        } else if enabled {
            "ARMED"
        } else {
            "OFF"
        },
        beat,
    );
    if let Some(timecode) = value["timecode"].as_object() {
        readout.push_str(&format!(
            " · {:02}:{:02}:{:02}:{:02}",
            timecode["hours"].as_u64().unwrap_or(0),
            timecode["minutes"].as_u64().unwrap_or(0),
            timecode["seconds"].as_u64().unwrap_or(0),
            timecode["frames"].as_u64().unwrap_or(0),
        ));
    }
    Some((
        protocol,
        parse_ext_sync_source(source_name),
        enabled,
        readout,
    ))
}

/// The AUDIO card's sync-source entry list (batch 423, trimmed in
/// 425): Internal, then one `MidiPort(unique_id)` per enumerated
/// MIDI input endpoint (in enumeration order). The legacy logical
/// AudioDevice/Network slots were removed from the cycler: no
/// ingestion path feeds audio/network-domain clocks (the follower
/// accepts every tag for those sources, so selecting one was a
/// dead label). Stored AudioDevice/Network settings still load,
/// paint raw, and are preserved by non-source presses (batch 383
/// machinery); they simply cannot be re-selected here until a real
/// ingestion path exists. Single builder shared by the poll mirror
/// (index derivation), the paint label, and every press handler so
/// indices can never drift between them.
pub(in crate::ameui) fn sync_source_entries(
    endpoints: &[(u32, String)],
) -> Vec<hirari_core_bridge::sync_transport::SyncSource> {
    use hirari_core_bridge::sync_transport::SyncSource;
    let mut entries = vec![SyncSource::Internal];
    entries.extend(endpoints.iter().map(|(id, _)| SyncSource::MidiPort(*id)));
    entries
}

/// Parses `list_midi_devices_json` into `(unique_id, name)` input
/// endpoints (batch 423): ids embed the host unique id as
/// `{prefix}:{unique_id}:input` on both platforms (CoreMIDI unique
/// id / ALSA `(client << 8) | port` — the exact u32 space the sync
/// follower's port filter compares against). Direction-filtered to
/// inputs, first occurrence per id wins (duplex ports list once per
/// direction).
pub(in crate::ameui) fn parse_midi_input_endpoints(json: &str) -> Vec<(u32, String)> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    let mut out: Vec<(u32, String)> = Vec::new();
    for item in items {
        if item["direction"].as_str() != Some("input") {
            continue;
        }
        let Some(unique_id) = item["id"]
            .as_str()
            .and_then(|id| id.split(':').nth(1))
            .and_then(|raw| raw.parse::<u32>().ok())
        else {
            continue;
        };
        if out.iter().any(|(existing, _)| *existing == unique_id) {
            continue;
        }
        let name = item["name"].as_str().unwrap_or("MIDI device").to_owned();
        out.push((unique_id, name));
    }
    out
}

/// Parses an engine sync-source debug name (`Internal`,
/// `MidiPort(n)`, `AudioDevice(n)`, `Network(port)` — the
/// `format!("{:?}", source)` spelling in `external_sync_status_json`)
/// back into its `SyncSource` value, on- or off-table alike.
fn parse_ext_sync_source(name: &str) -> Option<hirari_core_bridge::sync_transport::SyncSource> {
    use hirari_core_bridge::sync_transport::SyncSource;
    if name == "Internal" {
        Some(SyncSource::Internal)
    } else if let Some(id) = name
        .strip_prefix("MidiPort(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        id.parse().ok().map(SyncSource::MidiPort)
    } else if let Some(id) = name
        .strip_prefix("AudioDevice(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        id.parse().ok().map(SyncSource::AudioDevice)
    } else if let Some(id) = name
        .strip_prefix("Network(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        id.parse().ok().map(SyncSource::Network)
    } else {
        None
    }
}

/// The raw button label for an off-table engine source name
/// (`MidiPort(99)` → `MIDI 99`, `AudioDevice(3)` → `AUDIO 3`,
/// `Network(1234)` → `NET 1234`), or `None` for on-table and
/// unparseable names (those paint from the cycler table).
fn ext_sync_source_off_table_label(name: &str) -> Option<String> {
    use hirari_core_bridge::sync_transport::SyncSource;
    match parse_ext_sync_source(name)? {
        SyncSource::MidiPort(id) => Some(format!("MIDI {id}")),
        SyncSource::AudioDevice(id) => Some(format!("AUDIO {id}")),
        SyncSource::Network(port) => Some(format!("NET {port}")),
        SyncSource::Internal => None,
    }
}

/// Parses `external_sync_status_json` into the engine truth
/// `(protocol index, source value, enabled)`, preserving off-table
/// source values the cycler index parse above cannot represent.
fn parse_ext_sync_engine_state(
    json: &str,
) -> Option<(u32, hirari_core_bridge::sync_transport::SyncSource, bool)> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if value["ok"].as_bool() != Some(true) {
        return None;
    }
    let protocol = match value["protocol"].as_str()? {
        "MidiClock" => 0,
        "Mtc" => 1,
        "Ltc" => 2,
        _ => return None,
    };
    let source = parse_ext_sync_source(value["source"].as_str()?)?;
    let enabled = value["enabled"].as_bool().unwrap_or(false);
    Some((protocol, source, enabled))
}

#[cfg(test)]
mod peak_hold_tests {
    use super::{update_peak_hold, HOLD_TEST_FALL, HOLD_TEST_FRAMES};

    #[test]
    fn hold_snaps_to_new_peaks_and_restarts_its_age() {
        let (hold, age) = update_peak_hold(0.2, 40, 0.8, HOLD_TEST_FRAMES, HOLD_TEST_FALL);
        assert_eq!(hold, 0.8);
        assert_eq!(age, 0);
    }

    #[test]
    fn hold_stays_for_the_hold_window_then_falls() {
        let (hold, age) = update_peak_hold(0.5, 0, 0.1, HOLD_TEST_FRAMES, HOLD_TEST_FALL);
        assert_eq!(hold, 0.5);
        assert_eq!(age, 1);
        // Still holding through the last quiet frame of the window.
        let (hold, age) = update_peak_hold(
            0.5,
            HOLD_TEST_FRAMES - 2,
            0.1,
            HOLD_TEST_FRAMES,
            HOLD_TEST_FALL,
        );
        assert_eq!(hold, 0.5);
        assert_eq!(age, HOLD_TEST_FRAMES - 1);
        // On the frame the age reaches the window, the fall begins.
        let (hold, age) =
            update_peak_hold(0.5, HOLD_TEST_FRAMES, 0.1, HOLD_TEST_FRAMES, HOLD_TEST_FALL);
        assert!(hold < 0.5, "hold must fall after the window, got {hold}");
        assert_eq!(age, HOLD_TEST_FRAMES + 1);
    }

    #[test]
    fn external_sync_status_parses_to_cycler_indexes_and_readout() {
        use super::parse_external_sync_status;
        let parsed = parse_external_sync_status(
            r#"{"ok":true,"enabled":true,"protocol":"Mtc","source":"MidiPort(2)","running":true,"beat":4.5,"timecode":{"hours":1,"minutes":2,"seconds":3,"frames":4,"fps":25}}"#,
        )
        .expect("status must parse");
        assert_eq!(parsed.0, 1, "Mtc is protocol index 1");
        assert_eq!(
            parsed.1,
            Some(hirari_core_bridge::sync_transport::SyncSource::MidiPort(2)),
            "MidiPort(2) parses to its value (index derivation is the poll's job)"
        );
        assert!(parsed.2);
        assert!(parsed.3.contains("MTC"));
        assert!(parsed.3.contains("RUNNING"));
        assert!(parsed.3.contains("01:02:03:04"), "readout: {}", parsed.3);

        let unknown = parse_external_sync_status(
            r#"{"ok":true,"enabled":false,"protocol":"Ltc","source":"MidiPort(9)","running":false,"beat":0.0,"timecode":null}"#,
        )
        .expect("unknown source still parses");
        assert_eq!(
            unknown.1,
            Some(hirari_core_bridge::sync_transport::SyncSource::MidiPort(9)),
            "unlisted sources keep their value (the poll derives no index for them)"
        );
        assert!(parse_external_sync_status(r#"{"ok":false}"#).is_none());
    }

    #[test]
    fn off_table_external_sync_source_paints_raw_label_and_reads_engine_truth() {
        use super::{
            ext_sync_source_off_table_label, parse_ext_sync_engine_state, parse_ext_sync_source,
        };
        use hirari_core_bridge::sync_transport::SyncSource;

        // The raw engine spelling parses back to its value, on- or
        // off-table alike.
        assert_eq!(
            parse_ext_sync_source("Internal"),
            Some(SyncSource::Internal)
        );
        assert_eq!(
            parse_ext_sync_source("MidiPort(99)"),
            Some(SyncSource::MidiPort(99))
        );
        assert_eq!(
            parse_ext_sync_source("AudioDevice(3)"),
            Some(SyncSource::AudioDevice(3))
        );
        assert_eq!(
            parse_ext_sync_source("Network(1234)"),
            Some(SyncSource::Network(1234))
        );
        assert_eq!(parse_ext_sync_source("MidiPort(x)"), None);
        assert_eq!(parse_ext_sync_source(""), None);

        // Off-table values get a raw paint label; on-table values
        // defer to the cycler table (`None`).
        assert_eq!(
            ext_sync_source_off_table_label("MidiPort(99)").as_deref(),
            Some("MIDI 99")
        );
        assert_eq!(
            ext_sync_source_off_table_label("AudioDevice(3)").as_deref(),
            Some("AUDIO 3")
        );
        assert_eq!(
            ext_sync_source_off_table_label("Network(1234)").as_deref(),
            Some("NET 1234")
        );
        // Raw labels now cover every non-Internal value: the paint
        // layer consults the endpoint mirror first for MidiPort ids
        // and falls back to these spellings.
        assert_eq!(
            ext_sync_source_off_table_label("MidiPort(2)").as_deref(),
            Some("MIDI 2")
        );
        assert_eq!(
            ext_sync_source_off_table_label("Network(8000)").as_deref(),
            Some("NET 8000")
        );
        assert_eq!(ext_sync_source_off_table_label("Internal"), None);

        // Paint: with the stale startup index 0, an off-table readout
        // must NOT paint INTERNAL — the raw label wins. On-table
        // readouts and the pre-first-poll default fall back to the
        // table label for the index state.
        let paint = crate::ameui::HirariAmeApp::ext_sync_source_paint_label;
        assert_eq!(
            paint("MIDI CLOCK · MidiPort(99) · OFF · beat 0.0", &[]),
            "MIDI 99"
        );
        assert_eq!(
            paint("LTC · AudioDevice(3) · OFF · beat 0.0", &[]),
            "AUDIO 3"
        );
        assert_eq!(
            paint("MIDI CLOCK · Network(1234) · ARMED · beat 2.0", &[]),
            "NET 1234"
        );
        assert_eq!(paint("MTC · MidiPort(2) · ARMED · beat 1.0", &[]), "MIDI 2");
        assert_eq!(paint("EXTERNAL SYNC OFF", &[]), "INTERNAL");
        // Batch 423: an enumerated endpoint paints its real device
        // name; unlisted ids keep the raw MIDI label.
        let endpoints = vec![(777u32, "LaunchKey 49".to_owned())];
        assert_eq!(
            paint("MTC · MidiPort(777) · ARMED · beat 1.0", &endpoints),
            "LaunchKey 49"
        );
        assert_eq!(
            paint("MTC · MidiPort(778) · ARMED · beat 1.0", &endpoints),
            "MIDI 778"
        );

        // Engine-truth re-read preserves the off-table enum value.
        let state = parse_ext_sync_engine_state(
            r#"{"ok":true,"enabled":false,"protocol":"Mtc","source":"MidiPort(99)","running":false,"beat":0.0,"timecode":null}"#,
        )
        .expect("off-table engine state must parse");
        assert_eq!(state, (1, SyncSource::MidiPort(99), false));
        let state = parse_ext_sync_engine_state(
            r#"{"ok":true,"enabled":true,"protocol":"MidiClock","source":"Network(1234)","running":false,"beat":0.0,"timecode":null}"#,
        )
        .expect("network engine state must parse");
        assert_eq!(state, (0, SyncSource::Network(1234), true));
        assert!(parse_ext_sync_engine_state(r#"{"ok":false}"#).is_none());
    }

    #[test]
    fn midi_input_endpoints_parse_skips_outputs_and_dedupes() {
        use super::parse_midi_input_endpoints;
        // macOS shape: coremidi:{unique}:input entries among outputs.
        let mac = parse_midi_input_endpoints(
            r#"[{"id":"coremidi:111:input","name":"Keyboard A","direction":"input","index":0},{"id":"coremidi:222:output","name":"Synth","direction":"output","index":0},{"id":"coremidi:111:input","name":"Keyboard A dup","direction":"input","index":1}]"#,
        );
        assert_eq!(mac, vec![(111, "Keyboard A".to_owned())]);
        // Linux shape: alsa:{(client<<8)|port}:input.
        let alsa = parse_midi_input_endpoints(
            r#"[{"id":"alsa:258:input","name":"MPK mini","direction":"input","index":0},{"id":"alsa:258:output","name":"MPK mini","direction":"output","index":0},{"id":"alsa:512:input","name":"Keys","direction":"input","index":1}]"#,
        );
        assert_eq!(
            alsa,
            vec![(258, "MPK mini".to_owned()), (512, "Keys".to_owned())]
        );
        assert!(parse_midi_input_endpoints("[]").is_empty());
        assert!(parse_midi_input_endpoints("not json").is_empty());
        assert!(parse_midi_input_endpoints(r#"{"id":1}"#).is_empty());
    }

    #[test]
    fn ext_sync_bootstrap_latch_fills_on_empty_enumeration() {
        // Batch 443: the bootstrap gate must latch on the first
        // enumeration even when the result is empty (device-less /
        // headless machines), not re-enumerate every tick.
        use super::parse_midi_input_endpoints;
        use crate::ameui::create_app;
        let context = ame_ui::app::StateContext::default();
        let app = create_app(&context, None, None);
        assert!(!app.ext_sync_endpoints_filled.get());
        // Simulate the poll's latch/set on a (possibly empty) result.
        let endpoints = parse_midi_input_endpoints("[]");
        app.ext_sync_midi_endpoints.set(endpoints.clone());
        app.ext_sync_endpoints_filled.set(true);
        assert!(app.ext_sync_endpoints_filled.get());
        assert!(app.ext_sync_midi_endpoints.get().is_empty());
        let _ = endpoints;
    }

    #[test]
    fn locked_host_clock_chases_playhead_on_poll_and_disabled_poll_is_noop() {
        // The external-sync transport is engine-global and every
        // `create_app` with stored sync settings reconfigures it, so
        // serialize on the shared config/env lock and start clean.
        let _env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("poll-sync");
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("test app must have a core");
        let configured: serde_json::Value =
            serde_json::from_str(&core.configure_external_sync_json("midi_clock", "midi:1", true))
                .expect("sync configure JSON");
        assert_eq!(configured["ok"], true, "configure: {configured}");
        let sample_rate = core.get_sample_rate();
        let engine_tempo = core.get_tempo();
        assert!(sample_rate.is_finite() && sample_rate > 0.0);
        assert!(engine_tempo.is_finite() && engine_tempo > 0.0);
        core.set_playhead(777);
        // ~120 BPM master: start + 48 clock pulses = 2 beats; the
        // follower locks at 24 pulses. The UI poll must chase the
        // locked position onto the playhead without writing tempo.
        // Feed timestamps ride the real monotonic epoch (the poll
        // evaluates timeouts against it), ending ~1s ago.
        let base =
            hirari_core_bridge::sync_transport::host_monotonic_now_us().saturating_sub(2_500_000);
        hirari_core_bridge::sync_transport::feed_external_sync_from_host(&[0xfa], base);
        for index in 1..=48u64 {
            hirari_core_bridge::sync_transport::feed_external_sync_from_host(
                &[0xf8],
                base + index * 20_833,
            );
        }
        app.poll_engine();
        let expected = 2.0 * sample_rate * 60.0 / f64::from(engine_tempo);
        assert!(
            (core.get_playhead() as f64 - expected).abs() <= 1.0,
            "poll must chase the locked clock position: playhead {} expected ~{expected}",
            core.get_playhead()
        );
        assert_eq!(
            core.get_tempo(),
            engine_tempo,
            "engine tempo must not be written"
        );
        // Disabled: host bytes are ignored and the poll applies nothing.
        let disabled: serde_json::Value =
            serde_json::from_str(&core.configure_external_sync_json("midi_clock", "midi:1", false))
                .expect("sync configure JSON");
        assert_eq!(disabled["ok"], true, "disable: {disabled}");
        core.set_playhead(1_234);
        hirari_core_bridge::sync_transport::feed_external_sync_from_host(&[0xfa], 0);
        for index in 1..=48u64 {
            hirari_core_bridge::sync_transport::feed_external_sync_from_host(
                &[0xf8],
                index * 20_833,
            );
        }
        app.poll_engine();
        assert_eq!(
            core.get_playhead(),
            1_234,
            "disabled sync must not move the playhead"
        );
    }

    #[test]
    fn falling_hold_never_drops_below_the_current_level() {
        let (hold, _) = update_peak_hold(0.01, 100, 0.05, HOLD_TEST_FRAMES, HOLD_TEST_FALL);
        assert_eq!(hold, 0.05);
    }

    #[test]
    fn failed_preview_decode_is_surfaced_in_status() {
        // The library PLAY button queues an async decode; a missing
        // file must surface as PREVIEW FAILED on a later poll instead
        // of vanishing (the old button only registered the asset).
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("test app must have a core");
        let generation = core.preview_audio_file_async("/nonexistent/hirari-preview-missing.wav");
        assert!(generation >= 1, "queue_decode generations start at 1");
        let mut surfaced = false;
        for _ in 0..200 {
            app.poll_engine();
            if app.status.get().contains("PREVIEW FAILED") {
                surfaced = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            surfaced,
            "decode failure never reached the status line: {:?}",
            app.status.get()
        );
    }

    #[test]
    fn preset_outcome_for_a_deleted_track_is_rejected_as_track_changed() {
        // The preset was launched against a track+plugin that is
        // deleted while the dialog is up: the poll must reject with
        // TRACK CHANGED (round-10 R10) instead of applying the
        // engine preset call against a stale intent.
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("test app must have a core");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.add_plugin(track, 0), "preset target plugin");
        app.tracks
            .set(crate::ameui::HirariAmeApp::read_arrange_tracks(&core));
        assert!(app
            .tracks
            .get()
            .iter()
            .any(|t| t.id == track && t.plugin_types.len() == 1));

        // The target disappears before the dialog completes; the
        // tracks mirror follows the engine deletion.
        assert!(core.remove_track(track));
        app.tracks
            .set(crate::ameui::HirariAmeApp::read_arrange_tracks(&core));

        let handle = ame_ui::platform::FileDialogHandle::new();
        handle.push(ame_ui::platform::DialogOutcome::Picked(
            std::path::PathBuf::from("gone.aupreset"),
        ));
        app.pending_preset
            .borrow_mut()
            .push_back((false, track, 0, handle));

        app.poll_engine();
        assert_eq!(app.status.get(), "PRESET REJECTED: TRACK CHANGED");
        assert!(
            app.pending_preset.borrow().is_empty(),
            "the drained preset entry is consumed, not replayed"
        );
    }

    #[test]
    fn archive_pick_collects_media_and_manifest_without_touching_sources() {
        fn write_constant_wav(path: &std::path::Path, frames: u32, sample: i16) {
            let mut wav = Vec::with_capacity(44 + frames as usize * 2);
            wav.extend_from_slice(b"RIFF");
            wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
            wav.extend_from_slice(b"WAVEfmt ");
            wav.extend_from_slice(&16u32.to_le_bytes());
            wav.extend_from_slice(&1u16.to_le_bytes());
            wav.extend_from_slice(&1u16.to_le_bytes());
            wav.extend_from_slice(&48_000u32.to_le_bytes());
            wav.extend_from_slice(&96_000u32.to_le_bytes());
            wav.extend_from_slice(&2u16.to_le_bytes());
            wav.extend_from_slice(&16u16.to_le_bytes());
            wav.extend_from_slice(b"data");
            wav.extend_from_slice(&(frames * 2).to_le_bytes());
            for _ in 0..frames {
                wav.extend_from_slice(&sample.to_le_bytes());
            }
            std::fs::write(path, &wav).expect("fixture wav must be writable");
        }

        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("test app must have a core");
        let dir = std::env::temp_dir().join(format!(
            "hirari-archive-poll-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let media = dir.join("tone.wav");
        write_constant_wav(&media, 4_800, 1_000);
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(
            core.add_region(track, media.to_string_lossy().as_ref(), 0.0),
            "fixture region must be added"
        );
        let project = dir.join("session.hirari");
        assert!(
            core.save_project(project.to_str().unwrap()),
            "fixture project must save"
        );
        let media_before = std::fs::read(&media).unwrap();
        let project_before = std::fs::read(&project).unwrap();
        let project_text = project.to_string_lossy().into_owned();
        *app.project_path.borrow_mut() = Some(project_text.clone());

        let archive_dir = dir.join("archive-out");
        let second_dir = dir.join("archive-second");
        crate::ameui::push_dialog_outcome(
            &app.pending_archive,
            ame_ui::platform::DialogOutcome::Picked(archive_dir.clone()),
        );
        crate::ameui::push_dialog_outcome(
            &app.pending_archive,
            ame_ui::platform::DialogOutcome::Picked(second_dir.clone()),
        );

        // While the save dialog is open the drain is skipped entirely:
        // nothing archives and both outcomes wait in their handles.
        app.save_dialog_open.set(true);
        app.poll_engine();
        assert!(
            !archive_dir.exists(),
            "archive must be skipped while the save dialog is open"
        );
        assert_eq!(app.pending_archive.borrow().len(), 2);

        app.save_dialog_open.set(false);
        app.poll_engine();
        // Batch 491: the archive runs on the core worker now;
        // pump polls until the harvest lands.
        for _ in 0..500 {
            if app.archive_request.get().is_none() && !core.project_archive_active() {
                break;
            }
            app.poll_engine();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(
            archive_dir.join("Assets").join("tone.wav").is_file(),
            "archive must collect the referenced media"
        );
        assert!(
            archive_dir.join("session.hirari").is_file(),
            "archive must copy the project file"
        );
        let manifest = std::fs::read_to_string(archive_dir.join("archive-manifest.tsv"))
            .expect("archive manifest must be written");
        assert!(
            manifest.contains("tone.wav") && manifest.contains("collected"),
            "manifest must record the collected asset: {manifest}"
        );
        assert_eq!(
            std::fs::read(&media).unwrap(),
            media_before,
            "source media must be untouched"
        );
        assert_eq!(
            std::fs::read(&project).unwrap(),
            project_before,
            "source project must be untouched"
        );
        assert!(
            app.pending_archive.borrow().is_empty(),
            "the whole archive slot is consumed on a pick"
        );
        assert!(
            !second_dir.exists(),
            "a second queued pick must not replay after the archive"
        );
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(project_text.as_str()),
            "the project mirror is untouched by archiving"
        );
        assert!(
            app.status.get().contains("PROJECT ARCHIVED: 1 file(s)"),
            "status must report the collected count: {}",
            app.status.get()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_template_pick_writes_snapshot_without_changing_project_path() {
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("test app must have a core");
        let dir = std::env::temp_dir().join(format!(
            "hirari-save-template-poll-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).unwrap();

        // The current project lives at its own path and is dirty: a
        // template save must leave both facts exactly as they are.
        let current = dir.join("current.hirari");
        assert!(core.save_project(current.to_str().unwrap()));
        let current_text = current.to_string_lossy().into_owned();
        *app.project_path.borrow_mut() = Some(current_text.clone());
        app.mark_project_clean();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "Template Source"));
        assert!(
            app.project_dirty(),
            "the mutation must diverge the dirty baseline"
        );

        let template_pick = dir.join("My Template");
        let second_pick = dir.join("Second Template.hirari");
        crate::ameui::push_dialog_outcome(
            &app.pending_template,
            ame_ui::platform::DialogOutcome::Picked(template_pick.clone()),
        );
        crate::ameui::push_dialog_outcome(
            &app.pending_template,
            ame_ui::platform::DialogOutcome::Picked(second_pick.clone()),
        );

        // While the save dialog is open the drain is skipped entirely:
        // nothing writes and both outcomes wait in their handles.
        app.save_dialog_open.set(true);
        app.poll_engine();
        assert!(
            !template_pick.with_extension("hirari").exists(),
            "template save must be skipped while the save dialog is open"
        );
        assert_eq!(app.pending_template.borrow().len(), 2);

        // Open: the first pick writes the snapshot (extensionless
        // picks gain .hirari like Save As), the whole slot is
        // consumed, and the project mirror is untouched.
        app.save_dialog_open.set(false);
        app.poll_engine();
        let template_file = template_pick.with_extension("hirari");
        assert!(
            template_file.is_file(),
            "the template snapshot must be written under the picked name"
        );
        assert!(
            app.pending_template.borrow().is_empty(),
            "the whole template slot is consumed on a pick"
        );
        assert!(
            !second_pick.exists(),
            "a second queued pick must not replay after the template save"
        );
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(current_text.as_str()),
            "the current project path must not change"
        );
        assert!(
            app.project_dirty(),
            "a template save must not mark the project clean"
        );
        assert!(
            app.status.get().contains("TEMPLATE SAVED")
                && app.status.get().contains("My Template.hirari"),
            "status must name the template path: {}",
            app.status.get()
        );
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some(format!("Template saved to {}", template_file.display()).as_str())
        );

        // The snapshot is a real project file: a fresh engine loads it
        // and sees the track that was live at save time.
        let fresh = hirari_core_bridge::HirariCore::new_offline().expect("fresh engine must init");
        assert!(
            fresh.load_project(template_file.to_str().unwrap()),
            "the saved template must load as a project"
        );
        assert!(
            fresh.get_project_layout_json().contains("Template Source"),
            "the template snapshot must carry the live tracks"
        );

        // A failed write (the pick names an existing directory)
        // reports failure and still leaves the project untouched.
        let blocked = dir.join("Blocked.hirari");
        std::fs::create_dir(&blocked).unwrap();
        crate::ameui::push_dialog_outcome(
            &app.pending_template,
            ame_ui::platform::DialogOutcome::Picked(blocked.clone()),
        );
        app.poll_engine();
        assert_eq!(app.status.get(), "TEMPLATE SAVE FAILED");
        assert_eq!(
            app.project_path.borrow().as_deref(),
            Some(current_text.as_str()),
            "a failed template save must not move the project path"
        );
        assert!(app.pending_template.borrow().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn midi_import_pick_drains_into_tracks_once_unlocked_and_save_closed() {
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("test app must have a core");

        // Minimal format-0 SMF (explicit 120 BPM, pitches 60 then 64).
        let mut track: Vec<u8> = Vec::new();
        track.extend_from_slice(&[0x00, 0xff, 0x51, 0x03, 0x07, 0xa1, 0x20]);
        track.extend_from_slice(&[0x00, 0x90, 60, 100]);
        track.extend_from_slice(&[0x83, 0x60, 0x80, 60, 0]);
        track.extend_from_slice(&[0x00, 0x90, 64, 90]);
        track.extend_from_slice(&[0x83, 0x60, 0x80, 64, 0]);
        track.extend_from_slice(&[0x00, 0xff, 0x2f, 0x00]);
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice(b"MThd");
        bytes.extend_from_slice(&6u32.to_be_bytes());
        bytes.extend_from_slice(&0u16.to_be_bytes());
        bytes.extend_from_slice(&1u16.to_be_bytes());
        bytes.extend_from_slice(&480u16.to_be_bytes());
        bytes.extend_from_slice(b"MTrk");
        bytes.extend_from_slice(&(track.len() as u32).to_be_bytes());
        bytes.extend_from_slice(&track);
        let dir = std::env::temp_dir().join(format!(
            "hirari-drain-midi-import-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mid_path = dir.join("dropped.mid");
        std::fs::write(&mid_path, &bytes).unwrap();

        crate::ameui::push_dialog_outcome(
            &app.pending_midi_import,
            ame_ui::platform::DialogOutcome::Picked(mid_path.clone()),
        );

        // While the save dialog is open the drain is skipped entirely:
        // nothing imports and the outcome waits in its handle.
        app.save_dialog_open.set(true);
        app.poll_engine();
        assert!(
            core.midi_notes_json().contains("\"pitch\"") == false,
            "import must be skipped while the save dialog is open"
        );
        assert_eq!(app.pending_midi_import.borrow().len(), 1);

        // Locked arrange: the pick is consumed and refused with feedback.
        app.save_dialog_open.set(false);
        app.arrange_locked.set(true);
        app.poll_engine();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert!(
            app.pending_midi_import.borrow().is_empty(),
            "the whole slot is consumed on the refused pick"
        );
        assert!(
            !core.midi_notes_json().contains("\"pitch\":60"),
            "locked import must not land notes"
        );
        app.arrange_locked.set(false);

        // Unlocked: the same pick drains into tracks and notes.
        crate::ameui::push_dialog_outcome(
            &app.pending_midi_import,
            ame_ui::platform::DialogOutcome::Picked(mid_path.clone()),
        );
        app.poll_engine();
        // Batch 493: the import runs on the core worker now; pump
        // polls until the harvest lands.
        for _ in 0..500 {
            if app.note_import_request.get().is_none() && !core.project_import_active() {
                break;
            }
            app.poll_engine();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(
            app.status
                .get()
                .contains("MIDI IMPORTED: 1 TRACK(S) · 2 NOTE(S)"),
            "status must report the import counts: {}",
            app.status.get()
        );
        assert!(
            core.midi_notes_json().contains("\"pitch\":60"),
            "imported notes must land on the timeline"
        );
        assert!(
            app.pending_midi_import.borrow().is_empty(),
            "the whole slot is consumed on a pick"
        );

        let _ = std::fs::remove_file(&mid_path);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn openutau_import_refuses_while_arrange_locked_and_reports() {
        use crate::ameui::HirariAmeApp;
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("test app must have a core");
        let tracks_before = HirariAmeApp::read_arrange_tracks(&core).len();
        let queue = |app: &HirariAmeApp| {
            *app.pending_openutau.borrow_mut() = Some((
                std::path::PathBuf::from("missing-score.ustx"),
                std::path::PathBuf::from("missing-render.wav"),
            ));
            app.openutau_caption.set("VOCAL IMPORT QUEUED".to_owned());
        };

        // Locked arrange: the queued import is consumed and refused
        // with feedback — like the MIDI/MusicXML import drains — and
        // the diagnostic (hence any track/region creation) never runs.
        app.arrange_locked.set(true);
        queue(&app);
        app.poll_engine();
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_eq!(app.openutau_caption.get(), "Arrange is locked");
        assert!(
            app.pending_openutau.borrow().is_none(),
            "the queued import is consumed on the refused drain"
        );
        assert_eq!(
            HirariAmeApp::read_arrange_tracks(&core).len(),
            tracks_before,
            "a locked import must not add a vocal track"
        );

        // Unlocked: the same queued pair reaches the diagnostic, which
        // rejects the missing files — proving the lock branch above is
        // the only difference in this test (no fixture files needed).
        app.arrange_locked.set(false);
        queue(&app);
        app.poll_engine();
        assert!(
            app.openutau_caption.get().starts_with("IMPORT REJECTED:"),
            "unlocked import must reach the diagnostic: {}",
            app.openutau_caption.get()
        );
        assert_eq!(
            HirariAmeApp::read_arrange_tracks(&core).len(),
            tracks_before,
            "a diagnostic-rejected import must not add a vocal track"
        );
    }

    #[test]
    fn try_parse_vca_groups_distinguishes_failure_empty_and_fixture() {
        use crate::ameui::HirariAmeApp;
        assert!(HirariAmeApp::try_parse_vca_groups("not json").is_err());
        assert!(HirariAmeApp::try_parse_vca_groups("[]")
            .expect("[] must parse")
            .is_empty());
        // The engine contract field spellings (id / gain / track_ids).
        let groups =
            HirariAmeApp::try_parse_vca_groups(r#"[{"id":3,"gain":0.75,"track_ids":[2,5]}]"#)
                .expect("fixture must parse");
        assert_eq!(groups, vec![(3, 0.75, vec![2, 5])]);
    }

    #[test]
    fn parse_audio_routes_rejects_non_arrays_and_malformed_payloads() {
        use super::parse_audio_routes;
        assert!(parse_audio_routes("not json").is_err());
        assert!(parse_audio_routes(r#"{"routes":[]}"#).is_err());
        assert!(parse_audio_routes("[]").expect("[] must parse").is_empty());
        let routes =
            parse_audio_routes(r#"[{"send":true,"gain":0.5}]"#).expect("fixture must parse");
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0]["send"], true);
    }
}

#[cfg(test)]
mod autosave_gating_tests {
    use super::autosave_poll_due;
    use std::time::{Duration, Instant};

    #[test]
    fn disabled_interval_never_due_even_when_past_due() {
        // Round-15 P3-12: interval 0 (off) gates every poll tick,
        // regardless of how far past the due instant we are.
        let now = Instant::now();
        let past_due = now - Duration::from_secs(3600);
        assert!(!autosave_poll_due(0, now, past_due));
        assert!(!autosave_poll_due(0, now, now));
    }

    #[test]
    fn enabled_interval_is_due_only_at_or_after_due_instant() {
        let now = Instant::now();
        // Any enabled interval (floor 15s through the 3600s ceiling)
        // behaves identically at the gate; the value only schedules
        // the NEXT due after a write.
        for interval_secs in [15u64, 300, 3600] {
            assert!(autosave_poll_due(
                interval_secs,
                now,
                now - Duration::from_secs(1)
            ));
            assert!(autosave_poll_due(interval_secs, now, now));
            assert!(!autosave_poll_due(
                interval_secs,
                now,
                now + Duration::from_secs(1)
            ));
        }
    }
}

/// Test-visible hold envelope constants (must match the poll's 54 frames
/// at 30 Hz and the ~9.5 dB/s fall).
#[cfg(test)]
const HOLD_TEST_FRAMES: u32 = 54;
#[cfg(test)]
const HOLD_TEST_FALL: f32 = 0.30 * 0.033;

#[cfg(test)]
mod scene_revision_tests {
    use super::{scene_revision_bumps, xor_fold_clips, SceneSnapshot};

    fn snapshot() -> SceneSnapshot {
        SceneSnapshot {
            playhead: 1.0,
            zoom: 2.0,
            scroll: 0.5,
            selected: Some((1, 2)),
            piano: (3, 7),
            layout: 9,
            drum_mode: false,
            // (primary, len, XOR fold): 4 ^ 6 = 2.
            note_selection: (Some(4), 2, 4 ^ 6),
            cycle: (0.0, 8.0),
            // (len, XOR fold): the single clip (1, 2) folds to
            // 2 ^ (1 << 16) = 65538.
            selected_clips: (1, xor_fold_clips(&[(1, 2)])),
            move_drag: (None, 0, None, false),
            slip_drag: (None, 0),
            piano_track: 3,
            playing: false,
            trim: (None, 0),
            marquee: None,
            auto_edit: (0, 0, None, 0, 0),
            arranger_drag: (0, 0, 0),
            warp: (None, false),
            mixer_peaks: (0, 0),
        }
    }

    #[test]
    fn unchanged_snapshot_bumps_neither_revision() {
        assert_eq!(
            scene_revision_bumps(&snapshot(), &snapshot()),
            (false, false)
        );
    }

    #[test]
    fn playhead_and_layout_changes_bump_both_revisions() {
        let mut moved = snapshot();
        moved.playhead = 2.0;
        assert_eq!(scene_revision_bumps(&snapshot(), &moved), (true, true));

        let mut relaid = snapshot();
        relaid.layout = 10;
        assert_eq!(scene_revision_bumps(&snapshot(), &relaid), (true, true));
    }

    #[test]
    fn arrange_only_inputs_do_not_bump_piano() {
        let mut zoomed = snapshot();
        zoomed.zoom = 3.0;
        assert_eq!(scene_revision_bumps(&snapshot(), &zoomed), (true, false));

        let mut selected = snapshot();
        selected.selected = None;
        assert_eq!(scene_revision_bumps(&snapshot(), &selected), (true, false));
    }

    #[test]
    fn piano_counter_bumps_piano_only_but_track_change_bumps_both() {
        // Round 10 revision: the piano *counter* still leaves arrange
        // alone, but the piano *track* is now an arrange dim too (the
        // arrange painter reads it), so a track switch bumps both.
        let mut edited = snapshot();
        edited.piano = (3, 8);
        assert_eq!(scene_revision_bumps(&snapshot(), &edited), (false, true));

        let mut retracked = snapshot();
        retracked.piano = (9, 7);
        retracked.piano_track = 9;
        assert_eq!(scene_revision_bumps(&snapshot(), &retracked), (true, true));
    }

    #[test]
    fn drum_mode_changes_bump_piano_only() {
        let mut changed = snapshot();
        changed.drum_mode = true;
        assert_eq!(scene_revision_bumps(&snapshot(), &changed), (false, true));
    }

    #[test]
    fn note_selection_changes_bump_piano_only() {
        // Primary index moves.
        let mut primary = snapshot();
        primary.note_selection = (Some(6), 2, 4 ^ 6);
        assert_eq!(scene_revision_bumps(&snapshot(), &primary), (false, true));

        // Extras grow (len + fold move).
        let mut grown = snapshot();
        grown.note_selection = (Some(4), 3, 4 ^ 6 ^ 8);
        assert_eq!(scene_revision_bumps(&snapshot(), &grown), (false, true));

        // Same len, different membership (fold moves).
        let mut shifted = snapshot();
        shifted.note_selection = (Some(5), 2, 5 ^ 7);
        assert_eq!(scene_revision_bumps(&snapshot(), &shifted), (false, true));

        // Middle swap (R11): same primary/len/endpoints, different
        // middle member — only the XOR fold sees it.
        let mut middle_a = snapshot();
        middle_a.note_selection = (Some(4), 3, 4 ^ 6 ^ 8);
        let mut middle_b = snapshot();
        middle_b.note_selection = (Some(4), 3, 4 ^ 5 ^ 8);
        assert_eq!(scene_revision_bumps(&middle_a, &middle_b), (false, true));

        // Selection clears entirely.
        let mut cleared = snapshot();
        cleared.note_selection = (None, 0, 0);
        assert_eq!(scene_revision_bumps(&snapshot(), &cleared), (false, true));
    }

    #[test]
    fn cycle_change_bumps_arrange_only() {
        let mut changed = snapshot();
        changed.cycle = (0.0, 12.0);
        assert_eq!(scene_revision_bumps(&snapshot(), &changed), (true, false));
    }

    #[test]
    fn selected_clips_change_bumps_arrange_only() {
        // Multi-selection grows.
        let mut grown = snapshot();
        grown.selected_clips = (2, xor_fold_clips(&[(1, 2), (1, 5)]));
        assert_eq!(scene_revision_bumps(&snapshot(), &grown), (true, false));

        // Same size, different clip.
        let mut shifted = snapshot();
        shifted.selected_clips = (1, xor_fold_clips(&[(1, 9)]));
        assert_eq!(scene_revision_bumps(&snapshot(), &shifted), (true, false));

        // Middle swap (R11): same len/endpoints, different middle
        // member — only the XOR fold sees it.
        let mut middle_a = snapshot();
        middle_a.selected_clips = (3, xor_fold_clips(&[(1, 2), (1, 5), (1, 8)]));
        let mut middle_b = snapshot();
        middle_b.selected_clips = (3, xor_fold_clips(&[(1, 2), (1, 6), (1, 8)]));
        assert_eq!(scene_revision_bumps(&middle_a, &middle_b), (true, false));
    }

    #[test]
    fn drag_preview_changes_bump_arrange_only() {
        // Move drag starts, then its delta moves at 1e-3 resolution.
        let mut dragging = snapshot();
        dragging.move_drag = (Some((1, 2)), 250, None, false);
        assert_eq!(scene_revision_bumps(&snapshot(), &dragging), (true, false));

        let mut moved_further = dragging.clone();
        moved_further.move_drag = (Some((1, 2)), 251, None, false);
        assert_eq!(
            scene_revision_bumps(&dragging, &moved_further),
            (true, false)
        );

        // Round 10: the destination track and copy flag folded into
        // the move dim bump on their own (same clip, same delta).
        let mut retargeted = dragging.clone();
        retargeted.move_drag = (Some((1, 2)), 250, Some(4), false);
        assert_eq!(scene_revision_bumps(&dragging, &retargeted), (true, false));

        let mut copying = dragging.clone();
        copying.move_drag = (Some((1, 2)), 250, None, true);
        assert_eq!(scene_revision_bumps(&dragging, &copying), (true, false));

        // Slip drag previews the same way.
        let mut slipping = snapshot();
        slipping.slip_drag = (Some((3, 4)), -500);
        assert_eq!(scene_revision_bumps(&snapshot(), &slipping), (true, false));
    }

    #[test]
    fn trim_marquee_auto_edit_changes_bump_arrange_only() {
        // Trim drag starts, then its delta moves at 1e-3 resolution.
        let mut trimming = snapshot();
        trimming.trim = (Some((1, 2)), 125);
        assert_eq!(scene_revision_bumps(&snapshot(), &trimming), (true, false));

        let mut trimmed_further = trimming.clone();
        trimmed_further.trim = (Some((1, 2)), 126);
        assert_eq!(
            scene_revision_bumps(&trimming, &trimmed_further),
            (true, false)
        );

        // Marquee rect appears and grows.
        let mut marquee = snapshot();
        marquee.marquee = Some((10_000, 20_000, 110_000, 220_000));
        assert_eq!(scene_revision_bumps(&snapshot(), &marquee), (true, false));

        let mut marquee_grown = marquee.clone();
        marquee_grown.marquee = Some((10_000, 20_000, 210_000, 220_000));
        assert_eq!(
            scene_revision_bumps(&marquee, &marquee_grown),
            (true, false)
        );

        // Automation edit on a point: activate, then move its value.
        let mut editing = snapshot();
        editing.auto_edit = (7, 1, Some(3), 250, -125);
        assert_eq!(scene_revision_bumps(&snapshot(), &editing), (true, false));

        let mut edited_further = editing.clone();
        edited_further.auto_edit = (7, 1, Some(3), 250, -124);
        assert_eq!(
            scene_revision_bumps(&editing, &edited_further),
            (true, false)
        );
    }

    #[test]
    fn arranger_warp_peaks_and_playing_changes_bump_arrange_only() {
        // Arranger-lane drag: edge resize moves the start milli.
        let mut dragging = snapshot();
        dragging.arranger_drag = (1, 2_000, 8_000);
        assert_eq!(scene_revision_bumps(&snapshot(), &dragging), (true, false));

        let mut resized = dragging.clone();
        resized.arranger_drag = (1, 2_500, 8_000);
        assert_eq!(scene_revision_bumps(&dragging, &resized), (true, false));

        // Warp presence, then the hitpoint-mode flip on the same clip.
        let mut warping = snapshot();
        warping.warp = (Some((2, 5)), false);
        assert_eq!(scene_revision_bumps(&snapshot(), &warping), (true, false));

        let mut hitpointing = warping.clone();
        hitpointing.warp = (Some((2, 5)), true);
        assert_eq!(scene_revision_bumps(&warping, &hitpointing), (true, false));

        // Mixer peaks: decay after stop keeps the sum moving until
        // it settles at zero.
        let mut sounding = snapshot();
        sounding.mixer_peaks = (850, 4);
        assert_eq!(scene_revision_bumps(&snapshot(), &sounding), (true, false));

        let mut decaying = sounding.clone();
        decaying.mixer_peaks = (700, 4);
        assert_eq!(scene_revision_bumps(&sounding, &decaying), (true, false));

        // Playing edges bump arrange even before the playhead moves.
        let mut playing = snapshot();
        playing.playing = true;
        assert_eq!(scene_revision_bumps(&snapshot(), &playing), (true, false));
    }
}

#[cfg(test)]
mod comping_poll_cadence_tests {
    /// Round-17 P1-3: the comping mirror (card take list + crossfade
    /// seed) must refresh on the 10-tick cadence beside the gated
    /// arrange refresh, not on every tick — and must still refresh
    /// there with the engine's crossfade.
    #[test]
    fn comping_mirror_refreshes_on_ten_tick_cadence() {
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must exist");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(
            core.add_region(track, media.to_str().expect("wav path"), 0.0),
            "take region import must succeed"
        );
        let layout: serde_json::Value =
            serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
        let region_id = layout
            .as_array()
            .expect("layout is an array")
            .iter()
            .find(|entry| entry["id"].as_u64() == Some(u64::from(track)))
            .and_then(|entry| entry["regions"].as_array())
            .and_then(|regions| regions.first())
            .and_then(|region| region["id"].as_u64())
            .expect("imported region must appear in layout") as u32;

        // Establish the tick phase with one poll (the empty comp
        // mirrors as no takes), then seed a take whose first segment
        // carries a 2048-sample crossfade (normalized 0.5).
        app.poll_engine();
        assert!(app.comping_takes.get().is_empty());
        assert!(core.register_comp_take_with_regions(
            1,
            "Cadence Take",
            0,
            96_000,
            vec![hirari_core_bridge::comping::TakeRegion {
                track_id: track,
                region_id,
            }],
        ));
        assert!(core.set_comp_segments(&[(1, 0, 48_000, 2_048)]));

        // The mirror must not refresh on the very next tick (the old
        // every-tick behavior would surface the take immediately);
        // it flips exactly on a `tick % 10 == 1` poll.
        let mut refreshed_at_tick = None;
        for _ in 0..25 {
            app.poll_engine();
            if !app.comping_takes.get().is_empty() {
                refreshed_at_tick = Some(app.tick);
                break;
            }
        }
        let tick =
            refreshed_at_tick.expect("comping mirror must refresh within one cadence window");
        assert_eq!(
            tick % 10,
            1,
            "comping mirror refreshed off-cadence at tick {tick}"
        );
        assert_eq!(app.comping_takes.get().len(), 1);
        assert!(
            (app.comp_crossfade.get() - 0.5).abs() < 1e-6,
            "crossfade must seed from the first segment: {}",
            app.comp_crossfade.get()
        );
    }

    #[cfg(test)]
    mod marker_export_poll_tests {
        #[test]
        fn marker_export_folder_pick_renders_ranges_and_reports_failure() {
            let context = ame_ui::app::StateContext::default();
            let mut app = crate::ameui::create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must exist");
            assert!(core.apply_audio_config(48_000, 512));
            let track = core.add_audio_track();
            let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("resources/demo_audio/drums_short.wav");
            assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 0.0));
            assert!(core.upsert_marker_with_end_beat(1, "Chorus", 0.5, "#646496", Some(1.5)));
            let dir = std::env::temp_dir().join(format!(
                "hirari-marker-poll-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            app.marker_export_dialog_open.set(true);
            crate::ameui::push_dialog_outcome(
                &app.pending_marker_export,
                ame_ui::platform::DialogOutcome::Picked(dir.clone()),
            );
            app.poll_engine();
            assert!(!app.marker_export_dialog_open.get());
            assert_eq!(app.status.get(), "EXPORTED 1 MARKER RANGE(S)");
            assert!(app
                .transport_feedback
                .get()
                .unwrap_or_default()
                .starts_with("Exported 1 ranged marker(s)"));
            assert!(dir.join("Chorus.wav").is_file());
            // Empty ranged set reports failure and clears the dialog flag.
            core.clear_markers();
            assert!(core.cycle_marker_export_ranges().is_empty());
            app.marker_export_dialog_open.set(true);
            crate::ameui::push_dialog_outcome(
                &app.pending_marker_export,
                ame_ui::platform::DialogOutcome::Picked(dir.clone()),
            );
            app.poll_engine();
            assert!(!app.marker_export_dialog_open.get());
            assert_eq!(app.status.get(), "MARKER EXPORT FAILED");
            assert_eq!(
                app.transport_feedback.get().as_deref(),
                Some("No ranged markers to export")
            );
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
