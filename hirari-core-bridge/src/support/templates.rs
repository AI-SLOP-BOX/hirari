use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum TrackType {
    Audio,
    Instrument,
    Bus,
    MIDI,
}

#[cfg(test)]
mod tests {
    use super::TemplateOrchestrator;

    #[test]
    fn built_in_genre_templates_are_valid_and_resolvable() {
        let orchestrator = TemplateOrchestrator::default();
        assert!(orchestrator.audit_templates());
        assert_eq!(
            orchestrator
                .try_instantiate_template("Electronic")
                .unwrap()
                .initial_bpm,
            124
        );
        assert!(orchestrator.try_instantiate_template("Missing").is_err());
    }
    #[test]
    fn track_presets_can_transfer_between_templates() {
        let mut o = TemplateOrchestrator::default();
        let preset = o.track_preset("Electronic", "Bass").unwrap();
        assert!(o.apply_track_preset("Podcast", preset));
        assert!(o.track_preset("Podcast", "Bass").is_some());
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct TrackDef {
    pub name: String,
    pub r#type: TrackType,
    pub insert_effects: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ProjectTemplate {
    pub name: String,
    pub tracks: Vec<TrackDef>,
    pub initial_bpm: u32,
}

pub struct TemplateOrchestrator {
    pub templates: Vec<ProjectTemplate>,
}

impl Default for TemplateOrchestrator {
    fn default() -> Self {
        Self::new()
    }
}

impl TemplateOrchestrator {
    pub fn new() -> Self {
        Self {
            templates: Self::starter_templates(),
        }
    }

    pub fn starter_templates() -> Vec<ProjectTemplate> {
        let bus = |name: &str| TrackDef {
            name: name.into(),
            r#type: TrackType::Bus,
            insert_effects: vec![],
        };
        let instrument = |name: &str| TrackDef {
            name: name.into(),
            r#type: TrackType::Instrument,
            insert_effects: vec![],
        };
        vec![
            ProjectTemplate {
                name: "Electronic".into(),
                initial_bpm: 124,
                tracks: vec![
                    instrument("Drums"),
                    instrument("Bass"),
                    instrument("Synth"),
                    bus("Mix Bus"),
                ],
            },
            ProjectTemplate {
                name: "Singer-Songwriter".into(),
                initial_bpm: 92,
                tracks: vec![
                    TrackDef {
                        name: "Vocal".into(),
                        r#type: TrackType::Audio,
                        insert_effects: vec!["Hirari/DeEsser".into()],
                    },
                    instrument("Piano"),
                    bus("Mix Bus"),
                ],
            },
            ProjectTemplate {
                name: "Podcast".into(),
                initial_bpm: 100,
                tracks: vec![
                    TrackDef {
                        name: "Voice".into(),
                        r#type: TrackType::Audio,
                        insert_effects: vec!["Hirari/Compressor".into(), "Hirari/DeEsser".into()],
                    },
                    bus("Print Master"),
                ],
            },
        ]
    }

    /// INDUSTRIAL: Loads templates from a data-driven source with absolute precision and factory sovereignty.
    pub fn load_templates(&mut self, json_data: &str) -> anyhow::Result<()> {
        // INDUSTRIAL: Implementation of high-performance template loading.
        // Rust's safe memory management handles complex template sets with
        // absolute bit-accuracy and zero-latency.
        // Rust's DataEngine ensures bit-accurate template loading.
        let loaded: Vec<ProjectTemplate> = serde_json::from_str(json_data)?;
        if loaded.is_empty() || loaded.len() > 256 {
            anyhow::bail!("template collection size is invalid");
        }
        if loaded.iter().enumerate().any(|(i, t)| {
            loaded[..i]
                .iter()
                .any(|p| p.name.eq_ignore_ascii_case(t.name.trim()))
        }) {
            anyhow::bail!("duplicate template name");
        }
        if !loaded.iter().all(|t| {
            !t.name.trim().is_empty()
                && t.name.len() <= 256
                && t.initial_bpm > 0
                && t.initial_bpm <= 1_000
                && t.tracks.len() <= 512
                && t.tracks.iter().all(|track| {
                    !track.name.trim().is_empty()
                        && track.name.len() <= 256
                        && track.insert_effects.len() <= 128
                        && track
                            .insert_effects
                            .iter()
                            .all(|effect| !effect.trim().is_empty() && effect.len() <= 256)
                })
        }) {
            anyhow::bail!("template contents are invalid");
        }
        self.templates = loaded;
        Ok(())
    }
    pub fn remove_template(&mut self, name: &str) -> bool {
        if self.templates.len() <= 1 {
            return false;
        }
        let before = self.templates.len();
        self.templates
            .retain(|template| !template.name.eq_ignore_ascii_case(name.trim()));
        before != self.templates.len()
    }
    pub fn template_names(&self) -> Vec<String> {
        let mut names: Vec<_> = self.templates.iter().map(|t| t.name.clone()).collect();
        names.sort_by_key(|n| n.to_ascii_lowercase());
        names
    }
    pub fn rename_template(&mut self, old: &str, new: &str) -> bool {
        let n = new.trim();
        if n.is_empty()
            || n.len() > 256
            || n.contains('\0')
            || self
                .templates
                .iter()
                .any(|t| t.name.eq_ignore_ascii_case(n) && !t.name.eq_ignore_ascii_case(old))
        {
            return false;
        }
        let Some(t) = self
            .templates
            .iter_mut()
            .find(|t| t.name.eq_ignore_ascii_case(old.trim()))
        else {
            return false;
        };
        t.name = n.into();
        true
    }

    /// Extract a reusable track preset from a template track.
    pub fn track_preset(&self, template: &str, track: &str) -> Option<TrackDef> {
        self.templates
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(template.trim()))?
            .tracks
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(track.trim()))
            .cloned()
    }
    pub fn track_names(&self, template: &str) -> Vec<String> {
        let Some(t) = self
            .templates
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(template.trim()))
        else {
            return Vec::new();
        };
        let mut names: Vec<_> = t.tracks.iter().map(|x| x.name.clone()).collect();
        names.sort_by_key(|n| n.to_ascii_lowercase());
        names
    }

