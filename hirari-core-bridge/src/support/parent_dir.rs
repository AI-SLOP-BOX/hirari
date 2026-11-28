//! Shared path helper for the "directory of a file" case.
//!
//! `Path::parent()` returns `Some("")` for a bare relative file name
//! (`ref.hirari`), not `None`. Every `parent().unwrap_or_else(|| Path::new("."))`
//! therefore still produced an empty directory and any `read_dir("")` /
//! `open("")` failed with a bare `No such file or directory` — saving or
//! listing next to a project referenced by a plain file name was impossible
//! even though the process' working directory was perfectly usable.

use std::path::{Path, PathBuf};

/// Directory that contains `path`; a bare relative file name resolves to `.`.
pub(crate) fn parent_or_dot(path: &Path) -> &Path {
    let parent = path.parent();
    match parent {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}
