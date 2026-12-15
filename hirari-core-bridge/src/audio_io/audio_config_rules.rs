//! Audio configuration admission.
//!
//! A configuration transition is a stop-the-world control operation, so the
//! same bounds guard the session bridge (tempo + format) and the engine's
//! `prepareToPlay` (format only). Keeping one copy here means an invalid
//! tempo, sample rate or block size can never quiesce the callback in one
//! entry point while being rejected in another.

const MIN_SAMPLE_RATE: f64 = 8_000.0;
const MAX_SAMPLE_RATE: f64 = 384_000.0;
const MAX_BLOCK_SIZE: u32 = 16_384;
// The tempo shares the project range (20..=300 BPM) every other admission
// path uses, so a config transaction cannot install a tempo that project
// save/load validation would later refuse.
const MIN_TEMPO: f32 = 20.0;
const MAX_TEMPO: f32 = 300.0;

pub(crate) fn sample_format_valid(sample_rate: f64, block_size: u32) -> bool {
    sample_rate.is_finite()
        && (MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sample_rate)
        && (1..=MAX_BLOCK_SIZE).contains(&block_size)
}

pub(crate) fn apply_config_valid(tempo: f32, sample_rate: f64, block_size: u32) -> bool {
    tempo.is_finite()
        && (MIN_TEMPO..=MAX_TEMPO).contains(&tempo)
        && sample_format_valid(sample_rate, block_size)
}

/// Format-only negotiation used by `prepareToPlay` before a device is prepared.
#[no_mangle]
pub extern "C" fn hirari_audio_format_valid(sample_rate: f64, block_size: u32) -> bool {
    sample_format_valid(sample_rate, block_size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_every_edge_of_the_documented_range() {
        assert!(apply_config_valid(20.0, 8_000.0, 1));
        assert!(apply_config_valid(300.0, 384_000.0, 16_384));
        assert!(sample_format_valid(44_100.0, 512));
    }

    #[test]
    fn rejects_out_of_range_sample_rates_and_block_sizes() {
        assert!(!sample_format_valid(7_999.999, 256));
        assert!(!sample_format_valid(384_000.001, 256));
        assert!(!sample_format_valid(0.0, 256));
        assert!(!sample_format_valid(44_100.0, 0));
        assert!(!sample_format_valid(44_100.0, 16_385));
        assert!(!sample_format_valid(f64::NAN, 256));
        assert!(!sample_format_valid(f64::INFINITY, 256));
    }

    #[test]
    fn rejects_out_of_range_tempos() {
        for rejected in [0.0, -1.0, 19.999, 300.001, 999.0, f32::NAN, f32::INFINITY] {
            assert!(
                !apply_config_valid(rejected, 44_100.0, 256),
                "{rejected} must be rejected"
            );
        }
    }

    #[test]
    fn format_check_ignores_tempo() {
        // prepareToPlay has no tempo argument; only the format is gated.
        assert!(sample_format_valid(48_000.0, 1_024));
        assert!(!apply_config_valid(0.0, 48_000.0, 1_024));
    }
}
