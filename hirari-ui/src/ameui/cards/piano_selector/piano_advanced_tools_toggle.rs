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
                harness
                    .find_button_by_action("piano.legato_selection")
                    .is_some(),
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
                "the default SHAPE & TIME section appears after expanding"
            );
            assert!(
                harness
                    .find_button_by_action("piano.toggle_grace")
                    .is_none(),
                "other sections stay folded in the accordion panel"
            );

            // Opening NOTATION folds SHAPE & TIME and reveals its controls.
            let notation = harness
                .find_button_by_action("piano.tools.section.5")
                .expect("NOTATION section header must paint");
            assert!(harness.click_button(notation).unwrap());
            harness.refresh().unwrap();
            assert!(
                harness
                    .find_button_by_action("piano.toggle_grace")
                    .is_some(),
                "notation controls appear when their section opens"
            );
            assert!(
                harness
                    .find_button_by_action("piano.retrograde_selection")
                    .is_none(),
                "the previous section folds when another opens"
            );

            // VELOCITY section keeps its own handful of controls.
            let velocity = harness
                .find_button_by_action("piano.tools.section.2")
                .expect("VELOCITY section header must paint");
            assert!(harness.click_button(velocity).unwrap());
            harness.refresh().unwrap();
            assert!(
                harness
                    .find_button_by_action("piano.crescendo_selection")
                    .is_some(),
                "velocity controls appear when their section opens"
            );
            assert!(
                harness
                    .find_button_by_action("piano.toggle_grace")
                    .is_none(),
                "notation folds when velocity opens"
            );

            let toggle = harness
                .find_button_by_action("piano.tools.toggle")
                .expect("FEWER TOOLS toggle must repaint");
            assert!(harness.click_button(toggle).unwrap());
            harness.refresh().unwrap();
            assert!(
                harness
                    .find_button_by_action("piano.crescendo_selection")
                    .is_none(),
                "advanced tools hide again"
            );
            crate::ameui::shell::draw_piano::set_piano_advanced_tools(true);
            crate::ameui::shell::draw_piano::set_piano_tools_section(0);
        })
        .unwrap()
        .join()
        .unwrap();
}
