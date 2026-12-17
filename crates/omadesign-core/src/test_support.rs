//! Workspace-anchored test path and scratch directory helpers.

use std::path::{Path, PathBuf};

/// Workspace root directory resolved from this crate's fixed location under `crates/omadesign-core`.
pub fn workspace_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/omadesign-core lives two levels below the workspace root")
}

/// Absolute path string for a file relative to the workspace root.
pub fn workspace_path_string(rel: &str) -> String {
    workspace_root().join(rel).to_string_lossy().into_owned()
}

/// Canonical path to the bundled `tests/assets/fonts/EBGaramond.ttf` test fixture.
pub fn ebgaramond_font() -> &'static str {
    static PATH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PATH.get_or_init(|| workspace_path_string("tests/assets/fonts/EBGaramond.ttf"))
        .as_str()
}

/// Test scratch root.
/// Brief: Writable scratch directory for test receipts and fixtures that never lands on the root disk.
/// Args: `segment` - unique path segment for the test family, e.g. `color-themes` or `craft-motion`.
/// Returns: an absolute path under `TMPDIR` when that directory lives under `/home`, otherwise `.qa-runs` beside the workspace root.
pub fn scratch(segment: &str) -> PathBuf {
    let fallback = workspace_root().join(".qa-runs");
    match std::env::var_os("TMPDIR").map(PathBuf::from) {
        Some(root) if root.starts_with("/home") => root.join(segment),
        _ => fallback.join(segment),
    }
}
