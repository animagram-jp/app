use alloc::{
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::{
    fmt::{self, Display, Formatter},
    num::NonZeroU64,
    option::Option::{self, None, Some},
    primitive::{str, u8, u16, u32, u64, usize},
    result::Result::{self, Ok},
};

use crate::{
    FrameError, Input, Output, WireError,
    credential::{self, Key, from_hexadecimal, to_hexadecimal},
    file_store::{FileStore, FileStoreError},
    object::Identifier,
    server::{
        Action, Principal, Resource, event::Credential, http::is_token, meet::Kind, sync::Entry,
    },
};

pub const COOKIE_LENGTH: usize = 32;
#[cfg(test)]
const RECORD_LENGTH: usize = 32 + 16 + 2 + 8 + 8 + 8;

pub type Cookie = [u8; COOKIE_LENGTH];

#[derive(Debug, PartialEq)]
pub enum Request {
    Check,
    ChangePassword { current_key: Key, next_key: Key, wrapped_root: Vec<u8> },
    AddWrapper { credential: Credential, wrapped_root: Vec<u8> },
    Poll,
    Signal { target: u64, kind: Kind, payload: Vec<u8> },
    Pull { store: String, epoch: u64, since: u64 },
    Push { store: String, epoch: u64, entries: Vec<Entry> },
}

impl Request {
    pub fn access(&self, session: &Record) -> (Action, Resource) {
        match self {
            Self::Check => (Action::Read, Resource::Account(session.user)),
            Self::ChangePassword { .. } | Self::AddWrapper { .. } => {
                (Action::Write, Resource::Account(session.user))
            }
            Self::Poll => (Action::Read, Resource::Peer(session.peer)),
            Self::Signal { .. } => (Action::Write, Resource::Peer(session.peer)),
            Self::Pull { store, .. } => {
                (Action::Read, Resource::Store { user: session.user, name: store.clone() })
            }
            Self::Push { store, .. } => {
                (Action::Write, Resource::Store { user: session.user, name: store.clone() })
            }
        }
    }
}

#[derive(Clone)]
pub struct CookieName(String);

impl CookieName {
    pub fn parse(value: &str) -> Option<Self> {
        (!value.is_empty() && value.bytes().all(is_token)).then(|| Self(value.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone)]
pub struct CookiePath(String);

impl CookiePath {
    pub fn parse(value: &str) -> Option<Self> {
        (value.starts_with('/')
            && value.bytes().all(|byte| (0x20..0x7f).contains(&byte) && byte != b';'))
        .then(|| Self(value.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, PartialEq)]
pub enum SessionError {
    Random(getrandom::Error),
    Frame(FrameError),
    Store(FileStoreError),
    Record(u32),
}

impl Display for SessionError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl WireError for SessionError {
    fn identifiers(&self, path: &mut Vec<u16>) {
        match self {
            SessionError::Random(_) => path.push(1),
            SessionError::Frame(error) => {
                path.push(2);
                error.identifiers(path);
            }
            SessionError::Store(error) => {
                path.push(3);
                error.identifiers(path);
            }
            SessionError::Record(_) => path.push(4),
        }
    }

    fn detail(&self) -> String {
        match self {
            SessionError::Random(error) => error.to_string(),
            SessionError::Frame(error) => error.detail(),
            SessionError::Store(error) => error.detail(),
            SessionError::Record(id) => format!("session record {id}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub digest:  Key,
    pub user:    Identifier,
    pub device:  u16,
    pub peer:    u64,
    pub created: u64,
    pub seen:    u64,
}

impl From<&Record> for Principal {
    fn from(session: &Record) -> Self {
        Principal { user: session.user, device: session.device }
    }
}

impl Record {
    pub fn is_expired(
        &self,
        now: u64,
        inactivity_seconds: NonZeroU64,
        lifetime_seconds: NonZeroU64,
    ) -> bool {
        now < self.created
            || now < self.seen
            || now - self.created >= lifetime_seconds.get()
            || now - self.seen >= inactivity_seconds.get()
    }
}

impl Output for Record {
    fn encode(&self, output: &mut Vec<u8>) {
        self.digest.encode(output);
        self.user.encode(output);
        self.device.encode(output);
        self.peer.encode(output);
        self.created.encode(output);
        self.seen.encode(output);
    }
}

impl Input<'_> for Record {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self {
            digest:  Input::decode(input)?,
            user:    Input::decode(input)?,
            device:  Input::decode(input)?,
            peer:    Input::decode(input)?,
            created: Input::decode(input)?,
            seen:    Input::decode(input)?,
        })
    }
}

pub fn set_cookie(
    cookie: &Cookie,
    lifetime_seconds: NonZeroU64,
    name: &CookieName,
    path: &CookiePath,
) -> String {
    format!(
        "{}={}; Max-Age={lifetime_seconds}; Path={}; Secure; HttpOnly; SameSite=Strict",
        name.as_str(),
        to_hexadecimal(cookie),
        path.as_str()
    )
}

pub fn clear_cookie(name: &CookieName, path: &CookiePath) -> String {
    format!(
        "{}=; Max-Age=0; Path={}; Secure; HttpOnly; SameSite=Strict",
        name.as_str(),
        path.as_str()
    )
}

pub fn cookie_from_header(header: &str, name: &CookieName) -> Option<Cookie> {
    header.split(';').find_map(|pair| {
        let (field, value) = pair.trim().split_once('=')?;
        if field.trim() != name.as_str() {
            return None;
        }
        from_hexadecimal(value.trim())?.try_into().ok()
    })
}

pub struct Session<S: FileStore> {
    pub(crate) store:     S,
    pub(crate) by_digest: BTreeMap<Key, u32>,
}

impl<S: FileStore> Session<S> {
    pub fn new(store: S) -> Result<Self, SessionError> {
        let mut by_digest = BTreeMap::new();
        for (id, bytes) in store.range(0, u32::MAX) {
            let session = Record::from_bytes(bytes).map_err(|_| SessionError::Record(id))?;
            by_digest.insert(session.digest, id);
        }
        Ok(Self { store, by_digest })
    }

    pub fn issue(
        &mut self,
        now: u64,
        user: Identifier,
        device: u16,
    ) -> Result<(Cookie, Record), SessionError> {
        let mut cookie = [0u8; COOKIE_LENGTH];
        getrandom::fill(&mut cookie).map_err(SessionError::Random)?;
        let mut peer = [0u8; 8];
        getrandom::fill(&mut peer).map_err(SessionError::Random)?;
        let session = Record {
            digest: credential::digest(&cookie),
            user,
            device,
            peer: u64::from_le_bytes(peer),
            created: now,
            seen: now,
        };
        let id = self.store.issue_id();
        self.store.encode(id, &session);
        self.by_digest.insert(session.digest, id);
        Ok((cookie, session))
    }

    fn find(&self, cookie: &Cookie) -> Option<(u32, Record)> {
        let id = *self.by_digest.get(&credential::digest(cookie))?;
        let session: Record = self.store.decode(id)?;
        Some((id, session))
    }

    pub fn authenticate(
        &mut self,
        now: u64,
        cookie: &Cookie,
        inactivity_seconds: NonZeroU64,
        lifetime_seconds: NonZeroU64,
    ) -> Option<Record> {
        let (id, mut session) = self.find(cookie)?;
        if session.is_expired(now, inactivity_seconds, lifetime_seconds) {
            self.remove(id, &session.digest);
            return None;
        }
        if now > session.seen {
            session.seen = now;
            self.store.encode(id, &session);
        }
        Some(session)
    }

    pub fn revoke(&mut self, cookie: &Cookie) -> bool {
        match self.find(cookie) {
            Some((id, session)) => {
                self.remove(id, &session.digest);
                true
            }
            None => false,
        }
    }

    pub fn revoke_user(&mut self, user: &Identifier) -> usize {
        let found: Vec<(u32, Key)> = self
            .store
            .range(0, u32::MAX)
            .filter_map(|(id, bytes)| {
                let session = Record::from_bytes(bytes).ok()?;
                (session.user == *user).then_some((id, session.digest))
            })
            .collect();
        for (id, digest) in &found {
            self.remove(*id, digest);
        }
        found.len()
    }

    pub fn purge(
        &mut self,
        now: u64,
        inactivity_seconds: NonZeroU64,
        lifetime_seconds: NonZeroU64,
    ) -> usize {
        let expired: Vec<(u32, Key)> = self
            .store
            .range(0, u32::MAX)
            .filter_map(|(id, bytes)| {
                let session = Record::from_bytes(bytes).ok()?;
                session
                    .is_expired(now, inactivity_seconds, lifetime_seconds)
                    .then_some((id, session.digest))
            })
            .collect();
        for (id, digest) in &expired {
            self.remove(*id, digest);
        }
        expired.len()
    }

    fn remove(&mut self, id: u32, digest: &Key) {
        self.store.delete(id);
        self.by_digest.remove(digest);
    }

    pub fn save(&mut self) -> Result<(), SessionError> {
        self.store.save().map_err(SessionError::Store)
    }

    pub fn compact(&mut self) -> Result<(), SessionError> {
        self.store.compact().map_err(SessionError::Store)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        VERSION,
        file_store::{self, MemoryRoot, MemoryStore},
    };

    const INACTIVITY_SECONDS: NonZeroU64 = NonZeroU64::new(7 * 24 * 3600).unwrap();
    const LIFETIME_SECONDS: NonZeroU64 = NonZeroU64::new(30 * 24 * 3600).unwrap();

    fn user(number: u8) -> Identifier {
        Identifier([number; 16])
    }

    #[test]
    fn a_record_round_trips_through_the_wire() {
        let session = Record {
            digest:  [9u8; 32],
            user:    user(7),
            device:  3,
            peer:    u64::MAX - 1,
            created: 1_700_000_000,
            seen:    1_700_000_500,
        };
        let bytes = session.to_bytes();
        assert_eq!(bytes.len(), RECORD_LENGTH);
        assert_eq!(Record::from_bytes(&bytes), Ok(session));
        assert_eq!(Record::from_bytes(&bytes[..RECORD_LENGTH - 1]), Err(FrameError::Decode));
    }

    #[test]
    fn a_session_expires_at_the_inactivity_or_lifetime_limit() {
        let session = Record {
            digest:  [0; 32],
            user:    user(1),
            device:  1,
            peer:    1,
            created: 1000,
            seen:    1000,
        };
        assert!(!session.is_expired(1000, INACTIVITY_SECONDS, LIFETIME_SECONDS));
        assert!(!session.is_expired(
            1000 + INACTIVITY_SECONDS.get() - 1,
            INACTIVITY_SECONDS,
            LIFETIME_SECONDS
        ));
        assert!(session.is_expired(
            1000 + INACTIVITY_SECONDS.get(),
            INACTIVITY_SECONDS,
            LIFETIME_SECONDS
        ));
        assert!(session.is_expired(999, INACTIVITY_SECONDS, LIFETIME_SECONDS));
        let touched = Record { seen: 1000 + LIFETIME_SECONDS.get() - 10, ..session.clone() };
        assert!(!touched.is_expired(
            1000 + LIFETIME_SECONDS.get() - 1,
            INACTIVITY_SECONDS,
            LIFETIME_SECONDS
        ));
        assert!(touched.is_expired(
            1000 + LIFETIME_SECONDS.get(),
            INACTIVITY_SECONDS,
            LIFETIME_SECONDS
        ));
    }

    #[test]
    fn a_cookie_name_is_a_nonempty_token() {
        assert!(CookieName::parse("session").is_some());
        assert!(CookieName::parse("").is_none());
        assert!(CookieName::parse("a b").is_none());
        assert!(CookieName::parse("a;b").is_none());
        assert!(CookieName::parse("a=b").is_none());
        assert!(CookieName::parse("a\r\nb").is_none());
    }

    #[test]
    fn a_cookie_path_starts_with_a_slash_and_has_no_control_or_semicolon() {
        assert!(CookiePath::parse("/").is_some());
        assert!(CookiePath::parse("/api").is_some());
        assert!(CookiePath::parse("").is_none());
        assert!(CookiePath::parse("api").is_none());
        assert!(CookiePath::parse("/api;Domain=x").is_none());
        assert!(CookiePath::parse("/api\r\nX: y").is_none());
    }

    #[test]
    fn a_cookie_round_trips_through_its_header() {
        let (name, path) =
            (CookieName::parse("session").unwrap(), CookiePath::parse("/api").unwrap());
        let cookie = [0xabu8; COOKIE_LENGTH];
        let header = set_cookie(&cookie, LIFETIME_SECONDS, &name, &path);
        assert!(header.starts_with("session=abab"));
        assert!(header.contains("; HttpOnly"));
        assert!(header.contains("; Secure"));
        assert!(header.contains("; SameSite=Strict"));
        assert!(header.contains("; Path=/api"));
        assert!(header.contains(&format!("; Max-Age={LIFETIME_SECONDS}")));
        let value = header.split(';').next().unwrap();
        assert_eq!(cookie_from_header(&format!("other=1; {value}; x=y"), &name), Some(cookie));
        assert_eq!(cookie_from_header("session=abcd", &name), None);
        assert_eq!(cookie_from_header("sessions=abab", &name), None);
        assert_eq!(cookie_from_header("", &name), None);
        assert!(clear_cookie(&name, &path).contains("Max-Age=0"));
    }

    #[test]
    fn an_issued_token_authenticates_until_revoked() {
        let root_path = MemoryRoot::new();
        let identifier = file_store::Identifier { name: "session", version: VERSION };
        let mut sessions = Session::new(
            MemoryStore::handles(&root_path, identifier.name, identifier.version)
                .1
                .and_then(MemoryStore::new)
                .unwrap(),
        )
        .unwrap();
        let (cookie, issued) = sessions.issue(100, user(7), 1).unwrap();
        let (other, _) = sessions.issue(100, user(8), 1).unwrap();
        assert_ne!(cookie, other);
        assert_eq!(sessions.by_digest.len(), 2);

        let seen =
            sessions.authenticate(150, &cookie, INACTIVITY_SECONDS, LIFETIME_SECONDS).unwrap();
        assert_eq!((seen.user, seen.device, seen.peer, seen.seen), (user(7), 1, issued.peer, 150));
        assert_eq!(
            sessions.authenticate(150, &[0u8; 32], INACTIVITY_SECONDS, LIFETIME_SECONDS),
            None
        );

        assert!(sessions.revoke(&cookie));
        assert!(!sessions.revoke(&cookie));
        assert_eq!(sessions.authenticate(150, &cookie, INACTIVITY_SECONDS, LIFETIME_SECONDS), None);
        assert_eq!(sessions.by_digest.len(), 1);
    }

    #[test]
    fn purge_removes_expired_sessions_and_the_rest_survive_reopen() {
        let root_path = MemoryRoot::new();
        let identifier = file_store::Identifier { name: "session", version: VERSION };
        let mut sessions = Session::new(
            MemoryStore::handles(&root_path, identifier.name, identifier.version)
                .1
                .and_then(MemoryStore::new)
                .unwrap(),
        )
        .unwrap();
        let (fresh, _) = sessions.issue(1000, user(1), 1).unwrap();
        let (idle, _) = sessions.issue(1000, user(1), 2).unwrap();
        let (old, _) = sessions.issue(1000, user(2), 1).unwrap();
        sessions.save().unwrap();

        let mut reopened = Session::new(
            MemoryStore::handles(&root_path, identifier.name, identifier.version)
                .1
                .and_then(MemoryStore::new)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(reopened.by_digest.len(), 3);
        assert!(
            reopened
                .authenticate(
                    1000 + INACTIVITY_SECONDS.get() - 1,
                    &fresh,
                    INACTIVITY_SECONDS,
                    LIFETIME_SECONDS
                )
                .is_some()
        );
        assert!(
            reopened
                .authenticate(
                    1000 + 2 * INACTIVITY_SECONDS.get() - 2,
                    &fresh,
                    INACTIVITY_SECONDS,
                    LIFETIME_SECONDS
                )
                .is_some()
        );
        assert_eq!(
            reopened.authenticate(
                1000 + INACTIVITY_SECONDS.get(),
                &idle,
                INACTIVITY_SECONDS,
                LIFETIME_SECONDS
            ),
            None
        );
        assert_eq!(reopened.by_digest.len(), 2);
        assert_eq!(
            reopened.purge(1000 + LIFETIME_SECONDS.get(), INACTIVITY_SECONDS, LIFETIME_SECONDS),
            2
        );
        assert_eq!(reopened.by_digest.len(), 0);
        let _ = old;
    }

    #[test]
    fn revoke_user_drops_every_device() {
        let root_path = MemoryRoot::new();
        let identifier = file_store::Identifier {
            name:    "session_revoke_user_drops_every_device",
            version: VERSION,
        };
        let mut sessions = Session::new(
            MemoryStore::handles(&root_path, identifier.name, identifier.version)
                .1
                .and_then(MemoryStore::new)
                .unwrap(),
        )
        .unwrap();
        let (a, _) = sessions.issue(1, user(5), 1).unwrap();
        let (b, _) = sessions.issue(1, user(5), 2).unwrap();
        let (c, _) = sessions.issue(1, user(6), 1).unwrap();
        assert_eq!(sessions.revoke_user(&user(5)), 2);
        assert_eq!(sessions.authenticate(2, &a, INACTIVITY_SECONDS, LIFETIME_SECONDS), None);
        assert_eq!(sessions.authenticate(2, &b, INACTIVITY_SECONDS, LIFETIME_SECONDS), None);
        assert!(sessions.authenticate(2, &c, INACTIVITY_SECONDS, LIFETIME_SECONDS).is_some());
    }

    #[test]
    fn open_rejects_a_corrupt_record() {
        let root_path = MemoryRoot::new();
        let identifier = file_store::Identifier {
            name:    "session_open_rejects_a_corrupt_record",
            version: VERSION,
        };
        let mut store = MemoryStore::handles(&root_path, identifier.name, identifier.version)
            .1
            .and_then(MemoryStore::new)
            .unwrap();
        store.set(1, alloc::vec![1, 2, 3]);
        store.save().unwrap();
        let store = MemoryStore::handles(&root_path, identifier.name, identifier.version)
            .1
            .and_then(MemoryStore::new)
            .unwrap();
        assert!(matches!(Session::new(store), Err(SessionError::Record(1))));
    }
}
