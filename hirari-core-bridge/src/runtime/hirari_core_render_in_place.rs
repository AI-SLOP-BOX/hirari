//! Prepare the rendered asset off-thread and publish a new track atomically.
use super::HirariCore;
use crate::engine_edit_ext::TrackEditExt;
use crate::region_jobs::{recording_track_identity, PreparedRegionAudio};
use std::path::{Path, PathBuf};

pub struct PreparedRenderedTrack {
    path: PathBuf,
    audio: PreparedRegionAudio,
}

impl PreparedRenderedTrack {
    pub fn decode(path: PathBuf) -> anyhow::Result<Self> {
        let audio = path
            .to_str()
            .and_then(PreparedRegionAudio::decode)
            .ok_or_else(|| anyhow::anyhow!("The bounced audio could not be decoded"))?;
        Ok(Self { path, audio })
    }
}

impl HirariCore {
    /// Allocate a unique asset directory before queueing the render.
    pub fn create_render_in_place_directory(project_path: Option<&str>) -> anyhow::Result<PathBuf> {
        let root = match project_path {
            Some(path) => {
                crate::support_parent_dir::parent_or_dot(Path::new(path)).join("Rendered Audio")
            }
            None => crate::recording_stream::recording_storage_root()?.join("Rendered Audio"),
        };
        std::fs::create_dir_all(&root)?;
        let root = root.canonicalize()?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
        let directory = root.join(format!(
            "render-{}-{}",
            std::process::id(),
            stamp.as_nanos()
        ));
        std::fs::create_dir(&directory)?;
        Ok(directory)
    }

    /// Attach already decoded audio on the engine's control thread.
    pub fn import_rendered_track(
        &self,
        rendered: PreparedRenderedTrack,
        name: &str,
    ) -> anyhow::Result<(u32, u32)> {
        let _project = self
            .project_transaction
            .lock()
            .map_err(|_| anyhow::anyhow!("Project is busy"))?;
        let engine = self
            .engine_opt()
            .ok_or_else(|| anyhow::anyhow!("Audio engine is unavailable"))?;
        if engine.is_undo_transaction_active() {
            anyhow::bail!("Finish the current edit before adding the render");
        }
        self.begin_undo_transaction("Render in Place");
        if !engine.is_undo_transaction_active() {
            anyhow::bail!("Could not start the render edit");
        }
        let imported = (|| {
            let track = self.add_audio_track();
            if track == 0 || !self.set_track_name(track, name) {
                return None;
            }
            let host = engine.get_core().host();
            let identity = recording_track_identity(host, track);
            let region =
                rendered
                    .audio
                    .commit(host, track, identity, rendered.path.to_str()?, 0)?;
            Some((track, region))
        })();
        if let Some(placed) = imported {
            if self.end_undo_transaction() {
                return Ok(placed);
            }
        }
        let _ = self.abort_undo_transaction();
        anyhow::bail!("The rendered track could not be inserted")
    }
}
