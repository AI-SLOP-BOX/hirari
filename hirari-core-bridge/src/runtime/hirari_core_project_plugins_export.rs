//! Bounce/export helpers for HirariCore, split out of hirari_core_project_plugins.rs.
use super::*;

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

    /// Copies every referenced existing media file of the saved project
    /// document into `<project_dir>/Media/` and rewrites the document's
    /// region paths to the collected `Media/<name>` relative forms, then
    /// saves the document back to `project_path`. Transactional with
    /// respect to the document: all copies are made and verified (size +
    /// content checksum) before any path is rewritten or the file is
    /// saved, and a copy/verify/save failure removes the files copied by
    /// this run and leaves the saved document unchanged. Referenced
    /// files that do not exist (including relative paths escaping the
    /// project directory, which loading refuses) stay referenced
    /// verbatim, are listed in `missing`, and are never fabricated.
    /// Name collisions in `Media/` are suffixed (`take-1.wav`, ...) and
    /// differing content is never overwritten; an existing target with
    /// identical content is reused. A second run therefore copies
    /// nothing (`copied: 0`). The live engine session is not reloaded
    /// here: callers that own the session reload when it is clean, so
    /// unsaved edits are never silently discarded by a collect. The
    /// write goes through `SovereignPersistence::save_document` (the
    /// same atomic save `save_atomic` publishes with) rather than the
    /// file-backed admission gate, so media that is already missing
    /// does not block collecting the files that do exist; the rewritten
    /// document still passes full `validate()`.
    pub fn collect_media_diagnostic_json(&self, project_path: &str) -> String {
        fn failure(code: &str, message: String, retryable: bool) -> String {
            serde_json::json!({
                "ok": false,
                "code": code,
                "message": message,
                "retryable": retryable,
            })
            .to_string()
        }
        if project_path.trim().is_empty() || project_path.contains('\0') {
            return failure(
                "invalid_project_path",
                "project path must not be empty".to_owned(),
                false,
            );
        }
        let Ok(_project_transaction) = self.project_transaction.lock() else {
            return failure(
                "project_transaction_unavailable",
                "project transaction lock poisoned".to_owned(),
                true,
            );
        };
        let project_file = std::path::Path::new(project_path);
        if !project_file.is_file() {
            return failure(
                "project_not_found",
                format!("saved project file does not exist: {project_path}"),
                false,
            );
        }
        let project_dir = project_file
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."))
            .to_path_buf();
        let Ok(canonical_project_dir) = std::fs::canonicalize(&project_dir) else {
            return failure(
                "invalid_project_dir",
                format!("project directory does not exist: {}", project_dir.display()),
                false,
            );
        };
        let mut document =
            match crate::project::ProjectDocument::load(project_path) {
                Ok(document) => document,
                Err(error) => {
                    return failure(
                        "project_corrupt",
                        format!("saved project file could not be read as a project: {error}"),
                        false,
                    );
                }
            };
        let media_dir = project_dir.join("Media");
        let canonical_media_dir = std::fs::canonicalize(&media_dir).ok();

        #[derive(Clone, Copy, PartialEq, Eq)]
        enum CollectStatus {
            NeedsCopy,
            Copied,
            AlreadyCollected,
            Missing,
        }
        struct PlannedSource {
            stored: String,
            resolved: std::path::PathBuf,
            key: std::path::PathBuf,
            status: CollectStatus,
            target_relative: Option<String>,
        }
        // Distinct referenced sources in first-appearance (document
        // region) order. Several regions sharing one file plan one copy.
        let mut planned: Vec<PlannedSource> = Vec::new();
        let mut planned_index: std::collections::HashMap<std::path::PathBuf, usize> =
            std::collections::HashMap::new();
        for region in &document.regions {
            let stored = region.path.clone();
            if stored.trim().is_empty() {
                continue;
            }
            let stored_path = std::path::Path::new(&stored);
            let escapes = !stored_path.is_absolute()
                && stored_path
                    .components()
                    .any(|component| component == std::path::Component::ParentDir);
            let resolved =
                crate::project::resolve_media_path(&stored, Some(&project_dir));
            let key = if escapes {
                resolved.clone()
            } else {
                std::fs::canonicalize(&resolved).unwrap_or_else(|_| resolved.clone())
            };
            if planned_index.contains_key(&key) {
                continue;
            }
            let (status, target_relative) = if escapes || !resolved.is_file() {
                (CollectStatus::Missing, None)
            } else if canonical_media_dir
                .as_ref()
                .is_some_and(|media| key.starts_with(media))
            {
                let relative = key
                    .strip_prefix(&canonical_project_dir)
                    .unwrap_or(&key);
                (
                    CollectStatus::AlreadyCollected,
                    Some(collect_media_relative_string(relative)),
                )
            } else {
                (CollectStatus::NeedsCopy, None)
            };
            planned_index.insert(key.clone(), planned.len());
            planned.push(PlannedSource {
                stored,
                resolved,
                key,
                status,
                target_relative,
            });
        }

        // Copy phase: nothing in the document has been rewritten yet, so
        // any failure below leaves the saved file untouched.
        let mut copied_files: Vec<std::path::PathBuf> = Vec::new();
        let cleanup_copied = |files: &[std::path::PathBuf]| {
            for file in files {
                let _ = std::fs::remove_file(file);
            }
        };
        if planned
            .iter()
            .any(|source| source.status == CollectStatus::NeedsCopy)
        {
            if let Err(error) = std::fs::create_dir_all(&media_dir) {
                return failure(
                    "media_dir_unavailable",
                    format!("could not create {}: {error}", media_dir.display()),
                    true,
                );
            }
        }
        let mut copied_count = 0usize;
        for source in &mut planned {
            if source.status != CollectStatus::NeedsCopy {
                continue;
            }
            let Some((source_len, source_checksum)) =
                collect_media_fingerprint(&source.resolved)
            else {
                cleanup_copied(&copied_files);
                return failure(
                    "collect_copy_failed",
                    format!("referenced media became unreadable: {}", source.stored),
                    true,
                );
            };
            let file_name = source
                .resolved
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "asset".to_owned());
            let stem = source
                .resolved
                .file_stem()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "asset".to_owned());
            let extension = source
                .resolved
                .extension()
                .map(|ext| ext.to_string_lossy().into_owned());
            let mut suffix = 0u32;
            loop {
                let candidate_name = if suffix == 0 {
                    file_name.clone()
                } else {
                    match &extension {
                        Some(ext) => format!("{stem}-{suffix}.{ext}"),
                        None => format!("{stem}-{suffix}"),
                    }
                };
                let target = media_dir.join(&candidate_name);
                if std::fs::symlink_metadata(&target).is_ok() {
                    // Never overwrite differing content: reuse only an
                    // identical target, otherwise suffix and retry.
                    let identical = target.is_file()
                        && collect_media_fingerprint(&target)
                            == Some((source_len, source_checksum));
                    if identical {
                        source.status = CollectStatus::AlreadyCollected;
                        source.target_relative =
                            Some(format!("Media/{candidate_name}"));
                        break;
                    }
                    suffix += 1;
                    if suffix > 10_000 {
                        cleanup_copied(&copied_files);
                        return failure(
                            "collect_copy_failed",
                            format!(
                                "too many name collisions collecting {}",
                                source.stored
                            ),
                            true,
                        );
                    }
                    continue;
                }
                if let Err(error) = std::fs::copy(&source.resolved, &target) {
                    cleanup_copied(&copied_files);
                    return failure(
                        "collect_copy_failed",
                        format!("could not copy {} into {}: {error}", source.stored, target.display()),
                        true,
                    );
                }
                if collect_media_fingerprint(&target) != Some((source_len, source_checksum)) {
                    let _ = std::fs::remove_file(&target);
                    cleanup_copied(&copied_files);
                    return failure(
                        "collect_verify_failed",
                        format!("copied media failed verification: {}", target.display()),
                        true,
                    );
                }
                copied_files.push(target);
                copied_count += 1;
                source.status = CollectStatus::Copied;
                source.target_relative = Some(format!("Media/{candidate_name}"));
                break;
            }
        }

        // Rewrite phase: only verified copies (or sources already under
        // Media/) become relative document paths. Missing sources keep
        // their stored path verbatim.
        let target_by_key: std::collections::HashMap<&std::path::PathBuf, &str> = planned
            .iter()
            .filter_map(|source| {
                source
                    .target_relative
                    .as_deref()
                    .map(|target| (&source.key, target))
            })
            .collect();
        let mut clips_rewritten = 0usize;
        for region in &mut document.regions {
            let stored_path = std::path::Path::new(&region.path);
            if !stored_path.is_absolute()
                && stored_path
                    .components()
                    .any(|component| component == std::path::Component::ParentDir)
            {
                continue;
            }
            let resolved =
                crate::project::resolve_media_path(&region.path, Some(&project_dir));
            let key = std::fs::canonicalize(&resolved).unwrap_or(resolved);
            if let Some(target) = target_by_key.get(&key) {
                if region.path != *target {
                    region.path = (*target).to_owned();
                    clips_rewritten += 1;
                }
            }
        }
        if let Err(error) = document.validate() {
            cleanup_copied(&copied_files);
            return failure(
                "collect_document_invalid",
                format!("rewritten project would be invalid: {error}"),
                false,
            );
        }
        let saved = clips_rewritten > 0;
        if saved {
            if let Err(error) =
                crate::persistence::SovereignPersistence::save_document(project_path, &document)
            {
                cleanup_copied(&copied_files);
                return failure(
                    "collect_save_failed",
                    format!("could not save the collected project: {error}"),
                    true,
                );
            }
        }

        let missing: Vec<String> = planned
            .iter()
            .filter(|source| source.status == CollectStatus::Missing)
            .map(|source| source.stored.clone())
            .collect();
        let already_collected = planned
            .iter()
            .filter(|source| source.status == CollectStatus::AlreadyCollected)
            .count();
        let entries = planned
            .iter()
            .map(|source| {
                let status = match source.status {
                    CollectStatus::Copied => "copied",
                    CollectStatus::AlreadyCollected => "already_collected",
                    CollectStatus::Missing | CollectStatus::NeedsCopy => "missing",
                };
                serde_json::json!({
                    "source": source.stored,
                    "target": source.target_relative,
                    "status": status,
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({
            "ok": true,
            "operation": "collect_media",
            "project_dir": project_dir.to_string_lossy().into_owned(),
            "media_dir": "Media",
            "referenced": planned.len(),
            "copied": copied_count,
            "already_collected": already_collected,
            "missing_count": missing.len(),
            "missing": missing,
            "clips_rewritten": clips_rewritten,
            "saved": saved,
            "entries": entries,
        })
        .to_string()
    }

    /// Saved-version listing for the PROJECT page Versions card: the
    /// project-history commits reachable from HEAD (newest first, via
    /// `ProjectHistoryStore::log`), plus the current branch/head. Fields
    /// are the stored commit fields as-is (`commit_id`, `parent`,
    /// `branch`, `message`, `created_unix_seconds`, `snapshot_hash`) —
    /// no time conversion happens here. A project that has no history
    /// store yet lists empty (`ok: true`, no commits) and the probe
    /// deliberately does not open the store, because opening one would
    /// create the `.hirari/history` directories as a side effect of a
    /// paint-time read.
    pub fn project_versions_diagnostic_json(&self, project_path: &str) -> String {
        if project_path.trim().is_empty() || project_path.contains('\0') {
            return "{\"ok\":false,\"code\":\"invalid_project_path\",\"retryable\":false}"
                .to_owned();
        }
        let Some(store) = open_existing_project_history(project_path) else {
            return serde_json::json!({
                "ok": true,
                "operation": "project_versions",
                "branch": "",
                "head": serde_json::Value::Null,
                "commits": [],
            })
            .to_string();
        };
        let listing = store.status().and_then(|status| {
            let head = status.head.clone();
            store.log(64).map(|commits| (status, head, commits))
        });
        match listing {
            Ok((status, head, commits)) => {
                let commits = commits
                    .iter()
                    .map(|commit| {
                        serde_json::json!({
                            "commit_id": commit.commit_id,
                            "parent": commit.parent,
                            "branch": commit.branch,
                            "message": commit.message,
                            "created_unix_seconds": commit.created_unix_seconds,
                            "snapshot_hash": commit.snapshot_hash,
                        })
                    })
                    .collect::<Vec<_>>();
                serde_json::json!({
                    "ok": true,
                    "operation": "project_versions",
                    "branch": status.branch,
                    "head": head,
                    "commits": commits,
                })
                .to_string()
            }
            Err(error) => serde_json::json!({
                "ok": false,
                "code": "project_history_unavailable",
                "message": error.to_string(),
                "retryable": true,
            })
            .to_string(),
        }
    }

    /// Diff summary of one saved version against HEAD, for the Versions
    /// card's selected-commit readout: `ProjectHistoryStore::diff_commits`
    /// from the selected commit to the current HEAD. The response carries
    /// the changed section names as stored plus one lean entry per change
    /// (section/operation/entity only — hashes and field values stay in
    /// the store record, mirroring the diff struct's own bounded-fields
    /// rule). Callers painting this per frame should cache by
    /// (path, commit, head); each call loads two snapshots.
    pub fn project_version_diff_diagnostic_json(
        &self,
        project_path: &str,
        commit_id: &str,
    ) -> String {
        if project_path.trim().is_empty() || project_path.contains('\0') {
            return "{\"ok\":false,\"code\":\"invalid_project_path\",\"retryable\":false}"
                .to_owned();
        }
        if commit_id.trim().is_empty() || commit_id.contains('\0') {
            return "{\"ok\":false,\"code\":\"invalid_commit_id\",\"retryable\":false}".to_owned();
        }
        let Some(store) = open_existing_project_history(project_path) else {
            return serde_json::json!({
                "ok": false,
                "code": "project_history_unavailable",
                "message": "no project history for this project yet",
                "retryable": false,
            })
            .to_string();
        };
        let head = match store.status().and_then(|status| {
            status
                .head
                .ok_or_else(|| anyhow::anyhow!("project history has no HEAD commit yet"))
        }) {
            Ok(head) => head,
            Err(error) => {
                return serde_json::json!({
                    "ok": false,
                    "code": "no_head_commit",
                    "message": error.to_string(),
                    "retryable": false,
                })
                .to_string();
            }
        };
        match store.diff_commits(commit_id, &head) {
            Ok(diff) => {
                let changes = diff
                    .changes
                    .iter()
                    .map(|change| {
                        serde_json::json!({
                            "section": change.section,
                            "operation": change.operation,
                            "entity_id": change.entity_id,
                        })
                    })
                    .collect::<Vec<_>>();
                serde_json::json!({
                    "ok": true,
                    "operation": "project_version_diff",
                    "from": diff.from,
                    "to": diff.to,
                    "changed_sections": diff.changed_sections,
                    "change_count": changes.len(),
                    "changes": changes,
                })
                .to_string()
            }
            Err(error) => serde_json::json!({
                "ok": false,
                "code": "project_version_diff_failed",
                "message": error.to_string(),
                "retryable": false,
            })
            .to_string(),
        }
    }

    /// Diff summary of one backup generation against the current
    /// saved project file, for the backups card's confirm row: the
    /// same `SnapshotDiff` machinery as `project_version_diff`
    /// (`ProjectHistoryStore::diff_documents`) over the two files'
    /// documents — the backup generation against the on-disk project
    /// file, never unsaved editor state. The response shape mirrors
    /// the versions diff (`changed_sections`, `change_count`,
    /// lean `changes` entries) with `from` naming the generation
    /// (`backup:{generation}`) and `to` the saved file. Read-only:
    /// neither file is mutated. Generation resolution goes through
    /// `PersistenceOrchestrator::recovery_candidates` — the same
    /// `.bak.{n}` listing the restore path uses — so no path math is
    /// duplicated here. Failures are codes: `current_project_missing`
    /// / `current_project_corrupt` for the saved file,
    /// `backup_generation_missing` / `backup_corrupt` for the
    /// generation. Callers painting this per frame should cache by
    /// (path, generation, current file mtime/len); each call loads
    /// two documents.
    pub fn backup_diff_diagnostic_json(&self, project_path: &str, generation: u32) -> String {
        fn failure(code: &str, message: String) -> String {
            serde_json::json!({
                "ok": false,
                "code": code,
                "message": message,
                "retryable": false,
            })
            .to_string()
        }
        if project_path.trim().is_empty() || project_path.contains('\0') {
            return "{\"ok\":false,\"code\":\"invalid_project_path\",\"retryable\":false}"
                .to_owned();
        }
        if generation == 0 {
            return "{\"ok\":false,\"code\":\"invalid_generation\",\"retryable\":false}"
                .to_owned();
        }
        let project_file = std::path::Path::new(project_path);
        if !project_file.is_file() {
            return failure(
                "current_project_missing",
                format!("saved project file does not exist: {project_path}"),
            );
        }
        let candidates =
            match crate::persistence::PersistenceOrchestrator::recovery_candidates(project_path)
            {
                Ok(candidates) => candidates,
                Err(error) => {
                    return failure(
                        "backup_generation_missing",
                        format!("no backup generations readable for this project: {error}"),
                    );
                }
            };
        let Some(candidate) = candidates
            .into_iter()
            .find(|candidate| candidate.generation == generation)
        else {
            return failure(
                "backup_generation_missing",
                format!("backup generation {generation} does not exist for this project"),
            );
        };
        let current = match crate::project::ProjectDocument::load(project_path) {
            Ok(document) => document,
            Err(error) => {
                return failure(
                    "current_project_corrupt",
                    format!("saved project file could not be read as a project: {error}"),
                );
            }
        };
        let backup_path = candidate.path.to_string_lossy().into_owned();
        let backup = match crate::project::ProjectDocument::load(&backup_path) {
            Ok(document) => document,
            Err(error) => {
                return failure(
                    "backup_corrupt",
                    format!("backup generation {generation} could not be read as a project: {error}"),
                );
            }
        };
        let from = format!("backup:{generation}");
        match crate::project_history::ProjectHistoryStore::diff_documents(
            &backup,
            &current,
            &from,
            "saved_file",
        ) {
            Ok(diff) => {
                let changes = diff
                    .changes
                    .iter()
                    .map(|change| {
                        serde_json::json!({
                            "section": change.section,
                            "operation": change.operation,
                            "entity_id": change.entity_id,
                        })
                    })
                    .collect::<Vec<_>>();
                serde_json::json!({
                    "ok": true,
                    "operation": "project_backup_diff",
                    "from": diff.from,
                    "to": diff.to,
                    "generation": generation,
                    "changed_sections": diff.changed_sections,
                    "change_count": changes.len(),
                    "changes": changes,
                })
                .to_string()
            }
            Err(error) => failure(
                "backup_diff_failed",
                format!("backup generation {generation} could not be diffed: {error}"),
            ),
        }
    }

    /// Restores one saved version into the live project: the store's
    /// `revert_and_restore`, then an engine reload from the restored
    /// file. Store semantics the caller must surface honestly: the
    /// current on-disk file bytes are snapshotted in memory only for
    /// rollback (they are NOT committed first), the file is replaced
    /// with the target snapshot, and the target is published as a new
    /// `revert {commit_id}` commit whose parent is the previous HEAD —
    /// so the previous HEAD stays reachable in `log`, but unsaved
    /// editor state that never reached the file is lost on reload.
    /// Failures before the file swap (identity mismatch, unknown
    /// commit, checksum) leave file and engine untouched, and a failed
    /// revert commit rolls the file bytes back; the one partial state
    /// is a successful revert whose engine reload fails, reported as
    /// `version_reload_failed` with the new commit id named.
    pub fn project_version_restore_diagnostic_json(
        &self,
        project_path: &str,
        commit_id: &str,
    ) -> String {
        if project_path.trim().is_empty() || project_path.contains('\0') {
            return "{\"ok\":false,\"code\":\"invalid_project_path\",\"retryable\":false}"
                .to_owned();
        }
        if commit_id.trim().is_empty() || commit_id.contains('\0') {
            return "{\"ok\":false,\"code\":\"invalid_commit_id\",\"retryable\":false}".to_owned();
        }
        let Some(store) = open_existing_project_history(project_path) else {
            return serde_json::json!({
                "ok": false,
                "code": "project_history_unavailable",
                "message": "no project history for this project yet",
                "retryable": false,
            })
            .to_string();
        };
        match store.revert_and_restore(project_path, commit_id) {
            Ok(new_commit) => {
                if self.load_project(project_path) {
                    serde_json::json!({
                        "ok": true,
                        "operation": "project_version_restore",
                        "restored_commit": commit_id,
                        "new_commit": new_commit.commit_id,
                        "message": new_commit.message,
                    })
                    .to_string()
                } else {
                    serde_json::json!({
                        "ok": false,
                        "code": "version_reload_failed",
                        "message": format!(
                            "version {} was restored to disk and history as commit {} \
                             but the engine could not reload it",
                            commit_id, new_commit.commit_id
                        ),
                        "restored_commit": commit_id,
                        "new_commit": new_commit.commit_id,
                    })
                    .to_string()
                }
            }
            Err(error) => serde_json::json!({
                "ok": false,
                "code": "project_version_restore_failed",
                "message": error.to_string(),
                "retryable": true,
            })
            .to_string(),
        }
    }

}

/// Opens the project-history store beside `project_path` only when one
/// already exists. The existence probe is the `HEAD` file
/// `open_at_root` writes on creation: without it there is no store to
/// read, and opening one would create `.hirari/history` as a side
/// effect of a list/diff read. Callers that publish history
/// (`revert_and_restore` inside the restore diagnostic) only run after
/// this probe passes, so they never create a store implicitly either.
fn open_existing_project_history(
    project_path: &str,
) -> Option<crate::project_history::ProjectHistoryStore> {
    let parent = std::path::Path::new(project_path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    if !parent
        .join(".hirari")
        .join("history")
        .join("HEAD")
        .is_file()
    {
        return None;
    }
    crate::project_history::ProjectHistoryStore::open_project_file(project_path).ok()
}

/// Upper bound on the project-folder listing one media-pool read
/// returns, so a huge folder cannot make a paint-time diagnostic walk
/// unbounded.
const MEDIA_POOL_MAX_FILES: usize = 8192;

/// The library scan's audio extension set (`collect_audio_files` in
/// the preview runtime), shared by the clip filter and the orphan
/// folder walk so both sides agree on what counts as media.
fn media_pool_audio_extension(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "wav" | "wave" | "aif" | "aiff" | "flac" | "mp3" | "ogg" | "oga" | "m4a" | "aac"
            )
        })
}

