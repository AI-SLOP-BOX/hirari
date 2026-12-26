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
}include!("sampler_card_view.rs");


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
