//! Tests split out of track_process.rs.
use super::*;
use std::path::PathBuf;

fn temp_path(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "hirari-track-freeze-{name}-{}.wav",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    path
}

fn write_freeze(path: &std::path::Path, sample_rate: u32) -> bool {
    let bytes = path.to_string_lossy().into_owned().into_bytes();
    let left = [0.25f32, -0.25, 0.5, -0.5];
    let right = [-0.25f32, 0.25, -0.5, 0.5];
    unsafe {
        hirari_track_freeze_write_float32(
            bytes.as_ptr(),
            bytes.len(),
            sample_rate,
            left.as_ptr(),
            right.as_ptr(),
            left.len() as u64,
        )
    }
}

#[test]
fn freeze_audio_rates_follow_the_shared_sample_rate_range() {
    for rejected in [0u32, 1, 7_999, 384_001] {
        let path = temp_path(&format!("rejected-{rejected}"));
        assert!(!write_freeze(&path, rejected));
        assert!(!path.exists());
    }
    for accepted in [8_000u32, 44_100, 384_000] {
        let path = temp_path(&format!("accepted-{accepted}"));
        assert!(write_freeze(&path, accepted));
        let bytes = path.to_string_lossy().into_owned().into_bytes();
        let mut left = [0.0f32; 4];
        let mut right = [0.0f32; 4];
        assert!(unsafe {
            crate::wav_decoder_compat::hirari_track_freeze_read_float32(
                bytes.as_ptr(),
                bytes.len(),
                accepted,
                4,
                left.as_mut_ptr(),
                right.as_mut_ptr(),
            )
        });
        assert_eq!(left, [0.25, -0.25, 0.5, -0.5]);
        assert_eq!(right, [-0.25, 0.25, -0.5, 0.5]);
        let _ = std::fs::remove_file(&path);
    }
}
