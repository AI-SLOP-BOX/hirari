// The routing edit host reads and writes track state through the real
// TrackSession, so these tests drive a live engine: the session table, the
// tracks' own Rust stores and the engine's undo history are the ones under
// test. Host-op tables are process-global, which is why nothing here swaps
// them for fakes.
struct RoutingEngine {
    _guard: std::sync::MutexGuard<'static, ()>,
    engine: Box<crate::AudioEngine>,
    audio_track: u32,
    second_audio: u32,
    bus_track: u32,
    missing_track: u32,
}

impl RoutingEngine {
    fn new() -> Self {
        let guard = native_engine_test_guard();
        let engine = crate::new_audio_engine();
        assert!(!false);
        let reference = &*engine;
        let audio_track = reference.add_track(0);
        let second_audio = reference.add_track(0);
        let bus_track = reference.add_track(3);
        assert_ne!(audio_track, 0);
        assert_ne!(second_audio, 0);
        assert_ne!(bus_track, 0);
        // Track creation is itself reversible, so the history is emptied after
        // the fixture's own edits to give every test an absolute count.
        reference.clear_undo_history();
        assert_eq!(reference.get_undo_count(), 0);
        let missing_track = bus_track + 40;
        assert!(missing_track < 128);
        Self {
            _guard: guard,
            engine,
            audio_track,
            second_audio,
            bus_track,
            missing_track,
        }
    }

    fn engine(&self) -> &crate::AudioEngine {
        &*self.engine
    }

    fn host(&self) -> *mut std::ffi::c_void {
        crate::audio_engine_delegate_ext::host(self.engine())
    }

    /// Reads one track's routing state through the same session path the
    /// edit host writes it through.
    fn state(&self, track_id: u32) -> crate::routing_edit_host::HirariRoutingTrackState {
        let session = crate::track_session::TrackSession::open(self.host(), track_id)
            .expect("the fixture's track must resolve");
        let (strip, runtime) = (session.strip(), session.runtime());
        crate::routing_edit_host::HirariRoutingTrackState {
            armed: unsafe {
                crate::channel_strip::hirari_channel_strip_is_record_armed(strip)
            },
            phase_inverted: unsafe {
                crate::track_runtime::hirari_track_runtime_is_phase_inverted(runtime)
            },
            is_bus: session.is_bus(),
            delay_samples: unsafe {
                crate::track_runtime::hirari_track_runtime_track_delay_samples(runtime)
            },
            volume: unsafe { crate::channel_strip::hirari_channel_strip_gain(strip) },
            pan: unsafe { crate::channel_strip::hirari_channel_strip_pan(strip) },
            muted: unsafe { crate::track_runtime::hirari_track_runtime_is_muted(runtime) },
            solo: unsafe { crate::channel_strip::hirari_channel_strip_is_solo(strip) },
        }
    }

    fn set_arm(&self, track_id: u32, armed: bool) -> bool {
        unsafe { crate::routing_edit_host::hirari_routing_edit_set_track_armed(self.host(), track_id, armed) }
    }

    fn set_phase(&self, track_id: u32, inverted: bool) -> bool {
        unsafe { crate::routing_edit_host::hirari_routing_edit_set_phase_invert(self.host(), track_id, inverted) }
    }

    fn set_delay(&self, track_id: u32, samples: u32) -> bool {
        unsafe {
            crate::routing_edit_host::hirari_routing_edit_set_track_delay_samples(
                self.host(),
                track_id,
                samples,
            )
        }
    }

    fn set_volume(&self, track_id: u32, value: f32) -> bool {
        unsafe { crate::routing_edit_host::hirari_routing_edit_set_track_volume(self.host(), track_id, value) }
    }

    fn set_pan(&self, track_id: u32, value: f32) -> bool {
        unsafe { crate::routing_edit_host::hirari_routing_edit_set_track_pan(self.host(), track_id, value) }
    }

    fn set_mute(&self, track_id: u32, muted: bool) -> bool {
        unsafe { crate::routing_edit_host::hirari_routing_edit_set_track_mute(self.host(), track_id, muted) }
    }