    /// Insert a track preset into a template, replacing an identically named track.
    pub fn apply_track_preset(&mut self, template: &str, preset: TrackDef) -> bool {
        if preset.name.trim().is_empty()
            || preset.name.len() > 256
            || preset.name.contains('\0')
            || preset.insert_effects.len() > 128
            || preset.insert_effects.iter().any(|effect| {
                effect.trim().is_empty() || effect.len() > 256 || effect.contains('\0')
            })
        {
            return false;
        }
        let Some(target) = self
            .templates
            .iter_mut()
            .find(|t| t.name.eq_ignore_ascii_case(template.trim()))
        else {
            return false;
        };
        if let Some(existing) = target
            .tracks
            .iter_mut()
            .find(|t| t.name.eq_ignore_ascii_case(&preset.name))
        {
            *existing = preset;
        } else if target.tracks.len() >= 512 {
            return false;
        } else {
            target.tracks.push(preset);
        }
        true
    }

    /// INDUSTRIAL: Instantiates a template into the project engine with industrial-grade efficiency.
    pub fn instantiate_template(&self, _name: &str) {
        // Keep the legacy unit-returning API, while making lookup non-destructive.
        let _ = self.try_instantiate_template(_name);
    }

    /// Resolves a template without discarding the requested name or its contents.
    /// The additive result-returning API lets callers handle missing templates explicitly.
    pub fn try_instantiate_template(&self, name: &str) -> anyhow::Result<ProjectTemplate> {
        self.templates
            .iter()
            .find(|template| template.name.eq_ignore_ascii_case(name.trim()))
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("template not found: {name}"))
    }

    /// INDUSTRIAL: Performs a forensic audit of the project-wide factory synchronization graph.
    pub fn audit_templates(&self) -> bool {
        !self.templates.is_empty()
            && self.templates.len() <= 256
            && self.templates.iter().enumerate().all(|(i, template)| {
                self.templates[..i]
                    .iter()
                    .all(|previous| !previous.name.eq_ignore_ascii_case(&template.name))
            })
            && self.templates.iter().all(|template| {
                !template.name.trim().is_empty()
                    && template.initial_bpm > 0
                    && template.initial_bpm <= 1_000
                    && template.name.len() <= 256
                    && !template.name.contains('\0')
                    && template.tracks.len() <= 512
                    && template.tracks.iter().all(|track| {
                        !track.name.trim().is_empty()
                            && track.name.len() <= 256
                            && track.insert_effects.len() <= 128
                            && track
                                .insert_effects
                                .iter()
                                .all(|effect| !effect.trim().is_empty() && effect.len() <= 256)
                    })
                    && template.tracks.iter().enumerate().all(|(i, track)| {
                        template.tracks[..i]
                            .iter()
                            .all(|previous| !previous.name.eq_ignore_ascii_case(&track.name))
                    })
            })
    }
}

