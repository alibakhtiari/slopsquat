use crate::error::{Result, SlopsquatError};
use crate::types::{Finding, RuleId};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BaselineEntry {
    pub rule: RuleId,
    pub file: String,
    pub message: String,
}

impl BaselineEntry {
    pub fn from_finding(finding: &Finding) -> Self {
        Self {
            rule: finding.rule,
            file: normalize_path(&finding.file),
            message: finding.message.clone(),
        }
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Baseline {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub entries: Vec<BaselineEntry>,
}

fn default_version() -> u32 {
    1
}

impl Baseline {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path).map_err(|source| SlopsquatError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(serde_json::from_str(&raw)?)
    }

    pub fn from_findings(findings: &[Finding]) -> Self {
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for finding in findings {
            let entry = BaselineEntry::from_finding(finding);
            if seen.insert(entry.clone()) {
                entries.push(entry);
            }
        }
        Self {
            version: default_version(),
            entries,
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let serialized = serde_json::to_string_pretty(self)?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|source| SlopsquatError::Io {
                    path: parent.to_path_buf(),
                    source,
                })?;
            }
        }
        let tmp_path = path.with_extension("json.tmp");
        std::fs::write(&tmp_path, format!("{serialized}\n")).map_err(|source| {
            SlopsquatError::Io {
                path: tmp_path.clone(),
                source,
            }
        })?;
        std::fs::rename(&tmp_path, path).map_err(|source| SlopsquatError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(())
    }

    pub fn filter(&self, findings: Vec<Finding>) -> Vec<Finding> {
        let known: HashSet<&BaselineEntry> = self.entries.iter().collect();
        findings
            .into_iter()
            .filter(|f| !known.contains(&BaselineEntry::from_finding(f)))
            .collect()
    }
}

fn normalize_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_string()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::types::Severity;
    use std::path::PathBuf;
    use tempfile::NamedTempFile;

    #[test]
    fn baseline_roundtrips_and_suppresses_matching_findings_across_line_shifts() {
        let existing = Finding {
            rule: RuleId::TautologicalAssert,
            severity: Severity::Error,
            file: PathBuf::from("./tests/hollow.test.ts"),
            line: 10,
            message: "Tautological assertion `expect(true).toBe(true)` always passes.".into(),
            suggestion: None,
        };
        let shifted = Finding {
            line: 24,
            file: PathBuf::from("tests/hollow.test.ts"),
            ..existing.clone()
        };
        let fresh = Finding {
            rule: RuleId::EmptyTestBody,
            severity: Severity::Error,
            file: PathBuf::from("tests/hollow.test.ts"),
            line: 30,
            message: "Empty test body.".into(),
            suggestion: None,
        };

        let tmp = NamedTempFile::new().unwrap();
        let baseline = Baseline::from_findings(&[existing]);
        baseline.save(tmp.path()).unwrap();

        let loaded = Baseline::load(tmp.path()).unwrap();
        let remaining = loaded.filter(vec![shifted, fresh.clone()]);
        assert_eq!(remaining, vec![fresh]);
    }
}
