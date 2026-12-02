#![cfg(target_os = "linux")]

use hirari_core_bridge::HirariCore;
use std::time::{Duration, Instant};

#[test]
#[ignore = "requires a running JACK/PipeWire graph with audio ports"]
fn jack_opens_a_project_at_a_different_rate_without_retiming_it() {
    let live = HirariCore::new().unwrap();
    assert!(live.is_audio_device_ready());
    let device_rate = live.get_sample_rate();
    let project_rate = if device_rate == 44_100.0 {
        48_000
    } else {
        44_100
    };
    let directory =
        std::env::temp_dir().join(format!("hirari-jack-project-rate-{}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    let project = directory.join("Session.hirari");
    let audio = directory.join("Tone.wav");
    let bounce = directory.join("Export.wav");
    let path = project.to_str().unwrap();
    let start = u64::from(project_rate);
    let end = 2 * start;

    let offline = HirariCore::new_offline().unwrap();
    assert!(offline.apply_audio_config(project_rate, 256));
    // Use silence in the live playback check and verify duration and project
    // rate independently of the machine's speaker and monitor volume.
    hirari_core_bridge::export::write_wav_pcm16(
        &audio,
        &vec![0.0; project_rate as usize],
        project_rate,
        1,
    )
    .unwrap();
    let track = offline.add_audio_track();
    assert!(offline.add_region(track, audio.to_str().unwrap(), start as f64));
    assert!(offline.set_cycle_range(start, end, true));
    assert!(offline.save_project(path));

    live.load_project_v2(path)
        .expect("live JACK with mismatched device rate must load");
    assert!(live.is_audio_device_ready());
    assert_eq!(live.get_sample_rate(), f64::from(project_rate));
    assert_eq!(live.audio_device_sample_rate(), Some(device_rate));
    assert_eq!(live.cycle_start_sample(), start);
    assert_eq!(live.cycle_end_sample(), end);
    let layout: serde_json::Value = serde_json::from_str(&live.get_project_layout_json()).unwrap();
    assert_eq!(layout[0]["regions"][0]["start"], start);
    assert_eq!(layout[0]["regions"][0]["len"], start);
    assert!(live.bounce_project(bounce.to_str().unwrap(), 0));
    let header = std::fs::read(&bounce).unwrap();
    assert_eq!(
        u32::from_le_bytes(header[24..28].try_into().unwrap()),
        project_rate
    );

    live.set_loop(false);
    live.set_playhead(0);
    assert!(live.try_set_playing(true));
    let deadline = Instant::now() + Duration::from_secs(2);
    while live.get_playhead() == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        live.get_playhead() > 0,
        "the loaded project must play on JACK"
    );
    assert!(live.try_set_playing(false));
    std::fs::remove_dir_all(directory).unwrap();
}