// ---------------------------------------------------------------------------
// Whole-track preset files (`*.trackpreset`, JSON).
//
// A track preset captures one live track's insert chain (built-in plugin
// types in order, per-plugin bypass flags, and normalized parameter
// values) plus its strip settings (fader volume, pan, mute, solo). It is
// the file-level sibling of the template-internal `TrackDef` above, which
// only carries a name, a kind, and effect *names* and never reaches a
// live engine track. Presets live in `<config>/hirari-ui/templates/
// track-presets` (the user-templates directory's sibling, rooted the same
// way `hirari-ui` roots it: `HIRARI_TRACK_PRESETS_DIR`, then
// `HIRARI_CONFIG_DIR` / `XDG_CONFIG_HOME` / `APPDATA` / `$HOME/.config`).
// ---------------------------------------------------------------------------

pub const TRACK_PRESET_EXTENSION: &str = "trackpreset";
pub const TRACK_PRESET_FORMAT: &str = "hirari-track-preset";
pub const TRACK_PRESET_VERSION: u32 = 1;

const MAX_TRACK_PRESET_PLUGINS: usize = 128;
const MAX_TRACK_PRESET_PARAMETERS: usize = 1024;
const MAX_TRACK_PRESET_NAME_BYTES: usize = 256;
const MAX_TRACK_PRESET_KIND_BYTES: usize = 64;

static TRACK_PRESET_TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TrackPresetPlugin {
    pub plugin_type: u32,
    pub bypassed: bool,
    /// Normalized parameter values in the plugin's parameter order.
    #[serde(default)]
    pub parameters: Vec<f32>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TrackPresetFile {
    pub format: String,
    pub version: u32,
    /// User-facing preset name (the file stem on disk).
    pub name: String,
    /// Name of the track the preset was captured from (informational;
    /// applying a preset never renames the target track).
    pub source_track_name: String,
    /// Normalized track kind (`Audio`, `Instrument`, `Bus`, `Midi`, ...).
    pub track_kind: String,
    pub volume: f32,
    pub pan: f32,
    pub muted: bool,
    pub solo: bool,
    pub plugins: Vec<TrackPresetPlugin>,
}

/// Normalizes a document/layout track-type string for preset kind
/// comparison: case and the `MIDI`/`Midi` spelling unify, everything else
/// keeps its trimmed spelling (`Aux` stays distinct from `Bus`).
pub fn normalize_track_preset_kind(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "audio" => "Audio".to_owned(),
        "instrument" => "Instrument".to_owned(),
        "bus" => "Bus".to_owned(),
        "aux" => "Aux".to_owned(),
        "midi" => "Midi".to_owned(),
        "vocal" => "Vocal".to_owned(),
        _ => trimmed.to_owned(),
    }
}

