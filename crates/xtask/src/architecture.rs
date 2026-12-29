use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

const FORBIDDEN_CORE_CRATES: &[&str] = &[
    "wasm-bindgen",
    "wasm-bindgen-futures",
    "web-sys",
    "js-sys",
    "serde-wasm-bindgen",
    "tokio",
    "reqwest",
    "rand",
];

const FORBIDDEN_CATCHALL_NAMES: &[&str] = &["utils.rs", "helpers.rs", "common.rs", "misc.rs"];

fn allowed_graph() -> BTreeMap<&'static str, BTreeSet<&'static str>> {
    let mut m = BTreeMap::new();
    m.insert("opensun-data-model", BTreeSet::from([]));
    m.insert("opensun-geometry", BTreeSet::from([]));
    m.insert("opensun-solar", BTreeSet::from([]));
    m.insert(
        "opensun-provider-osm",
        BTreeSet::from(["opensun-data-model"]),
    );
    m.insert(
        "opensun-provider-overture",
        BTreeSet::from(["opensun-data-model"]),
    );
    m.insert(
        "opensun-provider-cityjson",
        BTreeSet::from(["opensun-data-model"]),
    );
    m.insert(
        "opensun-terrain",
        BTreeSet::from(["opensun-data-model", "opensun-geometry"]),
    );
    m.insert(
        "opensun-shadow-cpu",
        BTreeSet::from([
            "opensun-data-model",
            "opensun-geometry",
            "opensun-solar",
            "opensun-terrain",
        ]),
    );
    m.insert(
        "opensun-shadow-gpu",
        BTreeSet::from([
            "opensun-data-model",
            "opensun-geometry",
            "opensun-solar",
            "opensun-terrain",
        ]),
    );
    m.insert(
        "opensun-analysis",
        BTreeSet::from([
            "opensun-data-model",
            "opensun-geometry",
            "opensun-provider-cityjson",
            "opensun-provider-osm",
            "opensun-provider-overture",
            "opensun-shadow-cpu",
            "opensun-shadow-gpu",
            "opensun-solar",
            "opensun-terrain",
        ]),
    );
    m.insert(
        "opensun-validation",
        BTreeSet::from([
            "opensun-analysis",
            "opensun-data-model",
            "opensun-geometry",
            "opensun-provider-cityjson",
            "opensun-provider-osm",
            "opensun-provider-overture",
            "opensun-shadow-cpu",
            "opensun-shadow-gpu",
            "opensun-solar",
            "opensun-terrain",
        ]),
    );
    m.insert(
        "opensun-web",
        BTreeSet::from([
            "opensun-analysis",
            "opensun-data-model",
            "opensun-geometry",
            "opensun-shadow-cpu",
            "opensun-solar",
            "opensun-terrain",
        ]),
    );
    m.insert(
        "opensun",
        BTreeSet::from([
            "opensun-analysis",
            "opensun-data-model",
            "opensun-geometry",
            "opensun-provider-cityjson",
            "opensun-provider-osm",
            "opensun-provider-overture",
            "opensun-shadow-cpu",
            "opensun-shadow-gpu",
            "opensun-solar",
            "opensun-terrain",
        ]),
    );
    m.insert("xtask", BTreeSet::from([]));
    m
}