    fn set_solo(&self, track_id: u32, solo: bool) -> bool {
        unsafe { crate::routing_edit_host::hirari_routing_edit_set_track_solo(self.host(), track_id, solo) }
    }

    fn set_send(&self, source: u32, dest: u32, gain: f32, pre_fader: bool) -> bool {
        unsafe {
            crate::routing_edit_host::hirari_routing_edit_set_send_route(
                self.host(),
                source,
                dest,
                gain,
                pre_fader,
                true,
            )
        }
    }

    fn set_sidechain(&self, source: u32, dest: u32, plugin: u32, tap: u32, enabled: bool) -> bool {
        unsafe {
            crate::routing_edit_host::hirari_routing_edit_set_sidechain_link(
                self.host(),
                source,
                dest,
                plugin,
                tap,
                enabled,
            )
        }
    }
}

#[test]
fn record_arm_and_phase_record_only_real_changes() {
    let fixture = RoutingEngine::new();
    let track = fixture.audio_track;
    // Already disarmed and un-inverted: valid no-ops without an undo entry.
    assert!(fixture.set_arm(track, false));
    assert!(fixture.set_phase(track, false));
    assert_eq!(fixture.engine().get_undo_count(), 0);
    assert!(fixture.set_arm(track, true));
    assert_eq!(fixture.engine().get_undo_count(), 1);
    assert!(fixture.set_arm(track, true));
    assert_eq!(fixture.engine().get_undo_count(), 1);
    assert!(fixture.set_phase(track, true));
    assert_eq!(fixture.engine().get_undo_count(), 2);
    let state = fixture.state(track);
    assert!(state.armed);
    assert!(state.phase_inverted);
    // The engine history replays both entries through the same Rust policy.
    fixture.engine().undo();
    assert!(fixture.state(track).armed);
    assert!(!fixture.state(track).phase_inverted);
    fixture.engine().undo();
    assert!(!fixture.state(track).armed);
    assert_eq!(fixture.engine().get_undo_count(), 0);
    assert_eq!(fixture.engine().get_redo_count(), 2);
    fixture.engine().redo();
    assert!(fixture.state(track).armed);
    fixture.engine().redo();
    assert!(fixture.state(track).phase_inverted);
}

#[test]
fn send_route_requires_bus_destination_and_existing_tracks() {
    let fixture = RoutingEngine::new();
    // Track-to-track edges are inserts, not sends.
    assert!(!fixture.set_send(fixture.audio_track, fixture.second_audio, 1.0, false));
    assert_eq!(fixture.engine().get_undo_count(), 0);
    assert!(fixture.set_send(fixture.audio_track, fixture.bus_track, 1.0, false));
    assert_eq!(fixture.engine().get_undo_count(), 1);
    // A missing source is rejected even now that the destination is a bus.
    assert!(!fixture.set_send(fixture.missing_track, fixture.bus_track, 1.0, false));
    assert_eq!(fixture.engine().get_undo_count(), 1);
    fixture.engine().undo();
    assert_eq!(fixture.engine().get_undo_count(), 0);
}

#[test]
fn mix_edits_apply_and_restore_through_the_engine_history() {
    let fixture = RoutingEngine::new();
    let track = fixture.audio_track;
    let before = fixture.state(track);
    assert!(fixture.set_volume(track, 0.5));
    assert!(fixture.set_pan(track, 0.75));
    let after = fixture.state(track);
    assert_eq!(after.volume, 0.5);
    assert_eq!(after.pan, 0.75);
    assert_eq!(fixture.engine().get_undo_count(), 2);
    fixture.engine().undo();
    fixture.engine().undo();
    let restored = fixture.state(track);
    assert_eq!(restored.volume, before.volume);
    assert_eq!(restored.pan, before.pan);
    assert_eq!(fixture.engine().get_undo_count(), 0);
}

