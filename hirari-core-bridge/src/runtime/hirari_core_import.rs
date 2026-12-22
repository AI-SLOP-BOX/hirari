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
// Controllers (SMF only): the parser retains CC and pitch-bend events
// per track (`midi_file::ImportedMidiController`); this import writes
// them, inside the same transaction window, as track-scoped
// (`region_id: 0`) clip-controller lanes through the F5 whole-lane
// setter — one pitch-bend lane plus one lane per CC number present.
// Lanes are channel-less storage, so channels merge per kind and the
// last event at a sample wins (the setter's own dedupe). Out-of-range
// values (impossible from a real SMF, whose 7-bit data validation
// bounds them, but checked anyway) are dropped and counted, never
// clamped; a lane over the per-lane cap is skipped whole and counted,
// and the notes import still succeeds. Programme changes have no lane
// kind and stay discarded, as do controllers on note-less tracks
// (skipped with the track, per the policy above). MusicXML imports
// carry no controllers: its dynamics already fold into note velocities
// in the parser, and controller elements there are out of scope.
//
// Undo truth for controllers, explicit: F5 lanes are bridge-mirror
// swaps that are deliberately NOT recorded in the native undo history
// and NOT part of the MIDI authoring sidecar (the transaction
// baseline/history carry notes + vibrato rates only; see the module
// note in `hirari_core_engine_midi_io.rs`). This import therefore
// cannot make the post-commit Undo remove lane rows — undoing an
// import removes its tracks, notes, and maps, while the imported
// lanes stay stranded in the mirror keyed to the removed track ids
// (the same documented contract as hitpoints and duplicated-region
// clones: save-time document assembly filters rows whose track is
// gone, and the intact mirror lets a redo reattach them). What this
// import DOES control is its own abort path: the pre-import mirror is
// snapshotted and restored on every transaction abort, so a refused
// import leaves no lane residue. Do not claim "one undo removes
// controllers" — the test below asserts the actual semantics.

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
    /// Clip-controller events actually written into lanes (0 for
    /// MusicXML, which carries none). Post-dedupe count: events that
    /// share a lane and sample collapse last-wins before writing.
    pub controllers_written: usize,
    /// Controller events dropped for falling outside the F5 contract
    /// ranges (pitch bend `-8192..=8191`, CC value `0..=127`, CC
    /// number `0..=127`, finite non-negative beat). Always 0 for a
    /// real SMF — the parser's 7-bit data validation bounds events
    /// before this import ever sees them — but counted honestly
    /// instead of clamping if a future parser admits more.
    pub controllers_dropped_out_of_range: usize,
    /// Controller events not written because their lane exceeded the
    /// F5 per-lane cap (skipped whole, mirroring the setter's
    /// refuse-whole-lane behavior) or the setter refused the lane
    /// (aggregate cap). The notes import still succeeds.
    pub controllers_dropped_lane_cap: usize,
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
    grace: bool,
    /// Hairpin span role (batch 500; MusicXML wedges only —
    /// MIDI import leaves 0).
    hairpin: u8,
    /// Notation flags (batch 501; MusicXML `<notations>` only —
    /// MIDI import leaves them false).
    fermata: bool,
    /// Volta ending role (batch 568; MusicXML endings only —
    /// MIDI import leaves 0).
    volta: u8,
    breath: bool,
    slur_start: bool,
    slur_end: bool,
    /// Ottava role (batch 503; MusicXML octave-change only —
    /// MIDI import leaves 0).
    ottava: u8,
    /// Ornament mark (batch 512; MusicXML ornaments only —
    /// MIDI import leaves 0).
    ornament: u8,
    /// Arpeggio mark (batch 514; MusicXML arpeggiate only —
    /// MIDI import leaves false).
    arpeggio: bool,
    /// Tremolo slash count (batch 516; MusicXML tremolo only —
    /// MIDI import leaves 0).
    tremolo: u8,
    /// Glissando span start/end (batch 517; MusicXML glissando
    /// only — MIDI import leaves false).
    gliss_start: bool,
    gliss_end: bool,
    /// Cue note (batch 518; MusicXML cue only — MIDI import
    /// leaves false).
    cue: bool,
    /// Harmonic notehead (batch 519; MusicXML notehead only —
    /// MIDI import leaves false).
    harmonic: bool,
    /// Fingering digit (batch 522; MusicXML fingering only —
    /// MIDI import leaves 0).
    fingering: u8,
    /// Laissez-vibrer mark (batch 526; MusicXML only — MIDI
    /// import leaves false).
    let_ring: bool,
    /// Slash notehead (batch 531; MusicXML notehead only —
    /// MIDI import leaves false).
    slash_head: bool,
    /// String number (batch 532; MusicXML technical string
    /// element only — MIDI import leaves 0).
    string_number: u8,
    /// Parenthesized mark (MusicXML notehead only —
    /// MIDI import leaves false).
    parenthesized: bool,
    /// Stem direction override (MusicXML `<stem>` only —
    /// MIDI import leaves None).
    stem_up: Option<bool>,
}

struct ImportBeatTrack {
    name: String,
    notes: Vec<ImportBeatNote>,
    /// Beat-space controllers (SMF only; empty for MusicXML). Channel
    /// is intentionally dropped here: clip-controller lanes are
    /// channel-less, so merging happens at lane-build time.
    controllers: Vec<ImportBeatController>,
}

/// One imported controller event in beat space, before sample
/// conversion and lane grouping.
struct ImportBeatController {
    start_beat: f64,
    kind: crate::project_contracts::ClipControllerKind,
    value: i32,
}

/// Result of grouping one track's beat-space controllers into lanes:
/// `(kind, [(sample, value)])` pairs in canonical (kind, sample)
/// order, already deduped last-wins per sample, plus the drop counts.
struct PlannedControllerLanes {
    lanes: Vec<(
        crate::project_contracts::ClipControllerKind,
        Vec<(u64, i32)>,
    )>,
    dropped_out_of_range: usize,
    dropped_lane_cap: usize,
}

