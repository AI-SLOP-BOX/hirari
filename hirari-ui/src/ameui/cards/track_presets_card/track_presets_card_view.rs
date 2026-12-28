

impl HirariAmeApp {
    pub(crate) fn track_presets_card_view(&self) -> View {
        // TRACK PRESETS card (PLUGINS page, trailing after the plugin
        // manager card): save the selected track's whole chain + strip
        // settings as a named preset file, and apply any saved preset
        // back onto the selected track. The preset list is a cheap
        // directory read in the core, re-read at paint like the
        // manager's missing/changed diagnostics; it is still gated to
        // the PLUGINS page because describe() builds every card on
        // every page and off-page views are discarded here anyway.
        let tracks = self.tracks.get();
        let selected_id = self.piano_track.get();
        let selected = tracks.iter().find(|track| track.id == selected_id);
        let selected_name = selected
            .map(|track| track.name.clone())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| format!("Track {selected_id}"));

        let presets: Option<Vec<TrackPresetRow>> = if self.workspace_screen.get() == "PLUGINS" {
            self.core
                .as_ref()
                .map(|core| parse_list_track_presets(&core.list_track_presets_json()))
                .unwrap_or(None)
        } else {
            self.core.as_ref().map(|_| Vec::new())
        };
        let preset_count = presets.as_ref().map_or(0, Vec::len);

        let mut rows: Vec<View> = Vec::new();
        rows.push(View::HStack(vec![
            icon("save"),
            View::Text("TRACK PRESETS".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold),
            View::Caption(format!("{preset_count} saved")),
        ]));
        rows.push(
            View::HStack(vec![
                View::Caption(format!("Selected: {selected_name}")),
                View::Spacer,
            ])
            .frame(None, Some(TRACK_PRESET_ROW_HEIGHT)),
        );

        // Name draft + SAVE: an empty draft saves under the selected
        // track's name (the core applies the same default).
        let draft_state = track_preset_name_draft();
        let submit_core = self.core.clone();
        let submit_status = self.status.clone();
        let submit_feedback = self.transport_feedback.clone();
        let submit_track_id = selected_id;
        let submit_track_name = selected_name.clone();
        let name_field = TextFieldView::new(draft_state, "track preset name")
            .change_action_id("track_presets.name.text")
            .submit_action_id("track_presets.save")
            .on_change(move |value| set_track_preset_name_draft(value))
            .on_submit(move || {
                if let Some(core) = &submit_core {
                    save_track_preset_from_draft(
                        core,
                        submit_track_id,
                        &submit_track_name,
                        &submit_status,
                        &submit_feedback,
                    );
                }
            });
        let save_core = self.core.clone();
        let save_status = self.status.clone();
        let save_feedback = self.transport_feedback.clone();
        let save_track_id = selected_id;
        let save_track_name = selected_name.clone();
        let save_button = ButtonView::new("SAVE CURRENT AS PRESET")
            .action_id("track_presets.save")
            .tooltip("Save the selected track's chain and strip settings as a preset")
            .secondary()
            .on_press(move |_| {
                if let Some(core) = &save_core {
                    save_track_preset_from_draft(
                        core,
                        save_track_id,
                        &save_track_name,
                        &save_status,
                        &save_feedback,
                    );
                }
            });
        rows.push(
            View::HStack(vec![View::from(name_field).grow(1), save_button.into()])
                .frame(None, Some(TRACK_PRESET_ROW_HEIGHT)),
        );

