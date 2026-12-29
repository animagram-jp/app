//! FileStore keeps the whole dataset in RAM and
//! expresses persistence as explicit operations (`save` / `discard` / `compact`).
//! The instance is the single writer; transaction boundaries belong to the caller.
//!
//! On-disk layout is a snapshot/log pair per store name and version:
//! - `<name>.<version>.snap` — clean snapshot, rewritten only by `compact`
//! - `<name>.<version>.log`  — append-only diffs accumulated since the last compact
//!
//! Log record layout (variable length, all integers little-endian):
//! `[operation: 1][id: 4][len: 4][data: len][checksum: 4]`
//! - `operation`: 1 = set, 2 = delete (a delete carries no data, `len == 0`).
//!   0 is deliberately unassigned: `fletcher32` of an all-zero span is 0, so
//!   zero-filled regions would otherwise decode as valid records.
//! - `checksum`: `fletcher32(header).wrapping_add(fletcher32(data))`
//!
//! See FileStore.md for details.

#[cfg(test)]
use alloc::collections::BTreeSet;
#[cfg(feature = "file_store")]
use alloc::string::ToString;
use alloc::{collections::BTreeMap, format, rc::Rc, string::String, vec, vec::Vec};
use core::{
    cell::{Cell, RefCell},
    clone::Clone,
    cmp::PartialEq,
    fmt::{self, Display, Formatter},
    future::{Future, ready},
    option::Option::{self, None, Some},
    primitive::{u8, u32},
    result::Result::{self, Ok},
    slice::Iter,
};
#[cfg(test)]
use std::thread_local;
#[cfg(all(test, unix))]
use std::{env, process};
#[cfg(unix)]
use std::{
    fs::{self, File as OsFile, OpenOptions},
    io::{self, ErrorKind},
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
};

#[cfg(feature = "file_store")]
use js_sys;
#[cfg(feature = "file_store")]
use wasm_bindgen::{JsCast, JsValue};
#[cfg(feature = "file_store")]
use wasm_bindgen_futures::JsFuture;
#[cfg(feature = "file_store")]
use web_sys::{
    DomException, FileSystemDirectoryHandle, FileSystemFileHandle, FileSystemGetFileOptions,
    FileSystemReadWriteOptions, FileSystemSyncAccessHandle, WorkerGlobalScope,
};

use crate::{Input, Output, Version, WireError, parse, stringify};

/// Fletcher-32 over `data`, consumed as little-endian u16 words with a
/// trailing odd byte folded in as-is. Detects torn or corrupt log records.
fn fletcher32(data: &[u8]) -> u32 {
    let mut sum1: u32 = 0;
    let mut sum2: u32 = 0;
    let (chunks, remainder) = data.as_chunks::<2>();
    for chunk in chunks {
        let word = u16::from_le_bytes(*chunk) as u32;
        sum1 = (sum1 + word) % 65535;
        sum2 = (sum2 + sum1) % 65535;
    }
    if !remainder.is_empty() {
        sum1 = (sum1 + remainder[0] as u32) % 65535;
        sum2 = (sum2 + sum1) % 65535;
    }
    (sum2 << 16) | sum1
}

/// Mutation kind a log record carries.
#[derive(Clone, PartialEq, Debug)]
enum Operation {
    Set,
    Delete,
    Commit,
}

/// One decoded record of the snapshot/log (layout in module docs).
struct LogRecord {
    operation: Operation,
    id:        u32,
    data:      Vec<u8>,
}

impl LogRecord {
    fn set(id: u32, data: Vec<u8>) -> Self {
        Self { operation: Operation::Set, id, data }
    }
    fn delete(id: u32) -> Self {
        Self { operation: Operation::Delete, id, data: Vec::new() }
    }
    fn commit() -> Self {
        Self { operation: Operation::Commit, id: 0, data: Vec::new() }
    }

    /// Serialize, trailing checksum included.
    fn to_bytes(&self) -> Vec<u8> {
        let length = self.data.len() as u32;
        let mut header = [0u8; 9];
        header[0] = match self.operation {
            Operation::Set => 1,
            Operation::Delete => 2,
            Operation::Commit => 3,
        };
        header[1..5].copy_from_slice(&self.id.to_le_bytes());
        header[5..9].copy_from_slice(&length.to_le_bytes());
        let checksum = fletcher32(&header).wrapping_add(fletcher32(&self.data));
        let mut output = Vec::with_capacity(9 + self.data.len() + 4);
        output.extend_from_slice(&header);
        output.extend_from_slice(&self.data);
        output.extend_from_slice(&checksum.to_le_bytes());
        output
    }

    /// Decode one record from the head of `buffer`, returning it together
    /// with the number of bytes consumed. Returns `None` on a truncated
    /// buffer, an unknown operation byte, or a checksum mismatch — every case means
    /// the same thing to the caller: the valid log ends here.
    fn from_bytes(buffer: &[u8]) -> Option<(Self, usize)> {
        if buffer.len() < 9 {
            return None;
        }
        let operation = match buffer[0] {
            1 => Operation::Set,
            2 => Operation::Delete,
            3 => Operation::Commit,
            _ => return None,
        };
        let id = u32::from_le_bytes(buffer[1..5].try_into().unwrap());
        let length = u32::from_le_bytes(buffer[5..9].try_into().unwrap()) as usize;
        let total = length.checked_add(9 + 4)?;
        if buffer.len() < total {
            return None;
        }
        let data = buffer[9..9 + length].to_vec();
        let expected = fletcher32(&buffer[..9]).wrapping_add(fletcher32(&data));
        let stored = u32::from_le_bytes(buffer[9 + length..total].try_into().unwrap());
        if expected != stored {
            return None;
        }
        Some((Self { operation, id, data }, total))
    }
}

/// Replay `log` into `memory`, applying set/delete in order, and return the
/// number of bytes consumed.
/// Replay stops at the first undecodable record: everything past the
/// returned offset is torn or corrupt garbage the caller may cut off.
fn apply_log(memory: &mut BTreeMap<u32, Vec<u8>>, log: &[u8]) -> usize {
    let mut committed = 0;
    let mut shift = 0;
    let mut batch = Vec::new();
    while let Some((record, consumed)) = LogRecord::from_bytes(&log[shift..]) {
        shift += consumed;
        if record.operation != Operation::Commit {
            batch.push(record);
            continue;
        }
        for LogRecord { operation, id, data } in batch.drain(..) {
            if operation == Operation::Set {
                memory.insert(id, data);
            } else {
                memory.remove(&id);
            }
        }
        committed = shift;
    }
    committed
}

/// Rebuild the RAM index: replay the snapshot, then the log on top. Returns
/// the index together with the log's validated length (see `apply_log`).
fn build_memory(snapshot: &[u8], log: &[u8]) -> (BTreeMap<u32, Vec<u8>>, usize) {
    let mut memory = BTreeMap::new();
    apply_log(&mut memory, snapshot);
    let log_end = apply_log(&mut memory, log);
    (memory, log_end)
}

/// Variants map the exceptions the whatwg/fs spec allows
/// (`DOMException` names / `TypeError`) onto stable categories; anything
/// unrecognized falls back to `Unknown` carrying the original debug string.
///
/// Caveat from the spec: for `write`/`truncate`, `InvalidStateError` covers
/// not only "handle already closed" but also "the modification itself failed
/// for any reason". Callers that honor the close-once-at-shutdown contract
/// may therefore treat `InvalidState` during normal operation as a transient
/// write failure and retry `save()` (the pending diff is kept on failure);
/// repeated occurrences suggest a use-after-close bug instead. See README
/// for the full classification tables and the VFS-port equivalents
/// (`QuotaExceeded` -> ENOSPC/EDQUOT, etc.).
#[derive(Debug, PartialEq)]
pub enum FileStoreError {
    /// `InvalidStateError`: handle already closed, or the modification itself failed.
    InvalidState(String),
    /// `QuotaExceededError`: storage quota exhausted.
    QuotaExceeded(String),
    /// `TypeError` on read/write/truncate: positioned I/O or set_len unsupported.
    Unsupported(String),
    /// `TypeError` on getFileHandle: not a valid file name.
    InvalidName(String),
    /// Unrecognized `DOMException` name or unclassifiable value (debug string kept).
    Unknown(String),
    /// `NotFoundError` on `getFileHandle` without `create`: no entry with that name.
    NotFound(String),
    NoModificationAllowed(String),
}

impl Display for FileStoreError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl WireError for FileStoreError {
    fn identifiers(&self, path: &mut Vec<u16>) {
        path.push(match self {
            FileStoreError::InvalidState(_) => 1,
            FileStoreError::QuotaExceeded(_) => 2,
            FileStoreError::Unsupported(_) => 3,
            FileStoreError::InvalidName(_) => 4,
            FileStoreError::Unknown(_) => 5,
            FileStoreError::NotFound(_) => 6,
            FileStoreError::NoModificationAllowed(_) => 7,
        });
    }

    fn detail(&self) -> String {
        match self {
            FileStoreError::InvalidState(message)
            | FileStoreError::QuotaExceeded(message)
            | FileStoreError::Unsupported(message)
            | FileStoreError::InvalidName(message)
            | FileStoreError::Unknown(message)
            | FileStoreError::NotFound(message)
            | FileStoreError::NoModificationAllowed(message) => message.clone(),
        }
    }
}

#[derive(Clone, Copy)]
pub enum File {
    Snapshot,
    Log,
}

pub struct Index {
    /// Whole current state, including unsaved mutations.
    memory:  BTreeMap<u32, Vec<u8>>,
    /// Last issued id (in-process monotonic; see `issue_id`).
    next_id: u32,
    /// Flush-confirmed end of the log. The record prefix `[0, log_end)` is
    /// the committed truth; bytes past it are torn garbage or an unconfirmed
    /// batch and are cut off by the next `save()`.
    log_end: u32,
    /// Ids set since the last successful save.
    unsaved: IdSet,
    /// Ids deleted since the last successful save.
    deleted: IdSet,
}

struct IdSet(Vec<u32>);
impl IdSet {
    const fn new() -> Self {
        Self(Vec::new())
    }
    fn insert(&mut self, id: u32) -> bool {
        match self.0.binary_search(&id) {
            Ok(_) => false,
            Err(i) => {
                self.0.insert(i, id);
                true
            }
        }
    }
    fn remove(&mut self, id: &u32) -> bool {
        match self.0.binary_search(id) {
            Ok(i) => {
                self.0.remove(i);
                true
            }
            Err(_) => false,
        }
    }
    fn iter(&self) -> Iter<'_, u32> {
        self.0.iter()
    }
    fn clear(&mut self) {
        self.0.clear()
    }
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    #[cfg(test)]
    fn len(&self) -> usize {
        self.0.len()
    }
}

impl Index {
    const fn new() -> Self {
        Self {
            memory:  BTreeMap::new(),
            next_id: 0,
            log_end: 0,
            unsaved: IdSet::new(),
            deleted: IdSet::new(),
        }
    }

    /// Committed slice of freshly read log bytes: everything up to the
    /// flush-confirmed `log_end`. A physical size below `log_end` means the
    /// single-writer premise is broken and is reported as an error.
    fn confirmed<'a>(&self, log_bytes: &'a [u8]) -> Result<&'a [u8], FileStoreError> {
        let end = self.log_end as usize;
        if log_bytes.len() < end {
            return Err(FileStoreError::Unknown(format!(
                "log shrank below the validated end ({} < {})",
                log_bytes.len(),
                end
            )));
        }
        Ok(&log_bytes[..end])
    }
}

/// Loops on short reads. A read of 0 is spec-EOF (same as POSIX read);
/// hitting it before `size` bytes are in means the file shrank while we were
/// reading — impossible under the single-writer premise — so it is reported
/// as an error rather than looping forever.
fn read_all(store: &impl FileStore, file: File) -> Result<Vec<u8>, FileStoreError> {
    let size = store.size(file)? as usize;
    if size == 0 {
        return Ok(vec![]);
    }
    let mut buffer = vec![0u8; size];

    // Short read: one call may return fewer bytes than requested; advance
    // the offset until the buffer is full.
    let mut read = 0usize;
    while read < size {
        let count = store.read_at(file, &mut buffer[read..], read as u32)?;
        if count == 0 {
            return Err(FileStoreError::Unknown(format!(
                "read: reached EOF at offset {} before filling requested size {} \
                 (file shrank since get_size?)",
                read, size
            )));
        }
        read += count;
    }
    Ok(buffer)
}

