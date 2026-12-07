// The project-load session, driven through the engine it replaced. These tests
// hold the three promises the deleted C++ loader made: a saved document takes
// over the graph, one hydration runs at a time per engine, and a document that
// cannot be read leaves the open project published.

static PROJECT_LOAD_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

struct ProjectLoadEngine {
    _guard: std::sync::MutexGuard<'static, ()>,
    engine: Box<crate::AudioEngine>,
    path: String,
}

impl ProjectLoadEngine {
    fn new(label: &str) -> Self {
        let _guard = native_engine_test_guard();
        let engine = crate::new_audio_engine();
        assert!(!false);
        let unique =
            PROJECT_LOAD_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir()
            .join(format!(
                "hirari-project-load-{label}-{}-{}.hirari",
                std::process::id(),
                unique
            ))
            .to_string_lossy()
            .into_owned();
        Self { _guard, engine, path }
    }

    fn core(&self) -> &crate::AudioEngine {
        &*self.engine
    }

    fn host(&self) -> *mut std::ffi::c_void {
        crate::audio_engine_delegate_ext::host(self.core())
    }

    fn layout(&self) -> serde_json::Value {
        serde_json::from_str(&self.core().project_layout_json())
            .expect("native layout must be valid JSON")
    }

    fn save(&self) -> bool {
        let bytes = self.path.as_bytes();
        unsafe {
            crate::layout_gather::hirari_project_save_from_host(
                self.host(),
                bytes.as_ptr(),
                bytes.len(),
            )
        }
    }

    fn load_at(&self, path: &str) -> bool {
        let bytes = path.as_bytes();
        unsafe {
            crate::project_load_host::hirari_project_load_from_host(
                self.host(),
                bytes.as_ptr(),
                bytes.len(),
            )
        }
    }

    fn load(&self) -> bool {
        self.load_at(&self.path)
    }

    fn cleanup(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[test]
fn a_saved_document_takes_over_the_graph() {
    let fixture = ProjectLoadEngine::new("roundtrip");
    let saved = fixture.core().add_track(0);
    assert_ne!(saved, 0);
    assert!(fixture.core().set_track_name(saved, "saved-state"));
    assert!(fixture.save());

    let current = fixture.core().add_track(0);
    assert_ne!(current, 0);
    assert!(fixture.core().set_track_name(current, "current-state"));
    assert_eq!(fixture.layout().as_array().unwrap().len(), 2);

    assert!(fixture.load(), "the document must load");
    let layout = fixture.layout();
    let tracks = layout.as_array().unwrap();
    assert_eq!(tracks.len(), 1, "the loaded document replaces the graph");
    assert_eq!(tracks[0]["name"], "saved-state");
    assert_eq!(
        tracks[0]["id"].as_u64(),
        Some(u64::from(saved)),
        "a track keeps the id the document carries"
    );
    fixture.cleanup();
}

#[test]
fn one_hydration_runs_per_session() {
    let fixture = ProjectLoadEngine::new("guard");
    let track = fixture.core().add_track(0);
    assert_ne!(track, 0);
    assert!(fixture.core().set_track_name(track, "published"));
    assert!(fixture.save());

    let before = fixture.layout();
    let flag = crate::engine_session::handle_of_host(
        fixture.host(),
        crate::engine_session::H_HYDRATION_GUARD,
    )
    .cast::<std::sync::atomic::AtomicBool>();
    assert!(!flag.is_null(), "the session bag carries the hydration flag");
    unsafe { (*flag).store(true, std::sync::atomic::Ordering::Release) };

    assert!(!fixture.load(), "a second hydration is refused, not queued");
    assert_eq!(fixture.layout().to_string(), before.to_string());

    unsafe { (*flag).store(false, std::sync::atomic::Ordering::Release) };
    assert!(fixture.load(), "the flag releases with the transaction");
    fixture.cleanup();
}

#[test]
fn an_unreadable_document_leaves_the_published_project_alone() {
    let fixture = ProjectLoadEngine::new("unreadable");
    let track = fixture.core().add_track(0);
    assert_ne!(track, 0);
    assert!(fixture.core().set_track_name(track, "keep-me"));
    let before = fixture.layout().to_string();

    let missing = std::env::temp_dir()
        .join(format!(
            "hirari-project-load-missing-{}.hirari",
            std::process::id()
        ))
        .to_string_lossy()
        .into_owned();
    assert!(!fixture.load_at(&missing));

    std::fs::write(&fixture.path, b"not an ARUA container").unwrap();
    assert!(!fixture.load());
    assert_eq!(fixture.layout().to_string(), before);
    fixture.cleanup();
}

#[test]
fn v2_load_prepare_failure_rolls_back_instead_of_succeeding() {
    let _guard = native_engine_test_guard();
    let core =
        crate::HirariCore::new_offline().expect("offline Core must initialize for the v2 load");
    // Pin a known format so the candidate and the rollback snapshot agree
    // on rate/block and the failure below isolates the prepare seam.
    assert!(core.apply_audio_config(48_000, 256));
    let saved_track = core.add_track(0);
    assert_ne!(saved_track, 0);
    assert!(core.set_track_name(saved_track, "saved-project"));

    let unique = PROJECT_LOAD_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir()
        .join(format!(
            "hirari-v2-prepare-failure-{}-{unique}.hirari",
            std::process::id()
        ))
        .to_string_lossy()
        .into_owned();
    core.save_project_v2(&path, "candidate", 120.0)
        .expect("a valid project must save for the prepare-failure load");

    // The currently open project gains a track the candidate does not
    // carry; a rolled-back load must leave this project published.
    let current_track = core.add_track(0);
    assert_ne!(current_track, 0);
    assert!(core.set_track_name(current_track, "prior-project"));

    // Arm the preparation fault seam (status 3 = exhausted allocation).
    // Before the outcome surfacing fix, load_project_v2's void
    // `apply_config` swallowed this failure and the load reported Ok.
    let engine_core = core
        .engine_opt()
        .expect("engine must exist")
        .get_core();
    engine_core.set_forced_prepare_status_for_test(3);
    let result = core.load_project_v2(&path);
    engine_core.set_forced_prepare_status_for_test(0);

    assert!(
        result.is_err(),
        "a failed audio-config preparation must fail the load, got {result:?}"
    );
    let layout: serde_json::Value =
        serde_json::from_str(&core.get_project_layout_json()).expect("layout must be JSON");
    let names: Vec<&str> = layout
        .as_array()
        .expect("layout must be an array")
        .iter()
        .filter_map(|track| track["name"].as_str())
        .collect();
    assert!(
        names.contains(&"prior-project"),
        "prior project must stay published after a rolled-back load, got {names:?}"
    );
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(format!("{path}.control-room.json"));
    let _ = std::fs::remove_file(format!("{path}.midi-events.json"));
}
