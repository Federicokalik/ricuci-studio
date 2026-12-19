// SPDX-License-Identifier: AGPL-3.0-or-later

//! `cargo xtask bench [--runs N] [--glass] [--density] [file]`: runs the native app with
//! `--bench` N times (default 5), then prints a table with one row per run and
//! view and a summary per view. Each run must print one `RICUCI_BENCH` line
//! per view. `--glass` measures with the floating glass panels, `--density`
//! with the density map on.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::run::{cargo, status};

const TIMEOUT: Duration = Duration::from_secs(120);
const DEFAULT_RUNS: usize = 5;
const MARKER: &str = "RICUCI_BENCH";
const VIEWS: [&str; 3] = ["realistic", "stitches", "outlines"];

/// One measurement of one view, parsed from a `RICUCI_BENCH` line.
#[derive(Debug, Clone, PartialEq)]
struct Sample {
    view: String,
    stitches: u64,
    frames: u64,
    mean_fps: f64,
    p95_ms: f64,
    cpu_ms: Option<f64>,
    glass: String,
    backend: String,
}

/// Command line options of `bench`.
#[derive(Debug, PartialEq)]
struct Options {
    runs: usize,
    glass: bool,
    density: bool,
    file: Option<String>,
}

/// Runs the frame-rate measurement and prints the tables.
///
/// # Errors
///
/// A message if the arguments are wrong, the build fails, a run fails, times
/// out or does not print exactly one line per view.
pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    let options = parse_args(args)?;

    let mut build = cargo();
    build.args(["build", "--release", "--locked", "-p", "ricuci-app"]);
    status(build, root)?;

    let exe = root
        .join("target")
        .join("release")
        .join(format!("ricuci-app{}", std::env::consts::EXE_SUFFIX));
    let mut runs: Vec<(usize, Sample)> = Vec::new();
    for run in 1..=options.runs {
        eprintln!("bench: run {run} of {}", options.runs);
        let samples = run_once(
            &exe,
            root,
            options.glass,
            options.density,
            options.file.as_deref(),
        )?;
        runs.extend(samples.into_iter().map(|sample| (run, sample)));
    }

    print_table(&runs);
    println!();
    print_summary(&runs);
    Ok(())
}

/// Parses the arguments after `bench`.
///
/// # Errors
///
/// A message for an unknown option, a bad `--runs` value or a second file.
fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut runs = DEFAULT_RUNS;
    let mut glass = false;
    let mut density = false;
    let mut file = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--runs" {
            let value = iter.next().ok_or("`--runs` needs a number")?;
            runs = value
                .parse::<usize>()
                .ok()
                .filter(|n| *n >= 1)
                .ok_or_else(|| format!("`--runs` needs a number of at least 1, got `{value}`"))?;
        } else if arg == "--glass" {
            glass = true;
        } else if arg == "--density" {
            density = true;
        } else if arg.starts_with("--") {
            return Err(format!(
                "unknown option `{arg}`\nusage: cargo xtask bench [--runs N] [--glass] [--density] [file]"
            ));
        } else if file.is_some() {
            return Err(format!("only one file is allowed, got `{arg}` too"));
        } else {
            file = Some(arg.clone());
        }
    }
    Ok(Options {
        runs,
        glass,
        density,
        file,
    })
}

