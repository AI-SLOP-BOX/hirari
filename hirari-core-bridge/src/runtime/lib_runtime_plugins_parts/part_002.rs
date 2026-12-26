

impl HirariCore {


    pub fn set_openutau_tuning(
        &self,
        source_path: &str,
        rendered_audio_path: &str,
        scoop: f32,
        vibrato: f32,
        dynamics: f32,
        consonants: f32,
    ) -> anyhow::Result<()> {
        let values = [scoop, vibrato, dynamics, consonants];
        if values
            .iter()
            .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
        {
            return Err(anyhow::anyhow!(
                "OpenUtau tuning values must be normalized 0..=1"
            ));
        }
        let mut vocals = self
            .openutau_vocals
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenUtau metadata lock poisoned"))?;
        let Some(vocal) = vocals.iter_mut().find(|entry| {
            entry.source_path == source_path && entry.rendered_audio_path == rendered_audio_path
        }) else {
            return Err(anyhow::anyhow!("OpenUtau vocal source is not registered"));
        };
        vocal.tuning = OpenUtauTuningContract {
            scoop,
            vibrato,
            dynamics,
            consonants,
        };
        Ok(())
    }

    pub fn unregister_openutau_vocal(
        &self,
        source_path: &str,
        rendered_audio_path: &str,
    ) -> anyhow::Result<()> {
        let mut vocals = self
            .openutau_vocals
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenUtau metadata lock poisoned"))?;
        vocals.retain(|entry| {
            !(entry.source_path == source_path && entry.rendered_audio_path == rendered_audio_path)
        });
        Ok(())
    }

}
