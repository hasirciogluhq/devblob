//! Deletes asked for in the UI wait a few seconds, so a wrong click can be taken back.
//! Nothing on disk is touched until the wait is over; quitting in between cancels the delete.

use std::collections::HashSet;
use std::time::{Duration, Instant};

pub const DELAY: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct UndoQueue {
    waiting: Vec<String>,
    deadline: Option<Instant>,
    /// Past the point of return; still hidden until the engine reports back.
    running: HashSet<String>,
}

impl UndoQueue {
    /// Add entries and restart the countdown. One undo takes everything still waiting back.
    pub fn queue(&mut self, ids: Vec<String>, now: Instant) {
        for id in ids {
            if !self.hides(&id) {
                self.waiting.push(id);
            }
        }
        if !self.waiting.is_empty() {
            self.deadline = Some(now + DELAY);
        }
    }

    pub fn undo(&mut self) {
        self.waiting.clear();
        self.deadline = None;
    }

    /// The entries whose wait is over. They count as running until `finished`.
    pub fn take_due(&mut self, now: Instant) -> Option<Vec<String>> {
        self.deadline.filter(|d| *d <= now)?;
        self.deadline = None;
        let ids = std::mem::take(&mut self.waiting);
        self.running.extend(ids.iter().cloned());
        Some(ids)
    }

    pub fn finished(&mut self, ids: &[String]) {
        ids.iter().for_each(|id| {
            self.running.remove(id);
        });
    }

    pub fn hides(&self, id: &str) -> bool {
        self.running.contains(id) || self.waiting.iter().any(|w| w == id)
    }

    pub fn waiting(&self) -> &[String] {
        &self.waiting
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn nothing_is_due_before_the_delay_and_undo_cancels() {
        let t = Instant::now();
        let mut q = UndoQueue::default();
        q.queue(ids(&["a"]), t);
        assert!(q.hides("a") && q.take_due(t + DELAY / 2).is_none());
        q.undo();
        assert!(!q.hides("a") && q.take_due(t + DELAY * 2).is_none());
    }

    #[test]
    fn a_second_delete_joins_the_first_and_restarts_the_wait() {
        let t = Instant::now();
        let mut q = UndoQueue::default();
        q.queue(ids(&["a"]), t);
        q.queue(ids(&["a", "b"]), t + DELAY / 2);
        assert!(q.take_due(t + DELAY).is_none());
        assert_eq!(q.take_due(t + DELAY * 2), Some(ids(&["a", "b"])));
        assert!(q.hides("a"), "stays hidden while it is being deleted");
        q.queue(ids(&["a"]), t);
        assert!(q.deadline().is_none(), "a running delete is not queued twice");
        q.finished(&ids(&["a", "b"]));
        assert!(!q.hides("a"));
    }
}
