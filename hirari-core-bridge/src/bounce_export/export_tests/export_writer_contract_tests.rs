// Export writer and format contract tests.

use super::*;
mod tests {
    include!("freeze_audio_detailed_distinguishes_completed_and_before_rename.rs");
    include!("measurable_bounce_true_peak_uses_fir_not_analyzer_catmull.rs");
    include!("single_wav_measured_achieved_matches_remeasure_on_gate_straddle.rs");
}
