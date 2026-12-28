//! VCA rack card for the AmeUI shell.
//!
//! The engine already resolves VCA groups lock-free on the audio thread and
//! persists them in the project (see `realtime_vca_manager.rs` and the
//! roundtrip/rollback tests); this card only surfaces what exists.
use crate::ameui::*;

/// One VCA group in the rack mirror's tuple shape: group id, gain, and
/// member track ids (the `try_parse_vca_groups` output the poll
/// publishes into `vca_groups`).
type VcaGroupRow = (u32, f32, Vec<u32>);

/// The groups that stay when `remove_id` leaves the rack: every other
/// group with its gain and members verbatim, snapshot order kept.
fn vca_survivors_after_removal(groups: &[VcaGroupRow], remove_id: u32) -> Vec<VcaGroupRow> {
    groups
        .iter()
        .filter(|(id, _, _)| *id != remove_id)
        .cloned()
        .collect()
}

/// Writes `groups` back as the whole VCA state: clear everything, then
/// re-add each group and re-assign its members. This clear+restore
/// composition is the one the engine's own project rollback uses to
/// rewrite the VCA table, so a snapshot taken from
/// `get_vca_snapshot_json` round-trips through it unchanged. Returns
/// true only when every add/assign was accepted (every call still
/// runs, so a refusal leaves as much of the rack in place as possible
/// for the caller's rollback attempt).
fn restore_vca_groups(core: &HirariCore, groups: &[VcaGroupRow]) -> bool {
    core.clear_vca_groups();
    let mut ok = true;
    for (id, gain, members) in groups {
        ok &= core.add_vca_group(*id, *gain);
        for track_id in members {
            ok &= core.assign_track_to_vca(*track_id, *id);
        }
    }
    ok
}

/// Removes exactly one VCA group. The engine exposes only clear-all,
/// so removal snapshots the live rack, clears it, and restores every
/// surviving group (gain and memberships included) — the other groups
/// the old remove button used to destroy stay intact. A snapshot that
/// fails to parse refuses without touching the engine (clearing on a
/// guess could drop every group), as does an id the rack no longer
/// holds. If restoring the survivors fails part-way, the original
/// snapshot is put back so a failed removal never leaves the rack
/// emptier than the refusal would have.
fn remove_vca_group(core: &HirariCore, remove_id: u32) -> bool {
    let Ok(groups) = HirariAmeApp::try_parse_vca_groups(&core.get_vca_snapshot_json()) else {
        return false;
    };
    if !groups.iter().any(|(id, _, _)| *id == remove_id) {
        return false;
    }
    let survivors = vca_survivors_after_removal(&groups, remove_id);
    if restore_vca_groups(core, &survivors) {
        return true;
    }
    restore_vca_groups(core, &groups);
    false
}

