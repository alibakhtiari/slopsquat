use crate::config::{parse_string_array, parse_toml_entries, parse_toml_string};
use crate::diff::AddedLine;
use crate::types::{Ecosystem, PackageRef};
use std::collections::HashSet;
use std::path::Path;
use tree_sitter::{Node, Parser};

const NODE_BUILTINS: &[&str] = &[
    "assert",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "domain",
    "events",
    "fs",
    "http",
    "http2",
    "https",
    "inspector",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "repl",
    "stream",
    "string_decoder",
    "sys",
    "test",
    "timers",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
];

const PYTHON_STDLIB: &[&str] = &[
    "__future__",
    "abc",
    "argparse",
    "ast",
    "asyncio",
    "base64",
    "bisect",
    "calendar",
    "cmath",
    "codecs",
    "collections",
    "colorsys",
    "concurrent",
    "configparser",
    "contextlib",
    "copy",
    "csv",
    "ctypes",
    "dataclasses",
    "datetime",
    "decimal",
    "difflib",
    "dis",
    "doctest",
    "enum",
    "errno",
    "faulthandler",
    "fcntl",
    "filecmp",
    "fnmatch",
    "fractions",
    "functools",
    "gc",
    "getopt",
    "getpass",
    "gettext",
    "glob",
    "gzip",
    "hashlib",
    "heapq",
    "hmac",
    "html",
    "http",
    "importlib",
    "inspect",
    "io",
    "ipaddress",
    "itertools",
    "json",
    "keyword",
    "linecache",
    "locale",
    "logging",
    "lzma",
    "marshal",
    "math",
    "mimetypes",
    "mmap",
    "multiprocessing",
    "numbers",
    "operator",
    "optparse",
    "os",
    "pathlib",
    "pdb",
    "pickle",
    "pkgutil",
    "platform",
    "plistlib",
    "poplib",
    "posixpath",
    "pprint",
    "profile",
    "pstats",
    "pwd",
    "pydoc",
    "queue",
    "random",
    "re",
    "readline",
    "reprlib",
    "resource",
    "runpy",
    "sched",
    "secrets",
    "select",
    "selectors",
    "shelve",
    "shlex",
    "shutil",
    "signal",
    "site",
    "smtplib",
    "socket",
    "socketserver",
    "sqlite3",
    "ssl",
    "stat",
    "statistics",
    "string",
    "struct",
    "subprocess",
    "symtable",
    "sys",
    "sysconfig",
    "syslog",
    "tarfile",
    "tempfile",
    "termios",
    "textwrap",
    "threading",
    "time",
    "timeit",
    "tkinter",
    "token",
    "tokenize",
    "tomllib",
    "trace",
    "traceback",
    "tracemalloc",
    "tty",
    "turtle",
    "types",
    "typing",
    "unicodedata",
    "unittest",
    "urllib",
    "uuid",
    "venv",
    "warnings",
    "wave",
    "weakref",
    "webbrowser",
    "wsgiref",
    "xml",
    "xmlrpc",
    "zipapp",
    "zipfile",
    "zipimport",
    "zlib",
    "zoneinfo",
];

const RUST_BUILTINS: &[&str] = &[
    "std",
    "core",
    "alloc",
    "crate",
    "self",
    "super",
    "proc_macro",
];

fn insert_cargo_package_name(manifest_path: &Path, members: &mut HashSet<String>) {
    let Ok(raw) = std::fs::read_to_string(manifest_path) else {
        return;
    };
    let Ok(entries) = parse_toml_entries(&raw) else {
        return;
    };
    for entry in entries {
        if entry.section == "package" && entry.key == "name" {
            if let Ok(name) = parse_toml_string(&entry.value, entry.line) {
                members.insert(name.replace('-', "_"));
                members.insert(name);
            }
            break;
        }
    }
}

