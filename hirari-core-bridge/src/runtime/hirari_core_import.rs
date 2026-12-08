// SMF (`.mid`/`.midi`) and MusicXML (`.musicxml`/`.xml`/`.mxl`) file
// import into the live project.
//
// The parsers (`crate::midi_file::read_standard_midi`,
// `crate::musicxml::read_musicxml`) were complete but caller-less; this is
// their entry point. Each parser track/part with notes becomes one new
// MIDI track carrying track-scoped notes (`region_id: 0`), the same shape
// the DAWproject importer produces for MIDI clips
// (`dawproject_import_media.rs`) — there is no media-less region type to
// hang a clip on, and `add_region` would try to decode the score file as
// audio. Parser tracks without notes (e.g. an SMF conductor track) are
// skipped; a file with no notes at all is refused before anything is
// created.
//
// Tempo/meter policy (the in-tree precedent is DAWproject import, which
// replaces the whole project including its tempo map): where the parser
// explicitly provides a tempo map (SMF `has_explicit_tempo_map`; MusicXML
// `<sound tempo>` events) or a signature map, it replaces the project's
// map inside the same single undo transaction, and imported note beats
// are converted to samples through the NEW map so they land at their
// file-intended absolute times. Existing sample-based material does not
// move in samples; only its beat interpretation changes, and one Undo
// restores the prior maps together with removing the imported tracks and
// notes. Where the parser provides no map, the project's map is kept and
// notes are converted through it at face beats.
//
// Controller drop, explicit: the SMF parser keeps only notes+lyrics —
// CC/pitch-bend/programme events are parsed-and-discarded inside
// `midi_file.rs` and it exposes no controller counts, so this import
// cannot even report them. There is likewise no clip controller storage
// to import them into today (controller lanes are a later batch). V1 is
// therefore notes + tempo map + signature map only; do not read the
// absence of a controller field in the report as "no controllers were
// dropped".

/// Counts returned by a successful MIDI/MusicXML import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteImportReport {
    /// Tracks created (parser tracks/parts that carried notes).
    pub tracks: usize,
    /// Notes appended across those tracks.
    pub notes: usize,
    /// Tempo events applied from the file (0 when the project's map was kept).
    pub tempo_events: usize,
    /// Time-signature events applied from the file (0 when kept).
    pub time_signature_events: usize,
}

#[derive(Debug)]
struct NoteImportFailure {
    code: &'static str,
    message: String,
    retryable: bool,
}

impl NoteImportFailure {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: false,
        }
    }

    fn retryable(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: true,
        }
    }
}

/// One imported note in beat space, before track ids and sample conversion.
struct ImportBeatNote {
    start_beat: f64,
    length_beats: f64,
    pitch: u8,
    velocity: u8,
    midi_channel: u8,
    lyric: String,
}

struct ImportBeatTrack {
    name: String,
    notes: Vec<ImportBeatNote>,
}

/// Both parsers normalized to beat space. `tempo`/`signatures` are `Some`
/// only when the parser explicitly provided that map.
struct ParsedNoteImport {
    tracks: Vec<ImportBeatTrack>,
    tempo: Option<Vec<crate::project_contracts::TempoEventContract>>,
    signatures: Option<Vec<crate::project_contracts::TimeSignatureEventContract>>,
}