/// Runs the app once with `--bench` and parses its output.
///
/// # Errors
///
/// A message if the app cannot start, exits with an error, times out or its
/// output does not contain exactly one line per view.
fn run_once(
    exe: &Path,
    root: &Path,
    glass: bool,
    density: bool,
    file: Option<&str>,
) -> Result<Vec<Sample>, String> {
    let mut command = Command::new(exe);
    command.arg("--bench");
    if glass {
        command.arg("--glass");
    }
    if density {
        command.arg("--density");
    }
    if let Some(file) = file {
        command.arg(file);
    }
    let mut child = command
        .current_dir(root)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|err| format!("cannot start {}: {err}", exe.display()))?;

    // Read stdout on its own thread, so a full pipe cannot block the app.
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "cannot read the output of the app".to_owned())?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        stdout.read_to_string(&mut text).map(|_| text)
    });

    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(exit)) => {
                if !exit.success() {
                    return Err(format!("the app exited with {exit}"));
                }
                let text = reader
                    .join()
                    .map_err(|_| "the output reader failed".to_owned())?
                    .map_err(|err| format!("cannot read the output of the app: {err}"))?;
                return parse_output(&text);
            }
            Ok(None) if start.elapsed() > TIMEOUT => {
                // Best effort: the run fails either way.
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

/// Parses the stdout of one run: the bench lines, one per view, in view order.
///
/// # Errors
///
/// A message if a bench line is malformed or a view is missing or repeated.
fn parse_output(stdout: &str) -> Result<Vec<Sample>, String> {
    let mut samples = Vec::new();
    for line in stdout.lines() {
        if let Some(sample) = parse_line(line)? {
            samples.push(sample);
        }
    }
    for view in VIEWS {
        let count = samples.iter().filter(|s| s.view == view).count();
        if count != 1 {
            return Err(format!("expected one `{view}` line, found {count}"));
        }
    }
    samples.sort_by_key(|s| VIEWS.iter().position(|view| *view == s.view));
    Ok(samples)
}

/// Parses one stdout line. Lines that are not bench lines give `Ok(None)`.
///
/// # Errors
///
/// A message if a bench line lacks a field or has a malformed value.
fn parse_line(line: &str) -> Result<Option<Sample>, String> {
    let mut words = line.split_whitespace();
    if words.next() != Some(MARKER) {
        return Ok(None);
    }
    let mut fields: HashMap<&str, &str> = HashMap::new();
    for word in words {
        let (key, value) = word
            .split_once('=')
            .ok_or_else(|| format!("bad bench field `{word}`"))?;
        fields.insert(key, value);
    }
    let get = |key: &str| {
        fields
            .get(key)
            .copied()
            .ok_or_else(|| format!("bench line lacks `{key}`: {line}"))
    };

    let view = get("view")?;
    if !VIEWS.contains(&view) {
        return Err(format!("unknown bench view `{view}`"));
    }
    Ok(Some(Sample {
        view: view.to_owned(),
        stitches: parse_int("stitches", get("stitches")?)?,
        frames: parse_int("frames", get("frames")?)?,
        mean_fps: parse_float("mean_fps", get("mean_fps")?)?,
        p95_ms: parse_float("p95_ms", get("p95_ms")?)?,
        cpu_ms: match get("cpu_ms")? {
            "na" => None,
            value => Some(parse_float("cpu_ms", value)?),
        },
        glass: {
            let value = get("glass")?;
            match value {
                "on" | "off" => value.to_owned(),
                _ => return Err(format!("`glass` is not on or off: `{value}`")),
            }
        },
        backend: get("backend")?.to_owned(),
    }))
}

fn parse_int(key: &str, value: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .map_err(|_| format!("`{key}` is not an integer: `{value}`"))
}

fn parse_float(key: &str, value: &str) -> Result<f64, String> {
    value
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("`{key}` is not a finite number: `{value}`"))
}

/// Median of `values`, the mean of the two middle values for an even count.
fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    if n == 0 {
        return f64::NAN;
    }
    let hi = n / 2;
    if n % 2 == 1 {
        sorted[hi]
    } else {
        (sorted[hi - 1] + sorted[hi]) / 2.0
    }
}

/// Per-view summary over all runs.
#[derive(Debug, PartialEq)]
struct Summary {
    view: &'static str,
    min_fps: f64,
    median_fps: f64,
    max_p95_ms: f64,
}

fn summarize(runs: &[(usize, Sample)]) -> Vec<Summary> {
    VIEWS
        .iter()
        .map(|&view| {
            let fps: Vec<f64> = runs
                .iter()
                .filter(|(_, s)| s.view == view)
                .map(|(_, s)| s.mean_fps)
                .collect();
            let max_p95_ms = runs
                .iter()
                .filter(|(_, s)| s.view == view)
                .map(|(_, s)| s.p95_ms)
                .fold(f64::NEG_INFINITY, f64::max);
            Summary {
                view,
                min_fps: fps.iter().copied().fold(f64::INFINITY, f64::min),
                median_fps: median(&fps),
                max_p95_ms,
            }
        })
        .collect()
}

fn cpu_cell(value: Option<f64>) -> String {
    value.map_or_else(|| "na".to_owned(), |v| v.to_string())
}

fn print_table(runs: &[(usize, Sample)]) {
    println!("| run | view | stitches | frames | mean fps | p95 ms | cpu ms | glass | backend |");
    println!("|---|---|---|---|---|---|---|---|---|");
    for (run, s) in runs {
        println!(
            "| {run} | {} | {} | {} | {} | {} | {} | {} | {} |",
            s.view,
            s.stitches,
            s.frames,
            s.mean_fps,
            s.p95_ms,
            cpu_cell(s.cpu_ms),
            s.glass,
            s.backend
        );
    }
}

