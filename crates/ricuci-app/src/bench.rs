// SPDX-License-Identifier: AGPL-3.0-or-later

//! The automatic frame-rate measurement (ADR 0012, point 7).
//!
//! `--bench [file]` on the desktop and `?bench` in the browser: the canvas
//! follows a fixed camera path for [`BenchOptions::seconds_per_view`] in each
//! view and prints one `RICUCI_BENCH` line per view.
//!
//! The run is a small state machine advanced by the canvas once per frame with
//! the time of the frame (`egui::InputState::time`). Each view starts with
//! [`WARMUP_S`] seconds of warm-up, which are not measured, and then measures
//! for [`BenchOptions::seconds_per_view`] seconds. The statistics keep every
//! measured frame, not only the last [`crate::frame_stats::WINDOW`].

use crate::bench_design;
use crate::frame_stats::FrameStats;
use crate::view::ViewMode;

/// Seconds of warm-up before the measured part of each view.
const WARMUP_S: f64 = 0.5;

/// What to measure.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchOptions {
    /// Stitches of the synthetic design, used when no file is open.
    pub stitches: usize,
    /// Seconds of camera path in each view.
    pub seconds_per_view: f64,
    /// Measure with the floating glass panels (`--glass`, `?glass`; P5).
    pub glass: bool,
    /// Measure with the density map on (`--density`, `?density`; P6).
    pub density: bool,
    /// Measure with this fabric under the synthetic design (`--fabric denim`,
    /// `?fabric=denim`; P8).
    pub fabric: Option<ricuci_doc::Fabric>,
}

impl Default for BenchOptions {
    fn default() -> Self {
        Self {
            stitches: bench_design::STITCHES,
            seconds_per_view: 5.0,
            glass: false,
            density: false,
            fabric: None,
        }
    }
}

/// One frame of the measurement: what to draw and what ended on this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchStep {
    /// The view to draw on this frame.
    pub view: ViewMode,
    /// Seconds since the start of `view`, warm-up included. The camera path is a
    /// function of this time.
    pub view_time: f64,
    /// Whether this frame is inside the measured part of `view`.
    pub measuring: bool,
    /// Whether every view is done.
    pub finished: bool,
    /// The `RICUCI_BENCH` line of a view that finished on this frame, if any.
    /// When a view finishes and the next one starts, `view` is the next view
    /// and `line` names the view that just ended.
    pub line: Option<String>,
}

/// A measurement in progress.
#[derive(Debug, Clone, PartialEq)]
pub struct BenchRun {
    options: BenchOptions,
    started: bool,
    finished: bool,
    /// Index in [`ViewMode::ALL`] of the current view.
    view_index: usize,
    /// Time at which the current view started, in seconds.
    view_start: f64,
    /// Measured frames of the current view.
    stats: FrameStats,
    /// Time of the last reported step, for the finished state.
    last_view_time: f64,
}

impl BenchRun {
    /// A measurement that has not started yet.
    #[must_use]
    pub fn new(options: BenchOptions) -> Self {
        Self {
            options,
            started: false,
            finished: false,
            view_index: 0,
            view_start: 0.0,
            stats: FrameStats::with_window(usize::MAX),
            last_view_time: 0.0,
        }
    }

    /// The options of the measurement.
    #[must_use]
    pub fn options(&self) -> &BenchOptions {
        &self.options
    }

    /// Whether every view has been measured.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Advances the measurement to the frame that starts at `time` (seconds
    /// since the start of the app).
    ///
    /// `cpu_s` is the CPU time of the previous frame, as in
    /// [`FrameStats::push`]; `stitches` is the figure of the `RICUCI_BENCH`
    /// line, and `backend` is the name of the rendering backend.
    pub fn advance(
        &mut self,
        time: f64,
        cpu_s: Option<f32>,
        stitches: usize,
        backend: &str,
    ) -> BenchStep {
        let current = self.current_view();
        if self.finished {
            return BenchStep {
                view: current,
                view_time: self.last_view_time,
                measuring: false,
                finished: true,
                line: None,
            };
        }

        if !self.started {
            self.started = true;
            self.view_start = time;
            self.stats = FrameStats::with_window(usize::MAX);
            self.view_index = 0;
            self.last_view_time = 0.0;
            return BenchStep {
                view: ViewMode::ALL[0],
                view_time: 0.0,
                measuring: false,
                finished: false,
                line: None,
            };
        }

        let elapsed = time - self.view_start;
        let elapsed = if elapsed.is_finite() {
            elapsed.max(0.0)
        } else {
            0.0
        };
        let view_total = WARMUP_S + self.options.seconds_per_view.max(0.0);

        if elapsed < WARMUP_S {
            self.last_view_time = elapsed;
            return BenchStep {
                view: current,
                view_time: elapsed,
                measuring: false,
                finished: false,
                line: None,
            };
        }

        if elapsed < view_total {
            self.stats.push(time, cpu_s);
            self.last_view_time = elapsed;
            return BenchStep {
                view: current,
                view_time: elapsed,
                measuring: true,
                finished: false,
                line: None,
            };
        }

        let mut line = format_line(current, stitches, &self.stats, backend, self.options.glass);
        if self.options.density {
            line.push_str(" density=on");
        }
        emit_line(&line);

        if self.view_index + 1 >= ViewMode::ALL.len() {
            self.finished = true;
            self.last_view_time = view_total;
            return BenchStep {
                view: current,
                view_time: view_total,
                measuring: false,
                finished: true,
                line: Some(line),
            };
        }

        self.view_index += 1;
        self.view_start = time;
        self.stats = FrameStats::with_window(usize::MAX);
        self.last_view_time = 0.0;
        BenchStep {
            view: ViewMode::ALL[self.view_index],
            view_time: 0.0,
            measuring: false,
            finished: false,
            line: Some(line),
        }
    }

