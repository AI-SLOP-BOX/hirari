// Per-window geometry file paths for detached editors. AmeUI already
// restores and persists native window geometry through
// `WindowConfig::restore_geometry`, so workspace layouts capture these
// persisted files and write them back before reopening a detached window.

/// Resolves the shared config base directory the same way the settings
/// store does: HIRARI_CONFIG_DIR, then XDG_CONFIG_HOME / APPDATA / HOME.
fn hirari_config_base() -> std::path::PathBuf {
    std::env::var_os("HIRARI_CONFIG_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from))
        .or_else(|| {
            std::env::var_os("APPDATA").map(std::path::PathBuf::from).or_else(|| {
                std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config"))
            })
        })
        .unwrap_or_else(std::env::temp_dir)
}

/// Persisted geometry file for one detached window key. Unknown or empty
/// keys fall back to a sanitized file name inside the same directory.
pub(in crate::ameui) fn detached_window_geometry_path(key: &str) -> std::path::PathBuf {
    let safe: String = key
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    hirari_config_base()
        .join("hirari-ui")
        .join("window-geometry")
        .join(format!("{safe}.geometry.txt"))
}

/// Writes one workspace window entry as the detached window's persisted
/// geometry file so the next native open restores the same bounds.
pub(in crate::ameui) fn write_detached_window_geometry(
    key: &str,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> bool {
    let path = detached_window_geometry_path(key);
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    ame_ui::app::WindowGeometry {
        width: f64::from(width.max(1)),
        height: f64::from(height.max(1)),
        x: Some(x),
        y: Some(y),
        maximized: false,
    }
    .save_to_path(&path)
    .is_ok()
}
