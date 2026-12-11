//! View cards for the AmeUI shell.
use crate::ameui::*;

/// Parses the `ok` field of a Core JSON result. Substring checks on
/// serialized JSON (`contains("\"ok\":true")`) are brittle against
/// key ordering/spacing, so every success decision goes through here.
/// DSP load as a CPU percentage. Core semantics (see
/// `RuntimeHealthSnapshot::state`): `dsp_load` is a fraction of the
/// audio budget — 1.0 is a full budget and already a Fault, >0.8 is
/// Degraded — so percent is load × 100, clamped to the same 0..=4
/// display range the snapshot publishes. Non-finite loads display 0
/// rather than a fabricated percentage.
fn dsp_cpu_percent(dsp_load: f32) -> f32 {
    if dsp_load.is_finite() {
        dsp_load.clamp(0.0, 4.0) * 100.0
    } else {
        0.0
    }
}

fn json_result_ok(result: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(result)
        .ok()
        .and_then(|value| value["ok"].as_bool())
        .unwrap_or(false)
}

/// Parses `plugin_editor_open_slots_json` (`slots: [[track, slot],
/// …]`, the slots whose saved instance flags the editor open).
/// Malformed entries are skipped, never guessed.
fn parse_plugin_editor_open_slots(json: &str) -> Vec<(u32, u32)> {
    let value: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let Some(slots) = value.get("slots").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    slots
        .iter()
        .filter_map(|slot| {
            let pair = slot.as_array()?;
            let track_id = pair.first()?.as_u64()?;
            let plugin_index = pair.get(1)?.as_u64()?;
            Some((
                u32::try_from(track_id).ok()?,
                u32::try_from(plugin_index).ok()?,
            ))
        })
        .collect()
}

/// Stored-open editor slots already re-attached this session,
/// keyed by core address + project generation + the raw slots
/// envelope: a load bumps the project generation (and recreates
/// the workers), so the set resets even when the envelope text is
/// identical — otherwise reloading the same project in one
/// session would never re-attach (round-25 P1-2). Thread-local in
/// the plugin-strip idiom (the app struct stays untouched here).
thread_local! {
    static ARA_EDITOR_OPEN_PUBLISHED: std::cell::RefCell<(
        usize,
        u64,
        String,
        std::collections::HashSet<(u32, u32)>,
    )> = std::cell::RefCell::new((0, 0, String::new(), std::collections::HashSet::new()));
}

/// Resolves the host native parent window handle through AmeUI's
/// typed primary-platform handle (#107): X11 Window ID (or Wayland
/// surface) on Linux, NSView pointer on macOS, via
/// `WindowManager::primary_platform_handle().as_u64()`. Returns 0
/// when no native window is registered (the headless test harness)
/// or the platform has no mapping here.
fn native_editor_parent_handle() -> u64 {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        ame_ui::app::WindowManager::primary_platform_handle().map_or(0, |handle| handle.as_u64())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        0
    }
}

/// Current backing-scale factor of the primary native window — the
/// same winit `Window::scale_factor` AmeUI itself sanitizes
/// (`valid_scale_factor`: non-finite/non-positive reads as 1.0
/// there; here 0.0 = unknown so the Core setter can ignore it).
/// Returns 0.0 when no native window is registered (headless test
/// harness). The Core side re-validates to `0.25..=8.0` before
/// publishing into the worker mailbox, so this stays a raw read.
fn native_editor_content_scale() -> f64 {
    ame_ui::app::WindowManager::native_window(ame_ui::app::PRIMARY_WINDOW_KEY)
        .map_or(0.0, |window| window.scale_factor())
}

impl HirariAmeApp {
    /// Refreshes the cached native parent handle for editor attach.
    pub(crate) fn refresh_ara_editor_parent(&self) {
        self.ara_editor_parent.set(native_editor_parent_handle());
    }

