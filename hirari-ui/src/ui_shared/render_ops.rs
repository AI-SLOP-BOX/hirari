//! Offline-render helper surface shared by the AmeUI export card and any tooling.
//! Core owns the queue and the naming; this only translates documents between core and each caller.

use std::path::PathBuf;

use hirari_core_bridge::HirariCore;

/// A stems export is owned by core (`stem_batch_*`), which does the track
/// selection, the naming, the destination check, the per-stem WAV validation
/// and the rollback of a partly written batch. Each surface only renders the
/// stem core arms and reports the result back, so these variants are the
/// whole of what a surface has to understand.
#[derive(Debug)]
pub(crate) enum StemStep {
    /// A stem is armed: render `output` into `format`.
    Ready {
        output: PathBuf,
        // total/format are only consumed by the render telemetry;
        // keep them for a single source of truth for both surfaces.
        #[allow(dead_code)]
        total: u32,
        format: u32,
    },
    /// One stem published; `stem_batch_next` now reports the following target.
    StemDone { rendered: u32, total: u32 },
    /// The whole batch published.
    Complete {
        outputs: Vec<String>,
        #[allow(dead_code)]
        format: u32,
    },
    /// Core rejected the batch or rolled it back; this is its reason.
    Failed(String),
}

/// Decodes one `stem_batch_*` document. Core owns every code; this only maps
/// a document onto what a surface has to do next.
pub(crate) fn stem_step(document: &str) -> StemStep {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(document) else {
        return StemStep::Failed("engine returned an unreadable stem export status".to_owned());
    };
    if value.get("ok").and_then(serde_json::Value::as_bool) != Some(true) {
        return StemStep::Failed(stem_failure_reason(&value));
    }
    let number = |key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or_default() as u32
    };
    match value.get("state").and_then(serde_json::Value::as_str) {
        Some("ready") => {
            // Core matches the exact armed path when kicking, so a
            // ready step without a usable output can never queue.
            // Report it unreadable instead of arming an empty path.
            let output = value
                .get("output")
                .and_then(serde_json::Value::as_str)
                .filter(|output| !output.trim().is_empty());
            match output {
                Some(output) => StemStep::Ready {
                    output: PathBuf::from(output),
                    total: number("total"),
                    format: number("format"),
                },
                None => {
                    StemStep::Failed("engine returned an unreadable stem export status".to_owned())
                }
            }
        }
        Some("stem_done") => StemStep::StemDone {
            rendered: number("index"),
            total: number("total"),
        },
        Some("complete") => StemStep::Complete {
            outputs: value
                .get("outputs")
                .and_then(serde_json::Value::as_array)
                .map(|outputs| {
                    outputs
                        .iter()
                        .filter_map(|output| output.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            format: number("format"),
        },
        _ => StemStep::Failed("stem export reported an unexpected state".to_owned()),
    }
}

/// Turns core's bare error document into the sentence the action log shows.
/// The codes stay core's; this is only the translation for a human.
pub(crate) fn stem_failure_reason(value: &serde_json::Value) -> String {
    let code = value
        .get("code")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown");
    let message = value.get("message").and_then(serde_json::Value::as_str);
    match (code, message) {
        ("stem_render_failed", Some(message)) => message.to_owned(),
        ("stem_output_exists", _) => value
            .get("path")
            .and_then(serde_json::Value::as_str)
            .map(|path| format!("stem output already exists: {path}"))
            .unwrap_or_else(|| "stem output already exists".to_owned()),
        ("invalid_stem_track_selection", _) => "invalid stem track selection".to_owned(),
        ("stem_track_not_found", _) => "one of the selected tracks no longer exists".to_owned(),
        ("no_tracks_for_stem_export", _) => "there are no tracks to export".to_owned(),
        ("invalid_stem_output_directory", _) => "stem output folder is unavailable".to_owned(),
        ("unsupported_render_format", _) => "unsupported render format".to_owned(),
        ("engine_unavailable", _) => "engine is unavailable".to_owned(),
        ("project_transaction_busy", _) => "project is busy".to_owned(),
        (code, _) => format!("stem export could not be prepared ({code})"),
    }
}

/// `stem_batch_prepare` answers with `{"ok":true,...}` rather than a step, so
/// this is what tells a surface whether core accepted the batch, and produces
/// the sentence to show when it did not.
pub(crate) fn prepare_rejected(document: &str) -> Option<String> {
    match serde_json::from_str::<serde_json::Value>(document) {
        Ok(value) if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) => None,
        Ok(value) => Some(stem_failure_reason(&value)),
        Err(_) => Some("engine returned an unreadable stem export status".to_owned()),
    }
}

/// Queues the batch's next stem on the engine's bounce thread.
pub(crate) fn kick_stem(core: &HirariCore, output: &PathBuf, format: u32) -> bool {
    core.start_stem_render_async_to(output.to_string_lossy().as_ref(), format)
}

pub(crate) fn render_format_label(format: u32) -> &'static str {
    match format {
        1 => "WAVE64 Float32",
        2 => "Float32 WAV",
        3 => "PCM24 WAV",
        4 => "FLAC",
        5 => "AIFF PCM16",
        6 => "MP3 lossy",
        7 => "AAC lossy",
        _ => "PCM16 WAV",
    }
}