/// `(len, checksum)` identity of one media file for Collect Media's
/// never-overwrite-differing-content rule and post-copy verification.
/// Reuses the freeze cache's SHA-256-derived checksum; collecting is an
/// explicit user action (unlike the paint-time pool read), so reading
/// the bytes here is acceptable.
fn collect_media_fingerprint(path: &std::path::Path) -> Option<(u64, u64)> {
    let len = std::fs::metadata(path).ok()?.len();
    let bytes = std::fs::read(path).ok()?;
    Some((
        len,
        crate::persistence::PersistenceOrchestrator::calculate_checksum(&bytes),
    ))
}

/// A collected target as stored in the document: project-relative with
/// `/` separators on every platform.
fn collect_media_relative_string(relative: &std::path::Path) -> String {
    let text = relative.to_string_lossy().into_owned();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text
    }
}

/// Every media path the live archive collects, in manifest order:
/// layout region paths (track order), then freeze artifacts
/// (`frozen_path` on tracks the layout marks `frozen` — the same
/// derivation `ProjectDocument::from_layout_json` turns into
/// `freeze_artifacts`), then OpenUTAU vocal source/rendered paths.
/// `vocal_pairs` are `(source_path, rendered_audio_path)` rows from the
/// live OpenUTAU mirror, taken by the caller so this stays a pure
/// extraction over the two shapes already at the archive seam.
fn archive_live_source_paths(
    layout: &serde_json::Value,
    vocal_pairs: &[(&str, &str)],
) -> Vec<String> {
    let mut sources = Vec::new();
    let Some(tracks) = layout.as_array() else {
        return sources;
    };
    for track in tracks {
        if let Some(regions) = track.get("regions").and_then(|v| v.as_array()) {
            for region in regions {
                if let Some(path) = region
                    .get("path")
                    .and_then(|v| v.as_str())
                    .filter(|p| !p.is_empty())
                {
                    sources.push(path.to_owned());
                }
            }
        }
    }
    for track in tracks {
        if track.get("frozen").and_then(|v| v.as_bool()) == Some(true) {
            if let Some(path) = track
                .get("frozen_path")
                .and_then(|v| v.as_str())
                .filter(|p| !p.trim().is_empty())
            {
                sources.push(path.to_owned());
            }
        }
    }
    for (source_path, rendered_audio_path) in vocal_pairs {
        for path in [*source_path, *rendered_audio_path] {
            if !path.trim().is_empty() {
                sources.push(path.to_owned());
            }
        }
    }
    sources
}

