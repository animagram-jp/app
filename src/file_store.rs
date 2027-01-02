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
use alloc::{collections::BTreeMap, format, rc::Rc, string::String, vec, vec::Vec};
use core::{
    cell::{Cell, RefCell},
    clone::Clone,
    cmp::PartialEq,
    fmt::{self, Display, Formatter},
    option::Option::{self, None, Some},
    primitive::{u8, u32},
    result::Result::{self, Ok},
    slice::Iter,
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
pub(crate) struct LogRecord {
    operation: Operation,
    id:        u32,
    data:      Vec<u8>,
}

impl LogRecord {
    pub(crate) fn set(id: u32, data: Vec<u8>) -> Self {
        Self { operation: Operation::Set, id, data }
    }
    fn delete(id: u32) -> Self {
        Self { operation: Operation::Delete, id, data: Vec::new() }
    }
    pub(crate) fn commit() -> Self {
        Self { operation: Operation::Commit, id: 0, data: Vec::new() }
    }

    /// Serialize, trailing checksum included.
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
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
    /// A name `FilePath::new` rejects, or `TypeError` on getFileHandle.
    InvalidName(String),
    /// Unrecognized `DOMException` name or unclassifiable value (debug string kept).
    Unknown(String),
    /// `ErrorKind::NotFound` on the unix host.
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
pub struct Identifier {
    pub name:    &'static str,
    pub version: Version,
}

impl Identifier {
    /// ```
    /// # use app::{Version, file_store::Identifier};
    /// let identifier = Identifier { name: "versions", version: Version([0, 1, 0]) };
    /// assert_eq!(identifier.file("snap"), "versions.000100.snap");
    /// ```
    pub fn file(&self, extension: &str) -> String {
        format!("{}.{}.{}", self.name, stringify(&self.version), extension)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum File {
    Snapshot,
    Log,
}

impl File {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Snapshot => "snap",
            Self::Log => "log",
        }
    }
}

/// The longest path [`FilePath::join`] produces, in bytes.
///
/// ```
/// # use app::{Version, file_store::{File, FilePath, NAME_LENGTH_MAX, PATH_LENGTH_MAX}};
/// let longest = "a".repeat(NAME_LENGTH_MAX);
/// let path = FilePath::new(&longest, Version([1, 0, 0]), File::Snapshot).unwrap();
/// assert_eq!(path.join('.').len(), PATH_LENGTH_MAX);
/// assert_eq!(FilePath::split('.', &path.join('.')), Some(path));
/// ```
pub const PATH_LENGTH_MAX: usize = 128;
/// The longest name of a [`FilePath`], in bytes: [`PATH_LENGTH_MAX`] less
/// the two `.`, the hexadecimal version and the longest extension.
pub const NAME_LENGTH_MAX: usize = {
    let (snapshot, log) = (File::Snapshot.extension().len(), File::Log.extension().len());
    let extension = if snapshot > log { snapshot } else { log };
    PATH_LENGTH_MAX - ".".len() - size_of::<Version>() * 2 - ".".len() - extension
};

/// The path of one file of a store: a name of `/`-separated segments, a
/// version and a [`File`]. `Output` writes `join('/')` and `Input` reads
/// `split('/')`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilePath {
    name:    [u8; NAME_LENGTH_MAX],
    version: Version,
    file:    File,
}

impl FilePath {
    /// Validates `name`: at most [`NAME_LENGTH_MAX`] bytes, and every
    /// `/`-separated segment is non-empty ASCII alphanumerics, `_` or `-`.
    /// Anything else is `InvalidName`.
    ///
    /// ```
    /// # use app::{Version, file_store::{File, FilePath}, parse, stringify};
    /// let path = FilePath::new("user/42/calendar", Version([1, 0, 0]), File::Log).unwrap();
    /// assert_eq!(stringify(&path), "user/42/calendar.000001.log");
    /// assert_eq!(parse::<FilePath>(b"user/42/calendar.000001.log"), Some(path));
    /// ```
    pub fn new(name: &str, version: Version, file: File) -> Result<Self, FileStoreError> {
        let valid = name.len() <= NAME_LENGTH_MAX
            && name.split('/').all(|segment| {
                !segment.is_empty()
                    && segment
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
            });
        if !valid {
            return Err(FileStoreError::InvalidName(format!("store name: {name}")));
        }
        let mut bytes = [0; NAME_LENGTH_MAX];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        Ok(Self { name: bytes, version, file })
    }

    fn name(&self) -> &str {
        let length = self.name.iter().position(|byte| *byte == 0).unwrap_or(NAME_LENGTH_MAX);
        str::from_utf8(&self.name[..length]).unwrap_or_default()
    }

    /// Joins the segments of the name with `separator` and appends
    /// `.<version>.<snap|log>`.
    ///
    /// ```
    /// # use app::{Version, file_store::{File, FilePath}};
    /// let path = FilePath::new("user/42/calendar", Version([1, 0, 0]), File::Log).unwrap();
    /// assert_eq!(path.join('.'), "user.42.calendar.000001.log");
    /// assert_eq!(FilePath::split('.', "user.42.calendar.000001.log"), Some(path));
    /// ```
    pub fn join(&self, separator: char) -> String {
        let mut path: String = self
            .name()
            .chars()
            .map(|character| if character == '/' { separator } else { character })
            .collect();
        path.push('.');
        path.push_str(&stringify(&self.version));
        path.push('.');
        path.push_str(self.file.extension());
        path
    }

    /// The inverse of [`FilePath::join`]; `None` when `path` is not a path
    /// `join(separator)` produces.
    pub fn split(separator: char, path: &str) -> Option<Self> {
        let (rest, extension) = path.rsplit_once('.')?;
        let (name, version) = rest.rsplit_once('.')?;
        let file = [File::Snapshot, File::Log].into_iter().find(|f| f.extension() == extension)?;
        let name: String = name
            .chars()
            .map(|character| match character {
                character if character == separator => '/',
                '/' => '.',
                character => character,
            })
            .collect();
        Self::new(&name, parse(version.as_bytes())?, file).ok()
    }

    /// The versions among `paths` that share this path's name and [`File`],
    /// ascending and without duplicates.
    ///
    /// ```
    /// # use app::{Version, file_store::{File, FilePath}};
    /// let path = FilePath::new("calendar", Version([12, 0, 0]), File::Snapshot).unwrap();
    /// let names = [
    ///     "calendar.000100.snap",
    ///     "calendar.00000c.snap",
    ///     "calendar.00000c.log",
    ///     "investigators.00000c.snap",
    /// ];
    /// assert_eq!(
    ///     path.versions(names.iter().filter_map(|name| FilePath::split('.', name))),
    ///     [Version([12, 0, 0]), Version([0, 1, 0])]
    /// );
    /// ```
    pub fn versions(&self, paths: impl Iterator<Item = Self>) -> Vec<Version> {
        let mut versions: Vec<Version> = paths
            .filter(|path| path.name == self.name && path.file == self.file)
            .map(|path| path.version)
            .collect();
        versions.sort();
        versions.dedup();
        versions
    }
}

impl Output for FilePath {
    fn encode(&self, output: &mut Vec<u8>) {
        output.extend_from_slice(self.join('/').as_bytes());
    }
}

impl Input<'_> for FilePath {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        let path = Self::split('/', str::from_utf8(input).ok()?)?;
        *input = &[];
        Some(path)
    }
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

