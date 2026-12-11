//! Archive internals: packaged-project path rewriting, path verification and
//! atomic writes, split out of project_archive.rs.
use super::*;

pub(crate) fn rewrite_packaged_project_paths(
    project: &mut serde_json::Value,
    project_root: &Path,
    manifest: &ArchiveManifest,
) {
    let replacements: BTreeMap<String, &str> = manifest
        .entries
        .iter()
        .map(|entry| (entry.source.clone(), entry.package_path.as_str()))
        .collect();
    let replace = |path: &mut serde_json::Value| {
        let Some(raw) = path.as_str() else {
            return;
        };
        let resolved = resolve_path(project_root, raw);
        let source = resolved.to_string_lossy().into_owned();
        // `resolve_path_checked` may return the canonical-equivalent
        // spelling when the root spelling contains a missing
        // intermediate (see there); match that spelling too.
        let equivalent = canonical_equivalent_path(&resolved)
            .to_string_lossy()
            .into_owned();
        if let Some(package_path) = replacements
            .get(&source)
            .or_else(|| replacements.get(&equivalent))
        {
            *path = serde_json::Value::String((*package_path).to_owned());
        }
    };
    if let Some(regions) = project
        .get_mut("regions")
        .and_then(serde_json::Value::as_array_mut)
    {
        for region in regions {
            if let Some(path) = region.get_mut("path") {
                replace(path);
            }
        }
    }
    for collection in ["freeze_artifacts", "openutau_vocals"] {
        if let Some(entries) = project
            .get_mut(collection)
            .and_then(serde_json::Value::as_array_mut)
        {
            for entry in entries {
                let path_keys: &[&str] = if collection == "freeze_artifacts" {
                    &["path"]
                } else {
                    &["source_path", "rendered_audio_path"]
                };
                for key in path_keys {
                    if let Some(path) = entry.get_mut(*key) {
                        replace(path);
                    }
                }
            }
        }
    }
}

pub(crate) fn verify_packaged_project_paths(
    project: &serde_json::Value,
    package: &Path,
    errors: &mut Vec<String>,
) {
    let mut check = |raw: &str| {
        if raw.trim().is_empty() {
            return;
        }
        let relative = Path::new(raw);
        if !safe_package_path(relative) {
            errors.push(format!("project references an external dependency: {raw}"));
        } else if !package.join(relative).is_file() {
            errors.push(format!("missing project dependency: {raw}"));
        }
    };
    if let Some(regions) = project.get("regions").and_then(serde_json::Value::as_array) {
        for region in regions {
            if let Some(path) = region.get("path").and_then(serde_json::Value::as_str) {
                check(path);
            }
        }
    }
    for collection in ["freeze_artifacts", "openutau_vocals"] {
        if let Some(entries) = project
            .get(collection)
            .and_then(serde_json::Value::as_array)
        {
            for entry in entries {
                let path_keys: &[&str] = if collection == "freeze_artifacts" {
                    &["path"]
                } else {
                    &["source_path", "rendered_audio_path"]
                };
                for key in path_keys {
                    if let Some(path) = entry.get(*key).and_then(serde_json::Value::as_str) {
                        check(path);
                    }
                }
            }
        }
    }
}

pub(crate) fn verify_packaged_project_member_paths(
    project: &serde_json::Value,
    manifest: &ArchiveManifest,
    errors: &mut Vec<String>,
) {
    let available = manifest
        .entries
        .iter()
        .map(|entry| entry.package_path.as_str())
        .collect::<BTreeSet<_>>();
    let mut check = |raw: &str| {
        if raw.trim().is_empty() {
            return;
        }
        if !safe_package_path(Path::new(raw)) || !available.contains(raw) {
            errors.push(format!("project references an external dependency: {raw}"));
        }
    };
    if let Some(regions) = project.get("regions").and_then(serde_json::Value::as_array) {
        for region in regions {
            if let Some(path) = region.get("path").and_then(serde_json::Value::as_str) {
                check(path);
            }
        }
    }
    for collection in ["freeze_artifacts", "openutau_vocals"] {
        if let Some(entries) = project
            .get(collection)
            .and_then(serde_json::Value::as_array)
        {
            let path_keys: &[&str] = if collection == "freeze_artifacts" {
                &["path"]
            } else {
                &["source_path", "rendered_audio_path"]
            };
            for entry in entries {
                for key in path_keys {
                    if let Some(path) = entry.get(*key).and_then(serde_json::Value::as_str) {
                        check(path);
                    }
                }
            }
        }
    }
}

