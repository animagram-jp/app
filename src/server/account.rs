use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::{
    fmt::{self, Display, Formatter},
    iter::Iterator,
    option::Option::{self, None, Some},
    primitive::{str, u8, u16, u32, u64, usize},
    result::Result::{self, Err, Ok},
};

use crate::{
    Input, Output, WireError,
    credential::{self, CredentialError, IDENTITY_MAX, Key, PASSKEY_PROTOCOL, PROTOCOL},
    file_store::{FileStore, FileStoreError},
    object::{self, Body, Identifier, Record},
    server::{Principal, event::Credential},
};

pub const WRAPPED_ROOT_MIN: usize = 48;
pub const WRAPPED_ROOT_MAX: usize = 256;
pub const WRAPPER_MAX: usize = 16;

#[derive(Debug, PartialEq)]
pub enum AccountError {
    Email(CredentialError),
    Protocol(u8),
    WrappedRoot(usize),
    NotAllowed,
    AlreadyRegistered,
    Unauthorized,
    Record(u32),
    Store(String),
    Identity(usize),
    Full,
}

impl Display for AccountError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl WireError for AccountError {
    fn identifiers(&self, path: &mut Vec<u16>) {
        match self {
            AccountError::Email(error) => {
                path.push(1);
                error.identifiers(path);
            }
            AccountError::Protocol(_) => path.push(2),
            AccountError::WrappedRoot(_) => path.push(3),
            AccountError::NotAllowed => path.push(4),
            AccountError::AlreadyRegistered => path.push(5),
            AccountError::Unauthorized => path.push(6),
            AccountError::Record(_) => path.push(7),
            AccountError::Store(_) => path.push(8),
            AccountError::Identity(_) => path.push(9),
            AccountError::Full => path.push(10),
        }
    }

    fn detail(&self) -> String {
        match self {
            AccountError::Email(error) => error.detail(),
            AccountError::Store(message) => message.clone(),
            AccountError::Record(id) => format!("account record {id}"),
            other => other.to_string(),
        }
    }
}

impl From<FileStoreError> for AccountError {
    fn from(error: FileStoreError) -> Self {
        AccountError::Store(error.detail())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Wrapper {
    pub protocol:     u8,
    pub identity:     Vec<u8>,
    pub verifier:     Key,
    pub wrapped_root: Vec<u8>,
    pub created:      u64,
}

impl Output for Wrapper {
    fn encode(&self, output: &mut Vec<u8>) {
        self.protocol.encode(output);
        self.identity.encode(output);
        self.verifier.encode(output);
        self.wrapped_root.encode(output);
        self.created.encode(output);
    }
}

impl Input<'_> for Wrapper {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self {
            protocol:     Input::decode(input)?,
            identity:     Input::decode(input)?,
            verifier:     Input::decode(input)?,
            wrapped_root: Input::decode(input)?,
            created:      Input::decode(input)?,
        })
    }
}

crate::enumerate! {
    pub Kind(u8) {
        Other,
        User,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct User {
    pub email:       String,
    pub wrappers:    Vec<Wrapper>,
    pub last_device: u16,
}

impl Body for User {
    type Kind = Kind;
    const KIND: Kind = Kind::User;
}

impl Output for User {
    fn encode(&self, output: &mut Vec<u8>) {
        self.email.encode(output);
        self.wrappers.encode(output);
        self.last_device.encode(output);
    }
}

impl Input<'_> for User {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self {
            email:       Input::decode(input)?,
            wrappers:    Input::decode(input)?,
            last_device: Input::decode(input)?,
        })
    }
}

impl User {
    fn position(&self, protocol: u8, identity: &[u8]) -> Option<usize> {
        self.wrappers.iter().position(|w| {
            w.protocol == protocol && (protocol == PROTOCOL || w.identity == identity)
        })
    }
}

pub fn parse_allowlist(text: &str) -> BTreeSet<String> {
    text.lines().filter_map(|line| credential::normalize(line).ok()).collect()
}

fn check_wrapped_root(wrapped_root: &[u8]) -> Result<(), AccountError> {
    if (WRAPPED_ROOT_MIN..=WRAPPED_ROOT_MAX).contains(&wrapped_root.len()) {
        Ok(())
    } else {
        Err(AccountError::WrappedRoot(wrapped_root.len()))
    }
}