pub fn discover_workspace_members(repo_dir: &Path) -> HashSet<String> {
    let mut members = HashSet::new();

    let cargo_toml = repo_dir.join("Cargo.toml");
    if let Ok(raw) = std::fs::read_to_string(&cargo_toml) {
        if let Ok(entries) = parse_toml_entries(&raw) {
            for entry in &entries {
                if entry.section == "package" && entry.key == "name" {
                    if let Ok(name) = parse_toml_string(&entry.value, entry.line) {
                        members.insert(name.replace('-', "_"));
                        members.insert(name);
                    }
                } else if entry.section == "workspace" && entry.key == "members" {
                    if let Ok(ws_members) = parse_string_array(&entry.value, entry.line) {
                        for pattern in ws_members {
                            if let Some(prefix) = pattern.strip_suffix("/*") {
                                if let Ok(rd) = std::fs::read_dir(repo_dir.join(prefix)) {
                                    for child in rd.flatten() {
                                        let p = child.path().join("Cargo.toml");
                                        if p.is_file() {
                                            insert_cargo_package_name(&p, &mut members);
                                        }
                                    }
                                }
                            } else {
                                let p = repo_dir.join(&pattern).join("Cargo.toml");
                                insert_cargo_package_name(&p, &mut members);
                            }
                        }
                    }
                }
            }
        }
    }

    let package_json = repo_dir.join("package.json");
    if let Ok(raw) = std::fs::read_to_string(&package_json) {
        if let Ok(doc) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(name) = doc.get("name").and_then(|n| n.as_str()) {
                members.insert(name.to_string());
            }
        }
    }

    members
}

pub fn extract_packages(
    lines: &[AddedLine],
    workspace_members: &HashSet<String>,
) -> Vec<PackageRef> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for item in lines {
        let extracted = extract_from_line(&item.file, item.line, &item.content);
        for pkg in extracted {
            if workspace_members.contains(&pkg.name) {
                continue;
            }
            let key = (pkg.ecosystem, pkg.name.clone());
            if seen.insert(key) {
                out.push(pkg);
            }
        }
    }

    out
}

pub fn extract_imports_from_source(
    file: &Path,
    source: &str,
    added_line_numbers: Option<&HashSet<usize>>,
    workspace_members: &HashSet<String>,
) -> Vec<PackageRef> {
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("");
    let (ecosystem, lang) = match ext {
        "ts" => (
            Ecosystem::Npm,
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        ),
        "tsx" => (Ecosystem::Npm, tree_sitter_typescript::LANGUAGE_TSX.into()),
        "js" | "jsx" | "mjs" | "cjs" => (Ecosystem::Npm, tree_sitter_javascript::LANGUAGE.into()),
        "py" => (Ecosystem::PyPi, tree_sitter_python::LANGUAGE.into()),
        "rs" => (Ecosystem::CratesIo, tree_sitter_rust::LANGUAGE.into()),
        _ => return Vec::new(),
    };

    let mut parser = Parser::new();
    if parser.set_language(&lang).is_err() {
        return Vec::new();
    }
    let Some(tree) = parser.parse(source, None) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    collect_ast_imports(
        tree.root_node(),
        source.as_bytes(),
        ecosystem,
        file,
        added_line_numbers,
        workspace_members,
        &mut seen,
        &mut out,
    );
    out
}