pub(crate) fn package_temp_path(destination: &Path) -> PathBuf {
    let parent = crate::support_parent_dir::parent_or_dot(destination);
    let name = destination
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Hirari Project.hirari-package");
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or_default();
    parent.join(format!(".{name}.tmp-{}-{nonce}", std::process::id()))
}

pub(crate) fn resolve_path(root: &Path, raw: &str) -> PathBuf {
    let path = Path::new(raw);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

/// Canonical-equivalent spelling of `path`, mirroring the vendkey
/// canonical-key logic in
/// `project_contracts::normalized_plugin_probe_registry_key`: a path
/// that canonicalizes yields its canonical form; otherwise the
/// nearest existing ancestor is canonicalized and the remainder is
/// appended with lexical `.`/`..` resolution (no filesystem access
/// for the remainder, so a missing intermediate cancelled by a later
/// `..` still resolves); only when no ancestor canonicalizes does
/// the result fall back to a purely lexical absolute form (relative
/// paths joined onto the current directory, components normalized
/// lexically). DAWproject's `resolve_region_path` carries a local
/// copy of this helper; keep the two in step.
fn canonical_equivalent_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = fs::canonicalize(path) {
        return canonical;
    }
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        let Ok(canonical) = fs::canonicalize(ancestor) else {
            continue;
        };
        let Ok(remainder) = path.strip_prefix(ancestor) else {
            continue;
        };
        let mut resolved = canonical;
        for component in remainder.components() {
            match component {
                Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
                Component::ParentDir => {
                    resolved.pop();
                }
                Component::Normal(part) => resolved.push(part),
            }
        }
        return resolved;
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(prefix) => resolved.push(prefix.as_os_str()),
            Component::RootDir => resolved.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(part) => resolved.push(part),
        }
    }
    if resolved.as_os_str().is_empty() {
        path.to_path_buf()
    } else {
        resolved
    }
}

/// [`resolve_path`] plus the canonical containment rule native load/save
/// applies (`validate_region_asset_files`): followed metadata is
/// accepted — a symlink to a regular file packages by content — but a
/// *relative* stored path must canonical-resolve inside the project
/// root. A relative in-project symlink to an external file is refused
/// by name instead of being packaged byte-for-byte; an *absolute*
/// stored path is allowed by design wherever it points.
///
/// The unchecked [`resolve_path`] spelling is still *returned* on
/// acceptance so manifest sources and package names keep the stored
/// link's filename, and `rewrite_packaged_project_paths` (which matches
/// on that spelling) keeps working unchanged. A path that does not
/// resolve to a regular file (missing, or a broken symlink) passes
/// through untouched so `plan` can report it as named missing media.
///
/// Root-spelling fallback: when the root spelling contains a missing
/// intermediate that a later `..` cancels lexically (e.g. root
/// `ghost/../proj` with no `ghost`), kernel `stat`/`realpath` fail on
/// both the root and the resolved spelling even though the lexical
/// target exists. That alone must not refuse: containment is then
/// decided between canonical-equivalent spellings (see
/// [`canonical_equivalent_path`], mirroring the vendkey logic in
/// `project_contracts::normalized_plugin_probe_registry_key`), the
/// equivalent target's own canonical form (so a final symlink to an
/// external file still refuses) is checked against the equivalent
/// root, and the equivalent — kernel-openable — spelling is returned
/// so `plan` can actually read the file. A genuinely missing target
/// keeps the pass-through above and is still reported by name.
pub(crate) fn resolve_path_checked(root: &Path, raw: &str) -> Result<PathBuf> {
    let resolved = resolve_path(root, raw);
    if Path::new(raw).is_absolute() {
        return Ok(resolved);
    }
    if let Ok(metadata) = fs::metadata(&resolved) {
        if !metadata.is_file() {
            return Ok(resolved);
        }
        let canonical = fs::canonicalize(&resolved)
            .with_context(|| format!("could not resolve project dependency {raw}"))?;
        let canonical_root = canonical_equivalent_path(root);
        if !canonical.starts_with(&canonical_root) {
            bail!(
                "project dependency escapes the project directory: {raw} (resolved to {})",
                canonical.display()
            );
        }
        return Ok(resolved);
    }
    let equivalent = canonical_equivalent_path(&resolved);
    if equivalent != resolved
        && fs::metadata(&equivalent).is_ok_and(|metadata| metadata.is_file())
    {
        let canonical =
            fs::canonicalize(&equivalent).unwrap_or_else(|_| equivalent.clone());
        let canonical_root = canonical_equivalent_path(root);
        if !canonical.starts_with(&canonical_root) {
            bail!(
                "project dependency escapes the project directory: {raw} (resolved to {})",
                canonical.display()
            );
        }
        return Ok(equivalent);
    }
    Ok(resolved)
}

