// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask gate`: every check that must pass before a delivery (ADR 0004).
//!
//! All steps run, even after a failure, and a summary closes the output.

use std::path::Path;
use std::process::Command;
use std::time::Instant;

use crate::boundaries::CORE;
use crate::run::{cargo, require, status};
use crate::{boundaries, clean_room, spdx};

const WASM_TARGET: &str = "wasm32-unknown-unknown";

type Step = Box<dyn Fn(&Path) -> Result<(), String>>;

fn cargo_step(args: Vec<String>) -> Step {
    Box::new(move |root| {
        let mut command = cargo();
        command.args(&args);
        status(command, root)
    })
}

fn with_packages(mut args: Vec<String>, packages: &[&str]) -> Vec<String> {
    for p in packages {
        args.push("-p".into());
        args.push((*p).into());
    }
    args
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn steps() -> Vec<(&'static str, Step)> {
    let mut wasm_packages: Vec<&str> = CORE.to_vec();
    wasm_packages.push("ricuci-app");
    wasm_packages.push("ricuci-worker");

    let mut clippy_wasm = with_packages(
        strings(&["clippy", "--locked", "--target", WASM_TARGET]),
        &wasm_packages,
    );
    clippy_wasm.extend(strings(&["--", "-D", "warnings"]));

    vec![
        ("fmt", cargo_step(strings(&["fmt", "--all", "--check"]))),
        (
            "clippy",
            cargo_step(strings(&[
                "clippy",
                "--workspace",
                "--all-targets",
                "--locked",
                "--",
                "-D",
                "warnings",
            ])),
        ),
        ("clippy-wasm", cargo_step(clippy_wasm)),
        (
            "test",
            cargo_step(strings(&["test", "--workspace", "--locked"])),
        ),
        (
            "wasm-core",
            cargo_step(with_packages(
                strings(&["build", "--locked", "--target", WASM_TARGET]),
                &CORE,
            )),
        ),
        ("boundaries", Box::new(boundaries::run)),
        ("clean-room", Box::new(clean_room::run)),
        ("spdx", Box::new(spdx::run)),
        (
            "deny",
            Box::new(|root| {
                require(
                    "cargo-deny",
                    &["--version"],
                    "cargo install cargo-deny --locked",
                )?;
                let mut command = cargo();
                command.args(["deny", "--locked", "check"]);
                status(command, root)
            }),
        ),
        ("gitleaks", Box::new(gitleaks)),
    ]
}

/// History, staged and unstaged changes.
fn gitleaks(root: &Path) -> Result<(), String> {
    require(
        "gitleaks",
        &["version"],
        "scoop install gitleaks (Windows) or https://github.com/gitleaks/gitleaks/releases",
    )?;
    for extra in [&[][..], &["--staged"][..], &["--pre-commit"][..]] {
        let mut command = Command::new("gitleaks");
        command
            .args(["git", "--no-banner", "--redact", "--log-level", "warn"])
            .args(extra)
            .arg(".");
        status(command, root)?;
    }
    Ok(())
}

/// `cargo xtask gate`.
///
/// # Errors
///
/// The names of the failed steps.
pub fn run(root: &Path) -> Result<(), String> {
    let mut results = Vec::new();
    for (name, step) in steps() {
        println!("\n=== gate: {name} ===");
        let start = Instant::now();
        let outcome = step(root);
        if let Err(message) = &outcome {
            eprintln!("{message}");
        }
        results.push((name, outcome.is_ok(), start.elapsed().as_secs_f32()));
    }

    println!("\n=== gate: summary ===");
    for (name, ok, secs) in &results {
        println!(
            "{:<12} {:<4} {secs:>6.1} s",
            name,
            if *ok { "ok" } else { "FAIL" }
        );
    }
    let failed: Vec<&str> = results
        .iter()
        .filter(|(_, ok, _)| !ok)
        .map(|(name, _, _)| *name)
        .collect();
    if failed.is_empty() {
        println!("gate: green");
        Ok(())
    } else {
        Err(format!("gate: red ({})", failed.join(", ")))
    }
}
