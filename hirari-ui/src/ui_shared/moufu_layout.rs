//! Publish the native project snapshot with UI-owned input choices. The
//! small selection list (recorded input channels per Audio/Vocal track)
//! arrives precomputed so the adapter merges it into project JSON on its
//! worker and the caller avoids a second full-layout parse and
//! serialization. Shared by the AmeUI card and any tooling.

use hirari_core_bridge::HirariCore;
use hirari_moufu_adapter::{MoufuPublisher, HIRARI_PROJECT_CONTRACT};
use serde_json::Value;

fn parse_snapshot_array(label: &str, json: &str) -> Option<Value> {
    match serde_json::from_str::<Value>(json) {
        Ok(value) if value.is_array() => Some(value),
        Ok(_) => {
            log::warn!("Hirari skipped Moufu publication: {label} is not an array");
            None
        }
        Err(error) => {
            log::warn!("Hirari skipped Moufu publication: invalid {label} JSON: {error}");
            None
        }
    }
}

/// Whether the engine rate/tempo readback is inside the ranges every
/// other admission path accepts: the shared sample-rate range and the
/// same 20..=300 BPM range the tempo-event gate below applies, instead
/// of any positive value.
fn snapshot_rate_and_tempo_supported(sample_rate: f64, tempo_bpm: f32) -> bool {
    hirari_core_bridge::dsp_limits::is_supported_sample_rate(sample_rate)
        && (20.0..=300.0).contains(&f64::from(tempo_bpm))
}

/// Publish the project snapshot carried by `core` to `publisher`.
/// `recording_input_channels` is the (track_id, input channels) list to
/// embed into the snapshot, already translated to Moufu numbering.
pub(crate) fn publish_project_snapshot(
    publisher: &MoufuPublisher,
    core: &HirariCore,
    recording_input_channels: Vec<(u32, Vec<u16>)>,
    is_transient: bool,
) {
    let Some(tracks) = parse_snapshot_array("project layout", &core.get_project_layout_json())
    else {
        publisher.discard_latest_layout();
        return;
    };
    let Some(midi_notes) = parse_snapshot_array("MIDI notes", &core.midi_notes_json()) else {
        publisher.discard_latest_layout();
        return;
    };
    let Some(markers) = parse_snapshot_array("markers", &core.markers_json()) else {
        publisher.discard_latest_layout();
        return;
    };
    let sample_rate = core.get_sample_rate();
    let tempo_bpm = core.get_tempo();
    if !snapshot_rate_and_tempo_supported(sample_rate, tempo_bpm) {
        log::warn!("Hirari skipped Moufu publication: invalid sample rate or tempo");
        publisher.discard_latest_layout();
        return;
    }
    let raw_tempo_events = core.get_tempo_events();
    let raw_time_signature_events = core.get_time_signature_events();
    if raw_tempo_events.len() % 3 != 0
        || raw_time_signature_events.len() % 3 != 0
        || raw_tempo_events.iter().any(|value| !value.is_finite())
        || raw_time_signature_events
            .iter()
            .any(|value| !value.is_finite())
        || raw_tempo_events.chunks_exact(3).any(|event| {
            event[0] < 0.0 || !(20.0..=300.0).contains(&event[1]) || ![0.0, 1.0].contains(&event[2])
        })
        || raw_time_signature_events.chunks_exact(3).any(|event| {
            event[0] < 0.0
                || event[1].fract() != 0.0
                || !(1.0..=32.0).contains(&event[1])
                || event[2].fract() != 0.0
                || ![1.0, 2.0, 4.0, 8.0, 16.0, 32.0].contains(&event[2])
        })
        || raw_tempo_events
            .chunks_exact(3)
            .zip(raw_tempo_events.chunks_exact(3).skip(1))
            .any(|(previous, next)| previous[0] >= next[0])
        || raw_time_signature_events
            .chunks_exact(3)
            .zip(raw_time_signature_events.chunks_exact(3).skip(1))
            .any(|(previous, next)| previous[0] >= next[0])
    {
        log::warn!("Hirari skipped Moufu publication: malformed tempo or meter map");
        publisher.discard_latest_layout();
        return;
    }
    let tempo_events = raw_tempo_events
        .chunks_exact(3)
        .map(|event| {
            serde_json::json!({
                "beat": event[0],
                "bpm": event[1],
                "ramp": event[2] != 0.0,
            })
        })
        .collect::<Vec<_>>();
    let time_signature_events = raw_time_signature_events
        .chunks_exact(3)
        .map(|event| {
            serde_json::json!({
                "beat": event[0],
                "numerator": event[1] as u8,
                "denominator": event[2] as u8,
            })
        })
        .collect::<Vec<_>>();
    let snapshot = serde_json::json!({
        "schema": HIRARI_PROJECT_CONTRACT,
        "schema_version": 2,
        "sample_rate": sample_rate,
        "tempo_bpm": tempo_bpm,
        "tempo_events": tempo_events,
        "time_signature_events": time_signature_events,
        "markers": markers,
        "tracks": tracks,
        "midi_notes": midi_notes,
    });
    let Ok(snapshot_json) = serde_json::to_string(&snapshot) else {
        log::warn!("Hirari skipped Moufu publication: project snapshot serialization failed");
        publisher.discard_latest_layout();
        return;
    };
    publisher.publish_layout_with_recording_inputs_owned(
        snapshot_json,
        recording_input_channels,
        is_transient,
    );
}

#[cfg(test)]
mod tests {
    use super::snapshot_rate_and_tempo_supported;
    use hirari_core_bridge::dsp_limits::{MAX_SAMPLE_RATE, MIN_SAMPLE_RATE};

    #[test]
    fn snapshot_gate_matches_the_shared_rate_and_tempo_ranges() {
        // In range: the shared rate bounds and the tempo bounds are
        // inclusive, matching the tempo-event gate in the publisher.
        assert!(snapshot_rate_and_tempo_supported(44_100.0, 120.0));
        assert!(snapshot_rate_and_tempo_supported(MIN_SAMPLE_RATE, 20.0));
        assert!(snapshot_rate_and_tempo_supported(MAX_SAMPLE_RATE, 300.0));
        // Rates the old positive-only gate admitted now refuse, as do
        // non-finite values on either side.
        for rate in [
            0.0,
            -1.0,
            100.0,
            MIN_SAMPLE_RATE - 1.0,
            MAX_SAMPLE_RATE + 1.0,
            f64::NAN,
            f64::INFINITY,
        ] {
            assert!(
                !snapshot_rate_and_tempo_supported(rate, 120.0),
                "rate {rate} must refuse"
            );
        }
        for bpm in [0.0, 19.9, 300.1, 1000.0, f32::NAN, f32::INFINITY] {
            assert!(
                !snapshot_rate_and_tempo_supported(48_000.0, bpm),
                "tempo {bpm} must refuse"
            );
        }
    }
}
