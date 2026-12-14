// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask smoke`: starts the native app with `--smoke`. The app closes
//! itself after a few frames; a crash, an error or a timeout fails the step.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::run::{cargo, status};

const TIMEOUT: Duration = Duration::from_secs(120);

/// Builds and runs the app.
///
/// # Errors
///
/// A message if the build fails, the app fails or it does not close in time.
pub fn run(root: &Path) -> Result<(), String> {
    let mut build = cargo();
    build.args(["build", "--locked", "-p", "ricuci-app"]);
    status(build, root)?;

    let exe = root
        .join("target")
        .join("debug")
        .join(format!("ricuci-app{}", std::env::consts::EXE_SUFFIX));
    let start = Instant::now();
    let mut child = std::process::Command::new(&exe)
        .arg("--smoke")
        .current_dir(root)
        .spawn()
        .map_err(|err| format!("cannot start {}: {err}", exe.display()))?;

    loop {
        match child.try_wait() {
            Ok(Some(exit)) if exit.success() => {
                println!("smoke: ok ({:.1} s)", start.elapsed().as_secs_f32());
                return Ok(());
            }
            Ok(Some(exit)) => return Err(format!("the app exited with {exit}")),
            Ok(None) if start.elapsed() > TIMEOUT => {
                // Best effort: the step fails either way.
                let _ = child.kill();
                return Err(format!(
                    "the app did not close within {} s",
                    TIMEOUT.as_secs()
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(err) => return Err(format!("cannot wait for the app: {err}")),
        }
    }
}
