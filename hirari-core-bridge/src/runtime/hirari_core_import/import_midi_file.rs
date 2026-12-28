

impl HirariCore {

    /// Imports a Standard MIDI file: one new MIDI track per parser track
    /// that carries notes, plus the file's tempo/signature maps where it
    /// explicitly provides them. Runs as one undo transaction named
    /// exactly `Import MIDI` (reserved in the MIDI-metadata allowlist in
    /// `hirari_core_arrangement_history.rs`).
    pub fn import_midi_file(&self, path: &str) -> Result<NoteImportReport, String> {
        self.import_midi_file_inner(path).map_err(|failure| failure.message)
    }

    /// Diagnostic twin of [`HirariCore::import_midi_file`]: JSON with
    /// `ok`/`code` and the import counts on success.
    pub fn import_midi_file_diagnostic_json(&self, path: &str) -> String {
        match self.import_midi_file_inner(path) {
            Ok(report) => serde_json::json!({
                "ok": true,
                "operation": "import_midi_file",
                "tracks": report.tracks,
                "notes": report.notes,
                "tempo_events": report.tempo_events,
                "time_signature_events": report.time_signature_events,
                "controllers_written": report.controllers_written,
                "dropped_out_of_range": report.controllers_dropped_out_of_range,
                "dropped_lane_cap": report.controllers_dropped_lane_cap,
                "tempo_replaced": report.tempo_events > 0,
                "signature_replaced": report.time_signature_events > 0,
            })
            .to_string(),
            Err(failure) => serde_json::json!({
                "ok": false,
                "code": failure.code,
                "message": failure.message,
                "retryable": failure.retryable,
            })
            .to_string(),
        }
    }

    /// Imports a MusicXML score (plain `.musicxml`/`.xml` or compressed
    /// `.mxl`): one new MIDI track per part that carries notes, plus the
    /// score's tempo/meter maps where present. Runs as one undo
    /// transaction named exactly `Import MusicXML Score` (reserved in the
    /// MIDI-metadata allowlist).
    pub fn import_musicxml_file(&self, path: &str) -> Result<NoteImportReport, String> {
        self.import_musicxml_file_inner(path)
            .map_err(|failure| failure.message)
    }

    /// Diagnostic twin of [`HirariCore::import_musicxml_file`].
    pub fn import_musicxml_file_diagnostic_json(&self, path: &str) -> String {
        match self.import_musicxml_file_inner(path) {
            Ok(report) => serde_json::json!({
                "ok": true,
                "operation": "import_musicxml_file",
                "tracks": report.tracks,
                "notes": report.notes,
                "tempo_events": report.tempo_events,
                "time_signature_events": report.time_signature_events,
                "controllers_written": report.controllers_written,
                "dropped_out_of_range": report.controllers_dropped_out_of_range,
                "dropped_lane_cap": report.controllers_dropped_lane_cap,
                "tempo_replaced": report.tempo_events > 0,
                "signature_replaced": report.time_signature_events > 0,
            })
            .to_string(),
            Err(failure) => serde_json::json!({
                "ok": false,
                "code": failure.code,
                "message": failure.message,
                "retryable": failure.retryable,
            })
            .to_string(),
        }
    }

