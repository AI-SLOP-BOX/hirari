

#[cfg(test)]
mod staged_aux_plane_tests {
    use super::*;

    #[test]
    fn staged_aux_planes_publish_copy_and_respect_the_freshness_gate() {
        // Unique track id: the registry is process-wide and other
        // tests/engine instances share it.
        let track_id = 900_000 + (std::process::id() % 10_000);
        let plugin_index = 3;
        let mut left = [7.0f32; 4];
        let mut right = [8.0f32; 4];

        // No preallocation (slot never ENABLEd): publish is a no-op
        // and copies refuse without touching the buffers.
        publish_staged_aux_planes(track_id, plugin_index, &mut |out| {
            out[0][0][..4].copy_from_slice(&[0.1, 0.2, 0.3, 0.4]);
            1
        });
        assert!(!copy_staged_aux_plane(
            track_id,
            plugin_index,
            0,
            0,
            &mut left,
            &mut right
        ));
        assert_eq!(left, [7.0; 4]);

        preallocate_staged_aux_planes(track_id, plugin_index);
        let before = current_staged_aux_sequence();
        // Preallocated but never published: still refused.
        assert!(!copy_staged_aux_plane(
            track_id,
            plugin_index,
            0,
            before,
            &mut left,
            &mut right
        ));

        publish_staged_aux_planes(track_id, plugin_index, &mut |out| {
            out[0][0][..4].copy_from_slice(&[0.1, 0.2, 0.3, 0.4]);
            out[0][1][..4].copy_from_slice(&[-0.1, -0.2, -0.3, -0.4]);
            out[1][0][..4].copy_from_slice(&[5.0, 6.0, 7.0, 8.0]);
            out[1][1][..4].copy_from_slice(&[-5.0, -6.0, -7.0, -8.0]);
            2
        });
        // A gate sampled before the publish admits the fresh planes...
        assert!(copy_staged_aux_plane(
            track_id,
            plugin_index,
            0,
            before,
            &mut left,
            &mut right
        ));
        assert_eq!(left, [0.1, 0.2, 0.3, 0.4]);
        assert_eq!(right, [-0.1, -0.2, -0.3, -0.4]);
        assert!(copy_staged_aux_plane(
            track_id,
            plugin_index,
            1,
            before,
            &mut left,
            &mut right
        ));
        assert_eq!(left, [5.0, 6.0, 7.0, 8.0]);
        // ...a gate sampled at/after the publish refuses them (the
        // muted/bypassed source path: no new publish this block)...
        let after = current_staged_aux_sequence();
        assert!(!copy_staged_aux_plane(
            track_id,
            plugin_index,
            0,
            after,
            &mut left,
            &mut right
        ));
        assert_eq!(left, [5.0, 6.0, 7.0, 8.0], "refused copy leaves buffers");
        // ...and an unstaged bus refuses even when fresh.
        assert!(!copy_staged_aux_plane(
            track_id,
            plugin_index,
            2,
            before,
            &mut left,
            &mut right
        ));
    }

    /// Serializes the fake-worker tests below: they all point the
    /// process-wide `HIRARI_PLUGIN_HOST_BIN` env var at their own
    /// script, and the probe thread resolves it at run time.
    static PROBE_ENV_LOCK: Mutex<()> = Mutex::new(());

    fn lock_probe_env() -> MutexGuard<'static, ()> {
        PROBE_ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn gain_parameter() -> crate::plugin_parameters::PluginParameter {
        crate::plugin_parameters::PluginParameter {
            id: 401,
            name: "Gain".to_owned(),
            unit: String::new(),
            min: 0.0,
            max: 1.0,
            default: 0.5,
            automatable: true,
            read_only: false,
        }
    }

