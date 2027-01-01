use crate::config::Config;
use crate::error::Result;
use crate::types::{Ecosystem, Finding, PackageRef, RuleId, Severity};
use chrono::{DateTime, Utc};
use futures::stream::{self, StreamExt};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

const USER_AGENT: &str = "slopsquat/0.1.0";
const CACHE_TTL_SECS: i64 = 86_400;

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
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let _ = std::fs::write(path, json);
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
        if now_epoch - entry.cached_at_epoch <= CACHE_TTL_SECS {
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

pub struct RegistryClient {
    http: Client,
    endpoints: RegistryEndpoints,
    cache: Mutex<RegistryCache>,
}

impl RegistryClient {
    pub fn new(endpoints: RegistryEndpoints) -> Result<Self> {
        Self::with_cache(endpoints, RegistryCache::default())
    }

    pub fn with_cache(endpoints: RegistryEndpoints, cache: RegistryCache) -> Result<Self> {
        let http = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(8))
            .build()?;
        Ok(Self {
            http,
            endpoints,
            cache: Mutex::new(cache),
        })
    }

    pub fn save_cache(&self, path: &Path) -> Result<()> {
        if let Ok(guard) = self.cache.lock() {
            guard.save(path)?;
        }
        Ok(())
    }

    pub async fn lookup(&self, ecosystem: Ecosystem, name: &str) -> LookupOutcome {
        let now = Utc::now().timestamp();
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

        match outcome {
            LookupOutcome::Exists { created_at_epoch } => {
                if let Ok(mut guard) = self.cache.lock() {
                    guard.insert(
                        ecosystem,
                        name,
                        CachedPackage {
                            exists: true,
                            created_at_epoch,
                            cached_at_epoch: now,
                        },
                    );
                }
            }
            LookupOutcome::NotFound => {
                if let Ok(mut guard) = self.cache.lock() {
                    guard.insert(
                        ecosystem,
                        name,
                        CachedPackage {
                            exists: false,
                            created_at_epoch: None,
                            cached_at_epoch: now,
                        },
                    );
                }
            }
            LookupOutcome::NetworkError => {}
        }

        outcome
    }

    pub async fn verify_packages(&self, packages: &[PackageRef], config: &Config) -> Vec<Finding> {
        let concurrency = config.deps.max_concurrency.max(1);
        let now = Utc::now().timestamp();
        let fresh_secs = (config.deps.fresh_days_threshold as i64).saturating_mul(86_400);

        let filtered: Vec<PackageRef> = packages
            .iter()
            .filter(|p| !config.is_package_allowed(&p.name))
            .cloned()
            .collect();

        stream::iter(filtered)
            .map(|pkg| async move {
                let outcome = self.lookup(pkg.ecosystem, &pkg.name).await;
                let mut pkg_findings = Vec::new();
                match outcome {
                    LookupOutcome::NotFound => {
                        let suggestion = closest_popular(pkg.ecosystem, &pkg.name)
                            .map(|m| format!("Did you mean `{m}`?"));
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
                                        pkg.name,
                                        pkg.ecosystem,
                                        age_days,
                                        config.deps.fresh_days_threshold
                                    ),
                                    suggestion: Some(
                                        "Verify publisher identity and repository before merging."
                                            .into(),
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
            })
            .buffer_unordered(concurrency)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .flatten()
            .collect()
    }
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
                            if let Ok(dt) = DateTime::parse_from_rfc3339(ts) {
                                let epoch = dt.timestamp();
                                earliest = Some(earliest.map_or(epoch, |cur| cur.min(epoch)));
                            }
                        }
                    }
                }
            }
            return earliest;
        }
    };
    DateTime::parse_from_rfc3339(raw_ts)
        .ok()
        .map(|dt| dt.timestamp())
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
        .find(|&popular| strsim::damerau_levenshtein(&normalized, popular) == 1)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use chrono::Duration as ChronoDuration;
    use serde_json::json;
    use std::path::PathBuf;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn flags_nonexistent_fresh_package_and_uses_cache() {
        let server = MockServer::start().await;

        let recent_ts = (Utc::now() - ChronoDuration::days(2)).to_rfc3339();

        Mock::given(method("GET"))
            .and(path("/fake-ai-pkg"))
            .respond_with(ResponseTemplate::new(404))
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/brand-new-pkg"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "time": { "created": recent_ts }
            })))
            .expect(1)
            .mount(&server)
            .await;

        Mock::given(method("GET"))
            .and(path("/flaky-registry-pkg"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server)
            .await;

        let client = RegistryClient::new(RegistryEndpoints {
            npm_base: server.uri(),
            pypi_base: server.uri(),
            crates_base: server.uri(),
        })
        .unwrap();

        let pkgs = vec![
            PackageRef {
                ecosystem: Ecosystem::Npm,
                name: "fake-ai-pkg".into(),
                file: PathBuf::from("src/index.ts"),
                line: 1,
            },
            PackageRef {
                ecosystem: Ecosystem::Npm,
                name: "brand-new-pkg".into(),
                file: PathBuf::from("src/index.ts"),
                line: 2,
            },
            PackageRef {
                ecosystem: Ecosystem::Npm,
                name: "flaky-registry-pkg".into(),
                file: PathBuf::from("src/index.ts"),
                line: 3,
            },
        ];

        let cfg = Config::default();
        let findings = client.verify_packages(&pkgs, &cfg).await;
        assert_eq!(findings.len(), 2);
        assert!(findings.iter().any(|f| f.rule == RuleId::Nonexistent));
        assert!(findings.iter().any(|f| f.rule == RuleId::FreshPackage));

        // Second pass hits in-memory cache (wiremock expect(1) enforces no extra HTTP hits)
        let findings_cached = client.verify_packages(&pkgs[..2], &cfg).await;
        assert_eq!(findings_cached.len(), 2);
    }

    #[test]
    fn detects_single_edit_typosquat() {
        assert_eq!(
            closest_popular(Ecosystem::PyPi, "reqeusts"),
            Some("requests")
        );
        assert_eq!(closest_popular(Ecosystem::PyPi, "requests"), None);
    }
}
