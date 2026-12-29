use alloc::{
    collections::{BTreeMap, BTreeSet},
    vec::Vec,
};
use core::{
    option::Option::{self, None, Some},
    primitive::{bool, u8, u32, u64},
    result::Result::{self, Ok},
};

use crate::{
    Input, Output,
    bit::Zero,
    file_store::{FileStore, FileStoreError},
    object::{Identifier, Merged, identify},
    parse,
    server::sync::{
        CIPHERTEXT_SIZE_MAX, Entry, Flags, Outcome, PUSH_SIZE_MAX, Record, decode_pull, decode_push,
    },
};
#[cfg(feature = "vault")]
use crate::{
    credential::Key,
    vault::{self, Root},
};

pub mod link;

const STATE: u8 = u8::MAX;
const CURSOR: u8 = STATE - 1;

/// ```
/// # use app::sync::is_state;
/// assert!(is_state(&[255]) && is_state(&[254]));
/// assert!(!is_state(&[253]) && !is_state(&[]));
/// ```
pub fn is_state(bytes: &[u8]) -> bool {
    bytes.first().is_some_and(|&kind| kind >= CURSOR)
}

pub trait Codec {
    fn seal(&mut self, identifier: &Identifier, content: &[u8]) -> Option<Vec<u8>>;
    fn open(&mut self, identifier: &Identifier, ciphertext: &[u8]) -> Option<Vec<u8>>;
    fn merge(
        &mut self,
        ancestor: Option<&[u8]>,
        local: Option<&[u8]>,
        remote: Option<&[u8]>,
    ) -> Option<Merged>;
}

#[cfg(feature = "vault")]
pub struct Cipher<E> {
    key:        Key,
    generation: u8,
    merge:      Merger<E>,
    now_in_ms:  u64,
}

#[cfg(feature = "vault")]
type Merger<E> =
    fn(Option<&[u8]>, Option<&[u8]>, Option<&[u8]>, now_in_ms: u64) -> Result<Merged, E>;

#[cfg(feature = "vault")]
impl<E> Cipher<E> {
    pub fn new(root: &Root, name: &str, merge: Merger<E>, now_in_ms: u64) -> Self {
        let key = vault::store_key(&root.key, name);
        Self { key, generation: root.generation, merge, now_in_ms }
    }
}

#[cfg(feature = "vault")]
impl<E> Codec for Cipher<E> {
    fn seal(&mut self, identifier: &Identifier, content: &[u8]) -> Option<Vec<u8>> {
        vault::encrypt_record(&self.key, self.generation, &identifier.0, content).ok()
    }

    fn open(&mut self, identifier: &Identifier, ciphertext: &[u8]) -> Option<Vec<u8>> {
        vault::decrypt_record(&self.key, &identifier.0, ciphertext).ok()
    }

