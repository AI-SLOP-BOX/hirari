//! Tests split out of worker_main.rs.

use super::*;

#[test]
fn capabilities_report_the_compiled_formats() {
    let json = capabilities_json();
    assert!(json.starts_with("{\"clap\":true"));
    assert!(json.ends_with("}\n"));
    #[cfg(vst3_sdk)]
    assert!(json.contains("\"vst3\":true"));
    #[cfg(not(vst3_sdk))]
    assert!(json.contains("\"vst3\":false"));
}

#[test]
fn json_escape_keeps_utf8_and_controls_intact() {
    // Multibyte plugin parameter names must survive the probe output; a
    // byte-as-char escape would Latin-1-mangle them into mojibake.
    let encoded = json_escape("クロスフィード \u{1f} \"q\"");
    assert_eq!(encoded, "クロスフィード \\u001f \\\"q\\\"");
    assert!(encoded.is_char_boundary(encoded.len()));
}

fn unloading_context(format: u8) -> WorkerContext {
    WorkerContext {
        format,
        mailbox: core::ptr::null_mut(),
        clap_instance: core::ptr::null_mut(),
        clap_plugin: core::ptr::null(),
        clap_state: core::ptr::null(),
        clap_input: core::ptr::null_mut(),
        au_instance: core::ptr::null_mut(),
        vst3_instance: core::ptr::null_mut(),
        sample_rate: 48_000.0,
        min_frames: 1,
        max_frames: MAX_FRAMES,
    }
}

#[test]
fn an_unmapped_mailbox_is_a_process_failure_not_a_crash() {
    let mut context = unloading_context(FORMAT_CLAP);
    let processed = backend_process(
        (&mut context as *mut WorkerContext).cast::<c_void>(),
        core::ptr::null_mut(),
        1,
        1,
    );
    assert!(!processed);
}

#[test]
fn output_bus_layout_guess_names_the_common_arrangements() {
    // VST3 speaker bits: L=1<<0, R=1<<1, C=1<<2, M=1<<19.
    assert_eq!(output_bus_layout_guess(2, 0x3), "stereo");
    assert_eq!(output_bus_layout_guess(1, 1 << 19), "mono");
    assert_eq!(output_bus_layout_guess(1, 1 << 2), "mono");
    assert_eq!(output_bus_layout_guess(1, 1 << 0), "mono");
    assert_eq!(output_bus_layout_guess(6, 0x3f), "custom");
    assert_eq!(output_bus_layout_guess(2, 1 << 4 | 1 << 5), "custom");
    // No arrangement reported: fall back to the channel count only.
    assert_eq!(output_bus_layout_guess(1, 0), "mono");
    assert_eq!(output_bus_layout_guess(2, 0), "stereo");
    assert_eq!(output_bus_layout_guess(0, 0), "unknown");
    assert_eq!(output_bus_layout_guess(8, 0), "unknown");
}

#[test]
fn probe_json_line_carries_the_output_bus_manifest() {
    let buses = vec![
        OutputBusDescriptor {
            index: 0,
            name: "Main Out".into(),
            channels: 2,
            speaker_arrangement: 0x3,
            bus_type: 0,
            flags: 1,
        },
        OutputBusDescriptor {
            index: 1,
            name: "Aux \"1\"".into(),
            channels: 2,
            speaker_arrangement: 0x3,
            bus_type: 1,
            flags: 1,
        },
        OutputBusDescriptor {
            index: 2,
            name: String::new(),
            channels: 1,
            speaker_arrangement: 1 << 19,
            bus_type: 7,
            flags: 2,
        },
    ];
    let line = probe_json_line(&[], &buses, None, false, 0, 0.0, "tone", 0);
    assert!(
        line.starts_with("{\"parameters\":[],\"output_buses\":["),
        "{line}"
    );
    assert!(
        line.contains(
            "{\"index\":0,\"name\":\"Main Out\",\"channels\":2,\"layout\":\"stereo\",\
         \"speaker_arrangement\":3,\"bus_type\":\"main\",\"flags\":1}"
        ),
        "{line}"
    );
    assert!(line.contains("\"name\":\"Aux \\\"1\\\"\""), "{line}");
    assert!(
        line.contains(
            "{\"index\":2,\"name\":\"\",\"channels\":1,\"layout\":\"mono\",\
         \"speaker_arrangement\":524288,\"bus_type\":\"unknown\",\"flags\":2}"
        ),
        "{line}"
    );
    assert!(line.ends_with("}\n"), "{line}");
}

#[test]
fn probe_json_line_reports_an_empty_manifest_for_unknown_buses() {
    let line = probe_json_line(&[], &[], None, false, 0, 0.0, "tone", 0);
    assert_eq!(line, "{\"parameters\":[],\"output_buses\":[]}\n");
}

#[test]
fn no_adapter_reports_a_successful_empty_block() {
    let mut context = unloading_context(FORMAT_NONE);
    assert!(backend_state((&mut context as *mut WorkerContext).cast::<c_void>(), 1) != 0);
}
