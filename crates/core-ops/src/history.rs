use super::{receipt::MoveProof, OpsError, WalEntry};
use redb::{Database, TableDefinition};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const META: TableDefinition<&str, &[u8]> = TableDefinition::new("journal-v1");

fn failure(e: impl std::fmt::Display) -> OpsError {
    OpsError::Unsafe(format!("journal unavailable: {e}"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    entry: WalEntry,
    proof: Vec<MoveProof>,
    #[serde(default)]
    recorded: Option<std::time::SystemTime>,
}
impl Record {
    fn capture(entry: WalEntry) -> Result<Self, OpsError> {
        let proof = match &entry {
            WalEntry::Rename { from, to } => vec![MoveProof::capture(from, to)?],
            WalEntry::Move { pairs } | WalEntry::BatchRename { pairs } => pairs
                .iter()
                .map(|(a, b)| MoveProof::capture(a, b))
                .collect::<Result<_, _>>()?,
            _ => Vec::new(),
        };
        Ok(Self {
            entry,
            proof,
            recorded: Some(std::time::SystemTime::now()),
        })
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct History {
    entries: Vec<Record>,
    cursor: usize,
    pending: Option<bool>,
    deferred: Vec<Record>,
    #[serde(default)]
    gap: bool,
    #[serde(skip)]
    db: Option<Database>,
    #[serde(skip)]
    path: Option<PathBuf>,
    #[serde(skip)]
    blocked: Option<String>,
}

impl History {
    fn load(&mut self) -> Result<(), OpsError> {
        if let Some(reason) = &self.blocked {
            return Err(failure(reason));
        }
        if self.db.is_some() {
            return Ok(());
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let db = Database::create(path).map_err(failure)?;
        let prior = {
            let tx = db.begin_write().map_err(failure)?;
            let bytes = {
                use redb::ReadableTable;
                let table = tx.open_table(META).map_err(failure)?;
                let record = table.get("history").map_err(failure)?;
                record.map(|r| r.value().to_vec())
            };
            tx.commit().map_err(failure)?;
            bytes
        };
        if let Some(bytes) = prior {
            let mut restored: History = serde_json::from_slice(&bytes).map_err(failure)?;
            if restored.cursor > restored.entries.len() {
                return Err(failure("corrupt cursor"));
            }
            // A crashed reservation may have mutated disk. Never replay it blindly:
            // quarantine that stack, leave all files alone, and start a fresh one.
            if restored.pending.is_some() {
                let tx = db.begin_write().map_err(failure)?;
                let key = format!("interrupted-{}", uuid::Uuid::new_v4());
                {
                    let mut table = tx.open_table(META).map_err(failure)?;
                    table
                        .insert(key.as_str(), bytes.as_slice())
                        .map_err(failure)?;
                    table.remove("history").map_err(failure)?;
                }
                tx.commit().map_err(failure)?;
                tracing::warn!(%key,"Interrupted WAL preserved for inspection; automatic replay disabled");
            } else {
                restored.path = self.path.take();
                *self = restored;
            }
        }
        self.db = Some(db);
        Ok(())
    }
    fn save(&mut self) -> Result<(), OpsError> {
        let Some(db) = &self.db else { return Ok(()) };
        let bytes = serde_json::to_vec(self).map_err(failure)?;
        let tx = db.begin_write().map_err(failure)?;
        {
            let mut meta = tx.open_table(META).map_err(failure)?;
            meta.insert("history", bytes.as_slice()).map_err(failure)?;
        }
        tx.commit().map_err(failure)
    }
    fn record(&mut self, entry: Record) {
        if self.pending.is_some() {
            self.deferred.push(entry);
            return;
        }
        if self.gap {
            self.entries.clear();
            self.cursor = 0;
            self.gap = false;
        }
        self.entries.truncate(self.cursor);
        self.entries.push(entry);
        self.cursor = self.entries.len();
    }
    fn next(&self, redo: bool) -> Option<&Record> {
        if self.gap || self.pending.is_some() || self.blocked.is_some() {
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

/// A reserved transition advances the cursor only after the filesystem operation succeeds.
#[derive(Debug)]
pub struct Ticket {
    entry: WalEntry,
    proof: Vec<MoveProof>,
    reservation: Option<(UndoJournal, bool)>,
}

impl From<WalEntry> for Ticket {
    fn from(entry: WalEntry) -> Self {
        Self {
            entry,
            proof: Vec::new(),
            reservation: None,
        }
    }
}

impl Ticket {
    pub(super) fn start(&self, redo: bool) -> Result<WalEntry, OpsError> {
        if self.reservation.as_ref().is_some_and(|(_, r)| *r != redo) {
            return Err(OpsError::Unsafe("wrong journal direction".into()));
        }
        if self.proof.is_empty()
            && matches!(
                self.entry,
                WalEntry::Rename { .. } | WalEntry::Move { .. } | WalEntry::BatchRename { .. }
            )
        {
            return Err(failure("missing identity proof"));
        }
        for proof in &self.proof {
            proof.verify(redo)?;
        }
        Ok(self.entry.clone())
    }
    pub(super) fn commit(mut self) -> Result<(), OpsError> {
        #[cfg(windows)]
        if let Some((_, redo)) = &self.reservation {
            for proof in &mut self.proof {
                proof.after_move(*redo)?;
            }
        }
        self.finish(true)
    }
    fn finish(&mut self, success: bool) -> Result<(), OpsError> {
        if let Some((owner, redo)) = self.reservation.take() {
            let mut h = owner.0.lock().map_err(failure)?;
            if success {
                let slot = if redo { h.cursor } else { h.cursor - 1 };
                h.entries[slot].proof = std::mem::take(&mut self.proof);
                if redo {
                    h.cursor += 1
                } else {
                    h.cursor -= 1
                }
            }
            h.pending = None;
            for entry in std::mem::take(&mut h.deferred) {
                h.record(entry)
            }
            if let Err(e) = h.save() {
                h.blocked = Some(e.to_string());
                return Err(e);
            }
        }
        Ok(())
    }
}
impl Drop for Ticket {
    fn drop(&mut self) {
        if let Err(e) = self.finish(false) {
            tracing::error!(%e,"journal cancellation failed");
        }
    }
}

impl UndoJournal {
    pub fn new() -> Self {
        Self::default()
    }
    fn at(path: PathBuf) -> Self {
        Self(Arc::new(Mutex::new(History {
            path: Some(path),
            ..History::default()
        })))
    }
    pub fn open(path: &Path) -> Result<Self, OpsError> {
        let journal = Self::at(path.to_path_buf());
        journal.0.lock().map_err(failure)?.load()?;
        Ok(journal)
    }
    /// Defers all filesystem work until the first operation on a worker thread.
    pub fn local() -> Self {
        let profile = std::env::var_os("FOLIOTRAIL_PROFILE")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("FolioTrail"))
            })
            .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".foliotrail")));
        profile
            .map(|p| Self::at(p.join("undo.redb")))
            .unwrap_or_default()
    }
    pub fn record(&mut self, entry: WalEntry) {
        if let Err(err) = self.try_record(entry) {
            tracing::error!(%err,"operation could not be journaled");
        }
    }
    pub fn try_record(&mut self, entry: WalEntry) -> Result<(), OpsError> {
        let record = Record::capture(entry);
        let mut h = self.0.lock().map_err(failure)?;
        h.load()?;
        let record = match record {
            Ok(r) => r,
            Err(e) => {
                h.gap = true;
                h.deferred.clear();
                if let Err(err) = h.save() {
                    h.blocked = Some(err.to_string());
                    return Err(err);
                }
                return Err(e);
            }
        };
        h.record(record);
        if let Err(e) = h.save() {
            h.blocked = Some(e.to_string());
            return Err(e);
        }
        Ok(())
    }
    /// Reads a bounded snapshot. The caller must release its mutex before presenting it.
    pub fn recent(&self) -> Result<Vec<String>, OpsError> {
        let mut history = self.0.lock().map_err(failure)?;
        history.load()?;
        let mut rows = Vec::new();
        if history.gap {
            rows.push("Undo disabled after a missing record".to_owned())
        }
        if history.pending.is_some() {
            rows.push("Transition in progress".to_owned())
        }
        for (index, record) in history.entries.iter().enumerate().rev().take(60) {
            let state = if index < history.cursor {
                "Applied"
            } else {
                "Undone"
            };
            let age = record
                .recorded
                .and_then(|t| t.elapsed().ok())
                .map(|d| {
                    let s = d.as_secs();
                    format!(
                        "{}d {:02}h {:02}m {:02}s ago",
                        s / 86400,
                        s / 3600 % 24,
                        s / 60 % 60,
                        s % 60
                    )
                })
                .unwrap_or_default();
            let change = match &record.entry {
                WalEntry::Rename { from, to } => format!("{from} → {to}"),
                WalEntry::BatchRename { pairs } | WalEntry::Move { pairs } => pairs
                    .iter()
                    .take(3)
                    .map(|(a, b)| format!("{a} → {b}"))
                    .collect::<Vec<_>>()
                    .join("\n"),
                WalEntry::CreateDir { path } => path.path().to_string(),
                WalEntry::Copy { created } => created
                    .iter()
                    .take(3)
                    .map(|item| match &item.source {
                        Some(src) => format!("{src} → {}", item.path()),
                        None => item.path().to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            };
            let line = format!("{state}   {age}   {}\n{change}", record.entry.describe());
            let mut bounded: String = line.chars().take(420).collect();
            if bounded.len() != line.len() {
                bounded.push('…')
            }
            rows.push(bounded);
        }
        Ok(rows)
    }
    pub fn can_undo(&self) -> bool {
        self.peek_undo_description().is_some()
    }
    pub fn can_redo(&self) -> bool {
        self.peek_redo_description().is_some()
    }
    pub fn peek_undo_description(&self) -> Option<String> {
        Some(self.0.lock().ok()?.next(false)?.entry.describe())
    }
    pub fn peek_redo_description(&self) -> Option<String> {
        Some(self.0.lock().ok()?.next(true)?.entry.describe())
    }
    fn reserve(&self, redo: bool) -> Result<Ticket, OpsError> {
        let mut h = self.0.lock().map_err(failure)?;
        h.load()?;
        let r = h
            .next(redo)
            .ok_or(if redo {
                OpsError::NothingToRedo
            } else {
                OpsError::NothingToUndo
            })?
            .clone();
        h.pending = Some(redo);
        if let Err(e) = h.save() {
            h.pending = None;
            return Err(e);
        }
        Ok(Ticket {
            entry: r.entry,
            proof: r.proof,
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