fn print_summary(runs: &[(usize, Sample)]) {
    let summary = summarize(runs);
    println!("| view | min mean fps | median mean fps | max p95 ms |");
    println!("|---|---|---|---|");
    for s in &summary {
        println!(
            "| {} | {} | {:.2} | {} |",
            s.view, s.min_fps, s.median_fps, s.max_p95_ms
        );
    }
    for s in &summary {
        println!("bench: {} min {} fps", s.view, s.min_fps);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REALISTIC: &str = "RICUCI_BENCH view=realistic stitches=50000 frames=6863 mean_fps=1372.8 p95_ms=1.26 cpu_ms=0.44 backend=vulkan glass=off";

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| (*v).to_owned()).collect()
    }

    #[test]
    fn parses_a_valid_line() {
        let sample = parse_line(REALISTIC)
            .expect("valid line")
            .expect("bench line");
        assert_eq!(
            sample,
            Sample {
                view: "realistic".to_owned(),
                stitches: 50_000,
                frames: 6863,
                mean_fps: 1372.8,
                p95_ms: 1.26,
                cpu_ms: Some(0.44),
                glass: "off".to_owned(),
                backend: "vulkan".to_owned(),
            }
        );
    }

    #[test]
    fn cpu_ms_na_is_none() {
        let line = "RICUCI_BENCH view=stitches stitches=50000 frames=7305 mean_fps=1461.2 p95_ms=1.13 cpu_ms=na backend=vulkan glass=on";
        let sample = parse_line(line).expect("valid line").expect("bench line");
        assert_eq!(sample.cpu_ms, None);
        assert_eq!(sample.glass, "on");
        assert_eq!(sample.view, "stitches");
    }

    #[test]
    fn missing_field_is_an_error() {
        let line = "RICUCI_BENCH view=realistic stitches=50000 frames=6863 mean_fps=1372.8 p95_ms=1.26 cpu_ms=0.44 glass=off";
        let err = parse_line(line).expect_err("missing backend");
        assert!(err.contains("backend"), "{err}");
        let bad_glass = "RICUCI_BENCH view=realistic stitches=50000 frames=6863 mean_fps=1372.8 p95_ms=1.26 cpu_ms=0.44 backend=vulkan glass=maybe";
        assert!(parse_line(bad_glass).is_err());
    }

    #[test]
    fn unrelated_lines_are_ignored() {
        assert_eq!(parse_line("Compiling ricuci-app v0.1.0"), Ok(None));
        assert_eq!(parse_line(""), Ok(None));
        assert_eq!(parse_line("RICUCI_BENCHX view=x"), Ok(None));
    }

    #[test]
    fn output_needs_one_line_per_view() {
        let stdout = format!(
            "wgpu: adapter ready\n{REALISTIC}\n\
             RICUCI_BENCH view=stitches stitches=50000 frames=7305 mean_fps=1461.2 p95_ms=1.13 cpu_ms=0.42 backend=vulkan glass=off\n\
             RICUCI_BENCH view=outlines stitches=50000 frames=7170 mean_fps=1434.3 p95_ms=1.14 cpu_ms=na backend=vulkan glass=off\n\
             closing\n"
        );
        let samples = parse_output(&stdout).expect("three views");
        let views: Vec<&str> = samples.iter().map(|s| s.view.as_str()).collect();
        assert_eq!(views, ["realistic", "stitches", "outlines"]);

        let missing = format!("{REALISTIC}\n");
        assert!(parse_output(&missing).is_err());
    }

    #[test]
    fn args_default_and_explicit() {
        assert_eq!(
            parse_args(&[]),
            Ok(Options {
                runs: 5,
                glass: false,
                density: false,
                file: None
            })
        );
        assert_eq!(
            parse_args(&strings(&["--runs", "2", "scene.ric"])),
            Ok(Options {
                runs: 2,
                glass: false,
                density: false,
                file: Some("scene.ric".to_owned())
            })
        );
        assert_eq!(
            parse_args(&strings(&["--glass", "--density", "--runs", "1"])),
            Ok(Options {
                runs: 1,
                glass: true,
                density: true,
                file: None
            })
        );
        assert!(parse_args(&strings(&["--runs", "0"])).is_err());
        assert!(parse_args(&strings(&["--runs"])).is_err());
        assert!(parse_args(&strings(&["--fast"])).is_err());
        assert!(parse_args(&strings(&["a.ric", "b.ric"])).is_err());
    }

    #[test]
    fn median_of_odd_and_even_counts() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), 2.5);
        assert_eq!(median(&[7.0]), 7.0);
    }
}