fn check_identity(credential: &Credential) -> Result<(), AccountError> {
    let length = credential.identity.len();
    match credential.protocol {
        PROTOCOL if length == 0 => Ok(()),
        PASSKEY_PROTOCOL if (1..=IDENTITY_MAX).contains(&length) => Ok(()),
        PROTOCOL | PASSKEY_PROTOCOL => Err(AccountError::Identity(length)),
        protocol => Err(AccountError::Protocol(protocol)),
    }
}

pub struct Account<S: FileStore> {
    pub(crate) store:       S,
    pub(crate) by_email:    BTreeMap<String, u32>,
    pub(crate) by_identity: BTreeMap<Vec<u8>, u32>,
    by_user:                BTreeMap<Identifier, u32>,
    dummy:                  Key,
}

impl<S: FileStore> Account<S> {
    pub fn new(store: S, pepper: &[u8]) -> Result<Self, AccountError> {
        let mut by_email = BTreeMap::new();
        let mut by_identity = BTreeMap::new();
        let mut by_user = BTreeMap::new();
        for (id, bytes) in store.range(0, u32::MAX) {
            let account =
                Record::<User>::from_bytes(bytes).map_err(|_| AccountError::Record(id))?;
            if by_user.insert(account.head.get(), id).is_some() {
                return Err(AccountError::Record(id));
            }
            for wrapper in &account.wrappers {
                if wrapper.protocol == PASSKEY_PROTOCOL {
                    by_identity.insert(wrapper.identity.clone(), id);
                }
            }
            by_email.insert(account.body.email, id);
        }
        let dummy = credential::verifier(pepper, &[0u8; credential::KEY_LENGTH]);
        Ok(Self { store, by_email, by_identity, by_user, dummy })
    }

    pub fn get(&self, user: &Identifier) -> Option<Record<User>> {
        self.store.decode(*self.by_user.get(user)?)
    }

    pub fn find(&self, email: &str) -> Option<Record<User>> {
        self.store.decode(*self.by_email.get(&credential::normalize(email).ok()?)?)
    }

    fn set(&mut self, account: &Record<User>) {
        let user = account.head.get();
        let id = match self.by_user.get(&user) {
            Some(id) => *id,
            None => self.store.issue_id(),
        };
        for wrapper in account.wrappers.iter().filter(|w| w.protocol == PASSKEY_PROTOCOL) {
            self.by_identity.insert(wrapper.identity.clone(), id);
        }
        self.by_email.insert(account.email.clone(), id);
        self.by_user.insert(user, id);
        self.store.encode(id, account);
    }

    fn wrap(
        &self,
        pepper: &[u8],
        now: u64,
        credential: &Credential,
        wrapped_root: &[u8],
    ) -> Result<Wrapper, AccountError> {
        check_identity(credential)?;
        check_wrapped_root(wrapped_root)?;
        if self.by_identity.contains_key(&credential.identity) {
            return Err(AccountError::AlreadyRegistered);
        }
        Ok(Wrapper {
            protocol:     credential.protocol,
            identity:     credential.identity.clone(),
            verifier:     credential::verifier(pepper, &credential.authentication_key),
            wrapped_root: wrapped_root.to_vec(),
            created:      now,
        })
    }

    pub fn activate(
        &mut self,
        allowlist: &BTreeSet<String>,
        pepper: &[u8],
        now: u64,
        email: &str,
        credential: &Credential,
        wrapped_root: &[u8],
    ) -> Result<Identifier, AccountError> {
        if credential.protocol != PROTOCOL {
            return Err(AccountError::Protocol(credential.protocol));
        }
        let wrapper = self.wrap(pepper, now, credential, wrapped_root)?;
        let email = credential::normalize(email).map_err(AccountError::Email)?;
        if !allowlist.contains(&email) {
            return Err(AccountError::NotAllowed);
        }
        if self.by_email.contains_key(&email) {
            return Err(AccountError::AlreadyRegistered);
        }
        let mut account =
            Record::new(User { email, wrappers: Vec::from([wrapper]), last_device: 0 });
        account.head.set(object::new_identifier(now * 1000));
        account.head.stamp(now * 1000);
        self.set(&account);
        Ok(account.head.get())
    }

    fn locate(&self, credential: &Credential) -> Option<(Record<User>, usize)> {
        let account = match credential.protocol {
            PROTOCOL => {
                core::str::from_utf8(&credential.identity).ok().and_then(|email| self.find(email))
            }
            PASSKEY_PROTOCOL => self.store.decode(*self.by_identity.get(&credential.identity)?),
            _ => None,
        }?;
        let index = account.position(credential.protocol, &credential.identity)?;
        Some((account, index))
    }