impl Index {
    pub(crate) const fn new() -> Self {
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

#[cfg(test)]
impl Index {
    pub fn log_end(&self) -> usize {
        self.log_end as usize
    }

    pub fn count_pending(&self) -> usize {
        self.unsaved.len() + self.deleted.len()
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

pub trait FileStore: Sized {
    type Handle;

    fn from_handles(handles: (Self::Handle, Self::Handle)) -> Self;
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
    fn new(handles: (Self::Handle, Self::Handle)) -> Result<Self, FileStoreError> {
        let mut store = Self::from_handles(handles);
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
    /// (see [`FileStore::new`]).
    ///
    /// ```
    /// # use app::file_store::{FileStore, MemoryFile, MemoryStore};
    /// # let mut store = MemoryStore::new((MemoryFile::new(), MemoryFile::new()))?;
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
    /// # use app::file_store::{FileStore, MemoryFile, MemoryStore};
    /// # let mut store = MemoryStore::new((MemoryFile::new(), MemoryFile::new()))?;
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
    /// # use app::file_store::{FileStore, MemoryFile, MemoryStore};
    /// # let store = MemoryStore::new((MemoryFile::new(), MemoryFile::new()))?;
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
    /// # use app::file_store::{FileStore, MemoryFile, MemoryStore};
    /// # let mut store = MemoryStore::new((MemoryFile::new(), MemoryFile::new()))?;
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
    /// # use app::file_store::{FileStore, MemoryFile, MemoryStore};
    /// # let mut store = MemoryStore::new((MemoryFile::new(), MemoryFile::new()))?;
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
    /// # use app::file_store::{FileStore, MemoryFile, MemoryStore};
    /// # let mut store = MemoryStore::new((MemoryFile::new(), MemoryFile::new()))?;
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
    /// re-issue accepted in [`FileStore::new`].)
    ///
    /// ```
    /// # use app::file_store::{FileStore, MemoryFile, MemoryStore};
    /// # let mut store = MemoryStore::new((MemoryFile::new(), MemoryFile::new()))?;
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

pub type Opened<S> = Result<(<S as FileStore>::Handle, <S as FileStore>::Handle), FileStoreError>;

struct MemoryFileState {
    bytes: Vec<u8>,
}

pub struct MemoryFile(Rc<RefCell<MemoryFileState>>, Cell<bool>);

impl MemoryFile {
    pub fn new() -> Self {
        Self(Rc::new(RefCell::new(MemoryFileState { bytes: Vec::new() })), Cell::new(false))
    }
}

impl Clone for MemoryFile {
    fn clone(&self) -> Self {
        Self(self.0.clone(), Cell::new(false))
    }
}

#[cfg(test)]
impl MemoryFile {
    pub fn size(&self) -> usize {
        self.0.borrow().bytes.len()
    }

    pub fn cut(&self, size: usize) {
        self.0.borrow_mut().bytes.truncate(size);
    }
}

#[cfg(test)]
pub fn duplicate((snapshot, log): &(MemoryFile, MemoryFile)) -> (MemoryFile, MemoryFile) {
    let copy = |file: &MemoryFile| {
        let state = MemoryFileState { bytes: file.0.borrow().bytes.clone() };
        MemoryFile(Rc::new(RefCell::new(state)), Cell::new(false))
    };
    (copy(snapshot), copy(log))
}

/// The files of `MemoryStore`, keyed by `FilePath::join('.')`. Stores opened
/// from one root, or from a clone of it, share the same bytes.
///
/// ```
/// # use app::{VERSION, file_store::{FileStore, MemoryRoot, MemoryStore}};
/// let root_path = MemoryRoot::new();
/// let open = |root_path: &MemoryRoot| {
///     MemoryStore::handles(root_path, "tenant", VERSION).1.and_then(MemoryStore::new).unwrap()
/// };
/// let mut store = open(&root_path);
/// store.set(1, b"a".to_vec());
/// store.save().unwrap();
/// assert_eq!(open(&root_path.clone()).get(1), Some(&b"a"[..]));
/// assert_eq!(open(&MemoryRoot::new()).get(1), None);
/// ```
#[derive(Clone)]
pub struct MemoryRoot(Rc<RefCell<BTreeMap<String, MemoryFile>>>);

impl MemoryRoot {
    pub fn new() -> Self {
        Self(Rc::new(RefCell::new(BTreeMap::new())))
    }

    pub fn open(&self, path: &FilePath) -> MemoryFile {
        self.0.borrow_mut().entry(path.join('.')).or_insert_with(MemoryFile::new).clone()
    }

    pub fn list(&self, path: &FilePath) -> Vec<Version> {
        path.versions(self.0.borrow().keys().filter_map(|key| FilePath::split('.', key)))
    }
}

pub struct MemoryStore {
    snapshot: MemoryFile,
    log:      MemoryFile,
    index:    Index,
}

impl MemoryStore {
    /// Opens the snapshot and the log of `name`, creating them when absent, at
    /// the greatest existing version with the major and minor of `version`, or
    /// at `version` itself when there is none. Returns that version with the
    /// handles.
    ///
    /// ```
    /// # use app::{Version, file_store::{File, FilePath, MemoryRoot, MemoryStore}};
    /// let root_path = MemoryRoot::new();
    /// for patch in [3, 5] {
    ///     root_path.open(&FilePath::new("tenant", Version([patch, 1, 0]), File::Snapshot).unwrap());
    /// }
    /// assert_eq!(MemoryStore::handles(&root_path, "tenant", Version([0, 1, 0])).0, Version([5, 1, 0]));
    /// assert_eq!(MemoryStore::handles(&root_path, "tenant", Version([0, 2, 0])).0, Version([0, 2, 0]));
    /// ```
    pub fn handles(
        root_path: &MemoryRoot,
        name: &str,
        version: Version,
    ) -> (Version, Opened<Self>) {
        let found = match FilePath::new(name, version, File::Snapshot) {
            Ok(path) => version.find(&root_path.list(&path)),
            Err(error) => return (version, Err(error)),
        };
        let opened = FilePath::new(name, found, File::Snapshot).and_then(|snapshot| {
            Ok((root_path.open(&snapshot), root_path.open(&FilePath::new(name, found, File::Log)?)))
        });
        (found, opened)
    }

    fn handle(&self, file: File) -> &MemoryFile {
        match file {
            File::Snapshot => &self.snapshot,
            File::Log => &self.log,
        }
    }

    fn ensure_open(&self, file: File) -> Result<(), FileStoreError> {
        if self.handle(file).1.get() {
            return Err(FileStoreError::InvalidState(String::from("closed")));
        }
        Ok(())
    }
}

impl FileStore for MemoryStore {
    type Handle = MemoryFile;

    fn from_handles((snapshot, log): (MemoryFile, MemoryFile)) -> Self {
        Self { snapshot, log, index: Index::new() }
    }

    fn index(&self) -> &Index {
        &self.index
    }

    fn index_mut(&mut self) -> &mut Index {
        &mut self.index
    }

    fn size(&self, file: File) -> Result<u32, FileStoreError> {
        self.ensure_open(file)?;
        Ok(self.handle(file).0.borrow().bytes.len() as u32)
    }

    fn read_at(&self, file: File, buffer: &mut [u8], at: u32) -> Result<usize, FileStoreError> {
        self.ensure_open(file)?;
        let state = self.handle(file).0.borrow();
        let start = (at as usize).min(state.bytes.len());
        let count = buffer.len().min(state.bytes.len() - start);
        buffer[..count].copy_from_slice(&state.bytes[start..start + count]);
        Ok(count)
    }

    fn write_at(&self, file: File, data: &[u8], at: u32) -> Result<usize, FileStoreError> {
        self.ensure_open(file)?;
        let mut state = self.handle(file).0.borrow_mut();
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
        self.handle(file).0.borrow_mut().bytes.resize(size as usize, 0);
        Ok(())
    }

    fn close(&self) {
        self.snapshot.1.set(true);
        self.log.1.set(true);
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
    use crate::{Rng, VERSION};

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

    async fn build<S: FileStore>(
        open: &impl AsyncFn(Identifier) -> Opened<S>,
        identifier: Identifier,
    ) -> Result<S, FileStoreError> {
        open(identifier).await.and_then(S::new)
    }

    impl<S: FileStore> FileStore for FaultInjector<S> {
        type Handle = S::Handle;

        fn from_handles(handles: (S::Handle, S::Handle)) -> Self {
            Self {
                inner:           S::from_handles(handles),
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
    pub async fn trickle_io<S: FileStore>(
        open: &impl AsyncFn(Identifier) -> Opened<S>,
        name: &str,
    ) {
        let identifier = derive_identifier(name, 0);
        let (mut store, layout) = arrange::<S>(open, identifier, false).await;
        store.chunk.set(Some(3));
        store.save().unwrap();
        store.compact().unwrap();
        store.discard().unwrap();
        assert_eq!(snapshot(&store), layout.current);
        store.chunk.set(None);
        store.close();

        let reopened = build::<S>(open, identifier).await.unwrap();
        assert_eq!(snapshot(&reopened), layout.current);
        reopened.close();
    }

    /// A read or write that reports no progress ends in `Unknown`, never in
    /// a loop, and leaves RAM and the pending diff alone.
    pub async fn stall_io<S: FileStore>(open: &impl AsyncFn(Identifier) -> Opened<S>, name: &str) {
        let identifier = derive_identifier(name, 0);
        let (mut store, layout) = arrange::<S>(open, identifier, false).await;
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

        let reopened = build::<S>(open, identifier).await.unwrap();
        assert_eq!(snapshot(&reopened), layout.current);
        reopened.close();
    }

    /// A log shorter than `log_end` means someone else wrote to it. Every
    /// method reports that and none of them repairs it by extending the file
    /// (which would zero-fill) or by writing anything else.
    pub async fn shrink_log<S: FileStore>(
        open: &impl AsyncFn(Identifier) -> Opened<S>,
        name: &str,
    ) {
        let (mut store, layout) = arrange::<S>(open, derive_identifier(name, 0), false).await;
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

    async fn arrange<S: FileStore>(
        open: &impl AsyncFn(Identifier) -> Opened<S>,
        identifier: Identifier,
        ghost: bool,
    ) -> (FaultInjector<S>, Layout) {
        let mut store = build::<FaultInjector<S>>(open, identifier).await.unwrap();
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

    async fn verify<S: FileStore>(
        open: &impl AsyncFn(Identifier) -> Opened<S>,
        identifier: Identifier,
        method: Method,
        site: (usize, Hit),
        afterwards: Afterwards,
        ghost: bool,
    ) {
        let context = format!("{method:?} (ghost {ghost}) fault {site:?} then {afterwards:?}");
        let (mut store, layout) = arrange::<S>(open, identifier, ghost).await;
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

        let reopened = build::<S>(open, identifier).await.unwrap();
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
    pub async fn sweep<S: FileStore>(
        open: &impl AsyncFn(Identifier) -> Opened<S>,
        name: &str,
        method: Method,
    ) {
        let ghosts: &[bool] =
            if matches!(method, Method::Discard) { &[false] } else { &[false, true] };
        let mut number = 0;
        for &ghost in ghosts {
            number += 1;
            let (mut dry, _) = arrange::<S>(open, derive_identifier(name, number), ghost).await;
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
                    verify::<S>(
                        open,
                        derive_identifier(name, number),
                        method,
                        site,
                        afterwards,
                        ghost,
                    )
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

    pub async fn walk<S: FileStore>(
        open: &impl AsyncFn(Identifier) -> Opened<S>,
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
            let mut store = build::<FaultInjector<S>>(open, identifier).await.unwrap();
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
                        store = build::<FaultInjector<S>>(open, identifier).await.unwrap();
                        model = Model::reopen(model.committed, model.ghost);
                    }
                }
                assert_eq!(snapshot(&store), model.current, "{context}");
            }
            store.close();
        }
    }

    /// # recorded behavior
    pub async fn list_versions<S: FileStore>(
        open: &impl AsyncFn(Identifier) -> Opened<S>,
        versions: &impl AsyncFn(Identifier) -> Result<Vec<Version>, FileStoreError>,
        name: &'static str,
    ) {
        let identifiers = [
            Identifier { name, version: Version([255, 0, 0]) },
            Identifier { name, version: Version([0, 1, 0]) },
        ];
        build::<S>(open, identifiers[0]).await.unwrap().close();
        let held = build::<S>(open, identifiers[1]).await.unwrap();

        assert_eq!(versions(identifiers[0]).await.unwrap(), identifiers.map(|i| i.version));
        let other = Identifier { name: &name[1..], version: VERSION };
        assert!(versions(other).await.unwrap().is_empty());

        held.close();
    }

    pub async fn find_version<S: FileStore>(
        open: &impl AsyncFn(Identifier) -> Opened<S>,
        handles: &impl AsyncFn(&'static str, Version) -> (Version, Opened<S>),
        name: &'static str,
    ) {
        let identifiers = [[3, 1, 0], [5, 1, 0], [4, 2, 0]]
            .map(|version| Identifier { name, version: Version(version) });
        for identifier in identifiers {
            build::<S>(open, identifier).await.unwrap().close();
        }
        let find = async |name, version| {
            let (found, opened) = handles(name, version).await;
            opened.and_then(S::new).unwrap().close();
            found
        };

        assert_eq!(find(name, Version([9, 1, 0])).await, identifiers[1].version);
        assert_eq!(find(name, Version([0, 1, 0])).await, identifiers[1].version);
        assert_eq!(find(name, Version([4, 2, 0])).await, identifiers[2].version);
        assert_eq!(find(name, Version([4, 3, 0])).await, Version([4, 3, 0]));
        assert_eq!(find(name, Version([5, 1, 1])).await, Version([5, 1, 1]));
        assert_eq!(find(&name[1..], identifiers[0].version).await, identifiers[0].version);
    }

    /// `compact` has no delta path, so a snapshot nobody touched is still
    /// truncated and rewritten in full.
    pub async fn pin_compact_rewrite<S: FileStore>(
        open: &impl AsyncFn(Identifier) -> Opened<S>,
        name: &'static str,
    ) {
        let identifier = derive_identifier(name, 0);
        let mut store = build::<FaultInjector<S>>(open, identifier).await.unwrap();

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

        let reopened = build::<S>(open, identifier).await.unwrap();
        assert_eq!(snapshot(&reopened).len(), 102);
        reopened.close();
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod memory_tests {
    use super::{cases::*, *};
    use crate::{Rng, block_on};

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

    fn open(root_path: &MemoryRoot) -> impl AsyncFn(Identifier) -> Opened<MemoryStore> {
        async move |identifier: Identifier| {
            Ok((
                root_path.open(&FilePath::new(
                    identifier.name,
                    identifier.version,
                    File::Snapshot,
                )?),
                root_path.open(&FilePath::new(identifier.name, identifier.version, File::Log)?),
            ))
        }
    }

    async fn tear_log(root_path: &MemoryRoot, identifier: Identifier) {
        let log =
            root_path.open(&FilePath::new(identifier.name, identifier.version, File::Log).unwrap());
        log.0.borrow_mut().bytes.extend_from_slice(&sever_record());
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

    #[test]
    fn versions_of_a_store_do_not_share_data() {
        let root_path = MemoryRoot::new();
        let first = Identifier { name: "versions", version: Version([1, 0, 0]) };
        let second = Identifier { name: "versions", version: Version([0, 1, 0]) };
        let mut store = MemoryStore::handles(&root_path, first.name, first.version)
            .1
            .and_then(MemoryStore::new)
            .unwrap();
        store.set(1, b"v1".to_vec());
        store.save().unwrap();
        assert!(
            MemoryStore::handles(&root_path, second.name, second.version)
                .1
                .and_then(MemoryStore::new)
                .unwrap()
                .get(1)
                .is_none()
        );
        assert_eq!(
            MemoryStore::handles(&root_path, first.name, first.version)
                .1
                .and_then(MemoryStore::new)
                .unwrap()
                .get(1),
            Some(&b"v1"[..])
        );
    }

    /// # new / pending diff
    #[test]
    fn a_reopened_store_replays_the_pending_diff_exactly() {
        for seed in 0..500 {
            let mut rng = Rng::new(seed);
            let disk = (MemoryFile::new(), MemoryFile::new());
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
        block_on(cases::trickle_io::<MemoryStore>(&open(&MemoryRoot::new()), "short_io"));
    }

    #[test]
    fn stalled_io_fails_as_unknown_instead_of_looping() {
        block_on(cases::stall_io::<MemoryStore>(&open(&MemoryRoot::new()), "stalled_io"));
    }

    #[test]
    fn every_method_refuses_a_shrunken_log() {
        block_on(cases::shrink_log::<MemoryStore>(&open(&MemoryRoot::new()), "shrunken_log"));
    }

    /// # save
    #[test]
    fn save_survives_a_fault_at_every_step() {
        block_on(cases::sweep::<MemoryStore>(
            &open(&MemoryRoot::new()),
            "save_sweep",
            Method::Save,
        ));
    }

    /// # discard
    #[test]
    fn discard_survives_a_fault_at_every_step() {
        block_on(cases::sweep::<MemoryStore>(
            &open(&MemoryRoot::new()),
            "discard_sweep",
            Method::Discard,
        ));
    }

    /// # compact
    #[test]
    fn compact_survives_a_fault_at_every_step() {
        block_on(cases::sweep::<MemoryStore>(
            &open(&MemoryRoot::new()),
            "compact_sweep",
            Method::Compact,
        ));
    }

    /// # scenario
    #[test]
    fn a_random_walk_with_faults_matches_the_model() {
        let root_path = MemoryRoot::new();
        let tear = async |identifier| tear_log(&root_path, identifier).await;
        block_on(cases::walk::<MemoryStore>(&open(&root_path), "model", 300, 80, tear));
    }

    /// # recorded behavior
    #[test]
    fn compact_rewrites_an_untouched_snapshot_in_full() {
        block_on(cases::pin_compact_rewrite::<MemoryStore>(&open(&MemoryRoot::new()), "untouched"));
    }

    /// # names
    #[test]
    fn the_versions_of_a_store_are_listed_while_one_is_open() {
        let root_path = MemoryRoot::new();
        let versions = async |identifier: Identifier| {
            FilePath::new(identifier.name, identifier.version, File::Snapshot)
                .map(|path| root_path.list(&path))
        };
        block_on(cases::list_versions::<MemoryStore>(&open(&root_path), &versions, "versions"));
    }

    #[test]
    fn a_store_is_found_by_the_major_and_minor_of_its_version() {
        let root_path = MemoryRoot::new();
        let handles = async |name, version| MemoryStore::handles(&root_path, name, version);
        block_on(cases::find_version::<MemoryStore>(&open(&root_path), &handles, "found"));
    }

    #[test]
    fn a_file_name_gives_the_version_only_for_its_own_store() {
        let version = Version([12, 0, 0]);
        let identifier = Identifier { name: "calendar", version };
        let path = FilePath::new(identifier.name, identifier.version, File::Snapshot).unwrap();
        let list = |names: &[&str]| {
            path.versions(names.iter().filter_map(|name| FilePath::split('.', name)))
        };
        assert_eq!(path.join('.'), "calendar.00000c.snap");
        assert_eq!(list(&["calendar.00000c.snap"]), [version]);
        assert!(list(&["calendar.00000c.log"]).is_empty());
        assert!(list(&["calendar_2.00000c.snap"]).is_empty());
        assert!(list(&["calendar.snap"]).is_empty());
        assert!(list(&["calendar"]).is_empty());
        assert!(list(&["investigators.00000c.snap"]).is_empty());
        assert!(list(&["calendar.0.5.snap"]).is_empty());
        assert!(list(&["calendar.0000c.snap"]).is_empty());
        assert!(list(&["calendar.000000c.snap"]).is_empty());
        assert!(list(&["calendar.00000c.mem"]).is_empty());
    }

    #[test]
    fn a_path_rejects_an_invalid_name() {
        assert_eq!(FilePath::split('.', "user/42.calendar.000001.log"), None);
        let longest = "a".repeat(NAME_LENGTH_MAX);
        for name in [
            "",
            "/a",
            "a/",
            "a//b",
            ".",
            "..",
            "a/../b",
            "./a",
            "a.b",
            "a b",
            "日本",
            &(longest + "a"),
        ] {
            assert!(matches!(
                FilePath::new(name, Version([1, 0, 0]), File::Log),
                Err(FileStoreError::InvalidName(_))
            ));
        }
    }
}
