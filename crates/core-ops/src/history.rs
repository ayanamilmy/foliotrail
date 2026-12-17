use super::{OpsError, WalEntry};
use std::sync::{Arc, Mutex};

#[derive(Debug, Default)]
struct History {
    entries: Vec<WalEntry>,
    cursor: usize,
    pending: bool,
    deferred: Vec<WalEntry>,
}

impl History {
    fn record(&mut self, entry: WalEntry) {
        if self.pending {
            self.deferred.push(entry);
            return;
        }
        self.entries.truncate(self.cursor);
        self.entries.push(entry);
        self.cursor = self.entries.len();
    }
    fn next(&self, redo: bool) -> Option<&WalEntry> {
        if self.pending {
            return None;
        }
        let i = if redo {
            self.cursor
        } else {
            self.cursor.checked_sub(1)?
        };
        self.entries.get(i)
    }
}

#[derive(Debug, Default, Clone)]
pub struct UndoJournal(Arc<Mutex<History>>);

/// Reservation, not a cursor mutation. A cancelled or failed job drops it without advancing.
#[derive(Debug)]
pub struct Ticket {
    entry: WalEntry,
    reservation: Option<(UndoJournal, bool)>,
}

impl From<WalEntry> for Ticket {
    fn from(entry: WalEntry) -> Self {
        Self {
            entry,
            reservation: None,
        }
    }
}

impl Ticket {
    pub(super) fn start(&self, redo: bool) -> Result<WalEntry, OpsError> {
        if self.reservation.as_ref().is_some_and(|(_, r)| *r != redo) {
            return Err(OpsError::Unsafe("wrong journal direction".into()));
        }
        Ok(self.entry.clone())
    }
    pub(super) fn commit(mut self) {
        self.finish(true)
    }
    fn finish(&mut self, success: bool) {
        if let Some((owner, redo)) = self.reservation.take() {
            if let Ok(mut h) = owner.0.lock() {
                if success {
                    if redo {
                        h.cursor += 1
                    } else {
                        h.cursor -= 1
                    }
                }
                h.pending = false;
                for entry in std::mem::take(&mut h.deferred) {
                    h.record(entry)
                }
            }
        }
    }
}
impl Drop for Ticket {
    fn drop(&mut self) {
        self.finish(false)
    }
}

impl UndoJournal {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn record(&mut self, entry: WalEntry) {
        if let Ok(mut h) = self.0.lock() {
            h.record(entry)
        }
    }
    pub fn can_undo(&self) -> bool {
        self.peek_undo_description().is_some()
    }
    pub fn can_redo(&self) -> bool {
        self.peek_redo_description().is_some()
    }
    pub fn peek_undo_description(&self) -> Option<String> {
        self.0.lock().ok()?.next(false).map(WalEntry::describe)
    }
    pub fn peek_redo_description(&self) -> Option<String> {
        self.0.lock().ok()?.next(true).map(WalEntry::describe)
    }
    fn reserve(&self, redo: bool) -> Result<Ticket, OpsError> {
        let mut h = self
            .0
            .lock()
            .map_err(|_| OpsError::Unsafe("journal unavailable".into()))?;
        let entry = h
            .next(redo)
            .ok_or(if redo {
                OpsError::NothingToRedo
            } else {
                OpsError::NothingToUndo
            })?
            .clone();
        h.pending = true;
        Ok(Ticket {
            entry,
            reservation: Some((self.clone(), redo)),
        })
    }
    pub fn pop_undo(&mut self) -> Result<Ticket, OpsError> {
        self.reserve(false)
    }
    pub fn pop_redo(&mut self) -> Result<Ticket, OpsError> {
        self.reserve(true)
    }
}