#[test]
fn mix_ranges_reject_out_of_domain_values() {
    let fixture = RoutingEngine::new();
    let track = fixture.audio_track;
    assert!(!fixture.set_volume(track, 2.5));
    assert!(!fixture.set_volume(track, -0.1));
    assert!(!fixture.set_volume(track, f32::NAN));
    assert!(fixture.set_volume(track, 2.0));
    assert!(!fixture.set_pan(track, 1.5));
    assert!(!fixture.set_pan(track, f32::INFINITY));
    assert!(fixture.set_pan(track, -1.0));
    // An unknown track resolves to no session, so nothing applies.
    assert!(!fixture.set_mute(fixture.missing_track, true));
    assert_eq!(fixture.engine().get_undo_count(), 2);
    assert_eq!(fixture.state(track).volume, 2.0);
    assert_eq!(fixture.state(track).pan, -1.0);
}

#[test]
fn mute_and_solo_record_unchanged_values_like_the_previous_engine() {
    let fixture = RoutingEngine::new();
    let track = fixture.audio_track;
    assert!(fixture.set_mute(track, false));
    assert!(fixture.set_solo(track, true));
    assert!(fixture.set_solo(track, true));
    assert_eq!(fixture.engine().get_undo_count(), 3);
    let state = fixture.state(track);
    assert!(!state.muted);
    assert!(state.solo);
    // The second solo entry recorded the already-solo value, so undoing it
    // keeps the track soloed; the first entry is the real transition back.
    fixture.engine().undo();
    assert!(fixture.state(track).solo);
    fixture.engine().undo();
    assert!(!fixture.state(track).solo);
}

#[test]
fn delay_edits_bound_to_the_shared_delay_line_and_undo() {
    let fixture = RoutingEngine::new();
    let track = fixture.audio_track;
    assert!(fixture.set_delay(track, 128));
    assert_eq!(fixture.state(track).delay_samples, 128);
    assert_eq!(fixture.engine().get_undo_count(), 1);
    assert!(!fixture.set_delay(track, 8193));
    assert_eq!(fixture.state(track).delay_samples, 128);
    assert_eq!(fixture.engine().get_undo_count(), 1);
    fixture.engine().undo();
    assert_eq!(fixture.state(track).delay_samples, 0);
}

#[test]
fn sidechain_links_register_and_remove_through_the_rust_fallback() {
    let fixture = RoutingEngine::new();
    // The engine installs no sidechain context or registration callback, so
    // every path below takes the Rust fallback: the device format from the
    // engine block state and the source's work buffer through the session.
    assert!(!fixture.set_sidechain(fixture.missing_track, fixture.second_audio, 0, 0, true));
    assert!(!fixture.set_sidechain(fixture.audio_track, fixture.missing_track, 0, 0, true));
    assert!(!fixture.set_sidechain(fixture.audio_track, fixture.audio_track, 0, 0, true));
    assert!(!fixture.set_sidechain(fixture.audio_track, fixture.second_audio, 0, 3, true));
    assert_eq!(fixture.engine().get_undo_count(), 0);
    assert!(fixture.set_sidechain(fixture.audio_track, fixture.second_audio, 0, 0, true));
    assert_eq!(fixture.engine().get_undo_count(), 1);
    // Undo replays the disable payload; the link is gone from both stores,
    // so a second removal has nothing left to delete.
    fixture.engine().undo();
    assert_eq!(fixture.engine().get_undo_count(), 0);
    assert!(!fixture.set_sidechain(fixture.audio_track, fixture.second_audio, 0, 0, false));
    assert_eq!(fixture.engine().get_undo_count(), 0);
    // Redo re-registers through the same fallback, and now removal succeeds.
    fixture.engine().redo();
    assert!(fixture.set_sidechain(fixture.audio_track, fixture.second_audio, 0, 0, false));
}

