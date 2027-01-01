use std::path::PathBuf;
use thiserror::Error;

pub type Result<T> = std::result::Result<T, SlopsquatError>;

#[derive(Debug, Error)]
pub enum SlopsquatError {
    #[error("failed to read file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to parse config {path}: {source}")]
    ConfigParse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },

    #[error("git command failed: {0}")]
    Git(String),

    #[error("http client initialization failed: {0}")]
    HttpClient(#[from] reqwest::Error),

    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
}