/// Containment-checked collector behind `archive_project`, applying the
/// packaged-archive seam's rule (`ProjectArchive::plan`/
/// `resolve_path_checked`) to the live UI archive: a *relative* stored
/// path must canonical-resolve inside the project root — a relative
/// in-project symlink to an external file is refused by name *before*
/// the archive directory is created or anything is copied, instead of
/// embedding the external bytes. Absolute paths are allowed wherever
/// they point; followed symlinks are accepted by content when they
/// resolve inside; missing/broken paths pass resolution through and
/// are recorded `missing`. Copies are SHA-256-verified against the
/// source after copying (and a mismatch removes the copy and refuses),
/// mirroring `ProjectArchive::create`. Returns the number of distinct
/// files copied and the manifest text (`source\tarchived\tstatus`
/// lines, one per occurrence, duplicates reusing the first target).
fn archive_collect_live_sources(
    project_root: &std::path::Path,
    sources: &[String],
    archive_root: &std::path::Path,
) -> anyhow::Result<(usize, String)> {
    use std::collections::{HashMap, HashSet};
    use std::fs;
    use std::path::PathBuf;

    struct Planned {
        source: String,
        resolved: PathBuf,
        target: PathBuf,
        present: bool,
    }

    let assets = archive_root.join("Assets");
    let mut planned: Vec<Planned> = Vec::new();
    let mut planned_index: HashMap<String, usize> = HashMap::new();
    let mut planned_targets: HashSet<PathBuf> = HashSet::new();
    let mut manifest = String::from("source\tarchived\tstatus\n");

    // Plan phase: resolve and name every source before writing
    // anything, so a containment refusal leaves no partial archive.
    for source in sources {
        if let Some(&index) = planned_index.get(source) {
            let entry = &planned[index];
            manifest.push_str(&format!(
                "{}\t{}\t{}\n",
                source,
                entry
                    .target
                    .strip_prefix(archive_root)
                    .unwrap_or(&entry.target)
                    .display(),
                if entry.present { "collected" } else { "missing" }
            ));
            continue;
        }
        let resolved =
            crate::project_archive::ProjectArchive::checked_dependency_path(project_root, source)?;
        let present = fs::metadata(&resolved).is_ok_and(|metadata| metadata.is_file());
        let file_name = resolved
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("asset");
        let stem = resolved
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("asset");
        let ext = resolved
            .extension()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        let mut target = assets.join(file_name);
        let mut suffix = 1u32;
        while target.exists() || planned_targets.contains(&target) {
            target = assets.join(if ext.is_empty() {
                format!("{stem}-{suffix}")
            } else {
                format!("{stem}-{suffix}.{ext}")
            });
            suffix += 1;
        }
        planned_targets.insert(target.clone());
        manifest.push_str(&format!(
            "{}\t{}\t{}\n",
            source,
            target.strip_prefix(archive_root).unwrap_or(&target).display(),
            if present { "collected" } else { "missing" }
        ));
        planned_index.insert(source.clone(), planned.len());
        planned.push(Planned {
            source: source.clone(),
            resolved,
            target,
            present,
        });
    }

    fs::create_dir_all(archive_root)?;
    fs::create_dir_all(&assets)?;

    // Copy phase: hash the source, copy, then verify the copy's size
    // and hash (the `ProjectArchive::create` post-copy compare). A
    // mismatch removes the unverified copy and refuses the archive.
    let mut collected = 0usize;
    for entry in &planned {
        if !entry.present {
            continue;
        }
        let source_hash = crate::project_archive::ProjectArchive::dependency_sha256(&entry.resolved)
            .with_context(|| format!("could not read media {}", entry.source))?;
        let source_len = fs::metadata(&entry.resolved)
            .with_context(|| format!("could not read media {}", entry.source))?
            .len();
        fs::copy(&entry.resolved, &entry.target).with_context(|| {
            format!(
                "could not copy {} into {}",
                entry.source,
                entry.target.display()
            )
        })?;
        let copied_hash = crate::project_archive::ProjectArchive::dependency_sha256(&entry.target)
            .with_context(|| format!("could not read copied media {}", entry.target.display()))?;
        let copied_len = fs::metadata(&entry.target)?.len();
        if copied_len != source_len || copied_hash != source_hash {
            let _ = fs::remove_file(&entry.target);
            anyhow::bail!(
                "archived media failed verification: {} (source {})",
                entry.target.display(),
                entry.source
            );
        }
        collected += 1;
    }
    Ok((collected, manifest))
}

