/// Fills a stereo block with the engine's 440 Hz diagnostic tone.
#[no_mangle]
pub unsafe extern "C" fn hirari_audio_test_tone_render(
    left: *mut f32,
    right: *mut f32,
    frames: u32,
    playhead: u64,
    sample_rate: f64,
) -> bool {
    if left.is_null()
        || right.is_null()
        || frames == 0
        || !crate::dsp_limits::is_supported_sample_rate(sample_rate)
        || playhead.checked_add(u64::from(frames)).is_none()
    {
        return false;
    }
    let (left, right) = unsafe {
        (
            std::slice::from_raw_parts_mut(left, frames as usize),
            std::slice::from_raw_parts_mut(right, frames as usize),
        )
    };
    for (index, (left, right)) in left.iter_mut().zip(right).enumerate() {
        let position = playhead + index as u64;
        let phase = (position as f64 * 440.0 * 2.0 * std::f64::consts::PI) / sample_rate;
        let sample = (phase.sin() * 0.15) as f32;
        *left = sample;
        *right = sample;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::hirari_audio_test_tone_render;

    #[test]
    fn test_tone_rates_follow_the_shared_sample_rate_range() {
        let mut left = [9.0f32; 4];
        let mut right = [9.0f32; 4];
        for rejected in [
            0.0f64,
            -48_000.0,
            1.0,
            7_999.0,
            384_001.0,
            f64::NAN,
            f64::INFINITY,
        ] {
            assert!(!unsafe {
                hirari_audio_test_tone_render(
                    left.as_mut_ptr(),
                    right.as_mut_ptr(),
                    4,
                    0,
                    rejected,
                )
            });
            assert_eq!(left, [9.0; 4]);
            assert_eq!(right, [9.0; 4]);
        }
        for accepted in [8_000.0f64, 48_000.0, 384_000.0] {
            assert!(unsafe {
                hirari_audio_test_tone_render(
                    left.as_mut_ptr(),
                    right.as_mut_ptr(),
                    4,
                    0,
                    accepted,
                )
            });
            assert!(left.iter().all(|sample| sample.is_finite()));
            assert_eq!(left, right);
            assert!(left.iter().any(|sample| *sample != 0.0));
        }
    }
}
