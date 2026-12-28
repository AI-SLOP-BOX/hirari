(|| {

        let deactivate_button = ButtonView::new(deactivate_label)
            .content(ame_kit::button_glyph(icons::centered_button_icon("power", 28, 26)))
            .action_id(format!("inspector.deactivate.{deactivate_track}"))
            .tooltip(if deactivated {
                "Activate track · resume live processing (data and settings kept)"
            } else {
                "Deactivate track · silence it and stop its DSP/plugins, keep data and settings"
            })
            .disabled(self.core.is_none())
            .small()
            .on_press(move |_| {
                let Some(core) = &deactivate_core else { return };
                let report = deactivate_feedback.clone();
                // Read the live flag at press time so a second press
                // without an intervening rebuild still toggles back.
                let next = !core
                    .track_deactivated(deactivate_track)
                    .unwrap_or(deactivated);
                let report_failure = report.clone();
                if engine_checked(
                    diagnostic_ok(
                        &core.set_track_deactivated_diagnostic_json(deactivate_track, next),
                    ),
                    "Track deactivation",
                    move |msg| report_failure.set(Some(msg)),
                ) {
                    report.set(Some(
                        if next {
                            "TRACK DEACTIVATED"
                        } else {
                            "TRACK ACTIVATED"
                        }
                        .to_owned(),
                    ));
                }
            });
        let deactivate_button = if deactivated {
            deactivate_button.primary()
        } else {
            deactivate_button.ghost()
        };
        // 52px wide beside the 52px Freeze button, for the same
        // min-content reason Freeze documents at its own frame.
        let deactivate_control = View::from(deactivate_button).frame(Some(52), Some(28));
        // Track-name field in the header, prefilled with the selected
        // track's name. Like the piano lyric field, change + submit
        // share the text buffer so Enter commits the typed value —
        // here the rebuild-surviving side table above instead of a
        // per-describe Rc, since poll rebuilds land between
        // keystrokes and Enter. The arrange header's Rename menu item
        // selects this track (there is no per-field focus API
        // in-tree to grab it with).
        let rename_locked = self.arrange_locked.get();
        let rename_core = self.core.clone();
        let rename_tracks = self.tracks.clone();
        let rename_feedback = self.transport_feedback.clone();
        let rename_track = track.id;
        let rename_committed = track.name.clone();
        let rename_initial = track_name_field_text(rename_track, &rename_committed);
        let change_track = rename_track;
        let change_committed = rename_committed.clone();
        let submit_track = rename_track;
        let submit_committed = rename_committed.clone();
        let name_field = TextFieldView::new(rename_initial, "track name (Enter to apply)")
            .change_action_id(format!("inspector.track_name.{rename_track}"))
            .submit_action_id(format!("inspector.track_name.{rename_track}"))
            .disabled(self.core.is_none() || rename_locked)
            .on_change(move |value| {
                set_track_name_field_text(change_track, &change_committed, value);
            })
            .on_submit(move || {
                let text = track_name_field_text(submit_track, &submit_committed);
                if commit_track_rename(
                    &rename_core,
                    &rename_tracks,
                    &rename_feedback,
                    submit_track,
                    &text,
                ) {
                    clear_track_name_field_text(submit_track, &submit_committed);
                }
            });
        // Hide/show toggle beside the name: the reachable unhide path
        // once the track's arrange lane is filtered out (the mixer
        // keeps the strip, and this header follows the selection).
        let hide_core = self.core.clone();
        let hide_tracks = self.tracks.clone();
        let hide_feedback = self.transport_feedback.clone();
        let hide_track = track.id;
        let hide_next = !track.hidden;
        let hide_button = ButtonView::new(if track.hidden {
            "Show track"
        } else {
            "Hide track"
        })
        .small()
        .action_id(format!("inspector.track_hide.{hide_track}"))
        .tooltip(if track.hidden {
            "Show this track in the arrangement lanes"
        } else {
            "Hide this track from the arrangement lanes and the mixer (SHOW HIDDEN brings it back)"
        })
        .disabled(self.core.is_none() || rename_locked)
        .on_press(move |_| {
            commit_track_hidden(
                &hide_core,
                &hide_tracks,
                &hide_feedback,
                hide_track,
                hide_next,
            );
        });
        let hide_button = if track.hidden {
            hide_button.primary()
        } else {
            hide_button.ghost()
        };
        // Track-name row keeps the full remaining width: the three
        // track-action buttons (hide / freeze / deactivate) live in a
        // wrapping row below so the narrow inspector never crushes the
        // name field to zero width.
        let name_row = row(vec![
            tinted_icon(track_glyph, track.color),
            View::from(name_field).grow(1),
        ])
        .frame(Some(width), Some(36));
        let mut heading_controls = vec![View::from(hide_button)];
        heading_controls.extend(freeze_control);
        heading_controls.push(deactivate_control);
        let track_controls = View::Wrap {
            item_spacing: 4,
            line_spacing: 4,
            children: heading_controls,
        };
        let content = View::Stack {
            axis: ame_ui::view::StackAxis::Vertical,
            spacing: 4,
            children: vec![
                name_row,
                track_controls,
                tabs,
                input_output,
                monitor,
                chord_follow,
                faders,
                sends,
                effects,
                render_row,
            ],
        };
        View::ScrollView {
            height: height.saturating_sub(14).max(220),
            follow_bottom: false,
            scroll_to: None,
            children: vec![content],
        }
        .scrollbar(ame_ui::view::ScrollbarVisibility::Always)
    
})()
