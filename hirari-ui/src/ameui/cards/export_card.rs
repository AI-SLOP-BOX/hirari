//! View cards for the AmeUI shell.
use crate::ameui::*;
impl HirariAmeApp {
    pub(crate) fn export_card_view(&self) -> View {
        let busy = self.audio_export_busy();
        let render_format = self.export_format.clone();
        let format_code = render_format.get();
        let format = SelectView::new(
            render_format.get().to_string(),
            [0, 3, 2, 1, 4, 5, 6, 7]
                .into_iter()
                .map(|code| SelectOption::new(code.to_string(), render_format_label(code)))
                .collect::<Vec<_>>(),
        )
        .action_id("export.format")
        .disabled(busy)
        .on_change(move |value| {
            if let Ok(code) = value.parse() {
                render_format.set(code);
            }
        });
        let render_tail = self.export_tail_index.clone();
        let tail = SelectView::new(
            render_tail.get().to_string(),
            ["None", "1 s", "2 s", "5 s", "10 s", "30 s"]
                .into_iter()
                .enumerate()
                .map(|(index, label)| SelectOption::new(index.to_string(), label))
                .collect::<Vec<_>>(),
        )
        .action_id("export.tail")
        .disabled(busy)
        .on_change(move |value| {
            if let Ok(index) = value.parse() {
                render_tail.set(index);
            }
        });
        // FLAC/AIFF/MP3/AAC (codes 4-7): Mix/Cycle encode through the
        // bounce-scratch + settle-encode path (polling_render), the
        // queue encodes natively, and Stems renders the PCM16 WAV
        // batch then encodes each stem at settle — Stems is enabled
        // for every format.
        let lossy_format = crate::ui_shared::render_ops::is_lossy_render_format(format_code);
        let core_ptr = self
            .core
            .as_deref()
            .map(|core| core as *const HirariCore as usize)
            .unwrap_or(0);
        let render_button = ButtonView::new("Export mix…")
            .content(export_action("Mix…", "waveform"))
            .action_id("export.render")
            .primary()
            .disabled(busy);
        let cycle_button = ButtonView::new("Export cycle…")
            .content(export_action("Cycle…", "loop"))
            .action_id("export.bounce_selection")
            .secondary()
            .disabled(busy);
        let stems_button = ButtonView::new("Export stems…")
            .content(export_action("Stems…", "mixer"))
            .action_id("export.stems")
            .secondary()
            .disabled(busy);
        let markers_pending = self.pending_marker_export.clone();
        let markers_busy = dialog_slot_pending(&markers_pending);
        let markers_open = self.marker_export_dialog_open.clone();
        let markers_save_open = self.save_dialog_open.clone();
        let markers_status = self.status.clone();
        let markers_button = ButtonView::new("Export markers…")
            .content(export_action("Markers…", "loop"))
            .action_id("export.markers")
            .secondary()
            .disabled(busy || markers_busy)
            .tooltip("Export each ranged marker as its own WAV file")
            .on_press(move |_| {
                if markers_open.get()
                    || markers_save_open.get()
                    || dialog_slot_pending(&markers_pending)
                {
                    markers_status.set("MARKERS EXPORT: ANOTHER FILE DIALOG IS OPEN".to_owned());
                    return;
                }
                markers_open.set(true);
                let dialog = ame_ui::platform::NativeFileDialog::new();
                store_dialog_handle(&markers_pending, dialog.pick_folder_handle());
                markers_status.set("CHOOSE FOLDER FOR MARKER EXPORT".to_owned());
            });
        // Batch 556: classical center-stem separation of a
        // picked mix WAV (core writes the four plane files
        // beside the input; see poll_project_dialogs drain).
        let center_pending = self.pending_center_stem.clone();
        let center_busy = dialog_slot_pending(&center_pending);
        let center_save_open = self.save_dialog_open.clone();
        let center_status = self.status.clone();
        let center_open = self.center_stem_dialog_open.clone();
        let separate_button = ButtonView::new("Separate stems…")
            .content(export_action("Separate stems", "mixer"))
            .action_id("export.separate_stems")
            .secondary()
            .disabled(busy || center_busy)
            .tooltip(
                "Separate a WAV mix into vocals/drums/bass/other WAVs beside it (classical center-mask separation)",
            )
            .on_press(move |_| {
                if center_open.get()
                    || center_save_open.get()
                    || dialog_slot_pending(&center_pending)
                {
                    center_status
                        .set("SEPARATE STEMS: ANOTHER FILE DIALOG IS OPEN".to_owned());
                    return;
                }
                center_open.set(true);
                let dialog =
                    ame_ui::platform::NativeFileDialog::new().add_filter("WAV audio", &["wav"]);
                store_dialog_handle(&center_pending, dialog.pick_file_handle());
                center_status.set("CHOOSE MIX WAV FOR CENTER SEPARATION".to_owned());
            });
        // Batch 557: opt-in auto-split of bounced WAV mixes.
        let auto_separate_state = self.export_auto_separate.clone();
        let auto_status = self.status.clone();
        let auto_button = ButtonView::new("Auto-split")
            .content(export_action(
                if auto_separate_state.get() {
                    "Auto-split: On"
                } else {
                    "Auto-split: Off"
                },
                "mixer",
            ))
            .action_id("export.auto_separate")
            .secondary()
            .disabled(busy)
            .tooltip(
                "After a single WAV mix bounce, also write vocals/drums/bass/other stems beside it (classical separation)",
            )
            .on_press(move |_| {
                let on = !auto_separate_state.get();
                auto_separate_state.set(on);
                auto_status.set(if on { "AUTO-SPLIT ON" } else { "AUTO-SPLIT OFF" }.to_owned());
            });
        let musicxml_pending = self.pending_musicxml.clone();
        let musicxml_busy = dialog_slot_pending(&musicxml_pending);
        let musicxml_save_dialog_open = self.save_dialog_open.clone();
        let musicxml_status = self.status.clone();
        let musicxml_button = ButtonView::new("MUSICXML")
            .content(export_action("MusicXML", "note"))
            .action_id("export.musicxml")
            .secondary()
            .disabled(musicxml_busy)
            .on_press(move |_| {
                if musicxml_save_dialog_open.get() || dialog_slot_pending(&musicxml_pending) {
                    musicxml_status.set("MUSICXML EXPORT: ANOTHER FILE DIALOG IS OPEN".to_owned());
                    return;
                }
                let dialog = ame_ui::platform::NativeFileDialog::new()
                    .set_file_name("project.musicxml")
                    .add_filter("MusicXML", &["musicxml", "xml"]);
                store_dialog_handle(&musicxml_pending, dialog.save_file_handle());
            });
        let midi_pending = self.pending_midi.clone();
        let midi_busy = dialog_slot_pending(&midi_pending);
        let midi_save_dialog_open = self.save_dialog_open.clone();
        let midi_status = self.status.clone();
        let midi_button = ButtonView::new("MIDI")
            .content(export_action("MIDI", "midi"))
            .action_id("export.midi")
            .secondary()
            .disabled(midi_busy)
            .on_press(move |_| {
                if midi_save_dialog_open.get() || dialog_slot_pending(&midi_pending) {
                    midi_status.set("MIDI EXPORT: ANOTHER FILE DIALOG IS OPEN".to_owned());
                    return;
                }
                let dialog = ame_ui::platform::NativeFileDialog::new()
                    .set_file_name("project.mid")
                    .add_filter("MIDI file", &["mid", "midi"]);
                store_dialog_handle(&midi_pending, dialog.save_file_handle());
            });
        // Export queue: QUEUE MIX enqueues one mixdown job in the
        // selected format's codec (WAV variants today, plus FLAC /
        // AIFF / MP3 / AAC; lossy jobs carry the bitrate selector's
        // kbps) at project rate. Loudness normalize follows the
        // queue-loudness picker (off → -23 LUFS target field, unused);
        // RUN QUEUE picks a folder and the poll executes the queue.
        let queue_core = self.core.clone();
        let queue_core_ptr = core_ptr;
        let queue_format = self.export_format.clone();
        let queue_rate = self.sample_rate.clone();
        let queue_count = self.export_queue_count.clone();
        let queue_loudness_ptr = core_ptr;
        let queue_project = self.untitled_project_name.clone();
        let queue_status = self.status.clone();
        let queue_feedback = self.transport_feedback.clone();
        let queue_button = ButtonView::new("Queue mix")
            .content(export_action("Queue mix", "list"))
            .action_id("export.queue_mix")
            .secondary()
            .disabled(busy)
            .on_press(move |_| {
                let Some(core) = &queue_core else { return };
                let (codec, bit_depth) =
                    crate::ui_shared::render_ops::queue_codec_for_render_format(queue_format.get());
                let sample_rate = match queue_rate.get().round() as u32 {
                    44_100 | 48_000 | 88_200 | 96_000 | 192_000 => queue_rate.get().round() as u32,
                    _ => 48_000,
                };
                let base = queue_project.get();
                let base = if base.trim().is_empty() {
                    "hirari".to_owned()
                } else {
                    base.chars()
                        .map(|c| {
                            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                                c
                            } else {
                                '-'
                            }
                        })
                        .collect()
                };
                // Loudness normalize: the picker above stores a
                // delivery preset keyed by core. Non-WAV jobs apply
                // the ceiling-capped gain at their settle encode;
                // WAV jobs bounce straight to their destination and
                // the poll applies the same gain to that published
                // file before confirming the job (polling_render).
                // Either way the gain lands on the exported copy
                // only, never on the project or its master gain.
                // Single Mix/Cycle exports read the same stored
                // preset at their settle (polling_render); stems
                // never normalize (a per-stem loudness is not a
                // programme loudness).
                let (normalize, lufs_target) = match queue_loudness_preset(queue_loudness_ptr) {
                    Some(preset) => (true, preset.limits().0),
                    _ => (false, -23.0),
                };
                let mut job = serde_json::json!({
                    "name": format!("{base}-mix"),
                    "codec": codec,
                    "bit_depth": bit_depth,
                    "sample_rate": sample_rate,
                    "normalize": normalize,
                    "lufs_target": lufs_target,
                });
                // Lossy jobs carry the bitrate selector's choice;
                // WAV/AIFF/FLAC jobs keep today's exact job shape.
                if crate::ui_shared::render_ops::is_lossy_render_format(queue_format.get()) {
                    job["bitrate_kbps"] =
                        serde_json::json!(queue_lossy_bitrate(queue_core_ptr, queue_format.get()));
                }
                let response: serde_json::Value =
                    serde_json::from_str(&core.enqueue_export_job_json(&job.to_string()))
                        .unwrap_or_default();
                if response["ok"].as_bool().unwrap_or(false) {
                    let queued = response["queued"].as_u64().unwrap_or(0);
                    queue_count.set(queued as u32);
                    queue_status.set(format!("QUEUED MIX · {queued} JOB(S)"));
                } else {
                    let detail = response["error"]
                        .as_str()
                        .or_else(|| response["code"].as_str())
                        .unwrap_or("rejected");
                    queue_feedback.set(Some(format!("Export queue rejected: {detail}")));
                }
            });
        let queue_pending = self.pending_export_queue.clone();
        let queue_busy = dialog_slot_pending(&queue_pending);
        let queue_save_dialog_open = self.save_dialog_open.clone();
        let queue_run_status = self.status.clone();
        let queue_run_button = ButtonView::new("Run export queue")
            .content(export_action("Run queue…", "play"))
            .action_id("export.queue_run")
            .secondary()
            .disabled(busy || self.export_queue_count.get() == 0 || queue_busy)
            .on_press(move |_| {
                if queue_save_dialog_open.get() || dialog_slot_pending(&queue_pending) {
                    queue_run_status
                        .set("RUN EXPORT QUEUE: ANOTHER FILE DIALOG IS OPEN".to_owned());
                    return;
                }
                let dialog = ame_ui::platform::NativeFileDialog::new();
                store_dialog_handle(&queue_pending, dialog.pick_folder_handle());
            });
        // Pause/resume the in-flight bounce: the poll already renders
        // state 6 as "Export paused"; these buttons drive the engine
        // bounce pause/resume and enable only in the matching state.
        let bounce_state = self
            .core
            .as_ref()
            .and_then(|core| core.bounce_snapshot())
            .map(|snapshot| snapshot.state);
        let pause_core = self.core.clone();
        let pause_feedback = self.transport_feedback.clone();
        let pause_button = ButtonView::new("Pause export")
            .content(export_action("Pause", "pause"))
            .action_id("export.pause")
            .secondary()
            .disabled(!matches!(bounce_state, Some(1 | 2)))
            .on_press(move |_| {
                let Some(core) = &pause_core else { return };
                if !core.pause_render() {
                    pause_feedback.set(Some("Export could not be paused".to_owned()));
                }
            });
        let resume_core = self.core.clone();
        let resume_feedback = self.transport_feedback.clone();
        let resume_button = ButtonView::new("Resume export")
            .content(export_action("Resume", "play"))
            .action_id("export.resume")
            .secondary()
            .disabled(bounce_state != Some(6))
            .on_press(move |_| {
                let Some(core) = &resume_core else { return };
                if !core.resume_render() {
                    resume_feedback.set(Some("Export could not be resumed".to_owned()));
                }
            });
        let cancel_button = ButtonView::new("Cancel export")
            .content(export_action("Cancel", "close"))
            .action_id("export.cancel")
            .secondary()
            .disabled(
                self.audio_export_cancelling.get()
                    || (!self.audio_export_active.get()
                        && !self.stem_export_active.get()
                        && self.render_in_place.borrow().is_none()),
            );
        // Lossy bitrate selector, painted only for MP3/AAC (the card
        // idiom: a caption + framed select beside its format row).
        let bitrate_row = if lossy_format {
            let kbps = queue_lossy_bitrate(core_ptr, format_code);
            let bitrate_core_ptr = core_ptr;
            let bitrate = SelectView::new(
                kbps.to_string(),
                crate::ui_shared::render_ops::lossy_bitrate_options(format_code)
                    .iter()
                    .map(|value| SelectOption::new(value.to_string(), format!("{value} kbps")))
                    .collect::<Vec<_>>(),
            )
            .action_id("export.queue_bitrate")
            .disabled(busy)
            .on_change(move |value| {
                if let Ok(kbps) = value.parse() {
                    set_queue_lossy_bitrate(bitrate_core_ptr, kbps);
                }
            });
            Some(View::HStack(vec![
                View::Caption("Bitrate".to_owned()),
                View::from(bitrate).frame(Some(96), None),
            ]))
        } else {
            None
        };
        // Export loudness picker: one stored delivery preset governing
        // every Mix/Cycle export surface — queue jobs (encode-at-settle
        // for FLAC/AIFF/MP3/AAC, published-WAV gain for WAV jobs) and
        // single bounces alike (see the queue button above and
        // polling_render's settles). Stems ignore it: they are a
        // momentary button action, not a mode this card can disable
        // the picker for, so a caption in the picker row says so
        // plainly whenever a preset is active. Options come from the core
        // delivery-preset table (the same constants the MASTER card
        // judges against), never UI copies; the label names both the
        // loudness target and the true-peak ceiling the normalize
        // gain is capped at.
        let loudness_row = {
            type Preset = hirari_core_bridge::loudness::LoudnessPreset;
            let loudness_ptr = core_ptr;
            let preset = queue_loudness_preset(core_ptr);
            let current = preset
                .map(|preset| preset.id().to_owned())
                .unwrap_or_else(|| "off".to_owned());
            let mut options = vec![SelectOption::new("off", "Off")];
            for preset in Preset::ALL {
                let (target, ceiling) = preset.limits();
                options.push(SelectOption::new(
                    preset.id(),
                    format!(
                        "{} {:.0} LUFS / {:.0} dBTP",
                        preset.label(),
                        target,
                        ceiling
                    ),
                ));
            }
            let loudness = SelectView::new(current, options)
                .action_id("export.queue_loudness")
                .disabled(busy)
                .on_change(move |value| {
                    let preset = Preset::ALL.iter().copied().find(|p| p.id() == value);
                    set_queue_loudness_preset(loudness_ptr, preset);
                });
            // Honesty caption for the stems bypass, in the picker row
            // itself: the row keeps its height in both states (Off
            // paints exactly today's two children; an active preset
            // appends the caption), so toggling a preset never shifts
            // the rows below.
            let mut loudness_children = vec![
                View::Caption("Export loudness".to_owned()),
                View::from(loudness).frame(Some(208), None),
            ];
            if preset.is_some() {
                loudness_children.push(View::Caption(
                    "Stems export unnormalized (loudness applies to Mix/Cycle)".to_owned(),
                ));
            }
            Some(View::HStack(loudness_children))
        };
        let mut rows = vec![
            View::HStack(vec![icon("export"), View::Text("Export".to_owned())]),
            View::HStack(vec![
                View::Caption("Format".to_owned()),
                View::from(format).frame(Some(188), None),
                View::Caption("Mix / stem tail".to_owned()),
                View::from(tail).frame(Some(144), None),
            ]),
        ];
        if let Some(bitrate_row) = bitrate_row {
            rows.push(bitrate_row);
        }
        if let Some(loudness_row) = loudness_row {
            rows.push(loudness_row);
        }
        // Three purpose-built rows instead of one long row with a
        // 700px dead gap: bounce actions flow at natural width, then
        // delivery (MIDI/MusicXML), then the queue and playback
        // controls with the queue readout on the left.
        rows.push(View::wrap(
            6,
            6,
            vec![
                render_button.into(),
                cycle_button.into(),
                stems_button.into(),
                markers_button.into(),
                separate_button.into(),
                auto_button.into(),
            ],
        ));
        rows.push(View::HStack(vec![
            View::Caption("DELIVER".to_owned()),
            midi_button.into(),
            musicxml_button.into(),
            View::Spacer,
            queue_button.into(),
            queue_run_button.into(),
            View::Caption(self.export_queue_readout.get()),
        ]));
        rows.push(View::HStack(vec![
            View::Caption("PLAYBACK".to_owned()),
            pause_button.into(),
            resume_button.into(),
            cancel_button.into(),
        ]));
        // Idle state has neither a render caption nor a destination:
        // omit both rows instead of spending two caption heights (and
        // their stack spacing) on empty text.
        let render_caption = self.render_caption.get();
        if !render_caption.is_empty() {
            rows.push(View::Caption(render_caption));
        }
        let destination = self
            .audio_export_destination
            .get()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        if !destination.is_empty() {
            rows.push(View::Caption(destination));
        }
        View::Card(vec![View::VStack(rows)])
    }
}

