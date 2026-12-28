mod architecture;
mod licenses;
mod serve;
mod web;

use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

pub fn repo_root() -> PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("xtask lives under crates/xtask")
        .to_path_buf()
}

pub fn find_rustup_cargo() -> PathBuf {
    let brew_rustup = Path::new("/opt/homebrew/opt/rustup/bin/cargo");
    if brew_rustup.is_file() {
        return brew_rustup.to_path_buf();
    }
    if let Ok(home) = env::var("HOME") {
        let cargo_home_bin = Path::new(&home).join(".cargo/bin/cargo");
        if cargo_home_bin.is_file() {
            return cargo_home_bin;
        }
    }
    PathBuf::from("cargo")
}

pub fn configure_rustup_env(cmd: &mut Command) {
    let brew_rustup_bin = Path::new("/opt/homebrew/opt/rustup/bin");
    if brew_rustup_bin.is_dir() {
        let current = env::var("PATH").unwrap_or_default();
        cmd.env("PATH", format!("{}:{current}", brew_rustup_bin.display()));
    }
}

fn run_cmd(program: &Path, args: &[&str], root: &Path) -> Result<(), String> {
    let mut cmd = Command::new(program);
    configure_rustup_env(&mut cmd);
    let status = cmd
        .args(args)
        .current_dir(root)
        .status()
        .map_err(|e| format!("failed to spawn {}: {e}", program.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "command `{} {}` exited with {status}",
            program.display(),
            args.join(" ")
        ))
    }
}

fn verify_all(root: &Path) -> Result<(), String> {
    architecture::check_architecture(root)?;
    licenses::check_licenses(root, false)?;

    let cargo = find_rustup_cargo();
    run_cmd(
        &cargo,
        &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
        root,
    )?;
    run_cmd(
        &cargo,
        &[
            "clippy",
            "--package",
            "opensun-web",
            "--target",
            "wasm32-unknown-unknown",
            "--",
            "-D",
            "warnings",
        ],
        root,
    )?;
    run_cmd(&cargo, &["test", "--workspace"], root)?;
    web::build_web(root)?;
    Ok(())
}

fn main() -> ExitCode {
    let root = repo_root();
    let args: Vec<String> = env::args().skip(1).collect();
    let subcmd = args.first().map(String::as_str).unwrap_or("help");

    let result = match subcmd {
        "check-architecture" => architecture::check_architecture(&root),
        "check-licenses" => {
            let write = args.iter().any(|a| a == "--write");
            licenses::check_licenses(&root, write)
        }
        "build-web" => web::build_web(&root),
        "serve" => {
            let mut port: u16 = 4173;
            let mut dir = root.join("dist");
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--port" if i + 1 < args.len() => {
                        port = args[i + 1].parse().unwrap_or(4173);
                        i += 2;
                    }
                    "--dir" if i + 1 < args.len() => {
                        dir = PathBuf::from(&args[i + 1]);
                        i += 2;
                    }
                    _ => i += 1,
                }
            }
            serve::serve_static(&dir, port)
        }
        "verify" => verify_all(&root),
        _ => {
            println!(
                "Usage: cargo xtask <check-architecture | check-licenses [--write] | build-web | serve [--port PORT] | verify>"
            );
            Ok(())
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("xtask {subcmd} failed:\n{err}");
            ExitCode::FAILURE
        }
    }
}
