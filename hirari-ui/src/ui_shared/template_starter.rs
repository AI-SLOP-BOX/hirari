//! Neutral template starter shared by the home page and any headless tooling.
//! Only the engine-backed template creation lives here; UI-specific decoration lives in `ameui/mod.rs`.

use hirari_core_bridge::HirariCore;

/// One user template saved under the user templates directory: the
/// file stem the start page shows as the button label, and the file
/// itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UserTemplate {
    pub label: String,
    pub path: std::path::PathBuf,
}

/// User templates directory: `<config>/hirari-ui/templates`, rooted the
/// same way the other Hirari user dirs are (`HIRARI_CONFIG_DIR`, then
/// `XDG_CONFIG_HOME`, `APPDATA`, finally `$HOME/.config` — the exact
/// resolution `ui_shared::preferences::settings_path` and
/// `ui_shared::recent_projects` use). There is no templates-dir
/// preference; this convention is the root.
pub(crate) fn user_templates_dir() -> Option<std::path::PathBuf> {
    let config = std::env::var_os("HIRARI_CONFIG_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from))
        .or_else(|| {
            std::env::var_os("APPDATA")
                .map(std::path::PathBuf::from)
                .or_else(|| {
                    std::env::var_os("HOME")
                        .map(|home| std::path::PathBuf::from(home).join(".config"))
                })
        })?;
    Some(config.join("hirari-ui").join("templates"))
}

/// Creates the user templates directory (the Save-as-Template dialog
/// seeds there, and a picker needs an existing directory) and returns
/// it; `None` when no config root is available or creation fails.
pub(crate) fn ensure_user_templates_dir() -> Option<std::path::PathBuf> {
    let dir = user_templates_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Lists the user templates in `dir`: regular `.hirari` files
/// (extension matched case-insensitively), labelled by file stem and
/// sorted by label then path. A missing or unreadable directory lists
/// nothing, so the start page shows exactly the built-in templates.
pub(crate) fn list_user_templates_in(dir: &std::path::Path) -> Vec<UserTemplate> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut templates: Vec<UserTemplate> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file() {
                return None;
            }
            if !path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("hirari"))
            {
                return None;
            }
            let label = path.file_stem()?.to_str()?.trim();
            if label.is_empty() {
                return None;
            }
            Some(UserTemplate {
                label: label.to_owned(),
                path,
            })
        })
        .collect();
    templates.sort_by(|a, b| {
        a.label
            .to_lowercase()
            .cmp(&b.label.to_lowercase())
            .then_with(|| a.path.cmp(&b.path))
    });
    templates
}

/// The user templates from [`user_templates_dir`]; empty when the
/// directory is unavailable or holds no `.hirari` files.
pub(crate) fn list_user_templates() -> Vec<UserTemplate> {
    user_templates_dir()
        .map(|dir| list_user_templates_in(&dir))
        .unwrap_or_default()
}

/// Creates a fresh project seeded with the named template's tracks. Shared by
/// the INIT_* flow and the AmeUI home page. The previous unsaved
/// project is abandoned (a new one is created) but any persisted MIDI
/// sidecar on disk is left alone.
pub(crate) fn create_template_project(core: &HirariCore, template: &str) -> Result<(), String> {
    // User templates reach this same entry point carrying their
    // `.hirari` file path instead of a built-in name: the start page's
    // `genesis.template.{path}` buttons hand the path through as the
    // template string. Built-in names never carry a `.hirari`
    // extension, so this branch cannot hijack them; a missing or
    // corrupt file is a load failure here (surfaced as TEMPLATE FAILED
    // at the dispatch site), never the default track set below. The
    // document loads ahead of any mutation in the core loaders, so a
    // rejected template leaves the previous project untouched.
    if std::path::Path::new(template)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("hirari"))
    {
        return if core.load_project(template) {
            Ok(())
        } else {
            Err(format!("could not load template {template}"))
        };
    }
    // Transactional built-in starters (round-36 P3): capture the
    // outgoing project before the starter's new_project() destroys
    // it, and restore it verbatim if any build step fails — a
    // half-built template (missing demo audio, failed EQ insert)
    // must not leave the previous project abandoned. Capture
    // failure (None) proceeds unprotected, as before.
    let capture = core.capture_project_rollback();
    let result = create_builtin_template(core, template);
    if result.is_err() {
        if let Some(capture) = &capture {
            if core.restore_project_rollback(capture) {
                return result;
            }
            return Err(format!(
                "{}; project rollback also failed — partial template state may remain",
                result.unwrap_err()
            ));
        }
    }
    result
}