/// Renders every ranged cycle marker from cycle_marker_export_ranges
/// as its own PCM WAV inside the directory, using collision-suffixed
/// sanitized filenames and leaving existing files untouched. Returns
/// the number written or a user-facing error; a failed render removes
/// its partial file and reports how many earlier markers were written.
pub(in crate::ameui) fn export_ranged_markers_to_directory(
    core: &HirariCore,
    directory: &std::path::Path,
) -> Result<usize, String> {
    if !directory.is_dir() {
        return Err("Marker export folder does not exist".to_owned());
    }
    let ranges = core.cycle_marker_export_ranges();
    if ranges.is_empty() {
        return Err("No ranged markers to export".to_owned());
    }
    let mut used = std::collections::HashSet::new();
    let mut written = 0usize;
    for range in ranges {
        let stem = marker_export_stem(&range.name);
        let mut path = directory.join(format!("{stem}.wav"));
        let mut suffix = 2usize;
        while path.exists() || !used.insert(path.clone()) {
            path = directory.join(format!("{stem}_{suffix}.wav"));
            suffix += 1;
        }
        let Some(path_str) = path.to_str() else {
            return Err("Marker export path is not valid UTF-8".to_owned());
        };
        if !core.bounce_project_range(path_str, 0, range.start_sample, range.end_sample) {
            let _ = std::fs::remove_file(&path);
            return Err(format!(
                "Could not render marker {} ({written} marker(s) already written)",
                range.name
            ));
        }
        written += 1;
    }
    Ok(written)
}