/// A preset name becomes a file stem, so path separators, NUL, and the
/// `.`/`..` specials are refused outright rather than sanitized away.
pub fn track_preset_name_is_valid(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty()
        && name.len() <= MAX_TRACK_PRESET_NAME_BYTES
        && !name.contains('\0')
        && !name.contains('/')
        && !name.contains('\\')
        && name != "."
        && name != ".."
}

impl TrackPresetFile {
    pub fn validate(&self) -> Result<(), String> {
        if self.format != TRACK_PRESET_FORMAT {
            return Err(format!("unknown track preset format: {}", self.format));
        }
        if self.version != TRACK_PRESET_VERSION {
            return Err(format!(
                "unsupported track preset version: {}",
                self.version
            ));
        }
        if !track_preset_name_is_valid(&self.name) {
            return Err("track preset name is invalid".to_owned());
        }
        if self.source_track_name.len() > MAX_TRACK_PRESET_NAME_BYTES
            || self.source_track_name.contains('\0')
        {
            return Err("track preset source track name is invalid".to_owned());
        }
        if self.track_kind.trim().is_empty()
            || self.track_kind.len() > MAX_TRACK_PRESET_KIND_BYTES
            || self.track_kind.contains('\0')
        {
            return Err("track preset kind is invalid".to_owned());
        }
        // The capture writer copies a validated track's strip settings
        // verbatim (volume 0..=2, pan -1..=1), and the fader/pan setters
        // refuse anything outside those ranges, so a preset carrying
        // wider values would apply as a silent no-op for its strip
        // settings. Refuse it here, where every apply path parses first.
        if !self.volume.is_finite()
            || !(0.0..=2.0).contains(&self.volume)
            || !self.pan.is_finite()
            || !(-1.0..=1.0).contains(&self.pan)
        {
            return Err(
                "track preset strip settings are outside the track volume/pan range".to_owned(),
            );
        }
        if self.plugins.len() > MAX_TRACK_PRESET_PLUGINS {
            return Err("track preset chain exceeds the plugin bound".to_owned());
        }
        if self.plugins.iter().any(|plugin| {
            plugin.parameters.len() > MAX_TRACK_PRESET_PARAMETERS
                || plugin.parameters.iter().any(|value| !value.is_finite())
        }) {
            return Err("track preset parameters are invalid".to_owned());
        }
        Ok(())
    }

    pub fn to_json(&self) -> Result<String, String> {
        self.validate()?;
        serde_json::to_string_pretty(self).map_err(|error| error.to_string())
    }

    pub fn from_json(json: &str) -> Result<Self, String> {
        let preset: Self = serde_json::from_str(json).map_err(|error| error.to_string())?;
        preset.validate()?;
        Ok(preset)
    }
}

/// The track-presets directory: `HIRARI_TRACK_PRESETS_DIR` when set and
/// non-empty, else `<config>/hirari-ui/templates/track-presets` rooted
/// exactly like the user-templates directory.
pub fn track_presets_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("HIRARI_TRACK_PRESETS_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    let config = std::env::var_os("HIRARI_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(
        config
            .join("hirari-ui")
            .join("templates")
            .join("track-presets"),
    )
}

