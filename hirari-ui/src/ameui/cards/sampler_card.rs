//! Sampler card (MIDI page): loads the selected audio region into a
//! pitched preview sampler, detects its root pitch and plays note pads
//! through the engine's preview sample bus.
use crate::ameui::*;

const SAMPLER_NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
const SAMPLER_PAD_OFFSETS: [u8; 8] = [0, 2, 4, 5, 7, 9, 11, 12];
const SAMPLER_ENVELOPE_PRESETS: [(&str, f32, f32, f32, f32); 3] = [
    ("RAW", 0.0, 0.0, 1.0, 0.0),
    ("PLUCK", 5.0, 100.0, 0.7, 100.0),
    ("PAD", 50.0, 200.0, 0.5, 300.0),
];

fn sampler_note_name(pitch: u8) -> String {
    format!(
        "{}{}",
        SAMPLER_NOTE_NAMES[(pitch % 12) as usize],
        i32::from(pitch) / 12 - 1
    )
}

impl HirariAmeApp {
    pub(crate) fn sampler_card_view(&self) -> View {
        let state_json = self
            .core
            .as_ref()
            .map(|core| core.sampler_state_json())
            .unwrap_or_default();
        let parsed: serde_json::Value =
            serde_json::from_str(&state_json).unwrap_or(serde_json::Value::Null);
        let loaded = parsed["loaded"].as_bool().unwrap_or(false);
        let root_pitch = parsed["root_pitch"].as_u64().unwrap_or(60).min(127) as u8;
        let root_name = parsed["root_name"].as_str().unwrap_or("C4").to_owned();
        let sample_name = parsed["name"].as_str().unwrap_or("").to_owned();
        let frames = parsed["frames"].as_u64().unwrap_or(0);
        let loop_enabled = parsed["loop"].as_bool().unwrap_or(false);

        let load_core = self.core.clone();
        let load_clip = self.selected_clip.clone();
        let load_status = self.sampler_status.clone();
        let load_button = ButtonView::new("LOAD REGION")
            .action_id("sampler.load_region")
            .secondary()
            .tooltip("Load the selected audio region into the sampler and detect its root pitch")
            .on_press(move |_| {
                let Some(core) = &load_core else {
                    load_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let Some((track_id, clip_id)) = load_clip.get() else {
                    load_status.set("SAMPLER: NO REGION".to_owned());
                    return;
                };
                if clip_id <= 0 {
                    load_status.set("SAMPLER: NO REGION".to_owned());
                    return;
                }
                let response = core.sampler_load_region_json(track_id, clip_id as u32);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    load_status.set(format!(
                        "SAMPLER LOADED: {} {} FRAMES ROOT {}",
                        parsed["name"].as_str().unwrap_or("Region"),
                        parsed["frames"].as_u64().unwrap_or(0),
                        parsed["root_name"].as_str().unwrap_or("C4"),
                    ));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    load_status.set(format!("SAMPLER: {code}"));
                }
            });

        let clear_core = self.core.clone();
        let clear_status = self.sampler_status.clone();
        let clear_button = ButtonView::new("CLEAR")
            .action_id("sampler.clear")
            .secondary()
            .tooltip("Unload the sampler sample")
            .on_press(move |_| {
                let Some(core) = &clear_core else {
                    clear_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let response = core.sampler_clear_json();
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    clear_status.set("SAMPLER CLEARED".to_owned());
                } else {
                    clear_status.set("SAMPLER CLEAR FAILED".to_owned());
                }
            });

        let root_down_core = self.core.clone();
        let root_down_status = self.sampler_status.clone();
        let root_down = ButtonView::new("ROOT -1")
            .action_id("sampler.root_down")
            .secondary()
            .tooltip("Lower the sampler root note by one semitone")
            .on_press(move |_| {
                let Some(core) = &root_down_core else {
                    root_down_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let response = core.sampler_set_root_json(root_pitch.saturating_sub(1));
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    root_down_status.set(format!(
                        "SAMPLER ROOT {}",
                        parsed["root_name"].as_str().unwrap_or("C4")
                    ));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    root_down_status.set(format!("SAMPLER: {code}"));
                }
            });
        let root_up_core = self.core.clone();
        let root_up_status = self.sampler_status.clone();
        let root_up = ButtonView::new("ROOT +1")
            .action_id("sampler.root_up")
            .secondary()
            .tooltip("Raise the sampler root note by one semitone")
            .on_press(move |_| {
                let Some(core) = &root_up_core else {
                    root_up_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let response = core.sampler_set_root_json(root_pitch.saturating_add(1).min(127));
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    root_up_status.set(format!(
                        "SAMPLER ROOT {}",
                        parsed["root_name"].as_str().unwrap_or("C4")
                    ));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    root_up_status.set(format!("SAMPLER: {code}"));
                }
            });
        let loop_core = self.core.clone();
        let loop_status = self.sampler_status.clone();
        let loop_button = ButtonView::new(if loop_enabled { "LOOP ON" } else { "LOOP OFF" })
            .action_id("sampler.loop_toggle")
            .secondary()
            .tooltip("Toggle looping of the triggered sampler sample")
            .on_press(move |_| {
                let Some(core) = &loop_core else {
                    loop_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let response = core.sampler_set_loop_json(!loop_enabled);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    let on = parsed["loop"].as_bool().unwrap_or(false);
                    loop_status.set(format!("SAMPLER LOOP {}", if on { "ON" } else { "OFF" }));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    loop_status.set(format!("SAMPLER: {code}"));
                }
            });
        let env_core = self.core.clone();
        let env_state = self.sampler_env_preset.clone();
        let env_status = self.sampler_status.clone();
        let env_label = SAMPLER_ENVELOPE_PRESETS[(self.sampler_env_preset.get().min(2)) as usize].0;
        let env_button = ButtonView::new(format!("ENV {env_label}"))
            .action_id("sampler.env_preset")
            .secondary()
            .tooltip("Cycle the sampler amp envelope: RAW, PLUCK, PAD")
            .on_press(move |_| {
                let next = (env_state.get() + 1) % 3;
                let Some(core) = &env_core else {
                    env_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let (label, attack, decay, sustain, release) =
                    SAMPLER_ENVELOPE_PRESETS[next as usize];
                let response = core.sampler_set_envelope_json(attack, decay, sustain, release);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    env_state.set(next);
                    env_status.set(format!("SAMPLER ENV {label}"));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    env_status.set(format!("SAMPLER: {code}"));
                }
            });

        let mut rows = vec![View::HStack(vec![
            icon("synth"),
            View::Text("SAMPLER".to_owned()),
        ])];
        if loaded {
            rows.push(View::Caption(format!(
                "{} · {frames} FRAMES · ROOT {root_name}",
                sample_name
            )));
            let mut pads: Vec<View> = Vec::with_capacity(SAMPLER_PAD_OFFSETS.len());
            for (index, &offset) in SAMPLER_PAD_OFFSETS.iter().enumerate() {
                let pitch = root_pitch.saturating_add(offset).min(127);
                let label = sampler_note_name(pitch);
                let pad_core = self.core.clone();
                let pad_status = self.sampler_status.clone();
                let pad_label = label.clone();
                let button = ButtonView::new(label)
                    .action_id(format!("sampler.pad.{index}"))
                    .secondary()
                    .tooltip(format!("Trigger the sampler at {pad_label}"))
                    .on_press(move |_| {
                        let Some(core) = &pad_core else {
                            pad_status.set("SAMPLER UNAVAILABLE".to_owned());
                            return;
                        };
                        let response = core.sampler_trigger_note_json(pitch);
                        let parsed: serde_json::Value =
                            serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                        if parsed["ok"].as_bool().unwrap_or(false) {
                            pad_status.set(format!("SAMPLER NOTE {pad_label}"));
                        } else {
                            let code = parsed["code"]
                                .as_str()
                                .unwrap_or("failed")
                                .to_ascii_uppercase();
                            pad_status.set(format!("SAMPLER: {code}"));
                        }
                    });
                pads.push(button.into());
            }
            rows.push(View::HStack(pads));
            rows.push(View::HStack(vec![
                root_down.into(),
                root_up.into(),
                env_button.into(),
                loop_button.into(),
            ]));
        } else {
            rows.push(View::Caption(
                "LOAD AN AUDIO REGION TO SAMPLE AND DETECT ITS ROOT PITCH".to_owned(),
            ));
        }
        rows.push(View::HStack(vec![load_button.into(), clear_button.into()]));
        rows.push(View::Caption(self.sampler_status.get()));
        View::Card(vec![View::VStack(rows)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_sine_wav(path: &std::path::Path, frequency: f64, frames: u32) {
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
            let sample = (2.0 * std::f64::consts::PI * frequency * time).sin() * 0.6;
            wav.extend_from_slice(&((sample * 32_767.0) as i16).to_le_bytes());
        }
        std::fs::write(path, wav).expect("sampler wav must be writable");
    }

    #[test]
    fn sampler_card_loads_a_region_detects_the_root_and_triggers_pads() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let mut app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.apply_audio_config(48_000, 512));
                let track = core.add_audio_track();
                assert_ne!(track, 0);
                let path = std::env::temp_dir().join(format!(
                    "hirari-sampler-card-{}-{}.wav",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos()
                ));
                write_sine_wav(&path, 440.0, 4_800);
                assert!(core.add_region(track, path.to_str().expect("path"), 0.0));
                let layout: serde_json::Value =
                    serde_json::from_str(&core.get_project_layout_json()).expect("layout JSON");
                let region = layout
                    .as_array()
                    .and_then(|tracks| tracks.first())
                    .and_then(|track| track.get("regions"))
                    .and_then(serde_json::Value::as_array)
                    .and_then(|regions| regions.first())
                    .and_then(|region| region.get("id"))
                    .and_then(serde_json::Value::as_u64)
                    .expect("region id") as u32;
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.show_sampler.set(true);
                app.selected_clip.set(Some((track, region as i32)));
                app.viewport_height.set(16000);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 16000,
                    },
                )
                .unwrap();
                let load = harness
                    .find_button_by_action("sampler.load_region")
                    .expect("LOAD REGION button must paint");
                assert!(harness.click_button(load).unwrap());
                let loaded = harness.app().sampler_status.get();
                assert!(loaded.starts_with("SAMPLER LOADED:"), "{loaded}");
                assert!(loaded.ends_with("4800 FRAMES ROOT A4"), "{loaded}");
                harness.refresh().unwrap();
                let pad = harness
                    .find_button_by_action("sampler.pad.0")
                    .expect("sampler pad 0 must paint");
                assert!(harness.click_button(pad).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER NOTE A4");
                harness.refresh().unwrap();
                let top_pad = harness
                    .find_button_by_action("sampler.pad.7")
                    .expect("sampler pad 7 must paint");
                assert!(harness.click_button(top_pad).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER NOTE A5");
                harness.refresh().unwrap();
                let root_up = harness
                    .find_button_by_action("sampler.root_up")
                    .expect("ROOT +1 button must paint");
                assert!(harness.click_button(root_up).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER ROOT A#4");
                harness.refresh().unwrap();
                let env = harness
                    .find_button_by_action("sampler.env_preset")
                    .expect("ENV button must paint");
                assert!(harness.click_button(env).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER ENV PLUCK");
                harness.refresh().unwrap();
                let loop_toggle = harness
                    .find_button_by_action("sampler.loop_toggle")
                    .expect("LOOP button must paint");
                assert!(harness.click_button(loop_toggle).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER LOOP ON");
                harness.refresh().unwrap();
                let clear = harness
                    .find_button_by_action("sampler.clear")
                    .expect("CLEAR button must paint");
                assert!(harness.click_button(clear).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER CLEARED");
                let _ = std::fs::remove_file(&path);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
