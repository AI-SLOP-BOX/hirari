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
}include!("import_midi_file.rs");
include!("tempo_map_matches.rs");


#[cfg(test)]
mod import_tests {
    include!("vlq.rs");
    include!("musicxml_import_reads_compressed_mxl_exports.rs");
}