/// Validates, sample-converts, dedupes, and caps one track's
/// controllers into setter-ready lanes. Out-of-range events drop
/// (counted, never clamped); duplicate samples collapse last-wins in
/// input order, matching the F5 setter; a lane whose deduped length
/// exceeds the per-lane cap is skipped whole (counted), mirroring the
/// setter's refuse-whole-lane behavior — lanes the setter still
/// refuses (aggregate cap) are counted by the caller.
fn plan_import_controller_lanes(
    controllers: &[ImportBeatController],
    sample_of: &dyn Fn(f64) -> u64,
) -> PlannedControllerLanes {
    use crate::project_contracts::ClipControllerKind;
    let mut by_lane_sample =
        std::collections::BTreeMap::<(ClipControllerKind, u64), i32>::new();
    let mut dropped_out_of_range = 0usize;
    for controller in controllers {
        let in_range = controller.start_beat.is_finite()
            && controller.start_beat >= 0.0
            && match controller.kind {
                ClipControllerKind::PitchBend => (-8192..=8191).contains(&controller.value),
                ClipControllerKind::Cc { number } => {
                    number <= 127 && (0..=127).contains(&controller.value)
                }
            };
        if !in_range {
            dropped_out_of_range += 1;
            continue;
        }
        by_lane_sample.insert(
            (controller.kind, sample_of(controller.start_beat)),
            controller.value,
        );
    }
    let mut lanes: Vec<(ClipControllerKind, Vec<(u64, i32)>)> = Vec::new();
    let mut dropped_lane_cap = 0usize;
    // BTreeMap iteration is (kind, sample)-sorted, so lanes come out
    // grouped and sample-ordered in one pass.
    for ((kind, sample), value) in by_lane_sample {
        match lanes.last_mut() {
            Some((lane_kind, events)) if *lane_kind == kind => events.push((sample, value)),
            _ => lanes.push((kind, vec![(sample, value)])),
        }
    }
    lanes.retain(|(_, events)| {
        if events.len() > crate::project::MAX_PROJECT_CLIP_CONTROLLER_EVENTS_PER_LANE {
            dropped_lane_cap += events.len();
            false
        } else {
            true
        }
    });
    PlannedControllerLanes {
        lanes,
        dropped_out_of_range,
        dropped_lane_cap,
    }
}

