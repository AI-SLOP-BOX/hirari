//! Neutral template starter shared by the home page and any headless tooling.
//! Only the engine-backed template creation lives here; UI-specific decoration lives in `ameui/mod.rs`.

use hirari_core_bridge::HirariCore;

/// Creates a fresh project seeded with the named template's tracks. Shared by
/// the INIT_* flow and the AmeUI home page. The previous unsaved
/// project is abandoned (a new one is created) but any persisted MIDI
/// sidecar on disk is left alone.
pub(crate) fn create_template_project(core: &HirariCore, template: &str) -> Result<(), String> {
    if template == "ELECTRONIC" {
        return create_electronic_arrangement(core);
    }
    let template_tracks: &[(&str, u32)] = match template {
        "CINEMATIC SCORE" => &[
            ("Orchestra", 3),
            ("Strings", 2),
            ("Brass", 2),
            ("Percussion", 2),
            ("Piano", 1),
        ],
        "ATMOS MASTERING" => &[
            ("Mix Bus", 3),
            ("Atmos Bed", 0),
            ("Dialogue", 0),
            ("Master", 3),
        ],
        "VOICE-OVER PRO" => &[("Voice", 4), ("Music Bed", 0), ("Print Master", 3)],
        _ => &[
            ("Drums", 2),
            ("Bass", 2),
            ("Synth Lead", 2),
            ("Pads", 2),
            ("Main Out", 3),
        ],
    };
    create_native_template(core, template_tracks)
}

/// Returns a detailed peak/min envelope decoded from one of the bundled demo
/// loops when a region's source basename matches its demo track.
pub(crate) fn bundled_demo_waveform(track_name: &str, region_name: &str) -> Option<Vec<f32>> {
    let key = track_name.to_ascii_lowercase().replace(' ', "_");
    let region_key = region_name.to_ascii_lowercase();
    let source: &[u8] = match (key.as_str(), region_key.as_str()) {
        ("drums", "drums_short") => include_bytes!("../../resources/demo_audio/drums_short.wav"),
        ("drums", _) => include_bytes!("../../resources/demo_audio/drums.wav"),
        ("bass", _) => include_bytes!("../../resources/demo_audio/bass.wav"),
        ("sub", _) => include_bytes!("../../resources/demo_audio/sub.wav"),
        ("chords", _) => include_bytes!("../../resources/demo_audio/chords.wav"),
        ("lead", _) => include_bytes!("../../resources/demo_audio/lead.wav"),
        ("pads", "pads_short") => include_bytes!("../../resources/demo_audio/pads_short.wav"),
        ("pads", _) => include_bytes!("../../resources/demo_audio/pads.wav"),
        ("guitar_l", _) => include_bytes!("../../resources/demo_audio/guitar_l.wav"),
        ("guitar_r", _) => include_bytes!("../../resources/demo_audio/guitar_r.wav"),
        ("vocals", _) => include_bytes!("../../resources/demo_audio/vocals.wav"),
        ("bgv", _) => include_bytes!("../../resources/demo_audio/bgv.wav"),
        ("fx", _) => include_bytes!("../../resources/demo_audio/fx.wav"),
        _ => return None,
    };
    if region_key != key
        && !(key == "drums" && region_key == "drums_short")
        && !(key == "pads" && region_key == "pads_short")
    {
        return None;
    }
    let data = source.windows(4).position(|chunk| chunk == b"data")? + 8;
    let byte_len = u32::from_le_bytes(source.get(data - 4..data)?.try_into().ok()?) as usize;
    let end = data.checked_add(byte_len)?.min(source.len());
    let sample_count = end.saturating_sub(data) / 2;
    if sample_count < 128 {
        return None;
    }
    const BINS: usize = 512;
    let mut peaks = Vec::with_capacity(BINS * 2);
    for bin in 0..BINS {
        let start = data + sample_count * bin / BINS * 2;
        let stop = data + sample_count * (bin + 1) / BINS * 2;
        let mut high = -1.0_f32;
        let mut low = 1.0_f32;
        for sample in source[start..stop].chunks_exact(2) {
            let value = i16::from_le_bytes([sample[0], sample[1]]) as f32 / 32768.0;
            high = high.max(value);
            low = low.min(value);
        }
        peaks.extend([high, low]);
    }
    Some(peaks)
}

