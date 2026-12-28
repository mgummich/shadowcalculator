use crate::find_rustup_cargo;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

const FORBIDDEN_TOKENS: &[&str] = &[
    "GPL",
    "AGPL",
    "LGPL",
    "SSPL",
    "EUPL",
    "MPL",
    "CDDL",
    "EPL",
    "UNLICENSED",
    "UNKNOWN",
    "NOASSERTION",
];

const ALLOWED_SPDX_IDS: &[&str] = &[
    "0BSD",
    "Apache-2.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "CC-BY-4.0",
    "CC0-1.0",
    "ISC",
    "LLVM-exception",
    "MIT",
    "Unicode-3.0",
    "Unicode-DFS-2016",
    "Unlicense",
    "Zlib",
];

fn validate_spdx_license(lic: &str) -> Result<(), String> {
    let trimmed = lic.trim();
    if trimmed.is_empty() {
        return Err("empty license expression".to_string());
    }
    let upper = trimmed.to_ascii_uppercase();
    for tok in FORBIDDEN_TOKENS {
        if upper
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .any(|word| word == *tok || word.starts_with(&format!("{tok}-")))
        {
            return Err(format!("forbidden or unknown license `{trimmed}`"));
        }
    }

    for token in
        trimmed.split(|c: char| matches!(c, '(' | ')' | '/' | ',') || c.is_ascii_whitespace())
    {
        if token.is_empty() || matches!(token, "OR" | "AND" | "WITH") {
            continue;
        }
        if !ALLOWED_SPDX_IDS.contains(&token) {
            return Err(format!(
                "unapproved SPDX license token `{token}` in `{trimmed}`"
            ));
        }
    }
    Ok(())
}

fn is_platform_specific_npm(name: &str) -> bool {
    name.starts_with("@esbuild/") || name.starts_with("@rollup/rollup-") || name == "fsevents"
}

#[derive(Debug, Clone)]
struct PkgRecord {
    name: String,
    version: String,
    license: String,
}

fn collect_cargo_packages(root: &Path) -> Result<Vec<PkgRecord>, String> {
    let cargo = find_rustup_cargo();
    let mut cmd = Command::new(&cargo);
    crate::configure_rustup_env(&mut cmd);
    let output = cmd
        .args(["metadata", "--format-version", "1", "--locked"])
        .current_dir(root)
        .output()
        .or_else(|_| {
            Command::new("cargo")
                .args(["metadata", "--format-version", "1", "--offline"])
                .current_dir(root)
                .output()
        })
        .map_err(|e| format!("failed to run cargo metadata: {e}"))?;

    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    let json: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("invalid cargo metadata JSON: {e}"))?;
    let Some(packages) = json.get("packages").and_then(Value::as_array) else {
        return Err("cargo metadata missing packages array".to_string());
    };

    let mut map = BTreeMap::new();
    for pkg in packages {
        let Some(name) = pkg.get("name").and_then(Value::as_str) else {
            continue;
        };
        // Skip workspace-local crates (source == null)
        if pkg.get("source").is_none_or(Value::is_null) {
            continue;
        }
        let version = pkg
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("0.0.0")
            .to_string();
        let license = pkg
            .get("license")
            .and_then(Value::as_str)
            .unwrap_or("UNKNOWN")
            .to_string();
        map.insert(
            format!("{name}@{version}"),
            PkgRecord {
                name: name.to_string(),
                version,
                license,
            },
        );
    }

    let mut list: Vec<_> = map.into_values().collect();
    list.sort_by(|a, b| a.name.cmp(&b.name).then(a.version.cmp(&b.version)));
    Ok(list)
}

fn collect_npm_packages(nm_dir: &Path) -> Vec<PkgRecord> {
    let mut map = BTreeMap::new();
    scan_node_modules_dir(nm_dir, &mut map);
    let mut list: Vec<_> = map.into_values().collect();
    list.sort_by(|a, b| a.name.cmp(&b.name).then(a.version.cmp(&b.version)));
    list
}

fn scan_node_modules_dir(nm_dir: &Path, map: &mut BTreeMap<String, PkgRecord>) {
    if !nm_dir.is_dir() {
        return;
    }
    let Ok(entries) = fs::read_dir(nm_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(name_str) = fname.to_str() else {
            continue;
        };
        if name_str.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if name_str.starts_with('@') {
            if let Ok(scoped) = fs::read_dir(&path) {
                for sc in scoped.flatten() {
                    visit_npm_pkg_dir(&sc.path(), map);
                }
            }
        } else {
            visit_npm_pkg_dir(&path, map);
        }
    }
}