/// Queue codec + bit depth for one EXPORT-card format code. Codes
/// 0-3 keep today's WAV mapping (16→PCM16, 3→24-bit, 2|1→32-bit);
/// 4=FLAC, 5=AIFF, 6=MP3, 7=AAC all enqueue at PCM16 (their writers
/// consume the PCM16 bounce scratch; lossy depth is irrelevant).
pub(crate) fn queue_codec_for_render_format(format: u32) -> (&'static str, u32) {
    match format {
        3 => ("WAV", 24),
        2 | 1 => ("WAV", 32),
        4 => ("FLAC", 16),
        5 => ("AIFF", 16),
        6 => ("MP3", 16),
        7 => ("AAC", 16),
        _ => ("WAV", 16),
    }
}

/// Single Mix/Cycle export codec for formats 4-7: (core codec name,
/// destination extension). `None` for the WAV-family codes 0-3,
/// which bounce directly to their `.wav` destination.
pub(crate) fn single_export_codec(format: u32) -> Option<(&'static str, &'static str)> {
    match format {
        4 => Some(("FLAC", "flac")),
        5 => Some(("AIFF", "aiff")),
        6 => Some(("MP3", "mp3")),
        7 => Some(("AAC", "m4a")),
        _ => None,
    }
}

/// Inverse of `single_export_codec` by file extension (the settle
/// path recovers the codec from the chosen destination name).
pub(crate) fn render_format_for_extension(extension: &str) -> Option<u32> {
    match extension.to_ascii_lowercase().as_str() {
        "flac" => Some(4),
        "aiff" => Some(5),
        "mp3" => Some(6),
        "m4a" | "aac" => Some(7),
        _ => None,
    }
}

/// True for MP3/AAC format codes (the bitrate selector's audience).
pub(crate) fn is_lossy_render_format(format: u32) -> bool {
    matches!(format, 6 | 7)
}

/// Bitrate choices offered for a lossy format code, all inside the
/// core lossy writer's validated ranges (MP3's discrete kbps set;
/// AAC 32..=512 kbps).
pub(crate) fn lossy_bitrate_options(format: u32) -> &'static [u16] {
    match format {
        6 => &[320, 256, 192, 128],
        7 => &[256, 192, 128, 64],
        _ => &[],
    }
}

/// Default lossy bitrate: MP3 320 kbps (the top of its validated set,
/// transparent for a mixdown), AAC 256 kbps (the core quick-export
/// default). Non-lossy formats carry no bitrate (0).
pub(crate) fn default_lossy_bitrate(format: u32) -> u16 {
    match format {
        6 => 320,
        7 => 256,
        _ => 0,
    }
}

