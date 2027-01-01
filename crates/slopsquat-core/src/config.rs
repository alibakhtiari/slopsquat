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
        "SELF_MOCKING_TEST".to_string(),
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
        Self::parse_toml(&raw).map_err(|message| SlopsquatError::ConfigParse {
            path: path.to_path_buf(),
            message,
        })
    }

    pub fn parse_toml(raw: &str) -> std::result::Result<Self, String> {
        let mut cfg = Self::default();
        for entry in parse_toml_entries(raw)? {
            match (entry.section.as_str(), entry.key.as_str()) {
                ("deps", "enabled") => {
                    cfg.deps.enabled = parse_bool(&entry.value, entry.line)?;
                }
                ("deps", "fresh_days_threshold") => {
                    cfg.deps.fresh_days_threshold = parse_u64(&entry.value, entry.line)?;
                }
                ("deps", "max_concurrency") => {
                    cfg.deps.max_concurrency = parse_u64(&entry.value, entry.line)? as usize;
                }
                ("deps", "allow_scopes") => {
                    cfg.deps.allow_scopes = parse_string_array(&entry.value, entry.line)?;
                }
                ("deps", "allow_packages") => {
                    cfg.deps.allow_packages = parse_string_array(&entry.value, entry.line)?;
                }
                ("tests", "enabled") => {
                    cfg.tests.enabled = parse_bool(&entry.value, entry.line)?;
                }
                ("tests", "rules") => {
                    cfg.tests.rules = parse_string_array(&entry.value, entry.line)?;
                }
                _ => {}
            }
        }
        Ok(cfg)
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

pub(crate) struct TomlEntry {
    pub section: String,
    pub key: String,
    pub value: String,
    pub line: usize,
}

/// Lightweight zero-dependency TOML key/value & multi-line array scanner
/// supporting `[section]`, quoted strings, booleans, integers, and `[...]` arrays.
pub(crate) fn parse_toml_entries(raw: &str) -> std::result::Result<Vec<TomlEntry>, String> {
    let mut entries = Vec::new();
    let mut section = String::new();
    let lines: Vec<&str> = raw.lines().collect();
    let mut idx = 0;

    while idx < lines.len() {
        let line_no = idx + 1;
        let stripped = strip_toml_comment(lines[idx]).trim();
        idx += 1;

        if stripped.is_empty() {
            continue;
        }

        if stripped.starts_with('[') && !stripped.starts_with("[[") {
            let end = stripped
                .find(']')
                .ok_or_else(|| format!("line {line_no}: unclosed section header"))?;
            section = stripped[1..end].trim().to_string();
            continue;
        }

        if stripped.starts_with("[[") {
            section.clear();
            continue;
        }

        let Some((lhs, rhs)) = stripped.split_once('=') else {
            return Err(format!("line {line_no}: expected `key = value`"));
        };
        let key = lhs.trim().trim_matches('"').to_string();
        let mut value = rhs.trim().to_string();

        if value.starts_with('[') && !bracket_balanced(&value) {
            while idx < lines.len() {
                let next_clean = strip_toml_comment(lines[idx]).trim();
                idx += 1;
                if !next_clean.is_empty() {
                    value.push(' ');
                    value.push_str(next_clean);
                }
                if bracket_balanced(&value) {
                    break;
                }
            }
            if !bracket_balanced(&value) {
                return Err(format!("line {line_no}: unclosed array for key `{key}`"));
            }
        }

        entries.push(TomlEntry {
            section: section.clone(),
            key,
            value,
            line: line_no,
        });
    }

    Ok(entries)
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (i, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..i],
            _ => {}
        }
    }
    line
}

fn bracket_balanced(s: &str) -> bool {
    let mut depth = 0i32;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '[' if !in_double && !in_single => depth += 1,
            ']' if !in_double && !in_single => depth -= 1,
            _ => {}
        }
    }
    depth <= 0
}

fn parse_bool(val: &str, line: usize) -> std::result::Result<bool, String> {
    match val.trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(format!("line {line}: invalid boolean `{other}`")),
    }
}

fn parse_u64(val: &str, line: usize) -> std::result::Result<u64, String> {
    val.trim()
        .replace('_', "")
        .parse::<u64>()
        .map_err(|_| format!("line {line}: invalid integer `{val}`"))
}

pub(crate) fn parse_toml_string(val: &str, line: usize) -> std::result::Result<String, String> {
    let t = val.trim();
    if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
        let inner = &t[1..t.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => break,
                }
            } else {
                out.push(c);
            }
        }
        Ok(out)
    } else if t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2 {
        Ok(t[1..t.len() - 1].to_string())
    } else {
        Err(format!("line {line}: expected quoted string, got `{t}`"))
    }
}

pub(crate) fn parse_string_array(
    val: &str,
    line: usize,
) -> std::result::Result<Vec<String>, String> {
    let t = val.trim();
    let inner = t
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| format!("line {line}: expected `[...]` array"))?
        .trim();

    if inner.is_empty() {
        return Ok(Vec::new());
    }

    let mut items = Vec::new();
    let mut start = 0;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;

    for (i, ch) in inner.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            ',' if !in_double && !in_single => {
                let part = inner[start..i].trim();
                if !part.is_empty() {
                    items.push(parse_toml_string(part, line)?);
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        items.push(parse_toml_string(tail, line)?);
    }

    Ok(items)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_slopsquat_toml_sections_and_multiline_arrays() {
        let raw = r#"
# Top comment
[deps]
enabled = true
fresh_days_threshold = 30 # days
max_concurrency = 12
allow_scopes = [
  "@internal/*",
  "@company/*", # trailing comment
]
allow_packages = ["my-private-pkg"]

[tests]
enabled = false
rules = ["EMPTY_TEST_BODY", "TAUTOLOGICAL_ASSERT"]
"#;
        let cfg = Config::parse_toml(raw).unwrap();
        assert!(cfg.deps.enabled);
        assert_eq!(cfg.deps.fresh_days_threshold, 30);
        assert_eq!(cfg.deps.max_concurrency, 12);
        assert_eq!(cfg.deps.allow_scopes, vec!["@internal/*", "@company/*"]);
        assert_eq!(cfg.deps.allow_packages, vec!["my-private-pkg"]);
        assert!(!cfg.tests.enabled);
        assert_eq!(
            cfg.tests.rules,
            vec!["EMPTY_TEST_BODY", "TAUTOLOGICAL_ASSERT"]
        );
        assert!(cfg.is_package_allowed("@internal/auth"));
        assert!(cfg.is_package_allowed("my-private-pkg"));
        assert!(!cfg.is_package_allowed("random-pkg"));
    }

    #[test]
    fn rejects_invalid_toml_values() {
        assert!(Config::parse_toml("[deps]\nenabled = maybe\n").is_err());
        assert!(Config::parse_toml("[deps]\nfresh_days_threshold = nope\n").is_err());
        assert!(Config::parse_toml("[deps]\nallow_scopes = [\"unclosed\"\n").is_err());
    }
}
