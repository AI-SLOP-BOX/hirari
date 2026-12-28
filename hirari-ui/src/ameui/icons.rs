use super::*;

/// Hirari's compact DAW icon set. Each icon is a small, authored SVG asset
/// with the same 24px grid and warm accent used throughout the interface.
pub(crate) fn icon(name: &str) -> View {
    sized_icon(name, 20)
}

pub(crate) fn sized_icon(name: &str, size: u32) -> View {
    let source = match name {
        "play" => include_str!("../../resources/icons/play.svg"),
        "pause" => include_str!("../../resources/icons/pause.svg"),
        "stop" => include_str!("../../resources/icons/stop.svg"),
        "loop" => include_str!("../../resources/icons/loop.svg"),
        "click" => include_str!("../../resources/icons/click.svg"),
        "metronome" => include_str!("../../resources/icons/metronome.svg"),
        "arrangement" => include_str!("../../resources/icons/arrangement.svg"),
        "mixer" => include_str!("../../resources/icons/mixer.svg"),
        "piano" => include_str!("../../resources/icons/piano.svg"),
        "effects" => include_str!("../../resources/icons/effects.svg"),
        "eq" => include_str!("../../resources/icons/eq.svg"),
        "synth" => include_str!("../../resources/icons/synth.svg"),
        "vocal" => include_str!("../../resources/icons/vocal.svg"),
        "audio" => include_str!("../../resources/icons/audio.svg"),
        "video" => include_str!("../../resources/icons/video.svg"),
        "export" => include_str!("../../resources/icons/export.svg"),
        "library" => include_str!("../../resources/icons/library.svg"),
        "settings" => include_str!("../../resources/icons/settings.svg"),
        "midi" => include_str!("../../resources/icons/midi.svg"),
        "chord" => include_str!("../../resources/icons/chord.svg"),
        "marker" => include_str!("../../resources/icons/marker.svg"),
        "meter" => include_str!("../../resources/icons/meter.svg"),
        "output_meter" => include_str!("../../resources/icons/output_meter.svg"),
        "master_knob" => include_str!("../../resources/icons/master_knob.svg"),
        "record" => include_str!("../../resources/icons/record.svg"),
        "power" => include_str!("../../resources/icons/power.svg"),
        "eq_power" => include_str!("../../resources/icons/eq_power.svg"),
        "select" => include_str!("../../resources/icons/select.svg"),
        "pencil" => include_str!("../../resources/icons/pencil.svg"),
        "scissors" => include_str!("../../resources/icons/scissors.svg"),
        "duplicate" => include_str!("../../resources/icons/duplicate.svg"),
        "arm" => include_str!("../../resources/icons/arm.svg"),
        "mute" => include_str!("../../resources/icons/mute.svg"),
        "rewind" => include_str!("../../resources/icons/rewind.svg"),
        "fast_forward" => include_str!("../../resources/icons/fast_forward.svg"),
        "undo" => include_str!("../../resources/icons/undo.svg"),
        "redo" => include_str!("../../resources/icons/redo.svg"),
        "zoom_in" => include_str!("../../resources/icons/zoom_in.svg"),
        "zoom_out" => include_str!("../../resources/icons/zoom_out.svg"),
        "grid" => include_str!("../../resources/icons/grid.svg"),
        "snap" => include_str!("../../resources/icons/snap.svg"),
        "lock" => include_str!("../../resources/icons/lock.svg"),
        "freeze" => include_str!("../../resources/icons/freeze.svg"),
        "automation" => include_str!("../../resources/icons/automation.svg"),
        "delete" => include_str!("../../resources/icons/delete.svg"),
        "save" => include_str!("../../resources/icons/save.svg"),
        "open" => include_str!("../../resources/icons/open.svg"),
        "new" => include_str!("../../resources/icons/new.svg"),
        "waveform" => include_str!("../../resources/icons/waveform.svg"),
        "spectrum" => include_str!("../../resources/icons/spectrum.svg"),
        "oscilloscope" => include_str!("../../resources/icons/oscilloscope.svg"),
        "drum" => include_str!("../../resources/icons/drum.svg"),
        "synth_filter" => include_str!("../../resources/icons/synth_filter.svg"),
        "comping" => include_str!("../../resources/icons/comping.svg"),
        "send" => include_str!("../../resources/icons/send.svg"),
        "speaker" => include_str!("../../resources/icons/speaker.svg"),
        "headphones" => include_str!("../../resources/icons/headphones.svg"),
        "pitch" => include_str!("../../resources/icons/pitch.svg"),
        "tuning" => include_str!("../../resources/icons/tuning.svg"),
        "plugin" => include_str!("../../resources/icons/plugin.svg"),
        "gate" => include_str!("../../resources/icons/gate.svg"),
        "compressor" => include_str!("../../resources/icons/compressor.svg"),
        "reverb" => include_str!("../../resources/icons/reverb.svg"),
        "delay" => include_str!("../../resources/icons/delay.svg"),
        "limiter" => include_str!("../../resources/icons/limiter.svg"),
        "stereo" => include_str!("../../resources/icons/stereo.svg"),
        "cpu" => include_str!("../../resources/icons/cpu.svg"),
        "latency" => include_str!("../../resources/icons/latency.svg"),
        "note" => include_str!("../../resources/icons/note.svg"),
        "velocity" => include_str!("../../resources/icons/velocity.svg"),
        "lyric" => include_str!("../../resources/icons/lyric.svg"),
        "folder" => include_str!("../../resources/icons/folder.svg"),
        "favorite" => include_str!("../../resources/icons/favorite.svg"),
        "recent" => include_str!("../../resources/icons/recent.svg"),
        "project" => include_str!("../../resources/icons/project.svg"),
        "command" => include_str!("../../resources/icons/command.svg"),
        "focus" => include_str!("../../resources/icons/focus.svg"),
        "route" => include_str!("../../resources/icons/route.svg"),
        "link" => include_str!("../../resources/icons/link.svg"),
        "add" => include_str!("../../resources/icons/add.svg"),
        "search" => include_str!("../../resources/icons/search.svg"),
        "brand_mark" => include_str!("../../resources/icons/brand_mark.svg"),
        "check" => include_str!("../../resources/icons/check.svg"),
        "upload" => include_str!("../../resources/icons/upload.svg"),
        "import" => include_str!("../../resources/icons/import.svg"),
        "close" => include_str!("../../resources/icons/close.svg"),
        "more" => include_str!("../../resources/icons/more.svg"),
        "copy" => include_str!("../../resources/icons/copy.svg"),
        "list" => include_str!("../../resources/icons/list.svg"),
        "chevron_down" => include_str!("../../resources/icons/chevron_down.svg"),
        _ => return View::Spacer,
    };
    View::Svg {
        source: source.to_owned(),
        width: size,
        height: size,
        fit: ame_ui::view::ImageFit::Contain,
        primary: None,
        secondary: None,
    }
}

