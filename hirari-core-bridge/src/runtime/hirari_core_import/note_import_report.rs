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