    #[test]
    fn parameter_probe_claims_once_and_caches_failure_as_empty() {
        // Success path: one claim, pending reads refuse a second
        // claim, a stale generation cannot complete, the current
        // generation fills the cache, and no new claim is possible.
        let mut state = DiscoveredParametersState::new();
        let generation = state.claim_probe().expect("first caller claims");
        assert_eq!(state.claim_probe(), None, "pending probe is not duplicated");
        assert!(!state.complete_probe(generation + 1, vec![gain_parameter()]));
        assert_eq!(state.cached(), None);
        assert!(state.complete_probe(generation, vec![gain_parameter()]));
        assert_eq!(state.cached(), Some(vec![gain_parameter()]));
        assert_eq!(state.claim_probe(), None, "completed cache never re-probes");

        // Failure path (today's semantics): an empty completion is
        // cached as the answer, so paint never respawns a loop.
        let mut failed = DiscoveredParametersState::new();
        let generation = failed.claim_probe().expect("first caller claims");
        assert!(failed.complete_probe(generation, Vec::new()));
        assert_eq!(failed.cached(), Some(Vec::new()));
        assert_eq!(failed.claim_probe(), None);
    }

    /// Round-17 P2-3: with a fake worker that sleeps on `--params`,
    /// the paint-path read (`ChainNode::parameter_controls`, the
    /// callee behind `get_plugin_parameter_controls`) returns at
    /// once with the not-yet-known empty answer, spawns exactly one
    /// background probe, and the parameters appear on a later poll
    /// once the worker answers. The fake worker only answers for
    /// this test's marker plugin path and delegates every other
    /// path to the previously configured worker (if any), mirroring
    /// the catalog probe tests' env seam.
    #[cfg(unix)]
    #[test]
    fn parameter_discovery_never_probes_on_the_caller_thread() {
        let _env_guard = lock_probe_env();
        use std::os::unix::fs::PermissionsExt;
        use std::time::{Duration, Instant};

        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let unique = format!("{}-{nonce}", std::process::id());
        let script = std::env::temp_dir().join(format!("hirari-async-probe-{unique}.sh"));
        let counter = std::env::temp_dir().join(format!("hirari-async-probe-count-{unique}"));
        let previous_worker = std::env::var_os("HIRARI_PLUGIN_HOST_BIN");
        let delegation = match previous_worker.as_ref() {
            Some(previous) if !previous.is_empty() => format!(
                "exec '{}' \"$@\"",
                previous.to_string_lossy().replace('\'', "'\\''")
            ),
            _ => "exit 1".to_owned(),
        };
        let template = r##"#!/bin/sh
case "$2" in
*hirari-async-probe-fixture*) printf x >> '__COUNTER__'; sleep 1; printf '{"parameters":[{"id":401,"name":"Gain","unit":"","min":0,"max":1,"default":0.5,"flags":0}]}' ;;
*) __DELEGATION__ ;;
esac
"##;
        std::fs::write(
            &script,
            template
                .replace("__COUNTER__", &counter.display().to_string())
                .replace("__DELEGATION__", &delegation),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::env::set_var("HIRARI_PLUGIN_HOST_BIN", &script);

        let plugin_path =
            format!("{}/hirari-async-probe-fixture-{unique}.clap", std::env::temp_dir().display());
        let node = SandboxNode::new(plugin_path.as_bytes(), 48_000.0, 128);
        let chain = crate::effect_chain_nodes::ChainNode::sandbox(node);

        let started = Instant::now();
        let first = chain.parameter_controls(crate::effect_chain_nodes::SANDBOX_KIND);
        let first_elapsed = started.elapsed();

        // Poll like paint would: the background probe fills the same
        // cache and the controls appear without any caller wait.
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut polled = Vec::new();
        while Instant::now() < deadline {
            polled = chain.parameter_controls(crate::effect_chain_nodes::SANDBOX_KIND);
            if !polled.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // Extra paints after completion must not respawn the probe.
        for _ in 0..3 {
            let _ = chain.parameter_controls(crate::effect_chain_nodes::SANDBOX_KIND);
        }
        let seeded_default = chain.sandbox_node().map(|node| node.parameter(401));
        let probe_invocations =
            std::fs::read(&counter).map(|bytes| bytes.len()).unwrap_or(0);

        match previous_worker {
            Some(previous) => std::env::set_var("HIRARI_PLUGIN_HOST_BIN", previous),
            None => std::env::remove_var("HIRARI_PLUGIN_HOST_BIN"),
        }
        drop(chain);
        let _ = std::fs::remove_file(&script);
        let _ = std::fs::remove_file(&counter);

        assert!(
            first_elapsed < Duration::from_millis(200),
            "first paint read took {first_elapsed:?} while the fake worker sleeps 1s"
        );
        assert!(first.is_empty(), "pending probe answers empty, never blocks");
        assert_eq!(probe_invocations, 1, "exactly one background probe spawned");
        assert_eq!(polled.len(), 1, "parameters appear after poll");
        assert_eq!(polled[0].id, 401);
        assert_eq!(polled[0].name, "Gain");
        assert_eq!(
            seeded_default,
            Some(0.5),
            "background completion seeds the probe default like the old inline probe"
        );
    }

    /// Round-18 P2-1: a user/restored value remembered while the
    /// probe is in flight must survive probe completion; only
    /// absent parameters are seeded with the factory default. The
    /// live realtime queue entry written by `set_parameter` is
    /// untouched by completion (it only ever seeds the snapshot).
    #[test]
    fn probe_completion_never_overwrites_a_user_value() {
        let node = SandboxNode::new(b"builtin://passthrough", 48_000.0, 128);
        node.set_parameter(401, 0.9, 0);
        assert_eq!(node.parameter(401), 0.9);
        assert_eq!(
            node.host.parameters.write.load(Ordering::Relaxed),
            1,
            "set_parameter enqueued the live change"
        );

        let generation = lock_discovered_parameters(&node.parameters)
            .claim_probe()
            .expect("first caller claims");
        let mut second = gain_parameter();
        second.id = 402;
        second.default = 0.25;
        let accepted = complete_parameter_probe(
            &node.parameters,
            &Arc::downgrade(&node.host),
            generation,
            vec![gain_parameter(), second.clone()],
        );
        assert!(accepted, "current generation fills the cache");
        // Tolerance: the value round-trips through normalized f32
        // storage ((0.9-0)/(2-0) and back), which is not bit-exact.
        assert!(
            (node.parameter(401) - 0.9).abs() < 1.0e-6,
            "user/restored value wins over the probe default (got {})",
            node.parameter(401)
        );
        assert_eq!(
            node.parameter(402),
            0.25,
            "absent parameters are still seeded with the probe default"
        );
        assert_eq!(
            lock_discovered_parameters(&node.parameters).cached(),
            Some(vec![gain_parameter(), second])
        );

        // The live queue slot still holds the user's change, unread.
        assert_eq!(node.host.parameters.read.load(Ordering::Relaxed), 0);
        assert_eq!(node.host.parameters.write.load(Ordering::Relaxed), 1);
        // SAFETY: single producer (this test thread via set_parameter);
        // the worker was never started, so no consumer can race slot 0.
        let queued = unsafe { std::ptr::read(node.host.parameters.slots[0].get()) };
        assert_eq!(queued.parameter_id, 401);
        assert!(
            (queued.value - 0.9).abs() < 1.0e-6,
            "queued user value survives probe completion (got {})",
            queued.value
        );
    }

    /// Round-18 P3-4 (helper path): once the host is dropped, the
    /// `Weak` upgrade fails and completion neither seeds nor fills
    /// the cache — the generation stays pending in the orphaned
    /// cache state nobody can read.
    #[test]
    fn probe_completion_with_dropped_host_skips_seed_and_fill() {
        let node = SandboxNode::new(b"builtin://passthrough", 48_000.0, 128);
        let cache = Arc::clone(&node.parameters);
        let generation = lock_discovered_parameters(&cache)
            .claim_probe()
            .expect("first caller claims");
        let weak = Arc::downgrade(&node.host);
        assert!(weak.upgrade().is_some(), "host alive while the node lives");

        drop(node);
        assert!(
            weak.upgrade().is_none(),
            "no Arc clone retains the host after the node is gone"
        );
        assert!(
            !complete_parameter_probe(&cache, &weak, generation, vec![gain_parameter()]),
            "dropped-host completion is not accepted"
        );
        let guard = lock_discovered_parameters(&cache);
        assert_eq!(guard.cached(), None, "cache fill skipped");
        assert_eq!(
            guard.pending_generation,
            Some(generation),
            "generation left pending in the orphaned cache"
        );
    }

    /// Round-18 P3-4 (thread path, fake-worker seam): dropping the
    /// node while the `--params` probe sleeps must release the host
    /// immediately — the probe thread's `Weak` does not retain it —
    /// and the later completion must skip seeding and cache fill.
    #[cfg(unix)]
    #[test]
    fn dropped_node_releases_host_while_probe_is_in_flight() {
        let _env_guard = lock_probe_env();
        use std::os::unix::fs::PermissionsExt;
        use std::time::Duration;

        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let unique = format!("{}-{nonce}", std::process::id());
        let script = std::env::temp_dir().join(format!("hirari-async-probe-drop-{unique}.sh"));
        let previous_worker = std::env::var_os("HIRARI_PLUGIN_HOST_BIN");
        let delegation = match previous_worker.as_ref() {
            Some(previous) if !previous.is_empty() => format!(
                "exec '{}' \"$@\"",
                previous.to_string_lossy().replace('\'', "'\\''")
            ),
            _ => "exit 1".to_owned(),
        };
        let template = r##"#!/bin/sh
case "$2" in
*hirari-async-probe-dropped-fixture*) sleep 1; printf '{"parameters":[{"id":401,"name":"Gain","unit":"","min":0,"max":1,"default":0.5,"flags":0}]}' ;;
*) __DELEGATION__ ;;
esac
"##;
        std::fs::write(&script, template.replace("__DELEGATION__", &delegation)).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::env::set_var("HIRARI_PLUGIN_HOST_BIN", &script);

        let plugin_path = format!(
            "{}/hirari-async-probe-dropped-fixture-{unique}.clap",
            std::env::temp_dir().display()
        );
        let node = SandboxNode::new(plugin_path.as_bytes(), 48_000.0, 128);
        let cache = Arc::clone(&node.parameters);
        let weak = Arc::downgrade(&node.host);
        assert!(node.discovered_parameters().is_empty(), "probe spawns in background");
        let generation = lock_discovered_parameters(&cache).pending_generation;

        drop(node);
        let host_released_early = weak.upgrade().is_none();

        // Let the sleeping fake worker answer and the probe thread
        // run its completion (which must take the Weak-gone path).
        std::thread::sleep(Duration::from_secs(2));
        let cached_after = lock_discovered_parameters(&cache).cached();
        let pending_after = lock_discovered_parameters(&cache).pending_generation;

        match previous_worker {
            Some(previous) => std::env::set_var("HIRARI_PLUGIN_HOST_BIN", previous),
            None => std::env::remove_var("HIRARI_PLUGIN_HOST_BIN"),
        }
        let _ = std::fs::remove_file(&script);

        assert!(
            host_released_early,
            "probe thread must not retain the host for the probe duration"
        );
        assert_eq!(cached_after, None, "dropped-host completion skips the cache fill");
        assert_eq!(pending_after, generation, "generation left pending, never filled");
    }

    /// Round-20 S2: a panic in the probe body must complete the
    /// claimed generation empty instead of stranding it pending —
    /// on a live node `pending_generation` would otherwise block
    /// every later probe forever. No production panic seam exists
    /// today (the parse is fail-open and the probed values are
    /// plain data with no user code), so the panic is injected
    /// through the probe closure that `run_parameter_probe`
    /// guards; the recovery path exercised is the production one.
    /// A user value remembered before the probe is untouched and
    /// nothing is seeded on the panic path; with the host gone the
    /// recovery keeps the Weak-skip semantics (orphaned cache left
    /// pending, exactly like a normal dropped-host completion).
    #[test]
    fn panicking_probe_body_completes_generation_empty() {
        let node = SandboxNode::new(b"builtin://passthrough", 48_000.0, 128);
        node.set_parameter(401, 0.9, 0);
        let generation = lock_discovered_parameters(&node.parameters)
            .claim_probe()
            .expect("first caller claims");
        let weak = Arc::downgrade(&node.host);

        run_parameter_probe(&node.parameters, &weak, generation, || {
            panic!("injected probe panic");
        });

        let mut guard = lock_discovered_parameters(&node.parameters);
        assert_eq!(
            guard.pending_generation, None,
            "panic must not strand the generation pending"
        );
        assert_eq!(
            guard.cached(),
            Some(Vec::new()),
            "panic completes with the empty failure answer"
        );
        assert_eq!(guard.claim_probe(), None, "completed generation never re-probes");
        drop(guard);
        assert!(
            (node.parameter(401) - 0.9).abs() < 1.0e-6,
            "user value survives a panicking probe (got {})",
            node.parameter(401)
        );
        assert_eq!(node.parameter(402), 0.0, "panic path seeds nothing");

        // Dropped host: the panic recovery goes through the same
        // completion path, so the Weak upgrade fails and neither
        // seeding nor the cache fill happens.
        let dropped = SandboxNode::new(b"builtin://passthrough", 48_000.0, 128);
        let cache = Arc::clone(&dropped.parameters);
        let dropped_generation = lock_discovered_parameters(&cache)
            .claim_probe()
            .expect("first caller claims");
        let dropped_weak = Arc::downgrade(&dropped.host);
        drop(dropped);
        run_parameter_probe(&cache, &dropped_weak, dropped_generation, || {
            panic!("injected probe panic after host drop");
        });
        let guard = lock_discovered_parameters(&cache);
        assert_eq!(guard.cached(), None, "dropped-host panic recovery skips the fill");
        assert_eq!(
            guard.pending_generation,
            Some(dropped_generation),
            "generation left pending in the orphaned cache"
        );
    }

    /// Round-20 S2 (real thread path): a fake worker answering
    /// `--params` with malformed output completes the generation
    /// empty via the fail-open parse — no panic occurs on this
    /// path, so this pins the empty completion (pending cleared,
    /// exactly one spawn, nothing seeded) that the panic arm
    /// mirrors, rather than the guard itself.
    #[cfg(unix)]
    #[test]
    fn malformed_probe_output_completes_generation_empty() {
        let _env_guard = lock_probe_env();
        use std::os::unix::fs::PermissionsExt;
        use std::time::{Duration, Instant};

        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let unique = format!("{}-{nonce}", std::process::id());
        let script =
            std::env::temp_dir().join(format!("hirari-async-probe-malformed-{unique}.sh"));
        let counter =
            std::env::temp_dir().join(format!("hirari-async-probe-malformed-count-{unique}"));
        let previous_worker = std::env::var_os("HIRARI_PLUGIN_HOST_BIN");
        let delegation = match previous_worker.as_ref() {
            Some(previous) if !previous.is_empty() => format!(
                "exec '{}' \"$@\"",
                previous.to_string_lossy().replace('\'', "'\\''")
            ),
            _ => "exit 1".to_owned(),
        };
        let template = r##"#!/bin/sh
case "$2" in
*hirari-async-probe-malformed-fixture*) printf x >> '__COUNTER__'; printf 'not json {{{' ;;
*) __DELEGATION__ ;;
esac
"##;
        std::fs::write(
            &script,
            template
                .replace("__COUNTER__", &counter.display().to_string())
                .replace("__DELEGATION__", &delegation),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::env::set_var("HIRARI_PLUGIN_HOST_BIN", &script);

        let plugin_path = format!(
            "{}/hirari-async-probe-malformed-fixture-{unique}.clap",
            std::env::temp_dir().display()
        );
        let node = SandboxNode::new(plugin_path.as_bytes(), 48_000.0, 128);
        assert!(node.discovered_parameters().is_empty(), "probe spawns in background");

        // Poll the cache like paint would until the background
        // probe completes the generation (empty on malformed
        // output, indistinguishable from pending via the public
        // empty answer alone).
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut completed = None;
        while Instant::now() < deadline {
            let guard = lock_discovered_parameters(&node.parameters);
            if let Some(cached) = guard.cached() {
                completed = Some((cached, guard.pending_generation));
                break;
            }
            drop(guard);
            std::thread::sleep(Duration::from_millis(10));
        }
        // Reads after completion must not respawn the probe.
        let _ = node.discovered_parameters();
        let probe_invocations =
            std::fs::read(&counter).map(|bytes| bytes.len()).unwrap_or(0);
        let seeded = node.parameter(401);

        match previous_worker {
            Some(previous) => std::env::set_var("HIRARI_PLUGIN_HOST_BIN", previous),
            None => std::env::remove_var("HIRARI_PLUGIN_HOST_BIN"),
        }
        drop(node);
        let _ = std::fs::remove_file(&script);
        let _ = std::fs::remove_file(&counter);

        assert_eq!(
            completed,
            Some((Vec::new(), None)),
            "malformed probe output completes the generation empty"
        );
        assert_eq!(probe_invocations, 1, "exactly one background probe spawned");
        assert_eq!(seeded, 0.0, "malformed output seeds no defaults");
    }
}