/// Both parsers normalized to beat space. `tempo`/`signatures` are `Some`
/// only when the parser explicitly provided that map.
struct ParsedNoteImport {
    tracks: Vec<ImportBeatTrack>,
    tempo: Option<Vec<crate::project_contracts::TempoEventContract>>,
    signatures: Option<Vec<crate::project_contracts::TimeSignatureEventContract>>,
    /// MusicXML only (batch 465): SMF carries no key signature.
    key_signature_events: Vec<crate::project_contracts::KeySignatureEventContract>,
    /// MusicXML only (batch 505): chord-lane symbols from
    /// `<harmony>` elements; SMF carries none.
    chord_events: Vec<crate::harmonic::ChordEvent>,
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
            // Replay must pass the map's CURRENT recorded rate, not the
            // `h.sample_rate` captured at import time: after a sample-rate
            // switch rescales the map, the captured rate is stale, and the
            // FFI mutator would convert beats at that stale rate (wrong
            // anchors) AND store it as the map's rate authority,
            // re-poisoning every later rescale (round-23 audit, cf. the
            // tempo-module `apply_signature`). Beats are rate-independent,
            // so no sample-position conversion is needed here -- the FFI
            // converts beat -> sample at the passed rate. The initial
            // application and the abort restore below go through this same
            // helper, where the replay rate coincides with the live rate
            // (or the map's recorded authority when one exists).
            let rate = replay_sample_rate(h);
            unsafe {
                crate::tempo::hirari_tempo_map_clear_time_signatures(h.tempo);
                for event in signatures {
                    crate::tempo::hirari_tempo_map_add_time_signature(
                        h.tempo,
                        event.beat,
                        event.numerator,
                        event.denominator,
                        rate,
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

    /// Format-1 SMF: 120 BPM conductor with 3/4 at beat 0 and 6/8 at
    /// beat 8 (3840 ticks at PPQ 480), plus one Lead note. The beat-8
    /// signature is what makes a stale-rate replay observable: at 120 BPM
    /// beat 8 is 4 seconds of audio, i.e. 176,400 samples at 44.1 kHz and
    /// 192,000 at 48 kHz.
    fn smf_signatures_at_beat8() -> Vec<u8> {
        let mut conductor = Vec::new();
        conductor.extend(meta(0, 0x51, &[0x07, 0xa1, 0x20])); // 500,000 us = 120 BPM
        conductor.extend(meta(0, 0x58, &[3, 2, 24, 8])); // 3/4 at beat 0
        conductor.extend(meta(3840, 0x58, &[6, 3, 24, 8])); // 6/8 at beat 8
        conductor.extend(meta(0, 0x2f, &[]));
        let mut lead = Vec::new();
        lead.extend(meta(0, 0x03, b"Lead"));
        lead.extend(note_on(0, 60, 100));
        lead.extend(note_off(480, 60));
        lead.extend(meta(0, 0x2f, &[]));
        let mut out = smf_header(1, 2, 480);
        out.extend(track_chunk(&conductor));
        out.extend(track_chunk(&lead));
        out
    }

    fn bend(delta: u32, status_channel: u8, raw: u16) -> Vec<u8> {
        let mut out = vlq(delta);
        out.extend_from_slice(&[
            0xe0 | status_channel,
            (raw & 0x7f) as u8,
            ((raw >> 7) & 0x7f) as u8,
        ]);
        out
    }

    fn cc(delta: u32, number: u8, value: u8) -> Vec<u8> {
        let mut out = vlq(delta);
        out.extend_from_slice(&[0xb0, number, value]);
        out
    }

    /// Format-1 SMF at 120 BPM: conductor plus a "Lead" track carrying
    /// bend/CC1/CC11 around two notes (PPQ 480, so tick 480 = beat 1).
    /// The second CC1 rides running status off the preceding CC11.
    fn smf_with_controllers() -> Vec<u8> {
        let mut conductor = Vec::new();
        conductor.extend(meta(0, 0x51, &[0x07, 0xa1, 0x20])); // 500,000 us = 120 BPM
        conductor.extend(meta(0, 0x2f, &[]));
        let mut lead = Vec::new();
        lead.extend(meta(0, 0x03, b"Lead"));
        lead.extend(bend(0, 0, 8192)); // center, value 0 at beat 0
        lead.extend(cc(0, 1, 42)); // CC1 = 42 at beat 0
        lead.extend(note_on(0, 60, 100));
        lead.extend(note_off(480, 60));
        lead.extend(cc(0, 11, 99)); // CC11 = 99 at beat 1
        // Running status: reuses the 0xb0 above, so this is CC1 = 43.
        lead.extend(vlq(240));
        lead.extend_from_slice(&[1, 43]); // at beat 1.5
        lead.extend(bend(0, 0, 12288)); // value 4096 at beat 1.5
        lead.extend(note_on(0, 64, 90));
        lead.extend(note_off(480, 64));
        lead.extend(meta(0, 0x2f, &[]));
        let mut out = smf_header(1, 2, 480);
        out.extend(track_chunk(&conductor));
        out.extend(track_chunk(&lead));
        out
    }

    fn imported_track_id(core: &HirariCore, name: &str) -> u32 {
        layout_tracks(core)
            .as_array()
            .expect("layout tracks")
            .iter()
            .find(|track| track.get("name").and_then(serde_json::Value::as_str) == Some(name))
            .unwrap_or_else(|| panic!("imported track {name} must exist"))
            .get("id")
            .and_then(serde_json::Value::as_u64)
            .expect("track id") as u32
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
        assert_eq!(report.controllers_written, 0, "fixture carries no controllers");
        assert_eq!(report.controllers_dropped_out_of_range, 0);
        assert_eq!(report.controllers_dropped_lane_cap, 0);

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

    /// Round-23 audit P2#5 regression: the import's signature replay passed
    /// the sample rate captured at import time to the FFI mutator. After a
    /// sample-rate switch rescaled the map to 48 kHz, Undo/Redo therefore
    /// recomputed signature anchors at 44.1 kHz against tempo events in
    /// 48 kHz units AND stored the stale 44.1 kHz as the map's recorded
    /// rate, so a later rescale back no-oped at the wrong positions.
    /// Replay must resolve beats at the map's current recorded rate, like
    /// the tempo-module replay closures. The prior map carries a 5/4 at
    /// beat 4 (2 s at the default 120 BPM) so the Undo leg is observable
    /// too, not just Redo: 88,200 @ 44.1 kHz vs 96,000 @ 48 kHz.
    #[test]
    fn midi_import_signature_replay_uses_rescaled_rate_after_rate_switch() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let tempo = core.tempo_state as *mut std::ffi::c_void;
        let recorded_rate = || crate::tempo::recorded_sample_rate(tempo);
        let signature = |beat: f64| signature_at(tempo, beat);

        // Prior signature map authored at the offline engine's 44.1 kHz.
        unsafe {
            crate::tempo::hirari_tempo_map_clear_time_signatures(tempo);
            assert!(crate::tempo::hirari_tempo_map_add_time_signature(
                tempo, 0.0, 4, 4, 44_100.0
            ));
            assert!(crate::tempo::hirari_tempo_map_add_time_signature(
                tempo, 4.0, 5, 4, 44_100.0
            ));
        }
        let prior = signature(4.0).expect("prior 5/4 at beat 4");
        assert_eq!(
            (prior.numerator, prior.denominator, prior.sample_pos),
            (5, 4, 88_200)
        );
        assert_eq!(recorded_rate(), Some(44_100.0));

        let path = temp_path("signatures-beat8.mid");
        std::fs::write(&path, smf_signatures_at_beat8()).expect("fixture must write");
        let report = core
            .import_midi_file(path.to_str().unwrap())
            .expect("MIDI import must succeed");
        assert_eq!(report.time_signature_events, 2);
        let imported = signature(8.0).expect("imported 6/8 at beat 8");
        assert_eq!(
            (imported.numerator, imported.denominator, imported.sample_pos),
            (6, 8, 176_400)
        );
        assert_eq!(recorded_rate(), Some(44_100.0));

        // Same-rate leg: without a rate switch, replay is the identity.
        core.undo();
        let prior = signature(4.0).expect("prior 5/4 restored at beat 4");
        assert_eq!(
            (prior.numerator, prior.denominator, prior.sample_pos),
            (5, 4, 88_200),
            "same-rate undo restores the prior signature verbatim"
        );
        assert_eq!(recorded_rate(), Some(44_100.0));
        core.redo();
        let imported = signature(8.0).expect("imported 6/8 replayed at beat 8");
        assert_eq!(
            (imported.numerator, imported.denominator, imported.sample_pos),
            (6, 8, 176_400),
            "same-rate redo restores the imported signature verbatim"
        );
        assert_eq!(recorded_rate(), Some(44_100.0));

        // Rate switch: rescale the map to 48 kHz exactly as
        // `prepare_to_play` does on a device swap. The undo closures'
        // captured handle rate stays 44.1 kHz; the map authority is 48 kHz.
        assert!(unsafe { crate::tempo::hirari_tempo_map_rescale_for_sample_rate(tempo, 48_000.0) });
        let imported = signature(8.0).expect("imported 6/8 after rescale");
        assert_eq!(imported.sample_pos, 192_000);
        assert_eq!(recorded_rate(), Some(48_000.0));

        // Undo after the switch: the prior 5/4 must land beat-exact at its
        // 48 kHz position (96,000), not recomputed at the captured
        // 44.1 kHz (88,200), and the recorded rate must stay 48 kHz
        // instead of being re-poisoned by the replay mutator call.
        core.undo();
        let prior = signature(4.0).expect("prior 5/4 restored at beat 4 after switch");
        assert_eq!(
            (prior.numerator, prior.denominator, prior.sample_pos),
            (5, 4, 96_000),
            "undo replay must convert at the rescaled 48 kHz rate"
        );
        assert_eq!(recorded_rate(), Some(48_000.0));

        core.redo();
        let imported = signature(8.0).expect("imported 6/8 replayed at beat 8 after switch");
        assert_eq!(
            (imported.numerator, imported.denominator, imported.sample_pos),
            (6, 8, 192_000),
            "redo replay must convert at the rescaled 48 kHz rate"
        );
        assert_eq!(recorded_rate(), Some(48_000.0));

        // No poisoning: rescaling back to 44.1 kHz actually rescales. With
        // a poisoned recorded rate of 44.1 kHz this call would no-op and
        // leave the beat-8 anchor stranded at 192,000.
        assert!(unsafe { crate::tempo::hirari_tempo_map_rescale_for_sample_rate(tempo, 44_100.0) });
        let imported = signature(8.0).expect("imported 6/8 after round-trip rescale");
        assert_eq!(imported.sample_pos, 176_400);
        assert_eq!(recorded_rate(), Some(44_100.0));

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
    fn musicxml_import_restores_repeat_range_as_cycle() {
        // Batch 571: <repeat> barlines restore the cycle range
        // after a successful import (engine transport state).
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
<measure number="2"><barline location="left"><repeat direction="forward"/></barline>
<note><pitch><step>D</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
<measure number="3">
<note><pitch><step>E</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
<barline location="right"><repeat direction="backward"/></barline>
</measure>
</part></score-partwise>"#;
        let path = temp_path("score_repeat.musicxml");
        std::fs::write(&path, xml).expect("fixture must write");
        let report = core
            .import_musicxml_file(path.to_str().unwrap())
            .expect("MusicXML import must succeed");
        assert_eq!(report.notes, 3);
        assert_eq!(
            core.cycle_start_sample(),
            core.beats_to_samples(4.0),
            "forward repeat at beat 4 becomes the cycle start"
        );
        assert_eq!(
            core.cycle_end_sample(),
            core.beats_to_samples(12.0),
            "backward repeat at beat 12 becomes the cycle end"
        );
        assert!(core.is_loop_enabled(), "cycle is enabled after import");
        // Batch 572: the imported repeat is also authored.
        let sections: Vec<serde_json::Value> =
            serde_json::from_str(&core.repeat_sections_json()).unwrap();
        assert_eq!(sections.len(), 1, "imported repeat becomes a section: {sections:?}");
        assert_eq!(sections[0]["start_beat"].as_f64(), Some(4.0));
        assert_eq!(sections[0]["end_beat"].as_f64(), Some(12.0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn musicxml_import_collects_all_repeat_pairs_as_sections() {
        // Batch 589: every complete repeat pair lands as an
        // authored section; the cycle follows the first pair.
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<barline location="left"><repeat direction="forward"/></barline>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
<measure number="2">
<note><pitch><step>D</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
<barline location="right"><repeat direction="backward"/></barline>
</measure>
<measure number="3"><barline location="left"><repeat direction="forward"/></barline>
<note><pitch><step>E</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
<measure number="4">
<note><pitch><step>F</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
<barline location="right"><repeat direction="backward"/></barline>
</measure>
</part></score-partwise>"#;
        let path = temp_path("score_repeats.musicxml");
        std::fs::write(&path, xml).expect("fixture must write");
        let report = core
            .import_musicxml_file(path.to_str().unwrap())
            .expect("MusicXML import must succeed");
        assert_eq!(report.notes, 4);
        assert_eq!(core.cycle_start_sample(), core.beats_to_samples(0.0));
        assert_eq!(core.cycle_end_sample(), core.beats_to_samples(8.0));
        let sections: Vec<serde_json::Value> =
            serde_json::from_str(&core.repeat_sections_json()).unwrap();
        assert_eq!(sections.len(), 2, "both pairs authored: {sections:?}");
        assert_eq!(sections[0]["start_beat"].as_f64(), Some(0.0));
        assert_eq!(sections[0]["end_beat"].as_f64(), Some(8.0));
        assert_eq!(sections[1]["start_beat"].as_f64(), Some(8.0));
        assert_eq!(sections[1]["end_beat"].as_f64(), Some(16.0));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn musicxml_export_emits_cycle_as_repeat_barlines() {
        // Batch 571: exporting with an enabled cycle writes
        // <repeat> barlines that parse back to the same range.
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_midi_track();
        assert_ne!(track, 0);
        for beat in 0..16 {
            let start = core.beats_to_samples(f64::from(beat));
            core.set_midi_note(
                track,
                60,
                90,
                start,
                core.beats_to_samples(f64::from(beat) + 1.0) - start,
            );
        }
        assert!(core.set_cycle_range(
            core.beats_to_samples(4.0),
            core.beats_to_samples(12.0),
            true,
        ));
        let path = temp_path("score_export_repeat.musicxml");
        let count = core
            .export_musicxml(path.to_str().unwrap())
            .expect("MusicXML export must succeed");
        assert_eq!(count, 16);
        let score = crate::musicxml::read_musicxml(&path).expect("export re-reads");
        let (start, end) = score.repeat_range.expect("repeat range exported");
        assert!((start - 4.0).abs() < 1.0e-3, "repeat start {start}");
        assert!((end - 12.0).abs() < 1.0e-3, "repeat end {end}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn musicxml_export_uses_first_authored_repeat_without_cycle_and_cycle_wins() {
        // Batch 581/590: with no cycle enabled the authored
        // sections are the written MusicXML ranges; an enabled
        // cycle leads them (exact duplicates dropped).
        let _guard = crate::tests::native_engine_test_guard();
        let build = |with_cycle: bool| {
            let core = HirariCore::new_offline().expect("offline core must initialize");
            let track = core.add_midi_track();
            assert_ne!(track, 0);
            for beat in 0..16 {
                let start = core.beats_to_samples(f64::from(beat));
                core.set_midi_note(
                    track,
                    60,
                    90,
                    start,
                    core.beats_to_samples(f64::from(beat) + 1.0) - start,
                );
            }
            assert!(core.upsert_repeat_section(1, 4.0, 12.0));
            if with_cycle {
                assert!(core.set_cycle_range(
                    core.beats_to_samples(0.0),
                    core.beats_to_samples(4.0),
                    true,
                ));
            }
            let path = temp_path("score_export_repeat_authored.musicxml");
            core.export_musicxml(path.to_str().unwrap())
                .expect("MusicXML export must succeed");
            let score = crate::musicxml::read_musicxml(&path).expect("export re-reads");
            let _ = std::fs::remove_file(&path);
            (
                score.repeat_range.expect("a repeat range must be exported"),
                score.repeat_ranges,
            )
        };
        let ((start, end), ranges) = build(false);
        assert!((start - 4.0).abs() < 1.0e-3, "authored start {start}");
        assert!((end - 12.0).abs() < 1.0e-3, "authored end {end}");
        assert_eq!(ranges, vec![(4.0, 12.0)]);
        let ((start, end), ranges) = build(true);
        assert!((start - 0.0).abs() < 1.0e-3, "cycle leads: {start}");
        assert!((end - 4.0).abs() < 1.0e-3, "cycle end leads: {end}");
        // Batch 590: the authored section is written too, after
        // the cycle, instead of being shadowed by it.
        assert_eq!(ranges, vec![(0.0, 4.0), (4.0, 12.0)]);
    }

    #[test]
    fn musicxml_import_merges_harmony_chord_symbols() {
        // Batch 505: <harmony> symbols land on the chord lane in
        // one merge; the native undo removes the imported notes
        // (chord history is its own stack — declared).
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<score-partwise version="3.1"><part-list><score-part id="P1"><part-name>Piano</part-name></score-part></part-list>
<part id="P1">
<measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<harmony><root><root-step>C</root-step></root><kind>major</kind></harmony>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
<measure number="2">
<harmony><root><root-step>G</root-step></root><kind>dominant</kind></harmony>
<note><pitch><step>G</step><octave>4</octave></pitch><duration>4</duration><voice>1</voice></note>
</measure>
</part></score-partwise>"#;
        let path = temp_path("score_harmony.musicxml");
        std::fs::write(&path, xml).expect("fixture must write");
        let report = core
            .import_musicxml_file(path.to_str().unwrap())
            .expect("harmony import must succeed");
        assert_eq!(report.notes, 2);
        let chords: serde_json::Value =
            serde_json::from_str(&core.chord_track_json()).expect("chord JSON");
        let chords = chords.as_array().expect("chord array");
        assert_eq!(chords.len(), 2, "chords: {chords:?}");
        assert_eq!(chords[0]["name"], "C");
        assert_eq!(chords[0]["tick"], 0);
        assert_eq!(chords[1]["name"], "G7");
        assert_eq!(chords[1]["tick"], 3840);
        assert_eq!(chords[1]["intervals"], serde_json::json!([0, 4, 7, 10]));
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
                grace: false,
                hairpin: 0,
                fermata: false,
                volta: 0,
                breath: false,
                slur_start: false,
                slur_end: false,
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
            }],
        }];
        let bytes = crate::musicxml::export_musicxml_mxl(
            &parts,
            &[],
            &[],
            "Mxl Import",
            &[crate::project_contracts::KeySignatureEventContract {
                beat: 0.0,
                fifths: 1,
                minor: false,
            }],
            &crate::project_contracts::KeySignatureContract::default(),
            &[],
        )
            .expect("mxl fixture must export");
        let path = temp_path("score.mxl");
        std::fs::write(&path, &bytes).expect("fixture must write");

        let report = core
            .import_musicxml_file(path.to_str().unwrap())
            .expect(".mxl import must succeed");
        assert_eq!(report.tracks, 1);
        assert_eq!(report.notes, 1);
        // Batch 465: the fixture's G-major key becomes the
        // project key on import.
        assert_eq!(
            core.key_signature(),
            crate::project_contracts::KeySignatureContract::from_fifths(
                1,
                crate::project_contracts::KeySignatureMode::Major,
            )
            .expect("one sharp is valid")
        );
        let notes: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON");
        let notes = notes.as_array().expect("notes array");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0]["pitch"], 67);
        assert_eq!(report.controllers_written, 0, "MusicXML carries no controllers");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn midi_import_writes_controller_lanes_and_reports_counts() {
        use crate::project_contracts::ClipControllerKind;
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let path = temp_path("controllers.mid");
        std::fs::write(&path, smf_with_controllers()).expect("fixture must write");

        let diagnostic: serde_json::Value = serde_json::from_str(
            &core.import_midi_file_diagnostic_json(path.to_str().unwrap()),
        )
        .expect("diagnostic must parse");
        assert_eq!(diagnostic["ok"], true, "diagnostic: {diagnostic}");
        assert_eq!(diagnostic["tracks"], 1);
        assert_eq!(diagnostic["notes"], 2);
        assert_eq!(
            diagnostic["controllers_written"], 5,
            "bend x2 + CC1 x2 + CC11 x1: {diagnostic}"
        );
        assert_eq!(diagnostic["dropped_out_of_range"], 0);
        assert_eq!(diagnostic["dropped_lane_cap"], 0);

        let track_id = imported_track_id(&core, "Lead");
        let beat_of = |sample: u64| core.samples_to_beats(sample);
        let lane_beats_values = |kind: ClipControllerKind| {
            core.clip_controller_events_lane(track_id, 0, kind)
                .iter()
                .map(|event| {
                    assert_eq!(event.track_id, track_id);
                    assert_eq!(event.region_id, 0, "lanes are track-scoped");
                    (beat_of(event.sample), event.value)
                })
                .collect::<Vec<_>>()
        };
        let bend_lane = lane_beats_values(ClipControllerKind::PitchBend);
        assert_eq!(bend_lane.len(), 2);
        assert!((bend_lane[0].0 - 0.0).abs() < 1.0e-3 && bend_lane[0].1 == 0);
        assert!((bend_lane[1].0 - 1.5).abs() < 1.0e-3 && bend_lane[1].1 == 4096);
        let cc1_lane = lane_beats_values(ClipControllerKind::Cc { number: 1 });
        assert_eq!(cc1_lane.len(), 2);
        assert!((cc1_lane[0].0 - 0.0).abs() < 1.0e-3 && cc1_lane[0].1 == 42);
        assert!((cc1_lane[1].0 - 1.5).abs() < 1.0e-3 && cc1_lane[1].1 == 43);
        let cc11_lane = lane_beats_values(ClipControllerKind::Cc { number: 11 });
        assert_eq!(cc11_lane.len(), 1);
        assert!((cc11_lane[0].0 - 1.0).abs() < 1.0e-3 && cc11_lane[0].1 == 99);

        // The lanes persist: the saved document carries all five rows.
        let document = core
            .build_project_document_v2("controller-import", 120.0)
            .expect("document must build");
        assert_eq!(document.clip_controller_events.len(), 5);
        assert!(
            document
                .clip_controller_events
                .iter()
                .all(|event| event.track_id == track_id && event.region_id == 0)
        );

        let _ = std::fs::remove_file(&path);
    }

    /// Undo semantics truth (see the module header): F5 lanes are not
    /// recorded in native undo or the MIDI sidecar, so the import's
    /// single Undo removes tracks/notes/maps but NOT the mirror lane
    /// rows. The stranded rows are filtered out of saved documents
    /// (their track is gone) and reattach on redo. This test asserts
    /// exactly that — it must be updated if/when lanes ever become
    /// undo-recorded, not before.
    #[test]
    fn midi_import_controller_lanes_survive_undo_in_mirror_but_not_in_document() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let path = temp_path("controllers-undo.mid");
        std::fs::write(&path, smf_with_controllers()).expect("fixture must write");
        let report = core
            .import_midi_file(path.to_str().unwrap())
            .expect("MIDI import must succeed");
        assert_eq!(report.controllers_written, 5);
        let track_id = imported_track_id(&core, "Lead");
        let undo_before = core.undo_depth();
        assert_eq!(undo_before, 1, "one undo entry for the whole import");

        core.undo();
        let notes_after_undo: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON after undo");
        assert!(
            notes_after_undo.as_array().is_some_and(|notes| notes.is_empty()),
            "one undo removes the imported notes: {notes_after_undo}"
        );
        assert!(
            layout_tracks(&core)
                .as_array()
                .is_none_or(|tracks| tracks.iter().all(|track| {
                    track.get("name").and_then(serde_json::Value::as_str) != Some("Lead")
                })),
            "one undo removes the imported track"
        );
        // Mirror truth: the lane rows remain, keyed to the dead track.
        let mirror: serde_json::Value =
            serde_json::from_str(&core.clip_controller_events_json()).expect("mirror JSON");
        let stranded = mirror
            .as_array()
            .expect("mirror array")
            .iter()
            .filter(|event| event["track_id"] == track_id)
            .count();
        assert_eq!(
            stranded, 5,
            "lanes are NOT rolled back by undo (mirror swaps sit outside native undo)"
        );
        // Document truth: save-time assembly filters rows for gone tracks.
        let document = core
            .build_project_document_v2("controller-undo", 120.0)
            .expect("document must build");
        assert!(
            document.clip_controller_events.is_empty(),
            "stranded lanes must not reach a saved document: {:?}",
            document.clip_controller_events
        );

        core.redo();
        let notes_after_redo: serde_json::Value =
            serde_json::from_str(&core.midi_notes_json()).expect("notes JSON after redo");
        assert_eq!(notes_after_redo.as_array().map(Vec::len), Some(2));
        // Redo restores the native track under its original id, so the
        // intact mirror rows are live again and save-valid.
        assert_eq!(imported_track_id(&core, "Lead"), track_id);
        let document = core
            .build_project_document_v2("controller-redo", 120.0)
            .expect("document must build");
        assert_eq!(
            document.clip_controller_events.len(),
            5,
            "redo reattaches the imported lanes: {:?}",
            document.clip_controller_events
        );

        let _ = std::fs::remove_file(&path);
    }

    /// The abort path's lane cleanup mechanism: `fail` restores the
    /// pre-import mirror snapshot. A mid-transaction abort after lane
    /// writes cannot be forced through the public import surface
    /// (lane writes degrade per-lane and never fail the import), so
    /// this pins the snapshot/restore round-trip the abort relies on.
    #[test]
    fn controller_mirror_snapshot_restores_after_mutation() {
        use crate::project_contracts::ClipControllerEventContract;
        use crate::project_contracts::ClipControllerKind;
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        let path = temp_path("snapshot.mid");
        std::fs::write(&path, smf_two_notes()).expect("fixture must write");
        core.import_midi_file(path.to_str().unwrap())
            .expect("MIDI import must succeed");
        let track_id = imported_track_id(&core, "Lead");
        assert!(core.set_clip_controller_events(
            track_id,
            0,
            ClipControllerKind::Cc { number: 7 },
            vec![ClipControllerEventContract {
                track_id,
                region_id: 0,
                kind: ClipControllerKind::Cc { number: 7 },
                sample: 0,
                value: 90,
            }],
        ));
        let snapshot = core.clip_controller_events_json();

        assert!(core.set_clip_controller_events(
            track_id,
            0,
            ClipControllerKind::Cc { number: 7 },
            vec![ClipControllerEventContract {
                track_id,
                region_id: 0,
                kind: ClipControllerKind::Cc { number: 7 },
                sample: 100,
                value: 91,
            }],
        ));
        assert!(core.restore_clip_controller_events_json(&snapshot));
        let lane = core.clip_controller_events_lane(track_id, 0, ClipControllerKind::Cc { number: 7 });
        assert_eq!(lane.len(), 1);
        assert_eq!(lane[0].sample, 0);
        assert_eq!(lane[0].value, 90);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn plan_lanes_drops_out_of_range_dedupes_last_wins() {
        use crate::project_contracts::ClipControllerKind;
        let at = |start_beat: f64, kind, value| ImportBeatController {
            start_beat,
            kind,
            value,
        };
        let controllers = vec![
            at(0.0, ClipControllerKind::PitchBend, 8191),
            at(0.0, ClipControllerKind::PitchBend, -8192), // same sample: last wins
            at(1.0, ClipControllerKind::PitchBend, 8192),  // drop: bend too high
            at(1.0, ClipControllerKind::PitchBend, -8193), // drop: bend too low
            at(1.0, ClipControllerKind::PitchBend, 100),
            at(0.0, ClipControllerKind::Cc { number: 7 }, 127),
            at(0.0, ClipControllerKind::Cc { number: 7 }, 128), // drop: CC value
            at(0.0, ClipControllerKind::Cc { number: 128 }, 1), // drop: CC number
            at(-1.0, ClipControllerKind::Cc { number: 7 }, 1),  // drop: negative beat
            at(f64::NAN, ClipControllerKind::Cc { number: 7 }, 1), // drop: NaN beat
        ];
        let planned = plan_import_controller_lanes(&controllers, &|beat| (beat * 1000.0) as u64);
        assert_eq!(planned.dropped_out_of_range, 6);
        assert_eq!(planned.dropped_lane_cap, 0);
        assert_eq!(
            planned.lanes,
            vec![
                (
                    ClipControllerKind::PitchBend,
                    vec![(0, -8192), (1000, 100)]
                ),
                (ClipControllerKind::Cc { number: 7 }, vec![(0, 127)]),
            ]
        );
    }

    #[test]
    fn plan_lanes_skips_lane_over_the_per_lane_cap_whole() {
        use crate::project_contracts::ClipControllerKind;
        let cap = crate::project::MAX_PROJECT_CLIP_CONTROLLER_EVENTS_PER_LANE;
        let mut controllers: Vec<ImportBeatController> = (0..=cap)
            .map(|index| ImportBeatController {
                start_beat: index as f64,
                kind: ClipControllerKind::Cc { number: 7 },
                value: 1,
            })
            .collect();
        controllers.push(ImportBeatController {
            start_beat: 0.0,
            kind: ClipControllerKind::PitchBend,
            value: 5,
        });
        let planned = plan_import_controller_lanes(&controllers, &|beat| beat as u64);
        assert_eq!(planned.dropped_out_of_range, 0);
        assert_eq!(
            planned.dropped_lane_cap,
            cap + 1,
            "the oversize CC lane is skipped whole, like the setter refuses it"
        );
        assert_eq!(
            planned.lanes,
            vec![(ClipControllerKind::PitchBend, vec![(0, 5)])],
            "other lanes still import"
        );
    }
}


// ---------------------------------------------------------------------------
// REAPER project (.RPP) migration import
// ---------------------------------------------------------------------------

struct ReaperRppItem {
    position: f64,
    file: Option<String>,
}

impl Default for ReaperRppItem {
    fn default() -> Self {
        Self {
            position: 0.0,
            file: None,
        }
    }
}

struct ReaperRppTrack {
    name: String,
    volume: f32,
    pan: f32,
    mute: bool,
    solo: bool,
    items: Vec<ReaperRppItem>,
}

impl Default for ReaperRppTrack {
    fn default() -> Self {
        Self {
            name: String::new(),
            volume: 1.0,
            pan: 0.0,
            mute: false,
            solo: false,
            items: Vec::new(),
        }
    }
}

struct ParsedReaperProject {
    tempo: Option<f64>,
    tracks: Vec<ReaperRppTrack>,
    markers: Vec<(u32, String, f64)>,
}

/// Splits one RPP line into tokens, keeping double-quoted strings
/// together and unescaping backslash escapes inside quotes.
fn rpp_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in line.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && in_quotes {
            escaped = true;
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            continue;
        }
        if ch.is_whitespace() && !in_quotes {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn rpp_clean_text(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_control() || *character == ' ')
        .take(256)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Minimal REAPER `.RPP` reader: tempo, track names/volume/pan/
/// mute/solo, WAVE item placement, and top-level markers. It reads the
/// text tree block by block; anything outside the supported fields is
/// skipped instead of failing the import.
fn parse_reaper_project_text(text: &str) -> Result<ParsedReaperProject, (&'static str, String)> {
    let mut project = ParsedReaperProject {
        tempo: None,
        tracks: Vec::new(),
        markers: Vec::new(),
    };
    let mut stack: Vec<&'static str> = Vec::new();
    let mut current_track: Option<ReaperRppTrack> = None;
    let mut current_item: Option<ReaperRppItem> = None;
    let mut saw_header = false;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('<') {
            let tokens = rpp_tokens(line);
            let head = tokens
                .first()
                .map(|token| token.trim_start_matches('<').to_uppercase())
                .unwrap_or_default();
            if head == "REAPER_PROJECT" {
                saw_header = true;
                stack.push("PROJECT");
            } else if head == "TRACK" {
                current_track = Some(ReaperRppTrack::default());
                stack.push("TRACK");
            } else if head == "ITEM" {
                current_item = Some(ReaperRppItem::default());
                stack.push("ITEM");
            } else if head == "SOURCE" {
                let audio = tokens.iter().skip(1).any(|token| {
                    matches!(
                        token.to_uppercase().as_str(),
                        "WAVE" | "FLAC" | "MP3" | "OGG" | "VORBIS" | "AIFF" | "WAV"
                    )
                });
                stack.push(if audio { "SOURCE_AUDIO" } else { "SOURCE_OTHER" });
            } else {
                stack.push("OTHER");
            }
            continue;
        }
        if line.starts_with('>') {
            if let Some(kind) = stack.pop() {
                if kind == "ITEM" {
                    if let (Some(item), Some(track)) = (current_item.take(), current_track.as_mut()) {
                        if track.items.len() < 2048 {
                            track.items.push(item);
                        }
                    }
                } else if kind == "TRACK" {
                    if let Some(track) = current_track.take() {
                        if project.tracks.len() < 256 {
                            project.tracks.push(track);
                        }
                    }
                }
            }
            continue;
        }
        let tokens = rpp_tokens(line);
        let Some(keyword) = tokens.first().map(String::as_str) else {
            continue;
        };
        let context = stack.last().copied();
        match keyword {
            "TEMPO" if stack.len() == 1 => {
                if let Some(bpm) = tokens.get(1).and_then(|value| value.parse::<f64>().ok()) {
                    if bpm.is_finite() && (20.0..=300.0).contains(&bpm) {
                        project.tempo = Some(bpm);
                    }
                }
            }
            "MARKER" if stack.len() == 1 && tokens.len() >= 3 => {
                let id = tokens
                    .get(1)
                    .and_then(|value| value.parse::<u32>().ok())
                    .unwrap_or(0);
                let position = tokens
                    .get(2)
                    .and_then(|value| value.parse::<f64>().ok())
                    .unwrap_or(-1.0);
                if id > 0 && position.is_finite() && position >= 0.0 {
                    let label = tokens
                        .get(3)
                        .map(|value| rpp_clean_text(value))
                        .filter(|value| !value.is_empty())
                        .unwrap_or_else(|| format!("Mark {id}"));
                    if project.markers.len() < 256 {
                        project.markers.push((id, label, position));
                    }
                }
            }
            "NAME" if context == Some("TRACK") => {
                if let Some(track) = current_track.as_mut() {
                    let name = tokens[1..].join(" ");
                    if !name.trim().is_empty() {
                        track.name = rpp_clean_text(&name);
                    }
                }
            }
            "VOLPAN" if context == Some("TRACK") && tokens.len() >= 3 => {
                if let Some(track) = current_track.as_mut() {
                    if let Ok(volume) = tokens[1].parse::<f32>() {
                        if volume.is_finite() {
                            track.volume = volume.clamp(0.0, 4.0);
                        }
                    }
                    if let Ok(pan) = tokens[2].parse::<f32>() {
                        if pan.is_finite() {
                            track.pan = pan.clamp(-1.0, 1.0);
                        }
                    }
                }
            }
            "MUTESOLO" if context == Some("TRACK") && tokens.len() >= 3 => {
                if let Some(track) = current_track.as_mut() {
                    track.mute = tokens[1] == "1";
                    track.solo = tokens[2] == "1";
                }
            }
            "POSITION" if context == Some("ITEM") => {
                if let Some(item) = current_item.as_mut() {
                    if let Some(position) = tokens.get(1).and_then(|value| value.parse::<f64>().ok())
                    {
                        if position.is_finite() && position >= 0.0 {
                            item.position = position;
                        }
                    }
                }
            }
            "FILE" if context == Some("SOURCE_AUDIO") => {
                if let Some(item) = current_item.as_mut() {
                    let path = tokens[1..].join(" ").trim().to_owned();
                    if !path.is_empty() {
                        item.file = Some(path);
                    }
                }
            }
            _ => {}
        }
    }
    if !saw_header && stack.is_empty() && project.tracks.is_empty() {
        return Err(("not_reaper_project", "the file is not a REAPER project".to_owned()));
    }
    if !saw_header {
        return Err(("not_reaper_project", "the file is not a REAPER project".to_owned()));
    }
    Ok(project)
}

fn rpp_resolve_audio_path(rpp_path: &str, file: &str) -> std::path::PathBuf {
    let normalized = file.replace('\\', "/");
    let candidate = std::path::PathBuf::from(&normalized);
    if candidate.is_absolute() {
        candidate
    } else {
        std::path::Path::new(rpp_path)
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join(candidate)
    }
}

impl HirariCore {
    /// Imports a REAPER `.RPP` project as a migration aid: track names,
    /// volume/pan/mute/solo, WAVE item placement (relative paths
    /// resolved against the RPP folder), top-level tempo, and markers.
    /// One undo transaction named `Import REAPER Project`.
    pub fn import_reaper_project_diagnostic_json(&self, path: &str) -> String {
        match self.import_reaper_project_inner(path) {
            Ok(value) => value.to_string(),
            Err(failure) => serde_json::json!({
                "ok": false,
                "code": failure.code,
                "message": failure.message,
                "retryable": failure.retryable,
            })
            .to_string(),
        }
    }

    fn import_reaper_project_inner(
        &self,
        path: &str,
    ) -> Result<serde_json::Value, NoteImportFailure> {
        if path.trim().is_empty() || path.contains('\0') {
            return Err(NoteImportFailure::new(
                "invalid_import_path",
                "REAPER project path is required",
            ));
        }
        let text = std::fs::read_to_string(path).map_err(|error| {
            NoteImportFailure::new(
                "read_failed",
                format!("REAPER project could not be read: {error}"),
            )
        })?;
        let parsed = parse_reaper_project_text(&text)
            .map_err(|(code, message)| NoteImportFailure::new(code, message))?;
        if parsed.tracks.is_empty() && parsed.markers.is_empty() {
            return Err(NoteImportFailure::new(
                "empty_import",
                "the REAPER project contains nothing to import",
            ));
        }
        if self.engine_opt().is_none() {
            return Err(NoteImportFailure::retryable(
                "engine_unavailable",
                "audio engine unavailable",
            ));
        }
        let engine = match self.engine_opt() {
            Some(engine) => engine,
            None => {
                return Err(NoteImportFailure::retryable(
                    "engine_unavailable",
                    "audio engine unavailable",
                ))
            }
        };
        if engine.is_undo_transaction_active() {
            return Err(NoteImportFailure::retryable(
                "undo_transaction_active",
                "finish the current edit before importing",
            ));
        }
        self.begin_undo_transaction("Import REAPER Project");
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
        let sample_rate = self.get_sample_rate().max(1.0);
        let mut tempo_imported = false;
        if let Some(bpm) = parsed.tempo {
            if self.set_tempo(bpm as f32) {
                tempo_imported = true;
            }
        }
        let mut imported_tracks = 0usize;
        let mut imported_regions = 0usize;
        let mut skipped_items = 0usize;
        let mut missing_files: Vec<String> = Vec::new();
        for (index, track) in parsed.tracks.iter().enumerate() {
            let has_audio_item = track
                .items
                .iter()
                .any(|item| item.file.as_deref().is_some_and(|file| !file.is_empty()));
            let track_id = if has_audio_item || track.items.is_empty() {
                self.add_audio_track()
            } else {
                self.add_midi_track()
            };
            if track_id == 0 {
                return Err(fail(NoteImportFailure::new(
                    "track_create_failed",
                    "a REAPER track could not be created",
                )));
            }
            imported_tracks += 1;
            let fallback_name = format!("Reaper Track {}", index + 1);
            let name = if track.name.trim().is_empty() {
                fallback_name
            } else {
                track.name.clone()
            };
            let _ = self.set_track_name(track_id, &name);
            if (track.volume - 1.0).abs() > 0.0001 {
                let _ = self.set_track_volume_with_stack(track_id, track.volume);
            }
            if track.pan.abs() > 0.0001 {
                self.set_track_pan(track_id, track.pan);
            }
            if track.mute {
                let _ = self.set_mute_checked(track_id, true);
            }
            if track.solo {
                let _ = self.set_solo_checked(track_id, true);
            }
            for item in &track.items {
                let Some(file) = item.file.as_deref() else {
                    skipped_items += 1;
                    continue;
                };
                let audio_path = rpp_resolve_audio_path(path, file);
                if !audio_path.is_file() {
                    missing_files.push(file.to_owned());
                    continue;
                }
                let Some(audio_str) = audio_path.to_str() else {
                    missing_files.push(file.to_owned());
                    continue;
                };
                let beat = self.samples_to_beats((item.position.max(0.0) * sample_rate) as u64);
                if self.add_region_at_beat(track_id, audio_str, beat) {
                    imported_regions += 1;
                } else {
                    missing_files.push(file.to_owned());
                }
            }
        }
        let mut imported_markers = 0usize;
        for (id, label, position) in &parsed.markers {
            let beat = self.samples_to_beats((position.max(0.0) * sample_rate) as u64);
            if self.upsert_marker(*id, label, beat, "#646496") {
                imported_markers += 1;
            }
        }
        if !self.end_undo_transaction() {
            return Err(fail(NoteImportFailure::retryable(
                "transaction_commit_failed",
                "the import transaction could not be committed",
            )));
        }
        Ok(serde_json::json!({
            "ok": true,
            "operation": "import_reaper_project",
            "tracks": imported_tracks,
            "regions": imported_regions,
            "markers": imported_markers,
            "skipped_items": skipped_items,
            "missing_files": missing_files,
            "tempo_imported": tempo_imported,
        }))
    }
}

#[cfg(test)]
mod reaper_import_tests {
    use super::*;

    fn write_test_wav(path: &std::path::Path, frames: u32) {
        let sample_rate = 48_000.0_f64;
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
        for frame in 0..frames {
            let time = f64::from(frame) / sample_rate;
            let sample = (2.0 * std::f64::consts::PI * 440.0 * time).sin() * 0.5;
            wav.extend_from_slice(&((sample * 32_767.0) as i16).to_le_bytes());
        }
        std::fs::write(path, wav).expect("test wav must be writable");
    }

    #[test]
    fn reaper_rpp_imports_tracks_items_tempo_and_markers() {
        let _guard = crate::tests::native_engine_test_guard();
        let core = HirariCore::new_offline().expect("offline core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let base = std::env::temp_dir().join(format!(
            "hirari-rpp-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).expect("temp dir must create");
        let wav = base.join("kick.wav");
        write_test_wav(&wav, 24_000);
        let rpp = base.join("session.RPP");
        let text = r#"<REAPER_PROJECT 0.1 "7.0/linux-x86_64" 123
  TEMPO 96
  MARKER 1 4 "Chorus" 0 0 1 B {646496}
  <TRACK {GUID-1}
    NAME "Drums"
    VOLPAN 0.5 0.25 -1 -1
    MUTESOLO 0 1 0
    <ITEM
      POSITION 2
      LENGTH 1
      NAME "Kick"
      <SOURCE WAVE
        FILE "kick.wav"
      >
    >
    <ITEM
      POSITION 3
      LENGTH 1
      NAME "Missing"
      <SOURCE WAVE
        FILE "missing.wav"
      >
    >
  >
  <TRACK {GUID-2}
    NAME "Bass Notes"
    <ITEM
      POSITION 0
      LENGTH 1
      NAME "MIDI Take"
      <SOURCE MIDI
        FILE "notes.mid"
      >
    >
  >
>
"#;
        std::fs::write(&rpp, text).expect("rpp must write");
        let report: serde_json::Value =
            serde_json::from_str(&core.import_reaper_project_diagnostic_json(
                rpp.to_str().expect("path"),
            ))
            .expect("import JSON");
        assert_eq!(report["ok"], true, "{report}");
        assert_eq!(report["tracks"], 2);
        assert_eq!(report["regions"], 1);
        assert_eq!(report["markers"], 1);
        assert_eq!(report["skipped_items"], 1);
        assert_eq!(report["tempo_imported"], true);
        assert_eq!(report["missing_files"][0], "missing.wav");
        let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json())
            .expect("layout JSON");
        let tracks = layout.as_array().expect("track list");
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0]["name"], "Drums");
        assert_eq!(tracks[1]["name"], "Bass Notes");
        let regions = tracks[0]["regions"].as_array().expect("regions");
        assert_eq!(regions.len(), 1);

        // A file that is not an RPP is refused with a stable code.
        let bogus = base.join("bogus.txt");
        std::fs::write(&bogus, "not a project").expect("bogus must write");
        let rejected: serde_json::Value =
            serde_json::from_str(&core.import_reaper_project_diagnostic_json(
                bogus.to_str().expect("path"),
            ))
            .expect("import JSON");
        assert_eq!(rejected["ok"], false);
        assert_eq!(rejected["code"], "not_reaper_project");
        let missing: serde_json::Value =
            serde_json::from_str(&core.import_reaper_project_diagnostic_json(
                base.join("missing.RPP").to_str().expect("path"),
            ))
            .expect("import JSON");
        assert_eq!(missing["code"], "read_failed");
        let _ = std::fs::remove_dir_all(&base);
    }
}
