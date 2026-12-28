use super::*;

#[test]
fn advanced_tools_toggle_hides_and_shows_grouped_sections() {
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let (app, _core, _track) = seeded_transform_app();
            crate::ameui::shell::draw_piano::set_piano_advanced_tools(false);
            let mut harness = ame_ui::testing::UiTestHarness::new(
                app,
                ame_ui::app::Viewport {
                    width: 1600,
                    height: 1200,
                },
            )
            .unwrap();
            assert!(
                harness.find_button_by_action("piano.legato_selection").is_some(),
                "primary LEGATO stays visible in the compact toolbar"
            );
            assert!(
                harness
                    .find_button_by_action("piano.retrograde_selection")
                    .is_none(),
                "advanced transforms stay hidden until MORE TOOLS is pressed"
            );
            let toggle = harness
                .find_button_by_action("piano.tools.toggle")
                .expect("MORE TOOLS toggle must paint");
            assert!(harness.click_button(toggle).unwrap());
            harness.refresh().unwrap();
            assert!(
                harness
                    .find_button_by_action("piano.retrograde_selection")
                    .is_some(),
                "advanced transforms appear after expanding"
            );
            assert!(
                harness
                    .find_button_by_action("piano.toggle_grace")
                    .is_some(),
                "notation controls appear after expanding"
            );
            let toggle = harness
                .find_button_by_action("piano.tools.toggle")
                .expect("FEWER TOOLS toggle must repaint");
            assert!(harness.click_button(toggle).unwrap());
            harness.refresh().unwrap();
            assert!(
                harness
                    .find_button_by_action("piano.retrograde_selection")
                    .is_none(),
                "advanced transforms hide again"
            );
            crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
        })
        .unwrap()
        .join()
        .unwrap();
}
