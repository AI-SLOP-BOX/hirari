

    /// A paste refused because another edit owns the undo transaction
    /// (`track_strip_paste_transaction_unavailable`, refused before
    /// mutation) must not read as a plain kind-mismatch skip: the
    /// feedback carries the core transaction message in addition to
    /// the skipped instrument target.
    #[test]
    fn strip_paste_transaction_unavailable_surfaces_core_message_beside_skip() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let source = core.add_audio_track();
                assert_ne!(source, 0);
                assert!(core.set_track_name(source, "Source Vox"));
                assert!(core.add_plugin(source, 1), "compressor must add");
                let target = core.add_audio_track();
                assert_ne!(target, 0);
                assert!(core.set_track_name(target, "Target Vox"));
                let instrument = core.add_instrument_track();
                assert_ne!(instrument, 0);
                assert!(core.set_track_name(instrument, "Keys Inst"));

                assert!(copy_strip_settings(
                    &core,
                    source,
                    &app.strip_settings_clipboard,
                    &app.status,
                    &app.transport_feedback,
                ));

                // Another edit owns the undo transaction: the core
                // refuses the paste before mutating any target.
                core.begin_undo_transaction("Outer Edit");
                let pasted = paste_strip_settings(
                    &core,
                    &app.strip_settings_clipboard,
                    &[target, instrument],
                    false,
                    &app.tracks,
                    &app.status,
                    &app.transport_feedback,
                );
                assert!(
                    core.abort_undo_transaction(),
                    "outer transaction must abort"
                );

                assert!(!pasted);
                assert_eq!(app.status.get(), "STRIP PASTE FAILED");
                let feedback = app.transport_feedback.get();
                assert!(
                    feedback.as_deref().is_some_and(|message| message
                        .contains("an undo transaction is already active; nothing was applied")),
                    "the core transaction message must not be masked by the skip: {feedback:?}"
                );
                assert!(
                    feedback.as_deref().is_some_and(|message| {
                        message.contains("Keys Inst refused: kind mismatch")
                    }),
                    "the skipped target must still be named: {feedback:?}"
                );
                assert!(
                    document_plugin_types(&core, target).is_empty(),
                    "the refused paste must leave the audio target untouched"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// A mid-paste abort failure (`rolled_back == false`): the core
    /// reports an empty applied list even though mutations may be
    /// partially applied in the engine. The feedback must carry the
    /// core's partial-application message beside the skip, and the
    /// arrangement mirror must be re-read so those partial mutations
    /// are not stale-hidden.
    #[test]
    fn strip_paste_abort_failed_surfaces_partial_wording_and_refreshes_mirror() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let source = core.add_audio_track();
                assert_ne!(source, 0);
                assert!(core.set_track_name(source, "Source Vox"));
                let target = core.add_audio_track();
                assert_ne!(target, 0);
                assert!(core.set_track_name(target, "Target Vox"));
                let instrument = core.add_instrument_track();
                assert_ne!(instrument, 0);
                assert!(core.set_track_name(instrument, "Keys Inst"));

                // Stale mirror taken before the simulated partial
                // mutation lands in the core.
                app.tracks.set(HirariAmeApp::read_arrange_tracks(&core));
                assert!(core.set_track_name(target, "Partially Pasted"));
                assert!(core.add_plugin(target, 1), "compressor must add");

                let response = format!(
                    "{{\"ok\":false,\"code\":\"track_strip_paste_failed\",\
                     \"failed_track_id\":{target},\"applied\":[],\
                     \"skipped\":[{{\"track_id\":{instrument},\"track_name\":\"Keys Inst\",\
                     \"code\":\"track_preset_kind_mismatch\",\"preset_kind\":\"Audio\",\
                     \"track_kind\":\"Instrument\"}}],\"rolled_back\":false,\
                     \"message\":\"a paste step was refused and the paste undo transaction \
                     could not be aborted; mutations may be partially applied without \
                     undo grouping\"}}"
                );
                let pasted = apply_strip_paste_response(
                    &core,
                    "Source Vox",
                    &response,
                    &app.tracks,
                    &app.status,
                    &app.transport_feedback,
                );

                assert!(!pasted);
                assert_eq!(app.status.get(), "STRIP PASTE FAILED");
                let feedback = app.transport_feedback.get();
                assert!(
                    feedback.as_deref().is_some_and(|message| message
                        .contains("mutations may be partially applied without undo grouping")),
                    "the partial-application wording must surface: {feedback:?}"
                );
                assert!(
                    feedback.as_deref().is_some_and(|message| {
                        message.contains("Keys Inst refused: kind mismatch")
                    }),
                    "the skipped target must still be named: {feedback:?}"
                );

                // Mirror refreshed from the core despite the failure:
                // the partially applied rename is now painted.
                let mirrored = app.tracks.get();
                let mirrored_target = mirrored
                    .iter()
                    .find(|track| track.id == target)
                    .expect("target must be in the refreshed mirror");
                assert_eq!(
                    mirrored_target.name, "Partially Pasted",
                    "rolled_back=false must refresh the arrangement mirror"
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
