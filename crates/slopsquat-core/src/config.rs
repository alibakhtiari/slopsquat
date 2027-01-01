use crate::error::{Result, SlopsquatError};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub deps: DepsConfig,
    #[serde(default)]
    pub tests: TestsConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DepsConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_fresh_days")]
    pub fresh_days_threshold: u64,
    #[serde(default)]
    pub allow_scopes: Vec<String>,
    #[serde(default)]
    pub allow_packages: Vec<String>,
    #[serde(default = "default_concurrency")]
    pub max_concurrency: usize,
}

impl Default for DepsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            fresh_days_threshold: default_fresh_days(),
            allow_scopes: Vec::new(),
            allow_packages: Vec::new(),
            max_concurrency: default_concurrency(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestsConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_rules")]
    pub rules: Vec<String>,
}

impl Default for TestsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            rules: default_rules(),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_fresh_days() -> u64 {
    14
}

fn default_concurrency() -> usize {
    8
}

fn default_rules() -> Vec<String> {
    vec![
        "ASSERTIONLESS_TEST".to_string(),
        "TAUTOLOGICAL_ASSERT".to_string(),
        "EMPTY_TEST_BODY".to_string(),
    ]
}

impl Config {
    pub fn load_optional(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(path).map_err(|source| SlopsquatError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        toml::from_str(&raw).map_err(|source| SlopsquatError::ConfigParse {
            path: path.to_path_buf(),
            source,
        })
    }

    pub fn is_package_allowed(&self, name: &str) -> bool {
        if self.deps.allow_packages.iter().any(|p| p == name) {
            return true;
        }
        self.deps.allow_scopes.iter().any(|scope| {
            let prefix = scope.trim_end_matches('*');
            !prefix.is_empty() && name.starts_with(prefix)
        })
    }
}
