//! Opt-in visual audit: renders the shell headlessly to a PNG so GUI
//! regressions can be inspected without a window. Inert unless
//! `HIRARI_SHOT` is set (path of the output PNG). Optional:
//! `HIRARI_SHOT_CLICK` — comma-separated button labels to press before
//! rendering (each click pumps the poll cadence via framework ticks);
//! `HIRARI_SHOT_CLICK2` — same, after the first batch;
//! `HIRARI_SHOT_BOUNDS` — print measured text/button bounds;
//! `HIRARI_SHOT_DUMP=<needle>` — dump tree node kinds matching a needle.
#[cfg(test)]
mod tests {
    use ame_ui::app::App as _;
    /// Batch 559/560: accessibility smoke over every
    /// workspace surface: every interactive node in the
    /// AccessKit tree must expose a non-empty accessible
    /// label. Covers sliders (tempo/stack/comp/openutau/
    /// synth macros) and the empty pad slots in
    /// history/versions/pool/plugin-manager/track-preset cards.
    #[test]
    fn all_surfaces_accessibility_smoke() {
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        app.show_genesis.set(false);
        // Batch 561: seed an audio region + MIDI notes so
        // data-dependent surfaces (inspector sliders, mixer
        // strips) actually paint during the audit.
        if let Some(core) = app.core.clone() {
            let dir =
                std::env::temp_dir().join(format!("hirari-a11y-smoke-{}", std::process::id()));
            std::fs::create_dir_all(&dir).ok();
            let wav = dir.join("seed.wav");
            let samples: Vec<f32> = (0..48_000)
                .flat_map(|i| {
                    let v = (0.25
                        * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / 48_000.0).sin())
                        as f32;
                    [v, v]
                })
                .collect();
            if hirari_core_bridge::export::write_wav_pcm16(&wav, &samples, 48_000, 2).is_ok() {
                let audio = core.add_audio_track();
                core.add_region(audio, wav.to_string_lossy().as_ref(), 0.0);
            }
            let midi = core.add_midi_track();
            for beat in 0..16 {
                let s = core.beats_to_samples(f64::from(beat));
                core.set_midi_note(
                    midi,
                    60 + (beat % 8) as u8,
                    90,
                    s,
                    core.beats_to_samples(f64::from(beat) + 0.9) - s,
                );
            }
            app.piano_track.set(midi);
            app.refresh_arrange_state(&core);
        }
        let mut harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1600,
                height: 1400,
            },
        )
        .expect("harness must build");
        for screen in ["ARRANGE", "MIXER", "MIDI", "AUDIO", "PLUGINS", "PROJECT"] {
            // Batch 562: MIXER paints its strip widgets only
            // with native controls on; audit that state too.
            if screen == "MIXER" {
                harness.app_mut().show_native_mixer_controls.set(true);
            }
            harness.app_mut().workspace_screen.set(screen.to_owned());
            harness.refresh().expect("surface refresh must succeed");
            let _ = harness.advance_time_by(std::time::Duration::from_millis(120));
            let report = harness.audit_accessibility();
            eprintln!(
                "a11y-smoke {screen}: total={} interactive={} unlabeled={}",
                report.total_nodes, report.interactive_nodes, report.unlabeled_interactive_count
            );
            assert_eq!(
                report.unlabeled_interactive_count, 0,
                "{screen} surface must have no unlabeled interactive controls (roles: {:?})",
                report.unlabeled_roles
            );
        }
        let _ = std::fs::remove_dir_all(
            std::env::temp_dir().join(format!("hirari-a11y-smoke-{}", std::process::id())),
        );
    }

    #[test]
    fn render_midi_workspace_png_when_requested() {
        let Ok(output) = std::env::var("HIRARI_MIDI_SHOT") else {
            return;
        };
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                let _config_env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("midi-shot");
                let context = ame_ui::app::StateContext::default();
                let mut app = crate::ameui::create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                assert!(core.apply_audio_config(48_000, 512));
                let track = core.add_midi_track();
                assert_ne!(track, 0);
                for (pitch, velocity, beat, length) in [
                    (60u8, 96u8, 0.0f64, 0.5f64),
                    (64, 110, 0.5, 0.5),
                    (67, 88, 1.0, 0.75),
                    (72, 120, 1.5, 0.25),
                    (60, 80, 2.0, 1.0),
                ] {
                    let start = core.beats_to_samples(beat);
                    let end = core.beats_to_samples(beat + length);
                    core.set_midi_note(track, pitch, velocity, start, end - start);
                }
                assert!(core.push_midi_monitor_event(1_000, 0x90, 60, 100));
                assert!(core.push_midi_monitor_event(1_100, 0xb0, 1, 64));
                assert!(core.push_midi_monitor_event(1_200, 0x80, 60, 0));
                app.show_genesis.set(false);
                app.workspace_screen.set("MIDI".to_owned());
                app.screen_fade_from.set("MIDI".to_owned());
                app.screen_fade.set(1.0);
                let advanced = std::env::var("HIRARI_MIDI_SHOT_ADVANCED").is_ok();
                crate::ameui::shell::draw_piano::set_piano_tools_panel_accordion(advanced);
                if let Ok(section) = std::env::var("HIRARI_MIDI_SHOT_TOOLS_SECTION") {
                    if let Ok(index) = section.trim().parse::<usize>() {
                        crate::ameui::shell::draw_piano::set_piano_tools_section(index);
                    }
                }
                app.show_midi.set(true);
                app.show_midi_modifiers.set(true);
                if std::env::var("HIRARI_MIDI_SHOT_SHOW_CHORDS").is_ok() {
                    app.show_midi.set(false);
                    app.show_midi_modifiers.set(false);
                    app.show_chord_pads.set(true);
                }
                if std::env::var("HIRARI_MIDI_SHOT_SHOW_MODIFIERS").is_ok() {
                    app.show_midi.set(false);
                    app.show_midi_modifiers.set(true);
                }
                if std::env::var("HIRARI_MIDI_SHOT_STEP_INPUT").is_ok() {
                    crate::ameui::shell::draw_piano::set_piano_step_input(true);
                }
                if std::env::var("HIRARI_MIDI_SHOT_SHOW_NOTATION").is_ok() {
                    app.show_midi.set(false);
                    app.show_midi_modifiers.set(false);
                    app.show_notation.set(true);
                }
                app.piano_track.set(track);
                app.arrange_snap_division.set(4.0);
                app.refresh_arrange_state(&core);
                app.selected_note.set(Some(1));
                app.selected_notes.set(vec![2, 3]);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        height: 1400,
                    },
                )
                .expect("midi shot harness must build");
                let _ = harness.advance_time_by(std::time::Duration::from_millis(120));
                harness
                    .render_frame_png(std::path::Path::new(&output))
                    .expect("midi shot render must succeed");
                crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
            })
            .expect("spawn midi shot")
            .join()
            .expect("midi shot thread must not panic");
    }

    #[test]
    fn render_shell_png_when_requested() {
        if std::env::var("HIRARI_SHOT").is_err() {
            return;
        }
        let child = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(run_audit)
            .expect("spawn audit thread");
        child.join().expect("audit thread must not panic");
    }

    /// Pumps one poll cadence exactly like the framework tick delivery
    /// (`on_event(Tick)` then `on_tick()`, #104); `on_tick` does the poll.
    fn pump_tick(app: &mut crate::ameui::HirariAmeApp) {
        app.on_event(&ame_ui::event::AmeEvent::Tick);
        app.on_tick();
    }

    fn run_audit() {
        let _config_env = crate::ui_shared::preferences::IsolatedConfigEnv::enter("visual-audit");
        let dir = std::env::temp_dir().join(format!("hirari-shot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("HIRARI_LOG_DIR", dir.join("logs"));
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        if std::env::var_os("HIRARI_PREVIEW_TEMPLATE").is_some() {
            assert!(
                !app.show_genesis.get(),
                "could not load the requested preview project"
            );
            let core = app.core.clone().expect("preview engine");
            let expected = app
                .tracks
                .get()
                .iter()
                .flat_map(|track| &track.clips)
                .filter(|clip| !clip.midi && clip.id > 0)
                .count();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while app.clip_peaks.get().len() + app.failed_waveforms.len() < expected
                && std::time::Instant::now() < deadline
            {
                app.poll_waveforms(&core);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            println!(
                "Preview waveforms: {} of {expected}",
                app.clip_peaks.get().len()
            );
        }
        let dimension = |key, fallback| {
            std::env::var(key)
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(fallback)
        };
        let viewport = ame_ui::app::Viewport {
            width: dimension("HIRARI_SHOT_WIDTH", 1240),
            height: dimension("HIRARI_SHOT_HEIGHT", 806),
        };
        let mut harness =
            ame_ui::testing::UiTestHarness::new(app, viewport).expect("harness must build");
        harness
            .set_full_bleed(true)
            .expect("harness must accept full bleed");
        harness
            .resize(viewport)
            .expect("harness must accept the audit viewport");
        // Keep the app's own viewport-height state in step with the audit
        // viewport so tall (e.g. 1600x1400) captures fill the frame.
        harness.app_mut().viewport_height.set(viewport.height);
        if std::env::var("HIRARI_SHOT_AUDIO_CLIP").is_ok() {
            let dir = std::env::temp_dir().join(format!("hirari-shot-audio-{}", std::process::id()));
            std::fs::create_dir_all(&dir).ok();
            let wav = dir.join("clip.wav");
            let samples: Vec<f32> = (0..24_000)
                .flat_map(|i| {
                    let v = (0.25
                        * (2.0 * std::f64::consts::PI * 220.0 * i as f64 / 48_000.0).sin())
                        as f32;
                    [v, v]
                })
                .collect();
            if hirari_core_bridge::export::write_wav_pcm16(&wav, &samples, 48_000, 2).is_ok() {
                let app = harness.app_mut();
                if let Some(core) = app.core.clone() {
                    let track = core.add_audio_track();
                    assert_ne!(track, 0, "audio track for clip shot");
                    assert!(core.add_region(track, &wav.to_string_lossy(), 0.0));
                    for _ in 0..10 {
                        pump_tick(app);
                    }
                    app.refresh_arrange_state(&core);
                    if let Some((tid, cid)) = app
                        .tracks
                        .get()
                        .iter()
                        .find_map(|item| {
                            item.clips
                                .first()
                                .filter(|clip| clip.id > 0)
                                .map(|clip| (item.id, clip.id))
                        })
                    {
                        assert!(core.upsert_region_processing_step(
                            tid,
                            cid as u32,
                            1,
                            "gain",
                            -6.0,
                            true,
                        ));
                        app.selected_clip.set(Some((tid, cid)));
                        let deadline = std::time::Instant::now()
                            + std::time::Duration::from_secs(5);
                        while app.clip_peaks.get().is_empty()
                            && std::time::Instant::now() < deadline
                        {
                            app.poll_waveforms(&core);
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        app.workspace_screen.set("AUDIO".to_owned());
                    }
                }
            }
        }
        let _ = harness.refresh();
        let out = std::env::var("HIRARI_SHOT").unwrap_or_else(|_| "/tmp/hirari-shot.png".into());
        // Optional cycle-brace probe: paint a requested loop range without
        // inventing an engine, so the brace can be audited in isolation.
        if let Ok(cycle) = std::env::var("HIRARI_SHOT_CYCLE") {
            let (start, end) = cycle
                .split_once(':')
                .map(|(a, b)| (a.trim(), b.trim()))
                .unwrap_or(("", ""));
            if let (Ok(start), Ok(end)) = (start.parse::<f32>(), end.parse::<f32>()) {
                // Set the cycle range in the engine, then let the poll cadence
                // mirror it into the UI states — the truthful end-to-end path
                // (engine set_cycle_range -> refresh -> TimelineView brace).
                let app = harness.app_mut();
                if let Some(core) = app.core.clone() {
                    let start_sample = core.beats_to_samples(f64::from(start));
                    let end_sample = core.beats_to_samples(f64::from(end));
                    assert!(
                        core.set_cycle_range(start_sample, end_sample, true),
                        "engine accepted the probe cycle range"
                    );
                    for _ in 0..5 {
                        pump_tick(app);
                    }
                }
                // refresh() rebuilds the tree, so the TimelineView spec
                // picks up the mirrored cycle states.
                harness.refresh().expect("harness must rebuild");
                let _ = harness.advance_time_by(std::time::Duration::from_millis(120));
            }
        }
        // Optional lock probe: seals the arrange's first audio region in
        // the engine, verifies the sealed move is refused, then pumps so
        // the paint mirrors the real engine state.
        if std::env::var("HIRARI_SHOT_LOCK").as_deref() == Ok("1") {
            for _ in 0..30 {
                let app = harness.app_mut();
                pump_tick(app);
            }
            let Some((track_id, clip_id)) = (|| {
                let app = harness.app_mut();
                app.tracks.get().first().and_then(|t| {
                    t.clips
                        .iter()
                        .find_map(|c| (c.id > 0).then_some((t.id, c.id)))
                })
            })() else {
                return;
            };
            {
                let app = harness.app_mut();
                let Some(core) = app.core.clone() else { return };
                assert!(
                    core.set_region_locked(track_id, clip_id as u32, true),
                    "the engine must accept the lock"
                );
                assert!(
                    !core.set_region_trim(track_id, clip_id as u32, 0.05, 1.0),
                    "a locked clip must refuse the trim"
                );
            }
            for _ in 0..10 {
                let app = harness.app_mut();
                pump_tick(app);
            }
        }
        // Optional slip probe: fronts an Alt-drag slip on the first audio
        // clip (trim to half first so the source has headroom), runs the
        // engine through the commit path, and asserts the clip's source
        // window moved while the timeline footprint did not.
        if std::env::var("HIRARI_SHOT_SLIP").as_deref() == Ok("1") {
            for _ in 0..10 {
                let app = harness.app_mut();
                pump_tick(app);
            }
            let Some((track_id, clip_id, old_start, old_length)) = (|| {
                let app = harness.app_mut();
                app.tracks.get().first().and_then(|t| {
                    t.clips.iter().find_map(|c| {
                        (!c.midi && c.id > 0).then_some((t.id, c.id, c.start_beat, c.length_beats))
                    })
                })
            })() else {
                return;
            };
            {
                let app = harness.app_mut();
                let Some(core) = app.core.clone() else { return };
                assert!(
                    core.set_region_trim(track_id, clip_id as u32, 0.0, 0.5),
                    "the engine must accept the trim"
                );
            }
            for _ in 0..10 {
                let app = harness.app_mut();
                pump_tick(app);
            }
            {
                // Phase 1 of the audit (start sample bundle) — set aside.
                let app = harness.app_mut();
                app.slip_clip = Some((track_id, clip_id));
                app.slip_down_x = 0.0;
                // Slip right by eight beats; committer translates through
                // the engine's own tempo map.
                app.slip_delta_beats = 8.0;
                app.commit_clip_slip();
            }
            for _ in 0..30 {
                let app = harness.app_mut();
                pump_tick(app);
            }
            {
                let app = harness.app_mut();
                let tracks = app.tracks.get();
                let clip = tracks
                    .iter()
                    .find(|t| t.id == track_id)
                    .and_then(|t| t.clips.iter().find(|c| c.id == clip_id))
                    .expect("slipped clip stays in the model");
                assert_eq!(
                    clip.start_beat, old_start,
                    "slip never moves the timeline footprint"
                );
                assert_eq!(
                    clip.length_beats, old_length,
                    "slip never changes the clip length"
                );
                assert!(
                    clip.trim_start > 0.005,
                    "the source window must shift right (trim_start > 0)"
                );
            }
        }
        if let Ok(clicks) = std::env::var("HIRARI_SHOT_CLICK") {
            for label in clicks.split(',') {
                let id = harness
                    .find_button(label)
                    .unwrap_or_else(|| panic!("button {label} not found"));
                let clicked = harness.click_button(id).expect("click");
                assert!(clicked, "button {label} must be clickable");
                // Let the poll tick run so template creation and layout apply.
                let _ = harness.advance_time_by(std::time::Duration::from_millis(120));
                // Pump the poll cadence exactly like the framework tick does,
                // so async flows (template creation) reach their settle state.
                for _ in 0..30 {
                    pump_tick(harness.app_mut());
                }
            }
        }
        // Optional direct workspace capture: HIRARI_SHOT_SCREEN=ARRANGE
        // (or MIDI, MIXER, AUDIO, MASTER, PROJECT, PLUGINS) lands on that
        // page with the screen-fade finished so GUI audits see the
        // settled layout instead of a mid-transition frame.
        if let Ok(screen) = std::env::var("HIRARI_SHOT_SCREEN") {
            let screen = screen.trim().to_ascii_uppercase();
            {
                let app = harness.app_mut();
                app.show_genesis.set(false);
                app.workspace_screen.set(screen.clone());
                app.select_midi_track_for_midi_workspace();
                app.screen_fade_from.set(screen);
                app.screen_fade.set(1.0);
            }
            harness.refresh().expect("screen capture refresh");
            let _ = harness.advance_time_by(std::time::Duration::from_millis(200));
        }
        if let Ok(clicks) = std::env::var("HIRARI_SHOT_CLICK_AFTER") {
            for label in clicks.split(',') {
                if let Some(id) = harness.find_button(label) {
                    let _ = harness.click_button(id);
                    let _ = harness.advance_time_by(std::time::Duration::from_millis(120));
                    for _ in 0..10 {
                        pump_tick(harness.app_mut());
                    }
                }
            }
        }
        harness
            .render_frame_png(std::path::Path::new(&out))
            .expect("render must succeed");
        if std::env::var("HIRARI_SHOT_BOUNDS").as_deref() == Ok("all") {
            let tree = harness.tree();
            fn walk_all(
                node: &ame_ui::view::ViewNode,
                harness: &ame_ui::testing::UiTestHarness<crate::ameui::HirariAmeApp>,
                out: &mut Vec<String>,
            ) {
                let kind = format!("{:?}", node.kind)
                    .split(['(', '{'])
                    .next()
                    .unwrap_or("?")
                    .to_string();
                let metric = if let Some(m) = harness.layout_metrics(node.id) {
                    format!(
                        "@ ({:.0},{:.0}) {:.0}x{:.0}",
                        m.bounds[0], m.bounds[1], m.bounds[2], m.bounds[3]
                    )
                } else {
                    "@ unsized".to_string()
                };
                out.push(format!("{kind} {metric}"));
                for child in &node.children {
                    walk_all(child, harness, out);
                }
            }
            let mut lines = Vec::new();
            walk_all(&tree.root, &harness, &mut lines);
            for line in lines.iter().take(6000) {
                println!("ABS {line}");
            }
        }
        if std::env::var("HIRARI_SHOT_BOUNDS").is_ok() {
            let tree = harness.tree();
            fn walk<'a>(
                node: &'a ame_ui::view::ViewNode,
                out: &mut Vec<(String, ame_ui::view::ViewId, String)>,
            ) {
                let label = match &node.kind {
                    ame_ui::view::ViewKind::Text(text) => Some(text.clone()),
                    ame_ui::view::ViewKind::TextSized { text, .. } => Some(format!("[ts]{text}")),
                    ame_ui::view::ViewKind::Caption(text) => Some(format!("[cap]{text}")),
                    ame_ui::view::ViewKind::Title(text) => Some(format!("[title]{text}")),
                    ame_ui::view::ViewKind::Button { label, .. } => Some(format!("[btn]{label}")),
                    _ => None,
                };
                if let Some(label) = label {
                    out.push((label, node.id, String::new()));
                }
                for child in &node.children {
                    walk(child, out);
                }
            }
            let mut found = Vec::new();
            walk(&tree.root, &mut found);
            if std::env::var("HIRARI_SHOT_DUMP").is_ok() {
                fn dump(node: &ame_ui::view::ViewNode, depth: usize, out: &mut Vec<String>) {
                    let kind = match &node.kind {
                        ame_ui::view::ViewKind::Text(t) => format!("Text({t:?})"),
                        ame_ui::view::ViewKind::Caption(t) => format!("Caption({t:?})"),
                        ame_ui::view::ViewKind::Button { label, .. } => {
                            format!("Button({label:?})")
                        }
                        other => format!("{other:?}")
                            .split('(')
                            .next()
                            .unwrap_or("?")
                            .to_string(),
                    };
                    out.push(format!("{}{}", "  ".repeat(depth), kind));
                    if out.len() < 4000 {
                        for child in &node.children {
                            dump(child, depth + 1, out);
                        }
                    }
                }
                let mut dump_out = Vec::new();
                dump(&tree.root, 0, &mut dump_out);
                let needle = std::env::var("HIRARI_SHOT_DUMP").unwrap_or_default();
                for line in &dump_out {
                    if needle == "all" || line.contains(&needle) {
                        println!("DUMP {line}");
                    }
                }
            }
            for (label, id, _) in found {
                let bounds = harness.layout_bounds(id);
                println!("BOUNDS {label:?} id={:?} bounds={bounds:?}", id.0);
            }
        }
        if let Ok(extra) = std::env::var("HIRARI_SHOT_CLICK2") {
            for label in extra.split(',') {
                if let Some(id) = harness.find_button(label) {
                    let _ = harness.click_button(id);
                    for _ in 0..10 {
                        pump_tick(harness.app_mut());
                    }
                }
            }
        }
        harness
            .render_frame_png(std::path::Path::new(&out))
            .expect("render must succeed");
        println!("TRACKS {}", harness.app().audit_track_count());
        println!("rendered {out}");
    }
}
