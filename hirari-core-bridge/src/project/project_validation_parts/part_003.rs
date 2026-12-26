

impl ProjectDocument {

    /// Admission-only check for the derived render-target table. Native
    /// hydration rebuilds these targets after the shared `validate()` call,
    /// so this cannot live there without rejecting every fresh snapshot.
    /// Older documents may carry a shorter table; only the order of the
    /// entries they do carry has to be canonical.
    pub fn validate_persisted_render_targets(&self) -> Result<()> {
        let canonical = self
            .tracks
            .iter()
            .map(|track| format!("track:{}", track.id))
            .chain(std::iter::once("master".to_owned()))
            .collect::<Vec<_>>();
        let mut previous_index = None;
        for target in &self.render_targets {
            let Some(index) = canonical.iter().position(|id| id == &target.target_id) else {
                // `validate()` already rejects unknown target identities.
                continue;
            };
            if previous_index.is_some_and(|previous| index <= previous) {
                bail!("render targets are not in canonical track order");
            }
            previous_index = Some(index);
        }
        Ok(())
    }
}