pub(crate) fn render_tail_seconds(index: i32) -> f32 {
    [0.0, 1.0, 2.0, 5.0, 10.0, 30.0]
        .get(index.clamp(0, 5) as usize)
        .copied()
        .unwrap_or(2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_codec_mapping_keeps_wav_variants_and_adds_encoder_codecs() {
        assert_eq!(queue_codec_for_render_format(0), ("WAV", 16));
        assert_eq!(queue_codec_for_render_format(3), ("WAV", 24));
        assert_eq!(queue_codec_for_render_format(2), ("WAV", 32));
        assert_eq!(queue_codec_for_render_format(1), ("WAV", 32));
        assert_eq!(queue_codec_for_render_format(4), ("FLAC", 16));
        assert_eq!(queue_codec_for_render_format(5), ("AIFF", 16));
        assert_eq!(queue_codec_for_render_format(6), ("MP3", 16));
        assert_eq!(queue_codec_for_render_format(7), ("AAC", 16));
        // Unknown codes fall back to PCM16 WAV (today's `_` arm).
        assert_eq!(queue_codec_for_render_format(99), ("WAV", 16));
    }

    #[test]
    fn lossy_bitrate_defaults_are_offered_and_in_range() {
        assert_eq!(default_lossy_bitrate(6), 320);
        assert_eq!(default_lossy_bitrate(7), 256);
        assert_eq!(default_lossy_bitrate(0), 0);
        assert!(lossy_bitrate_options(6).contains(&320));
        assert!(lossy_bitrate_options(7).contains(&256));
        assert!(lossy_bitrate_options(0).is_empty());
        // MP3 options stay inside the core writer's discrete set;
        // AAC options stay inside 32..=512.
        for kbps in lossy_bitrate_options(6) {
            assert!(matches!(
                kbps,
                32 | 40 | 48 | 56 | 64 | 80 | 96 | 112 | 128 | 160 | 192 | 224 | 256 | 320
            ));
        }
        for kbps in lossy_bitrate_options(7) {
            assert!((32..=512).contains(kbps));
        }
        assert!(is_lossy_render_format(6) && is_lossy_render_format(7));
        assert!(!is_lossy_render_format(4) && !is_lossy_render_format(0));
        assert_eq!(render_format_label(4), "FLAC");
        assert_eq!(render_format_label(6), "MP3 lossy");
    }

    #[test]
    fn single_export_codec_round_trips_by_extension() {
        assert_eq!(single_export_codec(4), Some(("FLAC", "flac")));
        assert_eq!(single_export_codec(5), Some(("AIFF", "aiff")));
        assert_eq!(single_export_codec(6), Some(("MP3", "mp3")));
        assert_eq!(single_export_codec(7), Some(("AAC", "m4a")));
        assert_eq!(single_export_codec(0), None);
        assert_eq!(single_export_codec(3), None);
        for format in [4, 5, 6, 7] {
            let (_, ext) = single_export_codec(format).unwrap();
            assert_eq!(render_format_for_extension(ext), Some(format));
        }
        assert_eq!(render_format_for_extension("FLAC"), Some(4));
        assert_eq!(render_format_for_extension("aac"), Some(7));
        assert_eq!(render_format_for_extension("wav"), None);
    }

    #[test]
    fn stem_step_ready_requires_a_usable_output_path() {
        match stem_step(
            r#"{"ok":true,"state":"ready","output":"/tmp/stem.wav","total":2,"format":3}"#,
        ) {
            StemStep::Ready {
                output,
                total,
                format,
            } => {
                assert_eq!(output, std::path::PathBuf::from("/tmp/stem.wav"));
                assert_eq!(total, 2);
                assert_eq!(format, 3);
            }
            step => panic!("expected Ready, got {step:?}"),
        }
        // A ready step whose output is missing, empty, blank, or not
        // a string can never be kicked (core matches the exact armed
        // path), so it must fail unreadable rather than arm Ready
        // with a defaulted empty path.
        for document in [
            r#"{"ok":true,"state":"ready","total":2,"format":3}"#,
            r#"{"ok":true,"state":"ready","output":"","total":2,"format":3}"#,
            r#"{"ok":true,"state":"ready","output":"  ","total":2,"format":3}"#,
            r#"{"ok":true,"state":"ready","output":42,"total":2,"format":3}"#,
        ] {
            assert!(
                matches!(
                    stem_step(document),
                    StemStep::Failed(ref reason)
                        if reason == "engine returned an unreadable stem export status"
                ),
                "malformed ready document must fail unreadable: {document}"
            );
        }
    }
}
