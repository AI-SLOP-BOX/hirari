impl HirariCore {
    pub fn take_mix_snapshot_json(&self, name: &str, states_json: &str) -> String {
        self.take_mix_snapshot_with_plugins_json(name, states_json, "[]")
    }

    pub fn take_mix_snapshot_with_plugins_json(
        &self,
        name: &str,
        states_json: &str,
        plugins_json: &str,
    ) -> String {
        self.take_mix_snapshot_with_plugins_and_routing_json(name, states_json, plugins_json, "[]")
    }

    pub fn take_mix_snapshot_with_plugins_and_routing_json(
        &self,
        name: &str,
        states_json: &str,
        plugins_json: &str,
        routing_json: &str,
    ) -> String {
        let Ok(states) = serde_json::from_str::<std::collections::BTreeMap<u32, f32>>(states_json)
        else {
            return "{\"ok\":false,\"code\":\"invalid_snapshot_state\"}".into();
        };
        let Ok(plugins) =
            serde_json::from_str::<Vec<crate::snapshots::PluginSnapshotState>>(plugins_json)
        else {
            return "{\"ok\":false,\"code\":\"invalid_snapshot_plugins\"}".into();
        };
        let Ok(routing) = serde_json::from_str::<serde_json::Value>(routing_json) else {
            return "{\"ok\":false,\"code\":\"invalid_snapshot_routing\"}".into();
        };
        let Ok(mut snapshots) = self.mix_snapshots.lock() else {
            return "{\"ok\":false,\"code\":\"snapshot_lock_failed\"}".into();
        };
        let before = snapshots.snapshots.len();
        snapshots.take_snapshot_with_plugins_and_routing(
            name,
            states,
            plugins,
            routing.to_string(),
        );
        let accepted = snapshots.snapshots.len() >= before
            && snapshots
                .snapshots
                .iter()
                .any(|snapshot| snapshot.name == name);
        serde_json::json!({"ok": accepted, "operation": "take_mix_snapshot", "name": name, "count": snapshots.snapshots.len()}).to_string()
    }

    pub fn diff_mix_snapshots_json(&self, first: usize, second: usize) -> String {
        let Ok(snapshots) = self.mix_snapshots.lock() else {
            return "{\"ok\":false,\"code\":\"snapshot_lock_failed\"}".into();
        };
        if first >= snapshots.snapshots.len() || second >= snapshots.snapshots.len() {
            return "{\"ok\":false,\"code\":\"snapshot_not_found\"}".into();
        }
        serde_json::json!({"ok": true, "operation": "diff_mix_snapshots", "first": first, "second": second, "diff": snapshots.diff_snapshots(first, second)}).to_string()
    }

    /// Compares one stored mix snapshot against a live parameter-state
    /// map (`{slot_id: value}` JSON, the same shape capture accepts).
    /// Returns the changed slots as `{id, snapshot, live}` records so the
    /// MixConsole card can report what recalling the snapshot would change.
    pub fn diff_mix_snapshot_with_live_json(&self, index: usize, states_json: &str) -> String {
        let live: std::collections::BTreeMap<u32, f32> = match serde_json::from_str(states_json) {
            Ok(states) => states,
            Err(_) => {
                return serde_json::json!({"ok": false, "code": "invalid_states"}).to_string()
            }
        };
        if live.values().any(|value| !value.is_finite()) {
            return serde_json::json!({"ok": false, "code": "invalid_states"}).to_string();
        }
        let Ok(snapshots) = self.mix_snapshots.lock() else {
            return serde_json::json!({"ok": false, "code": "snapshot_lock_failed"}).to_string();
        };
        let Some(snapshot) = snapshots.snapshots.get(index) else {
            return serde_json::json!({"ok": false, "code": "snapshot_not_found"}).to_string();
        };
        let mut ids: Vec<u32> = snapshot
            .parameter_states
            .keys()
            .chain(live.keys())
            .copied()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        let mut diff = Vec::new();
        for id in ids {
            let saved = snapshot.parameter_states.get(&id).copied().unwrap_or(0.0);
            let current = live.get(&id).copied().unwrap_or(0.0);
            if (saved - current).abs() > 1.0e-6 {
                diff.push(serde_json::json!({
                    "id": id,
                    "snapshot": saved,
                    "live": current,
                }));
            }
        }
        serde_json::json!({
            "ok": true,
            "operation": "diff_mix_snapshot_live",
            "index": index,
            "name": snapshot.name,
            "changed": diff.len(),
            "diff": diff,
        })
        .to_string()
    }

    pub fn recall_mix_snapshot_json(&self, index: usize) -> String {
        let Ok(snapshots) = self.mix_snapshots.lock() else {
            return "{\"ok\":false,\"code\":\"snapshot_lock_failed\"}".into();
        };
        let Some(snapshot) = snapshots.snapshots.get(index) else {
            return "{\"ok\":false,\"code\":\"snapshot_not_found\"}".into();
        };
        let routing = serde_json::from_str::<serde_json::Value>(&snapshot.routing_state)
            .unwrap_or_else(|_| serde_json::json!([]));
        serde_json::json!({"ok": true, "operation": "recall_mix_snapshot", "index": index, "name": snapshot.name, "states": snapshot.parameter_states, "plugin_states": snapshot.plugin_states, "routing": routing}).to_string()
    }

    /// Apply a captured scene to native track parameters. Capture uses four
    /// stable slots per track: `track_id*4 + {0:volume,1:pan,2:mute,3:solo}`;
    /// unknown IDs are ignored for forward compatibility.
    pub fn apply_mix_snapshot_json(&self, index: usize) -> String {
        let (states, plugin_states, routing_state) = {
            let Ok(snapshots) = self.mix_snapshots.lock() else {
                return "{\"ok\":false,\"code\":\"snapshot_lock_failed\"}".into();
            };
            let Some(snapshot) = snapshots.snapshots.get(index) else {
                return "{\"ok\":false,\"code\":\"snapshot_not_found\"}".into();
            };
            (
                snapshot.parameter_states.clone(),
                snapshot.plugin_states.clone(),
                snapshot.routing_state.clone(),
            )
        };
        let Some(engine) = self.engine_opt() else {
            return "{\"ok\":false,\"code\":\"engine_unavailable\"}".into();
        };
        // The capture contract is parameter_id = track_id * 4 + slot
        // (fader, pan, mute, solo); slot 0..3 of one track must always land
        // back on that same track. Dividing by anything else applies a
        // captured fader to a neighbouring track.
        let mut applied = 0usize;
        for (parameter_id, value) in states {
            let track_id = parameter_id / 4;
            let slot = parameter_id % 4;
            let accepted = if slot == 0 {
                value.is_finite()
                    && (0.0..=2.0).contains(&value)
                    && engine.set_track_volume(track_id, value)
            } else if slot == 1 {
                value.is_finite()
                    && (-1.0..=1.0).contains(&value)
                    && engine.set_track_pan(track_id, value)
            } else if slot == 2 {
                (value == 0.0 || value == 1.0) && engine.set_track_mute(track_id, value > 0.5)
            } else {
                (value == 0.0 || value == 1.0) && engine.set_track_solo(track_id, value > 0.5)
            };
            if accepted {
                applied += 1;
            }
        }
        for plugin in plugin_states {
            if !engine.set_plugin_bypass(plugin.track_id, plugin.plugin_index, plugin.bypassed) {
                continue;
            }
            applied += 1;
            for (parameter_id, value) in plugin.parameters.into_iter().enumerate() {
                if value.is_finite()
                    && engine.set_plugin_parameter_without_undo(
                        plugin.track_id,
                        plugin.plugin_index,
                        parameter_id as u32,
                        value,
                    )
                {
                    applied += 1;
                }
            }
        }
        let mut applied_routes = 0usize;
        if let Ok(routes) = serde_json::from_str::<Vec<crate::project_contracts::AudioRouteContract>>(
            &routing_state,
        ) {
            for route in routes {
                if route.source_id != route.destination_id
                    && route.gain.is_finite()
                    && (0.0..=2.0).contains(&route.gain)
                    && if route.send {
                        engine.set_send_route(
                            route.source_id,
                            route.destination_id,
                            route.gain,
                            route.pre_fader,
                            true,
                        )
                    } else {
                        engine.set_route_gain(
                            route.source_id,
                            route.destination_id,
                            route.gain,
                            true,
                        )
                    }
                {
                    applied += 1;
                    applied_routes += 1;
                }
            }
        }
        serde_json::json!({"ok": true, "operation": "apply_mix_snapshot", "index": index, "applied": applied, "routes_applied": applied_routes}).to_string()
    }
}
impl HirariCore {
    /// The stored snapshot names in capture order, so UIs can enumerate the
    /// rack without re-implementing the capture state.
    /// Drops the whole snapshot rack. Used when a new project starts (a
    /// snapshot captured in one session must never resurface in another).
    pub fn clear_mix_snapshots(&self) {
        if let Ok(mut snapshots) = self.mix_snapshots.lock() {
            *snapshots = crate::snapshots::SnapshotOrchestrator::new();
        }
    }

