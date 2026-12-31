use alloc::{
    boxed::Box,
    collections::{BTreeMap, BTreeSet},
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::{
    num::{NonZeroU16, NonZeroU64},
    option::Option::Some,
    primitive::{u8, u32, u64},
    result::Result::{self, Err, Ok},
};

use crate::{
    Error, Output, VERSION,
    bit::Zero,
    credential::Key,
    event::{STATUS_CREATED, STATUS_NO_CONTENT, STATUS_OK},
    file_store,
    server::{
        Open,
        account::{Account, AccountError},
        authorize,
        event::{Credential, Event},
        host::Command,
        meet::{self, Board, Kind},
        session::{self, Cookie, CookieName, Session},
        sync::{self, Collection, Entry},
    },
};

pub const ACCOUNT_STORE_NAME: &str = "account";
pub const SESSION_STORE_NAME: &str = "session";

pub struct Config {
    pub compact_interval_seconds:   NonZeroU64,
    pub meet_lifetime_seconds:      NonZeroU64,
    pub meet_presence_seconds:      NonZeroU64,
    pub meet_queue_max:             NonZeroU16,
    pub session_cookie_name:        CookieName,
    pub session_inactivity_seconds: NonZeroU64,
    pub session_lifetime_seconds:   NonZeroU64,
}

#[cfg(test)]
impl Config {
    pub(crate) fn new() -> Self {
        Self {
            compact_interval_seconds:   NonZeroU64::new(24 * 3600).unwrap(),
            meet_lifetime_seconds:      NonZeroU64::new(60).unwrap(),
            meet_presence_seconds:      NonZeroU64::new(60).unwrap(),
            meet_queue_max:             NonZeroU16::new(32).unwrap(),
            session_cookie_name:        CookieName::parse("session").unwrap(),
            session_inactivity_seconds: NonZeroU64::new(7 * 24 * 3600).unwrap(),
            session_lifetime_seconds:   NonZeroU64::new(30 * 24 * 3600).unwrap(),
        }
    }
}

pub struct Handler<S: Open> {
    account:       Account<S>,
    allowlist:     BTreeSet<String>,
    board:         Board,
    by_user_store: BTreeMap<(u32, String), Collection<S>>,
    compacted_at:  u64,
    pub config:    Config,
    pepper:        Vec<u8>,
    root:          S::Root,
    session:       Session<S>,
    pub created:   u64,
}

fn mount<S: Open>(root: &S::Root, identifier: file_store::Identifier) -> Result<S, Error> {
    S::versions(root, identifier)
        .and_then(|versions| S::open(root, identifier.find(&versions), true))
        .and_then(S::new)
        .map_err(Error::FileStore)
}

fn respond(status: u16, cookie: Option<Cookie>, body: Vec<u8>) -> (Vec<Event>, Vec<Command>) {
    (vec![], vec![Command::Response { status, cookie, body }])
}

fn reject(error: Error) -> (Vec<Event>, Vec<Command>) {
    (vec![], vec![Command::reject(error)])
}

impl<S: Open> Handler<S> {
    pub fn open(
        root: S::Root,
        started: u64,
        pepper: Vec<u8>,
        allowlist: BTreeSet<String>,
        config: Config,
    ) -> Result<Self, Error> {
        let mut accounts = mount::<S>(
            &root,
            file_store::Identifier { name: ACCOUNT_STORE_NAME, version: VERSION },
        )
        .and_then(|store| Account::new(store, &pepper).map_err(Error::Account))?;
        accounts.compact().map_err(Error::Account)?;
        let mut sessions = mount::<S>(
            &root,
            file_store::Identifier { name: SESSION_STORE_NAME, version: VERSION },
        )
        .and_then(|store| Session::new(store).map_err(Error::Session))?;
        sessions.compact().map_err(Error::Session)?;
        Ok(Self {
            account: accounts,
            allowlist,
            board: Board::new(),
            by_user_store: BTreeMap::new(),
            compacted_at: started,
            config,
            pepper,
            root,
            session: sessions,
            created: started,
        })
    }

    pub fn maintain(&mut self, now: u64) -> Result<(), Error> {
        self.board.sweep(now, self.config.meet_lifetime_seconds, self.config.meet_presence_seconds);
        if self.session.purge(
            now,
            self.config.session_inactivity_seconds,
            self.config.session_lifetime_seconds,
        ) > 0
        {
            self.session.save().map_err(Error::Session)?;
        }
        if now.saturating_sub(self.compacted_at) >= self.config.compact_interval_seconds.get() {
            self.compact()?;
            self.compacted_at = now;
        }
        Ok(())
    }

    pub fn compact(&mut self) -> Result<(), Error> {
        self.account.compact().map_err(Error::Account)?;
        self.session.compact().map_err(Error::Session)?;
        for collection in self.by_user_store.values_mut() {
            collection.compact().map_err(Error::Sync)?;
        }
        Ok(())
    }

    fn collection(&mut self, user: u32, store: &str) -> Result<&mut Collection<S>, Error> {
        let key = (user, store.to_string());
        if !self.by_user_store.contains_key(&key) {
            let identifier = file_store::Identifier {
                name:    Box::leak(format!("user/{user}/{store}").into_boxed_str()),
                version: VERSION,
            };
            let mut collection = mount::<S>(&self.root, identifier)
                .and_then(|store| Collection::new(store).map_err(Error::Sync))?;
            collection.compact().map_err(Error::Sync)?;
            self.by_user_store.insert(key.clone(), collection);
        }
        Ok(self.by_user_store.get_mut(&key).expect("inserted above"))
    }

    pub fn admit(
        &mut self,
        now: u64,
        cookie: &Cookie,
        request: session::Request,
    ) -> (Vec<Event>, Vec<Command>) {
        let Some(session) = self.session.authenticate(
            now,
            cookie,
            self.config.session_inactivity_seconds,
            self.config.session_lifetime_seconds,
        ) else {
            return reject(Error::Account(AccountError::Unauthorized));
        };
        let (action, resource) = request.access(&session);
        if !authorize(&(&session).into(), action, &resource) {
            return reject(Error::Account(AccountError::NotAllowed));
        }
        (vec![Event::Session { session, request }], vec![])
    }

    pub fn process_health(&self, now: u64) -> (Vec<Event>, Vec<Command>) {
        let mut output = Vec::new();
        1u8.encode(&mut output);
        now.saturating_sub(self.created).encode(&mut output);
        respond(STATUS_OK, None, output)
    }

    pub fn process_activate(
        &mut self,
        now: u64,
        email: &str,
        credential: &Credential,
        wrapped_root: &[u8],
    ) -> (Vec<Event>, Vec<Command>) {
        let result = self.account.activate(
            &self.allowlist,
            &self.pepper,
            now,
            email,
            credential,
            wrapped_root,
        );
        match result.and_then(|user| self.account.save().map(|_| user)) {
            Ok(user) => respond(STATUS_CREATED, None, user.to_bytes()),
            Err(error) => reject(Error::Account(error)),
        }
    }

    pub fn process_issue(
        &mut self,
        now: u64,
        credential: &Credential,
    ) -> (Vec<Event>, Vec<Command>) {
        let (principal, wrapped_root) = match self.account.authenticate(&self.pepper, credential) {
            Ok(authenticated) => authenticated,
            Err(error) => return reject(Error::Account(error)),
        };
        let (cookie, issued) = match self.session.issue(now, principal.user, principal.device) {
            Ok(issued) => issued,
            Err(error) => return reject(Error::Session(error)),
        };
        if let Err(error) = self.account.save() {
            return reject(Error::Account(error));
        }
        if let Err(error) = self.session.save() {
            return reject(Error::Session(error));
        }
        let mut output = Vec::new();
        principal.user.encode(&mut output);
        principal.device.encode(&mut output);
        issued.peer.encode(&mut output);
        wrapped_root.encode(&mut output);
        respond(STATUS_OK, Some(cookie), output)
    }

    pub fn process_revoke(&mut self, cookie: &Cookie) -> (Vec<Event>, Vec<Command>) {
        if !self.session.revoke(cookie) {
            return reject(Error::Account(AccountError::Unauthorized));
        }
        match self.session.save() {
            Ok(()) => respond(STATUS_NO_CONTENT, Some(Cookie::ZERO), Vec::new()),
            Err(error) => reject(Error::Session(error)),
        }
    }

    pub fn process_check(&self) -> (Vec<Event>, Vec<Command>) {
        respond(STATUS_NO_CONTENT, None, Vec::new())
    }

    pub fn process_change_password(
        &mut self,
        now: u64,
        user: u32,
        current_key: &Key,
        next_key: &Key,
        wrapped_root: &[u8],
    ) -> (Vec<Event>, Vec<Command>) {
        if let Err(error) = self.account.change_password(
            &self.pepper,
            now,
            user,
            current_key,
            next_key,
            wrapped_root,
        ) {
            return reject(Error::Account(error));
        }
        self.session.revoke_user(user);
        if let Err(error) = self.account.save() {
            return reject(Error::Account(error));
        }
        if let Err(error) = self.session.save() {
            return reject(Error::Session(error));
        }
        respond(STATUS_NO_CONTENT, Some(Cookie::ZERO), Vec::new())
    }

    pub fn process_add_wrapper(
        &mut self,
        now: u64,
        user: u32,
        credential: &Credential,
        wrapped_root: &[u8],
    ) -> (Vec<Event>, Vec<Command>) {
        let result = self.account.add(&self.pepper, now, user, credential, wrapped_root);
        match result.and_then(|()| self.account.save()) {
            Ok(()) => respond(STATUS_NO_CONTENT, None, Vec::new()),
            Err(error) => reject(Error::Account(error)),
        }
    }

    pub fn process_poll(&mut self, now: u64, peer: u64) -> (Vec<Event>, Vec<Command>) {
        respond(
            STATUS_OK,
            None,
            meet::encode(&self.board.poll(now, peer, self.config.meet_lifetime_seconds)),
        )
    }

    pub fn process_signal(
        &mut self,
        now: u64,
        from: u64,
        target: u64,
        kind: Kind,
        payload: Vec<u8>,
    ) -> (Vec<Event>, Vec<Command>) {
        match self.board.post(
            now,
            from,
            target,
            kind,
            payload,
            self.config.meet_lifetime_seconds,
            self.config.meet_queue_max,
        ) {
            Ok(()) => respond(STATUS_NO_CONTENT, None, Vec::new()),
            Err(error) => reject(Error::Meet(error)),
        }
    }

    pub fn process_pull(
        &mut self,
        user: u32,
        store: &str,
        since: u64,
    ) -> (Vec<Event>, Vec<Command>) {
        let collection = match self.collection(user, store) {
            Ok(collection) => collection,
            Err(error) => return reject(error),
        };
        let (records, more) = collection.pull(since, sync::PULL_SIZE_MAX);
        respond(STATUS_OK, None, sync::encode_pull(collection.head(), &records, more))
    }

    pub fn process_push(
        &mut self,
        user: u32,
        store: &str,
        entries: &[Entry],
    ) -> (Vec<Event>, Vec<Command>) {
        let collection = match self.collection(user, store) {
            Ok(collection) => collection,
            Err(error) => return reject(error),
        };
        match collection.push(entries).and_then(|outcomes| collection.save().map(|_| outcomes)) {
            Ok(outcomes) => {
                respond(STATUS_OK, None, sync::encode_push(collection.head(), &outcomes))
            }
            Err(error) => reject(Error::Sync(error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Version,
        credential::{self, PASSKEY_PROTOCOL, PROTOCOL},
        event::{STATUS_CONFLICT, STATUS_UNAUTHORIZED},
        file_store::{File, FileStore, MemoryStore},
        object::Identifier,
        server::account::{self, parse_allowlist},
    };

    const PEPPER: &[u8] = b"pepper pepper pepper pepper pepper";
    const ROOT: [u8; 72] = [7u8; 72];

    fn credential(protocol: u8, identity: &[u8]) -> Credential {
        Credential {
            protocol,
            identity: identity.to_vec(),
            authentication_key: credential::authentication_key(&[1u8; 32]),
        }
    }

    fn open(started: u64) -> Handler<MemoryStore> {
        Handler::<MemoryStore>::open(
            (),
            started,
            PEPPER.to_vec(),
            parse_allowlist("alice@example.jp\n"),
            Config::new(),
        )
        .unwrap()
    }

    fn log_size<S: Open>(store: &S) -> u32 {
        store.size(File::Log).unwrap()
    }

    #[test]
    fn the_stored_layout_is_frozen_for_the_store_version() {
        let account = account::Record {
            email:       String::from("alice@example.jp"),
            wrappers:    vec![account::Wrapper {
                protocol:     PROTOCOL,
                identity:     Vec::new(),
                verifier:     [1; 32],
                wrapped_root: ROOT.to_vec(),
                created:      2,
            }],
            created:     2,
            modified:    3,
            last_device: 4,
        };
        let session = session::Record {
            digest:  [5; 32],
            user:    6,
            device:  7,
            peer:    8,
            created: 9,
            seen:    10,
        };
        let sync = sync::Record {
            identifier: Identifier::from(11u128.to_le_bytes()),
            version:    12,
            flags:      sync::Flags::tombstone(),
            ciphertext: vec![13; 14],
        };
        let bytes = [account.to_bytes(), session.to_bytes(), sync.to_bytes()].concat();
        let [_, minor, major] = VERSION.0;
        assert_eq!(
            ([major, minor], bytes.len(), crate::digest(&bytes)),
            ([0, 0], 258, 13_477_596_258_019_808_708)
        );
    }

    #[test]
    fn open_reads_a_store_saved_by_another_patch_of_the_same_minor() {
        let [patch, minor, major] = VERSION.0;
        let activate = |version, email: &str| {
            let identifier = file_store::Identifier { name: ACCOUNT_STORE_NAME, version };
            let store = MemoryStore::handles(identifier, true).and_then(MemoryStore::new).unwrap();
            let mut account = Account::new(store, PEPPER).unwrap();
            account
                .activate(
                    &parse_allowlist(email),
                    PEPPER,
                    100,
                    email,
                    &credential(PROTOCOL, b""),
                    &ROOT,
                )
                .unwrap();
            account.save().unwrap();
        };
        activate(Version([patch, minor ^ 1, major]), "bob@example.jp");
        activate(Version([patch ^ 1, minor, major]), "alice@example.jp");
        let handler = open(100);
        assert!(handler.account.find("alice@example.jp").is_some());
        assert!(handler.account.find("bob@example.jp").is_none());
    }

    #[test]
    fn maintain_purges_expired_sessions() {
        let mut handler = open(100);
        handler.process_activate(100, "alice@example.jp", &credential(PROTOCOL, b""), &ROOT);
        assert!(matches!(
            handler.process_issue(100, &credential(PROTOCOL, b"alice@example.jp")).1[..],
            [Command::Response { status: STATUS_OK, cookie: Some(_), .. }]
        ));
        assert_eq!(handler.session.by_digest.len(), 1);
        handler.maintain(100 + handler.config.session_lifetime_seconds.get()).unwrap();
        assert_eq!(handler.session.by_digest.len(), 0);
    }

    #[test]
    fn maintain_compacts_once_a_day() {
        let mut handler = open(100);
        handler.process_activate(100, "alice@example.jp", &credential(PROTOCOL, b""), &ROOT);
        handler.process_issue(100, &credential(PROTOCOL, b"alice@example.jp"));
        assert!(log_size(&handler.account.store) > 0);
        assert!(log_size(&handler.session.store) > 0);
        handler.maintain(100 + handler.config.compact_interval_seconds.get() - 1).unwrap();
        assert!(log_size(&handler.account.store) > 0);
        handler.maintain(100 + handler.config.compact_interval_seconds.get()).unwrap();
        assert_eq!(log_size(&handler.account.store), 0);
        assert_eq!(log_size(&handler.session.store), 0);
        assert_eq!(handler.account.by_email.len(), 1);
        assert_eq!(handler.session.by_digest.len(), 1);
    }

    #[test]
    fn a_wrapper_added_to_a_user_issues_a_session_for_its_passkey() {
        let mut handler = open(100);
        handler.process_activate(100, "alice@example.jp", &credential(PROTOCOL, b""), &ROOT);
        let passkey = credential(PASSKEY_PROTOCOL, &[3u8; 16]);
        assert!(matches!(
            handler.process_issue(100, &passkey).1[..],
            [Command::Response { status: STATUS_UNAUTHORIZED, .. }]
        ));
        assert!(matches!(
            handler.process_add_wrapper(100, 1, &passkey, &ROOT).1[..],
            [Command::Response { status: STATUS_NO_CONTENT, cookie: None, .. }]
        ));
        assert!(matches!(
            handler.process_add_wrapper(100, 1, &passkey, &ROOT).1[..],
            [Command::Response { status: STATUS_CONFLICT, .. }]
        ));
        assert!(matches!(
            handler.process_issue(100, &passkey).1[..],
            [Command::Response { status: STATUS_OK, cookie: Some(_), .. }]
        ));
        let handler = open(200);
        assert_eq!(handler.account.by_identity.len(), 1);
    }

    #[test]
    fn open_compacts_the_stores() {
        let mut handler = open(100);
        assert!(matches!(
            handler.process_activate(100, "alice@example.jp", &credential(PROTOCOL, b""), &ROOT).1
                [..],
            [Command::Response { status: STATUS_CREATED, .. }]
        ));
        assert!(log_size(&handler.account.store) > 0);
        let handler = open(200);
        assert_eq!(log_size(&handler.account.store), 0);
        assert_eq!(handler.account.by_email.len(), 1);
    }
}