/// Whether a clip's stored path names an existing file. Relative
/// paths resolve against the project folder first (the saved-project
/// convention), then as-is.
fn media_pool_file_exists(stored: &str, project_dir: Option<&std::path::Path>) -> bool {
    let path = std::path::Path::new(stored);
    if path.is_file() {
        return true;
    }
    if path.is_absolute() {
        return false;
    }
    project_dir.is_some_and(|dir| dir.join(path).is_file())
}

/// Recursive best-effort listing like the library scan's collector:
/// symlinks are not followed, unreadable subdirectories are skipped,
/// and the walk stops at [`MEDIA_POOL_MAX_FILES`].
fn collect_media_pool_files(
    dir: &std::path::Path,
    out: &mut Vec<std::path::PathBuf>,
    truncated: &mut bool,
) {
    if *truncated {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if *truncated {
            return;
        }
        let path = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            collect_media_pool_files(&path, out, truncated);
        } else if media_pool_audio_extension(&path) {
            if out.len() >= MEDIA_POOL_MAX_FILES {
                *truncated = true;
                return;
            }
            out.push(path);
        }
    }
}

#[cfg(test)]
mod media_pool_diagnostic_tests {
    use super::*;

    fn write_constant_wav(path: &std::path::Path, frames: u32) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for _ in 0..frames {
            wav.extend_from_slice(&256i16.to_le_bytes());
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    #[test]
    fn media_pool_lists_shared_missing_and_project_files() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = std::env::temp_dir().join(format!(
            "hirari-media-pool-core-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("pool fixture dir");
        let shared = dir.join("shared.wav");
        let missing = dir.join("gone.wav");
        let orphan = dir.join("orphan.wav");
        write_constant_wav(&shared, 4800);
        write_constant_wav(&missing, 4800);
        std::fs::write(&orphan, b"not referenced").expect("orphan fixture");
        std::fs::write(dir.join("notes.txt"), b"not media").expect("txt fixture");

        let track_a = core.add_audio_track();
        let track_b = core.add_audio_track();
        assert_ne!(track_a, 0);
        assert_ne!(track_b, 0);
        assert!(core.add_region(track_a, &shared.to_string_lossy(), 0.0));
        assert!(core.add_region(track_b, &shared.to_string_lossy(), 0.0));
        assert!(core.add_region(track_a, &missing.to_string_lossy(), 4.0));
        std::fs::remove_file(&missing).expect("missing fixture removal");

        let document: serde_json::Value =
            serde_json::from_str(&core.media_pool_diagnostic_json(&dir.to_string_lossy()))
                .expect("media pool document must parse");
        assert_eq!(document.get("ok").and_then(serde_json::Value::as_bool), Some(true));
        let clips = document
            .get("clips")
            .and_then(serde_json::Value::as_array)
            .expect("clips array");
        let shared_text = shared.to_string_lossy().into_owned();
        let shared_clips: Vec<_> = clips
            .iter()
            .filter(|clip| {
                clip.get("path").and_then(serde_json::Value::as_str)
                    == Some(shared_text.as_str())
            })
            .collect();
        assert_eq!(shared_clips.len(), 2, "shared file must back two clips: {clips:?}");
        assert!(
            shared_clips
                .iter()
                .all(|clip| clip.get("exists").and_then(serde_json::Value::as_bool) == Some(true)),
            "shared file exists: {shared_clips:?}"
        );
        let missing_clips: Vec<_> = clips
            .iter()
            .filter(|clip| {
                clip.get("path")
                    .and_then(|path| path.as_str())
                    .is_some_and(|path| path.ends_with("gone.wav"))
            })
            .collect();
        assert_eq!(missing_clips.len(), 1);
        assert_eq!(
            missing_clips[0].get("exists").and_then(serde_json::Value::as_bool),
            Some(false),
            "deleted source must report exists=false"
        );

        let files: Vec<&str> = document
            .get("project_files")
            .and_then(serde_json::Value::as_array)
            .expect("project_files array")
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect();
        assert!(files.iter().any(|path| path.ends_with("orphan.wav")), "orphan listed: {files:?}");
        assert!(files.iter().any(|path| path.ends_with("shared.wav")), "shared listed: {files:?}");
        assert!(
            !files.iter().any(|path| path.ends_with("notes.txt")),
            "non-audio files stay out of the pool walk: {files:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn media_pool_rejects_nul_project_dir() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let document: serde_json::Value =
            serde_json::from_str(&core.media_pool_diagnostic_json("bad\0dir"))
                .expect("rejection document must parse");
        assert_eq!(document.get("ok").and_then(serde_json::Value::as_bool), Some(false));
    }
}

#[cfg(test)]
mod collect_media_tests {
    use super::*;

    fn collect_fixture_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-collect-media-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("collect fixture dir");
        dir
    }

    fn write_constant_wav(path: &std::path::Path, sample: i16, frames: u32) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for _ in 0..frames {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("wav parent dir");
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    fn parse_document(json: &str) -> serde_json::Value {
        serde_json::from_str(json).unwrap_or_else(|error| panic!("{json} must parse: {error}"))
    }

    fn saved_region_paths(project_path: &std::path::Path) -> Vec<String> {
        crate::project::ProjectDocument::load(&project_path.to_string_lossy())
            .expect("saved project must load as a document")
            .regions
            .iter()
            .map(|region| region.path.clone())
            .collect()
    }

    /// Seeds one saved project referencing `files` (added in order at
    /// successive beats on one track) and returns the core + file path.
    fn seed_saved_project(
        project_dir: &std::path::Path,
        files: &[&std::path::Path],
    ) -> (crate::HirariCore, std::path::PathBuf) {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        for (index, file) in files.iter().enumerate() {
            assert!(
                core.add_region(track, &file.to_string_lossy(), index as f64 * 4.0),
                "region for {} must be added",
                file.display()
            );
        }
        std::fs::create_dir_all(project_dir).expect("project fixture dir");
        let project_path = project_dir.join("session.hirari");
        assert!(
            core.save_project(&project_path.to_string_lossy()),
            "seed project must save"
        );
        (core, project_path)
    }

    #[test]
    fn collect_copies_rewrites_and_second_run_copies_nothing() {
        let root = collect_fixture_dir("basic");
        let project_dir = root.join("proj");
        let external = root.join("external");
        let a_wav = external.join("a.wav");
        let b_wav = external.join("b.wav");
        write_constant_wav(&a_wav, 256, 4800);
        write_constant_wav(&b_wav, -256, 4800);
        let (core, project_path) = seed_saved_project(&project_dir, &[&a_wav, &b_wav]);

        let result = parse_document(&core.collect_media_diagnostic_json(
            &project_path.to_string_lossy(),
        ));
        assert_eq!(result["ok"], true, "collect must succeed: {result}");
        assert_eq!(result["copied"], 2, "both files copied once: {result}");
        assert_eq!(result["already_collected"], 0, "{result}");
        assert_eq!(result["missing_count"], 0, "{result}");
        assert_eq!(result["referenced"], 2, "{result}");
        assert_eq!(result["clips_rewritten"], 2, "{result}");
        assert_eq!(
            saved_region_paths(&project_path),
            vec![
                "Media/a.wav".to_owned(),
                "Media/b.wav".to_owned()
            ],
            "document paths must be rewritten relative to Media/"
        );
        assert_eq!(
            std::fs::read(project_dir.join("Media").join("a.wav")).expect("collected a.wav"),
            std::fs::read(&a_wav).expect("source a.wav"),
            "collected bytes must match the source"
        );
        assert_eq!(
            std::fs::read(project_dir.join("Media").join("b.wav")).expect("collected b.wav"),
            std::fs::read(&b_wav).expect("source b.wav"),
        );

        let second = parse_document(&core.collect_media_diagnostic_json(
            &project_path.to_string_lossy(),
        ));
        assert_eq!(second["ok"], true, "second collect must succeed: {second}");
        assert_eq!(second["copied"], 0, "second run must be idempotent: {second}");
        assert_eq!(second["already_collected"], 2, "{second}");
        assert_eq!(second["clips_rewritten"], 0, "{second}");
        assert_eq!(
            saved_region_paths(&project_path),
            vec!["Media/a.wav".to_owned(), "Media/b.wav".to_owned()],
            "paths stay collected after the second run"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn collect_suffixes_collisions_and_keeps_missing_referenced() {
        let root = collect_fixture_dir("collision");
        let project_dir = root.join("proj");
        let first = root.join("one").join("take.wav");
        let second_source = root.join("two").join("take.wav");
        let missing = root.join("gone.wav");
        write_constant_wav(&first, 256, 4800);
        write_constant_wav(&second_source, -512, 9600);
        write_constant_wav(&missing, 128, 4800);
        let (core, project_path) =
            seed_saved_project(&project_dir, &[&first, &second_source, &missing]);
        let missing_stored = missing.to_string_lossy().into_owned();
        std::fs::remove_file(&missing).expect("missing fixture removal");

        let result = parse_document(&core.collect_media_diagnostic_json(
            &project_path.to_string_lossy(),
        ));
        assert_eq!(result["ok"], true, "collect must succeed: {result}");
        assert_eq!(result["copied"], 2, "{result}");
        assert_eq!(result["missing_count"], 1, "{result}");
        assert_eq!(result["missing"], serde_json::json!([missing_stored]));
        let paths = saved_region_paths(&project_path);
        assert_eq!(paths[0], "Media/take.wav", "first take keeps the plain name: {paths:?}");
        assert_eq!(
            paths[1], "Media/take-1.wav",
            "differing collision must be suffixed, never overwritten: {paths:?}"
        );
        assert_eq!(paths[2], missing_stored, "missing stays referenced verbatim: {paths:?}");
        assert_eq!(
            std::fs::read(project_dir.join("Media").join("take.wav")).expect("take.wav"),
            std::fs::read(&first).expect("first source"),
            "plain name must hold the first source's bytes"
        );
        assert_eq!(
            std::fs::read(project_dir.join("Media").join("take-1.wav"))
                .expect("take-1.wav"),
            std::fs::read(&second_source).expect("second source"),
        );

        let second = parse_document(&core.collect_media_diagnostic_json(
            &project_path.to_string_lossy(),
        ));
        assert_eq!(second["copied"], 0, "rerun must copy nothing: {second}");
        assert_eq!(second["missing_count"], 1, "{second}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn collect_failure_leaves_the_saved_document_unchanged() {
        let root = collect_fixture_dir("failure");
        let project_dir = root.join("proj");
        let external = root.join("external.wav");
        write_constant_wav(&external, 256, 4800);
        let (core, project_path) = seed_saved_project(&project_dir, &[&external]);
        // A regular file where the Media directory must go makes the
        // copy phase fail before any rewrite.
        std::fs::write(project_dir.join("Media"), b"not a directory")
            .expect("blocking Media fixture");
        let before = std::fs::read(&project_path).expect("seeded project bytes");

        let result = parse_document(&core.collect_media_diagnostic_json(
            &project_path.to_string_lossy(),
        ));
        assert_eq!(result["ok"], false, "collect must refuse: {result}");
        assert_eq!(result["code"], "media_dir_unavailable", "{result}");
        assert_eq!(
            std::fs::read(&project_path).expect("project bytes after refusal"),
            before,
            "a failed collect must leave the saved document unchanged"
        );

        let rejected = parse_document(&core.collect_media_diagnostic_json(""));
        assert_eq!(rejected["code"], "invalid_project_path", "{rejected}");
        let absent = parse_document(
            &core.collect_media_diagnostic_json(&root.join("nope.hirari").to_string_lossy()),
        );
        assert_eq!(absent["code"], "project_not_found", "{absent}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn relative_save_survives_move_and_legacy_absolute_still_loads() {
        let root = collect_fixture_dir("move");
        let project_dir = root.join("proj");
        let inside = project_dir.join("audio").join("take.wav");
        let outside = root.join("external.wav");
        write_constant_wav(&inside, 256, 4800);
        write_constant_wav(&outside, -256, 4800);
        let (_core, project_path) = seed_saved_project(&project_dir, &[&inside, &outside]);

        // Save derivation: under-project media is relative, outside
        // media stays absolute.
        let paths = saved_region_paths(&project_path);
        assert_eq!(paths[0], "audio/take.wav", "inside media stored relative: {paths:?}");
        assert!(
            std::path::Path::new(&paths[1]).is_absolute(),
            "outside media stays absolute: {paths:?}"
        );

        // Move the whole project folder; a fresh core loads it from the
        // new location and every clip resolves.
        let moved_dir = root.join("proj-moved");
        std::fs::rename(&project_dir, &moved_dir).expect("project move");
        let moved_path = moved_dir.join("session.hirari");
        let fresh = crate::HirariCore::new_offline().expect("offline core must initialize");
        assert!(
            fresh.load_project(&moved_path.to_string_lossy()),
            "moved project must load with relative media"
        );
        let pool = parse_document(
            &fresh.media_pool_diagnostic_json(&moved_dir.to_string_lossy()),
        );
        assert_eq!(pool["ok"], true, "{pool}");
        let clips = pool["clips"].as_array().expect("pool clips");
        assert_eq!(clips.len(), 2, "{pool}");
        assert!(
            clips
                .iter()
                .all(|clip| clip["exists"] == true),
            "every moved clip must exist: {clips:?}"
        );
        assert!(
            clips
                .iter()
                .any(|clip| clip["path"]
                    .as_str()
                    .is_some_and(|path| path.ends_with("audio/take.wav"))),
            "relative clip resolves into the moved folder: {clips:?}"
        );

        // Legacy documents recorded absolute paths; they keep loading
        // unchanged at the new location too.
        let mut legacy = crate::project::ProjectDocument::load(&moved_path.to_string_lossy())
            .expect("moved document loads");
        legacy.regions[0].path = moved_dir
            .join("audio")
            .join("take.wav")
            .to_string_lossy()
            .into_owned();
        legacy
            .save_atomic(&moved_path.to_string_lossy())
            .expect("legacy absolute document must save");
        let reopened = crate::HirariCore::new_offline().expect("offline core must initialize");
        assert!(
            reopened.load_project(&moved_path.to_string_lossy()),
            "legacy absolute paths must load unchanged"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod versions_diagnostic_tests {
    use crate::project::ProjectDocument;
    use crate::project_history::ProjectHistoryStore;

    fn versions_fixture_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-versions-core-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("versions fixture dir");
        dir
    }

    /// Seeds two history commits over one project file: Alpha (bpm 91)
    /// then Beta (bpm 111), using the store's own `commit_file` exactly
    /// like the CLI does. Returns (dir, project_file, alpha_id, beta_id).
    fn seed_two_commits() -> (std::path::PathBuf, std::path::PathBuf, String, String) {
        let dir = versions_fixture_dir();
        let project_file = dir.join("Song.hirari");
        let alpha = ProjectDocument::from_layout_json("Alpha", 91.0, 48_000.0, "[]").unwrap();
        alpha
            .save_atomic(project_file.to_str().unwrap())
            .unwrap();
        let store = ProjectHistoryStore::open_project_file(&project_file).unwrap();
        let alpha_commit = store.commit_file(&project_file, "alpha-state").unwrap();

        let mut beta = alpha.clone();
        beta.metadata.name = "Beta".to_owned();
        beta.metadata.bpm = 111.0;
        beta.save_atomic(project_file.to_str().unwrap()).unwrap();
        let beta_commit = store.commit_file(&project_file, "beta-state").unwrap();
        assert_ne!(alpha_commit.commit_id, beta_commit.commit_id);
        (dir, project_file, alpha_commit.commit_id, beta_commit.commit_id)
    }

    fn parse_document(json: &str) -> serde_json::Value {
        serde_json::from_str(json).unwrap_or_else(|error| panic!("{json} must parse: {error}"))
    }

    #[test]
    fn versions_list_reports_stored_commits_newest_first_and_diff_against_head() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let (dir, project_file, alpha_id, beta_id) = seed_two_commits();
        let path = project_file.to_str().unwrap();

        let document = parse_document(&core.project_versions_diagnostic_json(path));
        assert_eq!(document["ok"], true, "listing must succeed: {document}");
        assert_eq!(document["head"], beta_id, "HEAD is the newest commit");
        let commits = document["commits"].as_array().expect("commits array");
        assert_eq!(commits.len(), 2, "both seeded commits list: {commits:?}");
        assert_eq!(commits[0]["commit_id"], beta_id, "newest first");
        assert_eq!(commits[0]["message"], "beta-state");
        assert_eq!(
            commits[1]["commit_id"], alpha_id,
            "stored fields pass through as-is"
        );
        assert_eq!(commits[1]["message"], "alpha-state");
        assert_eq!(commits[1]["parent"], serde_json::Value::Null);
        assert!(
            commits[1]["created_unix_seconds"].as_u64().is_some_and(|secs| secs > 0),
            "created_unix_seconds is the stored wall-clock field: {commits:?}"
        );

        let diff = parse_document(&core.project_version_diff_diagnostic_json(path, &alpha_id));
        assert_eq!(diff["ok"], true, "diff must succeed: {diff}");
        assert_eq!(diff["from"], alpha_id);
        assert_eq!(diff["to"], beta_id, "diff target is the current HEAD");
        let sections = diff["changed_sections"]
            .as_array()
            .expect("changed_sections array");
        assert!(
            sections.iter().any(|section| section == "metadata"),
            "the bpm/name change must report the metadata section: {sections:?}"
        );
        assert!(
            diff["change_count"].as_u64().is_some_and(|count| count > 0),
            "changed sections carry store change entries: {diff}"
        );

        let self_diff = parse_document(&core.project_version_diff_diagnostic_json(path, &beta_id));
        assert_eq!(self_diff["ok"], true);
        assert_eq!(
            self_diff["changed_sections"].as_array().map(Vec::len),
            Some(0),
            "HEAD diffed against itself changes nothing: {self_diff}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn versions_restore_reverts_file_and_engine_and_keeps_previous_head_in_log() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let (dir, project_file, alpha_id, beta_id) = seed_two_commits();
        let path = project_file.to_str().unwrap();
        assert!(core.load_project(path), "Beta file must load into the engine");
        assert_eq!(core.get_tempo(), 111.0);

        let document =
            parse_document(&core.project_version_restore_diagnostic_json(path, &alpha_id));
        assert_eq!(document["ok"], true, "restore must succeed: {document}");
        assert_eq!(document["restored_commit"], alpha_id);
        let new_commit = document["new_commit"].as_str().expect("new commit id").to_owned();
        assert_ne!(new_commit, alpha_id);
        assert_ne!(new_commit, beta_id);

        assert_eq!(
            core.get_tempo(),
            91.0,
            "the engine reload must swap the tempo marker back to Alpha"
        );
        let restored = ProjectDocument::load(path).expect("restored file must load");
        assert_eq!(restored.metadata.name, "Alpha");

        // Store semantics: the restore is a NEW commit on top of Beta,
        // so Beta stays reachable as its parent in the log.
        let after = parse_document(&core.project_versions_diagnostic_json(path));
        let commits = after["commits"].as_array().expect("commits after restore");
        assert_eq!(commits.len(), 3, "revert adds one commit: {commits:?}");
        assert_eq!(commits[0]["commit_id"], new_commit);
        assert_eq!(commits[0]["message"], format!("revert {alpha_id}"));
        assert_eq!(commits[0]["parent"], beta_id, "previous HEAD is the parent");
        assert_eq!(commits[1]["commit_id"], beta_id);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn versions_restore_failure_leaves_file_engine_and_head_untouched() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let (dir, project_file, _alpha_id, beta_id) = seed_two_commits();
        let path = project_file.to_str().unwrap();
        assert!(core.load_project(path));
        assert_eq!(core.get_tempo(), 111.0);
        let file_before = std::fs::read(&project_file).expect("seeded project file");

        let bogus = "0".repeat(64);
        let document =
            parse_document(&core.project_version_restore_diagnostic_json(path, &bogus));
        assert_eq!(document["ok"], false, "unknown commit must refuse: {document}");

        assert_eq!(
            std::fs::read(&project_file).expect("project file after failure"),
            file_before,
            "a refused restore must not touch the project file"
        );
        assert_eq!(core.get_tempo(), 111.0, "the engine must not move either");
        let after = parse_document(&core.project_versions_diagnostic_json(path));
        assert_eq!(after["head"], beta_id, "HEAD must not move on failure");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn versions_on_a_project_without_history_list_empty_and_never_create_a_store() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = versions_fixture_dir();
        let project_file = dir.join("Song.hirari");
        ProjectDocument::from_layout_json("Solo", 120.0, 48_000.0, "[]")
            .unwrap()
            .save_atomic(project_file.to_str().unwrap())
            .unwrap();
        let path = project_file.to_str().unwrap();

        let document = parse_document(&core.project_versions_diagnostic_json(path));
        assert_eq!(document["ok"], true, "no history is an empty list, not an error: {document}");
        assert_eq!(document["commits"].as_array().map(Vec::len), Some(0));
        assert_eq!(document["head"], serde_json::Value::Null);
        assert!(
            !dir.join(".hirari/history").exists(),
            "a paint-time list must not create a history store"
        );

        let diff =
            parse_document(&core.project_version_diff_diagnostic_json(path, &"0".repeat(64)));
        assert_eq!(diff["ok"], false, "no store means no diff: {diff}");
        let restore =
            parse_document(&core.project_version_restore_diagnostic_json(path, &"0".repeat(64)));
        assert_eq!(restore["ok"], false, "no store means no restore: {restore}");
        assert!(
            !dir.join(".hirari/history").exists(),
            "diff/restore probes must not create a history store either"
        );

        assert_eq!(
            parse_document(&core.project_versions_diagnostic_json(""))["ok"],
            false,
            "an empty path is rejected, not listed"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod backup_diff_diagnostic_tests {
    fn backup_fixture_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-backup-diff-core-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("backup-diff fixture dir");
        dir
    }

    fn parse_document(json: &str) -> serde_json::Value {
        serde_json::from_str(json).unwrap_or_else(|error| panic!("{json} must parse: {error}"))
    }

    /// Two engine saves (track renamed between them) so generation 1
    /// holds the first save. Returns (dir, project_file_text).
    fn seed_two_saves(core: &crate::HirariCore, dir: &std::path::Path) -> String {
        let project_file = dir.join("Song.hirari");
        let path = project_file.to_str().unwrap().to_owned();
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.set_track_name(track, "backup-alpha-track"));
        assert!(core.set_tempo(91.0));
        assert!(core.save_project(&path), "first save must succeed");
        assert!(core.set_track_name(track, "backup-beta-track"));
        assert!(core.set_tempo(111.0));
        assert!(core.save_project(&path), "second save must succeed");
        assert!(
            std::path::Path::new(&format!("{path}.bak.1")).is_file(),
            "the second save must rotate generation 1 beside the project"
        );
        path
    }

    #[test]
    fn backup_diff_names_changed_sections_and_mutates_neither_file() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = backup_fixture_dir();
        let path = seed_two_saves(&core, &dir);
        let current_before = std::fs::read(&path).expect("current file");
        let backup_before = std::fs::read(format!("{path}.bak.1")).expect("backup file");

        let diff = parse_document(&core.backup_diff_diagnostic_json(&path, 1));
        assert_eq!(diff["ok"], true, "diff must succeed: {diff}");
        assert_eq!(diff["operation"], "project_backup_diff");
        assert_eq!(diff["from"], "backup:1");
        assert_eq!(diff["to"], "saved_file");
        assert_eq!(diff["generation"], 1);
        let sections = diff["changed_sections"]
            .as_array()
            .expect("changed_sections array");
        assert!(
            sections.iter().any(|section| section == "tracks"),
            "the track rename must report the tracks section: {sections:?}"
        );
        assert!(
            diff["change_count"].as_u64().is_some_and(|count| count > 0),
            "changed sections carry change entries: {diff}"
        );
        let changes = diff["changes"].as_array().expect("changes array");
        assert!(
            changes
                .iter()
                .any(|change| change["section"] == "tracks"),
            "lean change entries name the section too: {changes:?}"
        );

        assert_eq!(
            std::fs::read(&path).expect("current file after diff"),
            current_before,
            "a diff must never mutate the saved file"
        );
        assert_eq!(
            std::fs::read(format!("{path}.bak.1")).expect("backup file after diff"),
            backup_before,
            "a diff must never mutate the backup file"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_diff_of_an_identical_generation_reports_zero_changes() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = backup_fixture_dir();
        let path = seed_two_saves(&core, &dir);
        // Make generation 1 byte-identical to the saved file.
        std::fs::copy(&path, format!("{path}.bak.1")).expect("identical generation fixture");

        let diff = parse_document(&core.backup_diff_diagnostic_json(&path, 1));
        assert_eq!(diff["ok"], true, "identical diff must succeed: {diff}");
        assert_eq!(
            diff["changed_sections"].as_array().map(Vec::len),
            Some(0),
            "identical documents differ nowhere: {diff}"
        );
        assert_eq!(diff["change_count"], 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_diff_corrupt_backup_is_an_honest_code_not_an_empty_diff() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = backup_fixture_dir();
        let path = seed_two_saves(&core, &dir);
        std::fs::write(format!("{path}.bak.1"), b"not a project document")
            .expect("corrupt generation fixture");

        let diff = parse_document(&core.backup_diff_diagnostic_json(&path, 1));
        assert_eq!(diff["ok"], false, "corrupt backup must refuse: {diff}");
        assert_eq!(diff["code"], "backup_corrupt");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_diff_missing_generation_and_missing_current_are_codes() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let dir = backup_fixture_dir();
        let path = seed_two_saves(&core, &dir);

        let missing = parse_document(&core.backup_diff_diagnostic_json(&path, 99));
        assert_eq!(missing["ok"], false, "unknown generation must refuse: {missing}");
        assert_eq!(missing["code"], "backup_generation_missing");

        let gone = dir.join("gone.hirari");
        let current_missing =
            parse_document(&core.backup_diff_diagnostic_json(gone.to_str().unwrap(), 1));
        assert_eq!(
            current_missing["ok"], false,
            "a missing saved file must refuse: {current_missing}"
        );
        assert_eq!(current_missing["code"], "current_project_missing");

        assert_eq!(
            parse_document(&core.backup_diff_diagnostic_json("", 1))["code"],
            "invalid_project_path",
            "an empty path is rejected like the versions diff"
        );
        assert_eq!(
            parse_document(&core.backup_diff_diagnostic_json(&path, 0))["code"],
            "invalid_generation",
            "generation zero names no backup"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod live_archive_tests {
    use super::*;

    fn archive_fixture_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-live-archive-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        std::fs::create_dir_all(&dir).expect("archive fixture dir");
        dir
    }

    fn write_constant_wav(path: &std::path::Path, sample: i16, frames: u32) {
        let mut wav = Vec::with_capacity(44 + frames as usize * 2);
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&96_000u32.to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(frames * 2).to_le_bytes());
        for _ in 0..frames {
            wav.extend_from_slice(&sample.to_le_bytes());
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("wav parent dir");
        }
        std::fs::write(path, &wav).expect("fixture wav must be writable");
    }

    #[cfg(unix)]
    #[test]
    fn relative_symlink_escaping_project_is_refused_by_name_with_no_package() {
        let root = archive_fixture_dir("escaping");
        let project_dir = root.join("proj");
        let external_wav = root.join("external").join("real.wav");
        write_constant_wav(&external_wav, 256, 4800);
        let link = project_dir.join("audio").join("link.wav");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&external_wav, &link).unwrap();
        let archive_root = root.join("archive-out");

        let error = archive_collect_live_sources(
            &project_dir,
            &["audio/link.wav".to_owned()],
            &archive_root,
        )
        .expect_err("a relative symlink escaping the project must refuse");
        let message = error.to_string();
        assert!(
            message.contains("escapes the project directory") && message.contains("link.wav"),
            "the refusal must name the escaping asset: {message}"
        );
        assert!(
            !archive_root.exists(),
            "a refused archive must leave no package behind"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn relative_symlink_resolving_inside_project_is_packaged_by_content() {
        let root = archive_fixture_dir("internal");
        let project_dir = root.join("proj");
        let internal_wav = project_dir.join("audio").join("real.wav");
        write_constant_wav(&internal_wav, -256, 4800);
        let link = project_dir.join("audio").join("link.wav");
        std::os::unix::fs::symlink(&internal_wav, &link).unwrap();
        let archive_root = root.join("archive-out");

        let (collected, manifest) = archive_collect_live_sources(
            &project_dir,
            &["audio/link.wav".to_owned()],
            &archive_root,
        )
        .expect("an in-project symlink must collect");
        assert_eq!(collected, 1);
        assert_eq!(
            std::fs::read(archive_root.join("Assets").join("link.wav")).expect("collected link"),
            std::fs::read(&internal_wav).expect("internal source"),
            "the followed target's bytes are packaged under the stored name"
        );
        assert!(
            manifest.contains("audio/link.wav\tAssets/link.wav\tcollected"),
            "manifest must record the collected mapping: {manifest}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn absolute_path_outside_project_is_accepted() {
        let root = archive_fixture_dir("absolute");
        let project_dir = root.join("proj");
        std::fs::create_dir_all(&project_dir).unwrap();
        let external_wav = root.join("external").join("real.wav");
        write_constant_wav(&external_wav, 512, 4800);
        let archive_root = root.join("archive-out");
        let source = external_wav.to_string_lossy().into_owned();

        let (collected, manifest) =
            archive_collect_live_sources(&project_dir, &[source.clone()], &archive_root)
                .expect("an absolute stored path is allowed wherever it points");
        assert_eq!(collected, 1);
        assert_eq!(
            std::fs::read(archive_root.join("Assets").join("real.wav")).expect("collected real"),
            std::fs::read(&external_wav).expect("external source")
        );
        assert!(
            manifest.contains(&format!("{source}\tAssets/real.wav\tcollected")),
            "manifest must record the collected mapping: {manifest}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn broken_relative_symlink_is_named_missing_not_refused() {
        let root = archive_fixture_dir("broken");
        let project_dir = root.join("proj");
        let link = project_dir.join("audio").join("broken.wav");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(root.join("external").join("gone.wav"), &link).unwrap();
        let archive_root = root.join("archive-out");

        let (collected, manifest) = archive_collect_live_sources(
            &project_dir,
            &["audio/broken.wav".to_owned()],
            &archive_root,
        )
        .expect("a broken symlink must be named missing, not refuse the archive");
        assert_eq!(collected, 0);
        assert!(
            manifest.contains("audio/broken.wav\tAssets/broken.wav\tmissing"),
            "manifest must name the missing asset: {manifest}"
        );
        assert!(
            !archive_root.join("Assets").join("broken.wav").exists(),
            "no bytes are fabricated for a missing asset"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn freeze_and_openutau_sources_are_extracted_and_collected() {
        let root = archive_fixture_dir("freeze");
        let project_dir = root.join("proj");
        for relative in [
            "audio/take.wav",
            "freeze/take-freeze.wav",
            "vocals/source.ust",
            "vocals/rendered.wav",
        ] {
            let path = project_dir.join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, format!("bytes of {relative}")).unwrap();
        }
        let layout = serde_json::json!([
            {
                "id": 1,
                "frozen": true,
                "frozen_path": "freeze/take-freeze.wav",
                "regions": [{"id": 10, "path": "audio/take.wav"}],
            },
            {
                "id": 2,
                "frozen": false,
                "frozen_path": "freeze/ignored.wav",
                "regions": [],
            },
        ]);
        let vocal_pairs: Vec<(&str, &str)> = vec![
            ("vocals/source.ust", "vocals/rendered.wav"),
            ("", "vocals/rendered.wav"),
        ];
        let sources = archive_live_source_paths(&layout, &vocal_pairs);
        assert_eq!(
            sources,
            vec![
                "audio/take.wav".to_owned(),
                "freeze/take-freeze.wav".to_owned(),
                "vocals/source.ust".to_owned(),
                "vocals/rendered.wav".to_owned(),
                // The second vocal row's rendered path is a repeat
                // occurrence: extraction keeps per-occurrence order,
                // the collector copies it once.
                "vocals/rendered.wav".to_owned(),
            ],
            "regions, then frozen tracks' artifacts, then vocal paths; \
             an unfrozen track's frozen_path and empty paths are excluded"
        );

        let archive_root = root.join("archive-out");
        let (collected, manifest) =
            archive_collect_live_sources(&project_dir, &sources, &archive_root)
                .expect("freeze and vocal artifacts must collect through the checked seam");
        assert_eq!(collected, 4);
        for name in ["take.wav", "take-freeze.wav", "source.ust", "rendered.wav"] {
            assert!(
                archive_root.join("Assets").join(name).is_file(),
                "collected asset must exist: {name}"
            );
        }
        assert!(
            manifest.contains("freeze/take-freeze.wav\tAssets/take-freeze.wav\tcollected"),
            "manifest must record the freeze artifact: {manifest}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn archive_project_end_to_end_collects_absolute_region() {
        let core = crate::HirariCore::new_offline().expect("offline core must initialize");
        let root = archive_fixture_dir("end-to-end");
        let project_dir = root.join("proj");
        let media = project_dir.join("audio").join("tone.wav");
        write_constant_wav(&media, 256, 4800);
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        assert!(core.add_region(track, &media.to_string_lossy(), 0.0));
        std::fs::create_dir_all(&project_dir).unwrap();
        let project_path = project_dir.join("session.hirari");
        assert!(core.save_project(&project_path.to_string_lossy()));
        let archive_root = root.join("archive-out");

        let collected = core
            .archive_project(
                &project_path.to_string_lossy(),
                &archive_root.to_string_lossy(),
            )
            .expect("live archive must collect the referenced media");
        assert_eq!(collected, 1);
        assert_eq!(
            std::fs::read(archive_root.join("Assets").join("tone.wav")).expect("collected tone"),
            std::fs::read(&media).expect("source tone")
        );
        assert!(
            archive_root.join("session.hirari").is_file(),
            "the project file itself is copied"
        );
        let manifest =
            std::fs::read_to_string(archive_root.join("archive-manifest.tsv")).expect("manifest");
        assert!(
            manifest.contains("\tAssets/tone.wav\tcollected"),
            "manifest must record the collected asset: {manifest}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