pub fn check_architecture(root: &Path) -> Result<(), String> {
    let allowed = allowed_graph();
    let crates_dir = root.join("crates");
    let mut failures = Vec::new();

    let entries = fs::read_dir(&crates_dir).map_err(|e| format!("read crates/: {e}"))?;
    let mut dirs: Vec<_> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .map(|e| e.path())
        .collect();
    dirs.push(root.to_path_buf());
    dirs.sort();

    for dir in dirs {
        let cargo_toml_path = dir.join("Cargo.toml");
        if !cargo_toml_path.is_file() {
            continue;
        }
        let toml_text = fs::read_to_string(&cargo_toml_path)
            .map_err(|e| format!("read {}: {e}", cargo_toml_path.display()))?;
        let Some(pkg_name) = parse_package_name(&toml_text) else {
            failures.push(format!(
                "{}: missing package.name",
                rel(root, &cargo_toml_path)
            ));
            continue;
        };
        let Some(permitted) = allowed.get(pkg_name.as_str()) else {
            failures.push(format!(
                "{}: crate `{pkg_name}` missing from architecture policy",
                rel(root, &cargo_toml_path)
            ));
            continue;
        };

        let is_core = pkg_name != "opensun-web" && pkg_name != "xtask";
        let is_validation = pkg_name == "opensun-validation";
        for dep in parse_dependencies(&toml_text) {
            if (dep == "opensun" || dep.starts_with("opensun-") || dep == "xtask")
                && !permitted.contains(dep.as_str())
            {
                failures.push(format!("{pkg_name}: forbidden internal dependency `{dep}`"));
            }
            if is_core && FORBIDDEN_CORE_CRATES.contains(&dep.as_str()) {
                failures.push(format!(
                    "{pkg_name}: core crate must not depend on platform/UI/random crate `{dep}`"
                ));
            }
        }

        let src_dir = dir.join("src");
        if src_dir.is_dir() {
            scan_rust_dir(
                root,
                &src_dir,
                &pkg_name,
                is_core && !is_validation,
                pkg_name != "xtask" && !is_validation,
                &mut failures,
            );
        }

        let benches_dir = dir.join("benches");
        if benches_dir.is_dir() {
            scan_rust_dir(root, &benches_dir, &pkg_name, false, false, &mut failures);
        }
    }

    for aux_dir in [root.join("examples"), root.join("tests")] {
        if aux_dir.is_dir() {
            scan_rust_dir(root, &aux_dir, "opensun", false, false, &mut failures);
        }
    }

    let e2e_dir = root.join("tests").join("e2e");
    if e2e_dir.is_dir() {
        scan_e2e_dir(root, &e2e_dir, &mut failures);
    }

    if !failures.is_empty() {
        return Err(failures
            .into_iter()
            .map(|f| format!("- {f}"))
            .collect::<Vec<_>>()
            .join("\n"));
    }

    println!("Architecture check passed.");
    Ok(())
}

fn parse_package_name(toml_text: &str) -> Option<String> {
    let mut in_pkg = false;
    for line in toml_text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_pkg = trimmed == "[package]";
            continue;
        }
        if in_pkg && let Some(rest) = trimmed.strip_prefix("name") {
            let rest = rest.trim_start();
            if let Some(val) = rest.strip_prefix('=') {
                return Some(val.trim().trim_matches('"').to_string());
            }
        }
    }
    None
}

fn parse_dependencies(toml_text: &str) -> Vec<String> {
    let mut deps = Vec::new();
    let mut in_deps = false;
    for line in toml_text.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') && !trimmed.starts_with("[[") {
            let header = trimmed[1..trimmed.len() - 1].trim();
            if header.starts_with("workspace.") {
                in_deps = false;
            } else if header == "dependencies"
                || header == "dev-dependencies"
                || header == "build-dependencies"
                || header.ends_with(".dependencies")
                || header.ends_with(".dev-dependencies")
                || header.ends_with(".build-dependencies")
            {
                in_deps = true;
            } else if let Some((_, after_deps)) = header.split_once("dependencies.") {
                let pkg = after_deps
                    .split('.')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .trim_matches('"')
                    .trim_matches('\'');
                if !pkg.is_empty() {
                    deps.push(pkg.to_string());
                }
                in_deps = false;
            } else {
                in_deps = false;
            }
            continue;
        }
        if in_deps && let Some((name, _)) = trimmed.split_once('=') {
            let dep_key = name
                .trim()
                .split('.')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches('"')
                .trim_matches('\'');
            if !dep_key.is_empty() {
                deps.push(dep_key.to_string());
            }
        }
    }
    deps
}

fn strip_comments_and_strings(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
        } else if bytes[i] == b'r'
            && i + 1 < bytes.len()
            && (bytes[i + 1] == b'"' || bytes[i + 1] == b'#')
        {
            let mut hashes = 0usize;
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'"' {
                out.push_str("\"\"");
                j += 1;
                while j < bytes.len() {
                    if bytes[j] == b'"'
                        && j + hashes < bytes.len()
                        && bytes[j + 1..=j + hashes].iter().all(|&b| b == b'#')
                    {
                        j += hashes + 1;
                        break;
                    }
                    j += 1;
                }
                i = j;
            } else {
                out.push('r');
                i += 1;
            }
        } else if bytes[i] == b'"' {
            out.push_str("\"\"");
            i += 1;
            while i < bytes.len() && bytes[i] != b'"' {
                if bytes[i] == b'\\' {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            i += 1;
        } else {
            out.push(bytes[i] as char);
            i += 1;
        }
    }
    out
}

