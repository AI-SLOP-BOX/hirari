#[cfg(test)]
mod bwf_metadata_tests {
    use super::*;

    #[test]
    fn bwf_metadata_form_payload_and_fields_paint() {
        let form = BwfMetadataForm {
            description: "Final broadcast master".to_owned(),
            originator: "Hirari".to_owned(),
            originator_reference: "JP-HIRARI-20260101-001".to_owned(),
            origination_date: "2026-12-31".to_owned(),
            origination_time: "21:15:00".to_owned(),
            coding_history: "A=PCM,F=48000,W=24,M=stereo".to_owned(),
        };
        let payload: serde_json::Value =
            serde_json::from_str(&form.payload_json()).expect("payload JSON");
        assert_eq!(payload["bext"]["description"], "Final broadcast master");
        assert_eq!(payload["bext"]["originator"], "Hirari");
        assert_eq!(
            payload["bext"]["originator_reference"],
            "JP-HIRARI-20260101-001"
        );
        assert_eq!(payload["bext"]["origination_date"], "2026-12-31");
        assert_eq!(payload["bext"]["origination_time"], "21:15:00");
        assert_eq!(
            payload["bext"]["coding_history"],
            "A=PCM,F=48000,W=24,M=stereo"
        );
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        app.bwf_metadata.set(form);
        let harness = ame_ui::testing::UiTestHarness::new(
            app,
            ame_ui::app::Viewport {
                width: 1400,
                height: 2800,
            },
        )
        .unwrap();
        assert!(harness
            .find_button_by_action("export.bwf_embed")
            .is_some());
        assert!(harness.find_text_field("BWF description").is_some());
        assert!(harness.find_text_field("BWF origination date").is_some());
    }
}