/// Write `data` starting at byte offset `base`, then flush. Callers pass a
/// position they have verified to be the current logical end, so this is an
/// append that can never land after stale bytes.
///
/// Loops on short writes: the spec delegates to direct OS write calls, so
/// partial writes are expected and the reported byte count is authoritative.
/// A write of 0 is not expected (a failure with unknown progress surfaces as
/// `Err` instead), but is treated as an error to rule out an infinite loop.
fn append(
    store: &impl FileStore,
    file: File,
    base: u32,
    data: &[u8],
) -> Result<(), FileStoreError> {
    let mut written = 0usize;
    while written < data.len() {
        let count = store.write_at(file, &data[written..], base + written as u32)?;
        if count == 0 {
            return Err(FileStoreError::Unknown(format!(
                "write: no progress at offset {} (requested {}, got 0)",
                written,
                data.len() - written
            )));
        }
        written += count;
    }

    store.flush(file)?;
    Ok(())
}

#[derive(Clone, Copy)]
pub struct Identifier {
    pub name:    &'static str,
    pub version: Version,
}

impl Identifier {
    pub fn file(&self, extension: &str) -> String {
        format!("{}.{}.{}", self.name, stringify(&self.version), extension)
    }

    pub fn version_in(name: &str, file: &str) -> Option<Version> {
        let (version, _) = file.strip_prefix(name)?.strip_prefix('.')?.rsplit_once('.')?;
        parse(version.as_bytes())
    }

    pub fn versions_in<'a>(name: &str, files: impl Iterator<Item = &'a str>) -> Vec<Version> {
        let mut versions: Vec<Version> =
            files.filter_map(|file| Self::version_in(name, file)).collect();
        versions.sort();
        versions.dedup();
        versions
    }

    /// ```
    /// # use app::{Version, file_store::Identifier};
    /// let identifier = Identifier { name: "calendar", version: Version([2, 1, 0]) };
    /// let found = |versions: &[Version]| identifier.find(versions).version;
    /// assert_eq!(found(&[Version([0, 1, 0]), Version([5, 1, 0])]), Version([5, 1, 0]));
    /// assert_eq!(found(&[Version([9, 0, 0]), Version([0, 2, 0])]), Version([2, 1, 0]));
    /// ```
    pub fn find(self, versions: &[Version]) -> Self {
        let found = versions.iter().filter(|version| version.0[1..] == self.version.0[1..]).max();
        Self { version: found.copied().unwrap_or(self.version), ..self }
    }
}

pub trait FileStore: Sized {
    type Handle;

    fn from_handle(handle: Self::Handle) -> Self;
    fn index(&self) -> &Index;
    fn index_mut(&mut self) -> &mut Index;
    fn size(&self, file: File) -> Result<u32, FileStoreError>;
    fn read_at(&self, file: File, buffer: &mut [u8], at: u32) -> Result<usize, FileStoreError>;
    fn write_at(&self, file: File, data: &[u8], at: u32) -> Result<usize, FileStoreError>;
    fn flush(&self, file: File) -> Result<(), FileStoreError>;
    fn truncate(&self, file: File, size: u32) -> Result<(), FileStoreError>;
    fn close(&self);

    /// `next_id` is restored from the highest id in `memory`, so ids of
    /// deleted elements can be issued again after a restart. Accepted by
    /// design: ids are never held as independent external references
    fn new(handle: Self::Handle) -> Result<Self, FileStoreError> {
        let mut store = Self::from_handle(handle);
        let snapshot_bytes = read_all(&store, File::Snapshot)?;
        let log_bytes = read_all(&store, File::Log)?;
        // The validated prefix length is the best available truth for the
        // committed extent after a crash; a torn tail beyond it stays in
        // place until the first save() cuts it off.
        let (memory, log_end) = build_memory(&snapshot_bytes, &log_bytes);
        let next_id = memory.keys().copied().max().unwrap_or(0);
        *store.index_mut() = Index {
            memory,
            next_id,
            log_end: log_end as u32,
            unsaved: IdSet::new(),
            deleted: IdSet::new(),
        };
        Ok(store)
    }

    /// Issue a fresh id, monotonically increasing for the lifetime of this
    /// process. Across restarts, ids of deleted elements may come out again
    /// (see [`OpfsStore::new`]).
    ///
    /// ```
    /// # use app::file_store::{FileStore, MemoryHandles, MemoryStore};
    /// # let mut store = MemoryStore::new(MemoryHandles::new())?;
    /// let first  = store.issue_id();
    /// let second = store.issue_id();
    /// assert!(first < second);
    /// # Ok::<(), app::file_store::FileStoreError>(())
    /// ```
    fn issue_id(&mut self) -> u32 {
        let index = self.index_mut();
        index.next_id += 1;
        index.next_id
    }

    /// ```
    /// # use app::file_store::{FileStore, MemoryHandles, MemoryStore};
    /// # let mut store = MemoryStore::new(MemoryHandles::new())?;
    /// store.set(1, b"v".to_vec());
    /// assert!(!store.is_saved());
    /// store.save()?;
    /// assert!(store.is_saved());
    /// store.delete(1);
    /// assert!(!store.is_saved());
    /// # Ok::<(), app::file_store::FileStoreError>(())
    /// ```
    fn is_saved(&self) -> bool {
        let index = self.index();
        index.unsaved.is_empty() && index.deleted.is_empty()
    }

    fn pending(&self) -> Vec<(u32, Option<Vec<u8>>)> {
        let index = self.index();
        let sets =
            index.unsaved.iter().filter_map(|id| Some((*id, Some(index.memory.get(id)?.clone()))));
        sets.chain(index.deleted.iter().map(|id| (*id, None))).collect()
    }

    fn replay(&mut self, diff: Vec<(u32, Option<Vec<u8>>)>) {
        for (id, value) in diff {
            match value {
                Some(bytes) => self.set(id, bytes),
                None => self.delete(id),
            }
            let index = self.index_mut();
            if id > index.next_id {
                index.next_id = id;
            }
        }
    }

    /// Current value for `id`, straight from the RAM index — no disk access,
    /// and unsaved mutations are visible immediately.
    ///
    /// ```
    /// # use app::file_store::{FileStore, MemoryHandles, MemoryStore};
    /// # let store = MemoryStore::new(MemoryHandles::new())?;
    /// assert_eq!(store.get(9999), None); // absent id
    /// # Ok::<(), app::file_store::FileStoreError>(())
    /// ```
    fn get(&self, id: u32) -> Option<&[u8]> {
        self.index().memory.get(&id).map(|bytes| bytes.as_slice())
    }

    fn decode<'a, T: Input<'a>>(&'a self, id: u32) -> Option<T> {
        T::from_bytes(self.get(id)?).ok()
    }

    /// Current records with `from <= id < to`, in id order.
    fn range(&self, from: u32, to: u32) -> impl Iterator<Item = (u32, &[u8])> {
        self.index().memory.range(from..to).map(|(id, bytes)| (*id, bytes.as_slice()))
    }

    /// Insert or overwrite `id` in memory and mark it pending. Never touches
    /// the disk; durability requires an explicit `save()`.
    ///
    /// ```
    /// # use app::file_store::{FileStore, MemoryHandles, MemoryStore};
    /// # let mut store = MemoryStore::new(MemoryHandles::new())?;
    /// store.set(1, b"v".to_vec());
    /// assert_eq!(store.get(1), Some(&b"v"[..])); // visible before any save
    /// # Ok::<(), app::file_store::FileStoreError>(())
    /// ```
    fn set(&mut self, id: u32, bytes: Vec<u8>) {
        let index = self.index_mut();
        index.memory.insert(id, bytes);
        index.unsaved.insert(id);
        index.deleted.remove(&id);
    }

    fn encode<T: Output>(&mut self, id: u32, value: &T) {
        self.set(id, value.to_bytes())
    }

    /// Remove `id` from memory and mark the deletion pending — the reserved
    /// mirror of `set`: nothing reaches the disk until `save()` turns it
    /// into a tombstone record.
    ///
    /// ```
    /// # use app::file_store::{FileStore, MemoryHandles, MemoryStore};
    /// # let mut store = MemoryStore::new(MemoryHandles::new())?;
    /// store.set(1, b"v".to_vec());
    /// store.delete(1);
    /// assert_eq!(store.get(1), None); // gone from memory, disk untouched
    /// # Ok::<(), app::file_store::FileStoreError>(())
    /// ```
    fn delete(&mut self, id: u32) {
        let index = self.index_mut();
        index.memory.remove(&id);
        index.unsaved.remove(&id);
        index.deleted.insert(id);
    }

    /// Serialize the pending sets and deletes into one batch, append it at
    /// the validated log end, and clear the pending diff on success.
    ///
    /// Before writing, the physical size is reconciled with `log_end`: torn
    /// bytes or an unconfirmed batch left behind by a failed save or a crash
    /// are truncated away, so the new batch never lands after bytes that
    /// would stop replay on the next open. The repair is a single idempotent
    /// step, not a loop; retrying remains the caller's decision.
    ///
    /// On failure `unsaved` / `deleted` are kept and `log_end` does not
    /// advance, so the same `save()` can be retried as-is.
    ///
    /// ```
    /// # use app::file_store::{FileStore, MemoryHandles, MemoryStore};
    /// # let mut store = MemoryStore::new(MemoryHandles::new())?;
    /// store.set(1, b"v".to_vec());
    /// if store.save().is_err() {
    ///     store.save()?; // the pending diff survives a failed save; retrying is safe
    /// }
    /// # Ok::<(), app::file_store::FileStoreError>(())
    /// ```
    fn save(&mut self) -> Result<(), FileStoreError> {
        let index = self.index();
        let set_ids: Vec<u32> = index.unsaved.iter().copied().collect();
        let deleted_ids: Vec<u32> = index.deleted.iter().copied().collect();

        let mut batch = Vec::new();
        for &id in &set_ids {
            // set()/delete() keep unsaved ⊆ memory ids; the guard is defensive.
            if let Some(bytes) = index.memory.get(&id) {
                batch.extend_from_slice(&LogRecord::set(id, bytes.clone()).to_bytes());
            }
        }
        for &id in &deleted_ids {
            batch.extend_from_slice(&LogRecord::delete(id).to_bytes());
        }
        if !batch.is_empty() {
            batch.extend_from_slice(&LogRecord::commit().to_bytes());
        }
        let log_end = index.log_end;

        // Precondition repair: anything past the flush-confirmed end is torn
        // garbage or an unconfirmed batch — cut it off so the batch below
        // never lands after bytes that would stop replay on the next open.
        let size = self.size(File::Log)?;
        if size < log_end {
            // Never truncate upward: extending zero-fills the gap, and a
            // shrunken log means the single-writer premise is already broken.
            return Err(FileStoreError::Unknown(format!(
                "log shrank below the validated end ({} < {})",
                size, log_end
            )));
        }
        if size > log_end {
            self.truncate(File::Log, log_end)?;
        }

        append(&*self, File::Log, log_end, &batch)?;
        let index = self.index_mut();
        // Only a confirmed flush advances the validated end.
        index.log_end += batch.len() as u32;
        // Lift next_id over caller-supplied ids so in-process issuance stays
        // monotonic even when callers set() ids they made up themselves.
        for id in &set_ids {
            if *id > index.next_id {
                index.next_id = *id;
            }
        }
        index.unsaved.clear();
        index.deleted.clear();
        Ok(())
    }