/// A seeded arrangement turns the first launch into a usable visual session:
/// eleven distinct tracks, real audio regions and a long-form song layout.
/// Each loop is an original, bundled mono WAV so the preview remains playable
/// without downloads or references to a user's media folders.
fn create_electronic_arrangement(core: &HirariCore) -> Result<(), String> {
    // (start, end, source-loop count): each rendered region follows the
    // visible phrase lengths in the reference session while still playing
    // real, repeated bundled audio through Hirari's region engine.
    const TRACKS: &[(&str, &str, &[(f64, f64, u32)])] = &[
        (
            "Drums",
            "drums",
            &[(21., 74., 2), (74., 185., 4), (185., 208., 1)],
        ),
        (
            "Bass",
            "bass",
            &[(16., 112., 6), (112., 208., 6), (208., 224., 1)],
        ),
        (
            "Sub",
            "sub",
            &[
                (52., 74., 2),
                (74., 111., 3),
                (111., 156., 3),
                (156., 185., 2),
                (185., 208., 2),
                (208., 224., 1),
            ],
        ),
        (
            "Chords",
            "chords",
            &[(16., 74., 4), (74., 185., 7), (185., 224., 3)],
        ),
        ("Lead", "lead", &[(74., 156., 5), (185., 224., 3)]),
        ("Pads", "pads", &[(16., 185., 6), (185., 208., 1)]),
        (
            "Guitar L",
            "guitar_l",
            &[
                (40., 76., 2),
                (78., 104., 2),
                (136., 176., 2),
                (176., 208., 2),
            ],
        ),
        (
            "Guitar R",
            "guitar_r",
            &[
                (56., 88., 2),
                (88., 120., 2),
                (120., 136., 1),
                (160., 184., 2),
                (184., 208., 2),
                (208., 224., 1),
            ],
        ),
        (
            "Vocals",
            "vocals",
            &[
                (20., 72., 3),
                (76., 156., 5),
                (156., 185., 2),
                (192., 224., 2),
            ],
        ),
        (
            "BGV",
            "bgv",
            &[(104., 128., 2), (136., 156., 2), (184., 208., 2)],
        ),
        (
            "FX",
            "fx",
            &[
                (16., 40., 2),
                (48., 64., 1),
                (80., 112., 2),
                (112., 128., 1),
                (144., 160., 1),
                (176., 192., 1),
                (208., 224., 1),
            ],
        ),
    ];

    core.new_project();
    if !core.remove_track(1) {
        return Err("starter track could not be replaced".into());
    }
    if !core.set_tempo(124.0) {
        return Err("could not set the electronic session tempo".into());
    }
    let _ = core.set_master_gain(0.9);
    let packaged_media = std::env::current_exe()
        .ok()
        .and_then(|executable| executable.parent().map(std::path::Path::to_path_buf))
        .and_then(|macos| macos.parent().map(std::path::Path::to_path_buf))
        .map(|contents| contents.join("Resources").join("demo_audio"))
        .filter(|path| path.is_dir());
    let media_root = packaged_media.unwrap_or_else(|| {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("demo_audio")
    });
    let mut vocal_track_id = 0;
    for &(name, file, regions) in TRACKS {
        let id = core.add_audio_track();
        if id == 0 || !core.set_track_name(id, name) {
            return Err(format!("could not create template track {name}"));
        }
        let fader = match name {
            "Drums" => 0.617,
            "Bass" => 0.495,
            "Sub" => 0.363,
            "Chords" => 0.431,
            "Lead" => 0.355,
            "Pads" => 0.275,
            "Guitar L" => 0.525,
            "Guitar R" => 0.519,
            "Vocals" => 0.741,
            "BGV" => 0.384,
            _ => 0.302,
        };
        let _ = core.set_track_fader(id, fader);
        if name == "Vocals" {
            vocal_track_id = id;
        }
        let path = media_root.join(format!("{file}.wav"));
        let path = path
            .to_str()
            .ok_or_else(|| format!("invalid bundled media path for {name}"))?;
        if !std::path::Path::new(path).is_file() {
            return Err(format!("bundled demo audio is missing for {name}"));
        }
        let source_loop_beats = if matches!(file, "drums" | "pads") {
            32.0
        } else {
            16.0
        };
        for &(start, end, loop_count) in regions {
            let beat = start;
            if !core.add_region_at_beat(id, path, beat) {
                return Err(format!(
                    "could not place the {name} demo loop at beat {beat}"
                ));
            }
            let loop_ratio = source_loop_beats * f64::from(loop_count) / (end - start);
            set_demo_region_loop(core, id, beat, loop_count, loop_ratio)?;
        }
        if matches!(name, "Drums" | "Pads") {
            let short_file = if name == "Drums" {
                "drums_short.wav"
            } else {
                "pads_short.wav"
            };
            let short_path = media_root.join(short_file);
            let short_path = short_path
                .to_str()
                .ok_or_else(|| format!("invalid bundled media path for the {name} outro"))?;
            if !core.add_region_at_beat(id, short_path, 208.0) {
                return Err(format!("could not place the {name} outro"));
            }
        }
        seed_arrangement_notes(core, id, name);
        if name == "Vocals" {
            let eq = hirari_core_bridge::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE;
            if !core.add_plugin(id, eq) {
                return Err("could not add the vocal channel EQ".into());
            }
            let bands = [
                (2, hirari_core_bridge::parametric_eq::BAND_LOW_SHELF),
                (3, 50.0),
                (4, 3.0),
                (5, 0.75),
                (6, hirari_core_bridge::parametric_eq::BAND_PEAK),
                (7, 160.0),
                (8, -2.5),
                (9, 1.1),
                (10, hirari_core_bridge::parametric_eq::BAND_PEAK),
                (11, 500.0),
                (12, 1.2),
                (13, 1.0),
                (14, hirari_core_bridge::parametric_eq::BAND_HIGH_SHELF),
                (15, 5_000.0),
                (16, 5.0),
                (17, 0.8),
            ];
            for (parameter_id, value) in bands {
                let normalized =
                    hirari_core_bridge::parametric_eq::to_normalized_parameter(parameter_id, value)
                        .ok_or_else(|| format!("invalid default EQ parameter {parameter_id}"))?;
                if !core.set_plugin_parameter(id, 0, parameter_id as u32, normalized) {
                    return Err(format!("could not set vocal EQ parameter {parameter_id}"));
                }
            }
            for effect in [1_u32, 5, 3] {
                if !core.add_plugin(id, effect) {
                    return Err(format!("could not add vocal channel effect {effect}"));
                }
            }
        }
    }
    let room_bus = core.add_aux_track();
    let delay_bus = core.add_aux_track();
    if room_bus == 0
        || delay_bus == 0
        || !core.set_track_name(room_bus, "Room Verb")
        || !core.set_track_name(delay_bus, "Delay 1/4")
        || !core.add_plugin(room_bus, 7)
        || !core.add_plugin(delay_bus, 6)
    {
        return Err("could not create the room and delay returns".into());
    }
    if vocal_track_id == 0
        || !core.set_send_route(vocal_track_id, room_bus, 0.126, false, true)
        || !core.set_send_route(vocal_track_id, delay_bus, 0.195, false, true)
    {
        return Err("could not route the vocal sends".into());
    }
    for (id, label, beat, color) in [
        (1, "Intro", 0.0, "#477EB6"),
        // Section spans follow the reference session's visible proportions
        // rather than equal-length placeholder blocks.
        (2, "Verse 1", 21.0, "#7148B6"),
        (3, "Pre", 55.0, "#B6457D"),
        (4, "Chorus", 74.0, "#CE7950"),
        (5, "Verse 2", 111.0, "#7148B6"),
        (6, "Chorus", 156.0, "#CE7950"),
        (7, "Bridge", 185.0, "#347E98"),
        (8, "Outro", 208.0, "#7148B6"),
    ] {
        if !core.upsert_marker(id, label, beat, color) {
            return Err(format!("could not create the {label} section marker"));
        }
    }
    core.set_playhead(core.beats_to_samples(110.4));
    Ok(())
}

