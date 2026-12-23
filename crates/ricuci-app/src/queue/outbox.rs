// SPDX-License-Identifier: AGPL-3.0-or-later

//! The saves of the browser store on their way to IndexedDB.
//!
//! - One save at a time: a change made while one runs waits, and the next
//!   save carries the whole state of that moment.
//! - The operations on the copies stay in the list, in order, until a save
//!   that carried them is confirmed: a failed save never loses one.
//! - After a failure with newer changes waiting, the next save tries again
//!   with everything. With none waiting, the store goes back to the last
//!   confirmed state.
//! - The states kept here hold the jobs, never the bytes of their copies.
//!
//! No browser here: the tests run on the desktop.

use std::sync::Arc;

use super::archive::{self, MAX_ID, Seen, StoreData};

/// An operation on the copies store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CopyOp {
    /// Saves a new copy, never over another one.
    Put(Arc<[u8]>),
    /// Removes the copy.
    Delete,
}

/// One save.
#[derive(Debug)]
pub(super) struct Request {
    /// The text of the archive.
    pub(super) text: String,
    /// The operations on the copies, in order.
    pub(super) ops: Vec<(u64, CopyOp)>,
    /// The archive the database must still hold.
    pub(super) expected: Seen,
}

/// How a save ended; nothing was written unless it is [`Self::Saved`].
#[derive(Debug, PartialEq, Eq)]
pub(super) enum SaveResult {
    /// Written and committed.
    Saved,
    /// The database refused it.
    Failed,
    /// The archive is not the expected one: another window wrote it.
    Changed,
    /// The id of a new copy is taken; `used` are the ids with a copy.
    Taken {
        /// The taken id.
        job: u64,
        /// Every id with a copy.
        used: Vec<u64>,
    },
}

/// What the store does after an answer.
#[derive(Debug)]
pub(super) enum Outcome {
    /// Nothing, or the next save.
    Continue,
    /// Shows the error and goes back to this state.
    Restore(StoreData),
    /// Reads the archive again.
    Reload,
}

#[derive(Debug)]
struct Flight {
    data: StoreData,
    seen: Seen,
    ops: usize,
}

/// See the module rules.
#[derive(Debug, Default)]
pub(super) struct Outbox {
    confirmed: StoreData,
    seen: Seen,
    ops: Vec<(u64, CopyOp)>,
    waiting: bool,
    flight: Option<Flight>,
}

impl Outbox {
    /// Starts from an archive just read.
    pub(super) fn reset(&mut self, confirmed: StoreData, seen: Seen) {
        *self = Self {
            confirmed,
            seen,
            ..Self::default()
        };
    }

    /// The store changed, with these operations on the copies.
    pub(super) fn change(&mut self, ops: impl IntoIterator<Item = (u64, CopyOp)>) {
        self.ops.extend(ops);
        self.waiting = true;
    }

    /// The copy of `job` that is not confirmed yet.
    pub(super) fn copy(&self, job: u64) -> Option<Arc<[u8]>> {
        self.ops
            .iter()
            .rev()
            .find(|(id, _)| *id == job)
            .and_then(|(_, op)| match op {
                CopyOp::Put(bytes) => Some(Arc::clone(bytes)),
                CopyOp::Delete => None,
            })
    }

    /// The next save of the state `current`, when one is due.
    pub(super) fn next(&mut self, current: &StoreData) -> Option<Request> {
        if self.flight.is_some() || !self.waiting {
            return None;
        }
        let text = archive::encode(current)?;
        self.waiting = false;
        self.flight = Some(Flight {
            data: current.clone(),
            seen: Some(archive::fingerprint(text.as_bytes())),
            ops: self.ops.len(),
        });
        Some(Request {
            text,
            ops: self.ops.clone(),
            expected: self.seen,
        })
    }