    /// Roll back: drop the pending sets/deletes and rebuild `memory` from
    /// the flush-confirmed state (snapshot + log up to `log_end`; bytes past it
    /// were never acknowledged and are ignored). Reads the disk but never
    /// writes it — uncommitted data has no on-disk representation to undo.
    ///
    /// `next_id` is deliberately not rolled back: an id issued before the
    /// rollback may already be in use elsewhere in this process, so the
    /// counter stays monotonic. (A separate concern from the cross-restart
    /// re-issue accepted in [`OpfsStore::new`].)
    ///
    /// ```
    /// # use app::file_store::{FileStore, MemoryHandles, MemoryStore};
    /// # let mut store = MemoryStore::new(MemoryHandles::new())?;
    /// store.set(1, b"draft".to_vec());
    /// store.discard()?;               // unsaved set is rolled back
    /// assert_eq!(store.get(1), None);
    /// # Ok::<(), app::file_store::FileStoreError>(())
    /// ```
    fn discard(&mut self) -> Result<(), FileStoreError> {
        let snapshot_bytes = read_all(&*self, File::Snapshot)?;
        let log_bytes = read_all(&*self, File::Log)?;
        let (memory, _) = build_memory(&snapshot_bytes, self.index().confirmed(&log_bytes)?);
        let index = self.index_mut();
        index.memory = memory;
        index.unsaved.clear();
        index.deleted.clear();
        Ok(())
    }

    /// Fold the log into the snapshot: rebuild the snapshot from the flush-confirmed
    /// state (snapshot + log up to `log_end`), then empty the log.
    ///
    /// Deliberately disk -> disk: `memory` may hold unsaved changes, and
    /// deriving the snapshot from it would commit them while bypassing
    /// `save()`. The committed state is therefore re-read from snapshot/log
    /// (validated prefix only) and `memory` is neither consulted nor
    /// modified.
    ///
    /// The new snapshot is a full image of the committed state, and rewriting the
    /// snapshot destroys the old one. The log only holds the diff since the last
    /// compact, so elements held only by the old snapshot would be lost if the
    /// rewrite died halfway. Hence the order — a complete copy of the
    /// committed state goes into the log *before* the snapshot is touched:
    ///
    /// 0. Cut whatever lies past `log_end` (torn bytes, an unconfirmed batch)
    ///    so the copy below cannot land after bytes that stop replay.
    /// 1. Append the image to the log, flush, then advance `log_end`.
    ///    Fails -> snapshot and log's confirmed prefix are intact.
    /// 2. `snapshot.truncate(0)`, then write the image into the snapshot and flush.
    ///    Fails or dies -> the snapshot is empty or partial, but snapshot + log
    ///    (which now holds the whole image) still replays to the committed
    ///    state; a torn snapshot record is dropped by checksum validation.
    /// 3. `log_end = 0`, `log.truncate(0)`, then flush. Fails -> the new snapshot
    ///    is complete and the stale log reapplies on top of it; set/delete
    ///    replay is idempotent, so the result is unchanged. Whatever the
    ///    failed truncate left in the log lies past `log_end` and is cut by
    ///    the next `save` / `compact`.
    ///
    /// Every step is therefore safe to fail or to be killed at, and
    /// `compact()` itself can simply be called again. A retry after a
    /// failure past step 1 appends one more image to the log until a
    /// compact completes.
    ///
    /// `log_end` advances only once the image is flushed (step 1). It drops
    /// to 0 *before* the truncate in step 3, because a failed truncate may
    /// or may not have taken effect and the snapshot no longer needs the log.
    fn compact(&mut self) -> Result<(), FileStoreError> {
        let snapshot_bytes = read_all(&*self, File::Snapshot)?;
        let log_bytes = read_all(&*self, File::Log)?;
        let log_end = self.index().log_end;
        let (committed, _) = build_memory(&snapshot_bytes, self.index().confirmed(&log_bytes)?);

        let mut image: Vec<u8> = committed
            .iter()
            .flat_map(|(&id, data)| LogRecord::set(id, data.clone()).to_bytes())
            .collect();
        if !image.is_empty() {
            image.extend_from_slice(&LogRecord::commit().to_bytes());
        }

        // 0. Precondition repair, as in `save`.
        if log_bytes.len() as u32 > log_end {
            self.truncate(File::Log, log_end)?;
        }
        // 1. The log holds a whole copy of the committed state.
        append(&*self, File::Log, log_end, &image)?;
        self.index_mut().log_end = log_end + image.len() as u32;
        // 2. Only now is the old snapshot expendable.
        self.truncate(File::Snapshot, 0)?;
        append(&*self, File::Snapshot, 0, &image)?;
        // 3. The snapshot alone now holds the committed state, so nothing in the
        //    log is committed truth any more: reset `log_end` first. A failed
        //    truncate has an unknown effect (it may have emptied the file);
        //    with `log_end` still pointing into it, the next call would see
        //    a "shrunken" log and fail for good.
        self.index_mut().log_end = 0;
        self.truncate(File::Log, 0)?;
        self.flush(File::Log)?;
        Ok(())
    }
}

/// Classify a `JsValue` error (expected: `DOMException` or `TypeError`) into
/// a `FileStoreError`. `context` names the failing operation and is used in
/// messages only, never for classification.
///
/// Paths where `TypeError` means something else must use a
/// dedicated classifier (see `classify_get_file_handle`).
pub trait Mount: FileStore {
    fn open(
        identifier: Identifier,
        create: bool,
    ) -> impl Future<Output = Result<Self::Handle, FileStoreError>>;

    fn names() -> impl Future<Output = Result<Vec<String>, FileStoreError>>;

    fn versions(name: &str) -> impl Future<Output = Result<Vec<Version>, FileStoreError>> {
        async move {
            let names = Self::names().await?;
            Ok(Identifier::versions_in(name, names.iter().map(String::as_str)))
        }
    }
}

#[cfg(feature = "file_store")]
fn classify(context: &str, error: JsValue) -> FileStoreError {
    if let Some(exception) = error.dyn_ref::<DomException>() {
        let message = format!("{}: {} ({})", context, exception.message(), exception.name());
        return match exception.name().as_str() {
            "InvalidStateError" => FileStoreError::InvalidState(message),
            "QuotaExceededError" => FileStoreError::QuotaExceeded(message),
            "NoModificationAllowedError" => FileStoreError::NoModificationAllowed(message),
            _ => FileStoreError::Unknown(message),
        };
    }
    // TypeError is not a DOMException, so it has no name() to match on.
    FileStoreError::Unsupported(format!("{}: {:?}", context, error))
}

/// Classifier dedicated to `getFileHandle`: there, `TypeError` means "name
/// is not a valid file name" (whatwg/fs) — not the unsupported-offset
/// meaning `classify()` assumes — so it maps to `InvalidName` instead.
/// A genuine `DOMException` (NotAllowedError / NotFoundError /
/// TypeMismatchError, …) still goes through the common classification.
#[cfg(feature = "file_store")]
fn classify_get_file_handle(context: &str, error: JsValue, create: bool) -> FileStoreError {
    if let Some(exception) = error.dyn_ref::<DomException>() {
        if !create && exception.name() == "NotFoundError" {
            return FileStoreError::NotFound(format!("{}: {}", context, exception.message()));
        }
        return classify(context, error);
    }
    FileStoreError::InvalidName(format!("{}: {:?}", context, error))
}

/// Read/write options positioned at byte offset `shift`.
#[cfg(feature = "file_store")]
fn options_at(shift: u32) -> FileSystemReadWriteOptions {
    let options = FileSystemReadWriteOptions::new();
    options.set_at(shift as f64);
    options
}

/// Open `filename` inside `dir` and take its `SyncAccessHandle`
/// (an exclusive lock on the file).
#[cfg(feature = "file_store")]
async fn open(
    dir: &FileSystemDirectoryHandle,
    filename: &str,
    options: &FileSystemGetFileOptions,
    create: bool,
) -> Result<FileSystemSyncAccessHandle, FileStoreError> {
    let file_handle = JsFuture::from(dir.get_file_handle_with_options(filename, options))
        .await
        .map_err(|e| classify_get_file_handle(&format!("getFileHandle {}", filename), e, create))?;

    // Per spec createSyncAccessHandle never throws TypeError (DOMExceptions
    // only), so the common classifier is sufficient on this path.
    let handle = JsFuture::from(
        file_handle.unchecked_ref::<FileSystemFileHandle>().create_sync_access_handle(),
    )
    .await
    .map_err(|e| classify(&format!("createSyncAccessHandle {}", filename), e))?;

    Ok(handle.unchecked_into())
}

#[cfg(feature = "file_store")]
pub struct OpfsHandles {
    snapshot: FileSystemSyncAccessHandle,
    log:      FileSystemSyncAccessHandle,
}

/// OPFS-backed store: sync access handles to the snapshot/log pair plus the RAM
/// index holding the entire current state.
///
/// `unsaved` / `deleted` form the pending diff against the last successful
/// `save()`; they are the only route by which mutations reach the disk.
///
/// # Examples
///
/// Full lifecycle (requires a dedicated worker agent, hence `no_run`):
///
/// ```no_run
/// # async fn example() -> Result<(), app::file_store::FileStoreError> {
/// use app::{
///     VERSION,
///     file_store::{FileStore, Identifier, Mount, OpfsStore},
/// };
///
/// let mut store = OpfsStore::open(Identifier { name: "tenant", version: VERSION }, true).await.and_then(OpfsStore::new)?;
/// let id = store.issue_id();
/// store.set(id, b"payload".to_vec());
/// store.save()?;                                  // durable from here
/// assert_eq!(store.get(id), Some(&b"payload"[..]));
/// store.compact()?;                               // fold the log into the snapshot
/// store.close();                                  // once, right before worker shutdown
/// # Ok(()) }
/// ```
#[cfg(feature = "file_store")]
pub struct OpfsStore {
    snapshot: FileSystemSyncAccessHandle,
    log:      FileSystemSyncAccessHandle,
    index:    Index,
}

#[cfg(feature = "file_store")]
impl OpfsStore {
    fn file(&self, file: File) -> &FileSystemSyncAccessHandle {
        match file {
            File::Snapshot => &self.snapshot,
            File::Log => &self.log,
        }
    }
}

#[cfg(feature = "file_store")]
impl FileStore for OpfsStore {
    type Handle = OpfsHandles;

    fn from_handle(handle: OpfsHandles) -> Self {
        Self { snapshot: handle.snapshot, log: handle.log, index: Index::new() }
    }

    fn index(&self) -> &Index {
        &self.index
    }

    fn index_mut(&mut self) -> &mut Index {
        &mut self.index
    }

    fn size(&self, file: File) -> Result<u32, FileStoreError> {
        self.file(file).get_size().map(|size| size as u32).map_err(|e| classify("get_size", e))
    }

    fn read_at(&self, file: File, buffer: &mut [u8], at: u32) -> Result<usize, FileStoreError> {
        self.file(file)
            .read_with_u8_array_and_options(buffer, &options_at(at))
            .map(|read| read as usize)
            .map_err(|e| classify("read", e))
    }

    fn write_at(&self, file: File, data: &[u8], at: u32) -> Result<usize, FileStoreError> {
        self.file(file)
            .write_with_u8_array_and_options(data, &options_at(at))
            .map(|written| written as usize)
            .map_err(|e| classify("write", e))
    }

    fn flush(&self, file: File) -> Result<(), FileStoreError> {
        self.file(file).flush().map_err(|e| classify("flush", e))
    }

    fn truncate(&self, file: File, size: u32) -> Result<(), FileStoreError> {
        self.file(file).truncate_with_u32(size).map_err(|e| classify("truncate", e))
    }

    fn close(&self) {
        self.snapshot.close();
        self.log.close();
    }
}

#[cfg(feature = "file_store")]
impl Mount for OpfsStore {
    async fn open(identifier: Identifier, create: bool) -> Result<OpfsHandles, FileStoreError> {
        let dir = directory().await?;
        let options = FileSystemGetFileOptions::new();
        options.set_create(create);

        let snapshot = open(&dir, &identifier.file("snap"), &options, create).await?;
        let log = match open(&dir, &identifier.file("log"), &options, create).await {
            Ok(log) => log,
            Err(error) => {
                snapshot.close();
                return Err(error);
            }
        };
        Ok(OpfsHandles { snapshot, log })
    }