/// Applies a loop count and a tempo-sync ratio to one newly inserted demo
/// region. The engine owns the real playback duration; the arrange model
/// reads that same loop count when drawing the full repeated region.
fn set_demo_region_loop(
    core: &HirariCore,
    track_id: u32,
    start_beat: f64,
    loop_count: u32,
    warp_ratio: f64,
) -> Result<(), String> {
    let layout: serde_json::Value = serde_json::from_str(&core.get_project_layout_json())
        .map_err(|error| format!("could not read demo region layout: {error}"))?;
    let start_sample = core.beats_to_samples(start_beat);
    let region_id = layout
        .as_array()
        .and_then(|tracks| {
            tracks.iter().find(|track| {
                track.get("id").and_then(serde_json::Value::as_u64) == Some(u64::from(track_id))
            })
        })
        .and_then(|track| track.get("regions").and_then(serde_json::Value::as_array))
        .and_then(|regions| {
            regions.iter().find(|region| {
                region.get("start").and_then(serde_json::Value::as_u64) == Some(start_sample)
            })
        })
        .and_then(|region| region.get("id").and_then(serde_json::Value::as_u64))
        .and_then(|id| u32::try_from(id).ok())
        .ok_or_else(|| format!("could not find demo region at beat {start_beat}"))?;
    if !core.set_region_loop_count(track_id, region_id, loop_count) {
        return Err(format!(
            "could not set demo loop count at beat {start_beat}"
        ));
    }
    if !core.set_region_warp_ratio(track_id, region_id, warp_ratio) {
        return Err(format!(
            "could not set demo phrase length at beat {start_beat}"
        ));
    }
    Ok(())
}