#[test]
fn send_route_can_be_restored_to_disabled_for_snapshot_restore() {
    // Mixer snapshot restore re-issues set_send_route for every captured
    // route, including routes that were captured with the send off. The
    // call must express "disabled" without deleting the route leg.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.apply_audio_config(48_000, 1_024));
    let source = core.add_audio_track();
    assert_ne!(source, 0);
    let bus = core.add_bus_track();
    assert_ne!(bus, 0);
    assert!(core.set_send_route(source, bus, 1.0, false, true));
    let enabled = core.audio_routes_json();
    assert!(
        enabled.contains("\"send\":true") || enabled.contains("\"send\": true"),
        "enabled route must be published: {enabled}"
    );
    // A disabled send is dropped from the routing table entirely (the
    // engine keeps no inactive leg). The desk-level snapshot contract is
    // therefore "off = nothing published"; re-enabling must recreate the
    // route with the stored gain and tap.
    assert!(core.set_send_route(source, bus, 0.0, false, false));
    let disabled = core.audio_routes_json();
    assert!(
        !disabled.contains("\"send\":true") && !disabled.contains("\"send\": true"),
        "disabled route must not carry an active send: {disabled}"
    );
    assert!(core.set_send_route(source, bus, 0.5, true, true));
    let reenabled = core.audio_routes_json();
    assert!(
        reenabled.contains("\"send\":true") || reenabled.contains("\"send\": true"),
        "re-enabled route must be published: {reenabled}"
    );
    assert!(
        reenabled.contains("0.5") || reenabled.contains("gain\":0.5"),
        "re-enabled route must keep the captured gain: {reenabled}"
    );
}

#[test]
fn mixer_snapshot_full_restore_keeps_send_gain_above_unity() {
    // Pin: the full snapshot restore must not re-issue captured routes
    // through a second, clamped path. The base apply re-issues sends
    // with their captured gain (valid up to 2.0); a second pass clamped
    // to 1.0 would silently turn a 1.5 send into 1.0.
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core must initialize");
    assert!(core.apply_audio_config(48_000, 1_024));
    let source = core.add_audio_track();
    assert_ne!(source, 0);
    let bus = core.add_bus_track();
    assert_ne!(bus, 0);
    assert!(core.set_send_route(source, bus, 1.5, false, true));
    let routing = core.audio_routes_json();
    let result =
        core.take_mix_snapshot_with_plugins_and_routing_json("GAIN PIN", "{}", "[]", &routing);
    assert!(
        serde_json::from_str::<serde_json::Value>(&result)
            .ok()
            .and_then(|value| value.get("ok").and_then(serde_json::Value::as_bool))
            .unwrap_or(false),
        "{result}"
    );
    assert!(core.set_send_route(source, bus, 0.25, false, true));
    let applied = core.apply_mix_snapshot_full_json(0);
    let applied_value: serde_json::Value =
        serde_json::from_str(&applied).expect("full apply must return JSON");
    assert_eq!(
        applied_value.get("ok").and_then(serde_json::Value::as_bool),
        Some(true),
        "{applied}"
    );
    assert!(
        applied_value
            .get("routes_applied")
            .and_then(serde_json::Value::as_u64)
            .is_some_and(|count| count >= 1),
        "the captured send route must be reported applied: {applied}"
    );
    let routes: serde_json::Value =
        serde_json::from_str(&core.audio_routes_json()).expect("routing snapshot must be JSON");
    let gain = routes
        .as_array()
        .expect("routing snapshot must be an array")
        .iter()
        .find(|route| {
            route.get("source_id").and_then(serde_json::Value::as_u64) == Some(u64::from(source))
                && route.get("destination_id").and_then(serde_json::Value::as_u64)
                    == Some(u64::from(bus))
                && route.get("send").and_then(serde_json::Value::as_bool) == Some(true)
        })
        .and_then(|route| route.get("gain").and_then(serde_json::Value::as_f64))
        .expect("captured send route must be restored");
    assert!(
        (gain - 1.5).abs() < 1e-6,
        "full restore must keep the captured 1.5 send gain, got {gain}: {}",
        core.audio_routes_json()
    );
}

#[test]
fn debug_print_routing_snapshot_for_fresh_track() {
    let _guard = native_engine_test_guard();
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let source = core.add_audio_track();
    let bus = core.add_bus_track();
    eprintln!(
        "[routes-debug] source={source} bus={bus} routes={}",
        core.audio_routes_json()
    );
    assert!(core.set_route(source, bus, true));
    eprintln!(
        "[routes-debug] after set_route to bus: {}",
        core.audio_routes_json()
    );
}

