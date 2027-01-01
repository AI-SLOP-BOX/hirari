use crate::ameui::*;include!("audio_edit_card_view.rs");


#[cfg(test)]
mod tests {
    include!("tests_slider_helpers.rs");
    include!("variaudio_formants_button_reports_the_segment_formant.rs");
    include!("dop_audition_buttons_test.rs");
    include!("dop_phase_swap_test.rs");
    include!("dop_time_stretch_test.rs");
    include!("dop_mono_width_test.rs");
    include!("dop_parameter_adjust_test.rs");
    include!("dop_loudness_button_test.rs");
    include!("dop_filter_button_test.rs");
}
