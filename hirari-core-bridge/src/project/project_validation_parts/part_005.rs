

impl ProjectDocument {


    /// File-backed admission that `save_atomic` applies before writing. The
    /// path-free `validate` also runs on load, where the cache path is resolved
    /// against the project being opened instead.
    pub(crate) fn validate_freeze_cache_files(&self, project_path: &str) -> Result<()> {
        let project_parent = std::path::Path::new(project_path)
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."));
        for artifact in &self.freeze_artifacts {
            let cache_path = std::path::Path::new(&artifact.path);
            let resolved = if cache_path.is_absolute() || cache_path.is_file() {
                cache_path.to_path_buf()
            } else {
                project_parent.join(cache_path)
            };
            let bytes = std::fs::read(&resolved).map_err(|error| {
                anyhow::anyhow!(
                    "freeze cache missing for track {} ({}): {}",
                    artifact.track_id,
                    resolved.display(),
                    error
                )
            })?;
            let checksum = crate::persistence::PersistenceOrchestrator::calculate_checksum(&bytes);
            if checksum != artifact.content_checksum {
                bail!(
                    "freeze cache checksum mismatch for track {}",
                    artifact.track_id
                );
            }
        }
        Ok(())
    }

    /// File-backed admission that `save_atomic` applies before writing. The
    /// loader resolves relative region paths against the directory containing
    /// the project and refuses assets that cannot be reopened from there, so
    /// a document that carries a missing or escaping asset must not be written
    /// as if it were loadable.
    pub(crate) fn validate_region_asset_files(&self, project_path: &str) -> Result<()> {
        let project_parent = std::path::Path::new(project_path)
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let canonical_project_parent = std::fs::canonicalize(project_parent).map_err(|error| {
            anyhow::anyhow!("failed to resolve project directory for region assets: {error}")
        })?;
        for region in &self.regions {
            let asset_path = std::path::Path::new(&region.path);
            let resolved = if asset_path.is_absolute() {
                asset_path.to_path_buf()
            } else {
                canonical_project_parent.join(asset_path)
            };
            // Followed metadata: a final-component symlink to a regular
            // file is legitimate media (sample-library farms, a cache
            // relocated by hand), matching the WAV/freeze read gates —
            // the canonical target is validated just below, and for a
            // relative stored path it must still stay inside the
            // project directory. A broken symlink fails here as
            // missing, naming the resolved asset.
            let metadata = std::fs::metadata(&resolved).map_err(|error| {
                anyhow::anyhow!(
                    "region {} asset is missing ({}): {}",
                    region.id,
                    resolved.display(),
                    error
                )
            })?;
            if !metadata.is_file() {
                bail!(
                    "region {} asset must resolve to a regular file: {}",
                    region.id,
                    resolved.display()
                );
            }
            let canonical_asset = std::fs::canonicalize(&resolved).map_err(|error| {
                anyhow::anyhow!(
                    "failed to resolve region {} asset {}: {}",
                    region.id,
                    resolved.display(),
                    error
                )
            })?;
            if !asset_path.is_absolute() && !canonical_asset.starts_with(&canonical_project_parent)
            {
                bail!(
                    "region {} asset escapes the project directory: {}",
                    region.id,
                    region.path
                );
            }
            let canonical_metadata = std::fs::metadata(&canonical_asset).map_err(|error| {
                anyhow::anyhow!(
                    "failed to inspect region {} asset {}: {}",
                    region.id,
                    resolved.display(),
                    error
                )
            })?;
            if !canonical_metadata.is_file() {
                bail!(
                    "region {} asset must resolve to a regular file: {}",
                    region.id,
                    resolved.display()
                );
            }
        }
        Ok(())
    }

}
