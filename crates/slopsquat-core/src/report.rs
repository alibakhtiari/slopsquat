use crate::error::Result;
use crate::types::{Finding, OutputFormat, Severity};
use serde_json::json;

pub fn render_findings(findings: &[Finding], format: OutputFormat) -> Result<String> {
    match format {
        OutputFormat::Terminal => Ok(render_terminal(findings)),
        OutputFormat::Json => Ok(serde_json::to_string_pretty(findings)?),
        OutputFormat::Github => Ok(render_github(findings)),
        OutputFormat::Sarif => render_sarif(findings),
    }
}

fn render_terminal(findings: &[Finding]) -> String {
    if findings.is_empty() {
        return "slopsquat: no issues found.".to_string();
    }
    let mut lines = Vec::with_capacity(findings.len() * 2);
    for f in findings {
        lines.push(format!(
            "[{}] {}:{}: {} — {}",
            f.severity,
            f.file.display(),
            f.line,
            f.rule,
            f.message
        ));
        if let Some(hint) = &f.suggestion {
            lines.push(format!("  hint: {hint}"));
        }
    }
    lines.join("\n")
}

fn escape_github_data(s: &str) -> String {
    s.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn escape_github_property(s: &str) -> String {
    escape_github_data(s)
        .replace(':', "%3A")
        .replace(',', "%2C")
}

fn render_github(findings: &[Finding]) -> String {
    let mut lines = Vec::with_capacity(findings.len());
    for f in findings {
        let level = match f.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        lines.push(format!(
            "::{level} file={},line={},title={}::{}",
            escape_github_property(&f.file.to_string_lossy()),
            f.line,
            f.rule,
            escape_github_data(&f.message)
        ));
    }
    lines.join("\n")
}

fn render_sarif(findings: &[Finding]) -> Result<String> {
    let results: Vec<_> = findings
        .iter()
        .map(|f| {
            let level = match f.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
            };
            json!({
                "ruleId": f.rule.as_str(),
                "level": level,
                "message": { "text": f.message },
                "locations": [{
                    "physicalLocation": {
                        "artifactLocation": { "uri": f.file.to_string_lossy() },
                        "region": { "startLine": f.line.max(1) }
                    }
                }]
            })
        })
        .collect();

    let rules = json!([
        {"id": "NONEXISTENT", "shortDescription": {"text": "Package does not exist on target registry"}},
        {"id": "FRESH_PACKAGE", "shortDescription": {"text": "Package was published more recently than fresh_days_threshold"}},
        {"id": "TYPOSQUAT_RISK", "shortDescription": {"text": "Package name is 1 edit away from a popular package"}},
        {"id": "ASSERTIONLESS_TEST", "shortDescription": {"text": "Test body contains no assertions"}},
        {"id": "TAUTOLOGICAL_ASSERT", "shortDescription": {"text": "Assertion always evaluates to true"}},
        {"id": "EMPTY_TEST_BODY", "shortDescription": {"text": "Test body contains no executable statements"}},
        {"id": "SELF_MOCKING_TEST", "shortDescription": {"text": "Test mocks its own module under test"}}
    ]);

    let doc = json!({
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "slopsquat",
                    "version": env!("CARGO_PKG_VERSION"),
                    "informationUri": "https://github.com/alibakhtiari/slopsquat",
                    "rules": rules
                }
            },
            "results": results
        }]
    });

    Ok(serde_json::to_string_pretty(&doc)?)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::types::RuleId;
    use std::path::PathBuf;

    #[test]
    fn emits_valid_sarif_json() {
        let findings = vec![Finding {
            rule: RuleId::Nonexistent,
            severity: Severity::Error,
            file: PathBuf::from("requirements.txt"),
            line: 3,
            message: "missing package".into(),
            suggestion: None,
        }];
        let rendered = render_findings(&findings, OutputFormat::Sarif).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(parsed["version"], "2.1.0");
        assert_eq!(parsed["runs"][0]["results"][0]["ruleId"], "NONEXISTENT");
        assert_eq!(
            parsed["runs"][0]["tool"]["driver"]["rules"]
                .as_array()
                .unwrap()
                .len(),
            7
        );
    }

    #[test]
    fn escapes_github_annotation_newlines_and_percents() {
        let findings = vec![Finding {
            rule: RuleId::TautologicalAssert,
            severity: Severity::Warning,
            file: PathBuf::from("tests/a.test.ts"),
            line: 4,
            message: "100% fake\nsecond line".into(),
            suggestion: None,
        }];
        let rendered = render_findings(&findings, OutputFormat::Github).unwrap();
        assert_eq!(
            rendered,
            "::warning file=tests/a.test.ts,line=4,title=TAUTOLOGICAL_ASSERT::100%25 fake%0Asecond line"
        );

        let win_finding = vec![Finding {
            rule: RuleId::Nonexistent,
            severity: Severity::Error,
            file: PathBuf::from("C:/src/a,b.ts"),
            line: 1,
            message: "bad".into(),
            suggestion: None,
        }];
        let rendered_win = render_findings(&win_finding, OutputFormat::Github).unwrap();
        assert_eq!(
            rendered_win,
            "::error file=C%3A/src/a%2Cb.ts,line=1,title=NONEXISTENT::bad"
        );
    }
}