    async fn names() -> Result<Vec<String>, FileStoreError> {
        let keys = directory().await?.keys();
        let mut names = Vec::new();
        loop {
            let next = keys.next().map_err(|e| classify("keys", e))?;
            let next: js_sys::IteratorNext =
                JsFuture::from(next).await.map_err(|e| classify("keys", e))?.unchecked_into();
            if next.done() {
                break;
            }
            names.extend(next.value().as_string());
        }
        names.sort();
        Ok(names)
    }
}

#[cfg(feature = "file_store")]
async fn directory() -> Result<FileSystemDirectoryHandle, FileStoreError> {
    let worker: WorkerGlobalScope = js_sys::global()
        .dyn_into()
        .map_err(|_| FileStoreError::Unknown("not in WorkerGlobalScope".to_string()))?;
    let root = JsFuture::from(worker.navigator().storage().get_directory())
        .await
        .map_err(|e| classify("getDirectory", e))?;
    Ok(root.unchecked_into())
}

struct MemoryFileState {
    bytes: Vec<u8>,
}

pub struct MemoryFile(Rc<RefCell<MemoryFileState>>, Cell<bool>);

impl MemoryFile {
    fn new() -> Self {
        Self(Rc::new(RefCell::new(MemoryFileState { bytes: Vec::new() })), Cell::new(false))
    }
}

impl Clone for MemoryFile {
    fn clone(&self) -> Self {
        Self(self.0.clone(), Cell::new(false))
    }
}

#[derive(Clone)]
pub struct MemoryHandles {
    snapshot: MemoryFile,
    log:      MemoryFile,
}

impl MemoryHandles {
    pub fn new() -> Self {
        Self { snapshot: MemoryFile::new(), log: MemoryFile::new() }
    }
}

#[cfg(unix)]
fn classify_io(context: &str, error: io::Error) -> FileStoreError {
    let message = format!("{}: {}", context, error);
    match error.kind() {
        ErrorKind::NotFound => FileStoreError::NotFound(message),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => FileStoreError::QuotaExceeded(message),
        ErrorKind::PermissionDenied | ErrorKind::ResourceBusy => {
            FileStoreError::NoModificationAllowed(message)
        }
        ErrorKind::Unsupported => FileStoreError::Unsupported(message),
        ErrorKind::InvalidInput => FileStoreError::InvalidName(message),
        _ => FileStoreError::Unknown(message),
    }
}

#[cfg(unix)]
fn locate(root: &Path, identifier: Identifier, extension: &str) -> Result<PathBuf, FileStoreError> {
    let name = identifier.name;
    let valid = !name.is_empty()
        && !name.starts_with('/')
        && name.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        });
    if !valid {
        return Err(FileStoreError::InvalidName(format!("store name: {name}")));
    }
    Ok(root.join(identifier.file(extension)))
}

#[cfg(unix)]
pub struct FsHandles {
    snapshot: OsFile,
    log:      OsFile,
}

#[cfg(unix)]
pub struct FsStore {
    snapshot: OsFile,
    log:      OsFile,
    index:    Index,
}

#[cfg(unix)]
fn read_names(directory: &Path) -> Result<Vec<String>, FileStoreError> {
    let entries = match fs::read_dir(directory) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries.map_err(|error| classify_io("read_dir", error))?,
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| classify_io("read_dir", error))?;
        names.extend(entry.file_name().into_string());
    }
    names.sort();
    Ok(names)
}

#[cfg(unix)]
impl FsStore {
    pub fn versions(root: &Path, name: &str) -> Result<Vec<Version>, FileStoreError> {
        let (directory, name) = match name.rsplit_once('/') {
            Some((directory, name)) => (root.join(directory), name),
            None => (root.to_path_buf(), name),
        };
        let names = read_names(&directory)?;
        Ok(Identifier::versions_in(name, names.iter().map(String::as_str)))
    }

    pub fn open(
        root: &Path,
        identifier: Identifier,
        create: bool,
    ) -> Result<FsHandles, FileStoreError> {
        let snapshot = Self::open_file(&locate(root, identifier, "snap")?, create)?;
        let log = Self::open_file(&locate(root, identifier, "log")?, create)?;
        Ok(FsHandles { snapshot, log })
    }

    fn select(&self, file: File) -> &OsFile {
        match file {
            File::Snapshot => &self.snapshot,
            File::Log => &self.log,
        }
    }

    fn open_file(path: &Path, create: bool) -> Result<OsFile, FileStoreError> {
        if create && let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| classify_io("create_dir_all", e))?;
        }
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(create)
            .open(path)
            .map_err(|e| classify_io(&format!("open {}", path.display()), e))
    }
}

#[cfg(unix)]
impl FileStore for FsStore {
    type Handle = FsHandles;

    fn from_handle(handle: FsHandles) -> Self {
        Self { snapshot: handle.snapshot, log: handle.log, index: Index::new() }
    }

    fn index(&self) -> &Index {
        &self.index
    }

    fn index_mut(&mut self) -> &mut Index {
        &mut self.index
    }

    fn size(&self, file: File) -> Result<u32, FileStoreError> {
        let length = self.select(file).metadata().map_err(|e| classify_io("metadata", e))?.len();
        u32::try_from(length)
            .map_err(|_| FileStoreError::Unknown(format!("size {length} exceeds u32")))
    }

    fn read_at(&self, file: File, buffer: &mut [u8], at: u32) -> Result<usize, FileStoreError> {
        self.select(file).read_at(buffer, at as u64).map_err(|e| classify_io("read_at", e))
    }

    fn write_at(&self, file: File, data: &[u8], at: u32) -> Result<usize, FileStoreError> {
        self.select(file).write_at(data, at as u64).map_err(|e| classify_io("write_at", e))
    }

    fn flush(&self, file: File) -> Result<(), FileStoreError> {
        self.select(file).sync_data().map_err(|e| classify_io("sync_data", e))
    }

    fn truncate(&self, file: File, size: u32) -> Result<(), FileStoreError> {
        self.select(file).set_len(size as u64).map_err(|e| classify_io("set_len", e))
    }

    fn close(&self) {}
}

#[cfg(all(test, unix))]
thread_local! {
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

#[cfg(all(test, unix))]
impl Mount for FsStore {
    fn open(
        identifier: Identifier,
        create: bool,
    ) -> impl Future<Output = Result<FsHandles, FileStoreError>> {
        ready(ROOT.with(|root| Self::open(root.borrow().as_ref().unwrap(), identifier, create)))
    }

    fn names() -> impl Future<Output = Result<Vec<String>, FileStoreError>> {
        ready(ROOT.with(|root| read_names(root.borrow().as_ref().unwrap())))
    }
}

#[cfg(test)]
thread_local! {
    static DISKS: RefCell<BTreeMap<String, MemoryHandles>> = const { RefCell::new(BTreeMap::new()) };
}

pub struct MemoryStore {
    snapshot: MemoryFile,
    log:      MemoryFile,
    index:    Index,
}

impl MemoryStore {
    fn select(&self, file: File) -> &MemoryFile {
        match file {
            File::Snapshot => &self.snapshot,
            File::Log => &self.log,
        }
    }

    fn ensure_open(&self, file: File) -> Result<(), FileStoreError> {
        if self.select(file).1.get() {
            return Err(FileStoreError::InvalidState(String::from("closed")));
        }
        Ok(())
    }
}

impl FileStore for MemoryStore {
    type Handle = MemoryHandles;

    fn from_handle(handle: MemoryHandles) -> Self {
        Self { snapshot: handle.snapshot, log: handle.log, index: Index::new() }
    }

    fn index(&self) -> &Index {
        &self.index
    }

    fn index_mut(&mut self) -> &mut Index {
        &mut self.index
    }

    fn size(&self, file: File) -> Result<u32, FileStoreError> {
        self.ensure_open(file)?;
        Ok(self.select(file).0.borrow().bytes.len() as u32)
    }

    fn read_at(&self, file: File, buffer: &mut [u8], at: u32) -> Result<usize, FileStoreError> {
        self.ensure_open(file)?;
        let state = self.select(file).0.borrow();
        let start = (at as usize).min(state.bytes.len());
        let count = buffer.len().min(state.bytes.len() - start);
        buffer[..count].copy_from_slice(&state.bytes[start..start + count]);
        Ok(count)
    }

    fn write_at(&self, file: File, data: &[u8], at: u32) -> Result<usize, FileStoreError> {
        self.ensure_open(file)?;
        let mut state = self.select(file).0.borrow_mut();
        let end = at as usize + data.len();
        if state.bytes.len() < end {
            state.bytes.resize(end, 0);
        }
        state.bytes[at as usize..end].copy_from_slice(data);
        Ok(data.len())
    }

    fn flush(&self, file: File) -> Result<(), FileStoreError> {
        self.ensure_open(file)
    }

    fn truncate(&self, file: File, size: u32) -> Result<(), FileStoreError> {
        self.ensure_open(file)?;
        self.select(file).0.borrow_mut().bytes.resize(size as usize, 0);
        Ok(())
    }

    fn close(&self) {
        self.snapshot.1.set(true);
        self.log.1.set(true);
    }
}

impl MemoryStore {
    pub fn versions(name: &str) -> Vec<Version> {
        #[cfg(test)]
        let versions = DISKS
            .with(|disks| Identifier::versions_in(name, disks.borrow().keys().map(String::as_str)));
        #[cfg(not(test))]
        let versions = Identifier::versions_in(name, [].into_iter());
        versions
    }

    pub fn handles(identifier: Identifier, create: bool) -> Result<MemoryHandles, FileStoreError> {
        let key = identifier.file("mem");
        #[cfg(test)]
        let handles = DISKS.with(|disks| {
            let mut disks = disks.borrow_mut();
            if !create && !disks.contains_key(&key) {
                return Err(FileStoreError::NotFound(key));
            }
            Ok(disks.entry(key).or_insert_with(MemoryHandles::new).clone())
        });
        #[cfg(not(test))]
        let handles =
            if create { Ok(MemoryHandles::new()) } else { Err(FileStoreError::NotFound(key)) };
        handles
    }
}

impl Mount for MemoryStore {
    fn open(
        identifier: Identifier,
        create: bool,
    ) -> impl Future<Output = Result<MemoryHandles, FileStoreError>> {
        ready(Self::handles(identifier, create))
    }

    fn names() -> impl Future<Output = Result<Vec<String>, FileStoreError>> {
        #[cfg(test)]
        let names = DISKS.with(|disks| disks.borrow().keys().cloned().collect());
        #[cfg(not(test))]
        let names = Vec::new();
        ready(Ok(names))
    }
}

#[cfg(test)]
impl MemoryHandles {
    pub fn duplicate(&self) -> Self {
        let copy = |file: &MemoryFile| {
            let state = MemoryFileState { bytes: file.0.borrow().bytes.clone() };
            MemoryFile(Rc::new(RefCell::new(state)), Cell::new(false))
        };
        Self { snapshot: copy(&self.snapshot), log: copy(&self.log) }
    }

    pub fn log_size(&self) -> usize {
        self.log.0.borrow().bytes.len()
    }

    pub fn cut_log(&self, size: usize) {
        self.log.0.borrow_mut().bytes.truncate(size);
    }

    pub fn count_committed(&self) -> usize {
        let snapshot = self.snapshot.0.borrow();
        let log = self.log.0.borrow();
        build_memory(&snapshot.bytes, &log.bytes).0.len()
    }
}

#[cfg(test)]
impl Index {
    pub fn log_end(&self) -> usize {
        self.log_end as usize
    }

    pub fn count_pending(&self) -> usize {
        self.unsaved.len() + self.deleted.len()
    }
}

#[cfg(test)]
#[cfg_attr(
    target_arch = "wasm32",
    expect(dead_code, reason = "the host and wasm suites use different subsets of these helpers")
)]
pub mod cases {
    //! Backend-independent scenarios, written once over `S: FileStore` and
    //! run on `MemoryStore` (host), `OpfsStore` (browser) and `FsStore` (unix)
    //! by the thin wrappers in `memory_tests` / `opfs_tests` / `fs_tests`,
    //! which list them in the same order.
    //!
    //! Test map — one row per trait method, one column per kind of check, so
    //! a gap is a blank cell. The map is in `reference/FileStore.md`; its
    //! columns are:
    //!
    //! | kind                              | what it pins down                           |
    //! |-----------------------------------|---------------------------------------------|
    //! | RAM / disk postcondition          | what a successful call leaves behind        |
    //! | sweep                             | any single I/O failure or crash, per step   |
    //! | scenario                          | interactions between calls                  |
    //! | recorded                          | current behavior that is not a requirement  |
    use alloc::boxed::Box;