/// Crate-visible seam for the *live* archive path
/// (`HirariCore::archive_project` in the runtime export module), which
/// must apply the same containment and hashing rules as `plan`/`create`
/// without duplicating them. This module (`io_`) is private to
/// `project_archive`, so a plain `crate::project_archive::…` path to
/// [`resolve_path_checked`]/[`sha256_file`] is not reachable from the
/// runtime module; the two helpers are therefore also exposed as
/// associated functions on [`ProjectArchive`] (the inherent impl is
/// reachable through the public type). Both delegate unchanged to the
/// helpers above — there is no second copy of the rule.
impl ProjectArchive {
    pub(crate) fn checked_dependency_path(root: &Path, raw: &str) -> Result<PathBuf> {
        resolve_path_checked(root, raw)
    }

    pub(crate) fn dependency_sha256(path: &Path) -> Result<String> {
        sha256_file(path)
    }
}

pub(crate) fn unique_package_path(
    base: &str,
    hash: &str,
    used: &mut BTreeMap<String, String>,
) -> String {
    let stem = Path::new(base)
        .file_stem()
        .and_then(|v| v.to_str())
        .unwrap_or("asset");
    let ext = Path::new(base)
        .extension()
        .and_then(|v| v.to_str())
        .map(|v| format!(".{v}"))
        .unwrap_or_default();
    let first = format!("Media/{base}");
    if !used.contains_key(&first) {
        used.insert(first.clone(), hash.to_owned());
        return first;
    }
    for suffix in 0u32.. {
        let discriminator = if suffix == 0 {
            hash[..8].to_owned()
        } else {
            format!("{}_{}", &hash[..8], suffix + 1)
        };
        let candidate = format!("Media/{stem}_{discriminator}{ext}");
        if !used.contains_key(&candidate) {
            used.insert(candidate.clone(), hash.to_owned());
            return candidate;
        }
    }
    unreachable!("u32 package suffix space exhausted")
}

pub(crate) fn safe_package_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        && path.starts_with("Media")
}

pub(crate) fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_extension("tmp");
    let mut file = File::create(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(temp, path)?;
    Ok(())
}

#[cfg(unix)]
pub(crate) fn sync_directory(path: &Path) -> std::io::Result<()> {
    File::open(path)?.sync_all()
}

#[cfg(not(unix))]
pub(crate) fn sync_directory(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

pub(crate) fn sync_parent_directory(path: &Path) -> std::io::Result<()> {
    // `parent_or_dot`: a bare relative file name must sync the cwd, not "".
    sync_directory(crate::support_parent_dir::parent_or_dot(path))
}

pub(crate) fn sync_directory_tree(root: &Path) -> Result<()> {
    fn collect(directory: &Path, directories: &mut Vec<PathBuf>) -> Result<()> {
        directories.push(directory.to_path_buf());
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                collect(&entry.path(), directories)?;
            }
        }
        Ok(())
    }

    let mut directories = Vec::new();
    collect(root, &mut directories)?;
    directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for directory in directories {
        sync_directory(&directory)?;
    }
    Ok(())
}

