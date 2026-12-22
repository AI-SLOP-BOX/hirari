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
const SAMPLER_FILTER_MODES: [&str; 4] = ["OFF", "LP", "HP", "BP"];

fn sampler_note_name(pitch: u8) -> String {
    format!(
        "{}{}",
        SAMPLER_NOTE_NAMES[(pitch % 12) as usize],
        i32::from(pitch) / 12 - 1
    )
}

/// Maps the cutoff slider's 0..1 position logarithmically onto
/// 20 Hz..20 kHz so the low end stays usable across the whole travel.
fn sampler_filter_cutoff_hz(normalized: f32) -> f32 {
    20.0_f32 * 1_000.0_f32.powf(normalized.clamp(0.0, 1.0))
}

fn sampler_velocity_u8(normalized: f32) -> u8 {
    (1.0 + normalized.clamp(0.0, 1.0) * 126.0)
        .round()
        .clamp(1.0, 127.0) as u8
}

fn sampler_velocity_norm(velocity: f32) -> f32 {
    ((velocity.clamp(1.0, 127.0) - 1.0) / 126.0).clamp(0.0, 1.0)
}

fn sampler_gain_db(normalized: f32) -> f32 {
    -24.0 + normalized.clamp(0.0, 1.0) * 48.0
}

fn sampler_gain_norm(db: f32) -> f32 {
    ((db.clamp(-24.0, 24.0) + 24.0) / 48.0).clamp(0.0, 1.0)
}

fn sampler_tune_cents(normalized: f32) -> f32 {
    (normalized.clamp(0.0, 1.0) * 2.0 - 1.0) * 100.0
}

fn sampler_tune_norm(cents: f32) -> f32 {
    ((cents.clamp(-100.0, 100.0) / 100.0 + 1.0) / 2.0).clamp(0.0, 1.0)
}

fn sampler_tune_label(cents: f32) -> String {
    format!("{:+.0} CENT", cents)
}