/// Give compact icon buttons a fixed footprint within their toolbar.
pub(crate) fn centered_button_icon(name: &str, width: u32, height: u32) -> View {
    ame_kit::fixed_button_glyph(icon(name), width, height)
}

/// Track-header artwork in the selected lane's channel color.
pub(crate) fn tinted_icon(name: &str, color: [u8; 3]) -> View {
    let source = match name {
        "drum" => include_str!("../../resources/icons/drum.svg"),
        "synth_filter" => include_str!("../../resources/icons/synth_filter.svg"),
        "chord" => include_str!("../../resources/icons/chord.svg"),
        "synth" => include_str!("../../resources/icons/synth.svg"),
        "vocal" => include_str!("../../resources/icons/vocal.svg"),
        "effects" => include_str!("../../resources/icons/effects.svg"),
        "audio" => include_str!("../../resources/icons/audio.svg"),
        _ => return icon(name),
    };
    let accent = format!("#{:02X}{:02X}{:02X}", color[0], color[1], color[2]);
    let source = source
        .replace("#e7e9eb", &accent)
        .replace("#4d8dd9", &accent);
    View::Svg {
        source,
        width: 20,
        height: 20,
        fit: ame_ui::view::ImageFit::Contain,
        primary: None,
        secondary: None,
    }
}

pub(crate) fn brand_mark() -> View {
    View::Svg {
        source: include_str!("../../resources/icons/brand_mark.svg").to_owned(),
        width: 42,
        height: 36,
        fit: ame_ui::view::ImageFit::Contain,
        primary: None,
        secondary: None,
    }
}