    /// Publishes the resolved native parent handle to the first
    /// sandbox plug-in slot, once per session. The Core side caches
    /// the handle and restarts that worker so it rebinds and attaches
    /// its native editor view under this window. Afterwards, every
    /// slot whose saved instance flags the editor open (the Core
    /// editor-open stash) gets the same publish once per distinct
    /// slot set, so a reloaded project re-attaches the editors it
    /// was saved with — beyond the first slot — without a manual
    /// ARA PARENT press per slot.
    pub(crate) fn publish_ara_editor_parent(&mut self, core: &hirari_core_bridge::HirariCore) {
        let handle = self.ara_editor_parent.get();
        if handle == 0 {
            return;
        }
        let mut first_slot_published: Option<(u32, u32)> = None;
        if !self.ara_editor_parent_published {
            if let Some(snapshot) = core.sandbox_snapshots().into_iter().next() {
                let result = core.ara2_set_editor_parent_json(
                    snapshot.track_id,
                    snapshot.plugin_index,
                    handle,
                );
                if json_result_ok(&result) {
                    self.ara_editor_parent_published = true;
                    first_slot_published = Some((snapshot.track_id, snapshot.plugin_index));
                }
            }
        }
        let slots_json = core.plugin_editor_open_slots_json();
        let slots = parse_plugin_editor_open_slots(&slots_json);
        if slots.is_empty() {
            return;
        }
        let core_key = core as *const hirari_core_bridge::HirariCore as usize;
        let generation = core.project_generation();
        let pending: Vec<(u32, u32)> = ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
            let mut published = published.borrow_mut();
            if published.0 != core_key || published.1 != generation || published.2 != slots_json {
                published.0 = core_key;
                published.1 = generation;
                published.2 = slots_json.clone();
                published.3.clear();
            }
            slots
                .iter()
                .copied()
                .filter(|slot| !published.3.contains(slot))
                .collect()
        });
        // Bounded restart storm (round-25 P2-4/D3/D4/D5): at most one
        // successful (restarting) publish per poll, and at most two
        // failed attempts — a stale/dead slot must not head-of-line
        // block later slots forever, and N open editors must not
        // freeze the UI thread in N sequential restarts.
        // Already-attached slots (and the legacy first-slot publish
        // above, whose attach completes asynchronously) are marked
        // published without another restart and do not consume the
        // success budget.
        let mut failed_attempts = 0u32;
        for (track_id, plugin_index) in pending {
            if first_slot_published == Some((track_id, plugin_index)) {
                ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
                    published.borrow_mut().3.insert((track_id, plugin_index));
                });
                continue;
            }
            let view_state: serde_json::Value =
                serde_json::from_str(&core.ara2_editor_view_state_json(track_id, plugin_index))
                    .unwrap_or_default();
            if view_state.get("attached").and_then(|value| value.as_bool()) == Some(true) {
                ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
                    published.borrow_mut().3.insert((track_id, plugin_index));
                });
                continue;
            }
            // Scale before parent, mirroring the ARA PARENT button:
            // the parent setter restarts the worker, and the fresh
            // mapping seeds the cached scale for the rebind attach.
            let scale = native_editor_content_scale();
            if scale.is_finite() && scale > 0.0 {
                let _ = core.ara2_set_editor_content_scale_json(track_id, plugin_index, scale);
            }
            let result = core.ara2_set_editor_parent_json(track_id, plugin_index, handle);
            if json_result_ok(&result) {
                ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
                    published.borrow_mut().3.insert((track_id, plugin_index));
                });
                break;
            }
            failed_attempts += 1;
            if failed_attempts >= 2 {
                break;
            }
        }
    }

    /// Publishes the current window content scale to the first
    /// sandbox plug-in slot whenever it changes (monitor move /
    /// DPI change), mirroring the parent auto-publish slot choice.
    /// Called from the poll beside `publish_ara_editor_parent`.
    /// The Core setter caches the sanitized scale and mirrors it
    /// into the live worker mailbox; it never restarts the worker
    /// and never resizes host windows (the plug-in owns child
    /// sizing and answers on its next attach).
    pub(crate) fn publish_ara_editor_content_scale(
        &mut self,
        core: &hirari_core_bridge::HirariCore,
    ) {
        let scale = native_editor_content_scale();
        // Unknown (no native window) or unchanged: nothing to send.
        // The Core range check (0.25..=8.0) is the authority; this
        // pre-check only avoids re-publishing a known value.
        if !scale.is_finite()
            || scale <= 0.0
            || (scale as f32) == self.ara_editor_content_scale_published
        {
            return;
        }
        let Some(snapshot) = core.sandbox_snapshots().into_iter().next() else {
            return;
        };
        let result = core.ara2_set_editor_content_scale_json(
            snapshot.track_id,
            snapshot.plugin_index,
            scale,
        );
        if json_result_ok(&result) {
            self.ara_editor_content_scale_published = scale as f32;
        }
    }

    pub(crate) fn diagnostics_card_view(&self) -> View {
        // Diagnostics card (diagnostics page parity): engine, audio
        // drops/overruns, plugin sandbox health and range overflow.
        // Aboutattribution is intentionally not ported.
        let diagnostics_card = if let Some(core) = &self.core {
            let health = core.runtime_health_snapshot();
            let state = core.runtime_health_status_text();
            let overruns: u32 = core
                .sandbox_snapshots()
                .iter()
                .map(|snapshot| snapshot.mailbox_overruns)
                .sum();
            let drops = core.get_dropped_input_blocks();
            let failures = health.sandbox_failures;
            let watchdog = self.watchdog_trips.get();
            let recover_core = self.core.clone();
            let recover_status = self.status.clone();
            let recover_button = ButtonView::new("RECOVER")
                .action_id("diagnostics.recover")
                .secondary()
                .on_press(move |_| {
                    if let Some(core) = &recover_core {
                        let recovered = core.recover_sandboxed_plugins();
                        recover_status.set(format!(
                            "RECOVERY REQUESTED · {recovered} PLUGIN(S) RECOVERED"
                        ));
                    }
                });
            let cpu = dsp_cpu_percent(health.dsp_load);
            let range_label = if health.audio_range_overflow {
                "RANGE OVERFLOW"
            } else {
                "RANGE OK"
            };
            let ara_info: serde_json::Value =
                serde_json::from_str(&core.ara2_sdk_info_json()).unwrap_or_default();
            let ara_label = if ara_info["vendored"].as_bool() == Some(true) {
                format!(
                    "ARA SDK {} · {} · headers linked · host layout {} ({})",
                    ara_info["api_version"].as_str().unwrap_or("?"),
                    ara_info["license"].as_str().unwrap_or("?"),
                    if ara_info["host_layout_ok"].as_bool() == Some(true) {
                        "OK"
                    } else {
                        "MISMATCH"
                    },
                    if ara_info["verified"].as_bool() == Some(true) {
                        "verified"
                    } else {
                        "unverified"
                    }
                )
            } else {
                "ARA SDK · not vendored (SDK-neutral contract)".to_owned()
            };
            let mut rows = vec![
                View::HStack(vec![
                    icon("cpu"),
                    icon("latency"),
                    View::Text(format!("SYSTEM · {state}")),
                ]),
                View::HStack(vec![
                    View::Caption(format!("CPU {cpu:.0}%")),
                    View::Caption(format!("DROP {drops}")),
                    View::Caption(format!("OVERRUN {overruns}")),
                    View::Caption(format!("FAIL {failures}")),
                    View::Caption(format!("WATCHDOG {watchdog}")),
                    View::Caption(range_label.to_owned()),
                    recover_button.into(),
                ]),
            ];
            rows.push(View::HStack(vec![icon("audio"), View::Caption(ara_label)]));
            let editor_parent = self.ara_editor_parent.get();
            let editor_track = self.piano_track.get();
            let editor_plugin = self.selected_plugin.get();
            let editor_state: serde_json::Value = if editor_track != 0 {
                serde_json::from_str(&core.ara2_editor_view_state_json(editor_track, editor_plugin))
                    .unwrap_or_default()
            } else {
                serde_json::json!({})
            };
            let editor_flag = |key: &str| {
                editor_state
                    .get(key)
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false)
            };
            let editor_size = |key: &str| {
                editor_state
                    .get(key)
                    .and_then(|value| value.as_u64())
                    .unwrap_or(0)
            };
            let editor_scale = editor_state
                .get("content_scale")
                .and_then(|value| value.as_f64())
                .unwrap_or(0.0);
            let editor_label = format!(
                "ARA EDITOR · parent {editor_parent:#x} · avail {} created {} notified {} attached {} · pref {}x{} req {}x{} scale {:.2} dirty {}",
                editor_flag("available"),
                editor_flag("created"),
                editor_flag("selection_notified"),
                editor_flag("attached"),
                editor_size("preferred_width"),
                editor_size("preferred_height"),
                editor_size("requested_width"),
                editor_size("requested_height"),
                editor_scale,
                editor_flag("resize_requested"),
            );
            let parent_core = self.core.clone();
            let parent_status = self.status.clone();
            let parent_state = self.ara_editor_parent.clone();
            let parent_button = ButtonView::new("ARA PARENT")
                .action_id("diagnostics.ara_parent")
                .secondary()
                .on_press(move |_| {
                    let handle = native_editor_parent_handle();
                    parent_state.set(handle);
                    if handle == 0 {
                        parent_status
                            .set("ARA EDITOR PARENT UNAVAILABLE (NO NATIVE WINDOW)".to_owned());
                    } else if let Some(core) = &parent_core {
                        // Publish the scale BEFORE the parent: the
                        // parent setter restarts the worker, and the
                        // fresh mapping seeds the cached scale so the
                        // rebind's attach forwards it to the view.
                        let scale = native_editor_content_scale();
                        if scale.is_finite() && scale > 0.0 {
                            let _ = core.ara2_set_editor_content_scale_json(
                                editor_track,
                                editor_plugin,
                                scale,
                            );
                        }
                        let result =
                            core.ara2_set_editor_parent_json(editor_track, editor_plugin, handle);
                        if json_result_ok(&result) {
                            parent_status.set(format!("ARA EDITOR PARENT SET · {result}"));
                        } else {
                            parent_status.set(format!("ARA EDITOR PARENT FAILED · {result}"));
                        }
                    }
                });
            // ACK RESIZE only while the plug-in has an unacked
            // resizeView request outstanding (dirty flag). Acking
            // clears the dirty flag in the worker mailbox and keeps
            // the requested size as last-known; observing the row
            // never acks implicitly.
            let mut editor_row = vec![icon("audio"), View::Caption(editor_label)];
            if editor_flag("resize_requested") {
                let ack_core = self.core.clone();
                let ack_status = self.status.clone();
                let ack_button = ButtonView::new("ACK RESIZE")
                    .action_id("diagnostics.ara_ack_resize")
                    .secondary()
                    .on_press(move |_| {
                        if let Some(core) = &ack_core {
                            let result =
                                core.ara2_ack_editor_resize_json(editor_track, editor_plugin);
                            if json_result_ok(&result) {
                                ack_status.set(format!("ARA EDITOR RESIZE ACKED · {result}"));
                            } else {
                                ack_status.set(format!("ARA EDITOR RESIZE ACK FAILED · {result}"));
                            }
                        }
                    });
                editor_row.push(ack_button.into());
            }
            editor_row.push(parent_button.into());
            rows.push(View::HStack(editor_row));
            if health.audio_silent_fallback
                || matches!(health.audio_driver_status, "start-failed" | "unavailable")
            {
                rows.push(View::Caption(
                    "No audio path — check device, sample rate, buffer, cable.".to_owned(),
                ));
            }
            View::Card(rows)
        } else {
            View::Card(vec![View::HStack(vec![
                icon("cpu"),
                View::Text("SYSTEM · no engine".to_owned()),
            ])])
        };

        diagnostics_card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_labels(node: &ame_ui::view::ViewNode, out: &mut Vec<String>) {
        match &node.kind {
            ame_ui::view::ViewKind::Text(text) | ame_ui::view::ViewKind::Caption(text) => {
                out.push(text.clone())
            }
            ame_ui::view::ViewKind::Button { label, .. } => out.push(label.clone()),
            _ => {}
        }
        for child in &node.children {
            collect_labels(child, out);
        }
    }

    #[test]
    fn json_result_ok_parses_structured_ok() {
        assert!(json_result_ok(r#"{"ok":true,"restarted":true}"#));
        assert!(json_result_ok(r#"{"restarted":true,"ok":true}"#));
        assert!(!json_result_ok(r#"{"ok":false,"code":"no_slot"}"#));
        assert!(!json_result_ok(r#"{"code":"no_slot"}"#));
        assert!(!json_result_ok("not json"));
        assert!(!json_result_ok(""));
    }

    #[test]
    fn dsp_cpu_percent_matches_core_load_semantics() {
        // 1.0 is a full audio budget (the health Fault threshold), so
        // it must read 100% — the old x25 scaling showed overload as 25%.
        assert_eq!(dsp_cpu_percent(0.0), 0.0);
        assert_eq!(dsp_cpu_percent(0.5), 50.0);
        assert_eq!(dsp_cpu_percent(0.8), 80.0);
        assert_eq!(dsp_cpu_percent(1.0), 100.0);
        assert_eq!(dsp_cpu_percent(1.25), 125.0, "overload stays audible");
        // Display clamp and garbage guards.
        assert_eq!(dsp_cpu_percent(4.0), 400.0);
        assert_eq!(dsp_cpu_percent(99.0), 400.0);
        assert_eq!(dsp_cpu_percent(-0.5), 0.0);
        assert_eq!(dsp_cpu_percent(f32::NAN), 0.0);
        assert_eq!(dsp_cpu_percent(f32::INFINITY), 0.0);
    }

    #[test]
    fn parse_plugin_editor_open_slots_reads_pairs_and_skips_garbage() {
        assert_eq!(
            parse_plugin_editor_open_slots(r#"{"ok":true,"slots":[[3,0],[7,2]]}"#),
            vec![(3, 0), (7, 2)]
        );
        assert!(parse_plugin_editor_open_slots("not json").is_empty());
        assert!(parse_plugin_editor_open_slots(r#"{"ok":true}"#).is_empty());
        assert_eq!(
            parse_plugin_editor_open_slots(r#"{"slots":[[1],[2,"x"],[4,5],"junk",[6,7,8]]}"#),
            vec![(4, 5), (6, 7)]
        );
    }

    #[test]
    fn diagnostics_card_shows_ara_editor_parent_row() {
        let context = ame_ui::app::StateContext::default();
        let mut app = crate::ameui::create_app(&context, None, None);
        app.show_genesis.set(false);
        app.workspace_screen.set("PROJECT".to_owned());
        app.show_diagnostics.set(true);
        let viewport = ame_ui::app::Viewport {
            width: 1240,
            height: 806,
        };
        let harness =
            ame_ui::testing::UiTestHarness::new(app, viewport).expect("harness must build");
        let tree = harness.tree();
        let mut texts = Vec::new();
        collect_labels(&tree.root, &mut texts);
        assert!(
            texts.iter().any(|text| text.contains("ARA EDITOR")),
            "editor lifecycle row missing from diagnostics card: {texts:?}"
        );
        assert!(
            texts.iter().any(|text| text == "ARA PARENT"),
            "editor parent button missing from diagnostics card: {texts:?}"
        );
        // The editor row surfaces the resize-dirty flag, and the ACK
        // affordance stays hidden while no resize request is
        // outstanding (headless: no worker, dirty reads false).
        assert!(
            texts
                .iter()
                .any(|text| text.contains("ARA EDITOR") && text.contains("dirty false")),
            "editor row must surface the resize-dirty state: {texts:?}"
        );
        assert!(
            !texts.iter().any(|text| text == "ACK RESIZE"),
            "ACK RESIZE must stay hidden while not dirty: {texts:?}"
        );
    }
}
