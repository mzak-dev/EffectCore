//! Undo and redo.

use std::time::{Duration, Instant};

/// Changes that can be taken back.
const LIMIT: usize = 200;
/// Changes of the same thing within this time are one.
const PAUSE: Duration = Duration::from_secs(1);

/// Former states of a document.
// ponytail: whole copies; a project has a few kilobytes.
#[derive(Debug)]
pub(crate) struct History<T, S> {
    past: Vec<T>,
    future: Vec<T>,
    last: Option<(S, Instant)>,
}

impl<T: Clone, S: PartialEq> History<T, S> {
    pub(crate) fn new() -> Self {
        Self {
            past: Vec::new(),
            future: Vec::new(),
            last: None,
        }
    }

    /// Remembers the state before a change. A change with the same subject right after another one belongs to it.
    pub(crate) fn record(&mut self, before: T, subject: Option<S>) {
        let joins = self
            .last
            .as_ref()
            .is_some_and(|(last, time)| subject.as_ref() == Some(last) && time.elapsed() < PAUSE);
        if !joins {
            self.past.push(before);
            if self.past.len() > LIMIT {
                self.past.remove(0);
            }
        }
        self.future.clear();
        self.last = subject.map(|subject| (subject, Instant::now()));
    }

    /// The next change does not belong to the last one anymore.
    pub(crate) fn finish(&mut self) {
        self.last = None;
    }

    pub(crate) fn undo(&mut self, current: &T) -> Option<T> {
        let state = self.past.pop()?;
        self.future.push(current.clone());
        self.last = None;
        Some(state)
    }

    pub(crate) fn redo(&mut self, current: &T) -> Option<T> {
        let state = self.future.pop()?;
        self.past.push(current.clone());
        self.last = None;
        Some(state)
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_is_taken_back_at_once_and_other_changes_one_by_one() {
        let mut history = History::<i32, &str>::new();
        history.record(0, None);
        history.record(1, Some("slider"));
        history.record(2, Some("slider"));
        history.finish();
        history.record(3, Some("slider"));
        assert_eq!(history.undo(&4), Some(3));
        assert_eq!(history.undo(&3), Some(1));
        assert_eq!(history.redo(&1), Some(3));
        assert_eq!(history.undo(&3), Some(1));
        assert_eq!(history.undo(&1), Some(0));
        assert_eq!(history.undo(&0), None);
        history.record(0, None);
        assert!(!history.can_redo() && history.can_undo());
    }
}