    fn current_view(&self) -> ViewMode {
        ViewMode::ALL
            .get(self.view_index)
            .copied()
            .unwrap_or(ViewMode::Outlines)
    }
}

/// The `RICUCI_BENCH` line of `view`: English machine format, not user text.
#[must_use]
pub fn format_line(
    view: ViewMode,
    stitches: usize,
    stats: &FrameStats,
    backend: &str,
    glass: bool,
) -> String {
    let view_name = match view {
        ViewMode::Realistic => "realistic",
        ViewMode::Stitches => "stitches",
        ViewMode::Outlines => "outlines",
    };
    let mean_fps = stats
        .mean_fps()
        .map_or_else(|| "0.0".to_owned(), |v| format!("{v:.1}"));
    let p95_ms = stats
        .p95_frame_ms()
        .map_or_else(|| "0.00".to_owned(), |v| format!("{v:.2}"));
    let cpu_ms = stats
        .cpu_ms()
        .map_or_else(|| "na".to_owned(), |v| format!("{v:.2}"));
    let glass = if glass { "on" } else { "off" };
    format!(
        "RICUCI_BENCH view={view_name} stitches={stitches} frames={} mean_fps={mean_fps} p95_ms={p95_ms} cpu_ms={cpu_ms} backend={backend} glass={glass}",
        stats.len()
    )
}

#[cfg(target_arch = "wasm32")]
fn emit_line(line: &str) {
    log::info!("{line}");
}

#[cfg(not(target_arch = "wasm32"))]
fn emit_line(line: &str) {
    println!("{line}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_views_run_in_order_with_one_line_each() {
        let options = BenchOptions {
            stitches: 50_000,
            seconds_per_view: 0.2,
            glass: false,
            density: false,
            fabric: None,
        };
        let mut run = BenchRun::new(options);
        let mut lines = Vec::new();
        let mut seen = Vec::new();
        let mut t = 0.0;
        let step = 0.02;
        loop {
            let result = run.advance(t, Some(0.002), 50_000, "vulkan");
            if seen.last() != Some(&result.view) {
                seen.push(result.view);
            }
            if let Some(line) = result.line {
                lines.push(line);
            }
            if result.finished {
                break;
            }
            t += step;
            assert!(t < 20.0, "the run did not finish");
        }
        assert_eq!(seen, ViewMode::ALL);
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("RICUCI_BENCH view=realistic "));
        assert!(lines[1].starts_with("RICUCI_BENCH view=stitches "));
        assert!(lines[2].starts_with("RICUCI_BENCH view=outlines "));
        assert!(run.is_finished());
    }

    #[test]
    fn warmup_frames_are_not_measured() {
        let options = BenchOptions {
            stitches: 100,
            seconds_per_view: 0.2,
            glass: false,
            density: false,
            fabric: None,
        };
        let mut run = BenchRun::new(options);
        // Start, then warm-up frames, then measured frames until the end of the
        // first view (warm-up 0.5 + measure 0.2 = 0.7).
        let mut measured = 0;
        for i in 0..36 {
            let t = f64::from(i) * 0.02;
            let step = run.advance(t, None, 100, "gl");
            if step.view == ViewMode::Realistic && step.measuring {
                measured += 1;
            }
            if step
                .line
                .as_deref()
                .is_some_and(|l| l.contains("view=realistic"))
            {
                // 0.50 .. 0.68 is 10 measured frames, 9 intervals recorded.
                assert_eq!(measured, 10);
                assert!(
                    step.line
                        .as_deref()
                        .is_some_and(|l| l.contains("frames=9 "))
                );
                return;
            }
        }
        panic!("the first view did not finish");
    }

    #[test]
    fn the_line_has_the_machine_format() {
        let mut stats = FrameStats::with_window(usize::MAX);
        for i in 0..=10 {
            stats.push(f64::from(i) * 0.020, Some(0.002));
        }
        assert_eq!(
            format_line(ViewMode::Stitches, 50_000, &stats, "vulkan", false),
            "RICUCI_BENCH view=stitches stitches=50000 frames=10 mean_fps=50.0 p95_ms=20.00 cpu_ms=2.00 backend=vulkan glass=off"
        );
        assert!(
            format_line(ViewMode::Stitches, 50_000, &stats, "vulkan", true)
                .ends_with(" backend=vulkan glass=on")
        );

        let mut no_cpu = FrameStats::with_window(usize::MAX);
        for i in 0..=10 {
            no_cpu.push(f64::from(i) * 0.020, None);
        }
        assert!(
            format_line(ViewMode::Outlines, 7, &no_cpu, "webgpu", false).contains(" cpu_ms=na ")
        );
    }
}
