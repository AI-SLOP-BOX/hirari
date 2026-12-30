#[test]
fn score_publication_metadata_save_load_and_validation() {
    let _guard = crate::tests::native_engine_test_guard();
    let core = crate::HirariCore::new_offline().expect("offline core must initialize");
    let json: serde_json::Value =
        serde_json::from_str(&core.score_publication_json()).expect("publication JSON");
    assert_eq!(json["title"], "");
    assert!(core.set_score_publication("  Dawn Suite  ", " Op. 12 ", " A. Composer "));
    let json: serde_json::Value =
        serde_json::from_str(&core.score_publication_json()).expect("publication JSON");
    assert_eq!(json["title"], "Dawn Suite");
    assert_eq!(json["subtitle"], "Op. 12");
    assert_eq!(json["composer"], "A. Composer");
    let long = "x".repeat(81);
    assert!(!core.set_score_publication(&long, "", ""));
    assert!(!core.set_score_publication("", "line\nbreak", ""));
    let json: serde_json::Value =
        serde_json::from_str(&core.score_publication_json()).expect("unchanged JSON");
    assert_eq!(json["title"], "Dawn Suite");

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let path = std::env::temp_dir().join(format!(
        "hirari-score-publication-{}-{unique}.hirari",
        std::process::id()
    ));
    let path_text = path.to_str().expect("temp path");
    assert!(core.save_project(path_text));
    let reloaded = crate::HirariCore::new().expect("core must initialize");
    assert!(reloaded.load_project(path_text));
    let json: serde_json::Value =
        serde_json::from_str(&reloaded.score_publication_json()).expect("reloaded JSON");
    assert_eq!(json["title"], "Dawn Suite");
    assert_eq!(json["subtitle"], "Op. 12");
    assert_eq!(json["composer"], "A. Composer");
    reloaded.new_project();
    let json: serde_json::Value =
        serde_json::from_str(&reloaded.score_publication_json()).expect("cleared JSON");
    assert_eq!(json["title"], "");
    assert_eq!(json["composer"], "");
    let _ = std::fs::remove_file(path);
}