fn visit_npm_pkg_dir(pkg_dir: &Path, map: &mut BTreeMap<String, PkgRecord>) {
    read_one_npm(pkg_dir, map);
    let nested_nm = pkg_dir.join("node_modules");
    if nested_nm.is_dir() {
        scan_node_modules_dir(&nested_nm, map);
    }
}

fn read_one_npm(pkg_dir: &Path, map: &mut BTreeMap<String, PkgRecord>) {
    let pjson = pkg_dir.join("package.json");
    let Ok(text) = fs::read_to_string(&pjson) else {
        return;
    };
    let Ok(val) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    let Some(name) = val.get("name").and_then(Value::as_str) else {
        return;
    };
    if name.starts_with("@opensun/") {
        return;
    }
    let version = val
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("0.0.0")
        .to_string();
    let license = val
        .get("license")
        .and_then(|l| {
            l.as_str()
                .map(str::to_string)
                .or_else(|| l.get("type").and_then(Value::as_str).map(str::to_string))
        })
        .unwrap_or_else(|| "UNKNOWN".to_string());
    map.insert(
        format!("{name}@{version}"),
        PkgRecord {
            name: name.to_string(),
            version,
            license,
        },
    );
}

pub fn check_licenses(root: &Path, write_mode: bool) -> Result<(), String> {
    let cargo_pkgs = collect_cargo_packages(root)?;
    let npm_pkgs = collect_npm_packages(&root.join("node_modules"));
    let mut failures = Vec::new();

    for p in &cargo_pkgs {
        if let Err(reason) = validate_spdx_license(&p.license) {
            failures.push(format!("Cargo crate {}@{}: {reason}", p.name, p.version));
        }
    }
    for p in &npm_pkgs {
        if let Err(reason) = validate_spdx_license(&p.license) {
            failures.push(format!("npm package {}@{}: {reason}", p.name, p.version));
        }
    }

    let ml_lic = root.join("node_modules/maplibre-gl/LICENSE.txt");
    if !ml_lic.is_file() {
        failures.push("node_modules/maplibre-gl/LICENSE.txt is missing".to_string());
    } else {
        let text = fs::read_to_string(&ml_lic).unwrap_or_default();
        for req in ["mapbox-gl-js", "glfx.js", "d3-color"] {
            if !text.contains(req) {
                failures.push(format!(
                    "maplibre-gl/LICENSE.txt missing appended notice for {req}"
                ));
            }
        }
    }

    let notices_path = root.join("docs/reference/third-party-notices.md");
    if write_mode {
        let generated = render_notices(&cargo_pkgs, &npm_pkgs);
        fs::write(&notices_path, generated)
            .map_err(|e| format!("write docs/reference/third-party-notices.md: {e}"))?;
    }

    let notices = fs::read_to_string(&notices_path)
        .map_err(|e| format!("read docs/reference/third-party-notices.md: {e}"))?;

    if !notices.contains("pvlib-python — BSD-3-Clause")
        || !notices.contains("Copyright (c) 2023 pvlib python Contributors")
    {
        failures.push(
            "docs/reference/third-party-notices.md is missing required pvlib-python BSD-3-Clause attribution"
                .to_string(),
        );
    }

    let mut expected_rows = BTreeSet::new();
    for p in &cargo_pkgs {
        let expected_row = format!("| {} | {} | {} |", p.name, p.version, p.license);
        expected_rows.insert(expected_row.clone());
        if !notices.contains(&expected_row) {
            failures.push(format!(
                "docs/reference/third-party-notices.md missing Cargo row `{expected_row}` (run: cargo xtask check-licenses --write)"
            ));
        }
    }
    for p in &npm_pkgs {
        if is_platform_specific_npm(&p.name) {
            continue;
        }
        let expected_row = format!("| {} | {} | {} |", p.name, p.version, p.license);
        expected_rows.insert(expected_row.clone());
        if !notices.contains(&expected_row) {
            failures.push(format!(
                "docs/reference/third-party-notices.md missing npm row `{expected_row}` (run: cargo xtask check-licenses --write)"
            ));
        }
    }

    let mut seen_actual = BTreeSet::new();
    for line in notices.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("| ")
            && trimmed != "| Crate | Version | Licence |"
            && trimmed != "| Package | Version | Licence |"
        {
            if !expected_rows.contains(trimmed) {
                failures.push(format!(
                    "docs/reference/third-party-notices.md has stale or unexpected table row `{trimmed}` (run: cargo xtask check-licenses --write)"
                ));
            } else if !seen_actual.insert(trimmed.to_string()) {
                failures.push(format!(
                    "docs/reference/third-party-notices.md has duplicate table row `{trimmed}` (run: cargo xtask check-licenses --write)"
                ));
            }
        }
    }

    if !failures.is_empty() {
        return Err(failures
            .into_iter()
            .map(|f| format!("- {f}"))
            .collect::<Vec<_>>()
            .join("\n"));
    }

    println!(
        "License check passed ({} Cargo crates + {} npm packages audited, 0 copyleft/unknown).",
        cargo_pkgs.len(),
        npm_pkgs.len()
    );
    Ok(())
}

