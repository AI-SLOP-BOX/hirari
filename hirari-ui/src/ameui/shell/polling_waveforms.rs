//! Asynchronous audio source previews for the arrangement.
use crate::ameui::*;

impl HirariAmeApp {
    pub(in crate::ameui) fn poll_waveforms(&mut self, core: &HirariCore) {
        const MAX_REQUESTS: usize = 8;
        let sources: Vec<_> = self.tracks.with(|tracks| {
            tracks
                .iter()
                .flat_map(|track| {
                    core.region_audio_revisions(track.id)
                        .into_iter()
                        .filter_map(move |(region, revision)| {
                            let clip = i32::try_from(region).ok()?;
                            Some(((track.id, clip), revision))
                        })
                })
                .collect()
        });
        let current: HashMap<_, _> = sources.iter().copied().collect();
        let mut peaks = self.clip_peaks.get();
        let before = peaks.len();
        peaks.retain(|key, _| {
            current
                .get(key)
                .is_some_and(|revision| self.waveform_sources.get(key) == Some(revision))
        });
        let mut changed = peaks.len() != before;
        self.failed_waveforms.retain(|&(track, region, revision)| {
            current.get(&(track, region as i32)) == Some(&revision)
        });

        self.waveform_requests.retain(|&request, source| {
            let (track, region, revision) = *source;
            if core.region_waveform_pending(request) {
                return true;
            }
            let waveform = core.poll_region_waveform(request);
            let key = (track, region as i32);
            if current.get(&key) == Some(&revision) {
                if waveform.is_empty() {
                    self.failed_waveforms.insert((track, region, revision));
                } else {
                    peaks.insert(key, waveform.into());
                    changed = true;
                }
            }
            false
        });

        for ((track, clip), revision) in sources {
            if self.waveform_requests.len() >= MAX_REQUESTS {
                break;
            }
            let source = (track, clip as u32, revision);
            if peaks.contains_key(&(track, clip))
                || self.failed_waveforms.contains(&source)
                || self
                    .waveform_requests
                    .values()
                    .any(|queued| *queued == source)
            {
                continue;
            }
            let request = core.queue_region_waveform(track, clip as u32);
            if request != 0 {
                self.waveform_requests.insert(request, source);
            }
        }
        self.waveform_sources = current;
        if changed {
            self.clip_peaks.set(peaks);
            self.dirty_layout
                .set(self.dirty_layout.get().wrapping_add(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn wait_for_peaks(app: &mut HirariAmeApp, core: &HirariCore, key: (u32, i32)) -> Arc<[f32]> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            app.poll_waveforms(core);
            if let Some(peaks) = app.clip_peaks.with(|cache| cache.get(&key).cloned()) {
                return peaks;
            }
            assert!(Instant::now() < deadline, "missing waveform for {key:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn waveform_survives_mixer_and_position_edits_but_refreshes_after_replacement() {
        let context = StateContext::default();
        let mut app = create_app(&context, None, None);
        let core = app.core.clone().expect("engine");
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/demo_audio");
        let track = core.add_audio_track();
        assert!(core.add_region(track, media.join("drums_short.wav").to_str().unwrap(), 0.0));
        app.refresh_arrange_state(&core);
        let region = core.region_audio_revisions(track)[0].0;
        let key = (track, region as i32);
        let original = wait_for_peaks(&mut app, &core, key);

        assert!(core.set_volume(track, 0.5));
        assert!(core.move_region(track, region, 8.0));
        app.refresh_arrange_state(&core);
        app.poll_waveforms(&core);
        let retained = app.clip_peaks.with(|cache| cache[&key].clone());
        assert!(Arc::ptr_eq(&original, &retained));
        assert!(app.waveform_requests.is_empty());

        assert!(core.replace_region_audio(
            track,
            region,
            media.join("pads_short.wav").to_str().unwrap()
        ));
        app.refresh_arrange_state(&core);
        app.poll_waveforms(&core);
        assert!(!app.clip_peaks.with(|cache| cache.contains_key(&key)));
        let replacement = wait_for_peaks(&mut app, &core, key);
        assert_ne!(original.as_ref(), replacement.as_ref());
    }
}
