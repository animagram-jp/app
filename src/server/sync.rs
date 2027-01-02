#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
use alloc::collections::BTreeMap;
use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
use core::result::Result::{self, Err, Ok};
use core::{
    fmt::{self, Display, Formatter},
    mem::size_of,
    option::Option::{self, None, Some},
    primitive::{bool, u8, u16, u32, u64, usize},
};

use arbitrary_int::u1;

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
use crate::file_store::FileStore;
use crate::{
    Input, Output, WireError,
    bit::{self, Field, Zero},
    event::BODY_SIZE_MAX,
    file_store::FileStoreError,
    object::Identifier,
};

bit::field! {
    pub Deleted(u1),
}

bit::composite! {
    pub struct Flags { Deleted }
}

impl Flags {
    pub fn tombstone() -> Self {
        let mut flags = Self::ZERO;
        flags.set(Deleted(u1::new(1)));
        flags
    }

    pub fn is_deleted(&self) -> bool {
        self.get::<Deleted>() != Deleted::ZERO
    }
}

impl Input<'_> for Flags {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        let bytes = Input::decode(input)?;
        let flags = Self::from_le_bytes(bytes);
        (flags.0 == bytes).then_some(flags)
    }
}

pub const RECORD_SIZE_MIN: usize = bit::bytes(<Identifier as Field>::BITS) + 8 + Flags::BYTES + 2;
pub const OUTCOME_SIZE_MIN: usize =
    size_of::<u8>() + size_of::<u64>() + Flags::BYTES + size_of::<u16>();
pub const PULL_SIZE_MAX: usize =
    BODY_SIZE_MAX - 2 * size_of::<u64>() - size_of::<u8>() - size_of::<u16>();
pub const PUSH_SIZE_MAX: usize = BODY_SIZE_MAX - size_of::<u64>() - size_of::<u16>();
pub const OUTCOMES_SIZE_MAX: usize = BODY_SIZE_MAX - 2 * size_of::<u64>() - size_of::<u16>();
pub const CIPHERTEXT_SIZE_MAX: usize = PULL_SIZE_MAX - RECORD_SIZE_MIN;

const _: () = assert!(RECORD_SIZE_MIN + CIPHERTEXT_SIZE_MAX <= PUSH_SIZE_MAX);
const _: () = assert!(OUTCOME_SIZE_MIN + CIPHERTEXT_SIZE_MAX <= OUTCOMES_SIZE_MAX);

#[derive(Debug, PartialEq)]
pub enum SyncError {
    Store(String),
    Record(u32),
    Ciphertext(usize),
    Random(getrandom::Error),
}

impl Display for SyncError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl WireError for SyncError {
    fn identifiers(&self, path: &mut Vec<u16>) {
        match self {
            SyncError::Store(_) => path.push(2),
            SyncError::Record(_) => path.push(3),
            SyncError::Ciphertext(_) => path.push(4),
            SyncError::Random(_) => path.push(5),
        }
    }

    fn detail(&self) -> String {
        match self {
            SyncError::Store(message) => message.clone(),
            SyncError::Record(id) => format!("sync record {id}"),
            SyncError::Random(error) => error.to_string(),
            other => other.to_string(),
        }
    }
}

impl From<FileStoreError> for SyncError {
    fn from(error: FileStoreError) -> Self {
        SyncError::Store(error.detail())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub identifier: Identifier,
    pub version:    u64,
    pub flags:      Flags,
    pub ciphertext: Vec<u8>,
}

impl Record {
    pub fn is_deleted(&self) -> bool {
        self.flags.is_deleted()
    }

    pub fn size(&self) -> usize {
        RECORD_SIZE_MIN + self.ciphertext.len()
    }
}

impl Output for Record {
    fn encode(&self, output: &mut Vec<u8>) {
        self.version.encode(output);
        self.flags.encode(output);
        self.identifier.encode(output);
        self.ciphertext.encode(output);
    }
}

impl Input<'_> for Record {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self {
            version:    Input::decode(input)?,
            flags:      Input::decode(input)?,
            identifier: Input::decode(input)?,
            ciphertext: Input::decode(input)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub identifier: Identifier,
    pub base:       u64,
    pub flags:      Flags,
    pub ciphertext: Vec<u8>,
}