fn render_notices(cargo_pkgs: &[PkgRecord], npm_pkgs: &[PkgRecord]) -> String {
    let mut out = String::new();
    out.push_str(
        "# Third-party notices\n\n\
OpenSun original code is Apache-2.0. This file lists all third-party Rust crates (`Cargo.lock`),\n\
browser/E2E npm packages (`node_modules`), and derived scientific constants in this repository.\n\
Policy lives in `docs/explanation/licensing.md`.\n\n\
Machine-checked by `cargo xtask check-licenses`; regenerate with `cargo xtask check-licenses --write`.\n\n\
## Rust crates (`Cargo.lock`)\n\n\
| Crate | Version | Licence |\n\
|---|---|---|\n",
    );
    for p in cargo_pkgs {
        out.push_str(&format!("| {} | {} | {} |\n", p.name, p.version, p.license));
    }

    out.push_str(
        "\n## Web basemap & E2E harness npm packages (`node_modules`)\n\n\
`maplibre-gl` (`BSD-3-Clause`) ships with its full `LICENSE.txt` (including appended notices for\n\
`mapbox-gl-js`, `glfx.js`, and `d3-color`) copied to `dist/licenses/maplibre-gl-LICENSE.txt`.\n\n\
| Package | Version | Licence |\n\
|---|---|---|\n",
    );
    for p in npm_pkgs {
        if is_platform_specific_npm(&p.name) {
            continue;
        }
        out.push_str(&format!("| {} | {} | {} |\n", p.name, p.version, p.license));
    }

    out.push_str(
        "\nPlatform-specific optional binaries resolve per host OS under permissive MIT/Apache-2.0 terms and are audited at build time.\n\n\
## Ported / derived source\n\n\
### pvlib-python — BSD-3-Clause\n\n\
- Upstream: https://github.com/pvlib/pvlib-python\n\
- Version used: 0.15.2 (recorded in `crates/validation/fixtures/pvlib/reference.json` as `pvlib_version`)\n\n\
**Derived and shipped:** `crates/solar/src/spa_tables.rs` — the NREL SPA periodic-term\n\
coefficient tables (`L0`–`L5`, `B0`–`B1`, `R0`–`R4`, `NUTATION_YTERMS`, `NUTATION_ABCD`),\n\
extracted mechanically from `pvlib.spa` module attributes. Only published numeric constants\n\
(Reda & Andreas, NREL/TP-560-34302, Tables A4.2/A4.3) and array names were taken; no pvlib\n\
algorithm code, functions, or docstrings were copied.\n\n\
**Also derived, not shipped in the app bundle:** `crates/validation/fixtures/pvlib/reference.json` is numeric\n\
reference output generated by running `pvlib.solarposition.spa_python`.\n\n\
```text\n\
BSD 3-Clause License\n\n\
Copyright (c) 2023 pvlib python Contributors\n\
Copyright (c) 2014 PVLIB python Development Team\n\
Copyright (c) 2013 Sandia National Laboratories\n\n\
All rights reserved.\n\n\
Redistribution and use in source and binary forms, with or without modification,\n\
are permitted provided that the following conditions are met:\n\n\
  Redistributions of source code must retain the above copyright notice, this\n\
  list of conditions and the following disclaimer.\n\n\
  Redistributions in binary form must reproduce the above copyright notice, this\n\
  list of conditions and the following disclaimer in the documentation and/or\n\
  other materials provided with the distribution.\n\n\
  Neither the name of the copyright holder nor the names of its\n\
  contributors may be used to endorse or promote products derived from\n\
  this software without specific prior written permission.\n\n\
THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS \"AS IS\" AND\n\
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED\n\
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE\n\
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE FOR\n\
ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES\n\
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;\n\
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON\n\
ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT\n\
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS\n\
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.\n\
```\n\n\
## Data attribution\n\n\
Data terms and mandatory display attributions (OpenStreetMap ODbL, Overture Maps, AWS Terrain Tiles,\n\
CityJSON per-dataset provenance) are documented in `docs/explanation/licensing.md` and rendered dynamically in\n\
the application's attribution bar.\n",
    );
    out
}
