//! Display names for built-in effect parameters.
//!
//! The host UI and project diagnostics show these strings verbatim, so the
//! tables live beside the Rust effect owners instead of in each C++ facade.

use std::ffi::{c_char, CStr};

const COMPRESSOR: u32 = 0;
const MASTER_LIMITER: u32 = 1;
const PRO_LIMITER: u32 = 2;
const TUBE_SATURATION: u32 = 3;
const SUB_BASS_GENERATOR: u32 = 4;
const CHORD_TRIGGER: u32 = 5;
const PARAMETRIC_EQ: u32 = 6;
const NOISE_GATE: u32 = 7;
const TRANSIENT_SHAPER: u32 = 8;
const DE_ESSER: u32 = 9;
const DELAY: u32 = 10;
const REVERB: u32 = 11;
const DYNAMIC_EQ: u32 = 12;
const MID_SIDE: u32 = 13;
const STEREO_WIDTH: u32 = 14;

/// Parameter name for built-in effect `kind`, or an empty string for an
/// unknown kind or parameter id.
#[no_mangle]
pub extern "C" fn hirari_builtin_effect_parameter_name(kind: u32, id: u32) -> *const c_char {
    let name: &'static CStr = match (kind, id) {
        (COMPRESSOR, 0) => c"Threshold",
        (COMPRESSOR, 1) => c"Ratio",
        (COMPRESSOR, 2) => c"Attack",
        (COMPRESSOR, 3) => c"Release",
        (COMPRESSOR, 4) => c"Makeup",
        (COMPRESSOR, 5) => c"Knee",
        (COMPRESSOR, 6) => c"Lookahead",
        (MASTER_LIMITER, 0) => c"Threshold",
        (MASTER_LIMITER, 1) => c"Ceiling",
        (MASTER_LIMITER, 2) => c"Release",
        (MASTER_LIMITER, 3) => c"Lookahead",
        (PRO_LIMITER, 0) => c"Threshold",
        (TUBE_SATURATION, 0) => c"Drive",
        (TUBE_SATURATION, 1) => c"Bias",
        (TUBE_SATURATION, 2) => c"Dry/Wet",
        (SUB_BASS_GENERATOR, 0) => c"Sub Amount",
        (CHORD_TRIGGER, 0) => c"Strum Time",
        (PARAMETRIC_EQ, 0) => c"HPF On",
        (PARAMETRIC_EQ, 1) => c"HPF Freq",
        (PARAMETRIC_EQ, 2) => c"Band 1 Type",
        (PARAMETRIC_EQ, 3) => c"Band 1 Freq",
        (PARAMETRIC_EQ, 4) => c"Band 1 Gain",
        (PARAMETRIC_EQ, 5) => c"Band 1 Q",
        (PARAMETRIC_EQ, 6) => c"Band 2 Type",
        (PARAMETRIC_EQ, 7) => c"Band 2 Freq",
        (PARAMETRIC_EQ, 8) => c"Band 2 Gain",
        (PARAMETRIC_EQ, 9) => c"Band 2 Q",
        (PARAMETRIC_EQ, 10) => c"Band 3 Type",
        (PARAMETRIC_EQ, 11) => c"Band 3 Freq",
        (PARAMETRIC_EQ, 12) => c"Band 3 Gain",
        (PARAMETRIC_EQ, 13) => c"Band 3 Q",
        (PARAMETRIC_EQ, 14) => c"Band 4 Type",
        (PARAMETRIC_EQ, 15) => c"Band 4 Freq",
        (PARAMETRIC_EQ, 16) => c"Band 4 Gain",
        (PARAMETRIC_EQ, 17) => c"Band 4 Q",
        (PARAMETRIC_EQ, 18) => c"LPF On",
        (PARAMETRIC_EQ, 19) => c"LPF Freq",
        (NOISE_GATE, 0) => c"Threshold",
        (TRANSIENT_SHAPER, 0) => c"Amount",
        (DE_ESSER, 0) => c"Amount",
        (DELAY, 0) => c"Mix",
        (REVERB, 0) => c"Mix",
        (DYNAMIC_EQ, 0) => c"Amount",
        (MID_SIDE, 0) => c"Amount",
        (STEREO_WIDTH, 0) => c"Width",
        _ => c"",
    };
    name.as_ptr()
}

/// Parameter name for a serialized internal plugin type. EQ's host processor
/// kind differs from its legacy effect-name table index, so map it explicitly.
pub(crate) fn internal_plugin_parameter_name(plugin_type: u32, id: u32) -> *const c_char {
    let table = match plugin_type {
        0 => PRO_LIMITER,
        1 => COMPRESSOR,
        2 => NOISE_GATE,
        3 => TUBE_SATURATION,
        4 => TRANSIENT_SHAPER,
        5 => DE_ESSER,
        6 => DELAY,
        7 => REVERB,
        8 => DYNAMIC_EQ,
        9 => MID_SIDE,
        10 => STEREO_WIDTH,
        crate::internal_plugin_catalog::PARAMETRIC_EQ_PLUGIN_TYPE => PARAMETRIC_EQ,
        _ => return c"".as_ptr(),
    };
    hirari_builtin_effect_parameter_name(table, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(kind: u32, id: u32) -> String {
        unsafe { CStr::from_ptr(hirari_builtin_effect_parameter_name(kind, id)) }
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn tables_match_the_builtin_effects() {
        let compressor = [
            "Threshold",
            "Ratio",
            "Attack",
            "Release",
            "Makeup",
            "Knee",
            "Lookahead",
        ];
        for (id, expected) in compressor.iter().enumerate() {
            assert_eq!(name(COMPRESSOR, id as u32), *expected);
        }
        let limiter = ["Threshold", "Ceiling", "Release", "Lookahead"];
        for (id, expected) in limiter.iter().enumerate() {
            assert_eq!(name(MASTER_LIMITER, id as u32), *expected);
        }
        let tube = ["Drive", "Bias", "Dry/Wet"];
        for (id, expected) in tube.iter().enumerate() {
            assert_eq!(name(TUBE_SATURATION, id as u32), *expected);
        }
        assert_eq!(name(PRO_LIMITER, 0), "Threshold");
        assert_eq!(name(SUB_BASS_GENERATOR, 0), "Sub Amount");
        assert_eq!(name(CHORD_TRIGGER, 0), "Strum Time");
    }

    #[test]
    fn unknown_kinds_and_ids_are_empty() {
        assert_eq!(name(COMPRESSOR, 7), "");
        assert_eq!(name(MASTER_LIMITER, 4), "");
        assert_eq!(name(TUBE_SATURATION, 3), "");
        assert_eq!(name(PRO_LIMITER, 1), "");
        assert_eq!(name(99, 0), "");
        assert_eq!(name(SUB_BASS_GENERATOR, u32::MAX), "");
    }
}