    use super::*;
    use crate::{Rng, VERSION, event::store};

    pub const ID_LIMIT: u32 = u32::MAX;

    pub(super) fn fuzz_records(rng: &mut Rng) -> Vec<LogRecord> {
        (0..rng.below(12))
            .map(|_| {
                let id = rng.below(6) as u32;
                if rng.chance(30) {
                    LogRecord::delete(id)
                } else {
                    let length = rng.below(20);
                    LogRecord::set(id, rng.bytes(length))
                }
            })
            .collect()
    }

    pub(super) fn replay(state: &mut BTreeMap<u32, Vec<u8>>, records: &[LogRecord]) {
        for record in records {
            match record.operation {
                Operation::Set => state.insert(record.id, record.data.clone()),
                Operation::Delete => state.remove(&record.id),
                Operation::Commit => None,
            };
        }
    }

    pub(super) fn apply(store: &mut impl FileStore, records: &[LogRecord]) {
        for record in records {
            match record.operation {
                Operation::Set => store.set(record.id, record.data.clone()),
                Operation::Delete => store.delete(record.id),
                Operation::Commit => {}
            }
        }
    }

    pub fn snapshot(store: &impl FileStore) -> BTreeMap<u32, Vec<u8>> {
        store.range(0, ID_LIMIT).map(|(id, bytes)| (id, bytes.to_vec())).collect()
    }

    pub fn sever_record() -> Vec<u8> {
        LogRecord::set(1, b"aaa".to_vec()).to_bytes()[..7].to_vec()
    }

    /// # fault injector
    ///
    /// Every scenario below drives the store through `FaultInjector<S>`, which sees
    /// each I/O call the algorithm makes. A new step added to `save` /
    /// `discard` / `compact` shows up in `calls` and is therefore swept by
    /// `sweep` without touching any test.
    ///
    /// One I/O call as the algorithm issues it; `Write` carries the byte
    /// length, `Truncate` the new size.
    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum Access {
        Size,
        Read,
        Write(u32),
        Flush,
        Truncate(u32),
    }

    /// Where inside call number `index` an injected fault lands.
    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum Hit {
        /// The call fails without taking effect.
        Before,
        /// The call takes full effect, then reports failure (written but
        /// unconfirmed — what a failed flush leaves behind).
        After,
        /// Only the first `n` bytes of a write land, then it fails.
        Partial(u32),
    }

    /// Delegates to `S`, records every call, and can inject one fault.
    pub struct FaultInjector<S: FileStore> {
        inner:               S,
        /// Every I/O call since the last clear, in order.
        pub calls:           RefCell<Vec<(&'static str, Access)>>,
        /// `(index into calls, where)`: the one call to break.
        pub at:              Cell<Option<(usize, Hit)>>,
        /// Fail every write to this file (`"snapshot"` / `"log"`) before it lands.
        pub fail_writes_to:  Cell<Option<&'static str>>,
        /// Fail every flush of this file: what was written stays, unconfirmed.
        pub fail_flushes_of: Cell<Option<&'static str>>,
        /// Serve at most this many bytes per `read_at` / `write_at` (short I/O).
        pub chunk:           Cell<Option<usize>>,
        /// Make `read_at` / `write_at` report no progress (`Ok(0)`).
        pub stall:           Cell<bool>,
    }

    fn display(file: File) -> &'static str {
        match file {
            File::Snapshot => "snapshot",
            File::Log => "log",
        }
    }

    fn forge_error() -> FileStoreError {
        FileStoreError::InvalidState(String::from("injected"))
    }

    impl<S: FileStore> FaultInjector<S> {
        fn trace<T>(
            &self,
            file: File,
            access: Access,
            run: impl FnOnce() -> Result<T, FileStoreError>,
        ) -> Result<T, FileStoreError> {
            let index = self.calls.borrow().len();
            self.calls.borrow_mut().push((display(file), access));
            match self.at.get() {
                Some((at, Hit::Before)) if at == index => Err(forge_error()),
                Some((at, Hit::After)) if at == index => run().and(Err(forge_error())),
                _ => run(),
            }
        }
    }

    impl<S: Mount> Mount for FaultInjector<S> {
        fn open(
            identifier: Identifier,
            create: bool,
        ) -> impl Future<Output = Result<S::Handle, FileStoreError>> {
            S::open(identifier, create)
        }

        fn names() -> impl Future<Output = Result<Vec<String>, FileStoreError>> {
            S::names()
        }
    }

    impl<S: FileStore> FileStore for FaultInjector<S> {
        type Handle = S::Handle;

        fn from_handle(handle: S::Handle) -> Self {
            Self {
                inner:           S::from_handle(handle),
                calls:           RefCell::new(Vec::new()),
                at:              Cell::new(None),
                fail_writes_to:  Cell::new(None),
                fail_flushes_of: Cell::new(None),
                chunk:           Cell::new(None),
                stall:           Cell::new(false),
            }
        }

        fn index(&self) -> &Index {
            self.inner.index()
        }

        fn index_mut(&mut self) -> &mut Index {
            self.inner.index_mut()
        }

        fn size(&self, file: File) -> Result<u32, FileStoreError> {
            self.trace(file, Access::Size, || self.inner.size(file))
        }

        fn read_at(&self, file: File, buffer: &mut [u8], at: u32) -> Result<usize, FileStoreError> {
            if self.stall.get() {
                self.calls.borrow_mut().push((display(file), Access::Read));
                return Ok(0);
            }
            let limit = self.chunk.get().map_or(buffer.len(), |chunk| chunk.min(buffer.len()));
            self.trace(file, Access::Read, || self.inner.read_at(file, &mut buffer[..limit], at))
        }

        fn write_at(&self, file: File, data: &[u8], at: u32) -> Result<usize, FileStoreError> {
            let data = &data[..self.chunk.get().map_or(data.len(), |chunk| chunk.min(data.len()))];
            let access = Access::Write(data.len() as u32);
            if self.stall.get() {
                self.calls.borrow_mut().push((display(file), access));
                return Ok(0);
            }
            if let Some((index, Hit::Partial(n))) = self.at.get()
                && index == self.calls.borrow().len()
            {
                self.calls.borrow_mut().push((display(file), access));
                self.inner.write_at(file, &data[..n as usize], at)?;
                return Err(forge_error());
            }
            if self.fail_writes_to.get() == Some(display(file)) {
                self.calls.borrow_mut().push((display(file), access));
                return Err(forge_error());
            }
            self.trace(file, access, || self.inner.write_at(file, data, at))
        }

        fn flush(&self, file: File) -> Result<(), FileStoreError> {
            if self.fail_flushes_of.get() == Some(display(file)) {
                self.calls.borrow_mut().push((display(file), Access::Flush));
                return Err(forge_error());
            }
            self.trace(file, Access::Flush, || self.inner.flush(file))
        }

        fn truncate(&self, file: File, size: u32) -> Result<(), FileStoreError> {
            self.trace(file, Access::Truncate(size), || self.inner.truncate(file, size))
        }

        fn close(&self) {
            self.inner.close()
        }
    }

    fn derive_identifier(name: &str, number: usize) -> Identifier {
        Identifier {
            name:    Box::leak(format!("{name}_{number}").into_boxed_str()),
            version: VERSION,
        }
    }

    /// What the snapshot and the log hold on their own, not overlaid.
    fn separate(store: &impl FileStore) -> (BTreeMap<u32, Vec<u8>>, BTreeMap<u32, Vec<u8>>) {
        let (mut snapshot, mut log) = (BTreeMap::new(), BTreeMap::new());
        apply_log(&mut snapshot, &read_all(store, File::Snapshot).unwrap());
        apply_log(&mut log, &read_all(store, File::Log).unwrap());
        (snapshot, log)
    }

    /// # i/o helpers and the single-writer premise
    /// `read_all` / `append` must loop on short reads and writes.
    pub async fn trickle_io<S: Mount>(name: &str) {
        let identifier = derive_identifier(name, 0);
        let (mut store, layout) = arrange::<S>(identifier, false).await;
        store.chunk.set(Some(3));
        store.save().unwrap();
        store.compact().unwrap();
        store.discard().unwrap();
        assert_eq!(snapshot(&store), layout.current);
        store.chunk.set(None);
        store.close();

        let reopened = store::open::<S>(identifier).await.unwrap();
        assert_eq!(snapshot(&reopened), layout.current);
        reopened.close();
    }

    /// A read or write that reports no progress ends in `Unknown`, never in
    /// a loop, and leaves RAM and the pending diff alone.
    pub async fn stall_io<S: Mount>(name: &str) {
        let identifier = derive_identifier(name, 0);
        let (mut store, layout) = arrange::<S>(identifier, false).await;
        store.stall.set(true);
        for method in [Method::Save, Method::Discard, Method::Compact] {
            let result = invoke(method, &mut store);
            assert!(matches!(result, Err(FileStoreError::Unknown(_))), "{method:?}: {result:?}");
        }
        store.stall.set(false);
        assert_eq!(snapshot(&store), layout.current);
        assert_eq!(store.index().count_pending(), layout.batch.len());
        store.save().unwrap();
        store.close();

        let reopened = store::open::<S>(identifier).await.unwrap();
        assert_eq!(snapshot(&reopened), layout.current);
        reopened.close();
    }

    /// A log shorter than `log_end` means someone else wrote to it. Every
    /// method reports that and none of them repairs it by extending the file
    /// (which would zero-fill) or by writing anything else.
    pub async fn shrink_log<S: Mount>(name: &str) {
        let (mut store, layout) = arrange::<S>(derive_identifier(name, 0), false).await;
        let log_end = store.index().log_end;
        assert!(log_end > 0);
        store.truncate(File::Log, log_end - 1).unwrap();
        let sizes = (store.size(File::Snapshot).unwrap(), store.size(File::Log).unwrap());

        for method in [Method::Save, Method::Discard, Method::Compact] {
            match invoke(method, &mut store) {
                Err(FileStoreError::Unknown(message)) => {
                    assert!(message.contains("shrank"), "{method:?}: {message}")
                }
                other => panic!("{method:?}: {other:?}"),
            }
        }
        assert_eq!(snapshot(&store), layout.current);
        assert_eq!(store.index().count_pending(), layout.batch.len());
        assert_eq!((store.size(File::Snapshot).unwrap(), store.size(File::Log).unwrap()), sizes);
        store.close();
    }

    /// # sweep
    /// The methods that touch the disk. `new` is read-only and shares
    /// `read_all` with `discard`, so a fault there cannot change the disk.
    #[derive(Clone, Copy, Debug)]
    pub enum Method {
        Save,
        Discard,
        Compact,
    }

    /// What the caller does after the fault surfaced.
    #[derive(Clone, Copy, Debug)]
    enum Afterwards {
        /// Nothing: the process dies here. Reopen sees what the disk holds.
        Crash,
        /// Retry the same call, the way `save`'s contract invites.
        Retry,
        /// Roll back with `discard`, then carry on.
        Discard,
    }

    /// State every sweep starts from: snapshot `{1, 2}`, log `{3, 4}`, and a
    /// pending diff on top that deletes a snapshot-only id, overwrites a
    /// log-only id and adds a new one.
    struct Layout {
        /// Flush-confirmed truth.
        committed: BTreeMap<u32, Vec<u8>>,
        /// Committed plus the pending diff (what RAM shows).
        current:   BTreeMap<u32, Vec<u8>>,
        /// The records `save` will write, in write order.
        batch:     Vec<LogRecord>,
        /// An unconfirmed batch a failed save left past `log_end` (empty if
        /// none). Visible to a reopen until a `save` / `compact` cuts it.
        ghost:     Vec<LogRecord>,
    }

