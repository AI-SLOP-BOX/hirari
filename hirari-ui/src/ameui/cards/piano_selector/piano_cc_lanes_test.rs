use super::*;

#[test]
fn controller_lane_buttons_select_sustain_volume_and_pan_cc_lanes() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, _core, _track) = seeded_transform_app();
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1600,
                },
            )
            .unwrap();
            for (action, expected_label, expected_feedback) in [
                (
                    "piano.controller_lane.sustain_cc64",
                    "SUSTAIN",
                    "Controller lane SUSTAIN",
                ),
                (
                    "piano.controller_lane.volume_cc7",
                    "VOLUME",
                    "Controller lane VOLUME",
                ),
                (
                    "piano.controller_lane.pan_cc10",
                    "PAN",
                    "Controller lane PAN",
                ),
            ] {
                let button = harness
                    .find_button_by_action(action)
                    .unwrap_or_else(|| panic!("{action} lane button must paint"));
                assert!(harness.click_button(button).unwrap());
                harness.refresh().unwrap();
                assert_eq!(
                    crate::ameui::shell::draw_piano::piano_controller_lane().label(),
                    expected_label
                );
                assert_eq!(
                    harness.app().transport_feedback.get().as_deref(),
                    Some(expected_feedback)
                );
            }
            crate::ameui::shell::draw_piano::set_piano_controller_lane(
                crate::ameui::shell::draw_piano::PianoControllerLane::Velocity,
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
