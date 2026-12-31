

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
    /// ARA PARENT press per slot. A failed publish (including
    /// `ok: true` with `restarted: false` on an unattached view)
    /// stamps the slot (round-28 P3-3): it is skipped for the
    /// backoff window instead of consuming the per-poll failure
    /// budget every poll, so later slots keep being reached.
    /// Round-34 P3-2: a restarted-but-unattached publish is not
    /// marked published for either the legacy first slot or the
    /// loop slots — it is tracked as unverified and verified by
    /// later polls' attached reads (expiry converts it to a
    /// stamped failure), so an async editor-creation failure no
    /// longer strands the slot for the whole envelope. The
    /// once-per-session legacy offer (`ara_editor_parent_published`)
    /// is still set on a kicked-off restart; the loop path owns
    /// the verification/retry from there.
    pub(crate) fn publish_ara_editor_parent(&mut self, core: &hirari_core_bridge::HirariCore) {
        // Every call advances the backoff clock (round-28 P3-3),
        // including calls that bail on a missing native handle below.
        let poll = ara_editor_next_publish_poll();
        let handle = self.ara_editor_parent.get();
        if handle == 0 {
            return;
        }
        let core_key = core as *const hirari_core_bridge::HirariCore as usize;
        // Round-34 P3-1: the slots envelope is read fresh on every
        // publish call (before the legacy attempt below, whose
        // parent-set cannot change the editor-open stash) and its
        // embedded `load_generation` keys both the failure stamps
        // and the published set — replacing the layout-hash
        // `project_generation()`, which an ordinary layout edit
        // changed (wiping stamps/backoff) while a byte-identical
        // rollback reload left it unchanged (stamps lingering up
        // to 29 polls). Load/rollback commits bump the counter
        // and clear at once; in-project edits never bump it.
        let slots_json = core.plugin_editor_open_slots_json();
        let generation = ara_editor_load_generation(&slots_json);
        ara_editor_sync_publish_failures(core_key, generation);
        let mut first_slot_verified: Option<(u32, u32)> = None;
        if !self.ara_editor_parent_published {
            if let Some(snapshot) = core.sandbox_snapshots().into_iter().next() {
                let slot = (snapshot.track_id, snapshot.plugin_index);
                // A slot in failure backoff is not re-attempted (and
                // not double-attempted by the open-slot loop below,
                // which gates on the same stamp).
                if !ara_editor_slot_in_backoff(slot, poll) {
                    let result = core.ara2_set_editor_parent_json(slot.0, slot.1, handle);
                    match ara_editor_parent_outcome(&result, false) {
                        AraEditorParentOutcome::RestartedUnverified => {
                            // Restart kicked off, attach pending
                            // (round-34 P3-2): the once-per-session
                            // legacy offer is spent, but the slot is
                            // NOT handed to the loop as published —
                            // record it unverified so the loop
                            // verifies/retries it instead of
                            // stranding it for the envelope.
                            self.ara_editor_parent_published = true;
                            ara_editor_clear_failure(slot);
                            ara_editor_record_unverified(slot, poll);
                        }
                        AraEditorParentOutcome::Published => {
                            // Unreachable with `attached: false`
                            // (Published requires the attached read);
                            // kept exhaustive rather than assumed.
                            self.ara_editor_parent_published = true;
                            first_slot_verified = Some(slot);
                            ara_editor_clear_failure(slot);
                            ara_editor_clear_unverified(slot);
                        }
                        AraEditorParentOutcome::Failed => {
                            if json_result_ok(&result) {
                                // ok:true but not restarted: published
                                // only if the view is attached under
                                // the cached parent already (see the
                                // helper's doc).
                                let view_state: serde_json::Value = serde_json::from_str(
                                    &core.ara2_editor_view_state_json(slot.0, slot.1),
                                )
                                .unwrap_or_default();
                                let attached =
                                    view_state.get("attached").and_then(|value| value.as_bool())
                                        == Some(true);
                                if ara_editor_parent_outcome(&result, attached)
                                    == AraEditorParentOutcome::Published
                                {
                                    self.ara_editor_parent_published = true;
                                    first_slot_verified = Some(slot);
                                    ara_editor_clear_failure(slot);
                                    ara_editor_clear_unverified(slot);
                                } else {
                                    ara_editor_stamp_failure(slot, poll);
                                }
                            } else {
                                ara_editor_stamp_failure(slot, poll);
                            }
                        }
                    }
                }
            }
        }
        let slots = parse_plugin_editor_open_slots(&slots_json);
        if slots.is_empty() {
            return;
        }
        let pending: Vec<(u32, u32)> = ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
            ara_editor_pending_open_slots(
                &mut published.borrow_mut(),
                core_key,
                generation,
                &slots_json,
                &slots,
            )
        });
        if pending.is_empty() {
            return;
        }
        // Bounded restart storm (round-25 P2-4/D3/D4/D5, round-28
        // P3-3): at most one successful (restarting) publish per
        // poll, and at most two failed attempts per poll — counting
        // only ATTEMPTED slots. A slot whose parent-set always fails
        // is stamped and skipped for the backoff window (without
        // consuming budget), so later slots are reached in the same
        // poll instead of starving behind the first two failures
        // forever. Already-attached slots (and a verified legacy
        // first-slot publish above) are marked published without
        // another restart and do not consume the success budget;
        // a restarted-but-unverified slot is likewise not
        // re-restarted while its verification window runs
        // (round-34 P3-2). The loop shell itself is
        // `run_ara_editor_open_publish_loop`.
        let is_attached = |slot: (u32, u32)| {
            let view_state: serde_json::Value =
                serde_json::from_str(&core.ara2_editor_view_state_json(slot.0, slot.1))
                    .unwrap_or_default();
            view_state.get("attached").and_then(|value| value.as_bool()) == Some(true)
        };
        let attempt_publish = |slot: (u32, u32)| {
            // Scale before parent, mirroring the ARA PARENT button:
            // the parent setter restarts the worker, and the fresh
            // mapping seeds the cached scale for the rebind attach.
            let scale = native_editor_content_scale();
            if scale.is_finite() && scale > 0.0 {
                let _ = core.ara2_set_editor_content_scale_json(slot.0, slot.1, scale);
            }
            let result = core.ara2_set_editor_parent_json(slot.0, slot.1, handle);
            let outcome = ara_editor_parent_outcome(&result, false);
            if outcome != AraEditorParentOutcome::Failed {
                // RestartedUnverified (Published is unreachable with
                // `attached: false`): the caller tracks/verifies it
                // instead of marking the slot published (P3-2).
                return outcome;
            }
            if !json_result_ok(&result) {
                return AraEditorParentOutcome::Failed;
            }
            // ok:true but restarted:false (restart refused/failed):
            // published only if the view attached under the cached
            // parent in the meantime; otherwise the caller stamps
            // the failure and backs this slot off.
            let view_state: serde_json::Value =
                serde_json::from_str(&core.ara2_editor_view_state_json(slot.0, slot.1))
                    .unwrap_or_default();
            let attached =
                view_state.get("attached").and_then(|value| value.as_bool()) == Some(true);
            ara_editor_parent_outcome(&result, attached)
        };
        let mark_published = |slot: (u32, u32)| {
            ARA_EDITOR_OPEN_PUBLISHED.with(|published| {
                published.borrow_mut().3.insert(slot);
            });
        };
        ARA_EDITOR_PARENT_FAILURES.with(|failures| {
            // Holding the failures borrow across the pass is safe:
            // neither closure touches this thread-local (stamps are
            // written by the loop shell itself), and Core calls
            // never re-enter the publish loop.
            // Reborrow through `&mut` so the two map fields can be
            // borrowed disjointly for the pass (field borrows
            // through the `RefMut` deref cannot split).
            let failures = &mut *failures.borrow_mut();
            run_ara_editor_open_publish_loop(
                &pending,
                poll,
                first_slot_verified,
                &mut failures.last_fail_poll,
                &mut failures.unverified_restart_poll,
                is_attached,
                attempt_publish,
                mark_published,
            );
        });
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
        // Seed once from the native window (no ScaleFactorChanged
        // fires for the startup scale); afterwards the #128
        // hook/event stash is authoritative.
        if self.editor_content_scale <= 0.0 {
            self.editor_content_scale = native_editor_content_scale();
        }
        let scale = self.editor_content_scale;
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
            let performance: serde_json::Value =
                serde_json::from_str(&core.engine_performance_json()).unwrap_or_default();
            let latency: serde_json::Value =
                serde_json::from_str(&core.engine_latency_report_json()).unwrap_or_default();
            let latency_rate = latency["sample_rate"].as_f64().unwrap_or(0.0);
            let latency_buffer = latency["buffer_size"].as_u64().unwrap_or(0);
            let block_ms = latency["block_ms"].as_f64().unwrap_or(0.0);
            let master_latency_ms = latency["master_latency_ms"].as_f64().unwrap_or(0.0);
            let pdc_max_ms = latency["tracks"]
                .as_array()
                .map(|tracks| {
                    tracks
                        .iter()
                        .filter_map(|track| track["pdc_compensation_ms"].as_f64())
                        .fold(0.0f64, f64::max)
                })
                .unwrap_or(0.0);
            let low_latency = latency["low_latency_mode"].as_bool().unwrap_or(false);
            let load_peak = dsp_cpu_percent(
                performance["dsp_load_peak"].as_f64().unwrap_or(0.0) as f32,
            );
            let callbacks = performance["callback_count"].as_u64().unwrap_or(0);
            let budget_overruns = performance["budget_overruns"].as_u64().unwrap_or(0);
            let reset_core = self.core.clone();
            let reset_status = self.status.clone();
            let reset_metrics = ButtonView::new("RESET METRICS")
                .content(View::Text("RESET METRICS".to_owned()).font_size(10))
                .small()
                .secondary()
                .action_id("diagnostics.reset_metrics")
                .on_press(move |_| {
                    reset_status.set(
                        if reset_core
                            .as_ref()
                            .is_some_and(|core| core.reset_engine_performance_metrics())
                        {
                            "ENGINE METRICS RESET".to_owned()
                        } else {
                            "ENGINE METRICS RESET FAILED".to_owned()
                        },
                    );
                });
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
                View::HStack(vec![
                    View::Caption(format!("DSP PEAK {load_peak:.0}%")),
                    View::Caption(format!("CALLBACKS {callbacks}")),
                    View::Caption(format!("BUDGET OVER {budget_overruns}")),
                    reset_metrics.into(),
                ]),
                View::HStack(vec![
                    View::Caption(format!("RATE {latency_rate:.0} Hz")),
                    View::Caption(format!("BLOCK {latency_buffer}")),
                    View::Caption(format!("{block_ms:.1} ms")),
                ]),
                View::HStack(vec![
                    View::Caption(format!("MASTER LAT {master_latency_ms:.1} ms")),
                    View::Caption(format!("PDC MAX {pdc_max_ms:.1} ms")),
                    View::Caption(
                        if low_latency {
                            "LOW LATENCY ON".to_owned()
                        } else {
                            "LOW LATENCY OFF".to_owned()
                        },
                    ),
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
            // ARA CLOSE: the explicit counterpart to ARA PARENT.
            // Clears the slot's cached parent offer, detaches a
            // live-attached editor, and removes the slot from the
            // Core editor-open stash so the next save stamps it
            // closed and the publish loop does not immediately
            // re-attach it. Reopening is the ARA PARENT press.
            let close_core = self.core.clone();
            let close_status = self.status.clone();
            let close_button = ButtonView::new("ARA CLOSE")
                .tooltip("Close plug-in editor and clear its saved open state")
                .action_id("diagnostics.ara_close_editor")
                .secondary()
                .on_press(move |_| {
                    if let Some(core) = &close_core {
                        // Batch 480: persist the live document
                        // archive before the close transaction
                        // (best-effort; a failed store never blocks
                        // the close).
                        let _ = core.ara2_store_bound_session_archive_json();
                        let result = core.ara2_close_editor_json(editor_track, editor_plugin);
                        // Round-32 P2-1 residual: a partial rollback
                        // (stash restored, parent offer left at 0)
                        // must drop this slot from the published set
                        // so the next publish pass re-offers the
                        // parent; the restored stash makes the slots
                        // envelope byte-identical, so the set would
                        // otherwise never pend the slot again. A
                        // full rollback leaves the set untouched.
                        let _ = ara_editor_invalidate_published_after_close(&result);
                        close_status.set(ara_editor_close_status(&result));
                    }
                });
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
            editor_row.push(close_button.into());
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
    include!("collect_labels.rs");
    include!("ara_editor_close_partial_rollback_reoffers_slot_exactly_once.rs");
}
