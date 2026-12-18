// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/pattern-transforms.ts (MIT, same
// author), in turn a port of pyembroidery EmbPattern.py (MIT, see NOTICE).

//! Post-read heuristics that pyembroidery applies (trims, stops, duplicate colours).
//!
#![allow(dead_code)] // Used by format readers and writers as they are ported.

use crate::{Command, Record, Thread};

/// Insert trims before sufficiently long jump runs and optionally clip zero-displacement runs.
pub(crate) fn interpolate_trims(
    records: &mut Vec<Record>,
    count: Option<usize>,
    distance: Option<f64>,
    clipping: bool,
) {
    let (mut i, mut x, mut y) = (0, 0.0, 0.0);
    let (mut jumps, mut start, mut dx, mut dy) = (0, 0, 0.0, 0.0);
    let (mut jumping, mut trimmed) = (false, true);
    while i < records.len() {
        let r = records[i];
        let (vx, vy) = (r.x - x, r.y - y);
        x = r.x;
        y = r.y;
        match r.command {
            Command::Stitch => {
                trimmed = false;
                jumping = false;
            }
            Command::ColorChange | Command::Trim => {
                trimmed = true;
                jumping = false;
            }
            _ => {}
        }
        if r.command == Command::Jump {
            if !jumping {
                dx = 0.0;
                dy = 0.0;
                jumps = 0;
                start = i;
                jumping = true;
            }
            jumps += 1;
            dx += vx;
            dy += vy;
            if !trimmed
                && (count == Some(jumps) || distance.is_some_and(|d| dx.abs() > d || dy.abs() > d))
            {
                let (px, py) = if start == 0 {
                    (0.0, 0.0)
                } else {
                    (records[start - 1].x, records[start - 1].y)
                };
                records.insert(start, Record::new(px, py, Command::Trim));
                start += 1;
                i += 1;
                trimmed = true;
            }
            if clipping && dx == 0.0 && dy == 0.0 {
                records.drain(start..=i);
                i = start;
                continue;
            }
        }
        i += 1;
    }
}

/// Convert stops into colour changes, duplicating the current thread. Missing threads stop processing.
pub(crate) fn interpolate_stop_as_duplicate_color(
    records: &mut [Record],
    threads: &mut Vec<Thread>,
) {
    let mut index = 0;
    for r in records {
        match r.command {
            Command::ColorChange => index += 1,
            Command::Stop => {
                let Some(t) = threads.get(index).cloned() else {
                    return;
                };
                threads.insert(index, t);
                r.command = Command::ColorChange;
                index += 1;
            }
            _ => {}
        }
    }
}

/// Convert changes to equal RGB threads into stops. Missing threads stop processing.
pub(crate) fn interpolate_duplicate_color_as_stop(
    records: &mut [Record],
    threads: &mut Vec<Thread>,
) {
    let (mut index, mut init, mut last) = (0, true, None::<usize>);
    for position in 0..records.len() {
        match records[position].command {
            Command::Stitch if init => {
                let duplicate = if last.is_some() && index != 0 {
                    let Some(t) = threads.get(index) else {
                        return;
                    };
                    threads[index - 1].rgb & 0xffffff == t.rgb & 0xffffff
                } else {
                    false
                };
                if duplicate {
                    threads.remove(index);
                    if let Some(n) = last {
                        records[n].command = Command::Stop;
                    }
                } else {
                    index += 1;
                }
                init = false;
            }
            Command::ColorChange => {
                init = true;
                last = Some(position);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_thread_round_trip() {
        let mut records = vec![
            Record::new(0.0, 0.0, Command::Stitch),
            Record::new(0.0, 0.0, Command::Stop),
            Record::new(1.0, 0.0, Command::Stitch),
        ];
        let original = records.clone();
        let mut threads = vec![Thread::rgb(0x123456)];
        interpolate_stop_as_duplicate_color(&mut records, &mut threads);
        assert_eq!(threads.len(), 2);
        assert_eq!(records[1].command, Command::ColorChange);
        interpolate_duplicate_color_as_stop(&mut records, &mut threads);
        assert_eq!(records, original);
        assert_eq!(threads.len(), 1);
    }
    #[test]
    fn trim_before_jump_run() {
        let mut r = vec![
            Record::new(1.0, 0.0, Command::Stitch),
            Record::new(2.0, 0.0, Command::Jump),
            Record::new(3.0, 0.0, Command::Jump),
        ];
        interpolate_trims(&mut r, Some(2), None, true);
        assert_eq!(r[1], Record::new(1.0, 0.0, Command::Trim));
    }
}
