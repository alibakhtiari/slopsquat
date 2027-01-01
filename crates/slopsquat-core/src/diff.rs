use crate::error::{Result, SlopsquatError};
use std::path::{Path, PathBuf};
use tokio::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedLine {
    pub file: PathBuf,
    pub line: usize,
    pub content: String,
}

pub fn parse_unified_diff(diff: &str) -> Vec<AddedLine> {
    let mut results = Vec::new();
    let mut current_file: Option<PathBuf> = None;
    let mut current_line: usize = 0;

    for raw_line in diff.lines() {
        if raw_line.starts_with("diff --git ") {
            current_file = None;
            current_line = 0;
            continue;
        }
        if let Some(path) = parse_diff_target_path(raw_line) {
            current_file = Some(path);
            continue;
        }
        if raw_line.starts_with("+++ /dev/null") {
            current_file = None;
            continue;
        }
        if raw_line.starts_with("--- ") {
            continue;
        }
        if let Some(hunk) = raw_line.strip_prefix("@@ ") {
            if let Some(new_start) = parse_hunk_new_start(hunk) {
                current_line = new_start;
            }
            continue;
        }
        if raw_line.starts_with('+') && !raw_line.starts_with("+++") {
            if let Some(file) = &current_file {
                results.push(AddedLine {
                    file: file.clone(),
                    line: current_line,
                    content: raw_line[1..].to_string(),
                });
            }
            current_line = current_line.saturating_add(1);
        } else if !raw_line.starts_with('-')
            && !raw_line.starts_with('\\')
            && current_file.is_some()
        {
            current_line = current_line.saturating_add(1);
        }
    }

    results
}

fn parse_diff_target_path(raw_line: &str) -> Option<PathBuf> {
    let rest = raw_line.strip_prefix("+++ ")?.trim();
    if rest == "/dev/null" {
        return None;
    }
    let unquoted = if rest.starts_with('"') && rest.ends_with('"') && rest.len() >= 2 {
        &rest[1..rest.len() - 1]
    } else {
        rest
    };
    let clean = unquoted.strip_prefix("b/").unwrap_or(unquoted);
    if clean.is_empty() {
        None
    } else {
        Some(PathBuf::from(clean))
    }
}

fn parse_hunk_new_start(hunk: &str) -> Option<usize> {
    let plus_part = hunk.split_whitespace().find(|tok| tok.starts_with('+'))?;
    let start_str = plus_part.trim_start_matches('+').split(',').next()?;
    start_str.parse::<usize>().ok()
}

pub async fn read_git_diff(repo_dir: &Path, range: Option<&str>, staged: bool) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo_dir).arg("diff").arg("--unified=0");
    if staged {
        cmd.arg("--cached");
    } else if let Some(r) = range {
        cmd.arg(r);
    }

    let output = cmd
        .output()
        .await
        .map_err(|e| SlopsquatError::Git(e.to_string()))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(SlopsquatError::Git(stderr));
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_added_lines_and_line_numbers() {
        let sample = "\
diff --git a/requirements.txt b/requirements.txt
--- a/requirements.txt
+++ b/requirements.txt
@@ -1,0 +1,2 @@
+requests==2.32.0
+nonexistent-ai-helper>=1.0
";
        let added = parse_unified_diff(sample);
        assert_eq!(added.len(), 2);
        assert_eq!(added[0].file, PathBuf::from("requirements.txt"));
        assert_eq!(added[0].line, 1);
        assert_eq!(added[1].line, 2);
        assert_eq!(added[1].content, "nonexistent-ai-helper>=1.0");
    }

    #[test]
    fn resets_file_on_binary_header_and_handles_quoted_paths() {
        let sample = "\
diff --git a/logo.png b/logo.png
Binary files a/logo.png and b/logo.png differ
diff --git \"a/dir with spaces/app.ts\" \"b/dir with spaces/app.ts\"
--- \"a/dir with spaces/app.ts\"
+++ \"b/dir with spaces/app.ts\"
@@ -0,0 +5,1 @@
+import x from 'foo';
";
        let added = parse_unified_diff(sample);
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].file, PathBuf::from("dir with spaces/app.ts"));
        assert_eq!(added[0].line, 5);
    }
}
