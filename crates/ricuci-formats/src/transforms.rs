// SPDX-License-Identifier: AGPL-3.0-or-later
// Ported from the Ricuci converter v0.4.0, packages/core/src/pattern-
// transforms.ts (MIT, same author), in turn a port of pyembroidery
// EmbPattern.py (MIT, see NOTICE).

//! Post-read heuristics that pyembroidery applies (trims, stops, duplicate colours).
//!

use crate::{Command, Record, Thread};

/// Insert trims before sufficiently long jump runs and optionally clip
/// zero-displacement runs (pyembroidery `interpolate_trims`).
///
/// One pass over the input: the trim goes in front of the current jump run
/// and a clipped run is cut off the end, so each record moves at most once.
pub(crate) fn interpolate_trims(
    records: &mut Vec<Record>,
    count: Option<usize>,
    distance: Option<f64>,
    clipping: bool,
) {
    let input = std::mem::take(records);
    let mut out: Vec<Record> = Vec::with_capacity(input.len());
    let (mut x, mut y) = (0.0, 0.0);
    let (mut jumps, mut start, mut dx, mut dy) = (0, 0, 0.0, 0.0);
    let (mut jumping, mut trimmed) = (false, true);
    for r in input {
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
        out.push(r);
        if r.command != Command::Jump {
            continue;
        }
        if !jumping {
            dx = 0.0;
            dy = 0.0;
            jumps = 0;
            start = out.len() - 1;
            jumping = true;
        }
        jumps += 1;
        dx += vx;
        dy += vy;
        if !trimmed
            && (count == Some(jumps) || distance.is_some_and(|d| dx.abs() > d || dy.abs() > d))
        {
            let (px, py) = match start.checked_sub(1).and_then(|i| out.get(i)) {
                Some(p) => (p.x, p.y),
                None => (0.0, 0.0),
            };
            // Only the current jump run follows `start`: the shift is short
            // and happens once per run, because the run is now trimmed.
            out.insert(start, Record::new(px, py, Command::Trim));
            start += 1;
            trimmed = true;
        }
        if clipping && dx == 0.0 && dy == 0.0 {
            out.truncate(start);
        }
    }
    *records = out;
}

/// Convert stops into colour changes, duplicating the current thread.
/// Missing threads stop processing (pyembroidery's `IndexError`).
pub(crate) fn interpolate_stop_as_duplicate_color(
    records: &mut [Record],
    threads: &mut Vec<Thread>,
) {
    let original = std::mem::take(threads);
    let mut out = Vec::with_capacity(original.len());
    // `next` is the original thread at the current position of the list.
    let mut next = 0;
    for r in records.iter_mut() {
        match r.command {
            Command::ColorChange => {
                if let Some(t) = original.get(next) {
                    out.push(t.clone());
                }
                next += 1;
            }
            Command::Stop => {
                let Some(t) = original.get(next) else {
                    break;
                };
                out.push(t.clone());
                r.command = Command::ColorChange;
            }
            _ => {}
        }
    }
    out.extend(original.into_iter().skip(next));
    *threads = out;
}

/// Convert changes to equal RGB threads into stops. Missing threads stop
/// processing (pyembroidery's `IndexError`).
pub(crate) fn interpolate_duplicate_color_as_stop(
    records: &mut [Record],
    threads: &mut Vec<Thread>,
) {
    let original = std::mem::take(threads);
    let mut kept: Vec<Thread> = Vec::with_capacity(original.len());
    // `next` is the original thread at the current position of the list.
    let (mut next, mut init, mut last) = (0, true, None::<usize>);
    for position in 0..records.len() {
        match records[position].command {
            Command::Stitch if init => {
                let mut duplicate = false;
                if last.is_some() && next != 0 {
                    let Some(t) = original.get(next) else {
                        break;
                    };
                    duplicate = kept
                        .last()
                        .is_some_and(|p| p.rgb & 0xffffff == t.rgb & 0xffffff);
                }
                if duplicate {
                    if let Some(n) = last {
                        records[n].command = Command::Stop;
                    }
                } else if let Some(t) = original.get(next) {
                    kept.push(t.clone());
                }
                next += 1;
                init = false;
            }
            Command::ColorChange => {
                init = true;
                last = Some(position);
            }
            _ => {}
        }
    }
    kept.extend(original.into_iter().skip(next));
    *threads = kept;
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
