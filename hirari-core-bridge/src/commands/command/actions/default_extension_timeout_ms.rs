

fn default_extension_timeout_ms() -> u64 {
    5_000
}
fn default_preview_sample_rate() -> f64 {
    48_000.0
}
fn default_preview_speed() -> f32 {
    1.0
}
fn default_preview_timing_ratio() -> f32 {
    1.0
}
fn default_silence_threshold() -> f32 {
    0.001
}
fn default_silence_min_length() -> u32 {
    256
}
fn default_one_f32() -> f32 {
    1.0
}
fn default_groove_grid_beats() -> f32 {
    0.25
}
fn default_hitpoint_threshold() -> f32 {
    0.5
}
fn default_true() -> bool {
    true
}
fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}