fn strip_test_module_and_comments(code: &str) -> String {
    let cleaned = strip_comments_and_strings(code);
    let mut out = String::with_capacity(cleaned.len());
    let mut rest = cleaned.as_str();
    while let Some(pos) = rest.find("#[cfg(test)]") {
        out.push_str(&rest[..pos]);
        let after_attr = &rest[pos + "#[cfg(test)]".len()..];
        let bytes = after_attr.as_bytes();
        let mut i = 0;

        // Skip any additional outer attributes (`#[...]`) attached to the same test item.
        loop {
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i + 1 < bytes.len() && bytes[i] == b'#' && bytes[i + 1] == b'[' {
                let mut bracket_depth = 0usize;
                while i < bytes.len() {
                    if bytes[i] == b'[' {
                        bracket_depth += 1;
                    } else if bytes[i] == b']' {
                        bracket_depth -= 1;
                        if bracket_depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                    i += 1;
                }
            } else {
                break;
            }
        }

        // Skip the annotated item (`...;` or `... { ... }`).
        let mut brace_depth = 0usize;
        let mut saw_brace = false;
        while i < bytes.len() {
            match bytes[i] {
                b'{' => {
                    saw_brace = true;
                    brace_depth += 1;
                    i += 1;
                }
                b'}' => {
                    brace_depth = brace_depth.saturating_sub(1);
                    i += 1;
                    if saw_brace && brace_depth == 0 {
                        break;
                    }
                }
                b';' if !saw_brace => {
                    i += 1;
                    break;
                }
                _ => i += 1,
            }
        }
        rest = &after_attr[i..];
    }
    out.push_str(rest);
    out
}

fn scan_rust_dir(
    root: &Path,
    dir: &Path,
    pkg_name: &str,
    check_determinism: bool,
    check_stdout: bool,
    failures: &mut Vec<String>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort();

    for path in paths {
        if path.is_dir() {
            scan_rust_dir(
                root,
                &path,
                pkg_name,
                check_determinism,
                check_stdout,
                failures,
            );
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !fname.ends_with(".rs") {
            continue;
        }
        let rel_path = rel(root, &path);
        if FORBIDDEN_CATCHALL_NAMES.contains(&fname) {
            failures.push(format!(
                "{rel_path}: forbidden catch-all module name `{fname}`"
            ));
        }

        let Ok(code) = fs::read_to_string(&path) else {
            continue;
        };
        let prod_code = strip_test_module_and_comments(&code);

        if check_stdout {
            for banned in ["println!(", "eprintln!(", "dbg!("] {
                if prod_code.contains(banned) {
                    failures.push(format!(
                        "{rel_path}: shipped non-CLI code contains `{banned}`"
                    ));
                }
            }
        }

        let is_clock_seam = pkg_name == "opensun-analysis" && fname == "clock.rs";
        if check_determinism {
            for banned in ["HashMap", "HashSet"] {
                if prod_code.contains(banned) {
                    failures.push(format!(
                        "{rel_path}: non-deterministic hash collection `{banned}` in scientific crate (use BTreeMap/BTreeSet)"
                    ));
                }
            }
            if !is_clock_seam {
                for banned in ["SystemTime::now", "Instant::now"] {
                    if prod_code.contains(banned) {
                        failures.push(format!(
                            "{rel_path}: non-deterministic clock read `{banned}` in scientific crate"
                        ));
                    }
                }
            }
        }
    }
}

fn scan_e2e_dir(root: &Path, dir: &Path, failures: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_e2e_dir(root, &path, failures);
            continue;
        }
        if path.extension().and_then(|s| s.to_str()) != Some("ts") {
            continue;
        }
        let Ok(code) = fs::read_to_string(&path) else {
            continue;
        };
        for line in code.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") || trimmed.starts_with('*') || trimmed.starts_with("/*") {
                continue;
            }
            if (trimmed.starts_with("import ") || trimmed.contains(" from "))
                && (trimmed.contains("crates/") || trimmed.contains("dist/"))
            {
                failures.push(format!(
                    "{}: e2e must not import internal app/crate files (`{trimmed}`)",
                    rel(root, &path)
                ));
            }
        }
    }
}

fn rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}