    fn import_midi_file_inner(
        &self,
        path: &str,
    ) -> Result<NoteImportReport, NoteImportFailure> {
        if path.trim().is_empty() || path.contains('\0') {
            return Err(NoteImportFailure::new(
                "invalid_import_path",
                "MIDI import path is required",
            ));
        }
        let parsed = crate::midi_file::read_standard_midi(std::path::Path::new(path))
            .map_err(|error| NoteImportFailure::new("midi_parse_failed", error))?;
        let ppq = f64::from(parsed.ppq);
        let tracks = parsed
            .tracks
            .into_iter()
            .filter(|track| !track.notes.is_empty())
            .map(|track| ImportBeatTrack {
                name: track.name,
                // Same tick -> beat conversion as the notes below, so
                // controllers land on the identical timeline. Channel
                // is dropped here (lanes merge channels per kind).
                controllers: track
                    .controllers
                    .iter()
                    .map(|controller| ImportBeatController {
                        start_beat: controller.tick as f64 / ppq,
                        kind: match controller.kind {
                            crate::midi_file::ImportedMidiControllerKind::PitchBend => {
                                crate::project_contracts::ClipControllerKind::PitchBend
                            }
                            crate::midi_file::ImportedMidiControllerKind::Cc { number } => {
                                crate::project_contracts::ClipControllerKind::Cc { number }
                            }
                        },
                        value: controller.value,
                    })
                    .collect(),
                notes: track
                    .notes
                    .into_iter()
                    .map(|note| {
                        let start_beat = note.start_tick as f64 / ppq;
                        let length_beats =
                            (note.end_tick.saturating_sub(note.start_tick)) as f64 / ppq;
                        ImportBeatNote {
                            start_beat,
                            length_beats: length_beats.max(1.0 / ppq),
                            pitch: note.pitch.min(127),
                            velocity: note.velocity.clamp(1, 127),
                            midi_channel: note.midi_channel.min(15),
                            lyric: note.lyric,
                            grace: false,
                            hairpin: 0,
                            fermata: false,
                            volta: 0,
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
                            stem_up: None,
                            slur_start: false,
                            slur_end: false,
                        }
                    })
                    .collect(),
            })
            .collect::<Vec<_>>();
        Ok(self.import_parsed_notes(
            ParsedNoteImport {
                tracks,
                tempo: parsed.has_explicit_tempo_map.then_some(parsed.tempo_map),
                signatures: (!parsed.time_signature_map.is_empty())
                    .then_some(parsed.time_signature_map),
                key_signature_events: Vec::new(),
                chord_events: Vec::new(),
            },
            "Import MIDI",
        )?)
    }

    fn import_musicxml_file_inner(
        &self,
        path: &str,
    ) -> Result<NoteImportReport, NoteImportFailure> {
        if path.trim().is_empty() || path.contains('\0') {
            return Err(NoteImportFailure::new(
                "invalid_import_path",
                "MusicXML import path is required",
            ));
        }
        let score = crate::musicxml::read_musicxml(std::path::Path::new(path))
            .map_err(|error| NoteImportFailure::new("musicxml_parse_failed", error))?;
        // Batch 571: repeat range applies only after the import
        // transaction succeeds (below), so a refused import
        // leaves the current cycle untouched.
        let repeat_range = score.repeat_range;
        // Batch 589: every complete repeat pair, for authored
        // section import below (first pair also drives the cycle).
        let repeat_ranges = score.repeat_ranges.clone();
        let tracks = score
            .parts
            .into_iter()
            .filter(|part| !part.notes.is_empty())
            .map(|part| ImportBeatTrack {
                name: part.name,
                // MusicXML dynamics already fold into note velocities
                // in the parser; controller elements are out of scope.
                controllers: Vec::new(),
                notes: part
                    .notes
                    .into_iter()
                    .map(|note| ImportBeatNote {
                        start_beat: note.start_beat,
                        length_beats: note.length_beats,
                        pitch: note.pitch.min(127),
                        velocity: note.velocity.clamp(1, 127),
                        // The exporter writes the source MIDI channel as the
                        // MusicXML voice; mirror that on the way back in.
                        midi_channel: note.voice.min(15),
                        lyric: note.lyric,
                        grace: note.grace,
                        hairpin: note.hairpin,
                        fermata: note.fermata,
                        volta: note.volta,
                        breath: note.breath,
                        ottava: note.ottava,
                        ornament: note.ornament,
                        arpeggio: note.arpeggio,
                        tremolo: note.tremolo,
                        gliss_start: note.gliss_start,
                        gliss_end: note.gliss_end,
                        cue: note.cue,
                        harmonic: note.harmonic,
                        fingering: note.fingering,
                        let_ring: note.let_ring,
                        slash_head: note.slash_head,
                        string_number: note.string_number,
                        parenthesized: note.parenthesized,
                        stem_up: note.stem_up,
                        slur_start: note.slur_start,
                        slur_end: note.slur_end,
                    })
                    .collect(),
            })
            .collect::<Vec<_>>();
        let tempo = (!score.tempo_events.is_empty()).then_some(
            score
                .tempo_events
                .into_iter()
                .map(|event| crate::project_contracts::TempoEventContract {
                    beat: event.beat,
                    bpm: event.bpm,
                    ramp: false,
                })
                .collect::<Vec<_>>(),
        );
        let signatures = (!score.time_signatures.is_empty()).then_some(
            score
                .time_signatures
                .into_iter()
                .map(|event| {
                    crate::project_contracts::TimeSignatureEventContract {
                        beat: event.beat,
                        numerator: event.numerator,
                        denominator: event.denominator,
                    }
                })
                .collect::<Vec<_>>(),
        );
        let report = self.import_parsed_notes(
            ParsedNoteImport {
                tracks,
                tempo,
                signatures,
                key_signature_events: score.key_signature_events,
                chord_events: score
                    .chord_events
                    .iter()
                    .map(|event| crate::harmonic::ChordEvent {
                        tick: (event.beat * 960.0).round().max(0.0) as u64,
                        root: event.root,
                        intervals: event.intervals.clone(),
                        name: event.name.clone(),
                    })
                    .collect(),
            },
            "Import MusicXML Score",
        )?;
        // Batch 571: restore the imported repeat range as the
        // cycle (best-effort engine state, like other transport
        // settings; a refused setter leaves the cycle as-is).
        if let Some((start_beat, end_beat)) = repeat_range {
            if end_beat > start_beat {
                let _ = self.set_cycle_range(
                    self.beats_to_samples(start_beat),
                    self.beats_to_samples(end_beat),
                    true,
                );
                // Batch 572: the imported repeat also lands as an
                // authored section (best-effort: skipped when it
                // would overlap an existing authored section).
                // Batch 573: bulk-restore path — the import's own
                // undo transaction owns this change, so no repeat
                // history entry is recorded for it.
                // Batch 589: every later pair lands the same way.
                let mut sections: Vec<crate::project_contracts::RepeatSectionContract> =
                    serde_json::from_str(&self.repeat_sections_json()).unwrap_or_default();
                for &(range_start, range_end) in &repeat_ranges {
                    if range_end <= range_start {
                        continue;
                    }
                    if sections.iter().any(|existing| {
                        existing.start_beat < range_end && range_start < existing.end_beat
                    }) {
                        continue;
                    }
                    sections.push(crate::project_contracts::RepeatSectionContract {
                        id: sections.iter().map(|s| s.id).max().unwrap_or(0) + 1,
                        start_beat: range_start,
                        end_beat: range_end,
                    });
                }
                let _ = self.restore_repeat_sections_json(
                    &serde_json::to_string(&sections).unwrap_or_default(),
                );
            }
        }
        Ok(report)
    }

