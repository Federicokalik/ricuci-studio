// SPDX-License-Identifier: AGPL-3.0-or-later

//! Frame times for the frame counter and the measurement (ADR 0012, point 7).
//!
//! Times come from `egui::InputState::time`, which works in the browser too
//! (`std::time::Instant` does not exist in `wasm32-unknown-unknown`). The CPU
//! time comes from `eframe::IntegrationInfo::cpu_usage`, when the platform
//! gives it.

use std::collections::VecDeque;

/// Frames kept for the figures.
pub const WINDOW: usize = 240;

/// The last [`WINDOW`] frames.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FrameStats {
    last_time: Option<f64>,
    /// Interval between frames, in milliseconds.
    frames_ms: VecDeque<f64>,
    /// CPU time per frame, in milliseconds.
    cpu_ms: VecDeque<f64>,
}

impl FrameStats {
    /// No frame yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the frame that starts at `time` (seconds since the start of the
    /// app) and the CPU time of the previous frame, in seconds, if known.
    ///
    /// The first call only sets the clock. A time that does not move forward
    /// restarts it.
    pub fn push(&mut self, time: f64, cpu_s: Option<f32>) {
        if let Some(last) = self.last_time {
            let dt = time - last;
            if dt.is_finite() && dt > 0.0 {
                keep(&mut self.frames_ms, dt * 1000.0);
            }
        }
        self.last_time = Some(time);
        if let Some(cpu) = cpu_s.map(f64::from).filter(|c| c.is_finite() && *c >= 0.0) {
            keep(&mut self.cpu_ms, cpu * 1000.0);
        }
    }

    /// Frames measured.
    #[must_use]
    pub fn len(&self) -> usize {
        self.frames_ms.len()
    }

    /// `true` before the second frame.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.frames_ms.is_empty()
    }

    /// Forgets every frame, as after a change of view.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Frames per second over the window: frames divided by their total time.
    #[must_use]
    pub fn mean_fps(&self) -> Option<f64> {
        let total: f64 = self.frames_ms.iter().sum();
        (total > 0.0).then(|| self.frames_ms.len() as f64 * 1000.0 / total)
    }

    /// The frame time that 95 % of the frames do not exceed, in milliseconds.
    #[must_use]
    pub fn p95_frame_ms(&self) -> Option<f64> {
        if self.frames_ms.is_empty() {
            return None;
        }
        let mut sorted: Vec<f64> = self.frames_ms.iter().copied().collect();
        sorted.sort_by(f64::total_cmp);
        // Nearest rank: the smallest value with at least 95 % of the frames
        // at or below it.
        let rank = (sorted.len() * 95).div_ceil(100).max(1);
        sorted.get(rank - 1).copied()
    }

    /// Mean CPU time per frame, in milliseconds.
    #[must_use]
    pub fn cpu_ms(&self) -> Option<f64> {
        (!self.cpu_ms.is_empty())
            .then(|| self.cpu_ms.iter().sum::<f64>() / self.cpu_ms.len() as f64)
    }
}

fn keep(values: &mut VecDeque<f64>, value: f64) {
    if values.len() == WINDOW {
        values.pop_front();
    }
    values.push_back(value);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_frames_give_their_rate() {
        let mut stats = FrameStats::new();
        for i in 0..=100 {
            stats.push(f64::from(i) * 0.016, Some(0.002));
        }
        assert_eq!(stats.len(), 100);
        let fps = stats.mean_fps().unwrap();
        assert!((fps - 62.5).abs() < 1e-9, "{fps}");
        assert!((stats.p95_frame_ms().unwrap() - 16.0).abs() < 1e-9);
        assert!((stats.cpu_ms().unwrap() - 2.0).abs() < 1e-6);
    }

    #[test]
    fn the_95th_percentile_sees_slow_frames() {
        let mut stats = FrameStats::new();
        let mut t = 0.0;
        stats.push(t, None);
        for i in 0..100 {
            t += if i < 90 { 0.010 } else { 0.050 };
            stats.push(t, None);
        }
        assert!((stats.p95_frame_ms().unwrap() - 50.0).abs() < 1e-6);
        assert_eq!(stats.cpu_ms(), None);
    }

    #[test]
    fn only_the_last_window_counts() {
        let mut stats = FrameStats::new();
        for i in 0..1000 {
            stats.push(f64::from(i) * 0.020, None);
        }
        assert_eq!(stats.len(), WINDOW);
        assert!((stats.mean_fps().unwrap() - 50.0).abs() < 1e-6);
    }

    #[test]
    fn time_going_back_restarts_the_clock() {
        let mut stats = FrameStats::new();
        stats.push(5.0, None);
        stats.push(4.0, None);
        stats.push(4.010, None);
        assert_eq!(stats.len(), 1);
        assert!(stats.mean_fps().unwrap() > 99.0);
        stats.clear();
        assert!(stats.is_empty());
        assert_eq!(stats.mean_fps(), None);
    }
}
