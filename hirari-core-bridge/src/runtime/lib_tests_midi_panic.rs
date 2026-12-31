#[test]
fn midi_panic_requests_live_reconciliation_and_reports_success() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.midi_panic());
    let response: serde_json::Value =
        serde_json::from_str(&core.midi_panic_diagnostic_json()).expect("panic JSON");
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(response["operation"], "midi_panic");
}