    pub fn authenticate(
        &mut self,
        pepper: &[u8],
        credential: &Credential,
    ) -> Result<(Principal, Vec<u8>), AccountError> {
        if !matches!(credential.protocol, PROTOCOL | PASSKEY_PROTOCOL) {
            return Err(AccountError::Protocol(credential.protocol));
        }
        let found = self.locate(credential);
        let stored = found
            .as_ref()
            .map_or(&self.dummy, |(account, index)| &account.wrappers[*index].verifier);
        let matched = credential::verify(pepper, &credential.authentication_key, stored);
        match found {
            Some((mut account, index)) if matched => {
                account.last_device = account.last_device.wrapping_add(1).max(1);
                self.set(&account);
                let principal =
                    Principal { user: account.head.get(), device: account.last_device };
                Ok((principal, account.body.wrappers.swap_remove(index).wrapped_root))
            }
            _ => Err(AccountError::Unauthorized),
        }
    }

    pub fn change_password(
        &mut self,
        pepper: &[u8],
        now: u64,
        user: &Identifier,
        current_key: &Key,
        next_key: &Key,
        wrapped_root: &[u8],
    ) -> Result<(), AccountError> {
        check_wrapped_root(wrapped_root)?;
        let mut account = self.get(user).ok_or(AccountError::Unauthorized)?;
        let index = account.position(PROTOCOL, &[]).ok_or(AccountError::Unauthorized)?;
        let wrapper = &mut account.wrappers[index];
        if !credential::verify(pepper, current_key, &wrapper.verifier) {
            return Err(AccountError::Unauthorized);
        }
        wrapper.verifier = credential::verifier(pepper, next_key);
        wrapper.wrapped_root = wrapped_root.to_vec();
        account.head.touch(now * 1000);
        self.set(&account);
        Ok(())
    }

    pub fn add(
        &mut self,
        pepper: &[u8],
        now: u64,
        user: &Identifier,
        credential: &Credential,
        wrapped_root: &[u8],
    ) -> Result<(), AccountError> {
        if credential.protocol != PASSKEY_PROTOCOL {
            return Err(AccountError::Protocol(credential.protocol));
        }
        let wrapper = self.wrap(pepper, now, credential, wrapped_root)?;
        let mut account = self.get(user).ok_or(AccountError::Unauthorized)?;
        if account.wrappers.len() >= WRAPPER_MAX {
            return Err(AccountError::Full);
        }
        account.wrappers.push(wrapper);
        account.head.touch(now * 1000);
        self.set(&account);
        Ok(())
    }

    pub fn save(&mut self) -> Result<(), AccountError> {
        Ok(self.store.save()?)
    }

