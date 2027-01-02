use crate::config::Config;
use crate::types::{Finding, RuleId, Severity};
use std::path::Path;
use tree_sitter::{Node, Parser};

const JS_ASSERT_CALLEES: &[&str] = &[
    "expect",
    "assert",
    "assertEquals",
    "assertStrictEquals",
    "assertThrows",
    "assertRejects",
    "should",
];

const PY_ASSERT_PREFIXES: &[&str] = &["assert", "pytest.raises", "pytest.warns", "self.assert"];

const RUST_ASSERT_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "assert_matches",
];

pub fn check_test_file(path: &Path, source: &str, config: &Config) -> Vec<Finding> {
    if !config.tests.enabled || !is_test_file(path) {
        return Vec::new();
    }

    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let lang = match ext {
        "ts" => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        "tsx" => tree_sitter_typescript::LANGUAGE_TSX.into(),
        "js" | "jsx" | "mjs" | "cjs" => tree_sitter_javascript::LANGUAGE.into(),
        "py" => tree_sitter_python::LANGUAGE.into(),
        "rs" => tree_sitter_rust::LANGUAGE.into(),
        _ => return Vec::new(),
    };

    let mut parser = Parser::new();
    if parser.set_language(&lang).is_err() {
        return Vec::new();
    }
    let Some(tree) = parser.parse(source, None) else {
        return Vec::new();
    };

    let lines: Vec<&str> = source.lines().collect();
    let mut findings = Vec::new();

    match ext {
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => {
            walk_js_tests(
                tree.root_node(),
                source.as_bytes(),
                &lines,
                path,
                config,
                &mut findings,
            );
        }
        "py" => {
            walk_py_tests(
                tree.root_node(),
                source.as_bytes(),
                &lines,
                path,
                config,
                &mut findings,
            );
        }
        "rs" => {
            walk_rust_tests(
                tree.root_node(),
                source.as_bytes(),
                &lines,
                path,
                config,
                &mut findings,
            );
        }
        _ => {}
    }

    findings
}

fn rule_enabled(config: &Config, rule: RuleId) -> bool {
    config.tests.rules.iter().any(|r| r == rule.as_str())
}

fn is_ignored_line(lines: &[&str], line_1_based: usize, rule: RuleId) -> bool {
    let idx = line_1_based.saturating_sub(1);
    let check =
        |l: &str| l.contains("slopsquat-ignore") && (!l.contains(':') || l.contains(rule.as_str()));
    if lines.get(idx).is_some_and(|l| check(l)) {
        return true;
    }
    idx > 0 && lines.get(idx - 1).is_some_and(|l| check(l))
}

