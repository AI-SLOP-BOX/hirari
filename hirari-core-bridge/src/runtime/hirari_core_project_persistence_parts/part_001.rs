impl HirariCore {

    pub fn save_project_v2(&self, path: &str, name: &str, bpm: f32) -> anyhow::Result<()> {
        let _project_transaction = self
            .project_transaction
            .lock()
            .map_err(|_| anyhow::anyhow!("project transaction lock poisoned"))?;
        let mut document = self.build_project_document_v2(name, bpm)?;
        Self::finalize_project_document_snapshot_v2(path, &mut document)?;
        document.save_atomic(path)?;
        self.acknowledge_saved_recordings(path, &document);
        Ok(())
    }

    /// Captures an immutable project document while holding the Core
    /// transaction lock without reading project or freeze files. UI clients
    /// can move file-dependent finalization, serialization, and publication
    /// to a worker after this call returns.
    pub fn project_document_snapshot_v2(
        &self,
        name: &str,
        bpm: f32,
    ) -> anyhow::Result<ProjectDocument> {
        let _project_transaction = self
            .project_transaction
            .lock()
            .map_err(|_| anyhow::anyhow!("project transaction lock poisoned"))?;
        self.build_project_document_v2(name, bpm)
    }

    /// Builds the typed project snapshot from a layout captured by the native
    /// engine snapshot worker. Revisions are checked both before and after
    /// Rust-owned state is copied, so edits during capture reject the save.
    pub fn project_document_snapshot_v2_from_native_layout(
        &self,
        name: &str,
        bpm: f32,
        native_revision: u64,
        project_revision: u64,
        layout_json: String,
    ) -> anyhow::Result<ProjectDocument> {
        let (layout, aux_track_ids) = self.project_layout_snapshot_from_native_json(layout_json);
        self.project_document_snapshot_v2_from_normalized_layout_seed(
            name,
            bpm,
            native_revision,
            project_revision,
            layout,
            aux_track_ids,
            None,
        )
    }

    /// Enriches a layout document seed parsed by a worker with Core-owned
    /// session state, while checking both project revisions around capture.
    pub fn project_document_snapshot_v2_from_layout_seed(
        &self,
        name: &str,
        bpm: f32,
        native_revision: u64,
        project_revision: u64,
        layout: String,
        aux_track_ids: String,
        document_seed: ProjectDocument,
    ) -> anyhow::Result<ProjectDocument> {
        self.project_document_snapshot_v2_from_normalized_layout_seed(
            name,
            bpm,
            native_revision,
            project_revision,
            layout,
            aux_track_ids,
            Some(document_seed),
        )
    }

    fn project_document_snapshot_v2_from_normalized_layout_seed(
        &self,
        name: &str,
        bpm: f32,
        native_revision: u64,
        project_revision: u64,
        layout: String,
        aux_track_ids: String,
        document_seed: Option<ProjectDocument>,
    ) -> anyhow::Result<ProjectDocument> {
        let _project_transaction = self
            .project_transaction
            .lock()
            .map_err(|_| anyhow::anyhow!("project transaction lock poisoned"))?;
        let Some(engine) = self.engine_opt() else {
            return Err(anyhow::anyhow!("AudioEngine is unavailable"));
        };
        if engine.get_project_state_revision() != native_revision
            || self.project_state_revision() != project_revision
            || document_seed.as_ref().is_some_and(|document| {
                (document.sample_rate - engine.get_sample_rate()).abs() > 0.5
            })
        {
            return Err(anyhow::anyhow!(
                "project changed before snapshot capture completed"
            ));
        }
        self.build_project_document_v2_with_layout(
            name,
            bpm,
            Some((
                layout,
                native_revision,
                project_revision,
                aux_track_ids,
                document_seed,
            )),
        )
    }

    /// Resolves file-backed data after the Core snapshot has been captured.
    /// This is intentionally independent of HirariCore so UI saves can run it
    /// on the serialization worker.
    pub fn finalize_project_document_snapshot_v2(
        path: &str,
        document: &mut ProjectDocument,
    ) -> anyhow::Result<()> {
        // Native layout JSON does not contain control-plane identity. Keep the
        // UUID from the existing canonical document when editing an existing
        // project; otherwise history and external automation see a new project
        // after every save.
        if std::path::Path::new(path).is_file() {
            match ProjectDocument::load(path) {
                Ok(existing) => document.project_id = existing.project_id,
                Err(error) => {
                    // A legacy ARUA container predates the typed document and
                    // carries no project_id to preserve, so overwriting it is
                    // the migration to v2. Propagating this read error made
                    // every legacy project unsavable from the UI: the save
                    // target already *is* a file that is not JSON, so the
                    // first Save after opening one always failed. Any other
                    // read failure still stops the save rather than silently
                    // reassigning identity to a project that had one.
                    if !crate::native_project::is_native_project(path).unwrap_or(false) {
                        return Err(error);
                    }
                }
            }
        }
        for artifact in &mut document.freeze_artifacts {
            let original_path = std::path::PathBuf::from(&artifact.path);
            let bytes = std::fs::read(&original_path)
                .with_context(|| format!("freeze cache is unreadable: {}", artifact.path))?;
            artifact.content_checksum = PersistenceOrchestrator::calculate_checksum(&bytes);
            let project_parent = std::path::Path::new(path)
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."));
            if let (Ok(parent), Ok(cache)) = (
                std::fs::canonicalize(project_parent),
                std::fs::canonicalize(&original_path),
            ) {
                if let Ok(relative) = cache.strip_prefix(&parent) {
                    artifact.path = relative.to_string_lossy().into_owned();
                }
            }
        }
        // Region media under the project directory is stored relative to
        // it (mirroring the freeze artifacts above) so the saved project
        // folder stays portable when moved; media outside the project
        // directory keeps its canonical absolute path. Relative paths
        // resolve against the project directory again at load.
        let project_parent = std::path::Path::new(path)
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        crate::project::relativize_region_paths_for_project(document, project_parent);
        Ok(())
    }

    fn build_project_document_v2(&self, name: &str, bpm: f32) -> anyhow::Result<ProjectDocument> {
        self.build_project_document_v2_with_layout(name, bpm, None)
    }
}
