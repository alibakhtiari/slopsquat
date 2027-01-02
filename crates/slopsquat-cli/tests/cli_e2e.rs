#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::Command;
use tempfile::TempDir;

fn slopsquat_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_slopsquat"))
}

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

#[test]
fn cli_check_tests_json_and_exit_codes() {
    let ts_fixture = fixture_path("hollow.test.ts");
    let out = Command::new(slopsquat_bin())
        .args(["check", "--only", "tests", "--format", "json"])
        .arg(&ts_fixture)
        .output()
        .expect("run slopsquat");

    assert_eq!(out.status.code(), Some(1));
    let findings: Vec<serde_json::Value> =
        serde_json::from_slice(&out.stdout).expect("valid json findings");
    assert!(!findings.is_empty());

    // With --fail-on error, warnings alone exit 0
    let out_err_only = Command::new(slopsquat_bin())
        .args([
            "check",
            "--only",
            "tests",
            "--format",
            "sarif",
            "--fail-on",
            "error",
        ])
        .arg(&ts_fixture)
        .output()
        .expect("run slopsquat sarif");
    assert_eq!(out_err_only.status.code(), Some(0));
    let sarif: serde_json::Value =
        serde_json::from_slice(&out_err_only.stdout).expect("valid sarif");
    assert_eq!(sarif["version"], "2.1.0");
}

#[test]
fn cli_write_and_apply_baseline_suppresses_findings() {
    let tmp = TempDir::new().expect("tempdir");
    let baseline = tmp.path().join("baseline.json");
    let py_fixture = fixture_path("test_hollow.py");

    let write_out = Command::new(slopsquat_bin())
        .args(["check", "--only", "tests", "--write-baseline"])
        .arg(&baseline)
        .arg(&py_fixture)
        .output()
        .expect("write baseline");
    assert_eq!(write_out.status.code(), Some(0));
    assert!(baseline.is_file());

    let check_out = Command::new(slopsquat_bin())
        .args(["check", "--only", "tests", "--format", "json", "--baseline"])
        .arg(&baseline)
        .arg(&py_fixture)
        .output()
        .expect("check with baseline");
    assert_eq!(check_out.status.code(), Some(0));
    let remaining: Vec<serde_json::Value> =
        serde_json::from_slice(&check_out.stdout).expect("valid json");
    assert!(remaining.is_empty());
}

#[test]
fn cli_respects_custom_config_and_staged_git_diff() {
    let tmp = TempDir::new().expect("tempdir");
    assert!(Command::new("git")
        .args(["init", "-q"])
        .current_dir(tmp.path())
        .status()
        .expect("git init")
        .success());

    let cfg_path = tmp.path().join("slopsquat.toml");
    std::fs::write(
        &cfg_path,
        "[tests]\nenabled = true\nrules = [\"EMPTY_TEST_BODY\"]\n",
    )
    .unwrap();

    let test_file = tmp.path().join("sample.test.ts");
    std::fs::write(
        &test_file,
        "test('empty', () => {});\ntest('taut', () => { assert.strictEqual(1, 1); });\n",
    )
    .unwrap();

    assert!(Command::new("git")
        .args(["add", "sample.test.ts"])
        .current_dir(tmp.path())
        .status()
        .expect("git add")
        .success());

    let out = Command::new(slopsquat_bin())
        .args([
            "check", "--staged", "--only", "tests", "--format", "json", "--config",
        ])
        .arg(&cfg_path)
        .current_dir(tmp.path())
        .output()
        .expect("run slopsquat staged");
    assert_eq!(out.status.code(), Some(1));
    let findings: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).expect("valid json");
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["rule"], "EMPTY_TEST_BODY");
}

#[test]
fn cli_missing_file_returns_exit_code_2() {
    let out = Command::new(slopsquat_bin())
        .args([
            "check",
            "--only",
            "tests",
            "/nonexistent/does_not_exist_test.rs",
        ])
        .output()
        .expect("run slopsquat");
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn cli_sarif_schema_and_crlf_self_mocking_rule() {
    let tmp = TempDir::new().expect("tempdir");
    let test_file = tmp.path().join("auth.test.ts");
    let crlf_src = "import { login } from './auth';\r\nvi.mock('./auth');\r\ntest('logs in', () => {\r\n  expect(login('a')).toBeTruthy();\r\n});\r\n";
    std::fs::write(&test_file, crlf_src).unwrap();

    let out = Command::new(slopsquat_bin())
        .args(["check", "--only", "tests", "--format", "sarif"])
        .arg(&test_file)
        .output()
        .expect("run slopsquat sarif on crlf");
    assert_eq!(out.status.code(), Some(1));

    let sarif: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid sarif json");
    assert_eq!(sarif["version"], "2.1.0");
    let runs = sarif["runs"].as_array().expect("runs array");
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0]["tool"]["driver"]["name"], "slopsquat");
    let results = runs[0]["results"].as_array().expect("results array");
    assert!(
        results.iter().any(|r| r["ruleId"] == "SELF_MOCKING_TEST"),
        "expected SELF_MOCKING_TEST in SARIF results: {results:?}"
    );
}

#[test]
fn cli_offline_mode_uses_local_cache_without_network() {
    let tmp = TempDir::new().expect("tempdir");
    let pkg_json = tmp.path().join("package.json");
    std::fs::write(
        &pkg_json,
        "{\n  \"dependencies\": {\n    \"hallucinated-ai-pkg\": \"^1.0.0\"\n  }\n}\n",
    )
    .unwrap();

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let cache_path = tmp.path().join("cache.json");
    let cache_json = serde_json::json!({
        "entries": {
            "npm:hallucinated-ai-pkg": {
                "exists": false,
                "created_at_epoch": null,
                "cached_at_epoch": now
            }
        }
    });
    std::fs::write(&cache_path, cache_json.to_string()).unwrap();

    let out = Command::new(slopsquat_bin())
        .args([
            "check",
            "--only",
            "deps",
            "--offline",
            "--format",
            "json",
            "--cache",
        ])
        .arg(&cache_path)
        .arg(&pkg_json)
        .output()
        .expect("run slopsquat offline");
    assert_eq!(out.status.code(), Some(1));
    let findings: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).expect("valid json");
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["rule"], "NONEXISTENT");
}
