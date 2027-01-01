use std::fmt;
use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, SlopsquatError>;

#[derive(Debug)]
pub enum SlopsquatError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    ConfigParse {
        path: PathBuf,
        message: String,
    },
    Git(String),
    HttpClient(reqwest::Error),
    Serialization(serde_json::Error),
}

impl fmt::Display for SlopsquatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(f, "failed to read/write file {}: {source}", path.display())
            }
            Self::ConfigParse { path, message } => {
                write!(f, "failed to parse config {}: {message}", path.display())
            }
            Self::Git(msg) => write!(f, "git command failed: {msg}"),
            Self::HttpClient(err) => write!(f, "http client initialization failed: {err}"),
            Self::Serialization(err) => write!(f, "serialization error: {err}"),
        }
    }
}

impl std::error::Error for SlopsquatError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::HttpClient(err) => Some(err),
            Self::Serialization(err) => Some(err),
            Self::ConfigParse { .. } | Self::Git(_) => None,
        }
    }
}

impl From<reqwest::Error> for SlopsquatError {
    fn from(err: reqwest::Error) -> Self {
        Self::HttpClient(err)
    }
}

impl From<serde_json::Error> for SlopsquatError {
    fn from(err: serde_json::Error) -> Self {
        Self::Serialization(err)
    }
}
