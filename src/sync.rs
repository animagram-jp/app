use alloc::{collections::BTreeMap, vec::Vec};
use core::{
    ops::FnMut,
    option::Option::{self, None, Some},
    primitive::{bool, u64},
    result::Result::{self, Err, Ok},
};

use crate::{
    Output,
    bit::Zero,
    object::Identifier,
    server::sync::{
        CIPHERTEXT_SIZE_MAX, Entry, Flags, Outcome, PUSH_SIZE_MAX, SyncError, decode_pull,
        decode_push,
    },
};

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Pull { since: u64 },
    Push(Vec<Entry>),
}

impl Request {
    pub fn body(&self) -> Vec<u8> {
        match self {
            Self::Pull { since } => since.to_bytes(),
            Self::Push(entries) => entries[..].to_bytes(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Settled,
    Unsettled,
}

#[derive(Clone, Debug, PartialEq)]
struct Item {
    base:    u64,
    content: Option<Vec<u8>>,
    unsent:  bool,
}

impl Item {
    fn meet(
        &mut self,
        identifier: &Identifier,
        version: u64,
        content: Option<Vec<u8>>,
        merge: &mut impl FnMut(&Identifier, Option<&[u8]>, Option<&[u8]>) -> Option<Vec<u8>>,
    ) {
        if self.unsent && self.content != content {
            let merged = merge(identifier, self.content.as_deref(), content.as_deref());
            self.unsent = merged != content;
            self.content = merged;
        } else {
            self.unsent = false;
            self.content = content;
        }
        self.base = version;
    }
}

fn content(flags: Flags, ciphertext: Vec<u8>) -> Option<Vec<u8>> {
    (!flags.is_deleted()).then_some(ciphertext)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Replica {
    since: u64,
    items: BTreeMap<Identifier, Item>,
}

impl Replica {
    pub const fn new() -> Self {
        Self { since: 0, items: BTreeMap::new() }
    }

    pub const fn since(&self) -> u64 {
        self.since
    }

    pub fn base(&self, identifier: &Identifier) -> u64 {
        self.items.get(identifier).map_or(0, |item| item.base)
    }

    pub fn get(&self, identifier: &Identifier) -> Option<&[u8]> {
        self.items.get(identifier)?.content.as_deref()
    }

    pub fn identifiers(&self) -> impl Iterator<Item = &Identifier> {
        self.items.keys()
    }

    pub fn is_unsent(&self) -> bool {
        self.items.values().any(|item| item.unsent)
    }

    pub fn set(
        &mut self,
        identifier: Identifier,
        content: Option<Vec<u8>>,
    ) -> Result<(), SyncError> {
        let size = content.as_ref().map_or(0, Vec::len);
        if size > CIPHERTEXT_SIZE_MAX {
            return Err(SyncError::Ciphertext(size));
        }
        let base = self.base(&identifier);
        self.items.insert(identifier, Item { base, content, unsent: true });
        Ok(())
    }

    pub fn request(&self) -> Request {
        let mut size = 0;
        let entries: Vec<Entry> = self
            .items
            .iter()
            .filter(|(_, item)| item.unsent)
            .map(|(identifier, item)| Entry {
                identifier: *identifier,
                base:       item.base,
                flags:      match item.content {
                    Some(_) => Flags::ZERO,
                    None => Flags::tombstone(),
                },
                ciphertext: item.content.clone().unwrap_or(Vec::new()),
            })
            .take_while(|entry| {
                size += entry.size();
                size <= PUSH_SIZE_MAX
            })
            .collect();
        if entries.is_empty() {
            Request::Pull { since: self.since }
        } else {
            Request::Push(entries)
        }
    }

    pub fn respond(
        &mut self,
        request: &Request,
        body: &[u8],
        mut merge: impl FnMut(&Identifier, Option<&[u8]>, Option<&[u8]>) -> Option<Vec<u8>>,
    ) -> Option<Standing> {
        let input = &mut { body };
        let more = match request {
            Request::Pull { .. } => {
                let (_, records, more) = decode_pull(input)?;
                if !input.is_empty() {
                    return None;
                }
                for record in records {
                    self.since = self.since.max(record.version);
                    let content = content(record.flags, record.ciphertext);
                    match self.items.get_mut(&record.identifier) {
                        Some(item) if record.version <= item.base => {}
                        Some(item) => {
                            item.meet(&record.identifier, record.version, content, &mut merge)
                        }
                        None => {
                            self.items.insert(
                                record.identifier,
                                Item { base: record.version, content, unsent: false },
                            );
                        }
                    }
                }
                more
            }
            Request::Push(entries) => {
                let (_, outcomes) = decode_push(input, entries)?;
                if !input.is_empty() {
                    return None;
                }
                for (entry, outcome) in entries.iter().zip(outcomes) {
                    let Some(item) = self.items.get_mut(&entry.identifier) else { continue };
                    match outcome {
                        Outcome::Accepted(version) => {
                            let sent = content(entry.flags, entry.ciphertext.clone());
                            item.unsent = item.content != sent;
                            item.base = version;
                        }
                        Outcome::Conflict(record) if record.version == 0 => item.base = 0,
                        Outcome::Conflict(record) => item.meet(
                            &entry.identifier,
                            record.version,
                            content(record.flags, record.ciphertext),
                            &mut merge,
                        ),
                    }
                }
                true
            }
        };
        Some(if more || self.is_unsent() { Standing::Unsettled } else { Standing::Settled })
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::{
        event::BODY_SIZE_MAX,
        server::sync::{Record, encode_pull, encode_push},
    };

    fn identifier(number: u8) -> Identifier {
        let mut identifier = Identifier::ZERO;
        identifier.0.fill(number);
        identifier
    }

    fn greater(_: &Identifier, local: Option<&[u8]>, remote: Option<&[u8]>) -> Option<Vec<u8>> {
        local.max(remote).map(<[u8]>::to_vec)
    }

    fn unreachable(_: &Identifier, _: Option<&[u8]>, _: Option<&[u8]>) -> Option<Vec<u8>> {
        panic!("merge is not expected")
    }

    fn record(number: u8, version: u64, content: Option<&[u8]>) -> Record {
        Record {
            identifier: identifier(number),
            version,
            flags: if content.is_some() { Flags::ZERO } else { Flags::tombstone() },
            ciphertext: content.unwrap_or(&[]).to_vec(),
        }
    }

    #[test]
    fn a_replica_pushes_what_is_unsent_and_pulls_otherwise() {
        let mut replica = Replica::new();
        assert_eq!(replica.request(), Request::Pull { since: 0 });
        replica.set(identifier(1), Some(b"a".to_vec())).unwrap();
        replica.set(identifier(2), None).unwrap();
        let request = replica.request();
        let Request::Push(entries) = &request else { panic!("{request:?}") };
        assert_eq!(
            entries[..],
            [
                Entry {
                    identifier: identifier(1),
                    base:       0,
                    flags:      Flags::ZERO,
                    ciphertext: b"a".to_vec(),
                },
                Entry {
                    identifier: identifier(2),
                    base:       0,
                    flags:      Flags::tombstone(),
                    ciphertext: vec![],
                },
            ]
        );
        let body = encode_push(2, &[Outcome::Accepted(1), Outcome::Accepted(2)]);
        assert_eq!(replica.respond(&request, &body, unreachable), Some(Standing::Unsettled));
        assert_eq!((replica.base(&identifier(1)), replica.base(&identifier(2))), (1, 2));
        assert_eq!(replica.request(), Request::Pull { since: 0 });
        let body =
            encode_pull(2, &[record(1, 1, Some(b"a".as_slice())), record(2, 2, None)], false);
        assert_eq!(
            replica.respond(&Request::Pull { since: 0 }, &body, unreachable),
            Some(Standing::Settled)
        );
        assert_eq!(replica.request(), Request::Pull { since: 2 });
    }

    #[test]
    fn at_most_the_push_size_is_pushed_at_once() {
        let mut replica = Replica::new();
        for number in 0..5 {
            replica.set(identifier(number), Some(vec![number; 20000])).unwrap();
        }
        let request = replica.request();
        let Request::Push(entries) = &request else { panic!() };
        assert_eq!(entries.len(), 3);
        assert!(request.body().len() <= BODY_SIZE_MAX);

        let mut replica = Replica::new();
        replica.set(identifier(1), Some(vec![1; CIPHERTEXT_SIZE_MAX])).unwrap();
        let request = replica.request();
        assert!(matches!(&request, Request::Push(entries) if entries.len() == 1));
        assert!(request.body().len() <= BODY_SIZE_MAX);
    }

    #[test]
    fn content_over_the_ciphertext_size_is_refused() {
        let mut replica = Replica::new();
        assert_eq!(
            replica.set(identifier(1), Some(vec![0; CIPHERTEXT_SIZE_MAX + 1])),
            Err(SyncError::Ciphertext(CIPHERTEXT_SIZE_MAX + 1))
        );
        assert!(!replica.is_unsent());
        assert_eq!(replica.set(identifier(1), Some(vec![0; CIPHERTEXT_SIZE_MAX])), Ok(()));
    }

    #[test]
    fn a_push_whose_response_was_lost_settles_without_a_merge() {
        let mut replica = Replica::new();
        replica.set(identifier(1), Some(b"a".to_vec())).unwrap();
        let request = replica.request();
        let body = encode_push(7, &[Outcome::Conflict(record(1, 7, Some(b"a".as_slice())))]);
        assert_eq!(replica.respond(&request, &body, unreachable), Some(Standing::Unsettled));
        assert_eq!((replica.base(&identifier(1)), replica.is_unsent()), (7, false));
    }

    #[test]
    fn content_that_changed_while_its_push_was_under_way_stays_unsent() {
        let mut replica = Replica::new();
        replica.set(identifier(1), Some(b"a".to_vec())).unwrap();
        let request = replica.request();
        replica.set(identifier(1), Some(b"b".to_vec())).unwrap();
        let body = encode_push(1, &[Outcome::Accepted(1)]);
        replica.respond(&request, &body, unreachable).unwrap();
        let Request::Push(entries) = replica.request() else { panic!() };
        assert_eq!((entries[0].base, &entries[0].ciphertext[..]), (1, &b"b"[..]));
    }

    #[test]
    fn a_conflict_is_merged_and_the_merged_content_is_pushed_on_the_remote_version() {
        let mut replica = Replica::new();
        replica.set(identifier(1), Some(b"b".to_vec())).unwrap();
        let request = replica.request();
        let body = encode_push(4, &[Outcome::Conflict(record(1, 4, Some(b"a".as_slice())))]);
        replica.respond(&request, &body, greater).unwrap();
        let Request::Push(entries) = replica.request() else { panic!() };
        assert_eq!((entries[0].base, &entries[0].ciphertext[..]), (4, &b"b"[..]));

        let mut replica = Replica::new();
        replica.set(identifier(1), Some(b"a".to_vec())).unwrap();
        let request = replica.request();
        let body = encode_push(4, &[Outcome::Conflict(record(1, 4, Some(b"b".as_slice())))]);
        replica.respond(&request, &body, greater).unwrap();
        assert_eq!((replica.get(&identifier(1)), replica.is_unsent()), (Some(&b"b"[..]), false));
    }

    #[test]
    fn a_record_the_server_does_not_hold_is_pushed_again_on_no_version() {
        let mut replica = Replica::new();
        let body = encode_pull(3, &[record(1, 3, Some(b"a".as_slice()))], false);
        replica.respond(&Request::Pull { since: 0 }, &body, unreachable).unwrap();
        replica.set(identifier(1), Some(b"b".to_vec())).unwrap();
        let request = replica.request();
        let body = encode_push(0, &[Outcome::Conflict(record(1, 0, None))]);
        replica.respond(&request, &body, unreachable).unwrap();
        let Request::Push(entries) = replica.request() else { panic!() };
        assert_eq!((entries[0].base, &entries[0].ciphertext[..]), (0, &b"b"[..]));
    }

    #[test]
    fn a_pulled_record_no_newer_than_the_base_is_passed_over() {
        let mut replica = Replica::new();
        replica.set(identifier(1), Some(b"a".to_vec())).unwrap();
        let request = replica.request();
        replica.respond(&request, &encode_push(5, &[Outcome::Accepted(5)]), unreachable).unwrap();
        replica.set(identifier(1), Some(b"b".to_vec())).unwrap();
        let body = encode_pull(5, &[record(1, 5, Some(b"a".as_slice()))], false);
        assert_eq!(
            replica.respond(&Request::Pull { since: 0 }, &body, unreachable),
            Some(Standing::Unsettled)
        );
        assert_eq!((replica.get(&identifier(1)), replica.since()), (Some(&b"b"[..]), 5));
    }

    #[test]
    fn entries_a_push_response_leaves_out_stay_unsent() {
        let mut replica = Replica::new();
        replica.set(identifier(1), Some(b"a".to_vec())).unwrap();
        replica.set(identifier(2), Some(b"b".to_vec())).unwrap();
        let request = replica.request();
        assert!(matches!(&request, Request::Push(entries) if entries.len() == 2));
        assert_eq!(
            replica.respond(&request, &encode_push(1, &[Outcome::Accepted(1)]), unreachable),
            Some(Standing::Unsettled)
        );
        assert_eq!((replica.base(&identifier(1)), replica.base(&identifier(2))), (1, 0));
        let Request::Push(entries) = replica.request() else { panic!() };
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].identifier, identifier(2));
    }

    #[test]
    fn a_body_that_does_not_decode_changes_nothing() {
        let mut replica = Replica::new();
        replica.set(identifier(1), Some(b"a".to_vec())).unwrap();
        let before = replica.clone();
        let request = replica.request();
        let body = encode_push(1, &[Outcome::Accepted(1)]);
        assert_eq!(replica.respond(&request, &body[..body.len() - 1], unreachable), None);
        assert_eq!(replica.respond(&request, &encode_push(1, &[]), unreachable), None);
        let surplus = encode_push(2, &[Outcome::Accepted(1), Outcome::Accepted(2)]);
        assert_eq!(replica.respond(&request, &surplus, unreachable), None);
        assert_eq!(replica.respond(&Request::Pull { since: 0 }, &[1, 2, 3], unreachable), None);
        let mut body = encode_push(1, &[Outcome::Accepted(1)]);
        body.push(0);
        assert_eq!(replica.respond(&request, &body, unreachable), None);
        assert_eq!(replica, before);
    }
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
mod simulation {
    use alloc::{boxed::Box, collections::BTreeSet, format, string::String, vec::Vec};
    use std::env;

    use super::*;
    use crate::{
        Input, Rng, VERSION,
        file_store::{self, FileStore, MemoryRoot, MemoryStore},
        server::sync::{Collection, PULL_SIZE_MAX, encode_pull, encode_push},
    };

    const IDENTIFIERS: usize = 6;
    const STEPS: usize = 400;
    const ROUNDS_MAX: usize = 64;

    fn identifier(number: u8) -> Identifier {
        let mut identifier = Identifier::ZERO;
        identifier.0.fill(number);
        identifier
    }

    fn greater(_: &Identifier, local: Option<&[u8]>, remote: Option<&[u8]>) -> Option<Vec<u8>> {
        local.max(remote).map(<[u8]>::to_vec)
    }

    fn serve(
        collection: &mut Collection<MemoryStore>,
        request: &Request,
        budget: usize,
    ) -> Vec<u8> {
        let body = request.body();
        let input = &mut &body[..];
        let response = match request {
            Request::Pull { .. } => {
                let (records, more) = collection.pull(Input::decode(input).unwrap(), budget);
                encode_pull(collection.head(), &records, more)
            }
            Request::Push(_) => {
                let entries = Vec::<Entry>::decode(input).unwrap();
                let outcomes = collection.push(&entries).unwrap();
                collection.save().unwrap();
                encode_push(collection.head(), &outcomes)
            }
        };
        assert!(input.is_empty());
        response
    }

    fn view(replica: &Replica) -> Vec<(Identifier, u64, Option<Vec<u8>>)> {
        replica
            .identifiers()
            .map(|identifier| {
                (*identifier, replica.base(identifier), replica.get(identifier).map(<[u8]>::to_vec))
            })
            .collect()
    }

    type Merge = fn(&Identifier, Option<&[u8]>, Option<&[u8]>) -> Option<Vec<u8>>;
    type View = Vec<(Identifier, u64, Option<Vec<u8>>)>;

    fn simulate(
        seed: u64,
        devices: usize,
        loss: u64,
        merge: Merge,
        mut edit: impl FnMut(&mut Rng, usize, Identifier, Option<&[u8]>) -> Option<Vec<u8>>,
    ) -> View {
        let root_path = MemoryRoot::new();
        let mut rng = Rng::new(seed);
        let store_identifier = file_store::Identifier {
            name:    Box::leak(format!("user/1/replicas_{devices}_{loss}_{seed}").into_boxed_str()),
            version: VERSION,
        };
        let mut collection = Collection::new(
            MemoryStore::handles(&root_path, store_identifier.name, store_identifier.version)
                .1
                .and_then(MemoryStore::new)
                .unwrap(),
        )
        .unwrap();
        let mut replicas: Vec<Replica> = (0..devices).map(|_| Replica::new()).collect();
        let mut flights: Vec<Option<(Request, Vec<u8>)>> = (0..devices).map(|_| None).collect();

        for step in 0..STEPS {
            let device = rng.below(devices);
            let replica = &mut replicas[device];
            if rng.chance(45) {
                let identifier = identifier(rng.below(IDENTIFIERS) as u8);
                let content = edit(&mut rng, step, identifier, replica.get(&identifier));
                replica.set(identifier, content).unwrap();
            } else if let Some((request, response)) = flights[device].take() {
                if !rng.chance(loss) {
                    replica.respond(&request, &response, merge).unwrap();
                }
            } else {
                let request = replica.request();
                if !rng.chance(loss) {
                    let budget = if rng.chance(50) { PULL_SIZE_MAX } else { 1 + rng.below(80) };
                    let response = serve(&mut collection, &request, budget);
                    flights[device] = Some((request, response));
                }
            }
            if rng.chance(5) {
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
        for (replica, flight) in replicas.iter_mut().zip(flights) {
            if let Some((request, response)) = flight {
                replica.respond(&request, &response, merge).unwrap();
            }
        }

        let mut rounds = 0;
        loop {
            let head = collection.head();
            for replica in &mut replicas {
                let mut exchanges = 0;
                loop {
                    let request = replica.request();
                    let response = serve(&mut collection, &request, PULL_SIZE_MAX);
                    if replica.respond(&request, &response, merge) == Some(Standing::Settled) {
                        break;
                    }
                    exchanges += 1;
                    assert!(exchanges < ROUNDS_MAX, "seed {seed}: a replica does not settle");
                }
            }
            if collection.head() == head {
                break;
            }
            rounds += 1;
            assert!(rounds < ROUNDS_MAX, "seed {seed}: the replicas do not settle");
        }

        let (records, more) = collection.pull(0, usize::MAX);
        assert!(!more, "seed {seed}");
        let mut server: View = records
            .into_iter()
            .map(|record| {
                (record.identifier, record.version, content(record.flags, record.ciphertext))
            })
            .collect();
        server.sort();
        for (device, replica) in replicas.iter().enumerate() {
            assert!(!replica.is_unsent(), "seed {seed} device {device}: unsent content remains");
            assert_eq!(replica.since(), collection.head(), "seed {seed} device {device}");
            assert_eq!(replica.request(), Request::Pull { since: collection.head() });
            assert_eq!(view(replica), server, "seed {seed} device {device}");
        }
        for replica in &replicas[1..] {
            assert_eq!(view(replica), view(&replicas[0]), "seed {seed}");
        }
        server
    }

    fn seeds(simulate: impl Fn(u64)) {
        match env::var("SEED").ok().map(|seed: String| seed.parse().unwrap()) {
            Some(seed) => simulate(seed),
            None => (0..200).for_each(simulate),
        }
    }

    #[test]
    fn replicas_settle_on_what_the_server_holds_after_lost_requests_and_responses() {
        seeds(|seed| {
            simulate(seed, 3, 15, greater, |rng, _, _, _| {
                let length = rng.below(8);
                (!rng.chance(20)).then(|| rng.bytes(length))
            });
        });
    }

    fn union(_: &Identifier, local: Option<&[u8]>, remote: Option<&[u8]>) -> Option<Vec<u8>> {
        let tokens: BTreeSet<[u8; 2]> = [local, remote]
            .into_iter()
            .flatten()
            .flat_map(|content| content.as_chunks::<2>().0)
            .copied()
            .collect();
        Some(tokens.into_iter().flatten().collect())
    }

    #[test]
    fn no_content_a_replica_set_is_lost_when_the_merge_keeps_both_sides() {
        seeds(|seed| {
            let mut added: BTreeMap<Identifier, Vec<u8>> = BTreeMap::new();
            let server = simulate(seed, 3, 15, union, |_, step, identifier, content| {
                let token = (step as u16).to_le_bytes();
                let all =
                    union(&identifier, added.get(&identifier).map(Vec::as_slice), Some(&token));
                added.insert(identifier, all.unwrap());
                union(&identifier, content, Some(&token))
            });
            let held: BTreeMap<Identifier, Vec<u8>> = server
                .into_iter()
                .map(|(identifier, _, content)| (identifier, content.unwrap()))
                .collect();
            assert_eq!(held, added, "seed {seed}");
        });
    }

    fn unreachable(_: &Identifier, _: Option<&[u8]>, _: Option<&[u8]>) -> Option<Vec<u8>> {
        panic!("merge is not expected")
    }

    #[test]
    fn a_lone_replica_whose_exchanges_all_arrive_never_merges_and_the_server_holds_its_last_content()
     {
        seeds(|seed| {
            let mut last: BTreeMap<Identifier, Option<Vec<u8>>> = BTreeMap::new();
            let server = simulate(seed, 1, 0, unreachable, |rng, _, identifier, _| {
                let length = rng.below(8);
                let content = (!rng.chance(20)).then(|| rng.bytes(length));
                last.insert(identifier, content.clone());
                content
            });
            let held: BTreeMap<Identifier, Option<Vec<u8>>> =
                server.into_iter().map(|(identifier, _, content)| (identifier, content)).collect();
            assert_eq!(held, last, "seed {seed}");
        });
    }
}
