use crate::config::Config;
use crate::error::{Result, SlopsquatError};
use crate::types::{Ecosystem, Finding, PackageRef, RuleId, Severity};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

const USER_AGENT: &str = concat!("slopsquat/", env!("CARGO_PKG_VERSION"));
const CACHE_TTL_SECS: i64 = 86_400;
const MAX_CONCURRENCY_CAP: usize = 64;

const TOP_NPM: &[&str] = &[
    "react",
    "typescript",
    "lodash",
    "axios",
    "express",
    "next",
    "zod",
    "vitest",
    "jest",
    "tailwindcss",
    "eslint",
    "prettier",
    "webpack",
    "vite",
    "chalk",
    "commander",
];

const TOP_PYPI: &[&str] = &[
    "requests",
    "numpy",
    "pandas",
    "pytest",
    "fastapi",
    "pydantic",
    "django",
    "flask",
    "torch",
    "transformers",
    "openai",
    "anthropic",
    "httpx",
    "sqlalchemy",
    "boto3",
    "scipy",
];

const TOP_CRATES: &[&str] = &[
    "serde",
    "tokio",
    "clap",
    "reqwest",
    "anyhow",
    "thiserror",
    "axum",
    "tracing",
    "rand",
    "regex",
    "chrono",
    "uuid",
    "futures",
    "rayon",
    "ratatui",
    "sqlx",
];

#[derive(Debug, Clone)]
pub struct RegistryEndpoints {
    pub npm_base: String,
    pub pypi_base: String,
    pub crates_base: String,
}

