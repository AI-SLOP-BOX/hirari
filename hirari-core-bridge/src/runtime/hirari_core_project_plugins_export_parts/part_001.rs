

impl HirariCore {

    /// Exports the canonical MIDI model as a multi-part MusicXML score.
    /// Beats are derived through the active tempo map, and track names,
    /// note durations, velocities, lyrics, meter changes, and tempo anchors
    /// are preserved. Tempo ramp shapes are flattened to their event values.
    /// A `.mxl` path writes the compressed container; anything else
    /// writes plain MusicXML.
    pub fn export_musicxml(&self, path: &str) -> anyhow::Result<usize> {
        if path.trim().is_empty() {
            return Err(anyhow::anyhow!("MusicXML path is required"));
        }
        let notes = self
            .scheduled_midi_notes
            .lock()
            .map_err(|_| anyhow::anyhow!("MIDI note lock poisoned"))?
            .clone();
        let mut layouts = std::collections::HashMap::<u32, String>::new();
        let layout: serde_json::Value = serde_json::from_str(&self.get_project_layout_json())
            .map_err(|error| anyhow::anyhow!("project layout is invalid: {error}"))?;
        if let Some(tracks) = layout.as_array() {
            for track in tracks {
                let Some(id) = track.get("id").and_then(serde_json::Value::as_u64) else { continue };
                let name = track.get("name").and_then(serde_json::Value::as_str).unwrap_or("MIDI Part");
                layouts.insert(id as u32, name.to_owned());
            }
        }
        let mut grouped = std::collections::BTreeMap::<u32, Vec<crate::musicxml::MusicXmlExportNote>>::new();
        for note in &notes {
            let end_sample = note.start_sample.saturating_add(note.length_samples);
            let start_beat = self.samples_to_beats(note.start_sample);
            let end_beat = self.samples_to_beats(end_sample);
            grouped.entry(note.track_id).or_default().push(crate::musicxml::MusicXmlExportNote {
                start_beat,
                length_beats: (end_beat - start_beat).max(1.0 / 960.0),
                pitch: note.pitch,
                velocity: note.velocity,
                voice: note.midi_channel,
                lyric: note.lyric.clone(),
                grace: note.grace,
                hairpin: note.hairpin,
                fermata: note.fermata,
                volta: note.volta,
                breath: note.breath,
                slur_start: note.slur_start,
                slur_end: note.slur_end,
                ottava: note.ottava,
                ornament: note.ornament,
                arpeggio: note.arpeggio,
                tremolo: note.tremolo,
                gliss_start: note.gliss_start,
                gliss_end: note.gliss_end,
                cue: note.cue,
                harmonic: note.harmonic,
                fingering: note.fingering,
                let_ring: note.let_ring,
                slash_head: note.slash_head,
                string_number: note.string_number,
                parenthesized: note.parenthesized,
                stem_up: note.stem_up,
            });
        }
        let export_parts = grouped
            .into_iter()
            .map(|(track_id, notes)| crate::musicxml::MusicXmlExportPart {
                name: layouts.get(&track_id).cloned().unwrap_or_else(|| format!("MIDI {track_id}")),
                notes,
            })
            .collect::<Vec<_>>();
        if export_parts.is_empty() {
            return Err(anyhow::anyhow!("project contains no MIDI notes to export"));
        }
        let mut time_signatures = Vec::new();
        let mut tempo_events = Vec::new();
        if !self.engine_none() {
            let packed = self.tempo_read_signatures();
            if packed.len() % 3 != 0 {
                return Err(anyhow::anyhow!("project time-signature map is invalid"));
            }
            for event in packed.chunks_exact(3) {
                let numerator = event[1] as u8;
                let denominator = event[2] as u8;
                time_signatures.push(crate::musicxml::MusicXmlTimeSignature {
                    beat: event[0], numerator, denominator,
                });
            }
            let packed = self.tempo_read_events();
            if packed.len() % 3 != 0 {
                return Err(anyhow::anyhow!("project tempo map is invalid"));
            }
            for event in packed.chunks_exact(3) {
                tempo_events.push(crate::musicxml::MusicXmlExportTempoEvent {
                    beat: event[0],
                    bpm: event[1],
                });
            }
        }
        let count = export_parts.iter().map(|part| part.notes.len()).sum();
        let title = std::path::Path::new(path)
            .file_stem()
            .and_then(|value| value.to_str())
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("Hirari Score");
        let is_mxl = std::path::Path::new(path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mxl"));
        let key_signature = self.key_signature();
        let key_signature_events = self.key_signature_events_snapshot();
        // Batch 505: chord-lane symbols ride part 0 as
        // <harmony> elements (960 PPQN ticks to beats).
        let chord_events: Vec<crate::musicxml::MusicXmlChordEvent> = self
            .chord_track
            .lock()
            .map(|track| {
                track
                    .iter()
                    .map(|event| crate::musicxml::MusicXmlChordEvent {
                        beat: event.tick as f64 / 960.0,
                        root: event.root,
                        intervals: event.intervals.clone(),
                        name: event.name.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        // Batch 571: an enabled cycle range rides along as
        // MusicXML <repeat> barlines (the same range the score
        // painter draws repeat barlines for). Batch 581: with
        // no cycle enabled, the first authored repeat section
        // takes that single written range instead (declared
        // precedence: cycle wins when both exist).
        // Batch 590: every authored section is written too, so
        // a multi-section score round-trips; the cycle leads
        // the list and exact duplicates are dropped.
        let mut repeat_ranges: Vec<(f64, f64)> = Vec::new();
        if self.is_loop_enabled() {
            let start = self.samples_to_beats(self.cycle_start_sample());
            let end = self.samples_to_beats(self.cycle_end_sample());
            if end > start {
                repeat_ranges.push((start, end));
            }
        }
        if let Ok(sections) = self.repeat_sections.lock() {
            for section in sections.iter() {
                let range = (section.start_beat, section.end_beat);
                if range.1 > range.0
                    && !repeat_ranges
                        .iter()
                        .any(|&(a, b)| (a - range.0).abs() <= 1.0e-6 && (b - range.1).abs() <= 1.0e-6)
                {
                    repeat_ranges.push(range);
                }
            }
        }
        if is_mxl {
            let bytes = crate::musicxml::export_musicxml_mxl_with_repeat(
                &export_parts,
                &time_signatures,
                &tempo_events,
                title,
                &key_signature_events,
                &key_signature,
                &chord_events,
                &repeat_ranges,
            )
            .map_err(anyhow::Error::msg)?;
            std::fs::write(path, &bytes)
                .map_err(|error| anyhow::anyhow!("could not write MusicXML: {error}"))?;
        } else {
            let xml = crate::musicxml::export_musicxml_with_repeat(
                &export_parts,
                &time_signatures,
                &tempo_events,
                title,
                &key_signature_events,
                &key_signature,
                &chord_events,
                &repeat_ranges,
            )
            .map_err(anyhow::Error::msg)?;
            crate::musicxml::write_musicxml(std::path::Path::new(path), &xml)
                .map_err(anyhow::Error::msg)?;
        }
        Ok(count)
    }

    /// Collects the current project file and every referenced media asset into
    /// a self-contained archive directory. Sources are never modified; name
    /// collisions are disambiguated deterministically and a manifest records
    /// the original-to-archived mapping for relinking.
    ///
    /// Every source — layout regions first, then track freeze artifacts
    /// (`frozen_path` on frozen tracks, the same derivation
    /// `ProjectDocument::from_layout_json` uses), then OpenUTAU vocal
    /// source/rendered paths from the live mirror save persists — goes
    /// through the one containment-checked collector
    /// (`archive_collect_live_sources`): a *relative* stored path must
    /// canonical-resolve inside the project directory (a relative
    /// in-project symlink to an external file is refused by name before
    /// anything is copied, mirroring `ProjectArchive::plan`), absolute
    /// paths are allowed wherever they point, followed symlinks are
    /// accepted by content when they resolve inside, and missing/broken
    /// paths are named `missing` in the manifest. Copied files are
    /// SHA-256-verified against their source after the copy, like the
    /// packaged-archive seam.
    pub fn archive_project(&self, project_path: &str, archive_dir: &str) -> anyhow::Result<usize> {
        use std::fs;
        use std::path::Path;
        if project_path.trim().is_empty() || archive_dir.trim().is_empty() {
            return Err(anyhow::anyhow!("project and archive paths are required"));
        }
        let project = Path::new(project_path);
        if !project.is_file() {
            return Err(anyhow::anyhow!("project file does not exist"));
        }
        let root = Path::new(archive_dir);
        let layout: serde_json::Value = serde_json::from_str(&self.get_project_layout_json())
            .map_err(|_| anyhow::anyhow!("project layout is invalid"))?;
        let vocals = self
            .openutau_vocals
            .lock()
            .map_err(|_| anyhow::anyhow!("OpenUtau metadata lock poisoned"))?;
        let vocal_pairs: Vec<(&str, &str)> = vocals
            .iter()
            .map(|vocal| (vocal.source_path.as_str(), vocal.rendered_audio_path.as_str()))
            .collect();
        let sources = archive_live_source_paths(&layout, &vocal_pairs);
        let project_root = crate::support_parent_dir::parent_or_dot(project);
        let (collected, manifest) = archive_collect_live_sources(project_root, &sources, root)?;
        fs::copy(
            project,
            root.join(
                project
                    .file_name()
                    .unwrap_or_else(|| std::ffi::OsStr::new("project.hirari")),
            ),
        )?;
        fs::write(root.join("archive-manifest.tsv"), manifest)?;
        Ok(collected)
    }

    /// Read-only canonical native route snapshot for CLI, UI, and automation.
    pub fn audio_routes_json(&self) -> String {
        self.engine_opt()
            .map(|engine| engine.get_routing_snapshot_json())
            .unwrap_or_else(|| "[]".to_owned())
    }

    /// Every live track's plug-in chain in one graph-locked read (REQ-669):
    /// `[{track_id, plugins:[{index, bypassed, parameters:[f32]}]}]`. EQ
    /// thumbnails and plugin strips poll this once per frame instead of one
    /// locked call per track/instance/parameter.
    pub fn plugin_parameters_snapshot_json(&self) -> String {
        self.engine_opt()
            .map(|engine| {
                crate::engine_analysis_reads::plugin_parameters_snapshot_json(
                    engine.get_core(),
                )
            })
            .unwrap_or_else(|| "[]".to_owned())
    }

    /// Returns the native canonical WAVE/WAVE64 parser diagnostic. This keeps
    /// UI callers from duplicating format parsing and preserves native error
    /// reasons across the CXX boundary. The supported-format gate is owned
    /// here so the C++ loader only ever sees formats it can parse.
    pub fn read_wav_diagnostic_json(&self, path: &str, format: u32) -> String {
        let Some(engine) = self.engine_opt() else {
            return "{\"ok\":false,\"code\":\"engine_unavailable\"}".to_owned();
        };
        if format > 1 {
            return "{\"ok\":false,\"code\":\"unsupported_wave_format\",\"retryable\":false}"
                .to_owned();
        }
        engine.read_wav_diagnostic_json(path, format).to_string()
    }

    /// Validates a published WAV without touching the native graph. When
    /// `require_audio` is true, the data chunk must contain at least one
    /// non-zero byte; callers rendering an intentionally silent project can
    /// pass false.
    pub fn validate_render_output(&self, path: &str, require_audio: bool) -> bool {
        if !is_wav_output_path(path) {
            return false;
        }
        validate_render_wave_file(std::path::Path::new(path), require_audio).unwrap_or(false)
    }

    pub fn validate_render_output_diagnostic_json(
        &self,
        path: &str,
        require_audio: bool,
    ) -> String {
        let result = if !is_wav_output_path(path) {
            crate::bridge_error::BridgeError::new(
                "invalid_render_path",
                "render output must be a WAV path",
            )
        } else {
            match std::fs::File::open(path) {
                Ok(_) => {}
                Err(error) => {
                    return serde_json::json!({
                        "code": "render_output_unreadable",
                        "message": error.to_string(),
                        "retryable": true,
                    })
                    .to_string();
                }
            }
            let valid = validate_render_wave_file(std::path::Path::new(path), require_audio)
                .unwrap_or(false);
            if valid {
                return serde_json::json!({
                    "ok": true,
                    "operation": "validate_render_output",
                    "path": path,
                    "require_audio": require_audio,
                })
                .to_string();
            }
            crate::bridge_error::BridgeError::new(
                "invalid_render_output",
                "WAV output failed structural or sample validation",
            )
        };
        serde_json::to_string(&result)
            .unwrap_or_else(|_| "{\"code\":\"diagnostic_serialization_failed\"}".to_owned())
    }

    /// Renders the sample range [start_sample, end_sample) to a file
    /// (bounce section / bounce selection). The cycle brace drives it.
    pub fn bounce_project_range(
        &self,
        path: &str,
        format: u32,
        start_sample: u64,
        end_sample: u64,
    ) -> bool {
        if !is_wav_output_path(path) || format > 3 {
            return false;
        }
        if end_sample <= start_sample {
            return false;
        }
        self.engine_opt().is_some_and(|e| {
            e.bounce_project_range(path, format, start_sample, end_sample)
        })
    }

    /// Schedules a mix or sample range on the render worker. The destination
    /// is published atomically only if it is still available when rendering ends.
    pub fn queue_audio_export(
        &self,
        path: &std::path::Path,
        format: u32,
        range: Option<std::ops::Range<u64>>,
        tail_seconds: f32,
    ) -> anyhow::Result<()> {
        let path_text = path.to_str().context("The output path must be valid UTF-8")?;
        anyhow::ensure!(is_wav_output_path(path_text), "Choose a file ending in .wav");
        anyhow::ensure!(format <= 3, "Unsupported audio format");
        anyhow::ensure!(range.as_ref().is_none_or(|span| !span.is_empty()), "The selected cycle range is empty");
        match std::fs::symlink_metadata(path) {
            Ok(_) => anyhow::bail!("A file already exists at this destination"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("Could not check the export destination"),
        }
        anyhow::ensure!(crate::support_parent_dir::parent_or_dot(path).is_dir(), "The destination folder does not exist");
        let engine = self.engine_opt().context("Audio engine is unavailable")?;
        let tail_millis = (Self::bounded_render_tail_seconds(tail_seconds) * 1_000.0) as u32;
        if !engine.queue_project_export(path_text, format, range, tail_millis) {
            if self.recording_preview_active() {
                anyhow::bail!("Finish recording before exporting audio");
            }
            anyhow::bail!("The audio engine could not queue the export");
        }
        Ok(())
    }

    pub fn audio_export_failure(&self) -> Option<&'static str> {
        self.engine_opt()?.bounce_failure()
    }

    pub fn bounce_project(&self, path: &str, format: u32) -> bool {
        if !is_wav_output_path(path) {
            return false;
        }
        if format > 3 {
            return false;
        }
        let completed = self
            .engine_opt()
            .is_some_and(|e| e.bounce_project(path, format));
        if !completed {
            return false;
        }

        // Format 0 is the native WAV path. Do not report success until the
        // output is published and has a structurally valid RIFF/WAVE header.
        if format == 0 || format == 1 || format == 2 || format == 3 {
            return self.validate_render_output(path, false);
        }
        std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
    }

    /// Structured bounce result for CLI/automation callers. The legacy bool
    /// API remains available for existing UI bindings. Validation and the
    /// resulting JSON codes live here; the engine only performs the render and
    /// reports success, so both entry points accept exactly the same paths.
    pub fn bounce_project_diagnostic_json(&self, path: &str, format: u32) -> String {
        if let Some(rejection) = bounce_diagnostic_rejection(path, format) {
            return rejection.to_owned();
        }
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        if engine.bounce_project(path, format) {
            "{\"ok\":true}".to_owned()
        } else if self.recording_preview_active() {
            "{\"code\":\"recording_active\",\"retryable\":true}".to_owned()
        } else {
            "{\"code\":\"bounce_failed\",\"retryable\":true}".to_owned()
        }
    }

    /// Exposes the render graph's currently addressable targets to CLI, UI,
    /// and automation clients. This is deliberately derived from the native
    /// layout snapshot so an agent cannot render a stale or invented track.
    pub fn render_target_catalog_diagnostic_json(&self) -> String {
        let Some(engine) = self.engine_opt() else {
            return "{\"code\":\"engine_unavailable\",\"retryable\":true}".to_owned();
        };
        let layout: serde_json::Value =
            match serde_json::from_str(engine.project_layout_json().as_str()) {
                Ok(value) => value,
                Err(_) => {
                    return "{\"code\":\"invalid_project_snapshot\",\"retryable\":false}"
                        .to_owned();
                }
            };
        let Some(tracks) = layout.as_array() else {
            return "{\"code\":\"invalid_project_snapshot\",\"retryable\":false}".to_owned();
        };
        let mut targets = Vec::with_capacity(tracks.len() + 1);
        for track in tracks {
            let Some(source_id) = track.get("id").and_then(serde_json::Value::as_u64) else {
                return "{\"code\":\"invalid_track_id\",\"retryable\":false}".to_owned();
            };
            if source_id == 0 || source_id > u32::MAX as u64 {
                return "{\"code\":\"invalid_track_id\",\"retryable\":false}".to_owned();
            }
            let name = track
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("Track");
            let kind = match track.get("type").and_then(serde_json::Value::as_str) {
                Some("Bus") if name.starts_with("Aux ") => "Aux",
                Some("Bus") => "Bus",
                Some("Midi") => "Midi",
                Some("Instrument") => "Instrument",
                Some("Vocal") => "Vocal",
                _ => "Track",
            };
            targets.push(serde_json::json!({
                "target_id": format!("track:{source_id}"),
                "kind": kind,
                "source_id": source_id,
                "name": name,
                "pre_fader": false,
                "include_inserts": true,
                "include_tail": true,
            }));
        }
        targets.push(serde_json::json!({
            "target_id": "master",
            "kind": "Master",
            "source_id": 0,
            "name": "Master",
            "pre_fader": false,
            "include_inserts": true,
            "include_tail": true,
        }));
        serde_json::json!({
            "ok": true,
            "operation": "render_target_catalog",
            "targets": targets,
        })
        .to_string()
    }

    /// Media-pool snapshot for the PROJECT page pool card: every audio
    /// clip's stored source path with its owning track/clip and an
    /// existence flag, plus the recursive audio-file listing of the
    /// project folder (the UI subtracts the used set to find orphans).
    /// The layout JSON the arrange mirror parses carries each region's
    /// `path`, but the UI mirror drops it, so the grouping identity
    /// lives only here. Existence and the folder walk are filesystem
    /// work done in this one diagnostic read (the UI caches the parsed
    /// snapshot behind a TTL, like the plugin-favorite catalog); the
    /// walk only lists names — it never probes or hashes bytes the way
    /// the worker-thread library scan (`queue_library_scan`) does, and
    /// it must not reuse that scan because applying it would replace
    /// the preview library catalog. `project_dir` is the parent of the
    /// saved project file; empty means relative clip paths resolve
    /// against the process directory only. The extension set mirrors
    /// the library scan's (`collect_audio_files`).
    pub fn media_pool_diagnostic_json(&self, project_dir: &str) -> String {
        if project_dir.contains('\0') {
            return "{\"ok\":false,\"code\":\"invalid_project_dir\",\"retryable\":false}"
                .to_owned();
        }
        let layout: serde_json::Value =
            match serde_json::from_str(self.get_project_layout_json().as_str()) {
                Ok(value) => value,
                Err(_) => {
                    return "{\"ok\":false,\"code\":\"invalid_project_snapshot\",\"retryable\":false}"
                        .to_owned();
                }
            };
        let Some(tracks) = layout.as_array() else {
            return "{\"ok\":false,\"code\":\"invalid_project_snapshot\",\"retryable\":false}"
                .to_owned();
        };
        let dir = if project_dir.is_empty() {
            None
        } else {
            Some(std::path::Path::new(project_dir))
        };
        let mut clips = Vec::new();
        for track in tracks {
            let Some(track_id) = track
                .get("id")
                .and_then(serde_json::Value::as_u64)
                .and_then(|id| u32::try_from(id).ok())
            else {
                continue;
            };
            let track_name = track
                .get("name")
                .and_then(serde_json::Value::as_str)
                .filter(|name| !name.is_empty())
                .map_or_else(|| format!("Track {track_id}"), str::to_owned);
            let Some(regions) = track.get("regions").and_then(serde_json::Value::as_array)
            else {
                continue;
            };
            for region in regions {
                let Some(path) = region
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .filter(|path| !path.is_empty())
                else {
                    continue;
                };
                if !media_pool_audio_extension(std::path::Path::new(path)) {
                    continue;
                }
                let clip_id = region
                    .get("id")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|id| i32::try_from(id).ok())
                    .unwrap_or(0);
                clips.push(serde_json::json!({
                    "path": path,
                    "track_id": track_id,
                    "track_name": track_name,
                    "clip_id": clip_id,
                    "exists": media_pool_file_exists(path, dir),
                }));
            }
        }
        let mut project_files: Vec<String> = Vec::new();
        let mut truncated = false;
        if let Some(dir) = dir {
            if dir.is_dir() {
                let mut paths: Vec<std::path::PathBuf> = Vec::new();
                collect_media_pool_files(dir, &mut paths, &mut truncated);
                paths.sort();
                project_files = paths
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect();
            }
        }
        serde_json::json!({
            "ok": true,
            "operation": "media_pool",
            "project_dir": project_dir,
            "clips": clips,
            "project_files": project_files,
            "truncated": truncated,
        })
        .to_string()
    }
}