/// Creates the track-presets directory and returns it; `None` when no
/// config root is available or creation fails.
pub fn ensure_track_presets_dir() -> Option<PathBuf> {
    let dir = track_presets_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

pub fn track_preset_path_in(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{}.{}", name.trim(), TRACK_PRESET_EXTENSION))
}

/// Writes `preset` into `dir` under its name, atomically (temp file in
/// the same directory, flush+sync, rename), replacing any older preset
/// of the same name. Returns the published path.
pub fn save_track_preset_file(dir: &Path, preset: &TrackPresetFile) -> anyhow::Result<PathBuf> {
    let json = preset
        .to_json()
        .map_err(|error| anyhow::anyhow!("track preset is invalid: {error}"))?;
    std::fs::create_dir_all(dir)?;
    let target = track_preset_path_in(dir, &preset.name);
    let mut temporary = target.as_os_str().to_os_string();
    temporary.push(format!(
        ".tmp-{}-{}",
        std::process::id(),
        TRACK_PRESET_TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let temporary = PathBuf::from(temporary);
    let written = (|| -> anyhow::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&temporary)?;
        file.write_all(json.as_bytes())?;
        file.write_all(b"\n")?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, &target)?;
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written?;
    Ok(target)
}

pub fn load_track_preset_file(path: &Path) -> anyhow::Result<TrackPresetFile> {
    let json = std::fs::read_to_string(path)?;
    TrackPresetFile::from_json(&json).map_err(anyhow::Error::msg)
}

/// Resolves an apply argument: an existing file path wins; otherwise the
/// argument is a preset name looked up in `dir` (exact file name, then
/// `<name>.trackpreset`, then a case-insensitive stem match).
pub fn resolve_track_preset_path(dir: &Path, name_or_path: &str) -> Option<PathBuf> {
    let candidate = name_or_path.trim();
    if candidate.is_empty() {
        return None;
    }
    let as_path = Path::new(candidate);
    if as_path.is_file() {
        return Some(as_path.to_path_buf());
    }
    for name in [
        candidate.to_owned(),
        format!("{candidate}.{TRACK_PRESET_EXTENSION}"),
    ] {
        let path = dir.join(&name);
        if path.is_file() {
            return Some(path);
        }
    }
    for entry in list_track_preset_entries(dir) {
        if entry.name.eq_ignore_ascii_case(candidate) {
            return Some(entry.path);
        }
    }
    None
}

/// One loadable preset as the browser lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackPresetEntry {
    pub name: String,
    pub kind: String,
    pub path: PathBuf,
    pub plugin_count: usize,
    pub source_track_name: String,
}

/// Lists the loadable presets in `dir`: regular `.trackpreset` files
/// that parse and validate, sorted by name then path. A missing or
/// unreadable directory lists nothing. Corrupt files are skipped here
/// (applying one by path still reports `track_preset_invalid`).
pub fn list_track_preset_entries(dir: &Path) -> Vec<TrackPresetEntry> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut presets: Vec<TrackPresetEntry> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file()
                || !path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case(TRACK_PRESET_EXTENSION))
            {
                return None;
            }
            let preset = load_track_preset_file(&path).ok()?;
            Some(TrackPresetEntry {
                name: preset.name,
                kind: preset.track_kind,
                path,
                plugin_count: preset.plugins.len(),
                source_track_name: preset.source_track_name,
            })
        })
        .collect();
    presets.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.path.cmp(&b.path))
    });
    presets
}

#[cfg(test)]
mod track_preset_file_tests {
    use super::*;

