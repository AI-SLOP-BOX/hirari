impl HirariCore {
    pub(crate) fn workspace_layouts_snapshot(&self) -> crate::workspace::WorkspaceRegistry {
        self.workspace_layouts
            .lock()
            .map(|registry| registry.clone())
            .unwrap_or_default()
    }

    pub(crate) fn restore_workspace_layouts(
        &self,
        registry: crate::workspace::WorkspaceRegistry,
    ) -> bool {
        if !registry.audit() {
            return false;
        }
        let Ok(mut current) = self.workspace_layouts.lock() else {
            return false;
        };
        *current = registry;
        true
    }

    pub(crate) fn clear_workspace_layouts(&self) {
        if let Ok(mut registry) = self.workspace_layouts.lock() {
            *registry = crate::workspace::WorkspaceRegistry::default();
        }
    }

    /// Named editor workspace layouts as JSON: `{ok, active, layouts: [...]}`.
    pub fn workspace_layouts_json(&self) -> String {
        let registry = self.workspace_layouts_snapshot();
        serde_json::json!({
            "ok": true,
            "active": registry.active,
            "layouts": registry.layouts,
        })
        .to_string()
    }

    /// Registers or replaces a named workspace layout from the layout's own
    /// JSON. Invalid names, window bounds or duplicate window ids refuse.
    pub fn save_workspace_layout_json(&self, layout_json: &str) -> bool {
        let Ok(layout) = crate::workspace::WorkspaceLayout::from_json(layout_json) else {
            return false;
        };
        let Ok(mut registry) = self.workspace_layouts.lock() else {
            return false;
        };
        registry.upsert(layout)
    }

    /// Marks a saved workspace layout active (recognition is case-insensitive).
    pub fn activate_workspace_layout(&self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        let Ok(mut registry) = self.workspace_layouts.lock() else {
            return false;
        };
        registry.activate(name)
    }

    pub fn remove_workspace_layout(&self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        let Ok(mut registry) = self.workspace_layouts.lock() else {
            return false;
        };
        registry.remove(name)
    }

    /// Active workspace layout as JSON: `{ok: true, layout: {...}}` or
    /// `{ok: false}` when no layout is active.
    pub fn active_workspace_layout_json(&self) -> String {
        let registry = self.workspace_layouts_snapshot();
        match registry
            .active
            .as_deref()
            .and_then(|name| registry.get(name))
        {
            Some(layout) => serde_json::json!({ "ok": true, "layout": layout }).to_string(),
            None => "{\"ok\":false}".to_owned(),
        }
    }
}
