//! View cards for the AmeUI shell.
use crate::ameui::*;

/// The existing stack the SELECT NEXT control moves to: the id after
/// `selected` in paint order, wrapping to the first past the last.
/// With no (or a stale) selection the first existing stack is next, so
/// a stack persisted in the project — reloaded after the selection was
/// reset — becomes reachable again instead of orphaned behind CREATE.
/// `None` only when no stack exists at all.
fn next_stack_id(ids: &[u32], selected: u32) -> Option<u32> {
    match ids.iter().position(|id| *id == selected) {
        Some(position) => Some(ids[(position + 1) % ids.len()]),
        None => ids.first().copied(),
    }
}

impl HirariAmeApp {
    pub(crate) fn stacks_card_view(&self) -> View {
        // TRACK STACKS card (P10): Create/select/add/gain/collapse/delete
        // stack driven by the engine's track_stacks API.
        let stacks_card = {
            let create_core = self.core.clone();
            let create_selection = self.piano_track.clone();
            let create_selected_id = self.stack_selected_id.clone();
            let create_feedback = self.transport_feedback.clone();
            let create_button = ButtonView::new("CREATE FROM SELECTED")
                .action_id("stacks.create")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &create_core else { return };
                    let member = create_selection.get();
                    if member == 0 {
                        return;
                    }
                    let json = core.track_stacks_json();
                    let stacks = parse_track_stacks(&json);
                    let next_id = stacks.iter().map(|stack| stack.id).max().unwrap_or(0) + 1;
                    let created_name = format!("Stack {next_id}");
                    let report = create_feedback.clone();
                    if engine_checked(
                        core.upsert_track_stack(next_id, &created_name, &[member], 1.0, false),
                        "Create stack",
                        move |msg| report.set(Some(msg)),
                    ) {
                        create_selected_id.set(next_id);
                    }
                });
            // Existing stacks had no way back into the selection: only
            // CREATE set it, so persisted stacks (after a reload, when
            // the poll resets a stale selection to 0) could not be
            // gained, collapsed, added to or deleted. SELECT NEXT cycles
            // the selection through the engine's live stack list; the
            // press re-reads that list (the CREATE precedent) and moves
            // the name/gain/collapsed mirrors with the selection, the
            // same values the poll re-reads from the engine each tick.
            let existing_ids: Vec<u32> = self
                .core
                .as_ref()
                .map(|core| {
                    parse_track_stacks(&core.track_stacks_json())
                        .iter()
                        .map(|stack| stack.id)
                        .collect()
                })
                .unwrap_or_default();
            let select_core = self.core.clone();
            let select_selected_id = self.stack_selected_id.clone();
            let select_name = self.stack_name.clone();
            let select_gain = self.stack_gain.clone();
            let select_collapsed = self.stack_collapsed.clone();
            let select_muted = self.stack_muted.clone();
            let select_solo = self.stack_solo.clone();
            let select_button = ButtonView::new("NEXT STACK")
                .action_id("stacks.select_next")
                .secondary()
                .tooltip("Select the next existing track stack — gain, collapse, mute, solo and delete then act on it")
                .disabled(existing_ids.is_empty())
                .on_press(move |_| {
                    let Some(core) = &select_core else { return };
                    let stacks = parse_track_stacks(&core.track_stacks_json());
                    let ids: Vec<u32> = stacks.iter().map(|stack| stack.id).collect();
                    let Some(next_id) = next_stack_id(&ids, select_selected_id.get()) else {
                        return;
                    };
                    let Some(stack) = stacks.iter().find(|stack| stack.id == next_id) else {
                        return;
                    };
                    select_selected_id.set(next_id);
                    select_name.set(stack.name.clone());
                    select_gain.set(stack.master_gain.clamp(0.0, 2.0));
                    select_collapsed.set(stack.collapsed);
                    select_muted.set(stack.muted);
                    select_solo.set(stack.solo);
                });
            let add_core = self.core.clone();
            let add_selection = self.piano_track.clone();
            let add_selected_id = self.stack_selected_id.clone();
            let add_feedback = self.transport_feedback.clone();
            let add_button = ButtonView::new("ADD SELECTED")
                .action_id("stacks.add")
                .secondary()
                .on_press(move |_| {
                    let Some(core) = &add_core else { return };
                    let member = add_selection.get();
                    let stack_id = add_selected_id.get();
                    if stack_id == 0 || member == 0 {
                        return;
                    }
                    let report = add_feedback.clone();
                    engine_checked(
                        core.add_track_stack_member(stack_id, member),
                        "Add stack member",
                        move |msg| report.set(Some(msg)),
                    );
                });
            let gains_core = self.core.clone();
            let gains_id = self.stack_selected_id.clone();
            let gains_feedback = self.transport_feedback.clone();
            let stacks_gain_state = self.stack_gain.clone();
            let gain_slider = SliderView::new(self.stack_gain.get(), 0.0, 2.0)
                .action_id("stacks.gain")
                .on_change(move |value| {
                    let clamp = value.clamp(0.0, 2.0);
                    if let Some(core) = &gains_core {
                        let report = gains_feedback.clone();
                        if engine_checked(
                            core.set_track_stack_gain(gains_id.get(), clamp),
                            "Set stack gain",
                            move |msg| {
                                if report.get().as_deref() != Some(msg.as_str()) {
                                    report.set(Some(msg));
                                }
                            },
                        ) {
                            stacks_gain_state.set(clamp);
                        }
                    }
                });
            let collapse_state = self.stack_collapsed.clone();
            let collapse_id = self.stack_selected_id.clone();
            let collapse_core = self.core.clone();
            let collapse_feedback = self.transport_feedback.clone();
            let collapse_button = CheckboxView::new("COLLAPSE", self.stack_collapsed.get())
                .action_id("stacks.collapse")
                .on_toggle(move |next| {
                    let id = collapse_id.get();
                    if id == 0 {
                        return;
                    }
                    if let Some(core) = &collapse_core {
                        let report = collapse_feedback.clone();
                        if engine_checked(
                            core.set_track_stack_collapsed(id, next),
                            "Collapse stack",
                            move |msg| report.set(Some(msg)),
                        ) {
                            collapse_state.set(next);
                        }
                    }
                });
            let stack_selected = self.stack_selected_id.get() != 0;
            let mute_core = self.core.clone();
            let mute_id = self.stack_selected_id.clone();
            let mute_state = self.stack_muted.clone();
            let mute_feedback = self.transport_feedback.clone();
            let muted = self.stack_muted.get();
            let mute_button = ButtonView::new(if muted { "UNMUTE" } else { "MUTE" })
                .action_id("stacks.mute")
                .secondary()
                .disabled(!stack_selected)
                .tooltip(
                    "Mute or unmute every member track, restoring their own mute flags on unmute",
                )
                .on_press(move |_| {
                    let id = mute_id.get();
                    if id == 0 {
                        return;
                    }
                    let Some(core) = &mute_core else { return };
                    let next = !mute_state.get();
                    let report = mute_feedback.clone();
                    if engine_checked(
                        core.set_track_stack_mute(id, next),
                        "Mute stack",
                        move |msg| report.set(Some(msg)),
                    ) {
                        mute_state.set(next);
                    }
                });
            let mute_button = if muted {
                mute_button.primary()
            } else {
                mute_button.secondary()
            };
            let solo_core = self.core.clone();
            let solo_id = self.stack_selected_id.clone();
            let solo_state = self.stack_solo.clone();
            let solo_feedback = self.transport_feedback.clone();
            let solo = self.stack_solo.get();
            let solo_button = ButtonView::new(if solo { "UNSOLO" } else { "SOLO" })
                .action_id("stacks.solo")
                .secondary()
                .disabled(!stack_selected)
                .tooltip(
                    "Solo or unsolo every member track, restoring their own solo flags on unsolo",
                )
                .on_press(move |_| {
                    let id = solo_id.get();
                    if id == 0 {
                        return;
                    }
                    let Some(core) = &solo_core else { return };
                    let next = !solo_state.get();
                    let report = solo_feedback.clone();
                    if engine_checked(
                        core.set_track_stack_solo(id, next),
                        "Solo stack",
                        move |msg| report.set(Some(msg)),
                    ) {
                        solo_state.set(next);
                    }
                });
            let solo_button = if solo {
                solo_button.primary()
            } else {
                solo_button.secondary()
            };
            let delete_core = self.core.clone();
            let delete_id = self.stack_selected_id.clone();
            let delete_feedback = self.transport_feedback.clone();
            let delete_button = ButtonView::new("DELETE")
                .action_id("stacks.delete")
                .secondary()
                .on_press(move |_| {
                    let id = delete_id.get();
                    if id == 0 {
                        return;
                    }
                    let Some(core) = &delete_core else { return };
                    let report = delete_feedback.clone();
                    if engine_checked(core.delete_track_stack(id), "Delete stack", move |msg| {
                        report.set(Some(msg))
                    }) {
                        delete_id.set(0);
                    }
                });
            let caption = if self.stack_selected_id.get() == 0 {
                if existing_ids.is_empty() {
                    "No stack selected — CREATE FROM SELECTED to make one".to_owned()
                } else {
                    "No stack selected — NEXT STACK to choose an existing one, or CREATE FROM SELECTED"
                        .to_owned()
                }
            } else {
                format!(
                    "#{} · {}",
                    self.stack_selected_id.get(),
                    self.stack_name.get()
                )
            };
            View::Card(vec![
                View::HStack(vec![
                    icon("project"),
                    View::Text("TRACK STACKS".to_owned()).font_size(13).weight(ame_ui::view::TextWeight::Bold),
                    create_button.into(),
                    select_button.into(),
                    add_button.into(),
                    View::Caption(caption),
                ]),
                View::HStack(vec![
                    View::from(gain_slider).with_accessibility_name("Stack gain"),
                    collapse_button.into(),
                    mute_button.into(),
                    solo_button.into(),
                    icon("delete"),
                    delete_button.into(),
                ]),
            ])
        };

        stacks_card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_stack_id_cycles_and_wraps() {
        assert_eq!(next_stack_id(&[], 0), None);
        // No selection (or a stale one) starts at the first stack.
        assert_eq!(next_stack_id(&[1, 2], 0), Some(1));
        assert_eq!(next_stack_id(&[1, 2], 99), Some(1));
        assert_eq!(next_stack_id(&[1, 2], 1), Some(2));
        // Past the last stack wraps back to the first.
        assert_eq!(next_stack_id(&[1, 2], 2), Some(1));
        // A single stack re-selects itself.
        assert_eq!(next_stack_id(&[7], 7), Some(7));
    }

    #[test]
    fn select_next_reaches_persisted_stacks_and_mirrors_each_one() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                let first_track = core.add_audio_track();
                let second_track = core.add_audio_track();
                assert_ne!(first_track, 0);
                assert_ne!(second_track, 0);
                // Two persisted stacks, as a reloaded project would hold
                // them while the card's selection sits at 0.
                assert!(core.upsert_track_stack(1, "Alpha", &[first_track], 0.5, true));
                assert!(core.upsert_track_stack(2, "Beta", &[second_track], 1.5, false));
                assert_eq!(app.stack_selected_id.get(), 0);

                app.show_genesis.set(false);
                app.workspace_screen.set("PROJECT".to_owned());
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1600,
                        // The PROJECT page stacks several cards above
                        // this one; tall enough that its rows paint.
                        height: 4000,
                    },
                )
                .unwrap();

                let click_next = |harness: &mut ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    let button = harness
                        .find_button_by_action("stacks.select_next")
                        .expect("NEXT STACK button must paint");
                    let _ = harness.click_button(button);
                    let _ = harness.refresh();
                };
                let selected = |harness: &ame_ui::testing::UiTestHarness<HirariAmeApp>| {
                    let app = harness.app();
                    (
                        app.stack_selected_id.get(),
                        app.stack_name.get(),
                        app.stack_gain.get(),
                        app.stack_collapsed.get(),
                        app.stack_muted.get(),
                        app.stack_solo.get(),
                    )
                };
                let track_flag = |track_id: u32, flag: &str| -> bool {
                    let layout: serde_json::Value =
                        serde_json::from_str(&core.get_project_layout_json()).unwrap();
                    layout
                        .as_array()
                        .and_then(|tracks| {
                            tracks.iter().find(|track| {
                                track.get("id").and_then(serde_json::Value::as_u64)
                                    == Some(u64::from(track_id))
                            })
                        })
                        .and_then(|track| track.get(flag))
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false)
                };

                click_next(&mut harness);
                assert_eq!(
                    selected(&harness),
                    (1, "Alpha".to_owned(), 0.5, true, false, false)
                );
                let mute = harness
                    .find_button_by_action("stacks.mute")
                    .expect("MUTE button must paint");
                assert!(harness.click_button(mute).unwrap());
                assert!(harness.app().stack_muted.get());
                assert!(track_flag(first_track, "mute"));
                harness.refresh().unwrap();
                let unmute = harness
                    .find_button_by_action("stacks.mute")
                    .expect("UNMUTE button must repaint");
                assert!(harness.click_button(unmute).unwrap());
                assert!(!harness.app().stack_muted.get());
                assert!(!track_flag(first_track, "mute"));
                harness.refresh().unwrap();
                let solo = harness
                    .find_button_by_action("stacks.solo")
                    .expect("SOLO button must paint");
                assert!(harness.click_button(solo).unwrap());
                assert!(harness.app().stack_solo.get());
                assert!(track_flag(first_track, "solo"));
                harness.refresh().unwrap();
                let unsolo = harness
                    .find_button_by_action("stacks.solo")
                    .expect("UNSOLO button must repaint");
                assert!(harness.click_button(unsolo).unwrap());
                assert!(!harness.app().stack_solo.get());
                assert!(!track_flag(first_track, "solo"));
                click_next(&mut harness);
                assert_eq!(
                    selected(&harness),
                    (2, "Beta".to_owned(), 1.5, false, false, false)
                );
                // Wrapping past the last stack returns to the first.
                click_next(&mut harness);
                assert_eq!(
                    selected(&harness),
                    (1, "Alpha".to_owned(), 0.5, true, false, false)
                );
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