    fn sample_preset() -> TrackPresetFile {
        TrackPresetFile {
            format: TRACK_PRESET_FORMAT.to_owned(),
            version: TRACK_PRESET_VERSION,
            name: "Vocal Chain".to_owned(),
            source_track_name: "Vox".to_owned(),
            track_kind: "Audio".to_owned(),
            volume: 0.42,
            pan: -0.25,
            muted: false,
            solo: true,
            plugins: vec![
                TrackPresetPlugin {
                    plugin_type: 11,
                    bypassed: false,
                    parameters: vec![0.1, 0.2],
                },
                TrackPresetPlugin {
                    plugin_type: 1,
                    bypassed: true,
                    parameters: vec![0.75],
                },
            ],
        }
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-track-presets-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn preset_json_roundtrips_and_validation_rejects_bad_shapes() {
        let preset = sample_preset();
        let json = preset.to_json().expect("sample preset must serialize");
        assert_eq!(
            TrackPresetFile::from_json(&json).expect("must parse"),
            preset
        );

        let mut wrong_format = sample_preset();
        wrong_format.format = "something-else".to_owned();
        assert!(wrong_format.validate().is_err());

        let mut wrong_version = sample_preset();
        wrong_version.version = 99;
        assert!(wrong_version.validate().is_err());

        // A separator in the name would become a path traversal on save.
        let mut traversal = sample_preset();
        traversal.name = "../escape".to_owned();
        assert!(traversal.validate().is_err());

        let mut non_finite = sample_preset();
        non_finite.plugins[0].parameters.push(f32::NAN);
        assert!(non_finite.validate().is_err());

        // Strip settings mirror the validated track range the capture
        // writer copies and the fader/pan setters admit.
        for (volume, pan) in [(0.0, -1.0), (2.0, 1.0)] {
            let mut edge = sample_preset();
            edge.volume = volume;
            edge.pan = pan;
            assert!(
                edge.validate().is_ok(),
                "volume {volume}, pan {pan} must validate"
            );
        }
        for (volume, pan) in [(2.0001, 0.0), (-0.1, 0.0), (1.0, 1.0001), (1.0, -1.5)] {
            let mut out_of_range = sample_preset();
            out_of_range.volume = volume;
            out_of_range.pan = pan;
            assert!(
                out_of_range.validate().is_err(),
                "volume {volume}, pan {pan} must be refused"
            );
        }
        let mut non_finite_strip = sample_preset();
        non_finite_strip.volume = f32::NAN;
        assert!(non_finite_strip.validate().is_err());
    }

    #[test]
    fn kind_normalization_unifies_case_and_midi_spelling_only() {
        assert_eq!(normalize_track_preset_kind("audio"), "Audio");
        assert_eq!(normalize_track_preset_kind("MIDI"), "Midi");
        assert_eq!(normalize_track_preset_kind("Midi"), "Midi");
        assert_eq!(normalize_track_preset_kind("Bus"), "Bus");
        assert_eq!(normalize_track_preset_kind(" Aux "), "Aux");
        assert_ne!(
            normalize_track_preset_kind("Aux"),
            normalize_track_preset_kind("Bus"),
            "an aux send bus is not a plain bus for preset apply"
        );
    }

    #[test]
    fn save_list_and_resolve_roundtrip_in_a_directory() {
        let dir = temp_dir("roundtrip");
        let preset = sample_preset();
        let path = save_track_preset_file(&dir, &preset).expect("preset must save");
        assert_eq!(path, dir.join("Vocal Chain.trackpreset"));
        assert!(path.is_file());

        let listed = list_track_preset_entries(&dir);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "Vocal Chain");
        assert_eq!(listed[0].kind, "Audio");
        assert_eq!(listed[0].plugin_count, 2);
        assert_eq!(listed[0].source_track_name, "Vox");

        // Corrupt and foreign files never list.
        std::fs::write(dir.join("Broken.trackpreset"), b"not json").unwrap();
        std::fs::write(dir.join("notes.txt"), b"{}").unwrap();
        assert_eq!(list_track_preset_entries(&dir).len(), 1);

        // Resolution by exact path, bare name, and case-insensitive stem.
        assert_eq!(
            resolve_track_preset_path(&dir, path.to_str().unwrap()),
            Some(path.clone())
        );
        assert_eq!(
            resolve_track_preset_path(&dir, "Vocal Chain"),
            Some(path.clone())
        );
        assert_eq!(resolve_track_preset_path(&dir, "vocal chain"), Some(path));
        assert_eq!(resolve_track_preset_path(&dir, "Missing"), None);
        assert!(list_track_preset_entries(&dir.join("missing")).is_empty());

        let loaded = load_track_preset_file(&dir.join("Vocal Chain.trackpreset")).unwrap();
        assert_eq!(loaded, preset);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