    pub fn compact(&mut self) -> Result<(), AccountError> {
        Ok(self.store.compact()?)
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::{
        FrameError, VERSION,
        bit::Zero,
        file_store::{self, MemoryRoot, MemoryStore},
        object::{Created, Modified},
        time::{Zone, from_unix_timestamp_in_ms},
    };

    const PEPPER: &[u8] = b"pepper pepper pepper pepper pepper";
    const ROOT: [u8; 72] = [7u8; 72];
    const PASSKEY_ROOT: [u8; 72] = [8u8; 72];

    fn allowlist() -> BTreeSet<String> {
        parse_allowlist("Alice@Example.jp\n\nnot an email\n bob@example.jp \n")
    }

    fn password(key: Key) -> Credential {
        Credential {
            protocol:           PROTOCOL,
            identity:           Vec::new(),
            authentication_key: key,
        }
    }

    fn login(email: &str, key: Key) -> Credential {
        Credential {
            protocol:           PROTOCOL,
            identity:           email.as_bytes().to_vec(),
            authentication_key: key,
        }
    }

    fn passkey(identity: u8, key: Key) -> Credential {
        Credential {
            protocol:           PASSKEY_PROTOCOL,
            identity:           vec![identity; 16],
            authentication_key: key,
        }
    }

    fn at(now: i64) -> Modified {
        Modified(from_unix_timestamp_in_ms(now * 1000, Zone::ZERO))
    }

    fn open(name: &'static str) -> Account<MemoryStore> {
        let root_path = MemoryRoot::new();
        Account::new(
            MemoryStore::handles(&root_path, name, VERSION).1.and_then(MemoryStore::new).unwrap(),
            PEPPER,
        )
        .unwrap()
    }

    #[test]
    fn parse_allow_normalizes_addresses() {
        let allowlist = allowlist();
        assert_eq!(allowlist.len(), 2);
        assert!(allowlist.contains("alice@example.jp"));
        assert!(allowlist.contains("bob@example.jp"));
    }

    #[test]
    fn a_record_round_trips_through_the_wire() {
        let wrapper = |protocol: u8, identity: Vec<u8>| Wrapper {
            protocol,
            identity,
            verifier: [3u8; 32],
            wrapped_root: ROOT.to_vec(),
            created: 10,
        };
        let mut account = Record::new(User {
            email:       "alice@example.jp".to_string(),
            wrappers:    vec![
                wrapper(PROTOCOL, Vec::new()),
                wrapper(PASSKEY_PROTOCOL, vec![1; 16]),
            ],
            last_device: 4,
        });
        account.head.stamp(10_000);
        let bytes = account.to_bytes();
        assert_eq!(Record::<User>::from_bytes(&bytes), Ok(account.clone()));
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(Record::<User>::from_bytes(&longer), Err(FrameError::Decode));
        assert_eq!(Record::<User>::from_bytes(&bytes[..10]), Err(FrameError::Decode));
    }

    #[test]
    fn activate_enforces_protocol_identity_allow_list_and_uniqueness() {
        let mut accounts = open("account");
        let allowlist = allowlist();
        let key = [1u8; 32];
        let mut unknown = password(key);
        unknown.protocol = 9;
        assert_eq!(
            accounts.activate(&allowlist, PEPPER, 1, "alice@example.jp", &unknown, &ROOT),
            Err(AccountError::Protocol(9))
        );
        assert_eq!(
            accounts.activate(&allowlist, PEPPER, 1, "alice@example.jp", &login("x", key), &ROOT),
            Err(AccountError::Identity(1))
        );
        assert_eq!(
            accounts.activate(&allowlist, PEPPER, 1, "alice@example.jp", &passkey(1, key), &ROOT),
            Err(AccountError::Protocol(PASSKEY_PROTOCOL))
        );
        assert_eq!(
            accounts.activate(&allowlist, PEPPER, 1, "alice@example.jp", &password(key), &[0; 10]),
            Err(AccountError::WrappedRoot(10))
        );
        assert_eq!(
            accounts.activate(&allowlist, PEPPER, 1, "carol@example.jp", &password(key), &ROOT),
            Err(AccountError::NotAllowed)
        );
        assert_eq!(
            accounts.activate(&allowlist, PEPPER, 1, "alice", &password(key), &ROOT),
            Err(AccountError::Email(CredentialError::Email))
        );
        let user =
            accounts.activate(&allowlist, PEPPER, 1, " ALICE@example.jp", &password(key), &ROOT);
        let user = user.unwrap();
        assert_ne!(user, Identifier::ZERO);
        assert_eq!(
            accounts.activate(&allowlist, PEPPER, 2, "alice@example.jp", &password(key), &ROOT),
            Err(AccountError::AlreadyRegistered)
        );
        assert_eq!(accounts.find("Alice@Example.JP"), accounts.get(&user));
        assert_eq!(accounts.by_email.len(), 1);
        assert!(accounts.by_identity.is_empty());
    }

    #[test]
    fn authenticate_normalizes_the_address_and_rejects_every_mismatch() {
        let mut accounts = open("account");
        let key = [1u8; 32];
        let user = accounts
            .activate(&allowlist(), PEPPER, 1, "alice@example.jp", &password(key), &ROOT)
            .unwrap();

        let first = accounts.authenticate(PEPPER, &login("alice@example.jp", key)).unwrap();
        assert_eq!(first, (Principal { user, device: 1 }, ROOT.to_vec()));
        let second = accounts.authenticate(PEPPER, &login("Alice@example.jp ", key)).unwrap();
        assert_eq!(second.0.device, 2);

        for (pepper, credential) in [
            (PEPPER, login("alice@example.jp", [2u8; 32])),
            (PEPPER, login("nobody@example.jp", key)),
            (b"other".as_slice(), login("alice@example.jp", key)),
            (PEPPER, login("", key)),
            (
                PEPPER,
                Credential {
                    protocol:           PROTOCOL,
                    identity:           vec![0xff],
                    authentication_key: key,
                },
            ),
            (PEPPER, passkey(1, key)),
        ] {
            assert_eq!(
                accounts.authenticate(pepper, &credential),
                Err(AccountError::Unauthorized),
                "{credential:?}"
            );
        }
        let mut unknown = login("alice@example.jp", key);
        unknown.protocol = 3;
        assert_eq!(accounts.authenticate(PEPPER, &unknown), Err(AccountError::Protocol(3)));
    }

    #[test]
    fn a_passkey_authenticates_by_its_identity_alone() {
        let mut accounts = open("account");
        let key = [4u8; 32];
        let user = accounts
            .activate(&allowlist(), PEPPER, 1, "bob@example.jp", &password([1u8; 32]), &ROOT)
            .unwrap();
        accounts.add(PEPPER, 1, &user, &passkey(1, key), &PASSKEY_ROOT).unwrap();
        assert_eq!(
            accounts.authenticate(PEPPER, &passkey(1, key)),
            Ok((Principal { user, device: 1 }, PASSKEY_ROOT.to_vec()))
        );
        assert_eq!(
            accounts.authenticate(PEPPER, &passkey(2, key)),
            Err(AccountError::Unauthorized)
        );
        assert_eq!(
            accounts.authenticate(PEPPER, &passkey(1, [5u8; 32])),
            Err(AccountError::Unauthorized)
        );
        assert_eq!(
            accounts.authenticate(PEPPER, &login("bob@example.jp", key)),
            Err(AccountError::Unauthorized)
        );
    }

    #[test]
    fn add_attaches_passkeys_up_to_the_limit_each_opening_its_own_wrapped_root() {
        let mut accounts = open("account");
        let key = [1u8; 32];
        let alice = accounts
            .activate(&allowlist(), PEPPER, 1, "alice@example.jp", &password(key), &ROOT)
            .unwrap();
        let bob = accounts
            .activate(&allowlist(), PEPPER, 1, "bob@example.jp", &password(key), &ROOT)
            .unwrap();
        accounts.add(PEPPER, 1, &bob, &passkey(9, key), &ROOT).unwrap();
        let mut empty = passkey(1, key);
        empty.identity.clear();
        assert_eq!(accounts.add(PEPPER, 2, &alice, &empty, &ROOT), Err(AccountError::Identity(0)));
        let mut long = passkey(1, key);
        long.identity = vec![1; IDENTITY_MAX + 1];
        assert_eq!(
            accounts.add(PEPPER, 2, &alice, &long, &ROOT),
            Err(AccountError::Identity(IDENTITY_MAX + 1))
        );

        assert_eq!(
            accounts.add(PEPPER, 2, &alice, &password([2u8; 32]), &PASSKEY_ROOT),
            Err(AccountError::Protocol(PROTOCOL))
        );
        assert_eq!(
            accounts.add(PEPPER, 2, &alice, &passkey(9, key), &PASSKEY_ROOT),
            Err(AccountError::AlreadyRegistered)
        );
        assert_eq!(
            accounts.add(PEPPER, 2, &Identifier::ZERO, &passkey(1, key), &PASSKEY_ROOT),
            Err(AccountError::Unauthorized)
        );
        accounts.add(PEPPER, 2, &alice, &passkey(1, [6u8; 32]), &PASSKEY_ROOT).unwrap();
        assert_eq!(
            accounts.authenticate(PEPPER, &passkey(1, [6u8; 32])),
            Ok((Principal { user: alice, device: 1 }, PASSKEY_ROOT.to_vec()))
        );
        assert_eq!(
            accounts.authenticate(PEPPER, &login("alice@example.jp", key)),
            Ok((Principal { user: alice, device: 2 }, ROOT.to_vec()))
        );
        for identity in 20..18 + WRAPPER_MAX as u8 {
            accounts.add(PEPPER, 3, &alice, &passkey(identity, key), &PASSKEY_ROOT).unwrap();
        }
        assert_eq!(accounts.get(&alice).unwrap().wrappers.len(), WRAPPER_MAX);
        assert_eq!(
            accounts.add(PEPPER, 3, &alice, &passkey(100, key), &PASSKEY_ROOT),
            Err(AccountError::Full)
        );
        assert_eq!(accounts.get(&alice).unwrap().head.get::<Modified>(), at(3));
    }

    #[test]
    fn the_dummy_verifier_never_matches_a_zero_key() {
        let mut accounts = open("account_decoy_never_matches_zero_key");
        assert_eq!(
            accounts.authenticate(PEPPER, &login("nobody@example.jp", [0u8; 32])),
            Err(AccountError::Unauthorized)
        );
        assert_eq!(
            accounts.authenticate(PEPPER, &passkey(1, [0u8; 32])),
            Err(AccountError::Unauthorized)
        );
    }

    #[test]
    fn change_password_replaces_only_the_password_wrapper() {
        let mut accounts = open("account");
        let old = [1u8; 32];
        let new = [2u8; 32];
        let user = accounts
            .activate(&allowlist(), PEPPER, 1, "bob@example.jp", &password(old), &ROOT)
            .unwrap();
        accounts.add(PEPPER, 1, &user, &passkey(1, old), &PASSKEY_ROOT).unwrap();
        assert_eq!(
            accounts.change_password(PEPPER, 5, &user, &new, &new, &[9u8; 72]),
            Err(AccountError::Unauthorized)
        );
        assert_eq!(
            accounts.change_password(PEPPER, 5, &user, &old, &new, &[9u8; 300]),
            Err(AccountError::WrappedRoot(300))
        );
        assert_eq!(
            accounts.change_password(PEPPER, 5, &Identifier::ZERO, &old, &new, &[9u8; 72]),
            Err(AccountError::Unauthorized)
        );
        accounts.change_password(PEPPER, 5, &user, &old, &new, &[9u8; 72]).unwrap();
        assert_eq!(
            accounts.authenticate(PEPPER, &login("bob@example.jp", old)),
            Err(AccountError::Unauthorized)
        );
        let (_, wrapped_root) =
            accounts.authenticate(PEPPER, &login("bob@example.jp", new)).unwrap();
        assert_eq!(wrapped_root, [9u8; 72].to_vec());
        let (_, wrapped_root) = accounts.authenticate(PEPPER, &passkey(1, old)).unwrap();
        assert_eq!(wrapped_root, PASSKEY_ROOT.to_vec());
        let account = accounts.get(&user).unwrap();
        assert_eq!(
            (account.head.get(), account.head.get(), account.last_device),
            (Created(at(1).0), at(5), 2)
        );
    }

    #[test]
    fn accounts_survive_reopen() {
        let root_path = MemoryRoot::new();
        let identifier =
            file_store::Identifier { name: "account_accounts_survive_reopen", version: VERSION };
        let key = [1u8; 32];
        let mut accounts = Account::new(
            MemoryStore::handles(&root_path, identifier.name, identifier.version)
                .1
                .and_then(MemoryStore::new)
                .unwrap(),
            PEPPER,
        )
        .unwrap();
        let user = accounts
            .activate(&allowlist(), PEPPER, 1, "alice@example.jp", &password(key), &ROOT)
            .unwrap();
        accounts.add(PEPPER, 1, &user, &passkey(1, key), &PASSKEY_ROOT).unwrap();
        accounts.authenticate(PEPPER, &login("alice@example.jp", key)).unwrap();
        accounts.save().unwrap();

        let mut reopened = Account::new(
            MemoryStore::handles(&root_path, identifier.name, identifier.version)
                .1
                .and_then(MemoryStore::new)
                .unwrap(),
            PEPPER,
        )
        .unwrap();
        assert_eq!(reopened.find("alice@example.jp"), reopened.get(&user));
        let (principal, _) = reopened.authenticate(PEPPER, &passkey(1, key)).unwrap();
        assert_eq!(principal, Principal { user, device: 2 });
    }

    #[test]
    fn open_rejects_two_records_of_one_user() {
        let mut store =
            MemoryStore::handles(&MemoryRoot::new(), "account_open_rejects_two_records", VERSION)
                .1
                .and_then(MemoryStore::new)
                .unwrap();
        let user = User { email: String::new(), wrappers: Vec::new(), last_device: 0 };
        store.encode(1, &Record::new(user.clone()));
        store.encode(2, &Record::new(user));
        assert_eq!(Account::new(store, PEPPER).err(), Some(AccountError::Record(2)));
    }

    #[test]
    fn open_rejects_a_corrupt_record() {
        let root_path = MemoryRoot::new();
        let identifier = file_store::Identifier {
            name:    "account_open_rejects_a_corrupt_record",
            version: VERSION,
        };
        let mut store = MemoryStore::handles(&root_path, identifier.name, identifier.version)
            .1
            .and_then(MemoryStore::new)
            .unwrap();
        store.set(3, alloc::vec![1]);
        store.save().unwrap();
        let store = MemoryStore::handles(&root_path, identifier.name, identifier.version)
            .1
            .and_then(MemoryStore::new)
            .unwrap();
        assert_eq!(Account::new(store, PEPPER).err(), Some(AccountError::Record(3)));
    }
}