    impl Layout {
        /// States a reopen may legitimately show after a crash inside `method`.
        fn admit(&self, method: Method) -> Vec<BTreeMap<u32, Vec<u8>>> {
            let whole = |records: &[LogRecord]| {
                let mut state = self.committed.clone();
                replay(&mut state, records);
                state
            };
            // The ghost may still be there if the cut never ran.
            let mut allowed = vec![self.committed.clone(), whole(&self.ghost)];
            if matches!(method, Method::Save) {
                allowed.push(whole(&self.batch));
            }
            allowed
        }

        /// The disk after `method` succeeded.
        fn resolve(&self, method: Method) -> &BTreeMap<u32, Vec<u8>> {
            match method {
                Method::Save => &self.current,
                Method::Discard | Method::Compact => &self.committed,
            }
        }
    }

    async fn arrange<S: Mount>(identifier: Identifier, ghost: bool) -> (FaultInjector<S>, Layout) {
        let mut store = store::open::<FaultInjector<S>>(identifier).await.unwrap();
        apply(&mut store, &[LogRecord::set(1, b"s1".to_vec()), LogRecord::set(2, b"s2".to_vec())]);
        store.save().unwrap();
        store.compact().unwrap();
        apply(&mut store, &[LogRecord::set(3, b"l3".to_vec()), LogRecord::set(4, b"l4".to_vec())]);
        store.save().unwrap();
        let committed = snapshot(&store);

        // A failed flush leaves a whole batch past `log_end`: valid records
        // that a reopen would replay. Six equal-sized records, so that
        // overwriting only the first few still leaves aligned ones behind.
        let mut leftover = Vec::new();
        if ghost {
            leftover = (10..=15).map(|id| LogRecord::set(id, b"g!".to_vec())).collect();
            apply(&mut store, &leftover);
            store.fail_flushes_of.set(Some("log"));
            assert!(store.save().is_err());
            store.fail_flushes_of.set(None);
            store.discard().unwrap();
            assert_eq!(snapshot(&store), committed);
        }

        apply(
            &mut store,
            &[
                LogRecord::delete(1),
                LogRecord::set(3, b"p3".to_vec()),
                LogRecord::set(5, b"p5".to_vec()),
            ],
        );
        let current = snapshot(&store);
        let index = store.index();
        let mut batch: Vec<LogRecord> =
            index.unsaved.iter().map(|&id| LogRecord::set(id, index.memory[&id].clone())).collect();
        batch.extend(index.deleted.iter().map(|&id| LogRecord::delete(id)));
        (store, Layout { committed, current, batch, ghost: leftover })
    }

    fn invoke(method: Method, store: &mut impl FileStore) -> Result<(), FileStoreError> {
        match method {
            Method::Save => store.save(),
            Method::Discard => store.discard(),
            Method::Compact => store.compact(),
        }
    }