#[cfg(test)]
mod root_spelling_tests {
    use super::*;
    use crate::project::ProjectDocument;
    use crate::project_archive::ProjectArchive;

    fn fixture_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hirari-archive-rootspell-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn document_for(region_path: &str) -> ProjectDocument {
        // Build with a validation-clean placeholder, then swap the
        // stored path: document validation blanket-refuses relative
        // `..` paths, but `plan` does not validate and must still
        // handle such spellings at the seam under test.
        let layout = r#"[{"id":7,"name":"Keys","regions":[{"id":3,"name":"Take","start":0,"len":2048,"path":"audio.wav"}]}]"#;
        let mut document =
            ProjectDocument::from_layout_json("Demo", 120.0, 48_000.0, layout).unwrap();
        document.regions[0].path = region_path.to_owned();
        document
    }

    #[test]
    fn missing_intermediate_root_spelling_accepts_inside_and_refuses_outside() {
        // Root spelling `ghost/../proj` (no `ghost`): kernel stat and
        // realpath fail on both the root and the resolved spelling,
        // even though the lexical targets exist. Containment must be
        // decided on canonical-equivalent spellings instead of
        // refusing outright.
        let root = fixture_dir("inside-outside");
        let project_dir = root.join("proj");
        fs::create_dir_all(&project_dir).unwrap();
        fs::write(project_dir.join("audio.wav"), b"audio").unwrap();
        fs::write(root.join("outside.wav"), b"outside").unwrap();
        let ghost_project_file = root
            .join("ghost")
            .join("..")
            .join("proj")
            .join("session.hirari");

        // `..` in the stored path resolving back inside the project:
        // accepted at plan, as a present entry (not missing).
        let manifest =
            ProjectArchive::plan(&ghost_project_file, &document_for("../proj/audio.wav"))
                .expect("in-project dependency via a missing-intermediate root must plan");
        assert_eq!(manifest.entries.len(), 1, "entries: {:?}", manifest.entries);
        assert!(manifest.missing.is_empty(), "missing: {:?}", manifest.missing);
        assert_eq!(manifest.entries[0].package_path, "Media/audio.wav");

        // `..` in the stored path resolving outside the project (the
        // canonical-equivalent root): refused by name.
        let error = ProjectArchive::plan(&ghost_project_file, &document_for("../outside.wav"))
            .expect_err("dependency escaping via a missing-intermediate root must refuse");
        let message = error.to_string();
        assert!(
            message.contains("escapes the project directory") && message.contains("outside.wav"),
            "the refusal must name the escaping asset: {message}"
        );

        // A genuinely missing target under the same root spelling is
        // still reported as named missing media, not a refusal.
        let manifest =
            ProjectArchive::plan(&ghost_project_file, &document_for("../proj/gone.wav"))
                .expect("missing media must be reported, not refuse the plan");
        assert!(manifest.entries.is_empty(), "entries: {:?}", manifest.entries);
        assert_eq!(manifest.missing.len(), 1, "missing: {:?}", manifest.missing);
        assert!(
            manifest.missing[0].contains("gone.wav"),
            "the missing report must name the asset: {:?}", manifest.missing
        );

        // Absolute stored paths are unchanged: allowed wherever they
        // point, even under a missing-intermediate root spelling.
        let manifest = ProjectArchive::plan(
            &ghost_project_file,
            &document_for(&root.join("outside.wav").to_string_lossy()),
        )
        .expect("absolute dependency must plan under any root spelling");
        assert_eq!(manifest.entries.len(), 1);
        assert!(manifest.missing.is_empty(), "missing: {:?}", manifest.missing);

        let _ = fs::remove_dir_all(&root);
    }
}
