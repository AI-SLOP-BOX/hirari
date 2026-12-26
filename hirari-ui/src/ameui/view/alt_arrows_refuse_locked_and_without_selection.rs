

    #[test]
    fn alt_arrows_refuse_locked_and_without_selection() {
        let (mut app, core, _track) = app_with_notes(&[60]);
        app.arrange_snap_division.set(16.0);
        app.selected_note.set(Some(note_index(&app, 60)));

        app.arrange_locked.set(true);
        assert!(press(&mut app, "Named(Right)", alt()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_length(&core, 60, 0.5);

        app.arrange_locked.set(false);
        app.selected_note.set(None);
        app.selected_notes.set(Vec::new());
        assert!(press(&mut app, "Named(Right)", alt()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No note selected")
        );
        assert_length(&core, 60, 0.5);

        // In the arrangement the same Alt+arrow press nudges the
        // selected clip via the shared binding: with nothing selected
        // it is handled and reports the missing clip (plain Left/Right
        // still move the playhead there).
        app.workspace_screen.set("ARRANGE".to_owned());
        app.transport_feedback.set(None);
        assert!(press(&mut app, "Named(Right)", alt()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No clip selected")
        );
        assert_length(&core, 60, 0.5);
    }

    #[test]
    fn escape_cancels_active_drag_state() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.tempo_drag = Some((4.0, 120.0));
        app.move_clip = Some((1, 2));
        app.move_delta_beats = 1.5;
        app.trim_clip = Some((1, 2));
        app.seeking = true;

        assert!(press(&mut app, "Named(Escape)", KeyModifiers::default()));
        assert!(app.tempo_drag.is_none());
        assert!(app.move_clip.is_none());
        assert_eq!(app.move_delta_beats, 0.0);
        assert!(app.trim_clip.is_none());
        assert!(!app.seeking);

        // Nothing left to cancel: Escape is unhandled again.
        assert!(!press(&mut app, "Named(Escape)", KeyModifiers::default()));
    }

    #[test]
    fn ctrl_d_duplicates_selected_audio_clip_after_itself() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 2.0));
        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);
        let audio = app
            .tracks
            .get()
            .iter()
            .flat_map(|item| item.clips.iter().map(|clip| (item.id, clip.id, clip.midi)))
            .find(|(_, _, midi)| !*midi)
            .expect("audio clip must be mirrored");
        app.selected_clip.set(Some((audio.0, audio.1)));

        assert!(press(&mut app, "d", ctrl()));
        let clips: Vec<(u32, i32)> = HirariAmeApp::read_arrange_tracks(&core)
            .iter()
            .flat_map(|item| item.clips.iter().map(|clip| (item.id, clip.id)))
            .filter(|(track_id, _)| *track_id == track)
            .collect();
        assert_eq!(clips.len(), 2, "duplicate must add one region");
        let selected = app.selected_clip.get().expect("duplicate selected");
        assert_ne!(selected.1, audio.1);
        assert!(clips.contains(&selected));
    }

    #[test]
    fn delete_in_auto_mode_removes_selected_automation_point() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        let native = vec![
            core.beats_to_samples(0.0) as f64,
            0.75,
            0.0,
            core.beats_to_samples(2.0) as f64,
            0.5,
            0.0,
        ];
        assert!(core.set_automation_data(track, 0, native));
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(0));
        app.refresh_arrange_state(&core);
        // refresh may reseat the point index semantics; re-arm it.
        app.auto_point.set(Some(0));
        let before = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .map(|item| item.volume_automation.len())
            .unwrap_or(0);
        assert_eq!(before, 2);

        assert!(press(&mut app, "Named(Delete)", KeyModifiers::default()));
        let after_track = HirariAmeApp::read_arrange_tracks(&core);
        let after = after_track
            .iter()
            .find(|item| item.id == track)
            .map(|item| item.volume_automation.len())
            .unwrap_or(0);
        assert_eq!(after, 1);
        assert_eq!(app.auto_point.get(), None);
    }

    #[test]
    fn delete_in_auto_mode_removes_group_selection_in_one_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        let mut native = Vec::new();
        for (beat, value, curve) in [
            (0.0, 0.75, 0.5),
            (2.0, 1.0, -0.25),
            (4.0, 1.25, 0.25),
            (6.0, 0.5, 0.0),
        ] {
            native.extend_from_slice(&[core.beats_to_samples(beat) as f64, value, curve]);
        }
        assert!(core.set_automation_data(track, 0, native));
        app.workspace_screen.set("ARRANGE".to_owned());
        app.auto_mode.set(true);
        app.auto_track.set(track);
        app.auto_lane.set(0);
        app.auto_point.set(Some(0));
        app.refresh_arrange_state(&core);
        // refresh may reseat the point index semantics; re-arm the
        // whole effective selection (primary + marquee extra).
        app.auto_point.set(Some(0));
        app.auto_points.set(vec![1]);
        let before = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .map(|item| item.volume_automation.len())
            .unwrap_or(0);
        assert_eq!(before, 4);

        assert!(press(&mut app, "Named(Delete)", KeyModifiers::default()));
        let after: Vec<crate::ui_shared::arrange_model::AutomationPoint> =
            HirariAmeApp::read_arrange_tracks(&core)
                .iter()
                .find(|item| item.id == track)
                .map(|item| item.volume_automation.clone())
                .unwrap_or_default();
        assert_eq!(after.len(), 2, "both selected points must be deleted");
        assert!((after[0].beat - 4.0).abs() < 0.01);
        assert!((after[0].value - 1.25).abs() < 0.001);
        assert!((after[1].beat - 6.0).abs() < 0.01);
        assert!((after[1].value - 0.5).abs() < 0.001);
        assert_eq!(app.auto_point.get(), None);
        assert!(
            app.auto_points.get().is_empty(),
            "extras must clear with the primary, not go stale"
        );
        assert_eq!(app.status.get(), "AUTOMATION POINT DELETED");

        // Both deletions undo in a single step.
        core.undo();
        let restored = HirariAmeApp::read_arrange_tracks(&core)
            .iter()
            .find(|item| item.id == track)
            .map(|item| item.volume_automation.len())
            .unwrap_or(0);
        assert_eq!(restored, 4, "one undo must restore the whole group");
    }

    #[test]
    fn piano_clipboard_copy_cut_then_paste_at_playhead() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 72]);
        let primary = note_index(&app, 64);
        let extra = note_index(&app, 72);
        app.selected_note.set(Some(primary));
        app.selected_notes.set(vec![extra]);

        // Ctrl+C snapshots relative beats (64@1 -> 0, 72@2 -> 1) and
        // leaves the engine untouched.
        assert!(press(&mut app, "c", ctrl()));
        assert_eq!(engine_pitches(&core), vec![60, 64, 72]);
        let clipboard = app.piano_notes_clipboard.get();
        assert_eq!(clipboard.len(), 2);
        assert_eq!(clipboard[0].pitch, 64);
        assert!((clipboard[0].start_beat - 0.0).abs() < 0.01);
        assert_eq!(clipboard[1].pitch, 72);
        assert!((clipboard[1].start_beat - 1.0).abs() < 0.01);

        // Ctrl+X copies again and deletes the selection.
        assert!(press(&mut app, "x", ctrl()));
        assert_eq!(engine_pitches(&core), vec![60]);
        assert_eq!(app.selected_note.get(), None);
        assert!(app.selected_notes.get().is_empty());

        // Ctrl+V pastes at the snapped playhead and selects the result.
        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "v", ctrl()));
        assert_eq!(engine_pitches(&core), vec![60, 64, 72]);
        let notes = app.piano_notes.get();
        let pasted: Vec<(u8, f32)> = app
            .selected_notes
            .get()
            .iter()
            .filter_map(|index| notes.get(*index))
            .map(|note| (note.pitch, note.start_beat))
            .collect();
        assert_eq!(pasted.len(), 2);
        assert_eq!(pasted[0].0, 64);
        assert!(
            (pasted[0].1 - 8.0).abs() < 0.01,
            "first pasted at {:?}",
            pasted[0]
        );
        assert_eq!(pasted[1].0, 72);
        assert!(
            (pasted[1].1 - 9.0).abs() < 0.01,
            "second pasted at {:?}",
            pasted[1]
        );
        assert_eq!(
            app.selected_note.get(),
            app.selected_notes.get().first().copied()
        );
    }

    #[test]
    fn piano_clipboard_empty_and_lock_guards() {
        let (mut app, core, _track) = app_with_notes(&[60, 64]);

        // Empty clipboard paste and copy with no selection refuse.
        assert!(press(&mut app, "v", ctrl()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Clipboard empty")
        );
        assert!(press(&mut app, "c", ctrl()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No note selected")
        );
        assert!(app.piano_notes_clipboard.get().is_empty());

        // Copy is read-only and works under the lock; cut and paste
        // are mutating and refuse without touching notes/clipboard.
        let index = note_index(&app, 60);
        app.selected_note.set(Some(index));
        app.arrange_locked.set(true);
        assert!(press(&mut app, "c", ctrl()));
        assert_eq!(app.piano_notes_clipboard.get().len(), 1);
        assert!(press(&mut app, "x", ctrl()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_eq!(engine_pitches(&core), vec![60, 64]);
        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "v", ctrl()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        assert_eq!(engine_pitches(&core), vec![60, 64]);
    }

    #[test]
    fn arrange_clipboard_copy_paste_audio_at_playhead() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 2.0));
        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);
        let audio = app
            .tracks
            .get()
            .iter()
            .flat_map(|item| item.clips.iter().map(|clip| (item.id, clip.id, clip.midi)))
            .find(|(_, _, midi)| !*midi)
            .expect("audio clip must be mirrored");
        app.selected_clip.set(Some((audio.0, audio.1)));

        // Empty clipboard refuses before any copy.
        assert!(press(&mut app, "v", ctrl()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Clipboard empty")
        );

        // Copy works under the lock; paste refuses while locked.
        app.arrange_locked.set(true);
        assert!(press(&mut app, "c", ctrl()));
        let snapshot = app.arrange_clip_clipboard.get().expect("clip copied");
        assert!(!snapshot.is_midi);
        assert_eq!(snapshot.track_id, audio.0);
        assert_eq!(snapshot.clip_id, audio.1);
        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "v", ctrl()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Arrange is locked")
        );
        app.arrange_locked.set(false);

        assert!(press(&mut app, "v", ctrl()));
        let clips: Vec<(i32, f32)> = HirariAmeApp::read_arrange_tracks(&core)
            .iter()
            .find(|item| item.id == track)
            .map(|item| {
                item.clips
                    .iter()
                    .filter(|clip| !clip.midi)
                    .map(|clip| (clip.id, clip.start_beat))
                    .collect()
            })
            .expect("track must be mirrored");
        assert_eq!(clips.len(), 2, "paste must add one region: {clips:?}");
        let selected = app.selected_clip.get().expect("pasted clip selected");
        assert_eq!(selected.0, track);
        assert_ne!(selected.1, audio.1);
        let pasted_start = clips
            .iter()
            .find(|(id, _)| *id == selected.1)
            .map(|(_, start)| *start)
            .expect("selected clip must exist");
        assert!(
            (pasted_start - 8.0).abs() < 0.05,
            "pasted at playhead, got {pasted_start}"
        );
    }

    #[test]
    fn arrange_clipboard_copy_paste_midi_at_playhead_and_refuses_in_place() {
        let (mut app, core, track) = app_with_notes(&[60]);
        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);
        let midi = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .and_then(|item| {
                item.clips
                    .iter()
                    .find(|clip| clip.midi)
                    .map(|clip| (clip.id, clip.midi_onsets))
            })
            .expect("midi clip must be mirrored");
        assert!(midi.1.is_some(), "standalone note group carries onsets");
        app.selected_clip.set(Some((track, midi.0)));
        app.selected_midi_onsets.set(midi.1);

        assert!(press(&mut app, "c", ctrl()));
        let snapshot = app.arrange_clip_clipboard.get().expect("clip copied");
        assert!(snapshot.is_midi);
        assert_eq!(snapshot.midi_onsets, midi.1);

        app.playhead_beats.set(8.0);
        assert!(press(&mut app, "v", ctrl()));
        assert_eq!(engine_pitches(&core), vec![60, 60]);
        let notes = app.piano_notes.get();
        let starts: Vec<f32> = notes.iter().map(|note| note.start_beat).collect();
        assert!(
            starts.iter().any(|start| (*start - 8.0).abs() < 0.01),
            "{starts:?}"
        );
        let selected = app.selected_clip.get().expect("pasted clip selected");
        assert_eq!(selected.0, track);
        let selected_start = app
            .tracks
            .get()
            .iter()
            .find(|item| item.id == track)
            .and_then(|item| {
                item.clips
                    .iter()
                    .find(|clip| clip.id == selected.1)
                    .map(|clip| clip.start_beat)
            })
            .expect("selected clip must exist");
        assert!(
            (selected_start - 8.0).abs() < 0.05,
            "pasted at playhead, got {selected_start}"
        );

        // Pasting back onto the source fails atomically: no new notes,
        // FAILED feedback (no compensating undo is needed).
        app.playhead_beats.set(0.0);
        assert!(press(&mut app, "v", ctrl()));
        assert_eq!(engine_pitches(&core), vec![60, 60]);
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("Paste clip FAILED")
        );
    }

    #[test]
    fn ctrl_d_duplicates_selected_notes_after_selection_in_one_undo() {
        let (mut app, core, _track) = app_with_notes(&[60, 64, 72]);
        app.arrange_snap_division.set(16.0);
        let primary = note_index(&app, 60);
        let extra = note_index(&app, 64);
        app.selected_note.set(Some(primary));
        app.selected_notes.set(vec![extra]);

        assert!(press(&mut app, "d", ctrl()));
        // Count doubles for the selection; the unselected note stays.
        assert_eq!(engine_pitches(&core), vec![60, 60, 64, 64, 72]);
        let notes = app.piano_notes.get();
        assert_eq!(notes.len(), 5);
        // Originals unchanged at their beats (0.5-long notes at 0, 1).
        assert!(
            notes
                .iter()
                .any(|note| note.pitch == 60 && (note.start_beat - 0.0).abs() < 0.01),
            "original 60 must stay at beat 0: {notes:?}"
        );
        assert!(
            notes
                .iter()
                .any(|note| note.pitch == 64 && (note.start_beat - 1.0).abs() < 0.01),
            "original 64 must stay at beat 1: {notes:?}"
        );
        // Copies land right after the selection span (end 1.5 snapped
        // at step 0.25) and become the selection.
        let selected: Vec<(u8, f32)> = app
            .selected_notes
            .get()
            .iter()
            .filter_map(|index| notes.get(*index))
            .map(|note| (note.pitch, note.start_beat))
            .collect();
        assert_eq!(selected.len(), 2, "copies must be selected: {selected:?}");
        assert_eq!(selected[0].0, 60);
        assert!(
            (selected[0].1 - 1.5).abs() < 0.01,
            "first copy: {:?}",
            selected[0]
        );
        assert_eq!(selected[1].0, 64);
        assert!(
            (selected[1].1 - 2.5).abs() < 0.01,
            "second copy: {:?}",
            selected[1]
        );
        assert_eq!(
            app.selected_note.get(),
            app.selected_notes.get().first().copied()
        );
        assert_eq!(app.status.get(), "2 NOTES DUPLICATED");

        // One undo restores the pre-duplicate notes.
        core.undo();
        assert_eq!(engine_pitches(&core), vec![60, 64, 72]);
    }

    #[test]
    fn arrange_ctrl_x_copies_then_deletes_clip_in_one_undo() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 2.0));
        app.workspace_screen.set("ARRANGE".to_owned());
        app.refresh_arrange_state(&core);
        let audio = app
            .tracks
            .get()
            .iter()
            .flat_map(|item| item.clips.iter().map(|clip| (item.id, clip.id, clip.midi)))
            .find(|(_, _, midi)| !*midi)
            .expect("audio clip must be mirrored");
        let audio_clips = |core: &HirariCore| {
            HirariAmeApp::read_arrange_tracks(core)
                .iter()
                .find(|item| item.id == track)
                .map(|item| item.clips.iter().filter(|clip| !clip.midi).count())
                .unwrap_or(0)
        };

        // Nothing selected: the copy's feedback idiom, no deletion.
        app.selected_clip.set(None);
        app.selected_clips.set(Vec::new());
        assert!(press(&mut app, "x", ctrl()));
        assert_eq!(
            app.transport_feedback.get().as_deref(),
            Some("No clip selected")
        );
        assert!(app.arrange_clip_clipboard.get().is_none());
        assert_eq!(audio_clips(&core), 1);

        app.selected_clip.set(Some((audio.0, audio.1)));
        assert!(press(&mut app, "x", ctrl()));
        let snapshot = app
            .arrange_clip_clipboard
            .get()
            .expect("clip copied by cut");
        assert!(!snapshot.is_midi);
        assert_eq!(snapshot.track_id, audio.0);
        assert_eq!(snapshot.clip_id, audio.1);
        assert_eq!(audio_clips(&core), 0, "cut must delete the clip");

        // One undo restores the clip (the delete's single entry; the
        // copy added none).
        core.undo();
        app.refresh_arrange_state(&core);
        assert_eq!(audio_clips(&core), 1, "one undo must restore the cut clip");
    }
