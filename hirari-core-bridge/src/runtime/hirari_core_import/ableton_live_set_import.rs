// Ableton Live Set (`.als`) migration import.
//
// Reads a gzip-compressed or plain XML Live Set and imports the supported
// subset into the live project under one undo transaction: master tempo,
// AudioTrack/MidiTrack names, mixer volume/pan/mute/solo, audio clip
// sample references placed at CurrentStart beats, MIDI clip notes routed
// to their owning MIDI track, and locator markers.

use flate2::read::GzDecoder;
use std::io::Read;

const MAX_ALS_DECOMPRESSED_BYTES: u64 = 64 * 1024 * 1024;

fn als_clean_text(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_control() || *character == ' ')
        .take(256)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn als_attr_f64(node: roxmltree::Node<'_, '_>) -> Option<f64> {
    node.attribute("Value")
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite())
}

fn als_attr_bool(node: roxmltree::Node<'_, '_>) -> Option<bool> {
    match node.attribute("Value")?.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

fn als_value_text(node: roxmltree::Node<'_, '_>, tag: &str) -> Option<String> {
    node.descendants()
        .find(|candidate| candidate.tag_name().name() == tag)
        .and_then(|candidate| candidate.attribute("Value"))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn als_value_f64(node: roxmltree::Node<'_, '_>, tag: &str) -> Option<f64> {
    node.descendants()
        .filter(|candidate| candidate.tag_name().name() == tag)
        .find_map(als_attr_f64)
}

fn als_track_name(track: roxmltree::Node<'_, '_>) -> Option<String> {
    als_value_text(track, "UserName")
        .or_else(|| als_value_text(track, "EffectiveName"))
        .map(|name| als_clean_text(&name))
        .filter(|name| !name.is_empty())
}

fn als_mixer_manual(track: roxmltree::Node<'_, '_>, group: &str) -> Option<f64> {
    let mixer = track
        .children()
        .find(|child| child.tag_name().name() == "Mixer")?;
    let group_node = mixer
        .descendants()
        .find(|candidate| candidate.tag_name().name() == group)?;
    group_node
        .descendants()
        .filter(|candidate| candidate.tag_name().name() == "Manual")
        .find_map(als_attr_f64)
}

fn als_mixer_bool(track: roxmltree::Node<'_, '_>, group: &str) -> Option<bool> {
    let mixer = track
        .children()
        .find(|child| child.tag_name().name() == "Mixer")?;
    let group_node = mixer
        .descendants()
        .find(|candidate| candidate.tag_name().name() == group)?;
    group_node
        .descendants()
        .filter(|candidate| candidate.tag_name().name() == "Manual")
        .find_map(als_attr_bool)
}

fn als_tempo(node: roxmltree::Node<'_, '_>) -> Option<f64> {
    for candidate in node.descendants() {
        if candidate.tag_name().name() != "Tempo" {
            continue;
        }
        let value = als_attr_f64(candidate).or_else(|| {
            candidate
                .children()
                .find(|child| child.tag_name().name() == "Tempo")
                .and_then(als_attr_f64)
        });
        if let Some(bpm) = value {
            if (20.0..=300.0).contains(&bpm) {
                return Some(bpm);
            }
        }
    }
    None
}

fn als_sample_display_path(clip: roxmltree::Node<'_, '_>) -> String {
    als_value_text(clip, "RelativePath")
        .or_else(|| als_value_text(clip, "Path"))
        .unwrap_or_else(|| "unknown sample".to_owned())
}

fn als_resolve_sample_path(als_path: &str, clip: roxmltree::Node<'_, '_>) -> Option<String> {
    let base = Path::new(als_path).parent().unwrap_or_else(|| Path::new("."));
    if let Some(relative) = als_value_text(clip, "RelativePath") {
        let candidate = base.join(relative.replace('\\', "/"));
        if candidate.is_file() {
            return candidate.to_str().map(str::to_owned);
        }
    }
    if let Some(absolute) = als_value_text(clip, "Path") {
        let candidate = PathBuf::from(absolute.replace('\\', "/"));
        if candidate.is_file() {
            return candidate.to_str().map(str::to_owned);
        }
    }
    None
}

impl HirariCore {
    /// Imports an Ableton Live Set (`.als`, gzip-compressed or plain XML)
    /// as a migration aid. The supported subset is declared in the report
    /// and docs: master tempo, AudioTrack/MidiTrack names and mixer
    /// volume/pan/mute/solo, audio clips resolved against the ALS folder,
    /// MIDI clip notes, and locator markers. One undo transaction named
    /// `Import Ableton Live Set`.
    pub fn import_ableton_live_set_diagnostic_json(&self, path: &str) -> String {
        match self.import_ableton_live_set_inner(path) {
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

    fn import_ableton_live_set_inner(
        &self,
        path: &str,
    ) -> Result<serde_json::Value, NoteImportFailure> {
        if path.trim().is_empty() || path.contains('\0') {
            return Err(NoteImportFailure::new(
                "invalid_import_path",
                "Ableton Live Set path is required",
            ));
        }
        let bytes = std::fs::read(path).map_err(|error| {
            NoteImportFailure::new(
                "read_failed",
                format!("Ableton Live Set could not be read: {error}"),
            )
        })?;
        let xml = if bytes.starts_with(&[0x1f, 0x8b]) {
            let decoder = GzDecoder::new(bytes.as_slice());
            let mut text = String::new();
            decoder
                .take(MAX_ALS_DECOMPRESSED_BYTES)
                .read_to_string(&mut text)
                .map_err(|_| {
                    NoteImportFailure::new("invalid_als", "the gzip XML could not be decoded")
                })?;
            text
        } else {
            String::from_utf8(bytes).map_err(|_| {
                NoteImportFailure::new("invalid_als", "the Live Set is not UTF-8 XML")
            })?
        };
        let document = roxmltree::Document::parse(&xml)
            .map_err(|_| NoteImportFailure::new("invalid_als", "the Live Set XML is malformed"))?;
        let root = document.root_element();
        let live_set = if root.tag_name().name() == "LiveSet" {
            root
        } else {
            root.descendants()
                .find(|node| node.tag_name().name() == "LiveSet")
                .ok_or_else(|| {
                    NoteImportFailure::new(
                        "invalid_als",
                        "the XML contains no Ableton LiveSet element",
                    )
                })?
        };
        let tracks: Vec<roxmltree::Node<'_, '_>> = live_set
            .descendants()
            .filter(|node| {
                matches!(
                    node.tag_name().name(),
                    "AudioTrack" | "MidiTrack"
                )
            })
            .collect();
        let locators: Vec<roxmltree::Node<'_, '_>> = live_set
            .descendants()
            .filter(|node| node.tag_name().name() == "Locator")
            .collect();
        if tracks.is_empty() && locators.is_empty() {
            return Err(NoteImportFailure::new(
                "empty_import",
                "the Ableton Live Set contains nothing to import",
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
        let master_tempo = live_set
            .descendants()
            .find(|node| node.tag_name().name() == "MasterTrack")
            .and_then(als_tempo)
            .or_else(|| als_tempo(live_set));
        self.begin_undo_transaction("Import Ableton Live Set");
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
        let mut tempo_imported = false;
        if let Some(bpm) = master_tempo {
            if self.set_tempo(bpm as f32) {
                tempo_imported = true;
            }
        }
        let mut imported_tracks = 0usize;
        let mut imported_regions = 0usize;
        let mut missing_files: Vec<String> = Vec::new();
        let mut midi_notes: Vec<crate::project_contracts::MidiNoteContract> = Vec::new();
        for (index, track) in tracks.iter().enumerate() {
            let is_midi = track.tag_name().name() == "MidiTrack";
            let track_id = if is_midi {
                self.add_midi_track()
            } else {
                self.add_audio_track()
            };
            if track_id == 0 {
                return Err(fail(NoteImportFailure::new(
                    "track_create_failed",
                    "an Ableton track could not be created",
                )));
            }
            imported_tracks += 1;
            let name = als_track_name(*track)
                .unwrap_or_else(|| format!("Live Track {}", index + 1));
            let _ = self.set_track_name(track_id, &name);
            if let Some(volume) = als_mixer_manual(*track, "Volume") {
                if volume.is_finite() && (volume - 1.0).abs() > 0.0001 {
                    let _ = self.set_track_volume_with_stack(track_id, volume.clamp(0.0, 4.0) as f32);
                }
            }
            if let Some(pan) = als_mixer_manual(*track, "Pan") {
                if pan.is_finite() && pan.abs() > 0.0001 {
                    self.set_track_pan(track_id, pan.clamp(-1.0, 1.0) as f32);
                }
            }
            if als_mixer_bool(*track, "TrackActivator") == Some(false) {
                let _ = self.set_mute_checked(track_id, true);
            }
            if als_mixer_bool(*track, "Solo") == Some(true) {
                let _ = self.set_solo_checked(track_id, true);
            }
            if is_midi {
                for clip in track
                    .descendants()
                    .filter(|node| node.tag_name().name() == "MidiClip")
                {
                    let clip_start = als_value_f64(clip, "CurrentStart").unwrap_or(0.0).max(0.0);
                    for key_track in clip
                        .descendants()
                        .filter(|node| node.tag_name().name() == "KeyTrack")
                    {
                        let pitch = als_value_f64(key_track, "MidiKey")
                            .map(|value| value.round().clamp(0.0, 127.0) as u8)
                            .unwrap_or(60);
                        for note in key_track
                            .descendants()
                            .filter(|node| node.tag_name().name() == "MidiNote")
                        {
                            if midi_notes.len() >= 100_000 {
                                break;
                            }
                            let start_beat =
                                clip_start + als_value_f64(note, "Time").unwrap_or(0.0).max(0.0);
                            let length_beats =
                                als_value_f64(note, "Duration").unwrap_or(1.0).max(0.000_001);
                            let velocity = als_value_f64(note, "Velocity")
                                .map(|value| value.round().clamp(1.0, 127.0) as u8)
                                .unwrap_or(100);
                            let start_sample = self.beats_to_samples(start_beat);
                            let end_sample = self.beats_to_samples(start_beat + length_beats);
                            let contract = crate::project_contracts::MidiNoteContract {
                                track_id,
                                region_id: 0,
                                pitch,
                                midi_channel: 0,
                                articulation: 0,
                                velocity,
                                start_sample,
                                length_samples: end_sample.saturating_sub(start_sample).max(1),
                                lyric: String::new(),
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
                }
            } else {
                for clip in track
                    .descendants()
                    .filter(|node| node.tag_name().name() == "AudioClip")
                {
                    let start_beat = als_value_f64(clip, "CurrentStart").unwrap_or(0.0).max(0.0);
                    let Some(sample_path) = als_resolve_sample_path(path, clip) else {
                        missing_files.push(als_sample_display_path(clip));
                        continue;
                    };
                    if self.add_region_at_beat(track_id, &sample_path, start_beat) {
                        imported_regions += 1;
                    } else {
                        missing_files.push(als_sample_display_path(clip));
                    }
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
                "the Ableton MIDI notes could not be published to the timeline",
            )));
        }
        let mut imported_markers = 0usize;
        for (index, locator) in locators.iter().enumerate() {
            let id = u32::try_from(index + 1).unwrap_or(1);
            let label = als_value_text(*locator, "Name")
                .map(|name| als_clean_text(&name))
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| format!("Mark {id}"));
            let Some(position) = als_value_f64(*locator, "Time")
                .or_else(|| als_value_f64(*locator, "Position"))
            else {
                continue;
            };
            if position < 0.0 || !position.is_finite() {
                continue;
            }
            if self.upsert_marker(id, &label, position, "#646496") {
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
            "operation": "import_ableton_live_set",
            "tracks": imported_tracks,
            "regions": imported_regions,
            "midi_notes": imported_midi_notes,
            "markers": imported_markers,
            "missing_files": missing_files,
            "tempo_imported": tempo_imported,
        }))
    }
}