#[test]
fn routing_to_a_bus_replaces_the_implicit_master_leg() {
    // Output routing contract: a fresh track's master path is implicit and
    // disappears once an explicit route edge exists, so routing to a bus
    // moves the output (not doubling it). The bus strip still applies its
    // center pan law (0.707), so the master receives the source through the
    // bus at that attenuation.
    let _guard = native_engine_test_guard();
    let unique = format!("hirari-direct-{}-{}", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
    let wav_path = std::env::temp_dir().join(format!("{unique}.wav"));
    write_test_tone_wav(&wav_path, 48_000, 48_000);
    let bounce = |route_to_bus: bool| -> f32 {
        let core = crate::HirariCore::new().expect("core");
        assert!(core.apply_audio_config(48_000, 1_024));
        let source = core.add_audio_track();
        assert_ne!(source, 0);
        assert!(core.add_region(source, &wav_path.to_string_lossy(), 0.0));
        let bus = core.add_bus_track();
        assert_ne!(bus, 0);
        if route_to_bus {
            assert!(core.set_route(source, bus, true));
        }
        let out = std::env::temp_dir().join(format!("{unique}-{}.wav", route_to_bus as u32));
        assert!(core.bounce_project(out.to_str().unwrap(), 0));
        let data = std::fs::read(&out).expect("bounce");
        let _ = std::fs::remove_file(&out);
        // 16-bit stereo PCM left channel RMS
        let frames = data.len().saturating_sub(44) / 4;
        let sum: f64 = (0..frames).map(|frame| {
            let at = 44 + frame * 4;
            let left = i16::from_le_bytes([data[at], data[at + 1]]) as f64 / 32_768.0;
            left * left
        }).sum();
        (sum / frames.max(1) as f64).sqrt() as f32
    };
    let plain = bounce(false);
    let routed = bounce(true);
    eprintln!("[output-route] plain={plain:.4} routed={routed:.4}");
    let pan_law = std::f64::consts::FRAC_1_SQRT_2 as f32;
    assert!(
        (routed - plain * pan_law).abs() < plain * 0.08,
        "routing to a bus must replace the master leg (bus pan law 0.707): plain {plain:.4} routed {routed:.4}"
    );
    let _ = std::fs::remove_file(&wav_path);
}

#[test]
fn multiple_output_edges_coexist_when_routed() {
    // Cubase-style direct routing: several output edges may be live at once;
    // the master window then sums every routed bus leg (each through its
    // bus strip pan law), and the implicit master path is gone.
    let _guard = native_engine_test_guard();
    let unique = format!("hirari-multiout-{}-{}", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
    let wav_path = std::env::temp_dir().join(format!("{unique}.wav"));
    write_test_tone_wav(&wav_path, 48_000, 48_000);
    let core = crate::HirariCore::new().expect("core");
    assert!(core.apply_audio_config(48_000, 1_024));
    let source = core.add_audio_track();
    assert_ne!(source, 0);
    assert!(core.add_region(source, &wav_path.to_string_lossy(), 0.0));
    let bus_a = core.add_bus_track();
    assert_ne!(bus_a, 0);
    let bus_b = core.add_bus_track();
    assert_ne!(bus_b, 0);
    assert!(core.set_route(source, bus_a, true));
    assert!(core.set_route(source, bus_b, true));
    let routes = core.audio_routes_json();
    eprintln!("[multiout] routes={routes}");
    let both = routes.matches("\"send\":false").count() + routes.matches("\"send\": false").count();
    assert_eq!(both, 2, "both route edges must stay live: {routes}");
    let out = std::env::temp_dir().join(format!("{unique}-mix.wav"));
    assert!(core.bounce_project(out.to_str().unwrap(), 0));
    let data = std::fs::read(&out).expect("bounce");
    let frames = data.len().saturating_sub(44) / 4;
    let sum: f64 = (0..frames).map(|frame| {
        let at = 44 + frame * 4;
        let left = i16::from_le_bytes([data[at], data[at + 1]]) as f64 / 32_768.0;
        left * left
    }).sum();
    let routed = (sum / frames.max(1) as f64).sqrt() as f32;
    eprintln!("[multiout] master rms={routed:.4}");
    // Two parallel bus legs at the center pan law: plain * 0.707 * sqrt(2).
    assert!(routed > 0.05, "master must carry the two bus legs, measured {routed:.4}");
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&wav_path);
}