fn marker_export_stem(label: &str) -> String {
    let mapped: String = label
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = mapped.trim_matches(|c| c == '.' || c == '_' || c == ' ');
    let stem: String = trimmed.chars().take(96).collect();
    if stem.is_empty() {
        "marker".to_owned()
    } else {
        stem
    }
}

fn export_action(label: &str, glyph: &str) -> View {
    View::HStack(vec![
        icons::sized_icon(glyph, 14),
        View::Text(label.to_owned()),
    ])
    .padding(7)
}

/// Lossy bitrate choice for the queue button, keyed by core identity
/// (the app struct has no field for it and cards keep such prefs in
/// thread-locals — see the pool card's snapshot cache). A stale key
/// (new core) falls back to the format's default bitrate.
thread_local! {
    static QUEUE_LOSSY_BITRATE: std::cell::Cell<(usize, u16)> =
        const { std::cell::Cell::new((0, 0)) };
}

pub(crate) fn queue_lossy_bitrate(core_ptr: usize, format: u32) -> u16 {
    let options = crate::ui_shared::render_ops::lossy_bitrate_options(format);
    if options.is_empty() {
        return 0;
    }
    let (stored_ptr, stored) = QUEUE_LOSSY_BITRATE.with(|slot| slot.get());
    if stored_ptr == core_ptr && options.contains(&stored) {
        stored
    } else {
        crate::ui_shared::render_ops::default_lossy_bitrate(format)
    }
}

