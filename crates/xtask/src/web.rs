use crate::{configure_rustup_env, find_rustup_cargo};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_wasm_bindgen() -> PathBuf {
    let brew_wb = Path::new("/opt/homebrew/bin/wasm-bindgen");
    if brew_wb.is_file() {
        return brew_wb.to_path_buf();
    }
    if let Ok(home) = env::var("HOME") {
        let cargo_wb = Path::new(&home).join(".cargo/bin/wasm-bindgen");
        if cargo_wb.is_file() {
            return cargo_wb;
        }
    }
    PathBuf::from("wasm-bindgen")
}

pub fn build_web(root: &Path) -> Result<(), String> {
    let cargo = find_rustup_cargo();
    let target_dir = env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root.join("target"));

    let mut build_cmd = Command::new(&cargo);
    configure_rustup_env(&mut build_cmd);
    let status = build_cmd
        .args([
            "build",
            "--package",
            "opensun-web",
            "--target",
            "wasm32-unknown-unknown",
            "--release",
        ])
        .current_dir(root)
        .status()
        .map_err(|e| format!("failed to run cargo build wasm: {e}"))?;
    if !status.success() {
        return Err(format!(
            "cargo build wasm32-unknown-unknown failed with {status}"
        ));
    }

    let wasm_input = target_dir.join("wasm32-unknown-unknown/release/opensun_web.wasm");
    if !wasm_input.is_file() {
        return Err(format!("missing wasm artifact at {}", wasm_input.display()));
    }

    let dist = root.join("dist");
    if dist.exists() {
        fs::remove_dir_all(&dist).map_err(|e| format!("clean dist/: {e}"))?;
    }
    fs::create_dir_all(dist.join("vendor")).map_err(|e| format!("mkdir dist/vendor: {e}"))?;
    fs::create_dir_all(dist.join("licenses")).map_err(|e| format!("mkdir dist/licenses: {e}"))?;

    let wb = find_wasm_bindgen();
    let wb_status = Command::new(&wb)
        .args([
            "--target",
            "web",
            "--no-typescript",
            "--out-dir",
            dist.to_str().unwrap(),
            "--out-name",
            "opensun_web",
            wasm_input.to_str().unwrap(),
        ])
        .current_dir(root)
        .status()
        .map_err(|e| format!("failed to run wasm-bindgen ({}): {e}", wb.display()))?;
    if !wb_status.success() {
        return Err(format!("wasm-bindgen failed with {wb_status}"));
    }

    let static_dir = root.join("crates/opensun-web/static");
    for file in ["index.html", "maplibre-bridge.js"] {
        let src = static_dir.join(file);
        if src.is_file() {
            fs::copy(&src, dist.join(file)).map_err(|e| format!("copy {}: {e}", src.display()))?;
        }
    }

    let copies = [
        (
            "node_modules/maplibre-gl/dist/maplibre-gl.js",
            "vendor/maplibre-gl.js",
        ),
        (
            "node_modules/maplibre-gl/dist/maplibre-gl.css",
            "vendor/maplibre-gl.css",
        ),
        (
            "node_modules/maplibre-gl/LICENSE.txt",
            "licenses/maplibre-gl-LICENSE.txt",
        ),
    ];
    for (src_rel, dst_rel) in copies {
        let src = root.join(src_rel);
        let dst = dist.join(dst_rel);
        fs::copy(&src, &dst)
            .map_err(|e| format!("copy {} -> {}: {e}", src.display(), dst.display()))?;
    }

    for required in [
        "index.html",
        "maplibre-bridge.js",
        "opensun_web.js",
        "opensun_web_bg.wasm",
        "vendor/maplibre-gl.js",
        "vendor/maplibre-gl.css",
        "licenses/maplibre-gl-LICENSE.txt",
    ] {
        let p = dist.join(required);
        let meta = fs::metadata(&p).map_err(|e| format!("missing dist/{required}: {e}"))?;
        if meta.len() == 0 {
            return Err(format!("dist/{required} is empty"));
        }
    }

    let wasm_bytes = fs::metadata(dist.join("opensun_web_bg.wasm"))
        .map(|m| m.len())
        .unwrap_or(0);
    println!(
        "Built Rust/WASM web bundle in dist/ (opensun_web_bg.wasm = {:.1} KiB).",
        wasm_bytes as f64 / 1024.0
    );
    Ok(())
}