#[allow(clippy::too_many_arguments)]
fn collect_ast_imports(
    node: Node<'_>,
    src: &[u8],
    ecosystem: Ecosystem,
    file: &Path,
    added_lines: Option<&HashSet<usize>>,
    workspace_members: &HashSet<String>,
    seen: &mut HashSet<(Ecosystem, String)>,
    out: &mut Vec<PackageRef>,
) {
    let line_num = node.start_position().row + 1;
    let in_scope = added_lines.is_none_or(|set| set.contains(&line_num));

    if in_scope {
        let extracted_names: Vec<String> = match ecosystem {
            Ecosystem::Npm => extract_js_ast_node(node, src),
            Ecosystem::PyPi => extract_py_ast_node(node, src),
            Ecosystem::CratesIo => extract_rust_ast_node(node, src),
        };

        for name in extracted_names {
            if workspace_members.contains(&name) {
                continue;
            }
            if seen.insert((ecosystem, name.clone())) {
                out.push(PackageRef {
                    ecosystem,
                    name,
                    file: file.to_path_buf(),
                    line: line_num,
                });
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_ast_imports(
            child,
            src,
            ecosystem,
            file,
            added_lines,
            workspace_members,
            seen,
            out,
        );
    }
}

fn extract_js_ast_node(node: Node<'_>, src: &[u8]) -> Vec<String> {
    match node.kind() {
        "import_statement" | "export_statement" => {
            if let Some(source_node) = node.child_by_field_name("source") {
                if let Ok(text) = source_node.utf8_text(src) {
                    if let Some(pkg) = normalize_npm_specifier(text) {
                        return vec![pkg];
                    }
                }
            }
        }
        "call_expression" => {
            let is_require = node
                .child_by_field_name("function")
                .and_then(|f| f.utf8_text(src).ok())
                .is_some_and(|name| name == "require" || name == "import");
            if is_require {
                if let Some(args) = node.child_by_field_name("arguments") {
                    let mut cursor = args.walk();
                    for arg in args.named_children(&mut cursor) {
                        if arg.kind() == "string" {
                            if let Ok(text) = arg.utf8_text(src) {
                                if let Some(pkg) = normalize_npm_specifier(text) {
                                    return vec![pkg];
                                }
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }
    Vec::new()
}

fn normalize_npm_specifier(raw_quoted: &str) -> Option<String> {
    let raw = raw_quoted.trim().trim_matches(['\'', '"', '`']);
    if raw.is_empty()
        || raw.starts_with('.')
        || raw.starts_with('/')
        || raw.starts_with("node:")
        || raw.starts_with("bun:")
        || raw.starts_with("deno:")
    {
        return None;
    }
    let pkg = if raw.starts_with('@') {
        let mut parts = raw.split('/');
        let scope = parts.next()?;
        let name = parts.next()?;
        format!("{scope}/{name}")
    } else {
        raw.split('/').next()?.to_string()
    };

    if NODE_BUILTINS.binary_search(&pkg.as_str()).is_ok() {
        None
    } else {
        Some(pkg)
    }
}

fn extract_py_ast_node(node: Node<'_>, src: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    match node.kind() {
        "import_statement" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                let target = if child.kind() == "aliased_import" {
                    child.child_by_field_name("name")
                } else if child.kind() == "dotted_name" {
                    Some(child)
                } else {
                    None
                };
                if let Some(t) = target {
                    if let Ok(text) = t.utf8_text(src) {
                        if let Some(root) = normalize_py_module(text) {
                            out.push(root);
                        }
                    }
                }
            }
        }
        "import_from_statement" => {
            if let Some(module_node) = node.child_by_field_name("module_name") {
                if module_node.kind() != "relative_import" {
                    if let Ok(text) = module_node.utf8_text(src) {
                        if let Some(root) = normalize_py_module(text) {
                            out.push(root);
                        }
                    }
                }
            }
        }
        _ => {}
    }
    out
}

fn normalize_py_module(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('.') {
        return None;
    }
    let root = trimmed.split('.').next()?;
    if PYTHON_STDLIB.binary_search(&root).is_ok() {
        None
    } else {
        Some(root.to_string())
    }
}

fn extract_rust_ast_node(node: Node<'_>, src: &[u8]) -> Vec<String> {
    if node.kind() != "use_declaration" {
        return Vec::new();
    }
    let Some(arg) = node.child_by_field_name("argument") else {
        return Vec::new();
    };
    let Ok(text) = arg.utf8_text(src) else {
        return Vec::new();
    };
    let cleaned = text.trim().trim_start_matches("::");
    let root = cleaned.split("::").next().unwrap_or("").trim();
    if root.is_empty() || RUST_BUILTINS.contains(&root) {
        return Vec::new();
    }
    if root.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        vec![root.replace('_', "-")]
    } else {
        Vec::new()
    }
}

fn extract_from_line(file: &Path, line: usize, content: &str) -> Vec<PackageRef> {
    let trimmed = content.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
        return Vec::new();
    }

    let file_name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("");

    if file_name.starts_with("requirements") && ext == "txt" {
        return parse_requirements_line(trimmed)
            .into_iter()
            .map(|name| PackageRef {
                ecosystem: Ecosystem::PyPi,
                name,
                file: file.to_path_buf(),
                line,
            })
            .collect();
    }

    if file_name == "Cargo.toml" {
        return parse_cargo_dep_line(trimmed)
            .into_iter()
            .map(|name| PackageRef {
                ecosystem: Ecosystem::CratesIo,
                name,
                file: file.to_path_buf(),
                line,
            })
            .collect();
    }

    if file_name == "package.json" {
        return parse_package_json_dep_line(trimmed)
            .into_iter()
            .map(|name| PackageRef {
                ecosystem: Ecosystem::Npm,
                name,
                file: file.to_path_buf(),
                line,
            })
            .collect();
    }

    if file_name == "pyproject.toml" {
        return parse_pyproject_dep_line(trimmed)
            .into_iter()
            .map(|name| PackageRef {
                ecosystem: Ecosystem::PyPi,
                name,
                file: file.to_path_buf(),
                line,
            })
            .collect();
    }

    Vec::new()
}

fn parse_requirements_line(line: &str) -> Option<String> {
    if line.starts_with('-') || line.starts_with("http://") || line.starts_with("https://") {
        return None;
    }
    let pkg = line
        .split(['=', '>', '<', '~', '!', '[', ';', ' ', '@'])
        .next()?
        .trim();
    if pkg.is_empty() {
        None
    } else {
        Some(pkg.to_string())
    }
}

fn parse_cargo_dep_line(line: &str) -> Option<String> {
    if line.starts_with('[') || !line.contains('=') {
        return None;
    }
    let (lhs, rhs) = line.split_once('=')?;
    let name = lhs.trim();
    let rhs = rhs.trim();
    if name.contains('.')
        || name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    if matches!(
        name,
        "name"
            | "version"
            | "edition"
            | "license"
            | "description"
            | "resolver"
            | "path"
            | "opt-level"
            | "lto"
            | "codegen-units"
            | "strip"
            | "panic"
            | "rust-version"
            | "repository"
            | "homepage"
            | "documentation"
            | "readme"
    ) {
        return None;
    }
    if rhs.starts_with('{')
        && (has_inline_table_key(rhs, "path") || has_inline_table_key(rhs, "git"))
    {
        return None;
    }
    if rhs.starts_with('"') || rhs.starts_with('{') {
        Some(name.to_string())
    } else {
        None
    }
}

fn has_inline_table_key(inline_table: &str, key: &str) -> bool {
    let inner = inline_table
        .trim()
        .trim_start_matches('{')
        .trim_end_matches('}');
    inner
        .split(',')
        .any(|entry| entry.split_once('=').is_some_and(|(k, _)| k.trim() == key))
}

fn parse_pyproject_dep_line(line: &str) -> Option<String> {
    if line.starts_with('[') {
        return None;
    }
    // PEP 621 dependencies array entries: "requests>=2.31", "fastapi[standard]==0.115.0",
    let stripped = line.trim_end_matches(',').trim();
    if (stripped.starts_with('"') && stripped.ends_with('"'))
        || (stripped.starts_with('\'') && stripped.ends_with('\''))
    {
        let inner = &stripped[1..stripped.len() - 1];
        if inner.contains(['=', '>', '<', '~', '!', '[', ';']) {
            return parse_requirements_line(inner);
        }
        return None;
    }
    // Poetry-style `pkg = "^1.0"` or `pkg = { version = "^1.0" }`
    let (lhs, rhs) = line.split_once('=')?;
    let name = lhs.trim();
    let rhs = rhs.trim();
    if name.is_empty()
        || matches!(
            name,
            "name"
                | "version"
                | "description"
                | "readme"
                | "license"
                | "requires-python"
                | "python"
        )
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    if rhs.starts_with('{') {
        if has_inline_table_key(rhs, "path") || has_inline_table_key(rhs, "git") {
            return None;
        }
        return has_inline_table_key(rhs, "version").then(|| name.to_string());
    }
    let unquoted = rhs.trim_matches(['"', '\'']);
    let looks_like_constraint = unquoted.starts_with('^')
        || unquoted.starts_with('~')
        || unquoted.starts_with('>')
        || unquoted.starts_with('<')
        || unquoted.starts_with('=')
        || unquoted.chars().next().is_some_and(|c| c.is_ascii_digit());
    looks_like_constraint.then(|| name.to_string())
}

fn parse_package_json_dep_line(line: &str) -> Option<String> {
    let trimmed = line.trim_end_matches(',');
    let (lhs, rhs) = trimmed.split_once(':')?;
    let key = lhs.trim().trim_matches('"');
    let val = rhs.trim().trim_matches('"');
    if key.is_empty() || val.is_empty() {
        return None;
    }
    if val.starts_with("workspace:")
        || val.starts_with("file:")
        || val.starts_with("link:")
        || val.starts_with("git+")
        || val.starts_with("http://")
        || val.starts_with("https://")
    {
        return None;
    }
    let looks_like_semver = val.starts_with('^')
        || val.starts_with('~')
        || val.starts_with('>')
        || val.starts_with('<')
        || val.chars().next().is_some_and(|c| c.is_ascii_digit());
    if !looks_like_semver || matches!(key, "version" | "node" | "npm") {
        return None;
    }
    Some(key.to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tempfile::TempDir;

    #[test]
    fn extracts_ts_py_rust_imports_via_tree_sitter_and_filters_stdlibs() {
        let ts_src = "\
import fs from 'fs';
import { util } from './local';
import { magic } from 'hallucinated-ai-pkg';
export * from 'reexported-pkg';
const x = require('@scope/real-pkg/subpath');
";
        let ts_pkgs = extract_imports_from_source(
            &PathBuf::from("src/app.ts"),
            ts_src,
            None,
            &HashSet::new(),
        );
        assert_eq!(ts_pkgs.len(), 3);
        assert_eq!(ts_pkgs[0].name, "hallucinated-ai-pkg");
        assert_eq!(ts_pkgs[1].name, "reexported-pkg");
        assert_eq!(ts_pkgs[2].name, "@scope/real-pkg");

        let py_src = "\
import json
import tomllib
from .local import helper
from fake_ml_utils.core import run
";
        let py_pkgs =
            extract_imports_from_source(&PathBuf::from("main.py"), py_src, None, &HashSet::new());
        assert_eq!(py_pkgs.len(), 1);
        assert_eq!(py_pkgs[0].name, "fake_ml_utils");

        let rs_src = "\
use std::collections::HashMap;
use crate::config::Config;
use ::fake_rust_crate::Widget;
";
        let rs_pkgs = extract_imports_from_source(
            &PathBuf::from("src/lib.rs"),
            rs_src,
            None,
            &HashSet::new(),
        );
        assert_eq!(rs_pkgs.len(), 1);
        assert_eq!(rs_pkgs[0].name, "fake-rust-crate");
    }

    #[test]
    fn respects_added_line_filter() {
        let ts_src = "\
import oldPkg from 'old-pkg';
import newPkg from 'new-pkg';
";
        let mut added = HashSet::new();
        added.insert(2);
        let pkgs = extract_imports_from_source(
            &PathBuf::from("src/app.ts"),
            ts_src,
            Some(&added),
            &HashSet::new(),
        );
        assert_eq!(pkgs.len(), 1);
        assert_eq!(pkgs[0].name, "new-pkg");
    }

    #[test]
    fn skips_local_path_and_workspace_dependencies() {
        assert_eq!(
            parse_cargo_dep_line("my-core = { path = \"../my-core\" }"),
            None
        );
        assert_eq!(
            parse_cargo_dep_line("my-core = {path=\"../my-core\"}"),
            None
        );
        assert_eq!(
            parse_cargo_dep_line("forked = { git = \"https://github.com/org/repo\" }"),
            None
        );
        assert_eq!(
            parse_cargo_dep_line("forked = {git=\"https://github.com/org/repo\"}"),
            None
        );
        assert_eq!(
            parse_cargo_dep_line("serde = \"1.0\""),
            Some("serde".into())
        );
        assert_eq!(
            parse_pyproject_dep_line("\"fastapi[standard]>=0.115.0\","),
            Some("fastapi".into())
        );
        assert_eq!(
            parse_pyproject_dep_line("httpx = \"^0.27.0\""),
            Some("httpx".into())
        );
        assert_eq!(
            parse_pyproject_dep_line("local-pkg = { path = \"../local\" }"),
            None
        );
        assert_eq!(parse_pyproject_dep_line("python = \"^3.11\""), None);
        assert_eq!(
            parse_package_json_dep_line("\"@org/ui\": \"workspace:*\","),
            None
        );
        assert_eq!(
            parse_package_json_dep_line("\"local\": \"file:../local\","),
            None
        );
        assert_eq!(
            parse_package_json_dep_line("\"zod\": \"^3.23.0\","),
            Some("zod".into())
        );
    }

    #[test]
    fn discovers_glob_workspace_members() {
        let tmp = TempDir::new().unwrap();
        std::fs::write(
            tmp.path().join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/*\"]\n",
        )
        .unwrap();
        let member_dir = tmp.path().join("crates").join("my-lib");
        std::fs::create_dir_all(&member_dir).unwrap();
        std::fs::write(
            member_dir.join("Cargo.toml"),
            "[package]\nname = \"my-lib\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();

        let members = discover_workspace_members(tmp.path());
        assert!(members.contains("my-lib"));
        assert!(members.contains("my_lib"));
    }

    #[test]
    fn stdlib_lookup_tables_remain_sorted_for_binary_search() {
        assert!(NODE_BUILTINS.windows(2).all(|w| w[0] < w[1]));
        assert!(PYTHON_STDLIB.windows(2).all(|w| w[0] < w[1]));
    }
}