impl Entry {
    pub fn size(&self) -> usize {
        RECORD_SIZE_MIN + self.ciphertext.len()
    }
}

impl Output for Entry {
    fn encode(&self, output: &mut Vec<u8>) {
        self.identifier.encode(output);
        self.base.encode(output);
        self.flags.encode(output);
        self.ciphertext.encode(output);
    }
}

impl Input<'_> for Entry {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self {
            identifier: Input::decode(input)?,
            base:       Input::decode(input)?,
            flags:      Input::decode(input)?,
            ciphertext: Input::decode(input)?,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Accepted = 1,
    Conflict,
}

crate::wire_enum!(u8: Status);

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Accepted(u64),
    Conflict(Record),
}

impl Outcome {
    pub fn size(&self) -> usize {
        match self {
            Self::Accepted(_) => OUTCOME_SIZE_MIN,
            Self::Conflict(record) => OUTCOME_SIZE_MIN + record.ciphertext.len(),
        }
    }
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
fn check_entry(entry: &Entry) -> Result<(), SyncError> {
    if entry.ciphertext.len() > CIPHERTEXT_SIZE_MAX {
        return Err(SyncError::Ciphertext(entry.ciphertext.len()));
    }
    Ok(())
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub struct Collection<S: FileStore> {
    store:         S,
    by_identifier: BTreeMap<Identifier, u32>,
    by_version:    BTreeMap<u64, u32>,
    epoch:         u64,
    head:          u64,
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
impl<S: FileStore> Collection<S> {
    pub fn new(store: S) -> Result<Self, SyncError> {
        let mut by_identifier = BTreeMap::new();
        let mut by_version = BTreeMap::new();
        let mut head = 0;
        for (id, bytes) in store.range(0, u32::MAX) {
            let record = Record::from_bytes(bytes).map_err(|_| SyncError::Record(id))?;
            if record.version == 0
                || by_identifier.insert(record.identifier, id).is_some()
                || by_version.insert(record.version, id).is_some()
            {
                return Err(SyncError::Record(id));
            }
            head = head.max(record.version);
        }
        let mut epoch = [0; 8];
        getrandom::fill(&mut epoch).map_err(SyncError::Random)?;
        let epoch = u64::from_le_bytes(epoch).max(1);
        Ok(Self { store, by_identifier, by_version, epoch, head })
    }

    pub fn answer_pull(&self, epoch: u64, since: u64, budget: usize) -> Vec<u8> {
        let since = if epoch == self.epoch { since } else { 0 };
        let (records, more) = self.pull(since, budget);
        encode_pull(self.epoch, self.head, &records, more)
    }

    pub fn answer_push(&mut self, epoch: u64, entries: &[Entry]) -> Result<Vec<u8>, SyncError> {
        let mut outcomes = Vec::new();
        if epoch == self.epoch {
            outcomes = self.push(entries)?;
            self.save()?;
        }
        Ok(encode_push(self.epoch, self.head, &outcomes))
    }

    pub fn head(&self) -> u64 {
        self.head
    }

    pub fn get(&self, identifier: &Identifier) -> Option<Record> {
        self.store.decode(*self.by_identifier.get(identifier)?)
    }

    pub fn pull(&self, since: u64, budget: usize) -> (Vec<Record>, bool) {
        let mut records = Vec::new();
        let mut used = 0usize;
        let mut newer = self.by_version.range(since.saturating_add(1)..);
        for (_, id) in newer.by_ref() {
            let Some(record): Option<Record> = self.store.decode(*id) else { continue };
            if !records.is_empty() && used + record.size() > budget {
                return (records, true);
            }
            used += record.size();
            records.push(record);
        }
        (records, false)
    }

    pub fn push(&mut self, entries: &[Entry]) -> Result<Vec<Outcome>, SyncError> {
        for entry in entries {
            check_entry(entry)?;
        }
        let mut outcomes = Vec::with_capacity(entries.len());
        let mut size = 0;
        for entry in entries {
            let current = self.get(&entry.identifier);
            let previous = current.as_ref().map_or(0, |record| record.version);
            let outcome = if previous == entry.base {
                Outcome::Accepted(self.head + 1)
            } else {
                Outcome::Conflict(current.unwrap_or(Record {
                    identifier: entry.identifier,
                    version:    0,
                    flags:      Flags::tombstone(),
                    ciphertext: Vec::new(),
                }))
            };
            size += outcome.size();
            if size > OUTCOMES_SIZE_MAX {
                break;
            }
            if let Outcome::Accepted(version) = outcome {
                let record = Record {
                    identifier: entry.identifier,
                    version,
                    flags: entry.flags,
                    ciphertext: if entry.flags.is_deleted() {
                        Vec::new()
                    } else {
                        entry.ciphertext.clone()
                    },
                };
                let id = match self.by_identifier.get(&entry.identifier) {
                    Some(id) => *id,
                    None => self.store.issue_id(),
                };
                self.by_version.remove(&previous);
                self.store.encode(id, &record);
                self.by_identifier.insert(entry.identifier, id);
                self.by_version.insert(version, id);
                self.head = version;
            }
            outcomes.push(outcome);
        }
        Ok(outcomes)
    }

    pub fn save(&mut self) -> Result<(), SyncError> {
        Ok(self.store.save()?)
    }

    pub fn compact(&mut self) -> Result<(), SyncError> {
        Ok(self.store.compact()?)
    }
}

pub fn encode_pull(epoch: u64, head: u64, records: &[Record], more: bool) -> Vec<u8> {
    let mut output = Vec::new();
    epoch.encode(&mut output);
    head.encode(&mut output);
    (more as u8).encode(&mut output);
    (records.len() as u16).encode(&mut output);
    for record in records {
        record.identifier.encode(&mut output);
        record.version.encode(&mut output);
        record.flags.encode(&mut output);
        record.ciphertext.encode(&mut output);
    }
    output
}

pub fn encode_push(epoch: u64, head: u64, outcomes: &[Outcome]) -> Vec<u8> {
    let mut output = Vec::new();
    epoch.encode(&mut output);
    head.encode(&mut output);
    (outcomes.len() as u16).encode(&mut output);
    for outcome in outcomes {
        match outcome {
            Outcome::Accepted(version) => {
                Status::Accepted.encode(&mut output);
                version.encode(&mut output);
                Flags::ZERO.encode(&mut output);
                [0u8; 0][..].encode(&mut output);
            }
            Outcome::Conflict(record) => {
                Status::Conflict.encode(&mut output);
                record.version.encode(&mut output);
                record.flags.encode(&mut output);
                record.ciphertext.encode(&mut output);
            }
        }
    }
    output
}

pub fn decode_pull(input: &mut &[u8]) -> Option<(u64, u64, Vec<Record>, bool)> {
    let epoch = Input::decode(input)?;
    let head = Input::decode(input)?;
    let more = u8::decode(input)? != 0;
    let count = u16::decode(input)?;
    let records = (0..count)
        .map(|_| {
            Some(Record {
                identifier: Input::decode(input)?,
                version:    Input::decode(input)?,
                flags:      Input::decode(input)?,
                ciphertext: Input::decode(input)?,
            })
        })
        .collect::<Option<Vec<Record>>>()?;
    Some((epoch, head, records, more))
}

pub fn decode_push(
    input: &mut &[u8],
    epoch: u64,
    entries: &[Entry],
) -> Option<(u64, u64, Vec<Outcome>)> {
    let answered: u64 = Input::decode(input)?;
    let head = Input::decode(input)?;
    let count = usize::from(u16::decode(input)?);
    if count > entries.len() || (count == 0 && !entries.is_empty() && answered == epoch) {
        return None;
    }
    let outcomes = entries
        .iter()
        .take(count)
        .map(|entry| {
            let status = u8::decode(input)?;
            let record = Record {
                identifier: entry.identifier,
                version:    Input::decode(input)?,
                flags:      Input::decode(input)?,
                ciphertext: Input::decode(input)?,
            };
            if status == Status::Accepted as u8 {
                Some(Outcome::Accepted(record.version))
            } else if status == Status::Conflict as u8 {
                Some(Outcome::Conflict(record))
            } else {
                None
            }
        })
        .collect::<Option<Vec<Outcome>>>()?;
    Some((answered, head, outcomes))
}

#[cfg(test)]
mod tests {
    use core::result::Result::{Err, Ok};

    use super::*;
    use crate::FrameError;

    pub(super) fn identifier(number: u8) -> Identifier {
        let mut identifier = Identifier::ZERO;
        identifier.0.fill(number);
        identifier
    }

    #[test]
    fn a_record_round_trips_through_the_wire() {
        let record = Record {
            identifier: identifier(3),
            version:    9,
            flags:      Flags::tombstone(),
            ciphertext: b"abc".to_vec(),
        };
        let bytes = record.to_bytes();
        assert_eq!(Record::from_bytes(&bytes), Ok(record.clone()));
        assert_eq!(record.size(), bytes.len());
        let mut longer = bytes.clone();
        longer.push(1);
        assert_eq!(Record::from_bytes(&longer), Err(FrameError::Decode));
        assert_eq!(Record::from_bytes(&bytes[..5]), Err(FrameError::Decode));
    }

    #[test]
    fn pull_and_push_responses_encode_in_wire_order() {
        let records = [Record {
            identifier: identifier(1),
            version:    2,
            flags:      Flags::ZERO,
            ciphertext: b"x".to_vec(),
        }];
        let bytes = encode_pull(6, 7, &records, true);
        let mut rest = &bytes[..];
        assert_eq!(u64::decode(&mut rest), Some(6));
        assert_eq!(u64::decode(&mut rest), Some(7));
        assert_eq!(u8::decode(&mut rest), Some(1));
        assert_eq!(u16::decode(&mut rest), Some(1));
        assert_eq!(Identifier::decode(&mut rest), Some(identifier(1)));
        assert_eq!(u64::decode(&mut rest), Some(2));
        assert_eq!(u8::decode(&mut rest), Some(0));
        assert_eq!(<&[u8]>::decode(&mut rest), Some(&b"x"[..]));
        assert!(rest.is_empty());

        let conflict = Record {
            identifier: identifier(1),
            version:    5,
            flags:      Flags::ZERO,
            ciphertext: b"srv".to_vec(),
        };
        let bytes = encode_push(6, 5, &[Outcome::Accepted(4), Outcome::Conflict(conflict)]);
        let mut rest = &bytes[..];
        assert_eq!(u64::decode(&mut rest), Some(6));
        assert_eq!(u64::decode(&mut rest), Some(5));
        assert_eq!(u16::decode(&mut rest), Some(2));
        assert_eq!(
            (
                u8::decode(&mut rest),
                u64::decode(&mut rest),
                u8::decode(&mut rest),
                <&[u8]>::decode(&mut rest)
            ),
            (Some(Status::Accepted as u8), Some(4), Some(0), Some(&b""[..]))
        );
        assert_eq!(
            (
                u8::decode(&mut rest),
                u64::decode(&mut rest),
                u8::decode(&mut rest),
                <&[u8]>::decode(&mut rest)
            ),
            (Some(Status::Conflict as u8), Some(5), Some(0), Some(&b"srv"[..]))
        );
        assert!(rest.is_empty());
    }
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
mod collection_tests {
    use alloc::{boxed::Box, vec};

    use super::{tests::identifier, *};
    use crate::{
        Rng, VERSION,
        file_store::{self, MemoryRoot, MemoryStore},
    };

    type State = BTreeMap<Identifier, (u64, bool, Vec<u8>)>;

    fn entry(number: u8, base: u64, ciphertext: &[u8]) -> Entry {
        Entry {
            identifier: identifier(number),
            base,
            flags: Flags::ZERO,
            ciphertext: ciphertext.to_vec(),
        }
    }

    fn tombstone(number: u8, base: u64) -> Entry {
        Entry {
            identifier: identifier(number),
            base,
            flags: Flags::tombstone(),
            ciphertext: b"ignored".to_vec(),
        }
    }

    #[test]
    fn push_assigns_versions_and_reports_conflicts() {
        let root_path = MemoryRoot::new();
        let mut collection = Collection::new(
            MemoryStore::handles(&root_path, "user/1/push", VERSION)
                .1
                .and_then(MemoryStore::new)
                .unwrap(),
        )
        .unwrap();
        let outcomes = collection
            .push(&[entry(1, 0, b"a1"), entry(2, 0, b"b1"), entry(1, 0, b"a2"), entry(3, 5, b"c1")])
            .unwrap();
        assert_eq!(outcomes[0], Outcome::Accepted(1));
        assert_eq!(outcomes[1], Outcome::Accepted(2));
        assert_eq!(
            outcomes[2],
            Outcome::Conflict(Record {
                identifier: identifier(1),
                version:    1,
                flags:      Flags::ZERO,
                ciphertext: b"a1".to_vec(),
            })
        );
        assert_eq!(
            outcomes[3],
            Outcome::Conflict(Record {
                identifier: identifier(3),
                version:    0,
                flags:      Flags::tombstone(),
                ciphertext: Vec::new(),
            })
        );
        assert_eq!(collection.head(), 2);
        assert_eq!(collection.by_identifier.len(), 2);

        let outcomes = collection.push(&[entry(1, 1, b"a2"), tombstone(2, 2)]).unwrap();
        assert_eq!(outcomes, [Outcome::Accepted(3), Outcome::Accepted(4)]);
        let deleted = collection.get(&identifier(2)).unwrap();
        assert!(deleted.is_deleted());
        assert!(deleted.ciphertext.is_empty());
        assert_eq!(collection.get(&identifier(1)).unwrap().ciphertext, b"a2");
        assert_eq!(collection.push(&[entry(2, 4, b"b2")]).unwrap(), [Outcome::Accepted(5)]);
        assert!(!collection.get(&identifier(2)).unwrap().is_deleted());
    }

    #[test]
    fn push_rejects_an_oversized_ciphertext() {
        let root_path = MemoryRoot::new();
        let mut collection = Collection::new(
            MemoryStore::handles(&root_path, "user/1/limits", VERSION)
                .1
                .and_then(MemoryStore::new)
                .unwrap(),
        )
        .unwrap();
        let oversized = Entry {
            identifier: identifier(1),
            base:       0,
            flags:      Flags::ZERO,
            ciphertext: alloc::vec![0; CIPHERTEXT_SIZE_MAX + 1],
        };
        assert_eq!(
            collection.push(&[oversized]),
            Err(SyncError::Ciphertext(CIPHERTEXT_SIZE_MAX + 1))
        );
        assert!(collection.by_identifier.is_empty());
    }

    #[test]
    fn push_answers_the_leading_entries_up_to_the_size_limit() {
        let root_path = MemoryRoot::new();
        let mut collection = Collection::new(
            MemoryStore::handles(&root_path, "user/1/outcomes", VERSION)
                .1
                .and_then(MemoryStore::new)
                .unwrap(),
        )
        .unwrap();
        let held = alloc::vec![7; CIPHERTEXT_SIZE_MAX / 2];
        collection.push(&[entry(1, 0, &held), entry(2, 0, &held), entry(3, 0, &held)]).unwrap();

        let entries = [entry(1, 0, b"a"), entry(2, 0, b"b"), entry(3, 0, b"c"), entry(4, 0, b"d")];
        let outcomes = collection.push(&entries).unwrap();
        assert!(matches!(outcomes.as_slice(), [Outcome::Conflict(_), Outcome::Conflict(_)]));
        assert!(encode_push(collection.epoch, collection.head(), &outcomes).len() <= BODY_SIZE_MAX);
        assert_eq!(collection.head(), 3);
        assert_eq!(collection.get(&identifier(4)), None);

        let outcomes = collection.push(&entries[2..]).unwrap();
        assert!(matches!(outcomes.as_slice(), [Outcome::Conflict(_), Outcome::Accepted(4)]));
    }

    #[test]
    fn the_largest_record_is_within_the_size_limit_in_each_direction() {
        let root_path = MemoryRoot::new();
        let mut collection = Collection::new(
            MemoryStore::handles(&root_path, "user/1/largest", VERSION)
                .1
                .and_then(MemoryStore::new)
                .unwrap(),
        )
        .unwrap();
        let largest = entry(1, 0, &alloc::vec![7; CIPHERTEXT_SIZE_MAX]);
        assert!(core::slice::from_ref(&largest).to_bytes().len() <= BODY_SIZE_MAX);
        assert_eq!(
            collection.push(core::slice::from_ref(&largest)),
            Ok(alloc::vec![Outcome::Accepted(1)])
        );

        let (records, more) = collection.pull(0, PULL_SIZE_MAX);
        assert_eq!((records.len(), more), (1, false));
        assert_eq!(
            encode_pull(collection.epoch, collection.head(), &records, more).len(),
            BODY_SIZE_MAX
        );

        let outcomes = collection.push(&[largest]).unwrap();
        assert!(matches!(outcomes.as_slice(), [Outcome::Conflict(_)]));
        assert!(encode_push(collection.epoch, collection.head(), &outcomes).len() <= BODY_SIZE_MAX);
    }

    #[test]
    fn pull_returns_records_in_version_order_up_to_the_size_limit() {
        let root_path = MemoryRoot::new();
        let mut collection = Collection::new(
            MemoryStore::handles(&root_path, "user/1/pull", VERSION)
                .1
                .and_then(MemoryStore::new)
                .unwrap(),
        )
        .unwrap();
        collection.push(&[entry(1, 0, b"a"), entry(2, 0, b"b"), entry(3, 0, b"c")]).unwrap();
        collection.push(&[entry(1, 1, b"a2")]).unwrap();

        let (all, more) = collection.pull(0, usize::MAX);
        assert!(!more);
        assert_eq!(
            all.iter().map(|record| (record.identifier.0[0], record.version)).collect::<Vec<_>>(),
            [(2, 2), (3, 3), (1, 4)]
        );

        let (first, more) = collection.pull(0, 1);
        assert!(more);
        assert_eq!(first.len(), 1);
        let (second, more) = collection.pull(first[0].version, first[0].size() * 2 + 1);
        assert!(!more);
        assert_eq!(second.len(), 2);
        let (rest, more) = collection.pull(second[1].version, 1);
        assert!(!more);
        assert!(rest.is_empty());
        assert_eq!(collection.pull(4, usize::MAX).0.len(), 0);
    }

    #[test]
    fn a_request_of_another_epoch_is_answered_from_the_start_and_pushes_nothing() {
        let root_path = MemoryRoot::new();
        let open = || {
            Collection::new(
                MemoryStore::handles(&root_path, "user/1/epoch", VERSION)
                    .1
                    .and_then(MemoryStore::new)
                    .unwrap(),
            )
            .unwrap()
        };
        let mut collection = open();
        let entries = [entry(1, 0, b"a")];
        let epoch = collection.epoch;
        for stale in [0, epoch ^ 1] {
            let answer = collection.answer_push(stale, &entries).unwrap();
            assert_eq!(decode_push(&mut &answer[..], stale, &entries), Some((epoch, 0, vec![])));
        }
        let answer = collection.answer_push(epoch, &entries).unwrap();
        assert_eq!(
            decode_push(&mut &answer[..], epoch, &entries),
            Some((epoch, 1, vec![Outcome::Accepted(1)]))
        );
        let count = |collection: &Collection<MemoryStore>, epoch| {
            let answer = collection.answer_pull(epoch, 1, PULL_SIZE_MAX);
            decode_pull(&mut &answer[..]).unwrap().2.len()
        };
        assert_eq!(count(&collection, epoch), 0);
        let reopened = open();
        assert_ne!(reopened.epoch, epoch);
        assert_eq!(count(&reopened, epoch), 1);
    }

    #[test]
    fn a_reopened_collection_keeps_records_and_rejects_corrupt_ones() {
        let root_path = MemoryRoot::new();
        let store_identifier =
            file_store::Identifier { name: "user/1/reopen", version: VERSION };
        let mut collection = Collection::new(
            MemoryStore::handles(&root_path, store_identifier.name, store_identifier.version)
                .1
                .and_then(MemoryStore::new)
                .unwrap(),
        )
        .unwrap();
        collection.push(&[entry(1, 0, b"a"), entry(2, 0, b"b")]).unwrap();
        collection.push(&[entry(2, 2, b"b2")]).unwrap();
        collection.save().unwrap();

        let reopened = Collection::new(
            MemoryStore::handles(&root_path, store_identifier.name, store_identifier.version)
                .1
                .and_then(MemoryStore::new)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(reopened.head(), 3);
        assert_eq!(reopened.get(&identifier(2)).unwrap().version, 3);
        assert_eq!(reopened.pull(1, usize::MAX).0.len(), 1);

        let mut store =
            MemoryStore::handles(&root_path, store_identifier.name, store_identifier.version)
                .1
                .and_then(MemoryStore::new)
                .unwrap();
        store.set(9, alloc::vec![0]);
        store.save().unwrap();
        assert_eq!(
            Collection::new(
                MemoryStore::handles(&root_path, store_identifier.name, store_identifier.version)
                    .1
                    .and_then(MemoryStore::new)
                    .unwrap()
            )
            .err(),
            Some(SyncError::Record(9))
        );

        let mut store =
            MemoryStore::handles(&root_path, store_identifier.name, store_identifier.version)
                .1
                .and_then(MemoryStore::new)
                .unwrap();
        store.delete(9);
        store.set(
            10,
            Record {
                identifier: identifier(1),
                version:    3,
                flags:      Flags::ZERO,
                ciphertext: Vec::new(),
            }
            .to_bytes(),
        );
        store.save().unwrap();
        assert_eq!(
            Collection::new(
                MemoryStore::handles(&root_path, store_identifier.name, store_identifier.version)
                    .1
                    .and_then(MemoryStore::new)
                    .unwrap()
            )
            .err(),
            Some(SyncError::Record(10))
        );
    }

    #[test]
    fn two_devices_converge() {
        let root_path = MemoryRoot::new();
        for seed in 0..60 {
            let mut rng = Rng::new(seed);
            let store_identifier = file_store::Identifier {
                name:    Box::leak(format!("user/1/converge_{seed}").into_boxed_str()),
                version: VERSION,
            };
            let mut collection = Collection::new(
                MemoryStore::handles(&root_path, store_identifier.name, store_identifier.version)
                    .1
                    .and_then(MemoryStore::new)
                    .unwrap(),
            )
            .unwrap();
            let mut oracle: State = BTreeMap::new();
            let mut devices: [(u64, State); 2] = [(0, BTreeMap::new()), (0, BTreeMap::new())];
            for step in 0..120 {
                let context = format!("seed {seed} step {step}");
                let which = rng.below(2);
                if rng.chance(60) {
                    let identifier = identifier(rng.below(6) as u8);
                    let deleted = rng.chance(20);
                    let length = rng.below(8);
                    let ciphertext = rng.bytes(length);
                    let base =
                        devices[which].1.get(&identifier).map_or(0, |(version, _, _)| *version);
                    let entry = Entry {
                        identifier,
                        base,
                        flags: if deleted { Flags::tombstone() } else { Flags::ZERO },
                        ciphertext: ciphertext.clone(),
                    };
                    let outcome = collection.push(&[entry]).unwrap().remove(0);
                    let truth = oracle.get(&identifier).map_or(0, |(version, _, _)| *version);
                    if truth == base {
                        let Outcome::Accepted(version) = outcome else {
                            panic!("{context}: {outcome:?}")
                        };
                        assert_eq!(version, collection.head(), "{context}");
                        let stored = if deleted { Vec::new() } else { ciphertext };
                        oracle.insert(identifier, (version, deleted, stored.clone()));
                        devices[which].1.insert(identifier, (version, deleted, stored));
                    } else {
                        let Outcome::Conflict(current) = outcome else {
                            panic!("{context}: {outcome:?}")
                        };
                        let (version, deleted, stored) = &oracle[&identifier];
                        assert_eq!(
                            (current.version, current.is_deleted(), &current.ciphertext),
                            (*version, *deleted, stored),
                            "{context}"
                        );
                    }
                } else {
                    let since = devices[which].0;
                    let budget = if rng.chance(50) { usize::MAX } else { 1 + rng.below(80) };
                    let (records, more) = collection.pull(since, budget);
                    let mut last = since;
                    for record in &records {
                        assert!(record.version > last, "{context}");
                        last = record.version;
                        devices[which].1.insert(
                            record.identifier,
                            (record.version, record.is_deleted(), record.ciphertext.clone()),
                        );
                    }
                    devices[which].0 = last;
                    if !more {
                        assert_eq!(last, collection.head(), "{context}");
                        for (identifier, state) in &devices[which].1 {
                            assert_eq!(state, &oracle[identifier], "{context}");
                        }
                    }
                }
                if rng.chance(10) {
                    collection.save().unwrap();
                    collection = Collection::new(
                        MemoryStore::handles(
                            &root_path,
                            store_identifier.name,
                            store_identifier.version,
                        )
                        .1
                        .and_then(MemoryStore::new)
                        .unwrap(),
                    )
                    .unwrap();
                }
            }
        }
    }
}