    pub fn mix_snapshot_names_json(&self) -> String {
        let Ok(snapshots) = self.mix_snapshots.lock() else {
            return "[]".into();
        };
        serde_json::to_string(&snapshots.list_names()).unwrap_or_else(|_| "[]".into())
    }

    /// Applies a snapshot including its captured routing legs and VCA-free
    /// plugin states, then reports the applied counts for UI status lines.
    ///
    /// The base apply already re-issues every captured route — sends via
    /// `set_send_route(..., enabled=true)`, main legs via `set_route_gain`
    /// — with its captured gain validated to `0.0..=2.0`. This variant
    /// must not apply them a second time: an earlier re-issue clamped
    /// gains to `1.0` and passed the captured `send` flag as the enabled
    /// flag, truncating above-unity sends and disabling main legs. It
    /// therefore only reports the base apply's route count alongside the
    /// captured plugin count.
    pub fn apply_mix_snapshot_full_json(&self, index: usize) -> String {
        let base = self.apply_mix_snapshot_json(index);
        let Ok(base_value) = serde_json::from_str::<serde_json::Value>(&base) else {
            return base;
        };
        let base_ok = base_value
            .get("ok")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        if !base_ok {
            return base;
        }
        let plugins_applied = {
            let Ok(snapshots) = self.mix_snapshots.lock() else {
                return "{\"ok\":false,\"code\":\"snapshot_lock_failed\"}".into();
            };
            let Some(snapshot) = snapshots.snapshots.get(index) else {
                return "{\"ok\":false,\"code\":\"snapshot_not_found\"}".into();
            };
            snapshot.plugin_states.len()
        };
        let applied_routes = base_value
            .get("routes_applied")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        serde_json::json!({
            "ok": true,
            "operation": "apply_mix_snapshot_full",
            "index": index,
            "routes_applied": applied_routes,
            "plugins_applied": plugins_applied
        })
        .to_string()
    }
}
