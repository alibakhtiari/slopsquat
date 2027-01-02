use clap::{Parser, Subcommand, ValueEnum};
use slopsquat_core::diff::{parse_unified_diff, read_git_diff};
use slopsquat_core::extract::{
    discover_workspace_members, extract_imports_from_source, extract_packages,
};
use slopsquat_core::registry::{RegistryCache, RegistryClient, RegistryEndpoints};
use slopsquat_core::report::render_findings;
use slopsquat_core::rules::check_test_file;
use slopsquat_core::{
    Baseline, CheckScope, Config, Finding, OutputFormat, Result, Severity, SlopsquatError,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Debug, Parser)]
#[command(
    name = "slopsquat",
    version,
    about = "Guard PR diffs against AI-hallucinated dependencies and hollow tests"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Inspect a git diff range, staged changes, or explicit files
    Check {
        /// Git diff range (e.g., origin/main...HEAD)
        #[arg(long)]
        diff: Option<String>,

        /// Inspect currently staged git changes
        #[arg(long)]
        staged: bool,

        /// Restrict checks to deps, tests, or all
        #[arg(long, value_enum, default_value_t = ScopeArg::All)]
        only: ScopeArg,

        /// Output format
        #[arg(long, value_enum, default_value_t = FormatArg::Terminal)]
        format: FormatArg,

        /// Minimum severity to fail with exit code 1
        #[arg(long, value_enum, default_value_t = FailOnArg::Warning)]
        fail_on: FailOnArg,

        /// Path to slopsquat.toml
        #[arg(long, default_value = "slopsquat.toml")]
        config: PathBuf,

        /// Path to local registry lookup cache
        #[arg(long, default_value = ".slopsquat-cache.json")]
        cache: PathBuf,

        /// Disable local registry cache reads and writes
        #[arg(long)]
        no_cache: bool,

        /// Cache-only mode: never make outbound registry HTTP requests
        #[arg(long)]
        offline: bool,

        /// Optional JSON baseline file of pre-existing findings to suppress
        #[arg(long)]
        baseline: Option<PathBuf>,

        /// Write current findings to a JSON baseline file and exit 0
        #[arg(long)]
        write_baseline: Option<PathBuf>,

        /// Explicit files to inspect instead of git diff
        files: Vec<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ScopeArg {
    All,
    Deps,
    Tests,
}

impl From<ScopeArg> for CheckScope {
    fn from(value: ScopeArg) -> Self {
        match value {
            ScopeArg::All => Self::All,
            ScopeArg::Deps => Self::Deps,
            ScopeArg::Tests => Self::Tests,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum FormatArg {
    Terminal,
    Json,
    Sarif,
    Github,
}

impl From<FormatArg> for OutputFormat {
    fn from(value: FormatArg) -> Self {
        match value {
            FormatArg::Terminal => Self::Terminal,
            FormatArg::Json => Self::Json,
            FormatArg::Sarif => Self::Sarif,
            FormatArg::Github => Self::Github,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum FailOnArg {
    Warning,
    Error,
}

impl From<FailOnArg> for Severity {
    fn from(value: FailOnArg) -> Self {
        match value {
            FailOnArg::Warning => Self::Warning,
            FailOnArg::Error => Self::Error,
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(should_fail) => {
            if should_fail {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(err) => {
            eprintln!("slopsquat error: {err}");
            ExitCode::from(2)
        }
    }
}

async fn run() -> Result<bool> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Check {
            diff,
            staged,
            only,
            format,
            fail_on,
            config,
            cache,
            no_cache,
            offline,
            baseline,
            write_baseline,
            files,
        } => {
            let cfg = Config::load_optional(&config)?;
            let scope: CheckScope = only.into();
            let out_fmt: OutputFormat = format.into();
            let min_fail_severity: Severity = fail_on.into();
            let cwd = std::env::current_dir().map_err(|source| SlopsquatError::Io {
                path: PathBuf::from("."),
                source,
            })?;
            let workspace_members = discover_workspace_members(&cwd);

            let mut findings: Vec<Finding> = Vec::new();
            let mut changed_files: BTreeSet<PathBuf> = BTreeSet::new();
            let mut added_lines_by_file: HashMap<PathBuf, HashSet<usize>> = HashMap::new();
            let mut added_lines = Vec::new();

            if files.is_empty() {
                let raw_diff = read_git_diff(&cwd, diff.as_deref(), staged).await?;
                added_lines = parse_unified_diff(&raw_diff);
                for line in &added_lines {
                    changed_files.insert(line.file.clone());
                    added_lines_by_file
                        .entry(line.file.clone())
                        .or_default()
                        .insert(line.line);
                }
            } else {
                for path in files {
                    let content =
                        std::fs::read_to_string(&path).map_err(|source| SlopsquatError::Io {
                            path: path.clone(),
                            source,
                        })?;
                    for (idx, line) in content.lines().enumerate() {
                        added_lines.push(slopsquat_core::diff::AddedLine {
                            file: path.clone(),
                            line: idx + 1,
                            content: line.to_string(),
                        });
                    }
                    changed_files.insert(path);
                }
            }

            if matches!(scope, CheckScope::All | CheckScope::Deps) && cfg.deps.enabled {
                let mut packages = extract_packages(&added_lines, &workspace_members);
                let mut seen: HashSet<_> = packages
                    .iter()
                    .map(|p| (p.ecosystem, p.name.clone()))
                    .collect();

                for file in &changed_files {
                    if let Ok(source) = std::fs::read_to_string(file) {
                        let line_filter = added_lines_by_file.get(file);
                        for pkg in extract_imports_from_source(
                            file,
                            &source,
                            line_filter,
                            &workspace_members,
                        ) {
                            if seen.insert((pkg.ecosystem, pkg.name.clone())) {
                                packages.push(pkg);
                            }
                        }
                    }
                }

                if !packages.is_empty() {
                    let reg_cache = if no_cache {
                        RegistryCache::default()
                    } else {
                        RegistryCache::load(&cache)
                    };
                    let client = RegistryClient::with_cache_and_offline(
                        RegistryEndpoints::default(),
                        reg_cache,
                        offline,
                    )?;
                    findings.extend(client.verify_packages(&packages, &cfg).await);
                    if !no_cache && !offline {
                        let _ = client.save_cache(&cache);
                    }
                }
            }

            if matches!(scope, CheckScope::All | CheckScope::Tests) && cfg.tests.enabled {
                for file in &changed_files {
                    if let Ok(source) = std::fs::read_to_string(file) {
                        findings.extend(check_test_file(file, &source, &cfg));
                    }
                }
            }

            findings.sort_by(|a, b| {
                a.file
                    .cmp(&b.file)
                    .then_with(|| a.line.cmp(&b.line))
                    .then_with(|| a.rule.as_str().cmp(b.rule.as_str()))
                    .then_with(|| a.message.cmp(&b.message))
            });

            if let Some(baseline_out) = write_baseline {
                let snapshot = Baseline::from_findings(&findings);
                snapshot.save(&baseline_out)?;
                eprintln!(
                    "Wrote {} baseline entries to {}",
                    snapshot.entries.len(),
                    baseline_out.display()
                );
                return Ok(false);
            }

            if let Some(baseline_path) = baseline {
                let loaded = Baseline::load(&baseline_path)?;
                findings = loaded.filter(findings);
            }

            let rendered = render_findings(&findings, out_fmt)?;
            if !rendered.is_empty() {
                println!("{rendered}");
            }

            let should_fail = findings.iter().any(|f| f.severity >= min_fail_severity);
            Ok(should_fail)
        }
    }
}