fn create_builtin_template(core: &HirariCore, template: &str) -> Result<(), String> {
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
        // BLANK is the start page's empty-session choice (the transition
        // layer handles it itself); this arm serves direct callers such
        // as the preview env var.
        "BLANK" => &[
            ("Drums", 2),
            ("Bass", 2),
            ("Synth Lead", 2),
            ("Pads", 2),
            ("Main Out", 3),
        ],
        // Unknown built-in names fail like corrupt template files do,
        // instead of silently seeding the BLANK track set.
        other => return Err(format!("unknown template {other}")),
    };
    create_native_template(core, template_tracks)
}

/// Creates a playable session with bundled audio and editable instrument parts.
fn create_electronic_arrangement(core: &HirariCore) -> Result<(), String> {
    // The track order is shared by the arranger and mixer. The MIDI tracks
    // play through Hirari's built-in instrument.
    const TRACK_ORDER: &[&str] = &[
        "Drums", "Bass", "Sub", "Chords", "Lead", "Pads", "Guitar L", "Guitar R", "Vocals", "BGV",
        "FX",
    ];
    // (start, end, source-loop count).
    const AUDIO_TRACKS: &[(&str, &str, &[(f64, f64, u32)])] = &[
        (
            "Drums",
            "drums",
            &[(21., 74., 2), (74., 185., 4), (185., 208., 1)],
        ),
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

    let media_root = electronic_demo_directory(|directory| {
        AUDIO_TRACKS
            .iter()
            .map(|(_, file, _)| *file)
            .chain(["drums_short", "pads_short"])
            .all(|file| directory.join(format!("{file}.wav")).is_file())
    })
    .ok_or("The Electronic template’s bundled audio could not be found")?;

    core.new_project();
    if !core.remove_track(1) {
        return Err("starter track could not be replaced".into());
    }
    if !core.set_tempo(124.0) {
        return Err("could not set the electronic session tempo".into());
    }
    let _ = core.set_master_gain(0.9);
    let mut vocal_track_id = 0;
    for &name in TRACK_ORDER {
        let audio = AUDIO_TRACKS.iter().find(|(label, _, _)| *label == name);
        let id = if audio.is_some() {
            core.add_audio_track()
        } else {
            core.add_instrument_track()
        };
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
        if let Some(&(_, file, regions)) = audio {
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
        } else {
            seed_arrangement_notes(core, id, name);
        }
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

fn electronic_demo_directory(
    is_complete: impl Fn(&std::path::Path) -> bool,
) -> Option<std::path::PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(executable) = std::env::current_exe() {
        if let Some(bin) = executable.parent() {
            candidates.push(bin.join("resources/demo_audio"));
            if let Some(prefix) = bin.parent() {
                candidates.push(prefix.join("Resources/demo_audio"));
                candidates.push(prefix.join("share/hirari/demo_audio"));
            }
            candidates.extend(
                bin.ancestors()
                    .take(4)
                    .map(|root| root.join("hirari-ui/resources/demo_audio")),
            );
        }
    }
    candidates.push(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/demo_audio"));
    if let Ok(directory) = std::env::current_dir() {
        candidates.push(directory.join("hirari-ui/resources/demo_audio"));
    }
    candidates
        .into_iter()
        .find(|directory| is_complete(directory))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_shared::arrange_model::{parse_arrange_tracks, parse_midi_notes};

    fn template_test_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-user-templates-{}-{}-{}",
            label,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn user_template_listing_scans_hirari_files_sorted_by_label() {
        let dir = template_test_dir("listing");
        for name in ["Beta.hirari", "alpha.HIRARI", "Gamma.Hirari"] {
            std::fs::write(dir.join(name), b"{}").unwrap();
        }
        // Non-projects and directories named like projects never list.
        std::fs::write(dir.join("notes.txt"), b"notes").unwrap();
        std::fs::create_dir(dir.join("Folder.hirari")).unwrap();

        let templates = list_user_templates_in(&dir);
        assert_eq!(
            templates
                .iter()
                .map(|template| template.label.as_str())
                .collect::<Vec<_>>(),
            vec!["alpha", "Beta", "Gamma"]
        );
        assert_eq!(
            templates[1].path,
            dir.join("Beta.hirari"),
            "each listing carries its file path for the template load"
        );

        // A missing directory lists nothing (the start page then
        // shows only the built-in templates).
        assert!(list_user_templates_in(&dir.join("missing")).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hirari_path_template_loads_and_bad_templates_fail() {
        let dir = template_test_dir("load");
        let seeded = dir.join("Seeded Template.hirari");
        let seed_core = HirariCore::new().expect("engine");
        let track = seed_core.add_audio_track();
        assert_ne!(track, 0);
        assert!(seed_core.set_track_name(track, "Seeded Track"));
        assert!(
            seed_core.save_project_autosave(seeded.to_str().unwrap()),
            "seed template must save"
        );

        // The path-carrying template the start page dispatches loads
        // through this same entry point as the built-in names.
        let core = HirariCore::new().expect("engine");
        create_template_project(&core, seeded.to_str().unwrap())
            .expect("user template path must load");
        let tracks = parse_arrange_tracks(&core.get_project_layout_json(), |samples| {
            core.samples_to_beats(samples)
        });
        assert!(
            tracks.iter().any(|track| track.name == "Seeded Track"),
            "loaded template must carry its tracks: {tracks:?}"
        );

        // Corrupt and missing template files are load failures, never
        // the BLANK track set.
        let corrupt = dir.join("Broken.hirari");
        std::fs::write(&corrupt, b"not a project").unwrap();
        let error = create_template_project(&core, corrupt.to_str().unwrap())
            .expect_err("corrupt template must fail");
        assert!(error.contains("could not load template"), "{error}");
        let missing = dir.join("Gone.hirari");
        let error = create_template_project(&core, missing.to_str().unwrap())
            .expect_err("missing template must fail");
        assert!(error.contains("could not load template"), "{error}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unknown_template_name_fails_and_blank_still_seeds() {
        let core = HirariCore::new().expect("engine");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "Keep Me"));

        // An unknown built-in name is a failure (surfaced as TEMPLATE
        // FAILED at the dispatch sites), not a silent BLANK session,
        // and it leaves the current project untouched.
        let error = create_template_project(&core, "NO SUCH TEMPLATE")
            .expect_err("unknown template name must fail");
        assert!(error.contains("unknown template"), "{error}");
        let tracks = parse_arrange_tracks(&core.get_project_layout_json(), |samples| {
            core.samples_to_beats(samples)
        });
        assert!(
            tracks.iter().any(|track| track.name == "Keep Me"),
            "refused template must leave the project intact: {tracks:?}"
        );

        // BLANK still seeds its default track set for direct callers.
        create_template_project(&core, "BLANK").expect("BLANK template");
        let tracks = parse_arrange_tracks(&core.get_project_layout_json(), |samples| {
            core.samples_to_beats(samples)
        });
        let names: Vec<&str> = tracks.iter().map(|track| track.name.as_str()).collect();
        assert!(names.contains(&"Drums"), "{names:?}");
        assert!(names.contains(&"Main Out"), "{names:?}");
    }

    #[test]
    fn electronic_instruments_render_their_editable_midi() {
        let core = HirariCore::new().expect("engine");
        create_template_project(&core, "ELECTRONIC").expect("Electronic template");
        let tracks = parse_arrange_tracks(&core.get_project_layout_json(), |samples| {
            core.samples_to_beats(samples)
        });
        let notes = parse_midi_notes(&core.midi_notes_json(), |samples| {
            core.samples_to_beats(samples)
        });
        let directory =
            std::env::temp_dir().join(format!("hirari-midi-template-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        for (name, beat) in [
            ("Bass", 16.0),
            ("Sub", 52.0),
            ("Chords", 16.0),
            ("Lead", 74.0),
        ] {
            let track = tracks.iter().find(|track| track.name == name).unwrap();
            assert_eq!(track.kind, "Instrument");
            assert!(track.clips.is_empty(), "{name} must have no backing audio");
            assert!(notes.iter().any(|note| note.track_id == track.id));
            for other in &tracks {
                core.set_mute(other.id, other.id != track.id);
            }
            let path = directory.join(format!("{name}.wav"));
            let path_str = path.to_str().unwrap();
            assert!(
                core.bounce_project_range(
                    path_str,
                    0,
                    core.beats_to_samples(beat),
                    core.beats_to_samples(beat + 2.0),
                ),
                "{name} must render"
            );
            assert!(
                core.validate_render_output(path_str, true),
                "{name} rendered silence"
            );
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(directory).unwrap();
    }
}