    /// Shared import transaction for both parsers. Everything that can
    /// fail cheaply (parse, emptiness, count ceilings, note validation
    /// fields) is checked before the transaction opens; every failure
    /// after that aborts it, so a refused import never leaves partial
    /// tracks, notes, or maps behind.
    fn import_parsed_notes(
        &self,
        parsed: ParsedNoteImport,
        undo_name: &str,
    ) -> Result<NoteImportReport, NoteImportFailure> {
        let note_count: usize = parsed.tracks.iter().map(|track| track.notes.len()).sum();
        if note_count == 0 {
            return Err(NoteImportFailure::new(
                "empty_import",
                "the file contains no notes to import",
            ));
        }
        let Some(engine) = self.engine_opt() else {
            return Err(NoteImportFailure::retryable(
                "engine_unavailable",
                "audio engine unavailable",
            ));
        };
        if engine.is_undo_transaction_active() {
            return Err(NoteImportFailure::retryable(
                "undo_transaction_active",
                "finish the current edit before importing",
            ));
        }
        let existing_notes = {
            let guard = self.scheduled_midi_notes.lock().map_err(|_| {
                NoteImportFailure::retryable(
                    "midi_state_unavailable",
                    "MIDI note state lock is poisoned",
                )
            })?;
            guard.len()
        };
        if existing_notes.saturating_add(note_count) > 100_000 {
            return Err(NoteImportFailure::new(
                "import_too_large",
                "importing would exceed the 100,000-note project limit",
            ));
        }
        for note in parsed.tracks.iter().flat_map(|track| &track.notes) {
            if !note.start_beat.is_finite()
                || note.start_beat < 0.0
                || !note.length_beats.is_finite()
                || note.length_beats <= 0.0
                || note.pitch > 127
                || note.velocity == 0
                || note.velocity > 127
                || note.midi_channel > 15
            {
                return Err(NoteImportFailure::new(
                    "invalid_imported_note",
                    "the file contains a note outside the supported range",
                ));
            }
        }

        // Clip-controller lanes are mirror swaps outside the native
        // undo/transaction machinery (see the module note): the
        // transaction abort below restores notes/rates but cannot
        // touch the mirror. Snapshot it here so every abort path
        // through `fail` leaves no lane residue behind.
        let controllers_snapshot = self.clip_controller_events_json();
        // Batch 465: the tonal state is outside the undo
        // transaction, so snapshot the previous key signature for
        // the abort path to restore (like the controller mirror).
        let previous_key_signature = self.key_signature();
        let previous_key_events = self.key_signature_events_json();
        self.begin_undo_transaction(undo_name);
        if !engine.is_undo_transaction_active() {
            return Err(NoteImportFailure::retryable(
                "transaction_rejected",
                "the import undo transaction could not be opened",
            ));
        }
        let fail = |failure: NoteImportFailure| {
            let _ = self.abort_undo_transaction();
            let _ = self.restore_clip_controller_events_json(&controllers_snapshot);
            let _ = self.restore_key_signature_events_json(&previous_key_events);
            let _ = self.set_key_signature(
                previous_key_signature.fifths,
                previous_key_signature.mode
                    == crate::project_contracts::KeySignatureMode::Minor,
            );
            failure
        };

        // Maps first: note beats convert to samples through the imported
        // tempo map when the file provided one.
        let tempo_events = match &parsed.tempo {
            Some(map) => {
                if !self.replace_tempo_map(map) || !self.tempo_map_matches(map) {
                    return Err(fail(NoteImportFailure::new(
                        "tempo_apply_failed",
                        "the file's tempo map could not be applied",
                    )));
                }
                map.len()
            }
            None => 0,
        };
        let time_signature_events = match &parsed.signatures {
            Some(map) if !map.is_empty() => {
                if !self.replace_signature_map(map) || !self.signature_map_matches(map) {
                    return Err(fail(NoteImportFailure::new(
                        "signature_apply_failed",
                        "the file's time-signature map could not be applied",
                    )));
                }
                map.len()
            }
            _ => 0,
        };
        // Batches 465/478: the file's key timeline (MusicXML
        // only) becomes the project timeline inside the same
        // transaction, and the derived project key follows the
        // signature at beat 0; the abort path above restores
        // both previous states.
        if !parsed.key_signature_events.is_empty() {
            let snapshot =
                serde_json::to_string(&parsed.key_signature_events).unwrap_or_default();
            let at_zero = crate::project_contracts::key_signature_at(
                &parsed.key_signature_events,
                0.0,
                previous_key_signature,
            );
            if !self.restore_key_signature_events_json(&snapshot)
                || !self.set_key_signature(
                    at_zero.fifths,
                    at_zero.mode == crate::project_contracts::KeySignatureMode::Minor,
                )
            {
                return Err(fail(NoteImportFailure::new(
                    "key_signature_apply_failed",
                    "the file's key signature could not be applied",
                )));
            }
        }

        let mut new_notes = Vec::with_capacity(note_count);
        let mut imported_track_ids: Vec<u32> = Vec::with_capacity(parsed.tracks.len());
        for track in &parsed.tracks {
            let track_id = self.add_midi_track();
            if track_id == 0 {
                return Err(fail(NoteImportFailure::retryable(
                    "track_creation_failed",
                    "a new MIDI track could not be created for the import",
                )));
            }
            let name = sanitize_import_name(&track.name);
            let name = if name.is_empty() {
                format!("Track {track_id}")
            } else {
                name
            };
            if !self.set_track_name(track_id, &name) {
                return Err(fail(NoteImportFailure::retryable(
                    "track_creation_failed",
                    "the imported track could not be named",
                )));
            }
            imported_track_ids.push(track_id);
            for note in &track.notes {
                let start_sample = self.beats_to_samples(note.start_beat);
                let end_sample = self.beats_to_samples(note.start_beat + note.length_beats);
                let contract = MidiNoteContract {
                    track_id,
                    region_id: 0,
                    pitch: note.pitch,
                    midi_channel: note.midi_channel,
                    articulation: 0,
                    velocity: note.velocity,
                    start_sample,
                    length_samples: end_sample.saturating_sub(start_sample).max(1),
                    lyric: sanitize_import_lyric(&note.lyric),
                    phoneme: String::new(),
                    pitch_curve_cents: Vec::new(),
                    vibrato_depth_cents: 0,
                    vibrato_rate_millihz: 5_000,
                    portamento_samples: 0,
                    probability: 100,
                    repeat_count: 1,
                    take_id: 0,
                    voice: 0,
                    grace: note.grace,
                    stem_up: note.stem_up,
                    fermata: note.fermata,
                    volta: note.volta,
                    slur_start: note.slur_start,
                    slur_end: note.slur_end,
                    hairpin: note.hairpin.min(4),
                    breath: note.breath,
                    ottava: note.ottava.min(4),
                    ornament: note.ornament.min(7),
                    arpeggio: note.arpeggio,
                    tremolo: note.tremolo,
                    gliss_start: note.gliss_start,
                    gliss_end: note.gliss_end,
                    cue: note.cue,
                    harmonic: note.harmonic,
                    fingering: note.fingering,
                    let_ring: note.let_ring,
                    slash_head: note.slash_head,
                    string_number: note.string_number,
                    parenthesized: note.parenthesized,
                    note_expression: Vec::new(),
                
                    muted: false,};
                if contract.validate().is_err() {
                    return Err(fail(NoteImportFailure::new(
                        "invalid_imported_note",
                        "an imported note could not be placed on the timeline",
                    )));
                }
                new_notes.push(contract);
            }
        }

        // Inside the named transaction the publish records into it, like
        // the region move/split siblings (`record_undo = true` under an
        // open transaction), so abort and the single Undo both work.
        let published = self.mutate_midi_note_contracts(true, |notes| {
            notes.extend(new_notes.iter().cloned());
            true
        });
        if !published {
            return Err(fail(NoteImportFailure::new(
                "note_publish_failed",
                "the imported notes could not be published to the timeline",
            )));
        }

        // Controller lanes, still inside the transaction window (the
        // new tracks exist in the layout now, which the lane setter
        // requires). Lane writes degrade per lane instead of failing
        // the import: an oversize lane was already skipped whole by
        // the planner, and a setter refusal (aggregate cap) counts
        // the same way. These mirror swaps are not undo-recorded —
        // see the snapshot/restore note above and the module header
        // for the exact undo semantics.
        let mut controllers_written = 0usize;
        let mut controllers_dropped_out_of_range = 0usize;
        let mut controllers_dropped_lane_cap = 0usize;
        for (track, track_id) in parsed.tracks.iter().zip(imported_track_ids.iter()) {
            if track.controllers.is_empty() {
                continue;
            }
            let planned = plan_import_controller_lanes(&track.controllers, &|beat| {
                self.beats_to_samples(beat)
            });
            controllers_dropped_out_of_range += planned.dropped_out_of_range;
            controllers_dropped_lane_cap += planned.dropped_lane_cap;
            for (kind, events) in planned.lanes {
                let rows: Vec<crate::project_contracts::ClipControllerEventContract> = events
                    .iter()
                    .map(|(sample, value)| {
                        crate::project_contracts::ClipControllerEventContract {
                            track_id: *track_id,
                            region_id: 0,
                            kind,
                            sample: *sample,
                            value: *value,
                        }
                    })
                    .collect();
                if self.set_clip_controller_events(*track_id, 0, kind, rows.clone()) {
                    controllers_written += rows.len();
                } else {
                    controllers_dropped_lane_cap += rows.len();
                }
            }
        }

        // Batch 505: chord-lane symbols merge in ONE chord-history
        // entry after the note publish (the chord stack is
        // separate from the native note transaction — declared;
        // a poisoned chord lock reports retryable with notes
        // already published, mirroring the controller-lane
        // degrade path's honesty boundary).
        if !parsed.chord_events.is_empty()
            && !self.merge_chord_events(parsed.chord_events.clone())
        {
            return Err(fail(NoteImportFailure::retryable(
                "chord_lane_unavailable",
                "the imported chord symbols could not be merged",
            )));
        }

        if !self.end_undo_transaction() {
            return Err(fail(NoteImportFailure::retryable(
                "transaction_commit_failed",
                "the import transaction could not be committed",
            )));
        }
        Ok(NoteImportReport {
            tracks: parsed.tracks.len(),
            notes: note_count,
            tempo_events,
            time_signature_events,
            controllers_written,
            controllers_dropped_out_of_range,
            controllers_dropped_lane_cap,
        })
    }