/// Pick a vector glyph for conventional action labels. Labels containing
/// digits or project/user names stay visible because they carry live state.
pub(crate) fn button_icon(label: &str) -> Option<&'static str> {
    if label.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let label = label.to_ascii_lowercase();
    let contains = |needle: &str| label.contains(needle);
    let has_word = |word: &str| {
        label
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|part| part == word)
    };
    Some(if contains("play") || contains("start") {
        "play"
    } else if contains("pause") {
        "pause"
    } else if contains("stop") {
        "stop"
    } else if contains("record") || has_word("arm") {
        "record"
    } else if contains("loop") {
        "loop"
    } else if contains("metronome") || contains("click") {
        "click"
    } else if contains("undo") {
        "undo"
    } else if contains("redo") {
        "redo"
    } else if contains("save") {
        "save"
    } else if contains("open") || contains("load") || contains("pick") {
        "open"
    } else if contains("new") {
        "new"
    } else if contains("delete") || contains("remove") || contains("clear") {
        "delete"
    } else if contains("close") || contains("cancel") || contains("dismiss") {
        "close"
    } else if contains("copy") || contains("duplicate") {
        "copy"
    } else if contains("export") || contains("render") || contains("stems") {
        "export"
    } else if contains("import") || contains("receive") || contains("insert") {
        "import"
    } else if contains("share") || contains("send") {
        "send"
    } else if contains("connect") || contains("route") || contains("bus") {
        "route"
    } else if contains("bypass") || contains("enable") || contains("effect") {
        "plugin"
    } else if contains("mute") || contains("monitor") {
        "speaker"
    } else if contains("solo") {
        "headphones"
    } else if contains("pitch") || contains("tune") {
        "pitch"
    } else if contains("reverse") {
        "rewind"
    } else if contains("split") {
        "arrangement"
    } else if contains("snap") || contains("quant") {
        "snap"
    } else if contains("zoom") {
        "zoom_in"
    } else if contains("fit") || contains("focus") {
        "focus"
    } else if contains("lock") {
        "lock"
    } else if contains("auto") {
        "automation"
    } else if contains("midi") || contains("macro") {
        "midi"
    } else if contains("chord") {
        "chord"
    } else if contains("step") || contains("drum") || contains("pattern") {
        "drum"
    } else if contains("marker") {
        "marker"
    } else if contains("spectrum") {
        "spectrum"
    } else if contains("system") || contains("recover") {
        "cpu"
    } else if contains("preset") || contains("param") || contains("edit") {
        "tuning"
    } else if contains("refresh") || contains("reset") || contains("rescan") {
        "settings"
    } else if contains("add") || contains("create") || contains("insert") {
        "add"
    } else if contains("folder") || contains("browse") {
        "folder"
    } else {
        return None;
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ame_ui::app::{App, Viewport};
    use ame_ui::testing::UiTestHarness;
    use ame_ui::view::{ViewKind, ViewNode};

    struct IconButtons;

    impl App for IconButtons {
        fn view(&mut self) -> View {
            View::VStack(vec![
                View::from(ButtonView::new("RENDER IN PLACE").small()).frame(Some(210), Some(30)),
                View::from(ButtonView::new("Play").content(centered_button_icon("play", 38, 40)))
                    .frame(Some(38), Some(40)),
                View::from(ButtonView::new("Export MIDI")),
            ])
        }
    }

    #[test]
    fn harmonic_keeps_its_label_instead_of_reading_as_arm() {
        assert_eq!(button_icon("HARMONIC"), None);
        assert_eq!(button_icon("Arm"), Some("record"));
        assert_eq!(button_icon("Record"), Some("record"));
        assert_eq!(button_icon("ARM TRACK"), Some("record"));
    }

    #[test]
    fn glyphs_stay_centered_in_wide_and_compact_buttons() {
        fn svg_center(harness: &UiTestHarness<IconButtons>, node: &ViewNode) -> (f32, f32) {
            let [x, y, width, height] = harness.layout_bounds(node.id).unwrap();
            if matches!(node.kind, ViewKind::Svg { .. }) {
                return (x + width / 2.0, y + height / 2.0);
            }
            let (child_x, child_y) = svg_center(harness, &node.children[0]);
            (x + child_x, y + child_y)
        }

        let harness = UiTestHarness::new(
            IconButtons,
            Viewport {
                width: 320,
                height: 240,
            },
        )
        .expect("icon buttons lay out");
        for label in ["RENDER IN PLACE", "Play", "Export MIDI"] {
            let id = harness.find_button(label).unwrap();
            let [_, _, width, height] = harness.layout_bounds(id).unwrap();
            assert!(
                width >= 20.0 && height >= 20.0,
                "{label} must fit its glyph"
            );
            let button = harness.tree().node(id).unwrap();
            let (x, y) = svg_center(&harness, &button.children[0]);
            assert!(
                (x - width / 2.0).abs() <= 0.5,
                "{label} horizontal center: {x} of {width}"
            );
            assert!(
                (y - height / 2.0).abs() <= 0.5,
                "{label} vertical center: {y} of {height}"
            );
        }
    }
}