impl Default for RegistryEndpoints {
    fn default() -> Self {
        Self {
            npm_base: ["https://", "registry.npmjs.org"].concat(),
            pypi_base: ["https://", "pypi.org/pypi"].concat(),
            crates_base: ["https://", "crates.io/api/v1/crates"].concat(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedPackage {
    pub exists: bool,
    pub created_at_epoch: Option<i64>,
    pub cached_at_epoch: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct RegistryCache {
    entries: HashMap<String, CachedPackage>,
}

impl RegistryCache {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(self)?;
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
            .unwrap_or("slopsquat-cache");
        let tmp_path = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
        std::fs::write(&tmp_path, json).map_err(|source| SlopsquatError::Io {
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

    fn key(ecosystem: Ecosystem, name: &str) -> String {
        format!("{ecosystem}:{name}")
    }

    pub fn get_fresh(
        &self,
        ecosystem: Ecosystem,
        name: &str,
        now_epoch: i64,
    ) -> Option<CachedPackage> {
        let entry = self.entries.get(&Self::key(ecosystem, name))?;
        if now_epoch >= entry.cached_at_epoch
            && now_epoch.saturating_sub(entry.cached_at_epoch) <= CACHE_TTL_SECS
        {
            Some(entry.clone())
        } else {
            None
        }
    }

    pub fn insert(&mut self, ecosystem: Ecosystem, name: &str, entry: CachedPackage) {
        self.entries.insert(Self::key(ecosystem, name), entry);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookupOutcome {
    Exists { created_at_epoch: Option<i64> },
    NotFound,
    NetworkError,
}

#[derive(Clone)]
pub struct RegistryClient {
    http: Client,
    endpoints: Arc<RegistryEndpoints>,
    cache: Arc<Mutex<RegistryCache>>,
    offline: bool,
}

impl RegistryClient {
    pub fn new(endpoints: RegistryEndpoints) -> Result<Self> {
        Self::with_cache_and_offline(endpoints, RegistryCache::default(), false)
    }

    pub fn with_cache(endpoints: RegistryEndpoints, cache: RegistryCache) -> Result<Self> {
        Self::with_cache_and_offline(endpoints, cache, false)
    }

    pub fn with_cache_and_offline(
        endpoints: RegistryEndpoints,
        cache: RegistryCache,
        offline: bool,
    ) -> Result<Self> {
        let http = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(8))
            .build()?;
        Ok(Self {
            http,
            endpoints: Arc::new(endpoints),
            cache: Arc::new(Mutex::new(cache)),
            offline,
        })
    }

    pub fn save_cache(&self, path: &Path) -> Result<()> {
        if let Ok(guard) = self.cache.lock() {
            guard.save(path)?;
        }
        Ok(())
    }

    pub async fn lookup(&self, ecosystem: Ecosystem, name: &str) -> LookupOutcome {
        if !is_safe_package_name(name) {
            return LookupOutcome::NotFound;
        }

        let now = unix_now_secs();
        if let Ok(guard) = self.cache.lock() {
            if let Some(hit) = guard.get_fresh(ecosystem, name, now) {
                return if hit.exists {
                    LookupOutcome::Exists {
                        created_at_epoch: hit.created_at_epoch,
                    }
                } else {
                    LookupOutcome::NotFound
                };
            }
        }

        if self.offline {
            return LookupOutcome::NetworkError;
        }

        let url = match ecosystem {
            Ecosystem::Npm => format!("{}/{name}", self.endpoints.npm_base),
            Ecosystem::PyPi => format!("{}/{name}/json", self.endpoints.pypi_base),
            Ecosystem::CratesIo => format!("{}/{name}", self.endpoints.crates_base),
        };

        let mut attempts = 0;
        let outcome = loop {
            attempts += 1;
            match self.http.get(&url).send().await {
                Ok(resp) if resp.status().is_success() => {
                    let created_at_epoch = resp
                        .json::<serde_json::Value>()
                        .await
                        .ok()
                        .and_then(|v| extract_created_epoch(ecosystem, &v));
                    break LookupOutcome::Exists { created_at_epoch };
                }
                Ok(resp) if resp.status() == StatusCode::NOT_FOUND => {
                    break LookupOutcome::NotFound;
                }
                Ok(resp)
                    if (resp.status() == StatusCode::TOO_MANY_REQUESTS
                        || resp.status().is_server_error())
                        && attempts < 2 =>
                {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
                Ok(_) | Err(_) => break LookupOutcome::NetworkError,
            }
        };

        self.record_cache(ecosystem, name, outcome, now);
        outcome
    }

    fn record_cache(&self, ecosystem: Ecosystem, name: &str, outcome: LookupOutcome, now: i64) {
        let entry = match outcome {
            LookupOutcome::Exists { created_at_epoch } => CachedPackage {
                exists: true,
                created_at_epoch,
                cached_at_epoch: now,
            },
            LookupOutcome::NotFound => CachedPackage {
                exists: false,
                created_at_epoch: None,
                cached_at_epoch: now,
            },
            LookupOutcome::NetworkError => return,
        };
        if let Ok(mut guard) = self.cache.lock() {
            guard.insert(ecosystem, name, entry);
        }
    }

    pub async fn verify_packages(&self, packages: &[PackageRef], config: &Config) -> Vec<Finding> {
        let concurrency = config.deps.max_concurrency.clamp(1, MAX_CONCURRENCY_CAP);
        let now = unix_now_secs();
        let fresh_secs = (config.deps.fresh_days_threshold as i64).saturating_mul(86_400);
        let fresh_days_threshold = config.deps.fresh_days_threshold;

        let allowed_pkgs: Vec<&PackageRef> = packages
            .iter()
            .filter(|p| !config.is_package_allowed(&p.name))
            .collect();

        let mut seen_keys = HashSet::new();
        let mut unique_keys: Vec<(Ecosystem, String)> = Vec::new();
        for pkg in &allowed_pkgs {
            let key = (pkg.ecosystem, pkg.name.clone());
            if seen_keys.insert(key.clone()) {
                unique_keys.push(key);
            }
        }

        let sem = Arc::new(Semaphore::new(concurrency));
        let mut join_set = JoinSet::new();

        for (ecosystem, name) in unique_keys {
            let client = self.clone();
            let permit = Arc::clone(&sem);
            join_set.spawn(async move {
                let _guard = permit.acquire_owned().await.ok()?;
                let outcome = client.lookup(ecosystem, &name).await;
                Some(((ecosystem, name), outcome))
            });
        }

        let mut outcomes: HashMap<(Ecosystem, String), LookupOutcome> = HashMap::new();
        while let Some(res) = join_set.join_next().await {
            if let Ok(Some((key, outcome))) = res {
                outcomes.insert(key, outcome);
            }
        }

        let mut findings = Vec::new();
        for pkg in allowed_pkgs {
            if let Some(&outcome) = outcomes.get(&(pkg.ecosystem, pkg.name.clone())) {
                findings.extend(evaluate_lookup_outcome(
                    pkg.clone(),
                    outcome,
                    now,
                    fresh_secs,
                    fresh_days_threshold,
                ));
            }
        }

        findings.sort_by(|a, b| {
            a.file
                .cmp(&b.file)
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.rule.as_str().cmp(b.rule.as_str()))
                .then_with(|| a.message.cmp(&b.message))
        });
        findings
    }
}

fn evaluate_lookup_outcome(
    pkg: PackageRef,
    outcome: LookupOutcome,
    now: i64,
    fresh_secs: i64,
    fresh_days_threshold: u64,
) -> Vec<Finding> {
    let mut pkg_findings = Vec::new();
    match outcome {
        LookupOutcome::NotFound => {
            let suggestion =
                closest_popular(pkg.ecosystem, &pkg.name).map(|m| format!("Did you mean `{m}`?"));
            pkg_findings.push(Finding {
                rule: RuleId::Nonexistent,
                severity: Severity::Error,
                file: pkg.file,
                line: pkg.line,
                message: format!(
                    "Package `{}` does not exist on {} (possible hallucinated or slopsquatted dependency)",
                    pkg.name, pkg.ecosystem
                ),
                suggestion,
            });
        }
        LookupOutcome::Exists { created_at_epoch } => {
            if let Some(created) = created_at_epoch {
                let age_secs = now.saturating_sub(created);
                if age_secs >= 0 && age_secs < fresh_secs {
                    let age_days = age_secs / 86_400;
                    pkg_findings.push(Finding {
                        rule: RuleId::FreshPackage,
                        severity: Severity::Warning,
                        file: pkg.file.clone(),
                        line: pkg.line,
                        message: format!(
                            "Package `{}` on {} was published only {} day(s) ago (threshold: {} days)",
                            pkg.name, pkg.ecosystem, age_days, fresh_days_threshold
                        ),
                        suggestion: Some(
                            "Verify publisher identity and repository before merging.".into(),
                        ),
                    });
                }
            }
            if let Some(m) = closest_popular(pkg.ecosystem, &pkg.name) {
                pkg_findings.push(Finding {
                    rule: RuleId::TyposquatRisk,
                    severity: Severity::Warning,
                    file: pkg.file,
                    line: pkg.line,
                    message: format!(
                        "Package `{}` on {} is 1 edit away from popular package `{m}`",
                        pkg.name, pkg.ecosystem
                    ),
                    suggestion: Some(format!(
                        "Verify `{}` is intended instead of `{m}`.",
                        pkg.name
                    )),
                });
            }
        }
        LookupOutcome::NetworkError => {}
    }
    pkg_findings
}

fn is_safe_package_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains("..")
        && !name.contains('?')
        && !name.contains('#')
        && !name.contains('\\')
        && !name.chars().any(char::is_whitespace)
}

pub(crate) fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Parses an RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SS[.frac](Z|+HH:MM|-HH:MM)`) into Unix epoch seconds.
pub fn parse_rfc3339_epoch(ts: &str) -> Option<i64> {
    let bytes = ts.as_bytes();
    if bytes.len() < 20 {
        return None;
    }
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || (bytes[10] != b'T' && bytes[10] != b't' && bytes[10] != b' ')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }

    let year: i64 = ts.get(0..4)?.parse().ok()?;
    let month: u32 = ts.get(5..7)?.parse().ok()?;
    let day: u32 = ts.get(8..10)?.parse().ok()?;
    let hour: i64 = ts.get(11..13)?.parse().ok()?;
    let minute: i64 = ts.get(14..16)?.parse().ok()?;
    let second: i64 = ts.get(17..19)?.parse().ok()?;

    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }

    let mut rest = ts.get(19..)?;
    if let Some(after_dot) = rest.strip_prefix('.') {
        let frac_len = after_dot.bytes().take_while(u8::is_ascii_digit).count();
        rest = after_dot.get(frac_len..)?;
    }

    let offset_secs: i64 = if rest == "Z" || rest == "z" {
        0
    } else if rest.len() == 6 && (rest.starts_with('+') || rest.starts_with('-')) {
        let sign: i64 = if rest.starts_with('+') { 1 } else { -1 };
        let oh: i64 = rest.get(1..3)?.parse().ok()?;
        let om: i64 = rest.get(4..6)?.parse().ok()?;
        if rest.as_bytes().get(3) != Some(&b':') || oh > 23 || om > 59 {
            return None;
        }
        sign * (oh * 3600 + om * 60)
    } else {
        return None;
    };

    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset_secs)
}

/// Howard Hinnant's civil-to-days algorithm (days since 1970-01-01).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let d = day as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn extract_created_epoch(ecosystem: Ecosystem, body: &serde_json::Value) -> Option<i64> {
    let raw_ts = match ecosystem {
        Ecosystem::Npm => body.get("time")?.get("created")?.as_str()?,
        Ecosystem::CratesIo => body.get("crate")?.get("created_at")?.as_str()?,
        Ecosystem::PyPi => {
            let releases = body.get("releases")?.as_object()?;
            let mut earliest: Option<i64> = None;
            for files in releases.values() {
                if let Some(arr) = files.as_array() {
                    for f in arr {
                        if let Some(ts) = f.get("upload_time_iso_8601").and_then(|v| v.as_str()) {
                            if let Some(epoch) = parse_rfc3339_epoch(ts) {
                                earliest = Some(earliest.map_or(epoch, |cur| cur.min(epoch)));
                            }
                        }
                    }
                }
            }
            return earliest;
        }
    };
    parse_rfc3339_epoch(raw_ts)
}

/// Zero-allocation O(n) check for optimal string alignment (Damerau-Levenshtein) distance == 1.
pub fn is_damerau_distance_one(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a == b {
        return false;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let diff = long.len() - short.len();
    if diff > 1 {
        return false;
    }

    let mut i = 0;
    while i < short.len() && short[i] == long[i] {
        i += 1;
    }

    if diff == 1 {
        // Single insertion/deletion
        return short[i..] == long[i + 1..];
    }

    // Same length: either single substitution or adjacent transposition
    if short[i + 1..] == long[i + 1..] {
        return true;
    }
    i + 1 < short.len()
        && short[i] == long[i + 1]
        && short[i + 1] == long[i]
        && short[i + 2..] == long[i + 2..]
}

pub fn closest_popular(ecosystem: Ecosystem, name: &str) -> Option<&'static str> {
    let list = match ecosystem {
        Ecosystem::Npm => TOP_NPM,
        Ecosystem::PyPi => TOP_PYPI,
        Ecosystem::CratesIo => TOP_CRATES,
    };

    let normalized = name.to_ascii_lowercase();
    if list.iter().any(|&p| p == normalized) {
        return None;
    }

    list.iter()
        .copied()
        .find(|&popular| is_damerau_distance_one(&normalized, popular))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;
    use tempfile::TempDir;

    #[test]
    fn parses_rfc3339_timestamps_accurately() {
        assert_eq!(parse_rfc3339_epoch("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_rfc3339_epoch("2024-02-29T12:30:45.123456Z"),
            Some(1_709_209_845)
        );
        assert_eq!(
            parse_rfc3339_epoch("2024-02-29T14:30:45+02:00"),
            Some(1_709_209_845)
        );
        assert_eq!(parse_rfc3339_epoch("not-a-timestamp"), None);
    }

    #[test]
    fn extracts_created_epoch_for_all_three_ecosystems() {
        let npm = json!({ "time": { "created": "2024-02-29T12:30:45Z" } });
        assert_eq!(
            extract_created_epoch(Ecosystem::Npm, &npm),
            Some(1_709_209_845)
        );

        let crates = json!({ "crate": { "created_at": "2024-02-29T12:30:45.500Z" } });
        assert_eq!(
            extract_created_epoch(Ecosystem::CratesIo, &crates),
            Some(1_709_209_845)
        );

        let pypi = json!({
            "releases": {
                "0.2.0": [{ "upload_time_iso_8601": "2025-01-01T00:00:00Z" }],
                "0.1.0": [{ "upload_time_iso_8601": "2024-02-29T12:30:45Z" }]
            }
        });
        assert_eq!(
            extract_created_epoch(Ecosystem::PyPi, &pypi),
            Some(1_709_209_845)
        );
    }

    #[test]
    fn detects_single_edit_typosquat() {
        assert_eq!(
            closest_popular(Ecosystem::PyPi, "reqeusts"),
            Some("requests")
        );
        assert_eq!(closest_popular(Ecosystem::Npm, "lodas"), Some("lodash"));
        assert_eq!(closest_popular(Ecosystem::CratesIo, "serd3"), Some("serde"));
        assert_eq!(closest_popular(Ecosystem::PyPi, "requests"), None);
        assert!(!is_damerau_distance_one("abc", "abc"));
        assert!(!is_damerau_distance_one("abc", "abcde"));
    }

    #[test]
    fn evaluates_outcomes_and_persists_cache_atomically() {
        let now = 1_750_000_000i64;
        let recent = now - 2 * 86_400;
        let fresh_secs = 14 * 86_400;

        let missing = evaluate_lookup_outcome(
            PackageRef {
                ecosystem: Ecosystem::Npm,
                name: "fake-ai-pkg".into(),
                file: PathBuf::from("src/index.ts"),
                line: 1,
            },
            LookupOutcome::NotFound,
            now,
            fresh_secs,
            14,
        );
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].rule, RuleId::Nonexistent);

        let fresh = evaluate_lookup_outcome(
            PackageRef {
                ecosystem: Ecosystem::Npm,
                name: "brand-new-pkg".into(),
                file: PathBuf::from("src/index.ts"),
                line: 2,
            },
            LookupOutcome::Exists {
                created_at_epoch: Some(recent),
            },
            now,
            fresh_secs,
            14,
        );
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0].rule, RuleId::FreshPackage);

        let err = evaluate_lookup_outcome(
            PackageRef {
                ecosystem: Ecosystem::Npm,
                name: "flaky-pkg".into(),
                file: PathBuf::from("src/index.ts"),
                line: 3,
            },
            LookupOutcome::NetworkError,
            now,
            fresh_secs,
            14,
        );
        assert!(err.is_empty());

        let tmp = TempDir::new().unwrap();
        let cache_path = tmp.path().join("cache.json");
        let mut cache = RegistryCache::default();
        cache.insert(
            Ecosystem::Npm,
            "brand-new-pkg",
            CachedPackage {
                exists: true,
                created_at_epoch: Some(recent),
                cached_at_epoch: now,
            },
        );
        cache.save(&cache_path).unwrap();

        let reloaded = RegistryCache::load(&cache_path);
        assert!(reloaded
            .get_fresh(Ecosystem::Npm, "brand-new-pkg", now + 60)
            .is_some());
        assert!(reloaded
            .get_fresh(Ecosystem::Npm, "brand-new-pkg", now + CACHE_TTL_SECS + 1)
            .is_none());
    }

    #[test]
    fn rejects_unsafe_package_names() {
        assert!(!is_safe_package_name("../etc/passwd"));
        assert!(!is_safe_package_name("pkg?foo=1"));
        assert!(!is_safe_package_name("pkg#frag"));
        assert!(is_safe_package_name("@scope/pkg-name"));
    }

    #[tokio::test]
    async fn offline_mode_uses_cache_without_network_and_deduplicates_refs() {
        let now = unix_now_secs();
        let mut cache = RegistryCache::default();
        cache.insert(
            Ecosystem::Npm,
            "hallucinated-pkg",
            CachedPackage {
                exists: false,
                created_at_epoch: None,
                cached_at_epoch: now,
            },
        );
        cache.insert(
            Ecosystem::Npm,
            "brand-new-pkg",
            CachedPackage {
                exists: true,
                created_at_epoch: Some(now - 86_400),
                cached_at_epoch: now,
            },
        );

        let client =
            RegistryClient::with_cache_and_offline(RegistryEndpoints::default(), cache, true)
                .unwrap();

        assert_eq!(
            client.lookup(Ecosystem::Npm, "uncached-pkg").await,
            LookupOutcome::NetworkError
        );

        let pkgs = vec![
            PackageRef {
                ecosystem: Ecosystem::Npm,
                name: "hallucinated-pkg".into(),
                file: PathBuf::from("a.ts"),
                line: 1,
            },
            PackageRef {
                ecosystem: Ecosystem::Npm,
                name: "hallucinated-pkg".into(),
                file: PathBuf::from("b.ts"),
                line: 3,
            },
            PackageRef {
                ecosystem: Ecosystem::Npm,
                name: "brand-new-pkg".into(),
                file: PathBuf::from("c.ts"),
                line: 5,
            },
            PackageRef {
                ecosystem: Ecosystem::Npm,
                name: "uncached-pkg".into(),
                file: PathBuf::from("d.ts"),
                line: 7,
            },
        ];

        let findings = client.verify_packages(&pkgs, &Config::default()).await;
        assert_eq!(findings.len(), 3);
        assert_eq!(findings[0].file, PathBuf::from("a.ts"));
        assert_eq!(findings[0].rule, RuleId::Nonexistent);
        assert_eq!(findings[1].file, PathBuf::from("b.ts"));
        assert_eq!(findings[1].rule, RuleId::Nonexistent);
        assert_eq!(findings[2].file, PathBuf::from("c.ts"));
        assert_eq!(findings[2].rule, RuleId::FreshPackage);
    }
}
