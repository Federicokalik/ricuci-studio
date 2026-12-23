// SPDX-License-Identifier: AGPL-3.0-or-later

//! The jobs asked for, running and done, by key. No thread and no browser
//! here: the places that run the jobs share these rules.

use std::collections::{BTreeMap, VecDeque};

use ricuci_jobs::{Cancel, Context, Job, JobOutput};

/// Number of a request, never used twice by a runner.
pub type JobId = u64;

/// Who asks: each key has its own queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    /// The sewing check of the open document.
    Check,
    /// The stitches of the Lettering preview.
    Lettering,
    /// A file of a list, by its number in the list.
    File(u64),
}

/// A job to run now.
#[derive(Debug)]
pub(super) struct Claim {
    pub(super) key: Key,
    pub(super) id: JobId,
    pub(super) job: Job,
    pub(super) cancel: Cancel,
    /// What the key keeps between its jobs; goes back to [`Queue::finish`].
    pub(super) context: Context,
}

/// The jobs of one key.
#[derive(Debug, Default)]
struct Slot {
    waiting: Option<(JobId, Job)>,
    running: Option<(JobId, Cancel)>,
    done: Option<(JobId, JobOutput)>,
    context: Option<Context>,
}

/// The jobs of every key.
#[derive(Debug, Default)]
pub(super) struct Queue {
    last_id: JobId,
    slots: BTreeMap<Key, Slot>,
    /// The keys with a job waiting, in the order they asked.
    order: VecDeque<Key>,
}

impl Queue {
    /// Puts `job` in the queue of `key`, in place of what is there.
    pub(super) fn submit(&mut self, key: Key, job: Job) -> JobId {
        self.cancel(key);
        self.last_id += 1;
        let id = self.last_id;
        self.slots.entry(key).or_default().waiting = Some((id, job));
        self.order.push_back(key);
        id
    }

    /// Drops the job of `key` that waits, stops the one that runs, forgets
    /// the answer.
    pub(super) fn cancel(&mut self, key: Key) {
        if let Some(slot) = self.slots.get_mut(&key) {
            slot.waiting = None;
            slot.done = None;
            if let Some((_, cancel)) = &slot.running {
                cancel.cancel();
            }
            self.order.retain(|&waiting| waiting != key);
        }
    }

    /// Stops everything.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn cancel_all(&mut self) {
        let keys: Vec<Key> = self.slots.keys().copied().collect();
        for key in keys {
            self.cancel(key);
        }
    }

    /// Keys with a job waiting.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn waiting(&self) -> usize {
        self.order.len()
    }

    /// The next job to run, of a key with no job running.
    pub(super) fn claim(&mut self) -> Option<Claim> {
        let slots = &self.slots;
        let at = self.order.iter().position(|key| {
            slots
                .get(key)
                .is_some_and(|slot| slot.running.is_none() && slot.waiting.is_some())
        })?;
        let key = self.order.remove(at)?;
        let slot = self.slots.get_mut(&key)?;
        let (id, job) = slot.waiting.take()?;
        let cancel = Cancel::new();
        slot.running = Some((id, cancel.clone()));
        Some(Claim {
            key,
            id,
            job,
            cancel,
            context: slot.context.take().unwrap_or_default(),
        })
    }

    /// The job `id` of `key` ended. Its answer is kept unless it was
    /// cancelled meanwhile; returns whether it was kept.
    pub(super) fn finish(
        &mut self,
        key: Key,
        id: JobId,
        context: Option<Context>,
        output: JobOutput,
    ) -> bool {
        let Some(slot) = self.slots.get_mut(&key) else {
            return false;
        };
        let Some((_, cancel)) = slot.running.take_if(|(running, _)| *running == id) else {
            return false;
        };
        let kept = !cancel.is_cancelled();
        if kept {
            slot.done = Some((id, output));
        }
        if matches!(key, Key::File(_)) {
            // A list can be long: its files share nothing.
            if slot.waiting.is_none() && slot.done.is_none() {
                self.slots.remove(&key);
            }
        } else {
            slot.context = context;
        }
        kept
    }

    pub(super) fn take(&mut self, key: Key) -> Option<(JobId, JobOutput)> {
        let done = self.slots.get_mut(&key)?.done.take();
        if done.is_some() && matches!(key, Key::File(_)) {
            self.slots.remove(&key);
        }
        done
    }

    pub(super) fn is_busy(&self, key: Key) -> bool {
        self.slots.get(&key).is_some_and(|slot| {
            slot.waiting.is_some()
                || slot
                    .running
                    .as_ref()
                    .is_some_and(|(_, cancel)| !cancel.is_cancelled())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ricuci_formats::batch::Options;

    fn job(name: &str) -> Job {
        Job::Convert {
            bytes: Vec::new(),
            name: name.into(),
            targets: Vec::new(),
            options: Options::default(),
        }
    }

    fn name(claim: &Claim) -> &str {
        match &claim.job {
            Job::Convert { name, .. } => name,
            _ => "",
        }
    }

    #[test]
    fn the_last_request_of_a_key_wins() {
        let mut queue = Queue::default();
        let first = queue.submit(Key::Check, job("a"));
        let running = queue.claim().unwrap();
        assert_eq!(running.id, first);
        let _ = queue.submit(Key::Check, job("b"));
        let last = queue.submit(Key::Check, job("c"));
        assert!(running.cancel.is_cancelled());
        // One at a time, and the late answer of the first is dropped.
        assert!(queue.claim().is_none());
        assert!(queue.is_busy(Key::Check));
        assert!(!queue.finish(Key::Check, first, None, JobOutput::Cancelled));
        assert!(queue.take(Key::Check).is_none());
        let next = queue.claim().unwrap();
        assert_eq!((next.id, name(&next)), (last, "c"));
        assert!(queue.finish(Key::Check, last, None, JobOutput::Cancelled));
        assert!(!queue.is_busy(Key::Check));
        assert_eq!(queue.take(Key::Check), Some((last, JobOutput::Cancelled)));
        assert_eq!(queue.take(Key::Check), None);
    }

    #[test]
    fn the_keys_take_turns() {
        let mut queue = Queue::default();
        for (key, text) in [(Key::File(1), "1"), (Key::Check, "c"), (Key::File(2), "2")] {
            let _ = queue.submit(key, job(text));
        }
        let order: Vec<Claim> = std::iter::from_fn(|| queue.claim()).collect();
        assert_eq!(order.iter().map(name).collect::<Vec<_>>(), ["1", "c", "2"]);
    }

    #[test]
    fn a_cancelled_key_is_idle() {
        let mut queue = Queue::default();
        let _ = queue.submit(Key::Lettering, job("a"));
        queue.cancel(Key::Lettering);
        assert!(!queue.is_busy(Key::Lettering));
        assert!(queue.claim().is_none());
        let id = queue.submit(Key::Lettering, job("b"));
        let claim = queue.claim().unwrap();
        queue.cancel(Key::Lettering);
        assert!(!queue.is_busy(Key::Lettering));
        assert!(!queue.finish(
            Key::Lettering,
            id,
            Some(claim.context),
            JobOutput::Cancelled
        ));
        assert!(queue.take(Key::Lettering).is_none());
    }

    #[test]
    fn a_file_leaves_nothing_behind() {
        let mut queue = Queue::default();
        for n in 0..5 {
            let id = queue.submit(Key::File(n), job("f"));
            let claim = queue.claim().unwrap();
            let _ = queue.finish(claim.key, id, Some(claim.context), JobOutput::Cancelled);
            assert!(queue.take(Key::File(n)).is_some());
        }
        assert!(queue.slots.is_empty());
    }
}
