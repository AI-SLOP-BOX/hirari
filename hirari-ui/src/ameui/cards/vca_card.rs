//! VCA rack card for the AmeUI shell.
//!
//! The engine already resolves VCA groups lock-free on the audio thread and
//! persists them in the project (see `realtime_vca_manager.rs` and the
//! roundtrip/rollback tests); this card only surfaces what exists.
use crate::ameui::*;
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
            let remove_button = ButtonView::new("Remove VCA group")
                .content(icon("close").frame(Some(12), Some(12)))
                .small()
                .ghost()
                .action_id(format!("vca.clear.{remove_id}"))
                .tooltip("Remove this VCA group (clears every group)")
                .on_press(move |_| {
                    if let Some(core) = &remove_core {
                        // The engine has no per-group remove; clearing all
                        // groups is the honest fallback for a rare action.
                        core.clear_vca_groups();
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
            View::Text("VCA GROUPS".to_owned()).font_size(14),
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