    /// Every `(call, hit)` worth breaking, derived from the calls a clean run made.
    fn enumerate_sites(calls: &[(&'static str, Access)]) -> Vec<(usize, Hit)> {
        let mut sites = Vec::new();
        for (index, (_, access)) in calls.iter().enumerate() {
            sites.push((index, Hit::Before));
            match *access {
                Access::Size | Access::Read => {}
                Access::Flush | Access::Truncate(_) => sites.push((index, Hit::After)),
                Access::Write(length) => {
                    sites.push((index, Hit::After));
                    sites.extend((1..length).map(|n| (index, Hit::Partial(n))));
                }
            }
        }
        sites
    }

    async fn verify<S: Mount>(
        identifier: Identifier,
        method: Method,
        site: (usize, Hit),
        afterwards: Afterwards,
        ghost: bool,
    ) {
        let context = format!("{method:?} (ghost {ghost}) fault {site:?} then {afterwards:?}");
        let (mut store, layout) = arrange::<S>(identifier, ghost).await;
        store.calls.borrow_mut().clear();
        store.at.set(Some(site));
        let result = invoke(method, &mut store);
        store.at.set(None);
        assert!(result.is_err(), "{context}: the fault must surface");

        // A failed call leaves RAM and the pending diff alone.
        assert_eq!(snapshot(&store), layout.current, "{context}: RAM");
        assert_eq!(store.index().count_pending(), layout.batch.len(), "{context}: pending diff");

        match afterwards {
            Afterwards::Crash => {}
            Afterwards::Retry => {
                invoke(method, &mut store).unwrap_or_else(|e| panic!("{context}: retry: {e}"));
            }
            Afterwards::Discard => {
                store.discard().unwrap();
                assert_eq!(snapshot(&store), layout.committed, "{context}: discard");
                if !matches!(method, Method::Discard) {
                    invoke(method, &mut store).unwrap_or_else(|e| panic!("{context}: rerun: {e}"));
                }
            }
        }
        store.close();

        let reopened = store::open::<S>(identifier).await.unwrap();
        let seen = snapshot(&reopened);
        reopened.close();
        match afterwards {
            Afterwards::Crash => {
                assert!(layout.admit(method).contains(&seen), "{context}: reopened {seen:?}")
            }
            Afterwards::Retry => {
                assert_eq!(&seen, layout.resolve(method), "{context}: reopened after retry")
            }
            Afterwards::Discard => {
                assert_eq!(seen, layout.committed, "{context}: reopened after discard")
            }
        }
    }

    /// A file may only be truncated once the *other* file has no unflushed
    /// writes: the truncate destroys one copy of the committed state, so the
    /// other copy must already be durable. Memory's `flush` does nothing, so
    /// this ordering is invisible to the sweep and is checked on the
    /// call log instead.
    fn assert_flush_before_truncate(calls: &[(&'static str, Access)]) {
        let (mut snapshot_dirty, mut log_dirty) = (false, false);
        for (index, (file, access)) in calls.iter().enumerate() {
            match (*file, *access) {
                ("snapshot", Access::Write(_)) => snapshot_dirty = true,
                ("log", Access::Write(_)) => log_dirty = true,
                ("snapshot", Access::Flush) => snapshot_dirty = false,
                ("log", Access::Flush) => log_dirty = false,
                ("snapshot", Access::Truncate(_)) => {
                    assert!(
                        !log_dirty,
                        "call {index}: snapshot truncated with unflushed log writes"
                    )
                }
                ("log", Access::Truncate(_)) => {
                    assert!(
                        !snapshot_dirty,
                        "call {index}: log truncated with unflushed snapshot writes"
                    )
                }
                _ => {}
            }
        }
    }

    /// For every I/O call `method` makes, and every way that call can fail
    /// (before, after, torn at each byte): the committed state survives a
    /// crash, a retry and a rollback. Sites come from a clean run's call
    /// log, so a step added to the algorithm is covered automatically.
    ///
    /// `save` and `compact` run twice: once from a clean log, once with an
    /// unconfirmed batch lying past `log_end`, which they must cut off.
    pub async fn sweep<S: Mount>(name: &str, method: Method) {
        let ghosts: &[bool] =
            if matches!(method, Method::Discard) { &[false] } else { &[false, true] };
        let mut number = 0;
        for &ghost in ghosts {
            number += 1;
            let (mut dry, _) = arrange::<S>(derive_identifier(name, number), ghost).await;
            dry.calls.borrow_mut().clear();
            invoke(method, &mut dry).unwrap();
            let calls = dry.calls.take();
            dry.close();
            assert_flush_before_truncate(&calls);

            for site in enumerate_sites(&calls) {
                for afterwards in [Afterwards::Crash, Afterwards::Retry, Afterwards::Discard] {
                    if matches!((method, afterwards), (Method::Discard, Afterwards::Discard)) {
                        continue;
                    }
                    number += 1;
                    verify::<S>(derive_identifier(name, number), method, site, afterwards, ghost)
                        .await;
                }
            }
        }
    }

    /// # scenario
    struct Model {
        current:   BTreeMap<u32, Vec<u8>>,
        committed: BTreeMap<u32, Vec<u8>>,
        unsaved:   BTreeSet<u32>,
        deleted:   BTreeSet<u32>,
        ghost:     Vec<(u32, Option<Vec<u8>>)>,
        dirty:     bool,
        next_id:   u32,
    }

    impl Model {
        fn reopen(
            mut committed: BTreeMap<u32, Vec<u8>>,
            ghost: Vec<(u32, Option<Vec<u8>>)>,
        ) -> Self {
            for (id, value) in ghost {
                match value {
                    Some(bytes) => committed.insert(id, bytes),
                    None => committed.remove(&id),
                };
            }
            Self {
                next_id: committed.keys().copied().max().unwrap_or(0),
                current: committed.clone(),
                committed,
                unsaved: BTreeSet::new(),
                deleted: BTreeSet::new(),
                ghost: Vec::new(),
                dirty: false,
            }
        }

        fn batch(&self) -> Vec<(u32, Option<Vec<u8>>)> {
            let sets = self.unsaved.iter().map(|id| (*id, Some(self.current[id].clone())));
            sets.chain(self.deleted.iter().map(|id| (*id, None))).collect()
        }

        fn sync(&mut self) {
            self.unsaved.clear();
            self.deleted.clear();
            self.dirty = false;
        }
    }

    pub async fn walk<S: Mount>(
        name: &str,
        seeds: u64,
        steps: usize,
        tear: impl AsyncFn(Identifier),
    ) {
        for seed in 0..seeds {
            let mut rng = Rng::new(seed);
            let identifier = Identifier {
                name:    Box::leak(format!("{name}_{seed}").into_boxed_str()),
                version: VERSION,
            };
            let mut store = store::open::<FaultInjector<S>>(identifier).await.unwrap();
            let mut model = Model::reopen(snapshot(&store), Vec::new());
            for step in 0..steps {
                let context = format!("seed {seed} step {step}");
                match rng.below(100) {
                    0..35 => {
                        let id = if rng.chance(85) {
                            rng.below(8) as u32
                        } else {
                            1000 + rng.below(50) as u32
                        };
                        let length = rng.below(24);
                        let bytes = rng.bytes(length);
                        store.set(id, bytes.clone());
                        model.current.insert(id, bytes);
                        model.unsaved.insert(id);
                        model.deleted.remove(&id);
                        model.dirty = true;
                    }
                    35..50 => {
                        let id = rng.below(8) as u32;
                        store.delete(id);
                        model.current.remove(&id);
                        model.unsaved.remove(&id);
                        model.deleted.insert(id);
                        model.dirty = true;
                    }
                    50..55 => {
                        model.next_id += 1;
                        assert_eq!(store.issue_id(), model.next_id, "{context}");
                    }
                    55..70 => {
                        if rng.chance(30) {
                            let flush = rng.chance(50);
                            if flush {
                                store.fail_flushes_of.set(Some("log"));
                            } else {
                                store.fail_writes_to.set(Some("log"));
                            }
                            let attempt = store.save();
                            store.fail_flushes_of.set(None);
                            store.fail_writes_to.set(None);
                            if !flush && !model.dirty {
                                attempt.unwrap();
                            } else {
                                assert!(attempt.is_err(), "{context}");
                            }
                            model.ghost = if flush { model.batch() } else { Vec::new() };
                            assert_eq!(snapshot(&store), model.current, "{context}");
                            if rng.chance(50) {
                                store.discard().unwrap();
                                model.current = model.committed.clone();
                                model.sync();
                                continue;
                            }
                        }
                        store.save().unwrap();
                        model.committed = model.current.clone();
                        for id in &model.unsaved {
                            model.next_id = model.next_id.max(*id);
                        }
                        model.ghost.clear();
                        model.sync();
                    }
                    70..78 => {
                        store.discard().unwrap();
                        model.current = model.committed.clone();
                        model.sync();
                    }
                    78..84 => {
                        if rng.chance(30) {
                            // The snapshot rewrite dies halfway. Nothing is lost:
                            // an empty committed state has nothing to write,
                            // so only then may the attempt succeed.
                            store.fail_writes_to.set(Some("snapshot"));
                            let attempt = store.compact();
                            store.fail_writes_to.set(None);
                            assert_eq!(attempt.is_err(), !model.committed.is_empty(), "{context}");
                            // Cut by the repair in front of the rewrite.
                            model.ghost.clear();
                            assert_eq!(snapshot(&store), model.current, "{context}");
                            if rng.chance(50) {
                                store.discard().unwrap();
                                model.current = model.committed.clone();
                                model.sync();
                            }
                        }
                        store.compact().unwrap();
                        model.ghost.clear();
                    }
                    _ => {
                        store.close();
                        if rng.chance(30) {
                            tear(identifier).await;
                        }
                        store = store::open::<FaultInjector<S>>(identifier).await.unwrap();
                        model = Model::reopen(model.committed, model.ghost);
                    }
                }
                assert_eq!(snapshot(&store), model.current, "{context}");
            }
            store.close();
        }
    }

    /// # recorded behavior
    pub async fn list_versions<S: Mount>(name: &'static str) {
        let identifiers = [
            Identifier { name, version: Version([255, 0, 0]) },
            Identifier { name, version: Version([0, 1, 0]) },
        ];
        store::open::<S>(identifiers[0]).await.unwrap().close();
        let held = store::open::<S>(identifiers[1]).await.unwrap();

        assert_eq!(S::versions(name).await.unwrap(), identifiers.map(|i| i.version));
        assert!(S::versions(&name[1..]).await.unwrap().is_empty());
        let names = S::names().await.unwrap();
        assert!(
            names
                .iter()
                .any(|file| Identifier::version_in(name, file) == Some(identifiers[1].version))
        );
        assert!(names.is_sorted());

        held.close();
    }

    /// `compact` has no delta path, so a snapshot nobody touched is still
    /// truncated and rewritten in full.
    pub async fn pin_compact_rewrite<S: Mount>(name: &'static str) {
        let identifier = derive_identifier(name, 0);
        let mut store = store::open::<FaultInjector<S>>(identifier).await.unwrap();

        // 1. ids 1..=100 compacted: the snapshot holds them, the log is empty.
        for _ in 1..=100 {
            let id = store.issue_id();
            store.set(id, id.to_le_bytes().to_vec());
        }
        store.save().unwrap();
        store.compact().unwrap();
        let (snapshot_entries, log) = separate(&store);
        assert_eq!(
            snapshot_entries.keys().copied().collect::<Vec<_>>(),
            (1..=100).collect::<Vec<_>>()
        );
        assert!(log.is_empty());
        assert_eq!(store.size(File::Log).unwrap(), 0);

        // 2. ids 101, 102 saved: only the log has them, nobody touched 1..=100.
        store.set(101, b"a".to_vec());
        store.set(102, b"b".to_vec());
        store.save().unwrap();
        let (snapshot_entries, log) = separate(&store);
        assert_eq!(snapshot_entries.len(), 100);
        assert_eq!(log.keys().copied().collect::<Vec<_>>(), [101, 102]);

        // 3. the next compact truncates the snapshot anyway and writes all 102 back.
        store.calls.borrow_mut().clear();
        store.compact().unwrap();
        let calls = store.calls.take();
        let truncates: Vec<_> = calls
            .iter()
            .filter_map(|call| match call.1 {
                Access::Truncate(size) => Some((call.0, size)),
                _ => None,
            })
            .collect();
        assert_eq!(truncates, [("snapshot", 0), ("log", 0)]);
        let snapshot_written: u32 = calls
            .iter()
            .filter_map(|call| match call.1 {
                Access::Write(length) if call.0 == "snapshot" => Some(length),
                _ => None,
            })
            .sum();
        assert_eq!(snapshot_written, store.size(File::Snapshot).unwrap());

        let (snapshot_entries, log) = separate(&store);
        assert_eq!(snapshot_entries.len(), 102);
        assert!(log.is_empty());
        store.close();

        let reopened = store::open::<S>(identifier).await.unwrap();
        assert_eq!(snapshot(&reopened).len(), 102);
        reopened.close();
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod memory_tests {
    use super::{cases::*, *};
    use crate::{Rng, block_on, event::store};

    fn handcraft_record(operation: u8, id: u32, data: &[u8]) -> Vec<u8> {
        let mut record = Vec::new();
        record.push(operation);
        record.extend_from_slice(&id.to_le_bytes());
        record.extend_from_slice(&(data.len() as u32).to_le_bytes());
        let checksum = fletcher32(&record).wrapping_add(fletcher32(data));
        record.extend_from_slice(data);
        record.extend_from_slice(&checksum.to_le_bytes());
        record
    }

    fn encode(records: &[LogRecord]) -> Vec<u8> {
        records.iter().flat_map(|record| record.to_bytes()).collect()
    }

    async fn tear_log(identifier: Identifier) {
        let disk = MemoryStore::open(identifier, true).await.unwrap();
        disk.log.0.borrow_mut().bytes.extend_from_slice(&sever_record());
    }

    /// # log record
    #[test]
    fn fletcher32_matches_known_checksums() {
        assert_eq!(fletcher32(&[]), 0);
        assert_eq!(fletcher32(b"abcdef"), 0x56502D2A);
        assert_eq!(fletcher32(b"abcde"), 0xF04FC729);
    }

    #[test]
    fn records_match_the_handcrafted_layout() {
        assert_eq!(
            LogRecord::set(42, b"hello".to_vec()).to_bytes(),
            handcraft_record(1, 42, b"hello")
        );
        assert_eq!(LogRecord::delete(7).to_bytes(), handcraft_record(2, 7, b""));
        assert_eq!(LogRecord::commit().to_bytes(), handcraft_record(3, 0, b""));
    }

    #[test]
    fn records_with_unassigned_operations_are_rejected() {
        for operation in [0u8, 4, 5, 0x80, 0xFF] {
            assert!(
                LogRecord::from_bytes(&handcraft_record(operation, 0, b"")).is_none(),
                "operation {operation}"
            );
            assert!(
                LogRecord::from_bytes(&handcraft_record(operation, 9, b"xyz")).is_none(),
                "operation {operation}"
            );
        }
        assert!(LogRecord::from_bytes(&[0u8; 13]).is_none());
    }

    #[test]
    fn records_with_oversized_lengths_are_rejected() {
        for length in [u32::MAX, u32::MAX - 12, u32::MAX - 13, 1 << 31] {
            for operation in [1u8, 2] {
                let mut record = vec![operation, 0, 0, 0, 0];
                record.extend_from_slice(&length.to_le_bytes());
                record.extend_from_slice(&[0; 4]);
                assert!(
                    LogRecord::from_bytes(&record).is_none(),
                    "operation {operation} length {length}"
                );
            }
        }
    }

    /// # replay
    #[test]
    fn replay_keeps_every_batch_before_the_first_damage() {
        for seed in 0..300 {
            let mut rng = Rng::new(seed);
            let mut snapshot_records = fuzz_records(&mut rng);
            snapshot_records.push(LogRecord::commit());
            let batches: Vec<Vec<LogRecord>> = (0..rng.below(4))
                .map(|_| {
                    let mut batch = fuzz_records(&mut rng);
                    batch.push(LogRecord::commit());
                    batch
                })
                .collect();
            let snapshot_bytes = encode(&snapshot_records);
            let mut log = Vec::new();
            let mut ends = Vec::new();
            for batch in &batches {
                log.extend(encode(batch));
                ends.push(log.len());
            }
            let expect = |complete: usize| {
                let mut state = BTreeMap::new();
                replay(&mut state, &snapshot_records);
                batches[..complete].iter().for_each(|batch| replay(&mut state, batch));
                (state, if complete == 0 { 0 } else { ends[complete - 1] })
            };

            for cut in 0..=log.len() {
                let complete = ends.iter().filter(|&&end| end <= cut).count();
                assert_eq!(
                    build_memory(&snapshot_bytes, &log[..cut]),
                    expect(complete),
                    "seed {seed} cut {cut}"
                );
            }
            for _ in 0..8 {
                if log.is_empty() {
                    break;
                }
                let position = rng.below(log.len());
                let mut corrupt = log.clone();
                corrupt[position] ^= 1 + rng.below(255) as u8;
                let intact = ends.iter().take_while(|&&end| end <= position).count();
                assert_eq!(
                    build_memory(&snapshot_bytes, &corrupt),
                    expect(intact),
                    "seed {seed} flip at {position}"
                );
            }
        }
    }

    /// # open
    #[test]
    fn open_creates_a_missing_store_only_when_asked() {
        let identifier = Identifier { name: "absent", version: Version([7, 0, 0]) };
        for _ in 0..2 {
            assert!(matches!(
                block_on(MemoryStore::open(identifier, false)),
                Err(FileStoreError::NotFound(_))
            ));
        }
        assert!(block_on(MemoryStore::open(identifier, true)).is_ok());
        assert!(block_on(MemoryStore::open(identifier, false)).is_ok());
    }

    #[test]
    fn versions_of_a_store_do_not_share_data() {
        let first = Identifier { name: "versions", version: Version([1, 0, 0]) };
        let second = Identifier { name: "versions", version: Version([0, 1, 0]) };
        assert_eq!(second.file("snap"), "versions.000100.snap");
        assert_eq!(first.file("log"), "versions.000001.log");

        let mut store = block_on(store::open::<MemoryStore>(first)).unwrap();
        store.set(1, b"v1".to_vec());
        store.save().unwrap();
        assert!(block_on(store::open::<MemoryStore>(second)).unwrap().get(1).is_none());
        assert_eq!(block_on(store::open::<MemoryStore>(first)).unwrap().get(1), Some(&b"v1"[..]));
    }

    /// # new / pending diff
    #[test]
    fn a_reopened_store_replays_the_pending_diff_exactly() {
        for seed in 0..500 {
            let mut rng = Rng::new(seed);
            let disk = MemoryHandles::new();
            let mut store = MemoryStore::new(disk.clone()).unwrap();
            for _ in 0..rng.below(4) {
                apply(&mut store, &fuzz_records(&mut rng));
                if rng.chance(60) {
                    store.save().unwrap();
                }
            }
            let mut reopened = MemoryStore::new(disk).unwrap();
            reopened.replay(store.pending());
            assert_eq!(snapshot(&reopened), snapshot(&store), "seed {seed}");
            assert_eq!(reopened.pending(), store.pending(), "seed {seed}");
            let issued = reopened.issue_id();
            assert!(store.pending().iter().all(|(id, _)| *id < issued), "seed {seed}");
        }
    }

    /// # i/o helpers and the single-writer premise
    #[test]
    fn short_reads_and_writes_are_looped_to_completion() {
        block_on(cases::trickle_io::<MemoryStore>("short_io"));
    }

    #[test]
    fn stalled_io_fails_as_unknown_instead_of_looping() {
        block_on(cases::stall_io::<MemoryStore>("stalled_io"));
    }

    #[test]
    fn every_method_refuses_a_shrunken_log() {
        block_on(cases::shrink_log::<MemoryStore>("shrunken_log"));
    }

    /// # save
    #[test]
    fn save_survives_a_fault_at_every_step() {
        block_on(cases::sweep::<MemoryStore>("save_sweep", Method::Save));
    }

    /// # discard
    #[test]
    fn discard_survives_a_fault_at_every_step() {
        block_on(cases::sweep::<MemoryStore>("discard_sweep", Method::Discard));
    }

    /// # compact
    #[test]
    fn compact_survives_a_fault_at_every_step() {
        block_on(cases::sweep::<MemoryStore>("compact_sweep", Method::Compact));
    }

    /// # scenario
    #[test]
    fn a_random_walk_with_faults_matches_the_model() {
        block_on(cases::walk::<MemoryStore>("model", 300, 80, tear_log));
    }

    /// # recorded behavior
    #[test]
    fn compact_rewrites_an_untouched_snapshot_in_full() {
        block_on(cases::pin_compact_rewrite::<MemoryStore>("untouched"));
    }

    /// # names
    #[test]
    fn the_versions_of_a_store_are_listed_while_one_is_open() {
        block_on(cases::list_versions::<MemoryStore>("versions"));
    }

    #[test]
    fn a_file_name_gives_the_version_only_for_its_own_store() {
        let version = Version([12, 0, 0]);
        assert_eq!(Identifier::version_in("calendar", "calendar.00000c.snap"), Some(version));
        assert_eq!(Identifier::version_in("calendar", "calendar.00000c.log"), Some(version));
        assert_eq!(Identifier::version_in("calendar", "calendar_2.00000c.snap"), None);
        assert_eq!(Identifier::version_in("calendar", "calendar.snap"), None);
        assert_eq!(Identifier::version_in("calendar", "calendar"), None);
        assert_eq!(Identifier::version_in("calendar", "investigators.00000c.snap"), None);
        assert_eq!(Identifier::version_in("calendar", "calendar.0.5.snap"), None);
        assert_eq!(Identifier::version_in("calendar", "calendar.0000c.snap"), None);
        assert_eq!(Identifier::version_in("calendar", "calendar.000000c.snap"), None);
        let identifier = Identifier { name: "calendar", version };
        assert_eq!(
            Identifier::version_in(identifier.name, &identifier.file("snap")),
            Some(identifier.version)
        );
    }
}

#[cfg(all(test, target_arch = "wasm32", feature = "file_store"))]
mod opfs_tests {
    //! Runs against real OPFS inside a dedicated worker agent
    //! (`run_in_dedicated_worker` — the environment
    //! `FileSystemSyncAccessHandle` requires).
    use wasm_bindgen_test::*;

    use super::{cases::*, *};
    use crate::{VERSION, event::store};

    wasm_bindgen_test_configure!(run_in_dedicated_worker);

    /// Append raw torn bytes (half a record header) to an OPFS file — exactly
    /// the artifact a crash mid-save leaves behind. The store must be closed
    /// first: the SyncAccessHandle lock is exclusive.
    async fn tear_log(identifier: Identifier) {
        let worker: WorkerGlobalScope = js_sys::global().dyn_into().unwrap();
        let root = JsFuture::from(worker.navigator().storage().get_directory()).await.unwrap();
        let dir = root.unchecked_ref::<FileSystemDirectoryHandle>();
        let handle = open(dir, &identifier.file("log"), &FileSystemGetFileOptions::new(), false)
            .await
            .unwrap();
        let size = handle.get_size().unwrap() as u32;
        handle.write_with_u8_array_and_options(&sever_record(), &options_at(size)).unwrap();
        handle.flush().unwrap();
        handle.close();
    }

    /// # open
    #[wasm_bindgen_test]
    async fn open_creates_a_missing_store_only_when_asked() {
        let identifier = Identifier { name: "opfs_never_created", version: Version([9, 0, 0]) };
        assert!(matches!(
            OpfsStore::open(identifier, false).await,
            Err(FileStoreError::NotFound(_))
        ));
    }

    /// # i/o helpers and the single-writer premise
    #[wasm_bindgen_test]
    async fn short_reads_and_writes_are_looped_to_completion() {
        cases::trickle_io::<OpfsStore>("opfs_short_io").await;
    }

    #[wasm_bindgen_test]
    async fn stalled_io_fails_as_unknown_instead_of_looping() {
        cases::stall_io::<OpfsStore>("opfs_stalled_io").await;
    }

    #[wasm_bindgen_test]
    async fn every_method_refuses_a_shrunken_log() {
        cases::shrink_log::<OpfsStore>("opfs_shrunken_log").await;
    }

    /// # save
    #[wasm_bindgen_test]
    async fn save_survives_a_fault_at_every_step() {
        cases::sweep::<OpfsStore>("opfs_save_sweep", Method::Save).await;
    }

    /// # discard
    #[wasm_bindgen_test]
    async fn discard_survives_a_fault_at_every_step() {
        cases::sweep::<OpfsStore>("opfs_discard_sweep", Method::Discard).await;
    }

    /// # compact
    #[wasm_bindgen_test]
    async fn compact_survives_a_fault_at_every_step() {
        cases::sweep::<OpfsStore>("opfs_compact_sweep", Method::Compact).await;
    }

    /// # close
    #[wasm_bindgen_test]
    async fn a_reopened_store_inherits_the_pending_diff_of_a_closed_one() {
        let identifier = Identifier { name: "opfs_lost", version: VERSION };
        let kept = format!("kept {}", js_sys::Date::now());
        let mut store = store::open::<OpfsStore>(identifier).await.unwrap();
        store.set(1, kept.clone().into_bytes());
        let diff = store.pending();

        assert!(OpfsStore::open(identifier, true).await.is_err());
        store.close();
        assert!(matches!(store.save(), Err(FileStoreError::InvalidState(_))));

        let mut reopened = store::open::<OpfsStore>(identifier).await.unwrap();
        reopened.replay(diff);
        reopened.save().unwrap();
        reopened.close();

        let again = store::open::<OpfsStore>(identifier).await.unwrap();
        assert_eq!(again.get(1), Some(kept.as_bytes()));
        again.close();
    }

    /// # scenario
    #[wasm_bindgen_test]
    async fn a_random_walk_with_faults_matches_the_model() {
        cases::walk::<OpfsStore>("opfs_model", 6, 40, tear_log).await;
    }

    /// # recorded behavior
    #[wasm_bindgen_test]
    async fn compact_rewrites_an_untouched_snapshot_in_full() {
        cases::pin_compact_rewrite::<OpfsStore>("opfs_untouched").await;
    }

    /// # names
    #[wasm_bindgen_test]
    async fn the_versions_of_a_store_are_listed_while_one_is_open() {
        cases::list_versions::<OpfsStore>("opfs_versions").await;
    }
}

#[cfg(all(test, unix))]
mod fs_tests {
    use super::{cases::*, *};
    use crate::{VERSION, block_on, event::store};

    struct Root(PathBuf);

    impl Root {
        fn new(name: &str) -> Self {
            let path = env::temp_dir().join(format!("app_store_{}_{name}", process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            ROOT.with(|root| *root.borrow_mut() = Some(path.clone()));
            Self(path)
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    async fn tear_log(identifier: Identifier) {
        let path =
            locate(ROOT.with(|root| root.borrow().clone()).unwrap().as_path(), identifier, "log")
                .unwrap();
        let file = OpenOptions::new().append(true).open(path).unwrap();
        let size = file.metadata().unwrap().len();
        file.write_at(&sever_record(), size).unwrap();
        file.sync_data().unwrap();
    }

    #[test]
    fn open_creates_a_missing_store_only_when_asked() {
        let root = Root::new("missing");
        let identifier = Identifier { name: "never_created", version: Version([9, 0, 0]) };
        assert!(matches!(
            FsStore::open(&root.0, identifier, false),
            Err(FileStoreError::NotFound(_))
        ));
        assert!(FsStore::open(&root.0, identifier, true).is_ok());
        assert!(FsStore::open(&root.0, identifier, false).is_ok());
        assert!(root.0.join("never_created.000009.snap").is_file());
        assert!(root.0.join("never_created.000009.log").is_file());
    }

    #[test]
    fn open_accepts_nested_names_and_rejects_invalid_ones() {
        let root = Root::new("names");
        let nested = Identifier { name: "user/42/calendar", version: Version([1, 0, 0]) };
        let mut store = block_on(store::open::<FsStore>(nested)).unwrap();
        store.set(1, b"n".to_vec());
        store.save().unwrap();
        assert!(root.0.join("user/42/calendar.000001.log").is_file());
        assert_eq!(block_on(store::open::<FsStore>(nested)).unwrap().get(1), Some(&b"n"[..]));

        for name in ["", "/etc", "a/../b", "./a", "a//b", "a b", "a.b", "日本"] {
            let identifier = Identifier { name, version: Version([1, 0, 0]) };
            assert!(
                matches!(
                    FsStore::open(&root.0, identifier, true),
                    Err(FileStoreError::InvalidName(_))
                ),
                "{name:?}"
            );
        }
    }

    #[test]
    fn the_versions_of_a_nested_name_are_those_of_its_own_directory() {
        let _root = Root::new("nested_versions");
        let versions =
            |name| ROOT.with(|root| FsStore::versions(root.borrow().as_ref().unwrap(), name));
        assert_eq!(versions("user/42/calendar"), Ok(vec![]));
        for (name, version) in [
            ("user/42/calendar", Version([3, 1, 0])),
            ("user/42/calendar", Version([1, 1, 0])),
            ("user/43/calendar", Version([2, 1, 0])),
            ("user/42/calendar_2", Version([4, 1, 0])),
        ] {
            block_on(store::open::<FsStore>(Identifier { name, version })).unwrap();
        }
        assert_eq!(versions("user/42/calendar"), Ok(vec![Version([1, 1, 0]), Version([3, 1, 0])]));
    }

    #[test]
    fn a_reopened_store_replays_the_log_and_cuts_a_torn_tail() {
        let _root = Root::new("reopen");
        let identifier = Identifier { name: "tenant", version: VERSION };
        let mut store = block_on(store::open::<FsStore>(identifier)).unwrap();
        let first = store.issue_id();
        store.set(first, b"payload".to_vec());
        store.save().unwrap();
        store.compact().unwrap();
        store.set(first + 1, b"second".to_vec());
        store.save().unwrap();
        store.close();
        drop(store);

        block_on(tear_log(identifier));
        let mut reopened = block_on(store::open::<FsStore>(identifier)).unwrap();
        assert_eq!(reopened.get(first), Some(&b"payload"[..]));
        assert_eq!(reopened.get(first + 1), Some(&b"second"[..]));
        let torn = reopened.size(File::Log).unwrap();
        reopened.set(first + 2, b"third".to_vec());
        reopened.save().unwrap();
        let batch = [LogRecord::set(first + 2, b"third".to_vec()), LogRecord::commit()];
        let record = batch.iter().map(|record| record.to_bytes().len() as u32).sum::<u32>();
        assert_eq!(reopened.size(File::Log).unwrap(), torn - sever_record().len() as u32 + record);
        drop(reopened);

        let again = block_on(store::open::<FsStore>(identifier)).unwrap();
        assert_eq!(snapshot(&again).len(), 3);
    }

    #[test]
    fn short_reads_and_writes_are_looped_to_completion() {
        let _root = Root::new("short_io");
        block_on(cases::trickle_io::<FsStore>("fs_short_io"));
    }

    #[test]
    fn stalled_io_fails_as_unknown_instead_of_looping() {
        let _root = Root::new("stalled_io");
        block_on(cases::stall_io::<FsStore>("fs_stalled_io"));
    }

    #[test]
    fn every_method_refuses_a_shrunken_log() {
        let _root = Root::new("shrunken_log");
        block_on(cases::shrink_log::<FsStore>("fs_shrunken_log"));
    }

    #[test]
    fn save_survives_a_fault_at_every_step() {
        let _root = Root::new("save_sweep");
        block_on(cases::sweep::<FsStore>("fs_save_sweep", Method::Save));
    }

    #[test]
    fn discard_survives_a_fault_at_every_step() {
        let _root = Root::new("discard_sweep");
        block_on(cases::sweep::<FsStore>("fs_discard_sweep", Method::Discard));
    }

    #[test]
    fn compact_survives_a_fault_at_every_step() {
        let _root = Root::new("compact_sweep");
        block_on(cases::sweep::<FsStore>("fs_compact_sweep", Method::Compact));
    }

    #[test]
    fn a_random_walk_with_faults_matches_the_model() {
        let _root = Root::new("model");
        block_on(cases::walk::<FsStore>("fs_model", 6, 40, tear_log));
    }

    #[test]
    fn compact_rewrites_an_untouched_snapshot_in_full() {
        let _root = Root::new("untouched");
        block_on(cases::pin_compact_rewrite::<FsStore>("fs_untouched"));
    }

    /// # names
    #[test]
    fn the_versions_of_a_store_are_listed_while_one_is_open() {
        let _root = Root::new("versions");
        block_on(cases::list_versions::<FsStore>("fs_versions"));
    }
}
