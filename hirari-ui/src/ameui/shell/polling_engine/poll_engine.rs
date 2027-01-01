

impl HirariAmeApp {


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
        self.poll_cd_delivery(&core);
        // MIDI monitor CSV export dialog result: write the captured log.
        for outcome in drain_dialog_outcomes(&self.pending_midi_monitor_export) {
            match dialog_picked_path(outcome) {
                Ok(Some(path)) => {
                    let is_json = path
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("json"));
                    let label = if is_json { "JSON" } else { "CSV" };
                    let body = if is_json {
                        core.midi_monitor_export_json()
                    } else {
                        core.midi_monitor_export_csv()
                    };
                    match std::fs::write(&path, body.as_bytes()) {
                        Ok(()) => {
                            self.midi_status
                                .set(format!("MIDI MONITOR {label} SAVED"));
                            self.set_transport_feedback(format!(
                                "MIDI MONITOR {label} SAVED: {}",
                                path.display()
                            ));
                        }
                        Err(error) => {
                            self.midi_status
                                .set(format!("MIDI MONITOR {label} FAILED"));
                            self.set_transport_feedback(format!(
                                "MIDI MONITOR {label} FAILED: {error}"
                            ));
                        }
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    self.midi_status.set("MIDI MONITOR CSV FAILED".to_owned());
                    self.set_transport_feedback(format!("MIDI MONITOR CSV FAILED: {error}"));
                }
            }
        }
    include!("polling_engine_midi_import_drain.rs")
    }
}