fn sampler_filter_cutoff_label(hz: f32) -> String {
    if hz >= 1_000.0 {
        format!("{:.1}k Hz", hz / 1_000.0)
    } else {
        format!("{:.0} Hz", hz)
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_sampler_bounds(
    core: &HirariCore,
    start_state: &State<f32>,
    end_state: &State<f32>,
    reverse_state: &State<bool>,
    status: &State<String>,
    start: f32,
    end: f32,
    reverse: bool,
) -> bool {
    let response = core.sampler_set_bounds_json(start, end, reverse);
    let parsed: serde_json::Value =
        serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
    if parsed["ok"].as_bool().unwrap_or(false) {
        start_state.set(start);
        end_state.set(end);
        reverse_state.set(reverse);
        status.set(format!(
            "SAMPLER RANGE {:.0}–{:.0}%{}",
            start * 100.0,
            end * 100.0,
            if reverse { " REV" } else { "" }
        ));
        true
    } else {
        let code = parsed["code"]
            .as_str()
            .unwrap_or("failed")
            .to_ascii_uppercase();
        status.set(format!("SAMPLER: {code}"));
        false
    }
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
        let layers = parsed["layers"].as_array().cloned().unwrap_or_default();
        let layer_a_loaded = layers
            .first()
            .and_then(|layer| layer["loaded"].as_bool())
            .unwrap_or(false);
        let layer_b_loaded = layers
            .get(1)
            .and_then(|layer| layer["loaded"].as_bool())
            .unwrap_or(false);
        let layer_b_name = layers
            .get(1)
            .and_then(|layer| layer["name"].as_str())
            .unwrap_or("")
            .to_owned();
        let layer_b_frames = layers
            .get(1)
            .and_then(|layer| layer["frames"].as_u64())
            .unwrap_or(0);
        let layer_b_root = layers
            .get(1)
            .and_then(|layer| layer["root_name"].as_str())
            .unwrap_or("C4")
            .to_owned();
        let velocity = parsed["velocity"].as_u64().unwrap_or(100).clamp(1, 127) as u8;
        let velocity_norm = sampler_velocity_norm(f32::from(velocity));
        let layer_a_velocity_low = layers
            .first()
            .and_then(|layer| layer["velocity_low"].as_u64())
            .unwrap_or(0);
        let layer_a_velocity_high = layers
            .first()
            .and_then(|layer| layer["velocity_high"].as_u64())
            .unwrap_or(127);
        let layer_b_velocity_low = layers
            .get(1)
            .and_then(|layer| layer["velocity_low"].as_u64())
            .unwrap_or(0);
        let layer_b_velocity_high = layers
            .get(1)
            .and_then(|layer| layer["velocity_high"].as_u64())
            .unwrap_or(127);
        let velocity_split_on = layer_a_velocity_low == 1
            && layer_a_velocity_high == 64
            && layer_b_velocity_low == 65
            && layer_b_velocity_high == 127;
        let layer_a_key_low = layers
            .first()
            .and_then(|layer| layer["key_low"].as_u64())
            .unwrap_or(0);
        let layer_a_key_high = layers
            .first()
            .and_then(|layer| layer["key_high"].as_u64())
            .unwrap_or(127);
        let layer_b_key_low = layers
            .get(1)
            .and_then(|layer| layer["key_low"].as_u64())
            .unwrap_or(0);
        let layer_b_key_high = layers
            .get(1)
            .and_then(|layer| layer["key_high"].as_u64())
            .unwrap_or(127);
        let key_split_on = layer_a_key_low == 0
            && layer_a_key_high == 59
            && layer_b_key_low == 60
            && layer_b_key_high == 127;
        let gain_db = parsed["gain_db"].as_f64().unwrap_or(0.0) as f32;
        let gain_norm = sampler_gain_norm(gain_db);
        let tune_cents = parsed["tune_cents"].as_f64().unwrap_or(0.0) as f32;
        let tune_norm = sampler_tune_norm(tune_cents);
        let round_robin_on = parsed["round_robin"].as_bool().unwrap_or(false);
        let root_pitch = parsed["root_pitch"].as_u64().unwrap_or(60).min(127) as u8;
        let root_name = parsed["root_name"].as_str().unwrap_or("C4").to_owned();
        let sample_name = parsed["name"].as_str().unwrap_or("").to_owned();
        let frames = parsed["frames"].as_u64().unwrap_or(0);
        let loop_enabled = parsed["loop"].as_bool().unwrap_or(false);
        let filter_mode = self.sampler_filter_mode.get().min(3);
        let filter_label = SAMPLER_FILTER_MODES[filter_mode as usize];
        let cutoff_norm = self.sampler_cutoff.get().clamp(0.0, 1.0);
        let cutoff_hz = sampler_filter_cutoff_hz(cutoff_norm);
        let resonance = self.sampler_resonance.get().clamp(0.0, 1.0);
        let sample_start = self.sampler_start.get().clamp(0.0, 1.0);
        let sample_end = self.sampler_end.get().clamp(0.0, 1.0);
        let sample_reverse = self.sampler_reverse.get();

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

        let load_b_core = self.core.clone();
        let load_b_clip = self.selected_clip.clone();
        let load_b_status = self.sampler_status.clone();
        let load_b_button = ButtonView::new("LOAD B")
            .action_id("sampler.load_layer_b")
            .secondary()
            .tooltip("Load the selected audio region into sampler layer B")
            .on_press(move |_| {
                let Some(core) = &load_b_core else {
                    load_b_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let Some((track_id, clip_id)) = load_b_clip.get() else {
                    load_b_status.set("SAMPLER: NO REGION".to_owned());
                    return;
                };
                if clip_id <= 0 {
                    load_b_status.set("SAMPLER: NO REGION".to_owned());
                    return;
                }
                let response = core.sampler_load_layer_json(1, track_id, clip_id as u32);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    load_b_status.set(format!(
                        "SAMPLER LAYER B LOADED: {} {} FRAMES ROOT {}",
                        parsed["name"].as_str().unwrap_or("Region"),
                        parsed["frames"].as_u64().unwrap_or(0),
                        parsed["root_name"].as_str().unwrap_or("C4"),
                    ));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    load_b_status.set(format!("SAMPLER: {code}"));
                }
            });

        let round_robin_core = self.core.clone();
        let round_robin_status = self.sampler_status.clone();
        let round_robin_state = self.sampler_round_robin.clone();
        let round_robin_button = ButtonView::new(if round_robin_on {
            "ROUND ROBIN ON"
        } else {
            "ROUND ROBIN OFF"
        })
        .action_id("sampler.round_robin_toggle")
        .secondary()
        .tooltip("Alternate triggers between sampler layers A and B")
        .on_press(move |_| {
            let Some(core) = &round_robin_core else {
                round_robin_status.set("SAMPLER UNAVAILABLE".to_owned());
                return;
            };
            let response = core.sampler_set_round_robin_json(!round_robin_on);
            let parsed: serde_json::Value =
                serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
            if parsed["ok"].as_bool().unwrap_or(false) {
                let on = parsed["round_robin"].as_bool().unwrap_or(false);
                round_robin_state.set(on);
                round_robin_status.set(format!(
                    "SAMPLER ROUND ROBIN {}",
                    if on { "ON" } else { "OFF" }
                ));
            } else {
                let code = parsed["code"]
                    .as_str()
                    .unwrap_or("failed")
                    .to_ascii_uppercase();
                round_robin_status.set(format!("SAMPLER: {code}"));
            }
        });

        let clear_core = self.core.clone();
        let clear_status = self.sampler_status.clone();
        let clear_mode = self.sampler_filter_mode.clone();
        let clear_cutoff = self.sampler_cutoff.clone();
        let clear_resonance = self.sampler_resonance.clone();
        let clear_start = self.sampler_start.clone();
        let clear_end = self.sampler_end.clone();
        let clear_reverse = self.sampler_reverse.clone();
        let clear_round_robin = self.sampler_round_robin.clone();
        let clear_velocity = self.sampler_velocity.clone();
        let clear_velocity_split = self.sampler_velocity_split.clone();
        let clear_key_split = self.sampler_key_split.clone();
        let clear_gain = self.sampler_gain.clone();
        let clear_tune = self.sampler_tune.clone();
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
                    clear_mode.set(0);
                    clear_cutoff.set(1.0);
                    clear_resonance.set(0.0);
                    clear_start.set(0.0);
                    clear_end.set(1.0);
                    clear_reverse.set(false);
                    clear_round_robin.set(false);
                    clear_velocity.set(100.0);
                    clear_velocity_split.set(false);
                    clear_key_split.set(false);
                    clear_gain.set(0.0);
                    clear_tune.set(0.0);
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

        let filter_core = self.core.clone();
        let filter_state = self.sampler_filter_mode.clone();
        let filter_cutoff_state = self.sampler_cutoff.clone();
        let filter_res_state = self.sampler_resonance.clone();
        let filter_status = self.sampler_status.clone();
        let filter_button = ButtonView::new(format!("FILTER {filter_label}"))
            .action_id("sampler.filter_mode")
            .secondary()
            .tooltip("Cycle the sampler filter: OFF, LP, HP, BP")
            .on_press(move |_| {
                let next = (filter_state.get().min(3) + 1) % 4;
                let Some(core) = &filter_core else {
                    filter_status.set("SAMPLER UNAVAILABLE".to_owned());
                    return;
                };
                let response = core.sampler_set_filter_json(
                    next,
                    sampler_filter_cutoff_hz(filter_cutoff_state.get()),
                    filter_res_state.get().clamp(0.0, 1.0),
                );
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    filter_state.set(next);
                    filter_status.set(format!(
                        "SAMPLER FILTER {}",
                        SAMPLER_FILTER_MODES[next as usize]
                    ));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    filter_status.set(format!("SAMPLER: {code}"));
                }
            });
        let cutoff_core = self.core.clone();
        let cutoff_state = self.sampler_cutoff.clone();
        let cutoff_mode = self.sampler_filter_mode.clone();
        let cutoff_res = self.sampler_resonance.clone();
        let cutoff_status = self.sampler_status.clone();
        let cutoff_slider = SliderView::new(cutoff_norm, 0.0, 1.0)
            .action_id("sampler.cutoff")
            .on_change(move |value| {
                let norm = value.clamp(0.0, 1.0);
                let hz = sampler_filter_cutoff_hz(norm);
                let Some(core) = &cutoff_core else {
                    return;
                };
                let response = core.sampler_set_filter_json(
                    cutoff_mode.get().min(3),
                    hz,
                    cutoff_res.get().clamp(0.0, 1.0),
                );
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    cutoff_state.set(norm);
                    cutoff_status.set(format!(
                        "SAMPLER CUTOFF {}",
                        sampler_filter_cutoff_label(hz)
                    ));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    cutoff_status.set(format!("SAMPLER: {code}"));
                }
            });
        let resonance_core = self.core.clone();
        let resonance_state = self.sampler_resonance.clone();
        let resonance_mode = self.sampler_filter_mode.clone();
        let resonance_cutoff = self.sampler_cutoff.clone();
        let resonance_status = self.sampler_status.clone();
        let resonance_slider = SliderView::new(resonance, 0.0, 1.0)
            .action_id("sampler.resonance")
            .on_change(move |value| {
                let res = value.clamp(0.0, 1.0);
                let Some(core) = &resonance_core else {
                    return;
                };
                let response = core.sampler_set_filter_json(
                    resonance_mode.get().min(3),
                    sampler_filter_cutoff_hz(resonance_cutoff.get()),
                    res,
                );
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    resonance_state.set(res);
                    resonance_status.set(format!("SAMPLER RESONANCE {:.0}%", res * 100.0));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    resonance_status.set(format!("SAMPLER: {code}"));
                }
            });

        let start_core = self.core.clone();
        let start_state = self.sampler_start.clone();
        let start_end_state = self.sampler_end.clone();
        let start_reverse_state = self.sampler_reverse.clone();
        let start_status = self.sampler_status.clone();
        let start_slider = SliderView::new(sample_start, 0.0, 1.0)
            .action_id("sampler.sample_start")
            .on_change(move |value| {
                let Some(core) = &start_core else {
                    return;
                };
                let end = start_end_state.get().clamp(0.0, 1.0);
                let start = value.clamp(0.0, (end - 0.01).max(0.0));
                let _ = apply_sampler_bounds(
                    core,
                    &start_state,
                    &start_end_state,
                    &start_reverse_state,
                    &start_status,
                    start,
                    end,
                    start_reverse_state.get(),
                );
            });
        let end_core = self.core.clone();
        let end_start_state = self.sampler_start.clone();
        let end_state = self.sampler_end.clone();
        let end_reverse_state = self.sampler_reverse.clone();
        let end_status = self.sampler_status.clone();
        let end_slider = SliderView::new(sample_end, 0.0, 1.0)
            .action_id("sampler.sample_end")
            .on_change(move |value| {
                let Some(core) = &end_core else {
                    return;
                };
                let start = end_start_state.get().clamp(0.0, 1.0);
                let end = value.clamp((start + 0.01).min(1.0), 1.0);
                let _ = apply_sampler_bounds(
                    core,
                    &end_start_state,
                    &end_state,
                    &end_reverse_state,
                    &end_status,
                    start,
                    end,
                    end_reverse_state.get(),
                );
            });
        let reverse_core = self.core.clone();
        let reverse_start_state = self.sampler_start.clone();
        let reverse_end_state = self.sampler_end.clone();
        let reverse_state = self.sampler_reverse.clone();
        let reverse_status = self.sampler_status.clone();
        let reverse_button = ButtonView::new(if sample_reverse {
            "REVERSE ON"
        } else {
            "REVERSE OFF"
        })
        .action_id("sampler.reverse_toggle")
        .secondary()
        .tooltip("Toggle reverse playback of the trimmed sampler range")
        .on_press(move |_| {
            let Some(core) = &reverse_core else {
                reverse_status.set("SAMPLER UNAVAILABLE".to_owned());
                return;
            };
            let next = !reverse_state.get();
            let _ = apply_sampler_bounds(
                core,
                &reverse_start_state,
                &reverse_end_state,
                &reverse_state,
                &reverse_status,
                reverse_start_state.get().clamp(0.0, 1.0),
                reverse_end_state.get().clamp(0.0, 1.0),
                next,
            );
        });

        let velocity_core = self.core.clone();
        let velocity_state = self.sampler_velocity.clone();
        let velocity_status = self.sampler_status.clone();
        let velocity_slider = SliderView::new(velocity_norm, 0.0, 1.0)
            .action_id("sampler.velocity")
            .on_change(move |value| {
                let vel = sampler_velocity_u8(value);
                let Some(core) = &velocity_core else {
                    return;
                };
                let response = core.sampler_set_velocity_json(vel);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    velocity_state.set(f32::from(vel));
                    velocity_status.set(format!("SAMPLER VELOCITY {vel}"));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    velocity_status.set(format!("SAMPLER: {code}"));
                }
            });
        let velocity_split_core = self.core.clone();
        let velocity_split_status = self.sampler_status.clone();
        let velocity_split_state = self.sampler_velocity_split.clone();
        let velocity_split_button = ButtonView::new(if velocity_split_on {
            "VEL SPLIT ON"
        } else {
            "VEL SPLIT OFF"
        })
        .action_id("sampler.velocity_split_toggle")
        .secondary()
        .tooltip("Split sampler layers by pad velocity (A 1-64, B 65-127)")
        .on_press(move |_| {
            let Some(core) = &velocity_split_core else {
                velocity_split_status.set("SAMPLER UNAVAILABLE".to_owned());
                return;
            };
            let next = !velocity_split_on;
            let (a, b) = if next {
                ((1u32, 64u32), (65u32, 127u32))
            } else {
                ((0u32, 127u32), (0u32, 127u32))
            };
            let first: serde_json::Value =
                serde_json::from_str(&core.sampler_set_layer_velocity_json(0, a.0, a.1))
                    .unwrap_or(serde_json::Value::Null);
            if !first["ok"].as_bool().unwrap_or(false) {
                let code = first["code"]
                    .as_str()
                    .unwrap_or("failed")
                    .to_ascii_uppercase();
                velocity_split_status.set(format!("SAMPLER: {code}"));
                return;
            }
            let second: serde_json::Value =
                serde_json::from_str(&core.sampler_set_layer_velocity_json(1, b.0, b.1))
                    .unwrap_or(serde_json::Value::Null);
            if second["ok"].as_bool().unwrap_or(false) {
                velocity_split_state.set(next);
                velocity_split_status.set(format!(
                    "SAMPLER VEL SPLIT {}",
                    if next { "ON" } else { "OFF" }
                ));
            } else {
                let code = second["code"]
                    .as_str()
                    .unwrap_or("failed")
                    .to_ascii_uppercase();
                velocity_split_status.set(format!("SAMPLER: {code}"));
            }
        });

        let key_split_core = self.core.clone();
        let key_split_status = self.sampler_status.clone();
        let key_split_state = self.sampler_key_split.clone();
        let key_split_button = ButtonView::new(if key_split_on {
            "KEY SPLIT ON"
        } else {
            "KEY SPLIT OFF"
        })
        .action_id("sampler.key_split_toggle")
        .secondary()
        .tooltip("Split sampler layers by key (A C-1-B3, B C4-G9)")
        .on_press(move |_| {
            let Some(core) = &key_split_core else {
                key_split_status.set("SAMPLER UNAVAILABLE".to_owned());
                return;
            };
            let next = !key_split_on;
            let (a, b) = if next {
                ((0u32, 59u32), (60u32, 127u32))
            } else {
                ((0u32, 127u32), (0u32, 127u32))
            };
            let first: serde_json::Value =
                serde_json::from_str(&core.sampler_set_layer_key_json(0, a.0, a.1))
                    .unwrap_or(serde_json::Value::Null);
            if !first["ok"].as_bool().unwrap_or(false) {
                let code = first["code"]
                    .as_str()
                    .unwrap_or("failed")
                    .to_ascii_uppercase();
                key_split_status.set(format!("SAMPLER: {code}"));
                return;
            }
            let second: serde_json::Value =
                serde_json::from_str(&core.sampler_set_layer_key_json(1, b.0, b.1))
                    .unwrap_or(serde_json::Value::Null);
            if second["ok"].as_bool().unwrap_or(false) {
                key_split_state.set(next);
                key_split_status.set(format!(
                    "SAMPLER KEY SPLIT {}",
                    if next { "ON" } else { "OFF" }
                ));
            } else {
                let code = second["code"]
                    .as_str()
                    .unwrap_or("failed")
                    .to_ascii_uppercase();
                key_split_status.set(format!("SAMPLER: {code}"));
            }
        });

        let gain_core = self.core.clone();
        let gain_state = self.sampler_gain.clone();
        let gain_status = self.sampler_status.clone();
        let gain_slider = SliderView::new(gain_norm, 0.0, 1.0)
            .action_id("sampler.gain")
            .on_change(move |value| {
                let db = sampler_gain_db(value);
                let Some(core) = &gain_core else {
                    return;
                };
                let response = core.sampler_set_gain_json(db);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    gain_state.set(db);
                    gain_status.set(format!("SAMPLER GAIN {:+.1} dB", db));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    gain_status.set(format!("SAMPLER: {code}"));
                }
            });
        let tune_core = self.core.clone();
        let tune_state = self.sampler_tune.clone();
        let tune_status = self.sampler_status.clone();
        let tune_slider = SliderView::new(tune_norm, 0.0, 1.0)
            .action_id("sampler.tune")
            .on_change(move |value| {
                let cents = sampler_tune_cents(value);
                let Some(core) = &tune_core else {
                    return;
                };
                let response = core.sampler_set_tune_json(cents);
                let parsed: serde_json::Value =
                    serde_json::from_str(&response).unwrap_or(serde_json::Value::Null);
                if parsed["ok"].as_bool().unwrap_or(false) {
                    tune_state.set(cents);
                    tune_status.set(format!("SAMPLER TUNE {}", sampler_tune_label(cents)));
                } else {
                    let code = parsed["code"]
                        .as_str()
                        .unwrap_or("failed")
                        .to_ascii_uppercase();
                    tune_status.set(format!("SAMPLER: {code}"));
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
            if layer_a_loaded && layer_b_loaded {
                rows.push(View::Caption(format!(
                    "LAYER B · {layer_b_name} · {layer_b_frames} FRAMES · ROOT {layer_b_root}"
                )));
            }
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
                            pad_status.set(format!(
                                "SAMPLER NOTE {} · LAYER {}",
                                pad_label,
                                parsed["layer_name"].as_str().unwrap_or("A")
                            ));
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
            ]));
            rows.push(View::HStack(vec![
                loop_button.into(),
                round_robin_button.into(),
            ]));
            rows.push(View::HStack(vec![
                filter_button.into(),
                View::Text("CUT".to_owned()).font_size(10),
                View::from(cutoff_slider)
                    .frame(Some(150), Some(24))
                    .with_accessibility_name("Sampler filter cutoff"),
                View::Caption(sampler_filter_cutoff_label(cutoff_hz)),
            ]));
            rows.push(View::HStack(vec![
                View::Text("RES".to_owned()).font_size(10),
                View::from(resonance_slider)
                    .frame(Some(150), Some(24))
                    .with_accessibility_name("Sampler filter resonance"),
                View::Caption(format!("{:.0}%", resonance * 100.0)),
            ]));
            rows.push(View::HStack(vec![
                View::Text("START".to_owned()).font_size(10),
                View::from(start_slider)
                    .frame(Some(150), Some(24))
                    .with_accessibility_name("Sampler sample start"),
                View::Caption(format!("{:.0}%", sample_start * 100.0)),
            ]));
            rows.push(View::HStack(vec![
                View::Text("END".to_owned()).font_size(10),
                View::from(end_slider)
                    .frame(Some(150), Some(24))
                    .with_accessibility_name("Sampler sample end"),
                View::Caption(format!("{:.0}%", sample_end * 100.0)),
                reverse_button.into(),
            ]));
            rows.push(View::HStack(vec![
                View::Text("VEL".to_owned()).font_size(10),
                View::from(velocity_slider)
                    .frame(Some(150), Some(24))
                    .with_accessibility_name("Sampler pad velocity"),
                View::Caption(format!("{velocity}")),
            ]));
            rows.push(View::HStack(vec![
                velocity_split_button.into(),
                key_split_button.into(),
            ]));
            rows.push(View::HStack(vec![
                View::Text("GAIN".to_owned()).font_size(10),
                View::from(gain_slider)
                    .frame(Some(150), Some(24))
                    .with_accessibility_name("Sampler output gain"),
                View::Caption(format!("{:+.1} dB", gain_db)),
            ]));
            rows.push(View::HStack(vec![
                View::Text("TUNE".to_owned()).font_size(10),
                View::from(tune_slider)
                    .frame(Some(150), Some(24))
                    .with_accessibility_name("Sampler fine tune"),
                View::Caption(sampler_tune_label(tune_cents)),
            ]));
        } else {
            rows.push(View::Caption(
                "LOAD AN AUDIO REGION TO SAMPLE AND DETECT ITS ROOT PITCH".to_owned(),
            ));
        }
        rows.push(View::HStack(vec![
            load_button.into(),
            load_b_button.into(),
            clear_button.into(),
        ]));
        rows.push(View::Caption(self.sampler_status.get()));
        View::Card(vec![View::VStack(rows)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_slider_by_action(
        tree: &ame_ui::view::ViewTree,
        action: &str,
    ) -> Option<ame_ui::view::ViewId> {
        let mut nodes = vec![&tree.root];
        while let Some(node) = nodes.pop() {
            if let ame_ui::view::ViewKind::Slider { action_id, .. } = &node.kind {
                if action_id.as_deref() == Some(action) {
                    return Some(node.id);
                }
            }
            nodes.extend(&node.children);
        }
        None
    }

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
                let load_b = harness
                    .find_button_by_action("sampler.load_layer_b")
                    .expect("LOAD B button must paint");
                assert!(harness.click_button(load_b).unwrap());
                let loaded_b = harness.app().sampler_status.get();
                assert!(
                    loaded_b.starts_with("SAMPLER LAYER B LOADED:"),
                    "{loaded_b}"
                );
                assert!(loaded_b.ends_with("4800 FRAMES ROOT A4"), "{loaded_b}");
                assert!(!harness.app().sampler_round_robin.get());
                let state: serde_json::Value =
                    serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
                assert_eq!(state["layers"][0]["loaded"], true);
                assert_eq!(state["layers"][1]["loaded"], true);
                assert_eq!(state["layers"][1]["root_pitch"], 69);
                harness.refresh().unwrap();
                let pad = harness
                    .find_button_by_action("sampler.pad.0")
                    .expect("sampler pad 0 must paint");
                assert!(harness.click_button(pad).unwrap());
                assert_eq!(
                    harness.app().sampler_status.get(),
                    "SAMPLER NOTE A4 · LAYER A"
                );
                harness.refresh().unwrap();
                let top_pad = harness
                    .find_button_by_action("sampler.pad.7")
                    .expect("sampler pad 7 must paint");
                assert!(harness.click_button(top_pad).unwrap());
                assert_eq!(
                    harness.app().sampler_status.get(),
                    "SAMPLER NOTE A5 · LAYER A"
                );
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
                let round_robin = harness
                    .find_button_by_action("sampler.round_robin_toggle")
                    .expect("ROUND ROBIN button must paint");
                assert!(harness.click_button(round_robin).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER ROUND ROBIN ON");
                assert!(harness.app().sampler_round_robin.get());
                let state: serde_json::Value =
                    serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
                assert_eq!(state["round_robin"], true);
                harness.refresh().unwrap();
                let round_robin = harness
                    .find_button_by_action("sampler.round_robin_toggle")
                    .expect("ROUND ROBIN button must repaint");
                assert!(harness.click_button(round_robin).unwrap());
                assert_eq!(
                    harness.app().sampler_status.get(),
                    "SAMPLER ROUND ROBIN OFF"
                );
                assert!(!harness.app().sampler_round_robin.get());
                harness.refresh().unwrap();
                let velocity_slider = find_slider_by_action(harness.tree(), "sampler.velocity")
                    .expect("velocity slider must paint");
                assert!(harness.drag_slider_to(velocity_slider, 0.25).unwrap());
                let expected_velocity = sampler_velocity_u8(0.25);
                assert_eq!(
                    harness.app().sampler_status.get(),
                    format!("SAMPLER VELOCITY {expected_velocity}")
                );
                assert!(
                    (harness.app().sampler_velocity.get() - f32::from(expected_velocity)).abs()
                        < 0.01
                );
                let state: serde_json::Value =
                    serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
                assert_eq!(state["velocity"], u64::from(expected_velocity));
                assert!(expected_velocity <= 64);
                harness.refresh().unwrap();
                let velocity_split = harness
                    .find_button_by_action("sampler.velocity_split_toggle")
                    .expect("VEL SPLIT button must paint");
                assert!(harness.click_button(velocity_split).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER VEL SPLIT ON");
                assert!(harness.app().sampler_velocity_split.get());
                let state: serde_json::Value =
                    serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
                assert_eq!(state["layers"][0]["velocity_low"], 1);
                assert_eq!(state["layers"][0]["velocity_high"], 64);
                assert_eq!(state["layers"][1]["velocity_low"], 65);
                assert_eq!(state["layers"][1]["velocity_high"], 127);
                harness.refresh().unwrap();
                let pad = harness
                    .find_button_by_action("sampler.pad.0")
                    .expect("sampler pad 0 must repaint");
                assert!(harness.click_button(pad).unwrap());
                assert_eq!(
                    harness.app().sampler_status.get(),
                    "SAMPLER NOTE A#4 · LAYER A"
                );
                harness.refresh().unwrap();
                let velocity_slider = find_slider_by_action(harness.tree(), "sampler.velocity")
                    .expect("velocity slider must repaint");
                assert!(harness.drag_slider_to(velocity_slider, 0.9).unwrap());
                let high_velocity = sampler_velocity_u8(0.9);
                assert!(high_velocity >= 65);
                assert_eq!(
                    harness.app().sampler_status.get(),
                    format!("SAMPLER VELOCITY {high_velocity}")
                );
                harness.refresh().unwrap();
                let pad = harness
                    .find_button_by_action("sampler.pad.0")
                    .expect("sampler pad 0 must repaint");
                assert!(harness.click_button(pad).unwrap());
                assert_eq!(
                    harness.app().sampler_status.get(),
                    "SAMPLER NOTE A#4 · LAYER B"
                );
                harness.refresh().unwrap();
                let velocity_split = harness
                    .find_button_by_action("sampler.velocity_split_toggle")
                    .expect("VEL SPLIT button must repaint");
                assert!(harness.click_button(velocity_split).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER VEL SPLIT OFF");
                assert!(!harness.app().sampler_velocity_split.get());
                harness.refresh().unwrap();
                let key_split = harness
                    .find_button_by_action("sampler.key_split_toggle")
                    .expect("KEY SPLIT button must paint");
                assert!(harness.click_button(key_split).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER KEY SPLIT ON");
                assert!(harness.app().sampler_key_split.get());
                let state: serde_json::Value =
                    serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
                assert_eq!(state["layers"][0]["key_low"], 0);
                assert_eq!(state["layers"][0]["key_high"], 59);
                assert_eq!(state["layers"][1]["key_low"], 60);
                assert_eq!(state["layers"][1]["key_high"], 127);
                harness.refresh().unwrap();
                let pad = harness
                    .find_button_by_action("sampler.pad.0")
                    .expect("sampler pad 0 must repaint");
                assert!(harness.click_button(pad).unwrap());
                assert_eq!(
                    harness.app().sampler_status.get(),
                    "SAMPLER NOTE A#4 · LAYER B"
                );
                harness.refresh().unwrap();
                let key_split = harness
                    .find_button_by_action("sampler.key_split_toggle")
                    .expect("KEY SPLIT button must repaint");
                assert!(harness.click_button(key_split).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER KEY SPLIT OFF");
                assert!(!harness.app().sampler_key_split.get());
                harness.refresh().unwrap();
                let gain_slider = find_slider_by_action(harness.tree(), "sampler.gain")
                    .expect("gain slider must paint");
                assert!(harness.drag_slider_to(gain_slider, 0.25).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER GAIN -12.0 dB");
                assert!((harness.app().sampler_gain.get() + 12.0).abs() < 0.01);
                let state: serde_json::Value =
                    serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
                assert!((state["gain_db"].as_f64().unwrap() + 12.0).abs() < 0.01);
                harness.refresh().unwrap();
                let tune_slider = find_slider_by_action(harness.tree(), "sampler.tune")
                    .expect("tune slider must paint");
                assert!(harness.drag_slider_to(tune_slider, 0.25).unwrap());
                assert_eq!(
                    harness.app().sampler_status.get(),
                    format!("SAMPLER TUNE {}", sampler_tune_label(-50.0))
                );
                assert!((harness.app().sampler_tune.get() + 50.0).abs() < 0.01);
                let state: serde_json::Value =
                    serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
                assert!((state["tune_cents"].as_f64().unwrap() + 50.0).abs() < 0.01);
                harness.refresh().unwrap();
                let filter = harness
                    .find_button_by_action("sampler.filter_mode")
                    .expect("FILTER button must paint");
                assert!(harness.click_button(filter).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER FILTER LP");
                harness.refresh().unwrap();
                let cutoff_slider = find_slider_by_action(harness.tree(), "sampler.cutoff")
                    .expect("cutoff slider must paint");
                assert!(harness.drag_slider_to(cutoff_slider, 0.25).unwrap());
                assert_eq!(
                    harness.app().sampler_status.get(),
                    format!(
                        "SAMPLER CUTOFF {}",
                        sampler_filter_cutoff_label(sampler_filter_cutoff_hz(0.25))
                    )
                );
                assert!((harness.app().sampler_cutoff.get() - 0.25).abs() < 0.01);
                harness.refresh().unwrap();
                let resonance_slider = find_slider_by_action(harness.tree(), "sampler.resonance")
                    .expect("resonance slider must paint");
                assert!(harness.drag_slider_to(resonance_slider, 0.75).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER RESONANCE 75%");
                assert!((harness.app().sampler_resonance.get() - 0.75).abs() < 0.01);
                let state: serde_json::Value =
                    serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
                assert_eq!(state["filter_mode"], 1);
                assert_eq!(
                    state["filter_cutoff_hz"].as_f64().unwrap().round() as u32,
                    sampler_filter_cutoff_hz(0.25).round() as u32
                );
                assert!((state["filter_resonance"].as_f64().unwrap() - 0.75).abs() < 0.01);
                harness.refresh().unwrap();
                let filter = harness
                    .find_button_by_action("sampler.filter_mode")
                    .expect("FILTER button must repaint");
                assert!(harness.click_button(filter).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER FILTER HP");
                harness.refresh().unwrap();
                let start_slider = find_slider_by_action(harness.tree(), "sampler.sample_start")
                    .expect("start slider must paint");
                assert!(harness.drag_slider_to(start_slider, 0.25).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER RANGE 25–100%");
                assert!((harness.app().sampler_start.get() - 0.25).abs() < 0.01);
                harness.refresh().unwrap();
                let end_slider = find_slider_by_action(harness.tree(), "sampler.sample_end")
                    .expect("end slider must paint");
                assert!(harness.drag_slider_to(end_slider, 0.75).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER RANGE 25–75%");
                assert!((harness.app().sampler_end.get() - 0.75).abs() < 0.01);
                harness.refresh().unwrap();
                let reverse = harness
                    .find_button_by_action("sampler.reverse_toggle")
                    .expect("REVERSE button must paint");
                assert!(harness.click_button(reverse).unwrap());
                assert_eq!(
                    harness.app().sampler_status.get(),
                    "SAMPLER RANGE 25–75% REV"
                );
                assert!(harness.app().sampler_reverse.get());
                let state: serde_json::Value =
                    serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
                assert_eq!(state["sample_start"], 0.25);
                assert_eq!(state["sample_end"], 0.75);
                assert_eq!(state["reverse"], true);
                harness.refresh().unwrap();
                let clear = harness
                    .find_button_by_action("sampler.clear")
                    .expect("CLEAR button must paint");
                assert!(harness.click_button(clear).unwrap());
                assert_eq!(harness.app().sampler_status.get(), "SAMPLER CLEARED");
                assert_eq!(harness.app().sampler_filter_mode.get(), 0);
                assert_eq!(harness.app().sampler_cutoff.get(), 1.0);
                assert_eq!(harness.app().sampler_resonance.get(), 0.0);
                assert_eq!(harness.app().sampler_start.get(), 0.0);
                assert_eq!(harness.app().sampler_end.get(), 1.0);
                assert!(!harness.app().sampler_reverse.get());
                assert!(!harness.app().sampler_round_robin.get());
                assert!(!harness.app().sampler_velocity_split.get());
                assert_eq!(harness.app().sampler_velocity.get(), 100.0);
                assert!(!harness.app().sampler_key_split.get());
                assert_eq!(harness.app().sampler_gain.get(), 0.0);
                assert_eq!(harness.app().sampler_tune.get(), 0.0);
                let state: serde_json::Value =
                    serde_json::from_str(&core.sampler_state_json()).expect("state JSON");
                assert_eq!(state["velocity"], 100);
                assert_eq!(state["gain_db"], 0.0);
                assert_eq!(state["tune_cents"], 0.0);
                assert_eq!(state["layers"][0]["velocity_low"], 0);
                assert_eq!(state["layers"][0]["velocity_high"], 127);
                assert_eq!(state["layers"][1]["velocity_low"], 0);
                assert_eq!(state["layers"][1]["velocity_high"], 127);
                assert_eq!(state["layers"][0]["key_low"], 0);
                assert_eq!(state["layers"][0]["key_high"], 127);
                assert_eq!(state["layers"][1]["key_low"], 0);
                assert_eq!(state["layers"][1]["key_high"], 127);
                assert_eq!(state["filter_name"], "OFF");
                assert_eq!(state["filter_cutoff_hz"], 20_000.0);
                assert_eq!(state["sample_start"], 0.0);
                assert_eq!(state["sample_end"], 1.0);
                assert_eq!(state["reverse"], false);
                let _ = std::fs::remove_file(&path);
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