    /// Takes the answer of the save that runs. `current` is the state of the
    /// store: a taken id changes there too.
    pub(super) fn answer(&mut self, result: SaveResult, current: &mut StoreData) -> Outcome {
        let Some(flight) = self.flight.take() else {
            return Outcome::Continue;
        };
        match result {
            SaveResult::Saved => {
                self.confirmed = flight.data;
                self.seen = flight.seen;
                self.ops.drain(..flight.ops.min(self.ops.len()));
                Outcome::Continue
            }
            SaveResult::Failed if self.waiting => Outcome::Continue,
            SaveResult::Failed => {
                self.ops.clear();
                Outcome::Restore(self.confirmed.clone())
            }
            SaveResult::Changed => {
                self.ops.clear();
                self.waiting = false;
                Outcome::Reload
            }
            SaveResult::Taken { job, used } => {
                let mut free = current.next_job.max(1);
                while used.contains(&free) {
                    free += 1;
                }
                if free > MAX_ID {
                    self.ops.clear();
                    self.waiting = false;
                    return Outcome::Restore(self.confirmed.clone());
                }
                for entry in &mut current.jobs {
                    if entry.id == job {
                        entry.id = free;
                    }
                }
                for (id, _) in &mut self.ops {
                    if *id == job {
                        *id = free;
                    }
                }
                current.next_job = free + 1;
                self.waiting = true;
                Outcome::Continue
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::queue::{Job, JobSummary, Order};

    fn bytes(tag: u8) -> Arc<[u8]> {
        Arc::from(vec![tag])
    }

    fn state(jobs: &[u64]) -> StoreData {
        StoreData {
            orders: vec![Order {
                id: 1,
                client: "Bar".into(),
                due: None,
                color: 0,
            }],
            jobs: jobs
                .iter()
                .map(|&id| Job {
                    id,
                    order: 1,
                    design: "Toppa".into(),
                    pieces: 1,
                    done: 0,
                    machine: None,
                    notes: String::new(),
                    copy_sha256: None,
                    summary: JobSummary {
                        size_mm: [1.0, 1.0],
                        stitches: 1,
                        threads: Vec::new(),
                        piece_s: 1.0,
                    },
                })
                .collect(),
            next_order: 2,
            next_job: jobs.iter().max().map_or(1, |id| id + 1),
            ..StoreData::default()
        }
    }

    fn ids(data: &StoreData) -> Vec<u64> {
        data.jobs.iter().map(|job| job.id).collect()
    }

    #[test]
    fn one_save_runs_at_a_time_and_expects_the_last_confirmed_text() {
        let mut outbox = Outbox::default();
        let mut now = state(&[1]);
        outbox.change([(1, CopyOp::Put(bytes(1)))]);
        let first = outbox.next(&now).unwrap();
        assert_eq!(first.expected, None);
        now = state(&[1, 2]);
        outbox.change([(2, CopyOp::Put(bytes(2)))]);
        assert!(outbox.next(&now).is_none(), "the first still runs");
        assert!(matches!(
            outbox.answer(SaveResult::Saved, &mut now),
            Outcome::Continue
        ));
        let second = outbox.next(&now).unwrap();
        assert_eq!(second.ops, [(2, CopyOp::Put(bytes(2)))]);
        assert_eq!(
            second.expected,
            Some(archive::fingerprint(first.text.as_bytes()))
        );
        outbox.answer(SaveResult::Saved, &mut now);
        assert!(outbox.next(&now).is_none());
        assert!(outbox.copy(2).is_none(), "confirmed: no longer kept");
    }

    #[test]
    fn a_failed_copy_is_sent_again_with_the_next_save() {
        let mut outbox = Outbox::default();
        let mut now = state(&[1]);
        outbox.change([(1, CopyOp::Put(bytes(1)))]);
        outbox.next(&now).unwrap();
        now = state(&[1, 2]);
        outbox.change([(2, CopyOp::Put(bytes(2)))]);
        assert!(matches!(
            outbox.answer(SaveResult::Failed, &mut now),
            Outcome::Continue
        ));
        let again = outbox.next(&now).unwrap();
        assert_eq!(
            again.ops,
            [(1, CopyOp::Put(bytes(1))), (2, CopyOp::Put(bytes(2)))]
        );
    }

    #[test]
    fn the_last_failure_goes_back_to_the_last_confirmed_state() {
        let mut outbox = Outbox::default();
        outbox.reset(state(&[1]), None);
        let mut now = state(&[1, 2]);
        outbox.change([(2, CopyOp::Put(bytes(2)))]);
        outbox.next(&now).unwrap();
        now = state(&[2]);
        outbox.change([(1, CopyOp::Delete)]);
        outbox.answer(SaveResult::Failed, &mut now);
        outbox.next(&now).unwrap();
        let Outcome::Restore(back) = outbox.answer(SaveResult::Failed, &mut now) else {
            panic!("a restore");
        };
        assert_eq!(ids(&back), [1]);
        assert!(outbox.copy(2).is_none());
        assert!(outbox.next(&back).is_none());
    }

    #[test]
    fn a_taken_id_moves_the_new_job_to_a_free_one() {
        let mut outbox = Outbox::default();
        let mut now = state(&[1]);
        outbox.change([(1, CopyOp::Put(bytes(1)))]);
        outbox.next(&now).unwrap();
        let used = vec![1, 2, 3];
        outbox.answer(SaveResult::Taken { job: 1, used }, &mut now);
        assert_eq!(ids(&now), [4]);
        assert_eq!(now.next_job, 5);
        let again = outbox.next(&now).unwrap();
        assert_eq!(again.ops, [(4, CopyOp::Put(bytes(1)))]);
    }

    #[test]
    fn a_change_of_another_window_drops_ours_and_reloads() {
        let mut outbox = Outbox::default();
        let mut now = state(&[1]);
        outbox.change([(1, CopyOp::Put(bytes(1)))]);
        outbox.next(&now).unwrap();
        assert!(matches!(
            outbox.answer(SaveResult::Changed, &mut now),
            Outcome::Reload
        ));
        assert!(outbox.next(&now).is_none());
    }
}