fn set_queue_lossy_bitrate(core_ptr: usize, kbps: u16) {
    QUEUE_LOSSY_BITRATE.with(|slot| slot.set((core_ptr, kbps)));
}

/// Export loudness-normalize preset, keyed by core identity like the
/// lossy bitrate above (cards keep such prefs in thread-locals). It
/// governs queue jobs (the queue button reads it) and single
/// Mix/Cycle settles (polling_render reads it); stems ignore it.
/// `None` (the default for every new core) exports exactly today's
/// unnormalized audio everywhere.
type QueueLoudnessPreset = hirari_core_bridge::loudness::LoudnessPreset;

thread_local! {
    static QUEUE_LOUDNESS_PRESET: std::cell::Cell<(usize, Option<QueueLoudnessPreset>)> =
        const { std::cell::Cell::new((0, None)) };
}

pub(crate) fn queue_loudness_preset(core_ptr: usize) -> Option<QueueLoudnessPreset> {
    let (stored_ptr, stored) = QUEUE_LOUDNESS_PRESET.with(|slot| slot.get());
    (stored_ptr == core_ptr).then_some(stored).flatten()
}

pub(crate) fn set_queue_loudness_preset(core_ptr: usize, preset: Option<QueueLoudnessPreset>) {
    QUEUE_LOUDNESS_PRESET.with(|slot| slot.set((core_ptr, preset)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_bitrate_defaults_and_validates_against_options() {
        // Unknown core pointer: per-format defaults (MP3 320, AAC 256).
        assert_eq!(queue_lossy_bitrate(usize::MAX - 1, 6), 320);
        assert_eq!(queue_lossy_bitrate(usize::MAX - 1, 7), 256);
        // Non-lossy formats carry no bitrate.
        assert_eq!(queue_lossy_bitrate(usize::MAX - 1, 0), 0);
        assert_eq!(queue_lossy_bitrate(usize::MAX - 1, 4), 0);
        // A stored choice serves its own core/format only.
        set_queue_lossy_bitrate(4242, 128);
        assert_eq!(queue_lossy_bitrate(4242, 6), 128);
        assert_eq!(queue_lossy_bitrate(4242, 7), 128);
        assert_eq!(queue_lossy_bitrate(4243, 6), 320);
        // An out-of-options stored value falls back to the default.
        set_queue_lossy_bitrate(4242, 999);
        assert_eq!(queue_lossy_bitrate(4242, 6), 320);
    }

    #[test]
    fn queue_loudness_preset_defaults_off_and_is_keyed_by_core() {
        // Unknown core pointer: no normalize (today's behaviour).
        assert_eq!(queue_loudness_preset(usize::MAX - 1), None);
        // A stored choice serves its own core only, and Off clears it.
        set_queue_loudness_preset(4242, Some(QueueLoudnessPreset::Streaming));
        assert_eq!(
            queue_loudness_preset(4242),
            Some(QueueLoudnessPreset::Streaming)
        );
        assert_eq!(queue_loudness_preset(4243), None);
        set_queue_loudness_preset(4242, None);
        assert_eq!(queue_loudness_preset(4242), None);
    }

    #[test]
    fn export_card_paints_separate_stems_button() {
        // Batch 556: the classical center-stem separation entry
        // point paints in the export card's action row.
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();
        let texts = harness.texts();
        assert!(
            texts.iter().any(|t| t == "Separate stems"),
            "separate-stems button must paint: {texts:?}"
        );
        assert!(
            texts.iter().any(|t| t == "Auto-split: Off"),
            "auto-split toggle must paint its off state: {texts:?}"
        );
    }

    #[test]
    fn export_card_loudness_caption_discloses_stems_bypass_only_when_active() {
        // Stems are a momentary button action, not a card mode, so the
        // picker cannot be disabled for them: instead a caption in
        // the picker row names the bypass while a preset is active.
        // While Off the row carries no caption (byte-identical to the
        // pre-caption row) and in both states it keeps its height.
        const STEMS_CAPTION: &str = "Stems export unnormalized (loudness applies to Mix/Cycle)";

        fn loudness_select(
            tree: &ame_ui::view::ViewTree,
        ) -> Option<(ame_ui::view::ViewId, String, bool)> {
            let mut nodes = vec![&tree.root];
            while let Some(node) = nodes.pop() {
                if let ame_ui::view::ViewKind::Select {
                    action_id,
                    selected,
                    disabled,
                    ..
                } = &node.kind
                {
                    if action_id.as_deref() == Some("export.queue_loudness") {
                        return Some((node.id, selected.clone(), *disabled));
                    }
                }
                nodes.extend(&node.children);
            }
            None
        }

        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must initialize");
        let core_ptr = &*core as *const HirariCore as usize;
        // Explicit Off: no earlier test's choice may leak in through a
        // reused core address.
        set_queue_loudness_preset(core_ptr, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        app.export_format.set(0);
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1240,
                height: 1400,
            },
        )
        .unwrap();

        // Upstream `texts()` (#132) replaces the local tree walk.
        let paint_texts = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| -> Vec<String> {
            harness.texts()
        };
        let stems_captions = |texts: &[String]| {
            texts
                .iter()
                .filter(|text| text.as_str() == STEMS_CAPTION)
                .count()
        };

        // Off: no caption text anywhere, and the picker itself is the
        // unchanged Off select (enabled; idle, not busy).
        assert_eq!(stems_captions(&paint_texts(&harness)), 0);
        let (select, selected, disabled) =
            loudness_select(harness.tree()).expect("loudness picker must paint");
        assert_eq!(selected, "off");
        assert!(!disabled, "idle picker must be enabled");

        // Choosing a preset through the picker stores it and brings
        // the honesty caption in — the picker stays enabled because
        // it still governs Mix/Cycle/Queue exports.
        assert!(harness.choose_select_option(select, "streaming").unwrap());
        assert_eq!(
            queue_loudness_preset(core_ptr),
            Some(QueueLoudnessPreset::Streaming)
        );
        harness.refresh().unwrap();
        assert_eq!(
            stems_captions(&paint_texts(&harness)),
            1,
            "active preset must carry exactly one stems-bypass caption"
        );
        let (_, selected, disabled) =
            loudness_select(harness.tree()).expect("loudness picker must repaint");
        assert_eq!(selected, "streaming");
        assert!(!disabled, "captioned design keeps the picker enabled");

        // Back to Off: the caption is gone again (the picker row
        // keeps its height across the toggle, so nothing below moves).
        let (select, _, _) = loudness_select(harness.tree()).expect("loudness picker must repaint");
        assert!(harness.choose_select_option(select, "off").unwrap());
        assert_eq!(queue_loudness_preset(core_ptr), None);
        harness.refresh().unwrap();
        assert_eq!(stems_captions(&paint_texts(&harness)), 0);
    }

    #[test]
    fn export_card_queue_button_applies_loudness_preset_to_every_codec() {
        // One fresh harness per format (switching formats changes the
        // card's row structure). The preset is stored explicitly for
        // the harness core's pointer so no earlier test's choice leaks
        // in through a reused address.
        for (format, codec, normalize, lufs_target) in [
            (6u32, "MP3", true, -14.0),
            (4, "FLAC", true, -14.0),
            // WAV jobs normalize at the poll settle (the published
            // WAV takes the gain before the job is confirmed), so
            // they carry the preset exactly like the encode jobs.
            (0, "WAV", true, -14.0),
            (3, "WAV", true, -14.0),
        ] {
            let context = ame_ui::app::StateContext::default();
            let mut app = crate::ameui::create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must initialize");
            let core_ptr = &*core as *const HirariCore as usize;
            set_queue_loudness_preset(core_ptr, Some(QueueLoudnessPreset::Streaming));
            let gain_before = core.master_gain();
            app.show_genesis.set(false);
            app.workspace_screen.set("PROJECT".to_owned());
            app.export_format.set(format);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1240,
                    height: 1400,
                },
            )
            .unwrap();
            let button = harness
                .find_button("Queue mix")
                .expect("queue button must paint");
            assert!(
                harness.click_button(button).unwrap(),
                "queue button must engage for {codec}"
            );
            let snapshot: serde_json::Value =
                serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
            let jobs = snapshot["jobs"].as_array().unwrap();
            assert_eq!(jobs.len(), 1, "codec {codec}: {snapshot}");
            assert_eq!(jobs[0]["codec"], codec, "snapshot: {snapshot}");
            assert_eq!(jobs[0]["normalize"], normalize, "job: {}", jobs[0]);
            assert_eq!(
                jobs[0]["lufs_target"].as_f64().unwrap(),
                lufs_target,
                "job: {}",
                jobs[0]
            );
            // Normalizing an export must never move the project gain:
            // the gain lands on the exported copy only.
            assert_eq!(
                core.master_gain(),
                gain_before,
                "master gain moved for {codec}"
            );
            set_queue_loudness_preset(core_ptr, None);
        }
    }

    #[test]
    fn export_card_queue_button_enqueues_selected_codec() {
        // One fresh harness per format: switching formats changes the
        // card's row structure (bitrate row / queue caption), which a
        // single retained-layout harness cannot reconcile mid-test.
        for (format, codec, bitrate) in [
            (0u32, "WAV", None),
            (4, "FLAC", None),
            (6, "MP3", Some(320)),
            (7, "AAC", Some(256)),
        ] {
            let context = ame_ui::app::StateContext::default();
            let mut app = crate::ameui::create_app(&context, None, None);
            let core = app.core.clone().expect("headless core must initialize");
            app.show_genesis.set(false);
            app.workspace_screen.set("PROJECT".to_owned());
            app.export_format.set(format);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1240,
                    height: 1400,
                },
            )
            .unwrap();
            let button = harness
                .find_button("Queue mix")
                .expect("queue button must paint");
            assert!(
                harness.click_button(button).unwrap(),
                "queue button must engage for {codec}"
            );
            let snapshot: serde_json::Value =
                serde_json::from_str(&core.export_queue_snapshot_json()).unwrap();
            let jobs = snapshot["jobs"].as_array().unwrap();
            assert_eq!(jobs.len(), 1, "codec {codec}: {snapshot}");
            assert_eq!(jobs[0]["codec"], codec, "snapshot: {snapshot}");
            // Snapshot re-serializes the struct, so non-lossy jobs read
            // back bitrate 0 (the UI enqueues no bitrate field for them).
            let expected_bitrate = bitrate.unwrap_or(0);
            assert_eq!(
                jobs[0]["bitrate_kbps"], expected_bitrate,
                "job: {}",
                jobs[0]
            );
        }
    }

    #[test]
    fn export_dialog_buttons_report_while_another_file_dialog_is_open() {
        // The Separate stems button already refuses a second dialog
        // with a status line; the MusicXML, MIDI and Run queue
        // buttons in this card must do the same instead of returning
        // silently, and none of them may launch a dialog behind the
        // already-open one. One fresh harness per button: a click
        // rebuilds the retained layout.
        for (action_id, expected_status) in [
            (
                "export.musicxml",
                "MUSICXML EXPORT: ANOTHER FILE DIALOG IS OPEN",
            ),
            ("export.midi", "MIDI EXPORT: ANOTHER FILE DIALOG IS OPEN"),
            (
                "export.markers",
                "MARKERS EXPORT: ANOTHER FILE DIALOG IS OPEN",
            ),
            (
                "export.queue_run",
                "RUN EXPORT QUEUE: ANOTHER FILE DIALOG IS OPEN",
            ),
        ] {
            let context = ame_ui::app::StateContext::default();
            let mut app = crate::ameui::create_app(&context, None, None);
            app.show_genesis.set(false);
            app.workspace_screen.set("PROJECT".to_owned());
            // Run queue is disabled while the queue is empty.
            app.export_queue_count.set(1);
            app.status.set(String::new());
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1240,
                    height: 1400,
                },
            )
            .unwrap();
            harness.app().save_dialog_open.set(true);
            let _ = harness.refresh();
            let button = harness
                .find_button_by_action(action_id)
                .expect("export dialog button must paint");
            let _ = harness.click_button(button);
            assert_eq!(
                harness.app().status.get(),
                expected_status,
                "{action_id} must report the dialog conflict"
            );
            let slot_empty = match action_id {
                "export.musicxml" => harness.app().pending_musicxml.borrow().is_empty(),
                "export.midi" => harness.app().pending_midi.borrow().is_empty(),
                "export.markers" => harness.app().pending_marker_export.borrow().is_empty(),
                _ => harness.app().pending_export_queue.borrow().is_empty(),
            };
            assert!(
                slot_empty,
                "{action_id} must not launch a dialog behind the open one"
            );
        }
    }

    #[test]
    fn export_ranged_markers_writes_one_wav_per_range_and_skips_others() {
        let context = ame_ui::app::StateContext::default();
        let app = crate::ameui::create_app(&context, None, None);
        let core = app.core.clone().expect("headless core must initialize");
        assert!(core.apply_audio_config(48_000, 512));
        let track = core.add_audio_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 0.0));
        assert!(core.upsert_marker_with_end_beat(1, "Chorus", 0.5, "#646496", Some(1.5)));
        assert!(core.upsert_marker_with_end_beat(2, "サビ B", 2.0, "#646496", Some(3.0)));
        assert!(core.upsert_marker(3, "Point", 4.0, "#646496"));
        let dir = std::env::temp_dir().join(format!(
            "hirari-marker-export-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let written =
            export_ranged_markers_to_directory(&core, &dir).expect("ranged markers must export");
        assert_eq!(written, 2);
        let mut wavs: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("wav"))
            .collect();
        wavs.sort();
        assert_eq!(wavs.len(), 2, "one WAV per ranged marker: {wavs:?}");
        assert!(wavs.iter().all(|path| {
            std::fs::metadata(path).is_ok_and(|meta| meta.len() > 44)
                && core.validate_render_output(path.to_str().unwrap(), false)
        }));
        // A second batch must not overwrite the first: names gain _2.
        let written_again = export_ranged_markers_to_directory(&core, &dir)
            .expect("second export must suffix collisions");
        assert_eq!(written_again, 2);
        let count = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("wav"))
            .count();
        assert_eq!(count, 4, "collision suffix must keep both batches");
        // Only point markers left => explicit refusal.
        assert_eq!(core.clear_markers(), 3);
        assert_eq!(
            export_ranged_markers_to_directory(&core, &dir),
            Err("No ranged markers to export".to_owned())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
