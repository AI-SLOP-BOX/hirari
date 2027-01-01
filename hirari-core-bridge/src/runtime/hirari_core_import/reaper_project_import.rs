// ---------------------------------------------------------------------------
// REAPER project (.RPP) migration import
// ---------------------------------------------------------------------------

struct ReaperRppItem {
    position: f64,
    length: Option<f64>,
    source_offset: f64,
    volume: f32,
    fade_in: f64,
    fade_out: f64,
    file: Option<String>,
    midi_file: Option<String>,
    inline_midi: Option<ReaperInlineMidi>,
}

impl Default for ReaperRppItem {
    fn default() -> Self {
        Self {
            position: 0.0,
            length: None,
            source_offset: 0.0,
            volume: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            file: None,
            midi_file: None,
            inline_midi: None,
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
    volume_points: Vec<(f64, f64)>,
    pan_points: Vec<(f64, f64)>,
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
            volume_points: Vec::new(),
            pan_points: Vec::new(),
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
            } else if head == "VOLENV2" {
                stack.push("VOLENV2");
            } else if head == "PANENV2" {
                stack.push("PANENV2");
            } else if head == "SOURCE" {
                let audio = tokens.iter().skip(1).any(|token| {
                    matches!(
                        token.to_uppercase().as_str(),
                        "WAVE" | "FLAC" | "MP3" | "OGG" | "VORBIS" | "AIFF" | "WAV"
                    )
                });
                let midi = tokens
                    .iter()
                    .skip(1)
                    .any(|token| token.eq_ignore_ascii_case("MIDI"));
                stack.push(if midi {
                    "SOURCE_MIDI"
                } else if audio {
                    "SOURCE_AUDIO"
                } else {
                    "SOURCE_OTHER"
                });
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
            "PT" if matches!(context, Some("VOLENV2") | Some("PANENV2")) && tokens.len() >= 3 => {
                if let Some(track) = current_track.as_mut() {
                    let position = tokens[1].parse::<f64>().ok();
                    let value = tokens[2].parse::<f64>().ok();
                    if let (Some(position), Some(value)) = (position, value) {
                        if position.is_finite() && position >= 0.0 && value.is_finite() {
                            let envelope = if context == Some("VOLENV2") {
                                &mut track.volume_points
                            } else {
                                &mut track.pan_points
                            };
                            if envelope.len() < 8192 {
                                envelope.push((position, value));
                            }
                        }
                    }
                }
            }
            "HASDATA" if context == Some("SOURCE_MIDI") => {
                if let Some(item) = current_item.as_mut() {
                    let inline = item
                        .inline_midi
                        .get_or_insert_with(ReaperInlineMidi::default);
                    rpp_inline_midi_hasdata(inline, &tokens);
                }
            }
            "E" if context == Some("SOURCE_MIDI") => {
                if let Some(item) = current_item.as_mut() {
                    let inline = item
                        .inline_midi
                        .get_or_insert_with(ReaperInlineMidi::default);
                    rpp_inline_midi_event(inline, &tokens);
                }
            }
            "FADEIN" | "FADEOUT" if context == Some("ITEM") && tokens.len() >= 3 => {
                if let Some(item) = current_item.as_mut() {
                    if let Some(seconds) = tokens.get(2).and_then(|value| value.parse::<f64>().ok())
                    {
                        if seconds.is_finite() && seconds >= 0.0 {
                            if keyword == "FADEIN" {
                                item.fade_in = seconds.min(3600.0);
                            } else {
                                item.fade_out = seconds.min(3600.0);
                            }
                        }
                    }
                }
            }
            "LENGTH" if context == Some("ITEM") => {
                if let Some(item) = current_item.as_mut() {
                    if let Some(length) = tokens.get(1).and_then(|value| value.parse::<f64>().ok()) {
                        if length.is_finite() && length > 0.0 {
                            item.length = Some(length);
                        }
                    }
                }
            }
            "SOFFS" if context == Some("ITEM") => {
                if let Some(item) = current_item.as_mut() {
                    if let Some(offset) = tokens.get(1).and_then(|value| value.parse::<f64>().ok()) {
                        if offset.is_finite() && offset >= 0.0 {
                            item.source_offset = offset;
                        }
                    }
                }
            }
            "VOLPAN" if context == Some("ITEM") && tokens.len() >= 2 => {
                if let Some(item) = current_item.as_mut() {
                    if let Ok(volume) = tokens[1].parse::<f32>() {
                        if volume.is_finite() {
                            item.volume = volume.clamp(0.0, 2.0);
                        }
                    }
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
            "FILE" if context == Some("SOURCE_AUDIO") || context == Some("SOURCE_MIDI") => {
                if let Some(item) = current_item.as_mut() {
                    let path = tokens[1..].join(" ").trim().to_owned();
                    if !path.is_empty() {
                        if context == Some("SOURCE_MIDI") {
                            item.midi_file = Some(path);
                        } else {
                            item.file = Some(path);
                        }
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

impl HirariCore {
    fn rpp_latest_region_id(&self, track_id: u32) -> Option<u32> {
        let layout: serde_json::Value =
            serde_json::from_str(&self.get_project_layout_json()).ok()?;
        layout
            .as_array()?
            .iter()
            .find(|track| track["id"].as_u64() == Some(u64::from(track_id)))?
            .get("regions")?
            .as_array()?
            .iter()
            .filter_map(|region| region["id"].as_u64())
            .filter_map(|id| u32::try_from(id).ok())
            .max()
    }
}

fn rpp_automation_points(
    points: &[(f64, f64)],
    sample_rate: f64,
    min_value: f64,
    max_value: f64,
) -> Vec<f64> {
    let mut by_time = std::collections::BTreeMap::new();
    for (seconds, value) in points {
        if !seconds.is_finite() || !value.is_finite() || *seconds < 0.0 {
            continue;
        }
        let sample = (*seconds * sample_rate).round();
        if !sample.is_finite() || sample < 0.0 || sample > u64::MAX as f64 {
            continue;
        }
        by_time.insert(sample as u64, value.clamp(min_value, max_value));
    }
    by_time
        .into_iter()
        .take(8192)
        .flat_map(|(time, value)| [time as f64, value, 0.0])
        .collect()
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
    /// volume/pan/mute/solo, WAVE item placement and external MIDI item
    /// files (relative paths resolved against the RPP folder; MIDI notes
    /// are placed at the item position through the project tempo map),
    /// top-level tempo, and markers. One undo transaction named
    /// `Import REAPER Project`.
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
        let mut imported_automation_envelopes = 0usize;
        let mut imported_automation_points = 0usize;
        let mut imported_item_edits = 0usize;
        let mut skipped_items = 0usize;
        let mut missing_files: Vec<String> = Vec::new();
        let mut midi_notes: Vec<crate::project_contracts::MidiNoteContract> = Vec::new();
        for (index, track) in parsed.tracks.iter().enumerate() {
            let has_audio_item = track
                .items
                .iter()
                .any(|item| item.file.as_deref().is_some_and(|file| !file.is_empty()));
            let has_midi_item = track.items.iter().any(|item| {
                item.inline_midi.is_some()
                    || item
                        .midi_file
                        .as_deref()
                        .is_some_and(|file| !file.is_empty())
            });
            let track_id = if has_audio_item || !has_midi_item {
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
            for (parameter_id, points, min_value, max_value) in [
                (0u32, &track.volume_points, 0.0, 2.0),
                (1u32, &track.pan_points, -1.0, 1.0),
            ] {
                let packed = rpp_automation_points(points, sample_rate, min_value, max_value);
                let point_count = packed.len() / 3;
                if point_count > 0 && self.set_automation_data(track_id, parameter_id, packed) {
                    imported_automation_envelopes += 1;
                    imported_automation_points += point_count;
                }
            }
            for item in &track.items {
                if let Some(inline) = item.inline_midi.as_ref() {
                    let item_start_beat =
                        self.samples_to_beats((item.position.max(0.0) * sample_rate) as u64);
                    let item_length_beats = item.length.map(|length| {
                        self.samples_to_beats((length.max(0.0) * sample_rate) as u64)
                    });
                    let contracts = rpp_inline_midi_contracts(
                        self,
                        track_id,
                        inline,
                        item_start_beat,
                        item_length_beats,
                    );
                    midi_notes.extend(contracts);
                    continue;
                }
                if let Some(midi_file) = item
                    .midi_file
                    .as_deref()
                    .filter(|midi_file| !midi_file.is_empty())
                {
                    let midi_path = rpp_resolve_audio_path(path, midi_file);
                    let parsed_midi = midi_path
                        .is_file()
                        .then(|| crate::midi_file::read_standard_midi(&midi_path).ok())
                        .flatten();
                    let Some(parsed_midi) = parsed_midi else {
                        missing_files.push(midi_file.to_owned());
                        skipped_items += 1;
                        continue;
                    };
                    let ppq = f64::from(parsed_midi.ppq).max(1.0);
                    let item_start_beat =
                        self.samples_to_beats((item.position.max(0.0) * sample_rate) as u64);
                    for parsed_track in &parsed_midi.tracks {
                        for note in &parsed_track.notes {
                            if midi_notes.len() >= 100_000 {
                                break;
                            }
                            let start_beat = item_start_beat + note.start_tick as f64 / ppq;
                            let length_beats = (note
                                .end_tick
                                .saturating_sub(note.start_tick) as f64
                                / ppq)
                                .max(1.0 / ppq);
                            let start_sample = self.beats_to_samples(start_beat);
                            let end_sample = self.beats_to_samples(start_beat + length_beats);
                            let contract = crate::project_contracts::MidiNoteContract {
                                track_id,
                                region_id: 0,
                                pitch: note.pitch.min(127),
                                midi_channel: note.midi_channel.min(15),
                                articulation: 0,
                                velocity: note.velocity.clamp(1, 127),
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
                                grace: false,
                                stem_up: None,
                                fermata: false,
                                volta: 0,
                                slur_start: false,
                                slur_end: false,
                                hairpin: 0,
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
                                note_expression: Vec::new(),
                                muted: false,
                            };
                            if contract.validate().is_ok() {
                                midi_notes.push(contract);
                            }
                        }
                    }
                    continue;
                }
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
                    let wants_edit = item.source_offset > 0.0
                        || item.length.is_some()
                        || (item.volume - 1.0).abs() > 0.0001
                        || item.fade_in > 0.0
                        || item.fade_out > 0.0;
                    if wants_edit {
                        if let Some(region_id) = self.rpp_latest_region_id(track_id) {
                            let mut edited = false;
                            let source_frames = self
                                .engine_opt()
                                .map_or(0, |engine| {
                                    engine.get_region_source_frame_count(track_id, region_id)
                                }) as f64;
                            if source_frames > 0.0
                                && (item.source_offset > 0.0 || item.length.is_some())
                            {
                                let start_seconds = item.source_offset.max(0.0);
                                let end_seconds = item
                                    .length
                                    .map_or(f64::INFINITY, |length| start_seconds + length);
                                let start_norm =
                                    (start_seconds * sample_rate / source_frames).clamp(0.0, 1.0);
                                let end_norm =
                                    (end_seconds * sample_rate / source_frames).clamp(0.0, 1.0);
                                if start_norm > 0.0001 || end_norm < 0.9999 {
                                    if end_norm > start_norm
                                        && self.set_region_trim(
                                            track_id,
                                            region_id,
                                            start_norm as f32,
                                            end_norm as f32,
                                        )
                                    {
                                        edited = true;
                                    }
                                }
                            }
                            if (item.volume - 1.0).abs() > 0.0001
                                && self.set_region_gain(track_id, region_id, item.volume)
                            {
                                edited = true;
                            }
                            if item.fade_in > 0.0 || item.fade_out > 0.0 {
                                let visible_seconds = item.length.map_or_else(
                                    || (source_frames / sample_rate - item.source_offset).max(0.0),
                                    |length| length.max(0.0),
                                );
                                if visible_seconds > 0.0 {
                                    let fade_in =
                                        (item.fade_in / visible_seconds).clamp(0.0, 1.0) as f32;
                                    let fade_out =
                                        (item.fade_out / visible_seconds).clamp(0.0, 1.0) as f32;
                                    if self.set_region_fades(
                                        track_id, region_id, fade_in, fade_out,
                                    ) {
                                        edited = true;
                                    }
                                }
                            }
                            if edited {
                                imported_item_edits += 1;
                            }
                        }
                    }
                } else {
                    missing_files.push(file.to_owned());
                }
            }
        }
        let imported_midi_notes = midi_notes.len();
        if !midi_notes.is_empty()
            && !self.mutate_midi_note_contracts(true, |notes| {
                notes.extend(midi_notes.iter().cloned());
                true
            })
        {
            return Err(fail(NoteImportFailure::new(
                "note_publish_failed",
                "the REAPER MIDI item notes could not be published to the timeline",
            )));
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
            "midi_notes": imported_midi_notes,
            "automation_envelopes": imported_automation_envelopes,
            "automation_points": imported_automation_points,
            "item_edits": imported_item_edits,
            "tempo_imported": tempo_imported,
        }))
    }
}