/// Seed real MIDI note data for the melodic lanes so the arranger can show
/// the same mix of note patterns and audio waveforms as the reference session.
fn seed_arrangement_notes(core: &HirariCore, track_id: u32, name: &str) {
    let phrases: &[f64] = match name {
        "Bass" => &[16., 48., 64., 112., 144., 176., 192.],
        "Chords" => &[16., 74., 185.],
        // These note groups form the visible clip blocks in the starter
        // arrangement, so anchor them to the reference song sections.
        "Sub" => &[
            52., 74., 90., 106., 122., 138., 154., 170., 185., 201., 208.,
        ],
        "Lead" => &[74., 90., 106., 122., 192., 208.],
        _ => return,
    };
    let to_samples = |beat: f64| core.beats_to_samples(beat);
    for &phrase in phrases {
        match name {
            "Bass" => {
                let riff = [
                    36, 36, 43, 36, 46, 36, 43, 38, 36, 36, 43, 36, 48, 46, 43, 38,
                ];
                for (step, pitch) in riff.into_iter().enumerate() {
                    let start = phrase + step as f64 * 2.0;
                    let length = [2.15, 2.25, 2.1, 2.3][step % 4];
                    core.set_midi_note(
                        track_id,
                        pitch,
                        92,
                        to_samples(start),
                        to_samples(start + length).saturating_sub(to_samples(start)),
                    );
                }
            }
            "Sub" => {
                let length = match phrase as u32 {
                    52 => 21.6,
                    170 => 14.7,
                    185 => 16.0,
                    _ => 15.8,
                };
                // A bass drone reads as a single solid block at full-song
                // zoom. Give the sub lane a restrained four-note contour so
                // its MIDI identity remains visible in the arranger overview.
                const SUB_PITCHES: [u8; 4] = [36, 39, 41, 38];
                let mut offset = 0.0;
                let mut step = 0;
                while offset < length {
                    let start = phrase + offset;
                    // Keep the notes nearly touching; the arranger groups
                    // close spans into phrase clips while drawing each pitch
                    // bar independently inside the clip.
                    let note_length = (length - offset).min(7.95);
                    core.set_midi_note(
                        track_id,
                        SUB_PITCHES[step % SUB_PITCHES.len()],
                        84,
                        to_samples(start),
                        to_samples(start + note_length).saturating_sub(to_samples(start)),
                    );
                    offset += 8.0;
                    step += 1;
                }
            }
            "Chords" => {
                let chord_steps = [[60, 64, 67], [57, 60, 64], [53, 57, 60], [55, 59, 62]];
                let section_end = if phrase < 74.0 {
                    74.0
                } else if phrase < 185.0 {
                    185.0
                } else {
                    224.0
                };
                let mut step = 0_usize;
                let mut start = phrase;
                while start < section_end {
                    let chord = chord_steps[step % chord_steps.len()];
                    let note_length = (section_end - start - 0.3).clamp(0.5, 3.8);
                    for pitch in chord {
                        core.set_midi_note(
                            track_id,
                            pitch,
                            76,
                            to_samples(start),
                            to_samples(start + note_length).saturating_sub(to_samples(start)),
                        );
                    }
                    start += 4.0;
                    step += 1;
                }
            }
            "Lead" => {
                let melody = [
                    72, 76, 79, 81, 84, 81, 79, 76, 74, 76, 79, 81, 79, 76, 74, 72,
                ];
                let note_count = if phrase == 122.0 { 10 } else { melody.len() };
                for (step, pitch) in melody.into_iter().take(note_count).enumerate() {
                    let start = phrase + step as f64;
                    let length = [1.35, 1.1, 1.55, 1.0][step % 4];
                    core.set_midi_note(
                        track_id,
                        pitch,
                        80,
                        to_samples(start),
                        to_samples(start + length).saturating_sub(to_samples(start)),
                    );
                }
            }
            _ => {}
        }
    }
    if name == "Bass" {
        // Continue the first bass section through the end of Chorus 1. Leave
        // a short visible clip seam before the next section at beat 112.
        for (step, pitch) in [36, 36, 43, 36, 46, 36, 43, 38].into_iter().enumerate() {
            let start = 96.0 + step as f64 * 2.0;
            let length = if step == 7 { 1.88 } else { 2.1 };
            core.set_midi_note(
                track_id,
                pitch,
                92,
                to_samples(start),
                to_samples(start + length).saturating_sub(to_samples(start)),
            );
        }
    }
}

fn create_native_template(
    core: &HirariCore,
    template_tracks: &[(&str, u32)],
) -> Result<(), String> {
    // A brand-new project takes over, keeping the previous project's track
    // id 1 as the default bus the same way `core.new_project()` does.
    core.new_project();
    if !core.remove_track(1) {
        return Err("starter track could not be replaced".into());
    }
    for &(name, track_type) in template_tracks {
        let id = core.add_track(track_type);
        if id == 0 || !core.set_track_name(id, name) {
            return Err(format!("could not create template track {name}"));
        }
    }
    Ok(())
}