impl HirariAmeApp {
    pub(crate) fn vca_card_view(&self) -> View {
        let groups = self.vca_groups.get();
        let tracks = self.tracks.get();
        let mut rows: Vec<View> = Vec::new();
        for (id, gain, members) in &groups {
            let gain_slider_id = *id;
            let gain_core = self.core.clone();
            let gain_groups = self.vca_groups.clone();
            let gain_status = self.status.clone();
            let gain_slider = SliderView::new(*gain, 0.0, 2.0)
                .action_id(format!("vca.gain.{gain_slider_id}"))
                .on_change(move |value| {
                    if let Some(core) = &gain_core {
                        let report = gain_status.clone();
                        // Continuous drag: dedupe the refusal line like
                        // the fade sliders, and refresh the group
                        // mirror only on an accepted gain.
                        if engine_checked(
                            core.set_vca_group_gain(gain_slider_id, value.clamp(0.0, 2.0)),
                            "Set VCA gain",
                            move |msg| {
                                if report.get() != msg {
                                    report.set(msg);
                                }
                            },
                        ) {
                            if let Ok(groups) =
                                HirariAmeApp::try_parse_vca_groups(&core.get_vca_snapshot_json())
                            {
                                gain_groups.set(groups);
                            }
                        }
                    }
                });
            let member_names = members
                .iter()
                .map(|track_id| {
                    tracks
                        .iter()
                        .find(|track| track.id == *track_id)
                        .map(|track| track.name.clone())
                        .unwrap_or_else(|| format!("Track {track_id}"))
                })
                .collect::<Vec<_>>()
                .join(", ");
            let assign_id = *id;
            let assign_piano = self.piano_track.get();
            let assign_core = self.core.clone();
            let assign_button = ButtonView::new("+ Assign")
                .small()
                .secondary()
                .action_id(format!("vca.assign.{assign_id}"))
                .tooltip("Assign the selected track to this VCA group")
                .on_press(move |_| {
                    if let Some(core) = &assign_core {
                        if assign_piano != 0 {
                            core.assign_track_to_vca(assign_piano, assign_id);
                        }
                    }
                });
            let remove_id = *id;
            let remove_core = self.core.clone();
            let remove_groups = self.vca_groups.clone();
            let remove_button = ButtonView::new("Remove VCA group")
                .content(icon("close").frame(Some(12), Some(12)))
                .small()
                .ghost()
                .action_id(format!("vca.clear.{remove_id}"))
                .tooltip("Remove this VCA group")
                .on_press(move |_| {
                    if let Some(core) = &remove_core {
                        // The engine has no per-group remove, so the
                        // removal snapshots the rack and restores every
                        // other group (see `remove_vca_group`); the
                        // mirror refreshes from the engine on success,
                        // like the gain slider above.
                        if remove_vca_group(core, remove_id) {
                            if let Ok(groups) =
                                HirariAmeApp::try_parse_vca_groups(&core.get_vca_snapshot_json())
                            {
                                remove_groups.set(groups);
                            }
                        }
                    }
                });
            rows.push(View::HStack(vec![
                View::Text(format!("VCA {id}")).font_size(12),
                View::Caption(if member_names.is_empty() {
                    "no members".to_owned()
                } else {
                    member_names
                })
                .grow(1),
                View::from(assign_button).frame(Some(64), Some(24)),
                View::from(gain_slider).frame(Some(150), Some(24)),
                View::Caption(format!("{:.2}", gain)),
                View::from(remove_button).frame(Some(22), Some(24)),
            ]));
        }
        let add_piano = self.piano_track.get();
        let add_core = self.core.clone();
        let add_button = ButtonView::new("Add VCA")
            .small()
            .secondary()
            .action_id("vca.add")
            .tooltip("Create a VCA group and assign the selected track")
            .on_press(move |_| {
                if let Some(core) = &add_core {
                    // Deterministic ids keep the rack stable across reloads.
                    let next = 9000
                        + serde_json::from_str::<
                            Vec<hirari_core_bridge::project_contracts::VcaGroupContract>,
                        >(&core.get_vca_snapshot_json())
                        .unwrap_or_default()
                        .len() as u32
                        + 1;
                    core.add_vca_group(next, 1.0);
                    if add_piano != 0 {
                        core.assign_track_to_vca(add_piano, next);
                    }
                }
            });
        let mut body = vec![View::HStack(vec![
            icon("audio"),
            View::Text("VCA GROUPS".to_owned()).font_size(14).weight(ame_ui::view::TextWeight::Bold),
            View::Spacer,
            View::from(add_button).frame(Some(72), Some(24)),
        ])];
        if groups.is_empty() {
            body.push(View::Caption(
                "No VCA groups. Add one and assign tracks to drive every fader from one master."
                    .to_owned(),
            ));
        } else {
            body.extend(rows);
        }
        View::Card(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survivors_keep_other_groups_gains_and_members_verbatim() {
        let groups: Vec<VcaGroupRow> = vec![
            (9101, 0.5, vec![2, 5]),
            (9102, 0.25, vec![5]),
            (9103, 1.5, vec![]),
        ];
        assert_eq!(
            vca_survivors_after_removal(&groups, 9101),
            vec![(9102, 0.25, vec![5]), (9103, 1.5, vec![])]
        );
        // An id the rack does not hold removes nothing.
        assert_eq!(vca_survivors_after_removal(&groups, 9999), groups);
        // Removing the only group leaves an empty rack.
        assert!(vca_survivors_after_removal(&groups[..1], 9101).is_empty());
    }

    /// The VCA rack lives in the engine, which is process-global across
    /// test instances: tests that seed it must not overlap.
    static VCA_RACK_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn removing_one_group_keeps_the_other_group_and_its_gain() {
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(|| {
                let _rack_guard = VCA_RACK_TEST_LOCK
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let context = ame_ui::app::StateContext::default();
                let app = create_app(&context, None, None);
                let core = app.core.clone().expect("headless core must exist");
                // The VCA table is engine-global rather than per-core:
                // start from empty and leave it empty for other tests.
                core.clear_vca_groups();
                let track_a = core.add_audio_track();
                let track_b = core.add_audio_track();
                assert_ne!(track_a, 0);
                assert_ne!(track_b, 0);
                assert!(core.add_vca_group(9101, 0.5), "seed group 9101");
                assert!(
                    core.assign_track_to_vca(track_a, 9101),
                    "seed track A in 9101"
                );
                assert!(
                    core.assign_track_to_vca(track_b, 9101),
                    "seed track B in 9101 too (multi-driven)"
                );
                assert!(core.add_vca_group(9102, 0.25), "seed group 9102");
                assert!(
                    core.assign_track_to_vca(track_b, 9102),
                    "seed track B in 9102 as well"
                );
                app.vca_groups.set(
                    HirariAmeApp::try_parse_vca_groups(&core.get_vca_snapshot_json())
                        .expect("seeded snapshot must parse"),
                );

                app.show_genesis.set(false);
                app.workspace_screen.set("MASTER".to_owned());
                app.show_vca.set(true);
                // The spectrum panel defaults on and would push the
                // VCA card below the test viewport fold (the mixer
                // snapshots card test disables it the same way).
                app.show_spectrum.set(false);
                let mut harness = ame_ui::testing::UiTestHarness::new(
                    app,
                    ame_ui::app::Viewport {
                        width: 1240,
                        height: 1400,
                    },
                )
                .unwrap();
                let remove = harness
                    .find_button_by_action("vca.clear.9101")
                    .expect("remove button for group 9101 must paint");
                let _ = harness.click_button(remove);
                let _ = harness.refresh();

                let groups = HirariAmeApp::try_parse_vca_groups(&core.get_vca_snapshot_json())
                    .expect("snapshot must parse after removal");
                assert_eq!(
                    groups,
                    vec![(9102, 0.25, vec![track_b])],
                    "only the removed group may leave the rack"
                );
                assert_eq!(
                    harness.app().vca_groups.get(),
                    groups,
                    "the mirror must refresh to the surviving rack"
                );
                assert!(
                    (core.get_vca_track_gain(track_a) - 1.0).abs() < 1.0e-6,
                    "track A keeps no VCA drive once 9101 is gone"
                );
                assert!(
                    (core.get_vca_track_gain(track_b) - 0.25).abs() < 1.0e-6,
                    "track B is still driven by 9102 at its gain"
                );
                core.clear_vca_groups();
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