    fn merge(
        &mut self,
        ancestor: Option<&[u8]>,
        local: Option<&[u8]>,
        remote: Option<&[u8]>,
    ) -> Option<Merged> {
        (self.merge)(ancestor, local, remote, self.now_in_ms).ok()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Pull { epoch: u64, since: u64 },
    Push { epoch: u64, entries: Vec<Entry> },
}

impl Request {
    pub fn body(&self) -> Vec<u8> {
        let mut output = Vec::new();
        match self {
            Self::Pull { epoch, since } => {
                epoch.encode(&mut output);
                since.encode(&mut output);
            }
            Self::Push { epoch, entries } => {
                epoch.encode(&mut output);
                entries.encode(&mut output);
            }
        }
        output
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Dispatch {
    Send(Request),
    Unsaved,
    Stranger(Identifier),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Unsettled,
    Blocked,
    Settled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    pub standing: Standing,
    pub changed:  bool,
}

impl Answer {
    const IGNORED: Self = Self { standing: Standing::Unsettled, changed: false };
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Cursor {
    user:  Identifier,
    epoch: u64,
    since: u64,
}

impl Output for Cursor {
    fn encode(&self, output: &mut Vec<u8>) {
        CURSOR.encode(output);
        self.user.encode(output);
        self.epoch.encode(output);
        self.since.encode(output);
    }
}

impl Input<'_> for Cursor {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        (u8::decode(input)? == CURSOR).then_some(())?;
        Some(Self {
            user:  Input::decode(input)?,
            epoch: Input::decode(input)?,
            since: Input::decode(input)?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
struct State {
    identifier: Identifier,
    base:       u64,
    held:       bool,
    ancestor:   Option<Vec<u8>>,
    sent:       Option<Option<Vec<u8>>>,
}

impl State {
    const fn new(identifier: Identifier) -> Self {
        Self { identifier, base: 0, held: false, ancestor: None, sent: None }
    }
}

impl Output for State {
    fn encode(&self, output: &mut Vec<u8>) {
        STATE.encode(output);
        self.identifier.encode(output);
        self.base.encode(output);
        u8::from(self.held).encode(output);
        self.ancestor.encode(output);
        self.sent.encode(output);
    }
}

impl Input<'_> for State {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        (u8::decode(input)? == STATE).then_some(())?;
        Some(Self {
            identifier: Input::decode(input)?,
            base:       Input::decode(input)?,
            held:       u8::decode(input)? != 0,
            ancestor:   Input::decode(input)?,
            sent:       Input::decode(input)?,
        })
    }
}

struct Shelf<'a, S: FileStore> {
    store:   &'a mut S,
    cursor:  Option<u32>,
    records: BTreeMap<Identifier, u32>,
    states:  BTreeMap<Identifier, u32>,
    changed: bool,
}

impl<'a, S: FileStore> Shelf<'a, S> {
    fn new(store: &'a mut S) -> Self {
        let (mut cursor, mut records, mut states) = (None, BTreeMap::new(), BTreeMap::new());
        for (id, bytes) in store.range(0, u32::MAX) {
            if bytes.first() == Some(&CURSOR) {
                cursor = Some(id);
            } else if let Some(identifier) = identify(bytes) {
                let index = if is_state(bytes) { &mut states } else { &mut records };
                index.insert(identifier, id);
            }
        }
        Self { store, cursor, records, states, changed: false }
    }

    fn cursor(&self) -> Option<Cursor> {
        self.store.decode(self.cursor?)
    }

    fn state(&self, identifier: &Identifier) -> State {
        self.states
            .get(identifier)
            .and_then(|id| self.store.decode(*id))
            .unwrap_or(State::new(*identifier))
    }

    fn content(&self, identifier: &Identifier) -> Option<&[u8]> {
        self.store.get(*self.records.get(identifier)?)
    }

    fn identifiers(&self) -> BTreeSet<Identifier> {
        self.records.keys().chain(self.states.keys()).copied().collect()
    }

    fn change(&self, state: &State) -> Option<Option<Vec<u8>>> {
        if state.held {
            return None;
        }
        let content = self.content(&state.identifier);
        match &state.sent {
            Some(sent) => Some(sent.clone()),
            None if content == state.ancestor.as_deref() => None,
            None => Some(content.map(<[u8]>::to_vec)),
        }
    }

    fn set(&mut self, id: Option<u32>, bytes: Vec<u8>) -> u32 {
        let id = id.unwrap_or_else(|| self.store.issue_id());
        if self.store.get(id) != Some(&bytes) {
            self.store.set(id, bytes);
        }
        id
    }

    fn write_cursor(&mut self, cursor: Cursor) {
        self.cursor = Some(self.set(self.cursor, cursor.to_bytes()));
    }

    fn write_content(&mut self, identifier: &Identifier, content: Option<Vec<u8>>) {
        let id = self.records.get(identifier).copied();
        match (id, content) {
            (_, Some(bytes)) => {
                self.changed |= self.content(identifier) != Some(&bytes);
                let id = self.set(id, bytes);
                self.records.insert(*identifier, id);
            }
            (Some(id), None) => {
                self.changed = true;
                self.store.delete(id);
                self.records.remove(identifier);
            }
            (None, None) => {}
        }
    }

    fn write_state(&mut self, state: &State) {
        let identifier = state.identifier;
        let id = self.states.get(&identifier).copied();
        if state.ancestor.is_some()
            || state.sent.is_some()
            || state.held
            || self.records.contains_key(&identifier)
        {
            let id = self.set(id, state.to_bytes());
            self.states.insert(identifier, id);
        } else if let Some(id) = id {
            self.store.delete(id);
            self.states.remove(&identifier);
        }
    }

    fn save(&mut self) -> Result<(), FileStoreError> {
        if self.store.is_saved() {
            return Ok(());
        }
        self.store.save().inspect_err(|_| {
            let _ = self.store.discard();
        })
    }

    fn meet(
        &mut self,
        mut state: State,
        version: u64,
        remote: Option<Option<Vec<u8>>>,
        codec: &mut impl Codec,
    ) {
        let Some(remote) = remote else {
            state.held = true;
            self.write_state(&state);
            return;
        };
        let mut conflicts = Vec::new();
        let mut resolve = |ancestor: Option<&[u8]>, local: Option<&[u8]>, remote: Option<&[u8]>| {
            if local == remote || local == ancestor {
                return Some(remote.map(<[u8]>::to_vec));
            }
            if remote == ancestor {
                return Some(local.map(<[u8]>::to_vec));
            }
            let merged = codec.merge(ancestor, local, remote)?;
            conflicts.extend(merged.conflict);
            Some(merged.record)
        };
        let local = self.content(&state.identifier);
        let sent = state.sent.as_ref().map_or(local, |sent| sent.as_deref());
        let content = resolve(state.ancestor.as_deref(), sent, remote.as_deref())
            .and_then(|settled| resolve(sent, local, settled.as_deref()));
        let Some(content) = content else {
            state.held = true;
            self.write_state(&state);
            return;
        };
        self.write_content(&state.identifier, content);
        for conflict in conflicts {
            if let Some(identifier) = identify(&conflict) {
                self.write_content(&identifier, Some(conflict));
            }
        }
        self.write_state(&State {
            base: version,
            held: false,
            ancestor: remote,
            sent: None,
            ..state
        });
    }
}

fn read_remote(record: Record, codec: &mut impl Codec) -> Option<Option<Vec<u8>>> {
    if record.is_deleted() {
        return Some(None);
    }
    let content = codec.open(&record.identifier, &record.ciphertext)?;
    (!is_state(&content) && identify(&content) == Some(record.identifier)).then_some(Some(content))
}

fn accept_push(
    shelf: &mut Shelf<impl FileStore>,
    entry: &Entry,
    outcome: Outcome,
    codec: &mut impl Codec,
) {
    let mut state = shelf.state(&entry.identifier);
    let Some(sent) = state.sent.clone().filter(|_| state.base == entry.base) else { return };
    match outcome {
        Outcome::Accepted(version) => {
            shelf.write_state(&State { base: version, ancestor: sent, sent: None, ..state });
        }
        Outcome::Conflict(record) if record.version == 0 => {
            shelf.write_state(&State::new(entry.identifier));
        }
        Outcome::Conflict(record) => {
            state.held = false;
            let version = record.version;
            let remote = read_remote(record, codec);
            shelf.meet(state, version, remote, codec);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Survey {
    epoch:     u64,
    since:     u64,
    regressed: bool,
    seen:      BTreeSet<Identifier>,
}

impl Survey {
    const fn new(epoch: u64, regressed: bool) -> Self {
        Self { epoch, since: 0, regressed, seen: BTreeSet::new() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Replica {
    survey:  Option<Survey>,
    refused: BTreeSet<Identifier>,
    retried: bool,
}

impl Replica {
    pub const fn new() -> Self {
        Self { survey: None, refused: BTreeSet::new(), retried: false }
    }

    pub fn user(store: &impl FileStore) -> Option<Identifier> {
        let (_, bytes) =
            store.range(0, u32::MAX).find(|(_, bytes)| bytes.first() == Some(&CURSOR))?;
        parse::<Cursor>(bytes).map(|cursor| cursor.user)
    }

    pub fn blocked(&self, store: &impl FileStore) -> BTreeSet<Identifier> {
        store
            .range(0, u32::MAX)
            .filter_map(|(_, bytes)| parse::<State>(bytes))
            .filter(|state| state.held)
            .map(|state| state.identifier)
            .chain(self.refused.iter().copied())
            .collect()
    }

    pub fn reset(
        &mut self,
        store: &mut impl FileStore,
        user: Identifier,
    ) -> Result<bool, FileStoreError> {
        if !store.is_saved() {
            return Ok(false);
        }
        *self = Self::new();
        let mut shelf = Shelf::new(store);
        for id in shelf.states.values() {
            shelf.store.delete(*id);
        }
        shelf.write_cursor(Cursor { user, epoch: 0, since: 0 });
        shelf.save()?;
        Ok(true)
    }

    fn position(&self, cursor: &Cursor) -> (u64, u64) {
        self.survey
            .as_ref()
            .map_or((cursor.epoch, cursor.since), |survey| (survey.epoch, survey.since))
    }

    pub fn request(
        &mut self,
        store: &mut impl FileStore,
        user: Identifier,
        codec: &mut impl Codec,
    ) -> Result<Dispatch, FileStoreError> {
        if !store.is_saved() {
            return Ok(Dispatch::Unsaved);
        }
        let mut shelf = Shelf::new(store);
        let cursor = shelf.cursor().unwrap_or(Cursor { user, epoch: 0, since: 0 });
        if cursor.user != user {
            return Ok(Dispatch::Stranger(cursor.user));
        }
        if !self.retried && shelf.states.keys().any(|identifier| shelf.state(identifier).held) {
            self.survey.get_or_insert_with(|| Survey::new(cursor.epoch, false));
        }
        self.retried = true;
        let (epoch, since) = self.position(&cursor);
        if self.survey.is_some() || epoch == 0 {
            return Ok(Dispatch::Send(Request::Pull { epoch, since }));
        }
        self.refused.clear();
        let mut entries: Vec<Entry> = Vec::new();
        let mut size = 0;
        for identifier in shelf.identifiers() {
            let mut state = shelf.state(&identifier);
            let Some(content) = shelf.change(&state) else { continue };
            let (flags, ciphertext) = match &content {
                Some(content) => (Flags::ZERO, codec.seal(&identifier, content)),
                None => (Flags::tombstone(), Some(Vec::new())),
            };
            let Some(ciphertext) = ciphertext.filter(|bytes| bytes.len() <= CIPHERTEXT_SIZE_MAX)
            else {
                self.refused.insert(identifier);
                continue;
            };
            let entry = Entry { identifier, base: state.base, flags, ciphertext };
            size += entry.size();
            if size > PUSH_SIZE_MAX {
                break;
            }
            entries.push(entry);
            if state.sent.is_none() {
                state.sent = Some(content);
                shelf.write_state(&state);
            }
        }
        if entries.is_empty() {
            return Ok(Dispatch::Send(Request::Pull { epoch, since }));
        }
        shelf.save()?;
        Ok(Dispatch::Send(Request::Push { epoch, entries }))
    }

    pub fn respond(
        &mut self,
        store: &mut impl FileStore,
        user: Identifier,
        request: &Request,
        body: &[u8],
        codec: &mut impl Codec,
    ) -> Result<Option<Answer>, FileStoreError> {
        let input = &mut { body };
        if !store.is_saved() {
            return Ok(Some(Answer::IGNORED));
        }
        let mut shelf = Shelf::new(store);
        let cursor = shelf.cursor().unwrap_or(Cursor { user, epoch: 0, since: 0 });
        if cursor.user != user {
            return Ok(Some(Answer::IGNORED));
        }
        let position = self.position(&cursor);
        let more = match request {
            Request::Pull { epoch, since } => {
                let Some(answer) = decode_pull(input).filter(|_| input.is_empty()) else {
                    return Ok(None);
                };
                if (*epoch, *since) != position {
                    return Ok(Some(Answer::IGNORED));
                }
                let more = answer.3;
                self.accept_pull(&mut shelf, cursor, answer, codec);
                more
            }
            Request::Push { epoch, entries } => {
                let Some((answered, head, outcomes)) =
                    decode_push(input, *epoch, entries).filter(|_| input.is_empty())
                else {
                    return Ok(None);
                };
                if self.survey.is_some() || *epoch != cursor.epoch {
                    return Ok(Some(Answer::IGNORED));
                }
                if answered != *epoch {
                    self.survey = Some(Survey::new(answered, head < cursor.since));
                }
                for (entry, outcome) in entries.iter().zip(outcomes) {
                    accept_push(&mut shelf, entry, outcome, codec);
                }
                true
            }
        };
        shelf.save().inspect_err(|_| *self = Self::new())?;
        let states = || shelf.identifiers().into_iter().map(|identifier| shelf.state(&identifier));
        let pending = more
            || self.survey.is_some()
            || states().any(|state| {
                shelf.change(&state).is_some() && !self.refused.contains(&state.identifier)
            });
        let standing = if pending {
            Standing::Unsettled
        } else if !self.refused.is_empty() || states().any(|state| state.held) {
            Standing::Blocked
        } else {
            Standing::Settled
        };
        Ok(Some(Answer { standing, changed: shelf.changed }))
    }

    fn accept_pull(
        &mut self,
        shelf: &mut Shelf<impl FileStore>,
        mut cursor: Cursor,
        (epoch, head, records, more): (u64, u64, Vec<Record>, bool),
        codec: &mut impl Codec,
    ) {
        let (current, position) = self.position(&cursor);
        if epoch != current {
            self.survey = Some(Survey::new(epoch, head < cursor.since));
        }
        let last = records.last().map_or(position, |record| record.version);
        let since = if more { last } else { head };
        for record in records {
            let (identifier, version) = (record.identifier, record.version);
            let mut state = shelf.state(&identifier);
            if self.survey.is_none() && version <= state.base {
                continue;
            }
            let remote = read_remote(record, codec);
            if let Some(survey) = &mut self.survey {
                survey.seen.insert(identifier);
                if survey.regressed || version <= state.base {
                    if remote.as_ref() == Some(&state.ancestor) {
                        shelf.write_state(&State { base: version, held: false, ..state });
                        continue;
                    }
                    state.ancestor = None;
                }
            }
            shelf.meet(state, version, remote, codec);
        }
        match &mut self.survey {
            Some(survey) if more => survey.since = since,
            survey => {
                if let Some(Survey { seen, .. }) = survey.take() {
                    let states: Vec<Identifier> = shelf.states.keys().copied().collect();
                    for identifier in states.iter().filter(|identifier| !seen.contains(identifier))
                    {
                        let state = shelf.state(identifier);
                        if state.base > 0 || state.held {
                            shelf.write_state(&State::new(*identifier));
                        }
                    }
                }
                cursor = Cursor { epoch, since, ..cursor };
            }
        }
        shelf.write_cursor(cursor);
    }
}

#[cfg(all(test, feature = "vault"))]
mod cipher_tests {
    use super::*;
    use crate::object::ObjectError;

    const IDENTIFIER: Identifier = Identifier([7; 16]);

    fn merge(
        ancestor: Option<&[u8]>,
        local: Option<&[u8]>,
        remote: Option<&[u8]>,
        now_in_ms: u64,
    ) -> Result<Merged, ObjectError> {
        let sides = [ancestor, local, remote].map(Option::unwrap_or_default).concat();
        if sides.is_empty() {
            return Err(ObjectError::Merge);
        }
        Ok(Merged { record: Some(sides), conflict: Some(now_in_ms.to_le_bytes().to_vec()) })
    }

    #[test]
    fn a_cipher_opens_what_the_same_root_and_store_sealed_for_the_same_record() {
        let root = Root { generation: 3, key: [9; 32] };
        let mut cipher = Cipher::new(&root, "calendar", merge, 5);
        let sealed = cipher.seal(&IDENTIFIER, b"content").unwrap();
        assert_eq!(vault::read_generation(&sealed), Ok(3));
        let mut again = Cipher::new(&root, "calendar", merge, 6);
        assert_eq!(again.open(&IDENTIFIER, &sealed), Some(b"content".to_vec()));
        assert_eq!(again.open(&Identifier([8; 16]), &sealed), None);
        assert_eq!(Cipher::new(&root, "coc7th", merge, 5).open(&IDENTIFIER, &sealed), None);
        let other = Root { key: [8; 32], ..root };
        assert_eq!(Cipher::new(&other, "calendar", merge, 5).open(&IDENTIFIER, &sealed), None);
    }

    #[test]
    fn a_cipher_merges_with_the_function_of_the_app_at_the_time_of_the_exchange() {
        let root = Root { generation: 1, key: [9; 32] };
        let mut cipher = Cipher::new(&root, "calendar", merge, 5);
        let merged = cipher.merge(Some(b"a"), Some(b"b"), Some(b"c")).unwrap();
        assert_eq!(merged.record, Some(b"abc".to_vec()));
        assert_eq!(merged.conflict, Some(5u64.to_le_bytes().to_vec()));
        assert_eq!(cipher.merge(None, None, None), None);
    }
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};

    use super::*;
    use crate::{
        VERSION, block_on,
        event::{BODY_SIZE_MAX, store},
        file_store::{self, MemoryHandles, MemoryStore, cases},
        server::sync::{encode_pull, encode_push},
    };

    const USER: Identifier = Identifier([200; 16]);
    const EPOCH: u64 = 9;

    type Merge = fn(Option<&[u8]>, Option<&[u8]>, Option<&[u8]>) -> Option<Merged>;

    struct Plain {
        merge:  Merge,
        closed: BTreeSet<Identifier>,
    }

    impl Codec for Plain {
        fn seal(&mut self, identifier: &Identifier, content: &[u8]) -> Option<Vec<u8>> {
            (!self.closed.contains(identifier))
                .then(|| content.iter().map(|byte| byte ^ 0xA5).collect())
        }

        fn open(&mut self, identifier: &Identifier, ciphertext: &[u8]) -> Option<Vec<u8>> {
            self.seal(identifier, ciphertext)
        }

        fn merge(
            &mut self,
            ancestor: Option<&[u8]>,
            local: Option<&[u8]>,
            remote: Option<&[u8]>,
        ) -> Option<Merged> {
            (self.merge)(ancestor, local, remote)
        }
    }

    fn unreachable(_: Option<&[u8]>, _: Option<&[u8]>, _: Option<&[u8]>) -> Option<Merged> {
        panic!("merge is not expected")
    }

    fn greater(_: Option<&[u8]>, local: Option<&[u8]>, remote: Option<&[u8]>) -> Option<Merged> {
        Some(Merged { record: local.max(remote).map(<[u8]>::to_vec), conflict: None })
    }

    fn join(
        ancestor: Option<&[u8]>,
        local: Option<&[u8]>,
        remote: Option<&[u8]>,
    ) -> Option<Merged> {
        let payloads = [ancestor, local, remote]
            .map(|content| content.map_or(&b"-"[..], |bytes| &bytes[17..]));
        let head = &local.or(remote).unwrap()[..17];
        Some(Merged { record: Some([head, &payloads.join(&b'|')].concat()), conflict: None })
    }

    fn refuse(_: Option<&[u8]>, _: Option<&[u8]>, _: Option<&[u8]>) -> Option<Merged> {
        None
    }

    fn keep_both(_: Option<&[u8]>, local: Option<&[u8]>, remote: Option<&[u8]>) -> Option<Merged> {
        Some(Merged {
            record:   local.map(<[u8]>::to_vec),
            conflict: remote.map(|bytes| content(90, &bytes[17..])),
        })
    }

    fn identifier(number: u8) -> Identifier {
        Identifier([number; 16])
    }

    fn content(number: u8, payload: &[u8]) -> Vec<u8> {
        [&[1], &[number; 16][..], payload].concat()
    }

    fn seal(content: &[u8]) -> Vec<u8> {
        content.iter().map(|byte| byte ^ 0xA5).collect()
    }

    fn record(number: u8, version: u64, payload: Option<&[u8]>) -> Record {
        Record {
            identifier: identifier(number),
            version,
            flags: if payload.is_some() { Flags::ZERO } else { Flags::tombstone() },
            ciphertext: payload.map(|payload| seal(&content(number, payload))).unwrap_or_default(),
        }
    }

    struct Device {
        handles: MemoryHandles,
        store:   MemoryStore,
        replica: Replica,
        codec:   Plain,
    }

    impl Device {
        fn new() -> Self {
            let handles = MemoryHandles::new();
            Self {
                store: MemoryStore::new(handles.clone()).unwrap(),
                handles,
                replica: Replica::new(),
                codec: Plain { merge: unreachable, closed: BTreeSet::new() },
            }
        }

        fn joined(records: &[Record], head: u64) -> Self {
            let mut device = Self::new();
            assert_eq!(device.request(), Request::Pull { epoch: 0, since: 0 });
            let request = Request::Pull { epoch: 0, since: 0 };
            device.respond(&request, &encode_pull(EPOCH, head, records, false)).unwrap();
            device
        }

        fn reopen(&mut self) {
            self.store = MemoryStore::new(self.handles.duplicate()).unwrap();
            self.replica = Replica::new();
        }

        fn edit(&mut self, number: u8, payload: Option<&[u8]>) {
            let found = Shelf::new(&mut self.store).records.get(&identifier(number)).copied();
            match payload {
                Some(payload) => {
                    let id = found.unwrap_or_else(|| self.store.issue_id());
                    self.store.set(id, content(number, payload));
                }
                None => self.store.delete(found.unwrap()),
            }
        }

        fn set(&mut self, number: u8, payload: Option<&[u8]>) {
            self.edit(number, payload);
            self.store.save().unwrap();
        }

        fn get(&mut self, number: u8) -> Option<Vec<u8>> {
            Shelf::new(&mut self.store)
                .content(&identifier(number))
                .map(|bytes| bytes[17..].to_vec())
        }

        fn base(&mut self, number: u8) -> u64 {
            Shelf::new(&mut self.store).state(&identifier(number)).base
        }

        fn since(&mut self) -> u64 {
            Shelf::new(&mut self.store).cursor().unwrap().since
        }

        fn blocked(&self) -> Vec<Identifier> {
            self.replica.blocked(&self.store).into_iter().collect()
        }

        fn dispatch(&mut self) -> Dispatch {
            self.replica.request(&mut self.store, USER, &mut self.codec).unwrap()
        }

        fn request(&mut self) -> Request {
            let dispatch = self.dispatch();
            let Dispatch::Send(request) = dispatch else { panic!("{dispatch:?}") };
            request
        }

        fn entries(&mut self) -> Vec<(u8, u64, Option<Vec<u8>>)> {
            let request = self.request();
            let Request::Push { entries, .. } = request else { panic!("{request:?}") };
            entries
                .into_iter()
                .map(|entry| {
                    let payload =
                        (!entry.flags.is_deleted()).then(|| seal(&entry.ciphertext)[17..].to_vec());
                    (entry.identifier.0[0], entry.base, payload)
                })
                .collect()
        }

        fn respond(&mut self, request: &Request, body: &[u8]) -> Option<Standing> {
            let answer =
                self.replica.respond(&mut self.store, USER, request, body, &mut self.codec);
            answer.unwrap().map(|answer| answer.standing)
        }

        fn answer(&mut self, request: &Request, head: u64, outcomes: &[Outcome]) {
            let body = encode_push(EPOCH, head, outcomes);
            assert_eq!(self.respond(request, &body), Some(Standing::Unsettled));
        }

        fn dump(&self) -> Vec<(u32, Vec<u8>)> {
            self.store.range(0, u32::MAX).map(|(id, bytes)| (id, bytes.to_vec())).collect()
        }
    }

    #[test]
    fn a_replica_is_not_settled_until_the_last_page_arrives() {
        let mut device = Device::new();
        let request = device.request();
        assert_eq!(
            device.respond(&request, &encode_pull(EPOCH, 1, &[], false)),
            Some(Standing::Settled)
        );
        let pages = [
            (2, true, Standing::Unsettled),
            (3, true, Standing::Unsettled),
            (4, false, Standing::Settled),
        ];
        for (version, more, standing) in pages {
            let request = device.request();
            let page = [record(version as u8, version, Some(b"a"))];
            let page = encode_pull(EPOCH, 4, &page, more);
            assert_eq!(device.respond(&request, &page), Some(standing), "{version}");
        }
        assert_eq!(device.since(), 4);
    }

    #[test]
    fn a_replica_surveys_the_server_then_pushes_what_changed_and_pulls_otherwise() {
        let mut device = Device::new();
        device.set(1, Some(b"a"));
        let request = device.request();
        assert_eq!(request, Request::Pull { epoch: 0, since: 0 });
        assert_eq!(Replica::user(&device.store), None);
        let page = encode_pull(EPOCH, 2, &[record(2, 1, Some(b"b"))], true);
        assert_eq!(device.respond(&request, &page), Some(Standing::Unsettled));
        assert_eq!(Replica::user(&device.store), Some(USER));
        let request = device.request();
        assert_eq!(request, Request::Pull { epoch: EPOCH, since: 1 });
        let page = encode_pull(EPOCH, 2, &[record(3, 2, Some(b"c"))], false);
        assert_eq!(device.respond(&request, &page), Some(Standing::Unsettled));
        device.set(2, None);
        let request = device.request();
        assert_eq!(device.entries(), [(1, 0, Some(b"a".to_vec())), (2, 1, None)]);
        device.answer(&request, 4, &[Outcome::Accepted(3), Outcome::Accepted(4)]);
        assert_eq!((device.base(1), device.base(2), device.base(3)), (3, 0, 2));
        let request = device.request();
        assert_eq!(request, Request::Pull { epoch: EPOCH, since: 2 });
        let page = [record(1, 3, Some(b"a")), record(2, 4, None)];
        assert_eq!(
            device.respond(&request, &encode_pull(EPOCH, 4, &page, false)),
            Some(Standing::Settled)
        );
        device.reopen();
        assert_eq!(device.request(), Request::Pull { epoch: EPOCH, since: 4 });
    }

    #[test]
    fn at_most_the_push_size_is_pushed_at_once() {
        let mut device = Device::joined(&[], 0);
        for number in 0..5 {
            device.set(number, Some(&[number; 20000]));
        }
        let request = device.request();
        assert_eq!(device.entries().len(), 3);
        assert!(request.body().len() <= BODY_SIZE_MAX);

        let mut device = Device::joined(&[], 0);
        device.set(1, Some(&[1; CIPHERTEXT_SIZE_MAX - 17]));
        let request = device.request();
        assert_eq!(device.entries().len(), 1);
        assert!(request.body().len() <= BODY_SIZE_MAX);
    }

    #[test]
    fn a_record_that_cannot_be_sealed_or_exceeds_the_size_blocks_nothing_but_itself() {
        let mut device = Device::joined(&[], 0);
        device.set(1, Some(&[1; CIPHERTEXT_SIZE_MAX - 16]));
        device.set(2, Some(b"b"));
        device.set(3, Some(b"c"));
        device.codec.closed.insert(identifier(2));
        let request = device.request();
        assert_eq!(device.entries(), [(3, 0, Some(b"c".to_vec()))]);
        device.answer(&request, 1, &[Outcome::Accepted(1)]);
        let request = device.request();
        assert_eq!(
            device.respond(&request, &encode_pull(EPOCH, 1, &[], false)),
            Some(Standing::Blocked)
        );
        assert_eq!(device.blocked(), [identifier(1), identifier(2)]);
        device.set(1, Some(b"a"));
        device.codec.closed.clear();
        assert_eq!(device.entries().len(), 2);
        assert_eq!(device.blocked(), []);
    }

    #[test]
    fn a_push_whose_response_was_lost_settles_without_a_merge() {
        let mut device = Device::joined(&[], 0);
        device.set(1, Some(b"a"));
        device.request();
        device.reopen();
        let request = device.request();
        device.answer(&request, 7, &[Outcome::Conflict(record(1, 7, Some(b"a")))]);
        assert_eq!(device.base(1), 7);
        assert_eq!(device.request(), Request::Pull { epoch: EPOCH, since: 0 });
    }

    #[test]
    fn content_that_changed_while_its_push_was_under_way_stays_unsent() {
        let mut device = Device::joined(&[], 0);
        device.set(1, Some(b"a"));
        let request = device.request();
        device.set(1, Some(b"b"));
        device.answer(&request, 1, &[Outcome::Accepted(1)]);
        assert_eq!(device.entries(), [(1, 1, Some(b"b".to_vec()))]);
    }

    #[test]
    fn a_conflict_is_merged_and_the_merged_content_is_pushed_on_the_remote_version() {
        for (local, remote, pushed) in [(b"b", b"a", true), (b"a", b"b", false)] {
            let mut device = Device::joined(&[], 0);
            device.codec.merge = greater;
            device.set(1, Some(local));
            let request = device.request();
            device.answer(&request, 4, &[Outcome::Conflict(record(1, 4, Some(remote)))]);
            assert_eq!(device.get(1), Some(b"b".to_vec()));
            if pushed {
                assert_eq!(device.entries(), [(1, 4, Some(b"b".to_vec()))]);
            } else {
                assert_eq!(device.request(), Request::Pull { epoch: EPOCH, since: 0 });
            }
        }
    }

    #[test]
    fn a_merge_receives_the_content_of_the_base_as_the_ancestor() {
        let mut device = Device::joined(&[record(1, 1, Some(b"a"))], 1);
        device.codec.merge = join;
        device.set(1, Some(b"b"));
        let request = device.request();
        device.answer(&request, 2, &[Outcome::Conflict(record(1, 2, Some(b"c")))]);
        assert_eq!(device.get(1), Some(b"a|b|c".to_vec()));
    }

    #[test]
    fn a_side_equal_to_the_ancestor_yields_without_a_merge() {
        let mut device = Device::joined(&[record(1, 1, Some(b"a"))], 1);
        let request = device.request();
        let page = encode_pull(EPOCH, 2, &[record(1, 2, Some(b"b"))], false);
        assert_eq!(device.respond(&request, &page), Some(Standing::Settled));
        assert_eq!(device.get(1), Some(b"b".to_vec()));
        device.set(1, Some(b"c"));
        let request = device.request();
        device.answer(&request, 3, &[Outcome::Conflict(record(1, 3, Some(b"b")))]);
        assert_eq!(device.entries(), [(1, 3, Some(b"c".to_vec()))]);
    }

    #[test]
    fn content_whose_push_got_no_response_is_pushed_again_before_a_later_content() {
        let mut device = Device::joined(&[], 0);
        device.set(1, Some(b"a"));
        let lost = device.request();
        device.set(1, Some(b"b"));
        device.reopen();
        let request = device.request();
        assert_eq!(request, lost);
        device.answer(&request, 1, &[Outcome::Conflict(record(1, 1, Some(b"a")))]);
        assert_eq!(device.entries(), [(1, 1, Some(b"b".to_vec()))]);
    }

    #[test]
    fn a_later_content_is_merged_on_what_the_pushed_content_and_the_remote_settle_on() {
        let mut device = Device::joined(&[], 0);
        device.codec.merge = join;
        device.set(1, Some(b"a"));
        let request = device.request();
        device.set(1, Some(b"b"));
        device.answer(&request, 2, &[Outcome::Conflict(record(1, 2, Some(b"c")))]);
        assert_eq!(device.get(1), Some(b"a|b|-|a|c".to_vec()));
    }

    #[test]
    fn a_record_the_server_does_not_hold_is_pushed_again_on_no_version() {
        let mut device = Device::joined(&[record(1, 3, Some(b"a"))], 3);
        device.set(1, Some(b"b"));
        let request = device.request();
        device.answer(&request, 0, &[Outcome::Conflict(record(1, 0, None))]);
        assert_eq!(device.entries(), [(1, 0, Some(b"b".to_vec()))]);
    }

    #[test]
    fn a_pulled_record_no_newer_than_the_base_is_passed_over() {
        let mut device = Device::joined(&[], 0);
        device.set(1, Some(b"a"));
        let request = device.request();
        device.answer(&request, 5, &[Outcome::Accepted(5)]);
        device.set(1, Some(b"b"));
        let page = encode_pull(EPOCH, 5, &[record(1, 5, Some(b"a"))], false);
        let request = Request::Pull { epoch: EPOCH, since: 0 };
        assert_eq!(device.respond(&request, &page), Some(Standing::Unsettled));
        assert_eq!((device.get(1), device.since()), (Some(b"b".to_vec()), 5));
    }

    #[test]
    fn entries_a_push_response_leaves_out_stay_unsent() {
        let mut device = Device::joined(&[], 0);
        device.set(1, Some(b"a"));
        device.set(2, Some(b"b"));
        let request = device.request();
        assert_eq!(device.entries().len(), 2);
        device.answer(&request, 1, &[Outcome::Accepted(1)]);
        assert_eq!((device.base(1), device.base(2)), (1, 0));
        assert_eq!(device.entries(), [(2, 0, Some(b"b".to_vec()))]);
    }

    #[test]
    fn a_body_that_does_not_decode_changes_nothing() {
        let mut device = Device::joined(&[], 0);
        device.set(1, Some(b"a"));
        let request = device.request();
        let before = (device.dump(), device.replica.clone());
        let body = encode_push(EPOCH, 1, &[Outcome::Accepted(1)]);
        assert_eq!(device.respond(&request, &body[..body.len() - 1]), None);
        assert_eq!(device.respond(&request, &encode_push(EPOCH, 1, &[])), None);
        let surplus = encode_push(EPOCH, 2, &[Outcome::Accepted(1), Outcome::Accepted(2)]);
        assert_eq!(device.respond(&request, &surplus), None);
        let pull = Request::Pull { epoch: EPOCH, since: 0 };
        assert_eq!(device.respond(&pull, &[1, 2, 3]), None);
        assert_eq!(device.respond(&request, &[&body[..], &[0]].concat()), None);
        assert_eq!((device.dump(), device.replica.clone()), before);
    }

    #[test]
    fn unsaved_edits_put_off_requests_and_responses() {
        let mut device = Device::joined(&[], 0);
        device.set(1, Some(b"a"));
        let request = device.request();
        device.edit(1, Some(b"b"));
        let before = device.dump();
        assert_eq!(device.dispatch(), Dispatch::Unsaved);
        device.answer(&request, 1, &[Outcome::Accepted(1)]);
        assert_eq!(device.dump(), before);
        device.store.discard().unwrap();
        assert_eq!((device.get(1), device.request()), (Some(b"a".to_vec()), request));
    }

    #[test]
    fn a_store_is_synced_with_one_user_until_it_is_reset() {
        let mut device = Device::joined(&[record(1, 1, Some(b"a"))], 1);
        let stranger = identifier(77);
        let before = device.dump();
        let Device { store, replica, codec, .. } = &mut device;
        assert_eq!(replica.request(store, stranger, codec), Ok(Dispatch::Stranger(USER)));
        let request = Request::Pull { epoch: EPOCH, since: 1 };
        let body = encode_pull(EPOCH, 2, &[record(1, 2, Some(b"z"))], false);
        assert_eq!(
            replica.respond(store, stranger, &request, &body, codec),
            Ok(Some(Answer::IGNORED))
        );
        assert_eq!(device.dump(), before);

        device.edit(2, Some(b"b"));
        assert_eq!(device.replica.reset(&mut device.store, stranger), Ok(false));
        device.store.save().unwrap();
        assert_eq!(device.replica.reset(&mut device.store, stranger), Ok(true));
        assert_eq!(Replica::user(&device.store), Some(stranger));
        assert_eq!(device.dispatch(), Dispatch::Stranger(stranger));
        assert_eq!((device.get(1), device.base(1)), (Some(b"a".to_vec()), 0));
        assert_eq!(device.get(2), Some(b"b".to_vec()));
    }

    #[test]
    fn a_record_that_does_not_open_is_held_until_a_later_replica_opens_it() {
        let mut device = Device::joined(&[record(1, 1, Some(b"a"))], 1);
        device.codec.closed.insert(identifier(1));
        let request = device.request();
        let page = [record(1, 2, Some(b"b")), record(2, 3, Some(b"c"))];
        assert_eq!(
            device.respond(&request, &encode_pull(EPOCH, 3, &page, false)),
            Some(Standing::Blocked)
        );
        assert_eq!((device.get(1), device.get(2)), (Some(b"a".to_vec()), Some(b"c".to_vec())));
        assert_eq!(device.blocked(), [identifier(1)]);
        device.set(1, Some(b"d"));
        assert_eq!(device.request(), Request::Pull { epoch: EPOCH, since: 3 });

        device.reopen();
        device.codec.closed.clear();
        device.codec.merge = join;
        let request = device.request();
        assert_eq!(request, Request::Pull { epoch: EPOCH, since: 0 });
        device.respond(&request, &encode_pull(EPOCH, 3, &page, false)).unwrap();
        assert_eq!((device.get(1), device.blocked()), (Some(b"a|d|b".to_vec()), vec![]));
    }

    #[test]
    fn content_that_does_not_merge_is_held() {
        let mut device = Device::joined(&[record(1, 1, Some(b"a"))], 1);
        device.codec.merge = refuse;
        device.set(1, Some(b"b"));
        let request = device.request();
        device.answer(&request, 2, &[Outcome::Conflict(record(1, 2, Some(b"c")))]);
        assert_eq!((device.get(1), device.blocked()), (Some(b"b".to_vec()), vec![identifier(1)]));
        assert_eq!(device.request(), Request::Pull { epoch: EPOCH, since: 1 });
    }

    #[test]
    fn content_of_another_identifier_or_of_the_state_is_held() {
        let mut state = content(1, b"a");
        state[0] = STATE;
        for ciphertext in [content(2, b"a"), state, vec![], vec![1]] {
            let record = Record { ciphertext: seal(&ciphertext), ..record(1, 1, None) };
            let mut device = Device::joined(&[Record { flags: Flags::ZERO, ..record }], 1);
            assert_eq!((device.get(1), device.blocked()), (None, vec![identifier(1)]));
        }
    }

    #[test]
    fn a_conflict_record_is_kept_and_pushed_with_the_merged_content() {
        let mut device = Device::joined(&[record(1, 1, Some(b"a"))], 1);
        device.codec.merge = keep_both;
        device.set(1, Some(b"b"));
        let request = device.request();
        device.answer(&request, 2, &[Outcome::Conflict(record(1, 2, Some(b"c")))]);
        assert_eq!(device.entries(), [(1, 2, Some(b"b".to_vec())), (90, 0, Some(b"c".to_vec()))]);
    }

    #[test]
    fn a_survey_of_an_unchanged_server_merges_and_pushes_nothing() {
        let records = [record(1, 1, Some(b"a")), record(2, 2, Some(b"b"))];
        let mut device = Device::joined(&records, 2);
        let request = device.request();
        let page = encode_pull(EPOCH + 1, 2, &records, false);
        assert_eq!(device.respond(&request, &page), Some(Standing::Settled));
        assert_eq!(device.request(), Request::Pull { epoch: EPOCH + 1, since: 2 });
    }

    #[test]
    fn a_server_that_lost_records_gets_them_again() {
        let mut device = Device::joined(&[record(1, 1, Some(b"a")), record(2, 2, Some(b"b"))], 2);
        device.set(1, Some(b"c"));
        let request = device.request();
        let body = encode_push(EPOCH + 1, 0, &[]);
        assert_eq!(device.respond(&request, &body), Some(Standing::Unsettled));
        let request = device.request();
        assert_eq!(request, Request::Pull { epoch: EPOCH + 1, since: 0 });
        device.respond(&request, &encode_pull(EPOCH + 1, 0, &[], false)).unwrap();
        assert_eq!(device.entries(), [(1, 0, Some(b"c".to_vec())), (2, 0, Some(b"b".to_vec()))]);
    }

    #[test]
    fn a_server_that_went_back_is_merged_without_an_ancestor() {
        for (number, version, head) in [(2, 1, 1), (2, 4, 9), (2, 5, 5), (1, 4, 4)] {
            let records = [record(1, 1, Some(b"b")), record(2, 5, Some(b"b"))];
            let mut device = Device::joined(&records, 5);
            device.codec.merge = join;
            let request = device.request();
            let page = [record(number, version, Some(b"old"))];
            device.respond(&request, &encode_pull(EPOCH + 1, head, &page, false)).unwrap();
            assert_eq!(device.get(number), Some(b"-|b|old".to_vec()), "{version} {head}");
            assert_eq!(device.base(number), version);
        }
    }

    #[test]
    fn an_answer_is_a_change_exactly_when_it_alters_a_record() {
        let mut device = Device::joined(&[record(1, 1, Some(b"a")), record(2, 2, Some(b"b"))], 2);
        let mut head = 2;
        let mut answer = |device: &mut Device, record: Record| {
            head += 1;
            let request = device.request();
            let body = encode_pull(EPOCH, head, &[Record { version: head, ..record }], false);
            let Device { store, replica, codec, .. } = device;
            let before = Shelf::new(store).records.into_values().collect::<Vec<u32>>();
            let before: Vec<_> =
                before.iter().map(|id| store.get(*id).map(<[u8]>::to_vec)).collect();
            let answer = replica.respond(store, USER, &request, &body, codec).unwrap().unwrap();
            let after = Shelf::new(store).records.into_values().collect::<Vec<u32>>();
            let after: Vec<_> = after.iter().map(|id| store.get(*id).map(<[u8]>::to_vec)).collect();
            assert_eq!(answer.changed, before != after, "{head}");
            answer.changed
        };
        assert!(!answer(&mut device, record(1, 0, Some(b"a"))));
        assert!(answer(&mut device, record(1, 0, Some(b"c"))));
        assert!(answer(&mut device, record(3, 0, Some(b"d"))));
        assert!(answer(&mut device, record(2, 0, None)));
        assert!(!answer(&mut device, record(2, 0, None)));
    }

    #[test]
    fn a_failed_save_leaves_the_store_as_it_was_and_the_exchange_is_repeated() {
        let store_identifier =
            file_store::Identifier { name: "sync_failed_save", version: VERSION };
        let mut store =
            block_on(store::open::<cases::FaultInjector<MemoryStore>>(store_identifier)).unwrap();
        let mut replica = Replica::new();
        let mut codec = Plain { merge: unreachable, closed: BTreeSet::new() };
        let pull = Request::Pull { epoch: 0, since: 0 };
        let body = encode_pull(EPOCH, 1, &[record(1, 1, Some(b"a"))], false);
        assert_eq!(replica.request(&mut store, USER, &mut codec), Ok(Dispatch::Send(pull.clone())));
        store.fail_flushes_of.set(Some("log"));
        assert!(replica.respond(&mut store, USER, &pull, &body, &mut codec).is_err());
        assert!(store.is_saved());
        assert_eq!(store.range(0, u32::MAX).count(), 0);
        store.fail_flushes_of.set(None);
        assert_eq!(replica.request(&mut store, USER, &mut codec), Ok(Dispatch::Send(pull.clone())));
        assert_eq!(
            replica.respond(&mut store, USER, &pull, &body, &mut codec),
            Ok(Some(Answer { standing: Standing::Settled, changed: true }))
        );
    }
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
mod simulation {
    use alloc::{string::String, vec::Vec};
    use core::array;
    use std::env;

    use super::*;
    use crate::{
        Rng,
        file_store::{MemoryHandles, MemoryStore},
        object::{self, Body, Conflict, Merge, Record, Side, select},
        server::sync::{Collection, PULL_SIZE_MAX},
    };

    const USER: Identifier = Identifier([200; 16]);
    const IDENTIFIERS: usize = 6;
    const STEPS: usize = 400;
    const ROUNDS_MAX: usize = 64;

    trait Scenario {
        fn edit(
            &mut self,
            rng: &mut Rng,
            device: usize,
            step: usize,
            content: Option<&[u8]>,
        ) -> Option<Vec<u8>>;
        fn commit(&mut self, _: Identifier, _: Option<&[u8]>, _: Option<&[u8]>) {}
        fn merge(
            &self,
            ancestor: Option<&[u8]>,
            local: Option<&[u8]>,
            remote: Option<&[u8]>,
        ) -> Merged;
    }

    struct Sealed<'a, T>(&'a T);

    impl<T: Scenario> Codec for Sealed<'_, T> {
        fn seal(&mut self, _: &Identifier, content: &[u8]) -> Option<Vec<u8>> {
            Some(content.iter().map(|byte| byte ^ 0xA5).collect())
        }

        fn open(&mut self, identifier: &Identifier, ciphertext: &[u8]) -> Option<Vec<u8>> {
            self.seal(identifier, ciphertext)
        }

        fn merge(
            &mut self,
            ancestor: Option<&[u8]>,
            local: Option<&[u8]>,
            remote: Option<&[u8]>,
        ) -> Option<Merged> {
            Some(self.0.merge(ancestor, local, remote))
        }
    }

    struct Device {
        handles: MemoryHandles,
        store:   MemoryStore,
        replica: Replica,
        flight:  Option<(Request, Vec<u8>)>,
    }

    impl Device {
        fn open(handles: MemoryHandles) -> Self {
            let store = MemoryStore::new(handles.clone()).unwrap();
            Self { handles, store, replica: Replica::new(), flight: None }
        }

        fn crash(&mut self, rng: &mut Rng, size: usize) {
            let grown = self.handles.log_size() - size;
            self.handles.cut_log(size + rng.below(grown + 1));
            *self = Self::open(self.handles.clone());
        }

        fn request(&mut self, scenario: &impl Scenario) -> Request {
            let dispatch =
                self.replica.request(&mut self.store, USER, &mut Sealed(scenario)).unwrap();
            let Dispatch::Send(request) = dispatch else { panic!("{dispatch:?}") };
            request
        }

        fn respond(
            &mut self,
            scenario: &impl Scenario,
            request: &Request,
            body: &[u8],
        ) -> Standing {
            self.replica
                .respond(&mut self.store, USER, request, body, &mut Sealed(scenario))
                .unwrap()
                .unwrap()
                .standing
        }

        fn records(&mut self) -> BTreeMap<Identifier, Vec<u8>> {
            let shelf = Shelf::new(&mut self.store);
            shelf
                .records
                .iter()
                .map(|(identifier, id)| (*identifier, shelf.store.get(*id).unwrap().to_vec()))
                .collect()
        }
    }

    struct Server {
        handles:    MemoryHandles,
        backup:     MemoryHandles,
        collection: Collection<MemoryStore>,
    }

    impl Server {
        fn open(handles: MemoryHandles, backup: MemoryHandles) -> Self {
            let store = MemoryStore::new(handles.clone()).unwrap();
            Self { handles, backup, collection: Collection::new(store).unwrap() }
        }

        fn serve(&mut self, request: &Request, budget: usize) -> Vec<u8> {
            let body = request.body();
            let input = &mut &body[..];
            let epoch = u64::decode(input).unwrap();
            let response = match request {
                Request::Pull { .. } => {
                    self.collection.answer_pull(epoch, u64::decode(input).unwrap(), budget)
                }
                Request::Push { .. } => {
                    let entries = Vec::<Entry>::decode(input).unwrap();
                    self.collection.answer_push(epoch, &entries).unwrap()
                }
            };
            assert!(input.is_empty());
            response
        }
    }

    #[derive(Clone, Copy)]
    struct Setting {
        devices:  usize,
        loss:     u64,
        crash:    u64,
        rollback: bool,
    }

    fn simulate(
        seed: u64,
        setting: Setting,
        scenario: &mut impl Scenario,
    ) -> BTreeMap<Identifier, Vec<u8>> {
        let Setting { devices, loss, crash, rollback } = setting;
        let mut rng = Rng::new(seed);
        let mut server = Server::open(MemoryHandles::new(), MemoryHandles::new());
        let mut replicas: Vec<Device> =
            (0..devices).map(|_| Device::open(MemoryHandles::new())).collect();

        for step in 0..STEPS {
            let index = rng.below(devices);
            let device = &mut replicas[index];
            let size = device.store.index().log_end();
            let crashed = rng.chance(crash);
            if rng.chance(45) {
                let identifier = Identifier([1 + rng.below(IDENTIFIERS) as u8; 16]);
                let before = device.records().remove(&identifier);
                let head = [&[1], &identifier.0[..]].concat();
                let payload = before.as_ref().map(|bytes| &bytes[17..]);
                let after = scenario
                    .edit(&mut rng, index, step, payload)
                    .map(|payload| [head, payload].concat());
                let found = Shelf::new(&mut device.store).records.get(&identifier).copied();
                match &after {
                    Some(bytes) => {
                        let id = found.unwrap_or_else(|| device.store.issue_id());
                        device.store.set(id, bytes.clone());
                    }
                    None => found.into_iter().for_each(|id| device.store.delete(id)),
                }
                device.store.save().unwrap();
                if crashed {
                    device.crash(&mut rng, size);
                }
                let held = device.records().remove(&identifier);
                assert!(held == after || (crashed && held == before), "seed {seed}");
                if held == after {
                    let payload =
                        |bytes: &Option<Vec<u8>>| bytes.as_ref().map(|b| b[17..].to_vec());
                    let (before, after) = (payload(&before), payload(&after));
                    scenario.commit(identifier, before.as_deref(), after.as_deref());
                }
            } else if let Some((request, response)) = device.flight.take() {
                if !rng.chance(loss) {
                    device.respond(scenario, &request, &response);
                }
                if crashed {
                    device.crash(&mut rng, size);
                }
            } else {
                let request = device.request(scenario);
                if crashed {
                    device.crash(&mut rng, size);
                } else if !rng.chance(loss) {
                    let budget = if rng.chance(50) { PULL_SIZE_MAX } else { 1 + rng.below(80) };
                    let response = server.serve(&request, budget);
                    device.flight = Some((request, response));
                }
            }
            if rng.chance(5) {
                let back = rollback && rng.chance(30);
                let handles = if back { &server.backup } else { &server.handles };
                server = Server::open(handles.duplicate(), server.backup.duplicate());
            }
            if rng.chance(5) {
                server.backup = server.handles.duplicate();
            }
        }
        for device in &mut replicas {
            if let Some((request, response)) = device.flight.take() {
                device.respond(scenario, &request, &response);
            }
        }

        for round in 0.. {
            assert!(round < ROUNDS_MAX, "seed {seed}: the replicas do not settle");
            let head = server.collection.head();
            for device in &mut replicas {
                for exchange in 0.. {
                    assert!(exchange < ROUNDS_MAX, "seed {seed}: a replica does not settle");
                    let request = device.request(scenario);
                    let response = server.serve(&request, PULL_SIZE_MAX);
                    if device.respond(scenario, &request, &response) == Standing::Settled {
                        break;
                    }
                }
            }
            if server.collection.head() == head {
                break;
            }
        }

        let (records, more) = server.collection.pull(0, usize::MAX);
        assert!(!more, "seed {seed}");
        let held: BTreeMap<Identifier, Vec<u8>> = records
            .into_iter()
            .filter_map(|record| {
                let identifier = record.identifier;
                Some((identifier, read_remote(record, &mut Sealed(scenario)).unwrap()?))
            })
            .collect();
        for device in &mut replicas {
            assert_eq!(device.records(), held, "seed {seed}");
            let request = device.request(scenario);
            assert!(
                matches!(request, Request::Pull { since, .. } if since == server.collection.head())
            );
            assert!(device.replica.blocked(&device.store).is_empty());
        }
        held
    }

    fn seeds(simulate: impl Fn(u64)) {
        match env::var("SEED").ok().map(|seed: String| seed.parse().unwrap()) {
            Some(seed) => simulate(seed),
            None => (0..200).for_each(simulate),
        }
    }

    const HARSH: Setting = Setting { devices: 3, loss: 30, crash: 10, rollback: false };

    fn unwrap(contents: BTreeMap<Identifier, Vec<u8>>) -> BTreeMap<Identifier, Vec<u8>> {
        contents.into_iter().map(|(identifier, bytes)| (identifier, bytes[17..].to_vec())).collect()
    }

    struct Noise;

    impl Scenario for Noise {
        fn edit(&mut self, rng: &mut Rng, _: usize, _: usize, _: Option<&[u8]>) -> Option<Vec<u8>> {
            let length = rng.below(8);
            (!rng.chance(20)).then(|| rng.bytes(length))
        }

        fn merge(&self, _: Option<&[u8]>, local: Option<&[u8]>, remote: Option<&[u8]>) -> Merged {
            Merged { record: local.max(remote).map(<[u8]>::to_vec), conflict: None }
        }
    }

    #[test]
    fn replicas_settle_on_what_the_server_holds_after_losses_crashes_and_rollbacks() {
        for rollback in [false, true] {
            seeds(|seed| {
                simulate(seed, Setting { rollback, ..HARSH }, &mut Noise);
            });
        }
    }

    fn union(contents: [Option<&[u8]>; 2]) -> Vec<u8> {
        let tokens: BTreeSet<[u8; 2]> = contents
            .into_iter()
            .flatten()
            .flat_map(|content| content.as_chunks::<2>().0)
            .copied()
            .collect();
        tokens.into_iter().flatten().collect()
    }

    struct Union {
        added: BTreeMap<Identifier, Vec<u8>>,
    }

    impl Scenario for Union {
        fn edit(
            &mut self,
            _: &mut Rng,
            _: usize,
            step: usize,
            content: Option<&[u8]>,
        ) -> Option<Vec<u8>> {
            Some(union([content, Some(&(step as u16).to_le_bytes())]))
        }

        fn commit(&mut self, identifier: Identifier, _: Option<&[u8]>, after: Option<&[u8]>) {
            let all = union([self.added.get(&identifier).map(Vec::as_slice), after]);
            self.added.insert(identifier, all);
        }

        fn merge(&self, _: Option<&[u8]>, local: Option<&[u8]>, remote: Option<&[u8]>) -> Merged {
            let head = &local.or(remote).unwrap()[..17];
            let payloads = [local, remote].map(|content| content.map(|bytes| &bytes[17..]));
            Merged { record: Some([head, &union(payloads)].concat()), conflict: None }
        }
    }

    #[test]
    fn no_saved_content_is_lost_when_the_merge_keeps_both_sides() {
        seeds(|seed| {
            let mut scenario = Union { added: BTreeMap::new() };
            let held = simulate(seed, HARSH, &mut scenario);
            assert_eq!(unwrap(held), scenario.added, "seed {seed}");
        });
    }

    struct Lone {
        last: BTreeMap<Identifier, Vec<u8>>,
    }

    impl Scenario for Lone {
        fn edit(
            &mut self,
            rng: &mut Rng,
            device: usize,
            step: usize,
            content: Option<&[u8]>,
        ) -> Option<Vec<u8>> {
            Noise.edit(rng, device, step, content)
        }

        fn commit(&mut self, identifier: Identifier, _: Option<&[u8]>, after: Option<&[u8]>) {
            match after {
                Some(after) => self.last.insert(identifier, after.to_vec()),
                None => self.last.remove(&identifier),
            };
        }

        fn merge(&self, _: Option<&[u8]>, _: Option<&[u8]>, _: Option<&[u8]>) -> Merged {
            panic!("merge is not expected")
        }
    }

    #[test]
    fn a_lone_replica_never_merges_and_the_server_holds_its_last_content() {
        seeds(|seed| {
            let mut scenario = Lone { last: BTreeMap::new() };
            let held = simulate(seed, Setting { devices: 1, ..HARSH }, &mut scenario);
            assert_eq!(unwrap(held), scenario.last, "seed {seed}");
        });
    }

    const FIELDS: usize = 3;

    fn fields(content: Option<&[u8]>) -> [[u8; 2]; FIELDS] {
        content.map_or([[0; 2]; FIELDS], |content| content.as_chunks().0.try_into().unwrap())
    }

    struct Fields {
        last: BTreeMap<Identifier, [[u8; 2]; FIELDS]>,
    }

    impl Scenario for Fields {
        fn edit(
            &mut self,
            _: &mut Rng,
            device: usize,
            step: usize,
            content: Option<&[u8]>,
        ) -> Option<Vec<u8>> {
            let mut edited = fields(content);
            edited[device] = (step as u16 + 1).to_le_bytes();
            Some(edited.concat())
        }

        fn commit(&mut self, identifier: Identifier, before: Option<&[u8]>, after: Option<&[u8]>) {
            let last = self.last.entry(identifier).or_default();
            for (field, (before, after)) in
                fields(before).into_iter().zip(fields(after)).enumerate()
            {
                if before != after {
                    last[field] = after;
                }
            }
        }

        fn merge(
            &self,
            ancestor: Option<&[u8]>,
            local: Option<&[u8]>,
            remote: Option<&[u8]>,
        ) -> Merged {
            let head = &local.or(remote).unwrap()[..17];
            let [ancestor, local, remote] =
                [ancestor, local, remote].map(|content| fields(content.map(|bytes| &bytes[17..])));
            let merged: [[u8; 2]; FIELDS] = array::from_fn(|field| {
                if local[field] == ancestor[field] {
                    return remote[field];
                }
                assert!(
                    [ancestor[field], local[field]].contains(&remote[field]),
                    "a field one device edits conflicts"
                );
                local[field]
            });
            Merged { record: Some([head, &merged.concat()].concat()), conflict: None }
        }
    }

    #[test]
    fn the_last_edit_of_each_field_survives_when_each_device_edits_its_own_field() {
        seeds(|seed| {
            let mut scenario = Fields { last: BTreeMap::new() };
            let held = simulate(seed, Setting { devices: FIELDS, ..HARSH }, &mut scenario);
            let held: BTreeMap<Identifier, [[u8; 2]; FIELDS]> = unwrap(held)
                .into_iter()
                .map(|(identifier, content)| (identifier, fields(Some(&content))))
                .collect();
            assert_eq!(held, scenario.last, "seed {seed}");
        });
    }

    #[derive(Clone, Debug, PartialEq)]
    struct Triple([[u8; 2]; FIELDS]);

    crate::enumerate! {
        TripleKind(u8) { Other, Triple, Conflict }
    }

    crate::enumerate! {
        TripleItem(u8) { First, Second, Third }
    }

    impl Body for Triple {
        type Kind = TripleKind;
        const KIND: TripleKind = TripleKind::Triple;
    }

    impl Input<'_> for Triple {
        fn decode(input: &mut &[u8]) -> Option<Self> {
            Some(Self([Input::decode(input)?, Input::decode(input)?, Input::decode(input)?]))
        }
    }

    impl Output for Triple {
        fn encode(&self, output: &mut Vec<u8>) {
            self.0.concat().iter().for_each(|byte| byte.encode(output));
        }
    }

    impl Merge for Triple {
        type Item = TripleItem;
        const CONFLICT: TripleKind = TripleKind::Conflict;

        fn merge(
            ancestor: Option<&Self>,
            local: &Self,
            remote: &Self,
            mut choose: impl FnMut(TripleItem) -> Side,
        ) -> Self {
            Self(array::from_fn(|field| {
                let read = |triple: &Self| triple.0[field];
                select(ancestor.map(read), read(local), read(remote), || {
                    choose(TripleItem::LIST[field])
                })
            }))
        }
    }

    type Token = (Identifier, usize, [u8; 2]);

    fn tokens(identifier: Identifier, triple: &Triple) -> impl Iterator<Item = Token> {
        triple
            .0
            .into_iter()
            .enumerate()
            .filter(|(_, token)| *token != [0; 2])
            .map(move |(field, token)| (identifier, field, token))
    }

    fn read_triple(identifier: Identifier, payload: Option<&[u8]>) -> Option<Record<Triple>> {
        parse(&[&[1], &identifier.0[..], payload?].concat())
    }

    struct Values {
        written:  BTreeSet<Token>,
        replaced: BTreeSet<Token>,
    }

    impl Scenario for Values {
        fn edit(
            &mut self,
            rng: &mut Rng,
            _: usize,
            step: usize,
            content: Option<&[u8]>,
        ) -> Option<Vec<u8>> {
            if rng.chance(10) {
                return None;
            }
            let mut record = read_triple(USER, content).unwrap_or_else(|| {
                let mut record = Record::new(Triple([[0; 2]; FIELDS]));
                record.head.stamp(0);
                record
            });
            record.0[rng.below(FIELDS)] = (step as u16 + 1).to_le_bytes();
            record.head.touch(1000 * rng.below(STEPS) as u64);
            Some(record.to_bytes()[17..].to_vec())
        }

        fn commit(&mut self, identifier: Identifier, before: Option<&[u8]>, after: Option<&[u8]>) {
            let read = |payload| -> BTreeSet<Token> {
                read_triple(identifier, payload)
                    .iter()
                    .flat_map(|record| tokens(identifier, record))
                    .collect()
            };
            let (before, after) = (read(before), read(after));
            self.replaced.extend(before.difference(&after));
            self.written.extend(after.difference(&before));
        }

        fn merge(
            &self,
            ancestor: Option<&[u8]>,
            local: Option<&[u8]>,
            remote: Option<&[u8]>,
        ) -> Merged {
            object::merge::<Triple>(ancestor, local, remote, 0).unwrap()
        }
    }

    #[test]
    fn a_saved_value_no_one_replaced_is_held_by_the_server_or_by_a_conflict() {
        seeds(|seed| {
            let mut scenario = Values { written: BTreeSet::new(), replaced: BTreeSet::new() };
            let mut held: BTreeSet<Token> = BTreeSet::new();
            for (identifier, bytes) in simulate(seed, HARSH, &mut scenario) {
                if let Some(record) = parse::<Record<Triple>>(&bytes) {
                    held.extend(tokens(identifier, &record));
                    continue;
                }
                let conflict = parse::<Record<Conflict<Triple>>>(&bytes).unwrap();
                if let Some(alternative) = &conflict.alternative {
                    held.extend(tokens(conflict.subject, alternative).filter(|(_, field, _)| {
                        conflict.items.contains(&TripleItem::LIST[*field])
                    }));
                }
            }
            let gone: Vec<&Token> = scenario
                .written
                .difference(&scenario.replaced)
                .filter(|token| !held.contains(*token))
                .collect();
            assert_eq!(gone, Vec::<&Token>::new(), "seed {seed}");
        });
    }
}
