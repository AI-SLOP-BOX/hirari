#[test]
fn score_system_breaks_save_load_and_edit_rules() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.add_score_system_break(16.0));
    assert!(core.add_score_system_break(8.0));
    assert!(core.add_score_system_break(8.0), "duplicate is idempotent");
    assert!(!core.add_score_system_break(f64::NAN));
    assert!(!core.add_score_system_break(-1.0));
    let json: serde_json::Value =
        serde_json::from_str(&core.score_system_breaks_json()).expect("breaks JSON");
    assert_eq!(
        json["breaks"]
            .as_array()
            .expect("breaks")
            .iter()
            .filter_map(serde_json::Value::as_f64)
            .collect::<Vec<_>>(),
        vec![8.0, 16.0]
    );
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let path = std::env::temp_dir().join(format!(
        "hirari-score-breaks-{}-{unique}.hirari",
        std::process::id()
    ));
    let path_text = path.to_str().expect("temp path");
    assert!(core.save_project(path_text));
    let reloaded = crate::HirariCore::new().expect("core must initialize");
    assert!(reloaded.load_project(path_text));
    let json: serde_json::Value =
        serde_json::from_str(&reloaded.score_system_breaks_json()).expect("breaks JSON");
    assert_eq!(
        json["breaks"]
            .as_array()
            .expect("breaks")
            .iter()
            .filter_map(serde_json::Value::as_f64)
            .collect::<Vec<_>>(),
        vec![8.0, 16.0]
    );
    assert!(reloaded.remove_score_system_break(8.00005), "nearest within tolerance");
    assert!(!reloaded.remove_score_system_break(8.0));
    assert!(reloaded.remove_score_system_break(16.0));
    assert!(!reloaded.remove_score_system_break(16.0));
    reloaded.new_project();
    let json: serde_json::Value =
        serde_json::from_str(&reloaded.score_system_breaks_json()).expect("breaks JSON");
    assert!(json["breaks"].as_array().expect("breaks").is_empty());
    let _ = std::fs::remove_file(path);
}

#[test]
fn score_page_breaks_save_load_and_page_ranges() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    assert!(core.add_score_page_break(32.0));
    assert!(core.add_score_page_break(16.0));
    assert!(core.add_score_page_break(16.0));
    assert!(!core.add_score_page_break(f64::NAN));
    let json: serde_json::Value =
        serde_json::from_str(&core.score_page_breaks_json()).expect("page breaks JSON");
    assert_eq!(json["breaks"][0], 16.0);
    assert_eq!(json["breaks"][1], 32.0);
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let path = std::env::temp_dir().join(format!(
        "hirari-score-pages-{}-{unique}.hirari",
        std::process::id()
    ));
    let path_text = path.to_str().expect("temp path");
    assert!(core.save_project(path_text));
    let reloaded = crate::HirariCore::new().expect("core must initialize");
    assert!(reloaded.load_project(path_text));
    let json: serde_json::Value =
        serde_json::from_str(&reloaded.score_page_breaks_json()).expect("page breaks JSON");
    assert_eq!(json["breaks"][0], 16.0);
    assert_eq!(json["breaks"][1], 32.0);
    assert!(reloaded.remove_score_page_break(16.0));
    assert!(!reloaded.remove_score_page_break(16.0));
    reloaded.new_project();
    let json: serde_json::Value =
        serde_json::from_str(&reloaded.score_page_breaks_json()).expect("page breaks JSON");
    assert!(json["breaks"].as_array().expect("breaks").is_empty());
    let _ = std::fs::remove_file(path);
}