        rows.push(View::Caption("SAVED PRESETS".to_owned()));
        let preset_rows: &[TrackPresetRow] = presets.as_deref().unwrap_or(&[]);
        let (page_start, page_end) =
            track_presets_page_range(track_preset_page_start(), preset_rows.len());
        for slot in 0..TRACK_PRESET_VISIBLE_ROWS {
            match preset_rows.get(page_start + slot) {
                Some(entry) => {
                    let label = track_preset_row_label(entry);
                    let apply_core = self.core.clone();
                    let apply_tracks = self.tracks.clone();
                    let apply_status = self.status.clone();
                    let apply_feedback = self.transport_feedback.clone();
                    let apply_track_id = selected_id;
                    let apply_track_name = selected_name.clone();
                    let apply_path = entry.path.clone();
                    let apply_name = entry.name.clone();
                    let apply_button = ButtonView::new("APPLY")
                        .action_id(format!("track_presets.apply.{slot}"))
                        .tooltip(format!("Apply preset {} to {selected_name}", entry.name))
                        .secondary()
                        .on_press(move |_| {
                            let Some(core) = &apply_core else { return };
                            if apply_track_id == 0 {
                                apply_status.set("TRACK PRESET APPLY FAILED".to_owned());
                                apply_feedback.set(Some(
                                    "Apply track preset failed: no track selected".to_owned(),
                                ));
                                return;
                            }
                            // No client-side kind pre-filter: the core
                            // refuses a kind mismatch by code and the
                            // feedback line names it.
                            let response =
                                core.apply_track_preset_json(apply_track_id, &apply_path);
                            if diagnostic_ok(&response) {
                                apply_tracks.set(HirariAmeApp::read_arrange_tracks(core));
                                apply_status.set(format!(
                                    "TRACK PRESET APPLIED · {apply_name} → {apply_track_name}"
                                ));
                                apply_feedback.set(None);
                            } else {
                                let message = diagnostic_message(&response)
                                    .unwrap_or_else(|| "the engine refused the apply".to_owned());
                                apply_status.set("TRACK PRESET APPLY FAILED".to_owned());
                                apply_feedback.set(Some(format!(
                                    "Apply track preset {apply_name} failed: {message}"
                                )));
                            }
                        });
                    rows.push(
                        View::HStack(vec![
                            View::Caption(label),
                            View::Spacer,
                            apply_button.into(),
                        ])
                        .frame(None, Some(TRACK_PRESET_ROW_HEIGHT)),
                    );
                }
                None => {
                    // Same node kinds and height as a preset slot.
                    rows.push(
                        View::HStack(vec![
                            View::Caption(String::new()),
                            View::Spacer,
                            View::from(ButtonView::new("").ghost().disabled(true))
                                .with_accessibility_name("Empty track preset slot"),
                        ])
                        .frame(None, Some(TRACK_PRESET_ROW_HEIGHT)),
                    );
                }
            }
        }
        rows.push(View::Caption(track_presets_footer(
            &presets, page_start, page_end,
        )));

        // Page navigation over the fixed slots. The row always paints
        // (each button disabled at its end of the listing), so paging
        // changes only slot contents, never the node census. Paging is
        // view-only: it never touches the selection, so APPLY still
        // targets the selected track as before.
        let page_tooltip = if preset_rows.is_empty() {
            "No track presets".to_owned()
        } else {
            format!(
                "Showing track presets {}–{} of {} (in listed order)",
                page_start + 1,
                page_end,
                preset_rows.len()
            )
        };
        let previous_target = track_presets_previous_page_start(page_start, preset_rows.len());
        let previous_button = ButtonView::new("PREVIOUS PRESETS")
            .small()
            .secondary()
            .action_id("track_presets.previous")
            .tooltip(page_tooltip.clone())
            .disabled(previous_target.is_none())
            .on_press(move |_| {
                if let Some(target) = previous_target {
                    set_track_preset_page_start(target);
                }
            });
        let next_target = track_presets_next_page_start(page_start, preset_rows.len());
        let next_button = ButtonView::new("NEXT PRESETS")
            .small()
            .secondary()
            .action_id("track_presets.next")
            .tooltip(page_tooltip)
            .disabled(next_target.is_none())
            .on_press(move |_| {
                if let Some(target) = next_target {
                    set_track_preset_page_start(target);
                }
            });
        rows.push(View::HStack(vec![
            previous_button.into(),
            next_button.into(),
        ]));

        View::Card(vec![View::VStack(rows)])
    }
}

#[cfg(test)]
mod tests {
    include!("sample_row.rs");
    include!("strip_paste_transaction_unavailable_surfaces_core_message_beside_skip.rs");
}
