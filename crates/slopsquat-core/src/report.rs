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
    let mut out = String::new();
    for f in findings {
        out.push_str(&format!(
            "[{}] {}:{}: {} — {}\n",
            f.severity,
            f.file.display(),
            f.line,
            f.rule,
            f.message
        ));
        if let Some(hint) = &f.suggestion {
            out.push_str(&format!("  hint: {hint}\n"));
        }
    }
    out
}

fn render_github(findings: &[Finding]) -> String {
    let mut out = String::new();
    for f in findings {
        let level = match f.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        out.push_str(&format!(
            "::{level} file={},line={},title={}::{}\n",
            f.file.display(),
            f.line,
            f.rule,
            f.message
        ));
    }
    out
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

    let doc = json!({
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "slopsquat",
                    "version": env!("CARGO_PKG_VERSION")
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
    }
}