fn walk_js_tests(
    node: Node<'_>,
    src: &[u8],
    lines: &[&str],
    path: &Path,
    config: &Config,
    findings: &mut Vec<Finding>,
) {
    if node.kind() == "call_expression" {
        let callee = node
            .child_by_field_name("function")
            .and_then(|f| f.utf8_text(src).ok())
            .unwrap_or("");
        if matches!(callee, "vi.mock" | "jest.mock" | "mock.module") {
            check_js_self_mock(node, src, lines, path, config, findings);
        } else if matches!(
            callee,
            "test" | "it" | "test.only" | "it.only" | "test.concurrent" | "it.concurrent"
        ) {
            if let Some(args) = node.child_by_field_name("arguments") {
                let mut cursor = args.walk();
                for arg in args.named_children(&mut cursor) {
                    if matches!(arg.kind(), "arrow_function" | "function_expression") {
                        if let Some(body) = arg.child_by_field_name("body") {
                            analyze_js_test_body(node, body, src, lines, path, config, findings);
                        }
                    }
                }
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_js_tests(child, src, lines, path, config, findings);
    }
}

fn analyze_js_test_body(
    test_node: Node<'_>,
    body: Node<'_>,
    src: &[u8],
    lines: &[&str],
    path: &Path,
    config: &Config,
    findings: &mut Vec<Finding>,
) {
    let start_line = test_node.start_position().row + 1;
    let stmt_count = count_meaningful_children(body, &["comment"]);

    if body.kind() == "statement_block" && stmt_count == 0 {
        if rule_enabled(config, RuleId::EmptyTestBody)
            && !is_ignored_line(lines, start_line, RuleId::EmptyTestBody)
        {
            findings.push(Finding {
                rule: RuleId::EmptyTestBody,
                severity: Severity::Warning,
                file: path.to_path_buf(),
                line: start_line,
                message: "Empty test body with no statements.".into(),
                suggestion: Some(
                    "Implement test assertions or remove the placeholder test.".into(),
                ),
            });
        }
        return;
    }

    let mut has_assertion = false;
    inspect_js_assertions(body, src, lines, path, config, &mut has_assertion, findings);

    if !has_assertion
        && rule_enabled(config, RuleId::AssertionlessTest)
        && !is_ignored_line(lines, start_line, RuleId::AssertionlessTest)
    {
        findings.push(Finding {
            rule: RuleId::AssertionlessTest,
            severity: Severity::Warning,
            file: path.to_path_buf(),
            line: start_line,
            message: "Test body contains no assertions.".into(),
            suggestion: Some(
                "Add an `expect(...)` / `assert(...)` check or annotate with `// slopsquat-ignore: ASSERTIONLESS_TEST`."
                    .into(),
            ),
        });
    }
}

fn inspect_js_assertions(
    node: Node<'_>,
    src: &[u8],
    lines: &[&str],
    path: &Path,
    config: &Config,
    has_assertion: &mut bool,
    findings: &mut Vec<Finding>,
) {
    if node.kind() == "call_expression" {
        if let Ok(full_text) = node.utf8_text(src) {
            let trimmed = full_text.trim();
            if JS_ASSERT_CALLEES.iter().any(|c| {
                trimmed
                    .strip_prefix(c)
                    .is_some_and(|rest| rest.starts_with('(') || rest.starts_with('.'))
            }) {
                *has_assertion = true;
            }
            if is_js_tautology(trimmed) {
                let line_num = node.start_position().row + 1;
                if rule_enabled(config, RuleId::TautologicalAssert)
                    && !is_ignored_line(lines, line_num, RuleId::TautologicalAssert)
                {
                    findings.push(Finding {
                        rule: RuleId::TautologicalAssert,
                        severity: Severity::Warning,
                        file: path.to_path_buf(),
                        line: line_num,
                        message: format!("Tautological assertion detected: `{trimmed}`"),
                        suggestion: Some(
                            "Assert against real behavior under test instead of constant equality."
                                .into(),
                        ),
                    });
                }
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        inspect_js_assertions(child, src, lines, path, config, has_assertion, findings);
    }
}

fn is_js_tautology(expr: &str) -> bool {
    let compact: String = expr.chars().filter(|c| !c.is_whitespace()).collect();
    if matches!(
        compact.as_str(),
        "expect(true).toBeTruthy()"
            | "expect(false).toBeFalsy()"
            | "assert(true)"
            | "assert.ok(true)"
    ) {
        return true;
    }
    if let Some(rest) = compact.strip_prefix("expect(") {
        if let Some((lhs, matcher_rest)) = rest.split_once(").") {
            for matcher in ["toBe(", "toEqual(", "toStrictEqual("] {
                if let Some(rhs_rest) = matcher_rest.strip_prefix(matcher) {
                    if let Some(rhs) = rhs_rest.strip_suffix(')') {
                        if !lhs.is_empty() && lhs == rhs {
                            return true;
                        }
                    }
                }
            }
        }
    }
    for prefix in [
        "assert.equal(",
        "assert.strictEqual(",
        "assert.deepEqual(",
        "assert.deepStrictEqual(",
    ] {
        if let Some(inner) = compact
            .strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(')'))
        {
            let args = split_top_level_commas(inner);
            if args.len() >= 2 && !args[0].is_empty() && args[0] == args[1] {
                return true;
            }
        }
    }
    false
}

fn walk_py_tests(
    node: Node<'_>,
    src: &[u8],
    lines: &[&str],
    path: &Path,
    config: &Config,
    findings: &mut Vec<Finding>,
) {
    if node.kind() == "call" {
        check_py_self_mock(node, src, lines, path, config, findings);
    }
    if node.kind() == "function_definition" {
        let name = node
            .child_by_field_name("name")
            .and_then(|n| n.utf8_text(src).ok())
            .unwrap_or("");
        if name.starts_with("test_") {
            if let Some(body) = node.child_by_field_name("body") {
                analyze_py_test_body(node, body, src, lines, path, config, findings);
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_py_tests(child, src, lines, path, config, findings);
    }
}

fn analyze_py_test_body(
    fn_node: Node<'_>,
    body: Node<'_>,
    src: &[u8],
    lines: &[&str],
    path: &Path,
    config: &Config,
    findings: &mut Vec<Finding>,
) {
    let start_line = fn_node.start_position().row + 1;
    let meaningful: Vec<Node<'_>> = {
        let mut cursor = body.walk();
        body.named_children(&mut cursor)
            .filter(|c| c.kind() != "comment")
            .collect()
    };

    let only_pass_or_ellipsis = meaningful.is_empty()
        || meaningful.iter().all(|c| {
            c.kind() == "pass_statement"
                || (c.kind() == "expression_statement"
                    && c.utf8_text(src)
                        .ok()
                        .is_some_and(|t| t.trim() == "..." || t.trim().starts_with("\"\"\"")))
        });

    if only_pass_or_ellipsis {
        if rule_enabled(config, RuleId::EmptyTestBody)
            && !is_ignored_line(lines, start_line, RuleId::EmptyTestBody)
        {
            findings.push(Finding {
                rule: RuleId::EmptyTestBody,
                severity: Severity::Warning,
                file: path.to_path_buf(),
                line: start_line,
                message: "Empty Python test body (`pass` or placeholder only).".into(),
                suggestion: Some(
                    "Implement test assertions or remove the placeholder test.".into(),
                ),
            });
        }
        return;
    }

    let mut has_assertion = false;
    inspect_py_assertions(body, src, lines, path, config, &mut has_assertion, findings);

    if !has_assertion
        && rule_enabled(config, RuleId::AssertionlessTest)
        && !is_ignored_line(lines, start_line, RuleId::AssertionlessTest)
    {
        findings.push(Finding {
            rule: RuleId::AssertionlessTest,
            severity: Severity::Warning,
            file: path.to_path_buf(),
            line: start_line,
            message: "Python test contains no `assert` or `pytest.raises` checks.".into(),
            suggestion: Some(
                "Add an assertion or `# slopsquat-ignore: ASSERTIONLESS_TEST`.".into(),
            ),
        });
    }
}

fn inspect_py_assertions(
    node: Node<'_>,
    src: &[u8],
    lines: &[&str],
    path: &Path,
    config: &Config,
    has_assertion: &mut bool,
    findings: &mut Vec<Finding>,
) {
    if node.kind() == "assert_statement" {
        *has_assertion = true;
        if let Ok(text) = node.utf8_text(src) {
            let trimmed = text.trim();
            if is_py_tautology(trimmed) {
                let line_num = node.start_position().row + 1;
                if rule_enabled(config, RuleId::TautologicalAssert)
                    && !is_ignored_line(lines, line_num, RuleId::TautologicalAssert)
                {
                    findings.push(Finding {
                        rule: RuleId::TautologicalAssert,
                        severity: Severity::Warning,
                        file: path.to_path_buf(),
                        line: line_num,
                        message: format!("Tautological Python assertion: `{trimmed}`"),
                        suggestion: Some("Assert against actual computed output.".into()),
                    });
                }
            }
        }
    } else if node.kind() == "call" {
        if let Ok(text) = node.utf8_text(src) {
            let trimmed = text.trim();
            if PY_ASSERT_PREFIXES.iter().any(|p| {
                trimmed.strip_prefix(p).is_some_and(|rest| {
                    if *p == "self.assert" {
                        rest.starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
                    } else {
                        rest.starts_with('(') || rest.starts_with('.')
                    }
                })
            }) {
                *has_assertion = true;
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        inspect_py_assertions(child, src, lines, path, config, has_assertion, findings);
    }
}

fn is_py_tautology(stmt: &str) -> bool {
    let body = stmt.strip_prefix("assert").unwrap_or("").trim();
    // Strip optional trailing `, "failure message"` outside parentheses
    let expr = split_top_level_commas(body)
        .into_iter()
        .next()
        .unwrap_or(body)
        .trim();
    if expr == "True" || expr == "1" {
        return true;
    }
    if let Some((lhs, rhs)) = expr.split_once("==") {
        let l = lhs.trim();
        let r = rhs.trim();
        if !l.is_empty() && l == r {
            return true;
        }
    }
    false
}

fn walk_rust_tests(
    node: Node<'_>,
    src: &[u8],
    lines: &[&str],
    path: &Path,
    config: &Config,
    findings: &mut Vec<Finding>,
) {
    let mut cursor = node.walk();
    let mut has_test_attr = false;
    let mut has_should_panic = false;

    for child in node.children(&mut cursor) {
        if child.kind() == "attribute_item" {
            if let Ok(attr) = child.utf8_text(src) {
                if attr.contains("test") {
                    has_test_attr = true;
                }
                if attr.contains("should_panic") {
                    has_should_panic = true;
                }
            }
            continue;
        }

        if child.kind() == "function_item" && has_test_attr {
            if let Some(body) = child.child_by_field_name("body") {
                analyze_rust_test_body(
                    child,
                    body,
                    has_should_panic,
                    src,
                    lines,
                    path,
                    config,
                    findings,
                );
            }
            has_test_attr = false;
            has_should_panic = false;
        } else if child.kind() != "line_comment" && child.kind() != "block_comment" {
            has_test_attr = false;
            has_should_panic = false;
        }

        walk_rust_tests(child, src, lines, path, config, findings);
    }
}

#[allow(clippy::too_many_arguments)]
fn analyze_rust_test_body(
    fn_node: Node<'_>,
    body: Node<'_>,
    has_should_panic: bool,
    src: &[u8],
    lines: &[&str],
    path: &Path,
    config: &Config,
    findings: &mut Vec<Finding>,
) {
    let start_line = fn_node.start_position().row + 1;
    let stmt_count = count_meaningful_children(body, &["line_comment", "block_comment"]);

    if stmt_count == 0 {
        if rule_enabled(config, RuleId::EmptyTestBody)
            && !is_ignored_line(lines, start_line, RuleId::EmptyTestBody)
        {
            findings.push(Finding {
                rule: RuleId::EmptyTestBody,
                severity: Severity::Warning,
                file: path.to_path_buf(),
                line: start_line,
                message: "Empty Rust `#[test]` body.".into(),
                suggestion: Some("Add assertions or remove the empty test.".into()),
            });
        }
        return;
    }

    let mut has_assertion = has_should_panic;
    inspect_rust_assertions(body, src, lines, path, config, &mut has_assertion, findings);

    if !has_assertion
        && rule_enabled(config, RuleId::AssertionlessTest)
        && !is_ignored_line(lines, start_line, RuleId::AssertionlessTest)
    {
        findings.push(Finding {
            rule: RuleId::AssertionlessTest,
            severity: Severity::Warning,
            file: path.to_path_buf(),
            line: start_line,
            message: "Rust `#[test]` contains no `assert*!` macros or `#[should_panic]`.".into(),
            suggestion: Some(
                "Add an `assert*!` check or `// slopsquat-ignore: ASSERTIONLESS_TEST`.".into(),
            ),
        });
    }
}

fn inspect_rust_assertions(
    node: Node<'_>,
    src: &[u8],
    lines: &[&str],
    path: &Path,
    config: &Config,
    has_assertion: &mut bool,
    findings: &mut Vec<Finding>,
) {
    if node.kind() == "macro_invocation" {
        let macro_name = node
            .child_by_field_name("macro")
            .and_then(|m| m.utf8_text(src).ok())
            .unwrap_or("");
        if RUST_ASSERT_MACROS.contains(&macro_name) {
            *has_assertion = true;
            if let Ok(full_text) = node.utf8_text(src) {
                let trimmed = full_text.trim();
                if is_rust_tautology(macro_name, trimmed) {
                    let line_num = node.start_position().row + 1;
                    if rule_enabled(config, RuleId::TautologicalAssert)
                        && !is_ignored_line(lines, line_num, RuleId::TautologicalAssert)
                    {
                        findings.push(Finding {
                            rule: RuleId::TautologicalAssert,
                            severity: Severity::Warning,
                            file: path.to_path_buf(),
                            line: line_num,
                            message: format!("Tautological Rust assertion: `{trimmed}`"),
                            suggestion: Some("Assert against computed behavior under test.".into()),
                        });
                    }
                }
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        inspect_rust_assertions(child, src, lines, path, config, has_assertion, findings);
    }
}

fn is_rust_tautology(macro_name: &str, full_text: &str) -> bool {
    let compact: String = full_text.chars().filter(|c| !c.is_whitespace()).collect();
    if matches!(macro_name, "assert" | "debug_assert") {
        let prefix = format!("{macro_name}!(");
        if let Some(inner) = compact
            .strip_prefix(&prefix)
            .and_then(|s| s.strip_suffix(')'))
        {
            let first = split_top_level_commas(inner)
                .into_iter()
                .next()
                .unwrap_or("");
            if first == "true" {
                return true;
            }
        }
    }
    if matches!(macro_name, "assert_eq" | "debug_assert_eq") {
        let prefix = format!("{macro_name}!(");
        if let Some(inner) = compact
            .strip_prefix(&prefix)
            .and_then(|s| s.strip_suffix(')'))
        {
            let args = split_top_level_commas(inner);
            if args.len() >= 2 && !args[0].is_empty() && args[0] == args[1] {
                return true;
            }
        }
    }
    false
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    let mut start = 0;

    for (i, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double || in_single => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '(' | '[' | '{' if !in_double && !in_single => depth += 1,
            ')' | ']' | '}' if !in_double && !in_single => depth -= 1,
            ',' if depth == 0 && !in_double && !in_single => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

fn count_meaningful_children(node: Node<'_>, ignored_kinds: &[&str]) -> usize {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|c| !ignored_kinds.contains(&c.kind()))
        .count()
}

fn test_subject_stem(path: &Path) -> Option<String> {
    let file_name = path.file_name().and_then(|n| n.to_str())?;
    let stem = file_name.split('.').next().unwrap_or(file_name).trim();
    let cleaned = stem
        .strip_prefix("test_")
        .or_else(|| stem.strip_suffix("_test"))
        .unwrap_or(stem)
        .trim();
    if cleaned.len() >= 2 && !matches!(cleaned, "index" | "main" | "mod" | "lib" | "test" | "spec")
    {
        Some(cleaned.to_ascii_lowercase())
    } else {
        None
    }
}

fn check_js_self_mock(
    node: Node<'_>,
    src: &[u8],
    lines: &[&str],
    path: &Path,
    config: &Config,
    findings: &mut Vec<Finding>,
) {
    if !rule_enabled(config, RuleId::SelfMockingTest) {
        return;
    }
    let Some(subject) = test_subject_stem(path) else {
        return;
    };
    let Some(args) = node.child_by_field_name("arguments") else {
        return;
    };
    let mut cursor = args.walk();
    let Some(first_arg) = args.named_children(&mut cursor).next() else {
        return;
    };
    if first_arg.kind() != "string" {
        return;
    }
    let Ok(raw) = first_arg.utf8_text(src) else {
        return;
    };
    let target = raw.trim().trim_matches(['\'', '"', '`']);
    let target_stem = target
        .rsplit('/')
        .next()
        .unwrap_or(target)
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if target_stem == subject {
        let line_num = node.start_position().row + 1;
        if !is_ignored_line(lines, line_num, RuleId::SelfMockingTest) {
            findings.push(Finding {
                rule: RuleId::SelfMockingTest,
                severity: Severity::Warning,
                file: path.to_path_buf(),
                line: line_num,
                message: format!("Test mocks its own unit under test (`{target}`)."),
                suggestion: Some(
                    "Mock external I/O boundaries instead of the module under test, or annotate with `// slopsquat-ignore: SELF_MOCKING_TEST`.".into(),
                ),
            });
        }
    }
}

fn check_py_self_mock(
    node: Node<'_>,
    src: &[u8],
    lines: &[&str],
    path: &Path,
    config: &Config,
    findings: &mut Vec<Finding>,
) {
    if !rule_enabled(config, RuleId::SelfMockingTest) {
        return;
    }
    let Some(subject) = test_subject_stem(path) else {
        return;
    };
    let callee = node
        .child_by_field_name("function")
        .and_then(|f| f.utf8_text(src).ok())
        .unwrap_or("");
    if !matches!(
        callee,
        "patch" | "mock.patch" | "unittest.mock.patch" | "monkeypatch.setattr"
    ) {
        return;
    }
    let Some(args) = node.child_by_field_name("arguments") else {
        return;
    };
    let mut cursor = args.walk();
    let Some(first_arg) = args.named_children(&mut cursor).next() else {
        return;
    };
    if first_arg.kind() != "string" {
        return;
    }
    let Ok(raw) = first_arg.utf8_text(src) else {
        return;
    };
    let target = raw.trim().trim_matches(['\'', '"']);
    let target_first = target.split('.').next().unwrap_or("").to_ascii_lowercase();
    let target_last = target.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    if target_first == subject || target_last == subject {
        let line_num = node.start_position().row + 1;
        if !is_ignored_line(lines, line_num, RuleId::SelfMockingTest) {
            findings.push(Finding {
                rule: RuleId::SelfMockingTest,
                severity: Severity::Warning,
                file: path.to_path_buf(),
                line: line_num,
                message: format!("Python test patches its own unit under test (`{target}`)."),
                suggestion: Some(
                    "Patch external dependencies instead of the module under test, or add `# slopsquat-ignore: SELF_MOCKING_TEST`.".into(),
                ),
            });
        }
    }
}

fn is_test_file(path: &Path) -> bool {
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if file_name.contains(".test.")
        || file_name.contains(".spec.")
        || file_name.starts_with("test_")
        || file_name.ends_with("_test.rs")
        || file_name.ends_with("_test.py")
    {
        return true;
    }
    path.components().any(|c| {
        let s = c.as_os_str();
        s == "tests" || s == "__tests__"
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn detects_ts_empty_assertionless_and_tautological_tests() {
        let src = "\
test('empty', () => {});
test('no assert', () => {
  const x = 1 + 1;
});
test('tautology', () => {
  expect(true).toBe(true);
  expect(true).toBeTruthy();
  assert.strictEqual(foo, foo);
  expect(1).toBe(1); // slopsquat-ignore: TAUTOLOGICAL_ASSERT
});
";
        let findings = check_test_file(&PathBuf::from("src/app.test.ts"), src, &Config::default());
        assert_eq!(findings.len(), 5);
        assert_eq!(findings[0].rule, RuleId::EmptyTestBody);
        assert_eq!(findings[1].rule, RuleId::AssertionlessTest);
        assert_eq!(findings[2].rule, RuleId::TautologicalAssert);
        assert_eq!(findings[3].rule, RuleId::TautologicalAssert);
        assert_eq!(findings[4].rule, RuleId::TautologicalAssert);
    }

    #[test]
    fn detects_python_hollow_tests() {
        let src = "\
def test_empty():
    pass

def test_no_assert():
    value = 42

def test_tautology():
    assert True, \"always passes\"
    assert 1 == 1, \"still tautological\"
";
        let findings = check_test_file(&PathBuf::from("test_sample.py"), src, &Config::default());
        assert_eq!(findings.len(), 4);
        assert_eq!(findings[0].rule, RuleId::EmptyTestBody);
        assert_eq!(findings[1].rule, RuleId::AssertionlessTest);
        assert_eq!(findings[2].rule, RuleId::TautologicalAssert);
        assert_eq!(findings[3].rule, RuleId::TautologicalAssert);
    }

    #[test]
    fn detects_rust_hollow_tests_and_allows_should_panic() {
        let src = "\
#[test]
fn empty_test() {}

#[test]
fn no_assert_test() {
    let x = 2 + 2;
}

#[test]
#[should_panic]
fn panics_as_expected() {
    panic!(\"boom\");
}

#[test]
fn tautology_test() {
    assert_eq!(1, 1, \"with message\");
}
";
        let findings = check_test_file(&PathBuf::from("src/foo_test.rs"), src, &Config::default());
        assert_eq!(findings.len(), 3);
        assert_eq!(findings[0].rule, RuleId::EmptyTestBody);
        assert_eq!(findings[1].rule, RuleId::AssertionlessTest);
        assert_eq!(findings[2].rule, RuleId::TautologicalAssert);
    }

    #[test]
    fn detects_self_mocking_js_and_python_tests() {
        let ts_src = "
vi.mock('./billing');
test('charges', () => {
  expect(charge()).toBe(100);
});
";
        let ts_findings = check_test_file(
            &PathBuf::from("src/billing.test.ts"),
            ts_src,
            &Config::default(),
        );
        assert_eq!(ts_findings.len(), 1);
        assert_eq!(ts_findings[0].rule, RuleId::SelfMockingTest);

        let py_src = "
from unittest.mock import patch
@patch('billing.charge')
def test_charge():
    assert billing.charge() == 100
";
        let py_findings = check_test_file(
            &PathBuf::from("tests/test_billing.py"),
            py_src,
            &Config::default(),
        );
        assert_eq!(py_findings.len(), 1);
        assert_eq!(py_findings[0].rule, RuleId::SelfMockingTest);
    }

    #[test]
    fn avoids_assertion_prefix_false_negatives_and_flags_debug_assert_tautology() {
        let ts_src = "test('misleading helper', () => { expectedValue(); shouldSkip(); });";
        let ts_findings =
            check_test_file(&PathBuf::from("src/a.test.ts"), ts_src, &Config::default());
        assert_eq!(ts_findings.len(), 1);
        assert_eq!(ts_findings[0].rule, RuleId::AssertionlessTest);

        let py_src = "def test_misleading():\n    assertive_helper()\n";
        let py_findings = check_test_file(&PathBuf::from("test_a.py"), py_src, &Config::default());
        assert_eq!(py_findings.len(), 1);
        assert_eq!(py_findings[0].rule, RuleId::AssertionlessTest);

        let rs_src = "#[test]\nfn dbg_taut() {\n    debug_assert_eq!(42, 42);\n}\n";
        let rs_findings =
            check_test_file(&PathBuf::from("src/a_test.rs"), rs_src, &Config::default());
        assert_eq!(rs_findings.len(), 1);
        assert_eq!(rs_findings[0].rule, RuleId::TautologicalAssert);
    }
}