fn sanitize_import_name(name: &str) -> String {
    name.chars()
        .filter(|character| !character.is_control())
        .take(64)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn sanitize_import_lyric(lyric: &str) -> String {
    lyric
        .chars()
        .filter(|character| !character.is_control() || *character == '\n')
        .take(1024)
        .collect()
}

fn beat_notes_match(left: f64, right: f64) -> bool {
    (left - right).abs() < 1.0e-6
}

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
        let tracks = score
            .parts
            .into_iter()
            .filter(|part| !part.notes.is_empty())
            .map(|part| ImportBeatTrack {
                name: part.name,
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
        self.import_parsed_notes(
            ParsedNoteImport {
                tracks,
                tempo,
                signatures,
            },
            "Import MusicXML Score",
        )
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

        self.begin_undo_transaction(undo_name);
        if !engine.is_undo_transaction_active() {
            return Err(NoteImportFailure::retryable(
                "transaction_rejected",
                "the import undo transaction could not be opened",
            ));
        }
        let fail = |failure: NoteImportFailure| {
            let _ = self.abort_undo_transaction();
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

        let mut new_notes = Vec::with_capacity(note_count);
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
                };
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

    fn tempo_map_matches(&self, expected: &[crate::project_contracts::TempoEventContract]) -> bool {
        let packed = self.tempo_read_events();
        if !packed.len().is_multiple_of(3) {
            return false;
        }
        let actual = packed
            .as_chunks::<3>()
            .0
            .iter()
            .map(|event| (event[0], event[1], event[2] != 0.0))
            .collect::<Vec<_>>();
        // A file whose first tempo event is above beat 0 keeps the
        // project's beat-0 event, so allow exactly that one extra.
        let first_beat = expected.first().map(|event| event.beat).unwrap_or(0.0);
        let allowance = usize::from(first_beat > 0.0);
        if actual.len() > expected.len().saturating_add(allowance) {
            return false;
        }
        expected.iter().all(|event| {
            actual.iter().any(|(beat, bpm, ramp)| {
                (beat - event.beat).abs() < 1.0e-3
                    && (bpm - event.bpm).abs() < 1.0e-2
                    && *ramp == event.ramp
            })
        })
    }

    /// Signature-map counterpart of [`Self::replace_tempo_map`]: the
    /// whole list is cleared and rewritten as one recorded action, so
    /// undo restores the prior signatures (an empty prior list restores
    /// by clearing back to the map's default signature).
    fn replace_signature_map(
        &self,
        map: &[crate::project_contracts::TimeSignatureEventContract],
    ) -> bool {
        let Some(h) = self.import_tempo_handles() else {
            return false;
        };
        if !h.sample_rate.is_finite() || h.sample_rate <= 0.0 {
            return false;
        }
        fn apply_signatures(h: EditHandles, signatures: &[SignatureEvent]) {
            unsafe {
                crate::tempo::hirari_tempo_map_clear_time_signatures(h.tempo);
                for event in signatures {
                    crate::tempo::hirari_tempo_map_add_time_signature(
                        h.tempo,
                        event.beat,
                        event.numerator,
                        event.denominator,
                        h.sample_rate,
                    );
                }
            }
        }
        let before = read_signatures(h.tempo);
        let mut after: Vec<SignatureEvent> = map
            .iter()
            .map(|event| SignatureEvent {
                sample_pos: 0,
                numerator: event.numerator,
                denominator: event.denominator,
                beat: event.beat,
            })
            .collect();
        after.sort_by(|left, right| left.beat.total_cmp(&right.beat));
        after.dedup_by(|later, earlier| {
            if beat_notes_match(later.beat, earlier.beat) {
                *earlier = *later;
                true
            } else {
                false
            }
        });
        if after.is_empty()
            || after.iter().any(|event| {
                !event.beat.is_finite()
                    || event.beat < 0.0
                    || event.numerator == 0
                    || event.numerator > 32
                    || !matches!(event.denominator, 1 | 2 | 4 | 8 | 16 | 32)
            })
        {
            return false;
        }
        apply_signatures(h, &after);
        let undo_record = before.clone();
        if record_applied_action(
            h,
            "Import Time Signature Map".to_owned(),
            move || apply_signatures(h, &undo_record),
            move || apply_signatures(h, &after),
            false,
        ) {
            return true;
        }
        // Applied but unrecorded: restore the prior list by hand so the
        // caller's transaction abort sees a clean map.
        apply_signatures(h, &before);
        false
    }

    fn signature_map_matches(
        &self,
        expected: &[crate::project_contracts::TimeSignatureEventContract],
    ) -> bool {
        let packed = self.tempo_read_signatures();
        if !packed.len().is_multiple_of(3) {
            return false;
        }
        let actual = packed
            .as_chunks::<3>()
            .0
            .iter()
            .map(|event| (event[0], event[1], event[2]))
            .collect::<Vec<_>>();
        let first_beat = expected.first().map(|event| event.beat).unwrap_or(0.0);
        let allowance = usize::from(first_beat > 0.0);
        if actual.len() > expected.len().saturating_add(allowance) {
            return false;
        }
        expected.iter().all(|event| {
            actual.iter().any(|(beat, numerator, denominator)| {
                (beat - event.beat).abs() < 1.0e-3
                    && *numerator == f64::from(event.numerator)
                    && *denominator == f64::from(event.denominator)
            })
        })
    }
}

#[cfg(test)]
mod import_tests {
    use super::*;

    fn vlq(mut value: u32) -> Vec<u8> {
        let mut bytes = vec![(value & 0x7f) as u8];
        value >>= 7;
        while value != 0 {
            bytes.push(((value & 0x7f) as u8) | 0x80);
            value >>= 7;
        }
        bytes.reverse();
        bytes
    }

    fn track_chunk(events: &[u8]) -> Vec<u8> {
        let mut chunk = Vec::new();
        chunk.extend_from_slice(b"MTrk");
        chunk.extend_from_slice(&(events.len() as u32).to_be_bytes());
        chunk.extend_from_slice(events);
        chunk
    }

    fn meta(delta: u32, kind: u8, data: &[u8]) -> Vec<u8> {
        let mut out = vlq(delta);
        out.extend_from_slice(&[0xff, kind]);
        out.extend_from_slice(&vlq(data.len() as u32));
        out.extend_from_slice(data);
        out
    }

    fn note_on(delta: u32, pitch: u8, velocity: u8) -> Vec<u8> {
        let mut out = vlq(delta);
        out.extend_from_slice(&[0x90, pitch, velocity]);
        out
    }

    fn note_off(delta: u32, pitch: u8) -> Vec<u8> {
        let mut out = vlq(delta);
        out.extend_from_slice(&[0x80, pitch, 0]);
        out
    }

    fn smf_header(format: u16, tracks: u16, division: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"MThd");
        out.extend_from_slice(&6u32.to_be_bytes());
        out.extend_from_slice(&format.to_be_bytes());
        out.extend_from_slice(&tracks.to_be_bytes());
        out.extend_from_slice(&division.to_be_bytes());
        out
    }

    /// Format-1 SMF: conductor (90 BPM + 3/4 at beat 0) and a "Lead"
    /// track with a lyric and two notes (ticks at PPQ 480).
    fn smf_two_notes() -> Vec<u8> {
        let mut conductor = Vec::new();
        conductor.extend(meta(0, 0x51, &[0x0a, 0x2c, 0x2b])); // 666,667 us = ~90 BPM
        conductor.extend(meta(0, 0x58, &[3, 2, 24, 8])); // 3/4
        conductor.extend(meta(0, 0x2f, &[]));
        let mut lead = Vec::new();
        lead.extend(meta(0, 0x03, b"Lead"));
        lead.extend(meta(0, 0x05, b"la"));
        lead.extend(note_on(0, 60, 100));
        lead.extend(note_off(480, 60));
        lead.extend(note_on(0, 64, 90));
        lead.extend(note_off(240, 64));
        lead.extend(meta(0, 0x2f, &[]));
        let mut out = smf_header(1, 2, 480);
        out.extend(track_chunk(&conductor));
        out.extend(track_chunk(&lead));
        out
    }

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "hirari-import-test-{}-{name}",
            std::process::id()
        ))
    }

    fn layout_tracks(core: &HirariCore) -> serde_json::Value {
        serde_json::from_str(&core.get_project_layout_json()).expect("layout must parse")
    }

    #[test]
    fn midi_import_creates_track_notes_and_maps_in_one_undo() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let path = temp_path("two-notes.mid");
        std::fs::write(&path, smf_two_notes()).expect("fixture must write");
        let undo_before = core.undo_depth();

        let report = core
            .import_midi_file(path.to_str().unwrap())
            .expect("MIDI import must succeed");
        assert_eq!(report.tracks, 1, "only the Lead track carries notes");
        assert_eq!(report.notes, 2);
        assert_eq!(report.tempo_events, 1);
        assert_eq!(report.time_signature_events, 1);

        let layout = layout_tracks(&core);
        let tracks = layout.as_array().expect("layout tracks");
        let lead = tracks
            .iter()
            .find(|track| track.get("name").and_then(serde_json::Value::as_str) == Some("Lead"))
            .expect("imported track must keep the parser name");
        assert_eq!(
            lead.get("type").and_then(serde_json::Value::as_str),
            Some("Midi")
        );

        let notes: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        let notes = notes.as_array().expect("notes array");
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0]["pitch"], 60);
        assert_eq!(notes[0]["lyric"], "la");
        assert_eq!(notes[1]["pitch"], 64);
        let first_start = notes[0]["start_sample"].as_u64().unwrap();
        assert_eq!(first_start, 0);
        let second_start = notes[1]["start_sample"].as_u64().unwrap();
        let second_beat = core.samples_to_beats(second_start);
        assert!((second_beat - 1.0).abs() < 1.0e-3, "second note at beat 1: {second_beat}");

        let packed_tempo = core.tempo_read_events();
        assert_eq!(packed_tempo.len() % 3, 0);
        let bpm = packed_tempo[1];
        assert!((bpm - 90.0).abs() < 0.01, "tempo map applied: {bpm}");
        let packed_sig = core.tempo_read_signatures();
        assert_eq!(packed_sig.len(), 3);
        assert_eq!(packed_sig[1], 3.0);
        assert_eq!(packed_sig[2], 4.0);

        assert_eq!(
            core.undo_depth(),
            undo_before + 1,
            "the whole import is one undo entry"
        );
        core.undo();
        assert_eq!(core.undo_depth(), undo_before);
        let notes_after_undo: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON after undo");
        assert!(
            notes_after_undo.as_array().is_some_and(|notes| notes.is_empty()),
            "one undo removes the imported notes: {notes_after_undo}"
        );
        let layout_after = layout_tracks(&core);
        assert!(
            layout_after
                .as_array()
                .is_none_or(|tracks| tracks
                    .iter()
                    .all(|track| track.get("name").and_then(serde_json::Value::as_str)
                        != Some("Lead"))),
            "one undo removes the imported track"
        );
        let bpm_after_undo = core.tempo_read_events()[1];
        assert!(
            (bpm_after_undo - 120.0).abs() < 0.5,
            "one undo restores the prior tempo, got {bpm_after_undo}"
        );
        let sig_after_undo = core.tempo_read_signatures();
        assert!(
            sig_after_undo.is_empty()
                || (sig_after_undo.len() == 3 && sig_after_undo[1] == 4.0 && sig_after_undo[2] == 4.0),
            "one undo restores the prior signature (default 4/4 or none): {sig_after_undo:?}"
        );

        core.redo();
        let notes_after_redo: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON after redo");
        assert_eq!(notes_after_redo.as_array().map(Vec::len), Some(2));

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn midi_import_refuses_empty_file_and_parse_failures_without_tracks() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let tracks_before = layout_tracks(&core)
            .as_array()
            .map(Vec::len)
            .unwrap_or_default();
        let undo_before = core.undo_depth();

        // Conductor-only SMF: tempo but no notes anywhere.
        let mut conductor = Vec::new();
        conductor.extend(meta(0, 0x51, &[0x07, 0xa1, 0x20])); // 500,000 us = 120 BPM
        conductor.extend(meta(0, 0x2f, &[]));
        let mut bytes = smf_header(0, 1, 480);
        bytes.extend(track_chunk(&conductor));
        let empty_path = temp_path("empty.mid");
        std::fs::write(&empty_path, &bytes).expect("fixture must write");
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.import_midi_file_diagnostic_json(empty_path.to_str().unwrap()),
        )
        .expect("diagnostic must parse");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "empty_import");

        let garbage_path = temp_path("garbage.mid");
        std::fs::write(&garbage_path, b"not midi at all").expect("fixture must write");
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.import_midi_file_diagnostic_json(garbage_path.to_str().unwrap()),
        )
        .expect("diagnostic must parse");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "midi_parse_failed");

        let tracks_after = layout_tracks(&core)
            .as_array()
            .map(Vec::len)
            .unwrap_or_default();
        assert_eq!(tracks_after, tracks_before, "refusals create no tracks");
        assert_eq!(core.undo_depth(), undo_before, "refusals record no undo");

        let _ = std::fs::remove_file(&empty_path);
        let _ = std::fs::remove_file(&garbage_path);
    }

    #[test]
    fn midi_import_refuses_inside_an_open_undo_transaction() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let path = temp_path("nested.mid");
        std::fs::write(&path, smf_two_notes()).expect("fixture must write");

        core.begin_undo_transaction("Edit MIDI Notes");
        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.import_midi_file_diagnostic_json(path.to_str().unwrap()),
        )
        .expect("diagnostic must parse");
        assert_eq!(diagnostic["ok"], false);
        assert_eq!(diagnostic["code"], "undo_transaction_active");
        assert!(core.abort_undo_transaction());

        // The refusal did not consume the transaction machinery: the
        // same import succeeds once the outer transaction is gone.
        assert!(core.import_midi_file(path.to_str().unwrap()).is_ok());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn musicxml_import_creates_notes_and_tempo_from_inline_xml() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<direction><direction-type><words>Tempo</words></direction-type><sound tempo="140"/></direction>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>1</duration><voice>1</voice><lyric><text>hi</text></lyric></note>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>2</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let path = temp_path("score.musicxml");
        std::fs::write(&path, xml).expect("fixture must write");

        let report = core
            .import_musicxml_file(path.to_str().unwrap())
            .expect("MusicXML import must succeed");
        assert_eq!(report.tracks, 1);
        assert_eq!(report.notes, 2);
        assert_eq!(report.tempo_events, 1);
        assert_eq!(report.time_signature_events, 1);

        let layout = layout_tracks(&core);
        assert!(
            layout
                .as_array()
                .is_some_and(|tracks| tracks.iter().any(|track| track
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    == Some("Piano"))),
            "part name becomes the track name"
        );
        let notes: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        let notes = notes.as_array().expect("notes array");
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0]["pitch"], 60);
        assert_eq!(notes[0]["lyric"], "hi");
        assert_eq!(notes[1]["pitch"], 64);
        let second_beat = core.samples_to_beats(notes[1]["start_sample"].as_u64().unwrap());
        assert!((second_beat - 1.0).abs() < 1.0e-3, "second note at beat 1: {second_beat}");

        let bpm = core.tempo_read_events()[1];
        assert!((bpm - 140.0).abs() < 0.01, "score tempo applied: {bpm}");

        core.undo();
        let notes_after: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON after undo");
        assert!(
            notes_after.as_array().is_some_and(|notes| notes.is_empty()),
            "one undo removes the MusicXML import"
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn musicxml_import_reads_compressed_mxl_exports() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let parts = vec![crate::musicxml::MusicXmlExportPart {
            name: "Strings".to_owned(),
            notes: vec![crate::musicxml::MusicXmlExportNote {
                start_beat: 0.0,
                length_beats: 1.0,
                pitch: 67,
                velocity: 90,
                voice: 0,
                lyric: String::new(),
            }],
        }];
        let bytes = crate::musicxml::export_musicxml_mxl(&parts, &[], &[], "Mxl Import")
            .expect("mxl fixture must export");
        let path = temp_path("score.mxl");
        std::fs::write(&path, &bytes).expect("fixture must write");

        let report = core
            .import_musicxml_file(path.to_str().unwrap())
            .expect(".mxl import must succeed");
        assert_eq!(report.tracks, 1);
        assert_eq!(report.notes, 1);
        let notes: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        let notes = notes.as_array().expect("notes array");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["pitch"], 67);

        let _ = std::fs::remove_file(&path);
    }
}
