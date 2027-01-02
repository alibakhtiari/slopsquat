pub mod baseline;
pub mod config;
pub mod diff;
pub mod error;
pub mod extract;
pub mod registry;
pub mod report;
pub mod rules;
pub mod types;

pub use baseline::Baseline;
pub use config::Config;
pub use error::{Result, SlopsquatError};
pub use types::{CheckScope, Ecosystem, Finding, OutputFormat, PackageRef, RuleId, Severity};

/// Atomically writes `content` to `path` using a PID-scoped temporary file in the same directory.
pub(crate) fn atomic_write_file(path: &std::path::Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|source| SlopsquatError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("slopsquat");
    let tmp_path = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp_path, content).map_err(|source| SlopsquatError::Io {
        path: tmp_path.clone(),
        source,
    })?;
    #[cfg(windows)]
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&tmp_path, path).map_err(|source| SlopsquatError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(())
}