    /// Tempo-map edit handles for this import, mirroring
    /// `tempo_edit` (private to the tempo submodule): no engine or a
    /// zero tempo address means no map to replace.
    fn import_tempo_handles(&self) -> Option<EditHandles> {
        if self.engine_none() || self.tempo_state == 0 {
            return None;
        }
        Some(EditHandles {
            tempo: self.tempo_state as *mut _,
            undo: self.undo_state as *mut _,
            log: self.log_state as *const _,
            sample_rate: self
                .engine_opt()
                .map_or(0.0, |engine| engine.get_sample_rate()),
        })
    }

    /// Replaces the whole tempo map as ONE recorded action (the
    /// `tempo_write_transition` shape: apply the new list, then record
    /// prior/new whole-list replay closures). Per-event writes cannot
    /// undo a beat-0 replacement onto an empty map — the map refuses to
    /// drop its last event — whereas whole-list replay restores the
    /// prior list exactly (an empty prior map restores as its single
    /// default-BPM anchor event, which is what an untouched map means).
    /// Inside the import transaction this collects into the transaction,
    /// so abort and the single Undo both restore the prior map.
    fn replace_tempo_map(&self, map: &[crate::project_contracts::TempoEventContract]) -> bool {
        let Some(h) = self.import_tempo_handles() else {
            return false;
        };
        if !h.sample_rate.is_finite() || h.sample_rate <= 0.0 {
            return false;
        }
        let before = read_events(h.tempo);
        let current_bpm = f64::from(unsafe { crate::tempo::hirari_tempo_map_get_current_bpm(h.tempo) });
        let mut after: Vec<TempoEvent> = map
            .iter()
            .map(|event| TempoEvent {
                sample_pos: 0,
                bpm: event.bpm,
                ramp: event.ramp,
                world_beats: event.beat,
            })
            .collect();
        after.sort_by(|left, right| left.world_beats.total_cmp(&right.world_beats));
        // The whole-list writer anchors at beat 0; a file whose first
        // tempo event sits later keeps the prior beat-0 event (or the
        // map's current BPM when there was none) governing the intro.
        if after.first().is_none_or(|event| event.world_beats > 1.0e-9) {
            let (bpm, ramp) = before
                .first()
                .map_or((current_bpm, false), |event| (event.bpm, event.ramp));
            after.insert(
                0,
                TempoEvent {
                    sample_pos: 0,
                    bpm,
                    ramp,
                    world_beats: 0.0,
                },
            );
        } else if let Some(first) = after.first_mut() {
            first.world_beats = 0.0;
        }
        // The FFI writer refuses non-increasing beats; collapse exact
        // duplicates (last wins, as the parsers' own dedupes do).
        after.dedup_by(|later, earlier| {
            if beat_notes_match(later.world_beats, earlier.world_beats) {
                *earlier = *later;
                true
            } else {
                false
            }
        });
        if after.is_empty()
            || after.iter().any(|event| {
                !event.world_beats.is_finite()
                    || event.world_beats < 0.0
                    || !event.bpm.is_finite()
                    || !(20.0..=300.0).contains(&event.bpm)
            })
        {
            return false;
        }
        let undo_list = if before.is_empty() {
            vec![TempoEvent {
                sample_pos: 0,
                bpm: current_bpm,
                ramp: false,
                world_beats: 0.0,
            }]
        } else {
            before.clone()
        };
        if !replace_events(h, &after) {
            return false;
        }
        unsafe { crate::tempo::hirari_tempo_map_set_current_bpm(h.tempo, after[0].bpm as f32) };
        let undo_record = undo_list.clone();
        if record_applied_action(
            h,
            "Import Tempo Map".to_owned(),
            move || apply_tempo_transition(h, &undo_record),
            move || apply_tempo_transition(h, &after),
            false,
        ) {
            return true;
        }
        // The change is applied but unrecorded: put the prior list back
        // by hand so the caller's transaction abort sees a clean map.
        apply_tempo_transition(h, &undo_list);
        false
    }
}
