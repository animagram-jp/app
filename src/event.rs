use alloc::{collections::BTreeMap, string::String, vec, vec::Vec};
use core::{
    cmp::PartialEq,
    fmt::Debug,
    future::Future,
    option::Option::{self, None, Some},
    primitive::{bool, f64, i32, u8, u32, u64},
};
#[cfg(feature = "vault")]
use core::{
    mem,
    primitive::{str, u16, usize},
    result::Result::{self, Err, Ok},
};

use self::gesture::{Gesture, Pointer};
use crate::{
    ColorScheme,
    file_store::{self, FileStore, FileStoreError, Mount},
    host::{
        Candidate, Command, ConnectionState, Description, ElementEvent, FullscreenEvent,
        VisibilityState,
    },
    object::{Body, Created, Identifier, Record, identify},
};
#[cfg(feature = "vault")]
use crate::{
    Error, FrameError, Input, Language, Output,
    credential::{self, CredentialError, KEY_LENGTH, Key, PASSKEY_PROTOCOL, PRF_SALT, PROTOCOL},
    host::Method,
    object::Form,
    vault::{self, Root, VaultError},
};

pub enum Event {
    /// DOM event whose target is an element.
    Element(ElementEvent),
    /// A recognized gesture. Pushed by `dispatch` itself.
    Gesture(Gesture),
    Window(WindowEvent),
    VisualViewport(VisualViewportEvent),
    File {
        request: u32,
        event:   FileEvent,
    },
    Timeout(u32),
    Response(Response),
    StoreLost(file_store::Identifier),
    StoreAttached(file_store::Identifier),
    Persistent,
    BestEffort,
    Vacancy {
        name: String,
    },
    Connection {
        connection: u32,
        event:      ConnectionEvent,
    },
}

#[derive(Debug, PartialEq)]
pub enum ConnectionEvent {
    Description(Description),
    Candidate(Candidate),
    Data(Vec<u8>),
    State(ConnectionState),
}

#[derive(Debug, PartialEq)]
pub enum FileEvent {
    Part { size: u32, bytes: Vec<u8> },
    Unreadable,
}

pub type Opened<S> = Result<<S as FileStore>::Handle, FileStoreError>;

pub const BODY_SIZE_MAX: usize = u16::MAX as usize;

pub struct Response {
    pub request: u32,
    pub status:  u16,
    pub body:    Vec<u8>,
}

pub enum WindowEvent {
    Resize { width_in_px: f64, height_in_px: f64 },
    Scroll { x_in_px: f64, y_in_px: f64 },
    PageHide,
    Visibility { state: VisibilityState },
    Fullscreen(FullscreenEvent),
}

#[derive(Debug, PartialEq)]
pub enum VisualViewportEvent {
    Resize { width_in_px: f64, height_in_px: f64, scale: f64 },
    Scroll { x_in_px: f64, y_in_px: f64 },
}

#[cfg(feature = "vault")]
pub const LOGIN_REQUEST: u32 = u32::MAX;
#[cfg(feature = "vault")]
pub const LOGOUT_REQUEST: u32 = u32::MAX - 1;
#[cfg(feature = "vault")]
pub const REGISTER_REQUEST: u32 = u32::MAX - 2;
#[cfg(feature = "vault")]
pub const CREATE_CREDENTIAL_REQUEST: u32 = u32::MAX - 3;
#[cfg(feature = "vault")]
pub const GET_CREDENTIAL_REQUEST: u32 = u32::MAX - 4;
#[cfg(feature = "vault")]
pub const WRAPPER_REQUEST: u32 = u32::MAX - 5;
#[cfg(feature = "vault")]
const SESSION_PATH: &str = "/api/v1/session";
#[cfg(feature = "vault")]
const ACCOUNT_PATH: &str = "/api/v1/account";
#[cfg(feature = "vault")]
const WRAPPER_PATH: &str = "/api/v1/account/wrapper";
#[cfg(feature = "vault")]
const USER_LENGTH: usize = 16;
pub const STATUS_OK: u16 = 200;
pub const STATUS_CREATED: u16 = 201;
pub const STATUS_NO_CONTENT: u16 = 204;
pub const STATUS_BAD_REQUEST: u16 = 400;
pub const STATUS_UNAUTHORIZED: u16 = 401;
pub const STATUS_FORBIDDEN: u16 = 403;
pub const STATUS_CONFLICT: u16 = 409;
pub const STATUS_LENGTH_REQUIRED: u16 = 411;
pub const STATUS_CONTENT_TOO_LARGE: u16 = 413;
pub const STATUS_HEADER_TOO_LARGE: u16 = 431;
pub const STATUS_INTERNAL_SERVER_ERROR: u16 = 500;
pub const STATUS_VERSION_NOT_SUPPORTED: u16 = 505;

#[cfg(feature = "vault")]
pub struct Unlocked {
    protocol:           u8,
    email:              String,
    identity:           Vec<u8>,
    authentication_key: Key,
    wrap_key:           Key,
}

#[cfg(feature = "vault")]
impl Unlocked {
    fn new(protocol: u8, email: String, identity: Vec<u8>, stretch: &Key) -> Self {
        Self {
            protocol,
            email,
            identity,
            authentication_key: credential::authentication_key(stretch),
            wrap_key: credential::wrap_key(stretch),
        }
    }
}

#[cfg(feature = "vault")]
enum Ceremony {
    Issue,
    Add,
}

#[cfg(feature = "vault")]
pub struct Session {
    pub user:   Identifier,
    pub device: u16,
    pub peer:   u64,
    root:       Root,
}

#[cfg(feature = "vault")]
impl Session {
    pub fn root(&self) -> &Root {
        &self.root
    }
}

#[cfg(feature = "vault")]
pub struct Keyring {
    unlocked: Option<Unlocked>,
    session:  Option<Session>,
    ceremony: Option<Ceremony>,
}

#[cfg(feature = "vault")]
impl Keyring {
    pub const LOCKED: Self = Self { unlocked: None, session: None, ceremony: None };

    pub fn is_unlocked(&self) -> bool {
        self.unlocked.is_some() || self.ceremony.is_some()
    }

    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    pub fn unlock(&mut self, form: &Form) -> Result<Vec<Command>, Error> {
        if form.password.is_empty() && !form.create {
            *self = Self { unlocked: None, session: None, ceremony: Some(Ceremony::Issue) };
            return Ok(vec![get_credential(Vec::new())]);
        }
        let email = credential::normalize(&form.email).map_err(Error::Credential)?;
        let stretch = credential::stretch(&email, &form.password).map_err(Error::Credential)?;
        let identity = email.as_bytes().to_vec();
        *self = Self {
            unlocked: Some(Unlocked::new(PROTOCOL, email, identity, &stretch)),
            session:  None,
            ceremony: Some(Ceremony::Add),
        };
        Ok(if form.create { self.register() } else { self.login() })
    }

    pub fn lock(&mut self) -> Vec<Command> {
        match mem::replace(self, Self::LOCKED).session {
            Some(_) => vec![session_fetch(LOGOUT_REQUEST, Method::Delete, Vec::new())],
            None => vec![],
        }
    }

    pub fn renew(&mut self) -> Vec<Command> {
        if self.session.take().is_some() {
            self.ceremony = None;
        }
        self.login()
    }

    fn login(&self) -> Vec<Command> {
        let Some(unlocked) = &self.unlocked else {
            return vec![];
        };
        let mut body = Vec::new();
        write_credential(unlocked, &mut body);
        vec![session_fetch(LOGIN_REQUEST, Method::Put, body)]
    }

    fn register(&self) -> Vec<Command> {
        let Some(unlocked) = &self.unlocked else {
            return vec![];
        };
        let wrapped_root = match vault::generate_root()
            .and_then(|root| vault::wrap_root(&unlocked.wrap_key, &root))
        {
            Ok(wrapped_root) => wrapped_root,
            Err(error) => return vec![Command::Error { error: Error::Vault(error) }],
        };
        let mut body = Vec::new();
        write_credential(unlocked, &mut body);
        wrapped_root.as_slice().encode(&mut body);
        vec![Command::Fetch {
            request: REGISTER_REQUEST,
            method: Method::Put,
            path: String::from(ACCOUNT_PATH),
            body,
        }]
    }

    fn wrap(&self, identity: Vec<u8>, stretch: &Key) -> Vec<Command> {
        let Some(session) = &self.session else {
            return vec![];
        };
        let passkey = Unlocked::new(PASSKEY_PROTOCOL, String::new(), identity, stretch);
        let wrapped_root = match vault::wrap_root(&passkey.wrap_key, session.root()) {
            Ok(wrapped_root) => wrapped_root,
            Err(error) => return vec![Command::Error { error: Error::Vault(error) }],
        };
        let mut body = Vec::new();
        write_credential(&passkey, &mut body);
        wrapped_root.as_slice().encode(&mut body);
        vec![Command::Fetch {
            request: WRAPPER_REQUEST,
            method: Method::Put,
            path: String::from(WRAPPER_PATH),
            body,
        }]
    }

    fn abandon(
        &mut self,
        ceremony: &Ceremony,
        error: CredentialError,
    ) -> (Option<Login>, Vec<Command>) {
        let commands = vec![Command::Error { error: Error::Credential(error) }];
        match ceremony {
            Ceremony::Add => (None, commands),
            Ceremony::Issue => {
                *self = Self::LOCKED;
                (Some(Login::Abandoned), commands)
            }
        }
    }

    fn process_credential(&mut self, response: &Response) -> (Option<Login>, Vec<Command>) {
        let Some(ceremony) = self.ceremony.take() else {
            return (None, vec![]);
        };
        if response.status != STATUS_OK {
            let name = String::from_utf8_lossy(&response.body).into_owned();
            return self.abandon(&ceremony, CredentialError::Ceremony(name));
        }
        let Some((identity, output)) = read_credential(&response.body) else {
            return self.abandon(&ceremony, CredentialError::Output(response.body.len()));
        };
        if output.is_empty() && response.request == CREATE_CREDENTIAL_REQUEST {
            self.ceremony = Some(ceremony);
            return (None, vec![get_credential(vec![identity])]);
        }
        let Ok(output) = <[u8; KEY_LENGTH]>::try_from(output) else {
            return self.abandon(&ceremony, CredentialError::Output(output.len()));
        };
        let stretch = credential::extract(&output);
        match ceremony {
            Ceremony::Issue => {
                let unlocked = Unlocked::new(PASSKEY_PROTOCOL, String::new(), identity, &stretch);
                *self = Self { unlocked: Some(unlocked), session: None, ceremony: None };
                (None, self.login())
            }
            Ceremony::Add => (None, self.wrap(identity, &stretch)),
        }
    }

    pub fn process_session(&mut self, response: &Response) -> (Option<Login>, Vec<Command>) {
        match response.request {
            REGISTER_REQUEST => {
                return match response.status {
                    STATUS_CREATED | STATUS_CONFLICT => (None, self.login()),
                    _ => (self.is_unlocked().then_some(Login::Unregistered), vec![]),
                };
            }
            CREATE_CREDENTIAL_REQUEST | GET_CREDENTIAL_REQUEST => {
                return self.process_credential(response);
            }
            LOGIN_REQUEST => {}
            _ => return (None, vec![]),
        }
        let Some(unlocked) = &self.unlocked else {
            return match response.status {
                STATUS_OK => {
                    (None, vec![session_fetch(LOGOUT_REQUEST, Method::Delete, Vec::new())])
                }
                _ => (None, vec![]),
            };
        };
        match response.status {
            STATUS_OK => {}
            STATUS_UNAUTHORIZED => return (Some(Login::Refused), vec![]),
            _ => return (Some(Login::Unreachable), vec![]),
        }
        match read_session(&response.body, &unlocked.wrap_key) {
            Ok(session) => {
                self.session = Some(session);
                let mut commands = vec![];
                if matches!(self.ceremony, Some(Ceremony::Add)) {
                    commands.push(match create_credential(unlocked.email.clone()) {
                        Ok(command) => command,
                        Err(error) => {
                            self.ceremony = None;
                            Command::Error { error }
                        }
                    });
                }
                (Some(Login::Accepted), commands)
            }
            Err(error) => (Some(Login::Abandoned), vec![Command::Error { error }]),
        }
    }
}

#[cfg(feature = "vault")]
fn read_session(body: &[u8], wrap_key: &Key) -> Result<Session, Error> {
    let mut rest = body;
    let decoded = (|| {
        let decoded = (
            Identifier::decode(&mut rest)?,
            u16::decode(&mut rest)?,
            u64::decode(&mut rest)?,
            <&[u8]>::decode(&mut rest)?,
        );
        rest.is_empty().then_some(decoded)
    })();
    let (user, device, peer, wrapped_root) = decoded.ok_or(Error::Frame(FrameError::Decode))?;
    let root = vault::unwrap_root(wrap_key, wrapped_root).map_err(Error::Vault)?;
    Ok(Session { user, device, peer, root })
}

#[cfg(feature = "vault")]
fn session_fetch(request: u32, method: Method, body: Vec<u8>) -> Command {
    Command::Fetch { request, method, path: String::from(SESSION_PATH), body }
}

#[cfg(feature = "vault")]
fn write_credential(unlocked: &Unlocked, body: &mut Vec<u8>) {
    unlocked.protocol.encode(body);
    unlocked.identity.as_slice().encode(body);
    unlocked.authentication_key.encode(body);
}

#[cfg(feature = "vault")]
fn read_credential(body: &[u8]) -> Option<(Vec<u8>, &[u8])> {
    let mut rest = body;
    let identity = <&[u8]>::decode(&mut rest)?;
    let output = <&[u8]>::decode(&mut rest)?;
    rest.is_empty().then(|| (identity.to_vec(), output))
}

#[cfg(feature = "vault")]
fn create_credential(name: String) -> Result<Command, Error> {
    let mut user = [0u8; USER_LENGTH];
    getrandom::fill(&mut user).map_err(|error| Error::Vault(VaultError::Random(error)))?;
    Ok(Command::CreateCredential {
        request: CREATE_CREDENTIAL_REQUEST,
        user: user.to_vec(),
        name,
        salt: PRF_SALT.to_vec(),
    })
}

#[cfg(feature = "vault")]
fn get_credential(allow: Vec<Vec<u8>>) -> Command {
    Command::GetCredential { request: GET_CREDENTIAL_REQUEST, allow, salt: PRF_SALT.to_vec() }
}

#[cfg(feature = "vault")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Login {
    Accepted,
    Refused,
    Unreachable,
    Unregistered,
    Abandoned,
}

#[cfg(feature = "vault")]
impl Login {
    /// ```
    /// # use app::{Language, event::Login};
    /// assert_eq!(Login::Unreachable.display(Language::Ja), Some("サーバーに接続できません"));
    /// assert_eq!(Login::Accepted.display(Language::Ja), None);
    /// ```
    pub const fn display(self, language: Language) -> Option<&'static str> {
        match (self, language) {
            (Self::Accepted | Self::Abandoned, _) => None,
            (Self::Refused, Language::En(_)) => Some("Email or password is incorrect"),
            (Self::Refused, Language::Ja) => Some("メールアドレスかパスワードが違います"),
            (Self::Unreachable, Language::En(_)) => Some("Cannot reach the server"),
            (Self::Unreachable, Language::Ja) => Some("サーバーに接続できません"),
            (Self::Unregistered, Language::En(_)) => Some("Could not create the account"),
            (Self::Unregistered, Language::Ja) => Some("アカウントを作成できませんでした"),
        }
    }
}

#[cfg(feature = "vault")]
pub trait Keeper<S: FileStore> {
    fn close(&self);
    fn editing(&self) -> bool;
    fn refresh(&mut self) -> bool;
    fn draw_conflict(&self) -> Vec<Command>;
    fn resume(&mut self) -> (Vec<Event>, Vec<Command>);
    fn held(&mut self) -> Option<Vec<u8>>;
    fn process_file(&mut self, request: u32, event: FileEvent) -> Result<Vec<u8>, Vec<Command>>;
    fn process_visibility(
        &mut self,
        state: VisibilityState,
        editing: bool,
    ) -> (Vec<Event>, Vec<Command>);
    fn process_timeout(&mut self, request: u32, editing: bool) -> (Vec<Event>, Vec<Command>);
    fn process_response(
        &mut self,
        response: &Response,
        editing: bool,
    ) -> (Vec<Event>, Vec<Command>);
    fn process_session(&mut self, response: &Response, editing: bool)
    -> (Vec<Event>, Vec<Command>);
    fn process_lost(&mut self) -> (Vec<Event>, Vec<Command>);
    fn process_opened(&mut self, opened: Opened<S>) -> (Vec<Event>, Vec<Command>);
    fn process_attached(&mut self, editing: bool) -> (Vec<Event>, Vec<Command>);
}

#[cfg(feature = "vault")]
pub trait Handler: Sized {
    type Store: FileStore;
    type Desk: Keeper<Self::Store>;

    fn desk(&mut self) -> &mut Self::Desk;
    fn redraw(&mut self) -> Vec<Command>;
    fn import(&mut self, body: &[u8]) -> Vec<Command>;

    fn editing(&self) -> bool {
        false
    }

    fn find(
        identifier: file_store::Identifier,
    ) -> impl Future<Output = Result<file_store::Identifier, FileStoreError>>
    where
        Self::Store: Mount,
    {
        async move { Ok(identifier.find(&<Self::Store as Mount>::versions(identifier.name).await?)) }
    }
    fn set<B: Body + PartialEq>(store: &mut Self::Store, records: &mut [Record<B>]) -> bool {
        let mut existing = BTreeMap::new();
        for (id, bytes) in store.range(0, u32::MAX) {
            if Record::<B>::matches(bytes)
                && let Some(identifier) = identify(bytes)
            {
                existing.entry(identifier).or_insert(id);
            }
        }
        let mut changed = false;
        for record in records {
            let identifier: Identifier = record.head.get();
            let id = match existing.get(&identifier) {
                Some(&id) => {
                    if let Some(present) = store.decode::<Record<B>>(id) {
                        if present.body == record.body {
                            record.head = present.head;
                            continue;
                        }
                        record.head.set(present.head.get::<Created>());
                    }
                    id
                }
                None => {
                    let id = store.issue_id();
                    existing.insert(identifier, id);
                    id
                }
            };
            store.encode(id, record);
            changed = true;
        }
        changed
    }

    fn ready(
        viewport_width_in_px: f64,
        viewport_height_in_px: f64,
        rem_in_px: f64,
        now_in_ms: u64,
        timezone_offset_minutes: i32,
        color_scheme: ColorScheme,
        query: String,
    ) -> impl Future<Output = Self>;
    fn initial_draw(&mut self) -> (Vec<Event>, Vec<Command>);
    fn close(&mut self) -> Vec<Command> {
        self.desk().close();
        vec![]
    }

    fn process_element(&mut self, event: &ElementEvent) -> (Vec<Event>, Vec<Command>);

    fn process_gesture(
        &mut self,
        _gesture: &Gesture,
        _pointer: &Pointer,
    ) -> (Vec<Event>, Vec<Command>) {
        (vec![], vec![])
    }

    fn process_resize(&mut self, _width: f64, _height: f64) -> (Vec<Event>, Vec<Command>) {
        (vec![], vec![])
    }

    fn process_scroll(&mut self, _x: f64, _y: f64) -> (Vec<Event>, Vec<Command>) {
        (vec![], vec![])
    }

    fn process_visibility(&mut self, state: VisibilityState) -> (Vec<Event>, Vec<Command>) {
        let editing = self.editing();
        self.desk().process_visibility(state, editing)
    }

    fn process_fullscreen(&mut self, _event: FullscreenEvent) -> (Vec<Event>, Vec<Command>) {
        (vec![], vec![])
    }

    fn process_visual_viewport(
        &mut self,
        _event: &VisualViewportEvent,
    ) -> (Vec<Event>, Vec<Command>) {
        (vec![], vec![])
    }

    fn process_file(&mut self, request: u32, event: FileEvent) -> (Vec<Event>, Vec<Command>) {
        let commands = match self.desk().process_file(request, event) {
            Ok(bytes) => self.import(&bytes),
            Err(commands) => commands,
        };
        (vec![], commands)
    }

    fn process_timeout(&mut self, request: u32) -> (Vec<Event>, Vec<Command>) {
        let editing = self.editing();
        self.desk().process_timeout(request, editing)
    }

    fn process_response(&mut self, response: &Response) -> (Vec<Event>, Vec<Command>) {
        let editing = self.editing();
        self.desk().process_response(response, editing)
    }

    fn process_session(&mut self, response: &Response) -> (Vec<Event>, Vec<Command>) {
        let editing = self.editing();
        self.desk().process_session(response, editing)
    }

    fn resume(&mut self) -> (Vec<Event>, Vec<Command>) {
        if self.editing() || self.desk().editing() {
            return (vec![], vec![]);
        }
        let (events, mut commands) = self.desk().resume();
        if self.desk().refresh() {
            commands.extend(self.redraw());
            commands.extend(self.desk().draw_conflict());
        }
        (events, commands)
    }

    fn process_lost(&mut self) -> (Vec<Event>, Vec<Command>) {
        self.desk().process_lost()
    }

    fn process_opened(&mut self, opened: Opened<Self::Store>) -> (Vec<Event>, Vec<Command>) {
        self.desk().process_opened(opened)
    }

    fn process_attached(&mut self) -> (Vec<Event>, Vec<Command>) {
        let held = self.desk().held();
        let mut commands = held.map(|bytes| self.import(&bytes)).unwrap_or_default();
        let editing = self.editing();
        let (events, attached) = self.desk().process_attached(editing);
        commands.extend(attached);
        (events, commands)
    }

    fn process_persistent(&mut self) -> (Vec<Event>, Vec<Command>) {
        (vec![], vec![])
    }

    fn process_best_effort(&mut self) -> (Vec<Event>, Vec<Command>) {
        (vec![], vec![])
    }

    fn process_connection(
        &mut self,
        _connection: u32,
        _event: ConnectionEvent,
    ) -> (Vec<Event>, Vec<Command>) {
        (vec![], vec![])
    }
}

#[cfg(all(test, feature = "vault"))]
mod keyring_tests {
    use alloc::{string::String, vec, vec::Vec};

    use super::*;
    use crate::{Input, Output, credential, object::Identifier, vault};

    #[test]
    fn a_password_activates_and_a_passkey_wraps_its_root_for_a_later_login() {
        let identity = vec![5u8; 16];
        let output = [6u8; credential::KEY_LENGTH];
        let stretch = credential::extract(&output);
        let authentication_key = credential::authentication_key(&stretch);
        let wrap_key = credential::wrap_key(&stretch);
        let credential_body = |output: &[u8]| {
            let mut body = Vec::new();
            identity.as_slice().encode(&mut body);
            output.encode(&mut body);
            body
        };
        let respond = |keyring: &mut Keyring, request: u32, status: u16, body: Vec<u8>| {
            keyring.process_session(&Response { request, status, body }).1
        };
        let submit =
            |keyring: &mut Keyring, query: &str| keyring.unlock(&Form::from(query)).unwrap();
        let session_body = |wrap_key: &credential::Key, root: &vault::Root| {
            let mut body = Vec::new();
            Identifier([3; 16]).encode(&mut body);
            1u16.encode(&mut body);
            9u64.encode(&mut body);
            vault::wrap_root(wrap_key, root).unwrap().encode(&mut body);
            body
        };

        let mut keyring = Keyring::LOCKED;
        assert!(matches!(
            keyring.unlock(&Form::from("create=on&email=a%40example.jp")),
            Err(Error::Credential(credential::CredentialError::Password))
        ));
        assert!(!keyring.is_unlocked());

        let password = credential::stretch("a@example.jp", "passphrase").unwrap();
        for status in [201, 409] {
            let mut keyring = Keyring::LOCKED;
            let commands =
                submit(&mut keyring, "create=on&email=a%40example.jp&password=passphrase");
            let Some(Command::Fetch { request: REGISTER_REQUEST, body, .. }) = commands.last()
            else {
                panic!("{commands:?}");
            };
            let mut rest = body.as_slice();
            assert_eq!(u8::decode(&mut rest), Some(credential::PROTOCOL));
            assert_eq!(<&str>::decode(&mut rest), Some("a@example.jp"));
            assert_eq!(
                <credential::Key>::decode(&mut rest),
                Some(credential::authentication_key(&password))
            );
            assert!(
                vault::unwrap_root(
                    &credential::wrap_key(&password),
                    <&[u8]>::decode(&mut rest).unwrap()
                )
                .is_ok()
            );
            assert!(rest.is_empty());
            assert!(matches!(
                respond(&mut keyring, REGISTER_REQUEST, status, Vec::new()).as_slice(),
                [Command::Fetch { request: LOGIN_REQUEST, .. }]
            ));
        }
        let mut keyring = Keyring::LOCKED;
        submit(&mut keyring, "create=on&email=a%40example.jp&password=passphrase");
        assert!(respond(&mut keyring, REGISTER_REQUEST, 403, Vec::new()).is_empty());

        let mut login = Vec::new();
        credential::PASSKEY_PROTOCOL.encode(&mut login);
        identity.as_slice().encode(&mut login);
        authentication_key.encode(&mut login);
        let root = vault::Root {
            generation: vault::FIRST_GENERATION,
            key:        [8u8; credential::KEY_LENGTH],
        };
        let mut keyring = Keyring::LOCKED;
        let commands = submit(&mut keyring, "email=");
        assert_eq!(
            commands.last(),
            Some(&Command::GetCredential {
                request: GET_CREDENTIAL_REQUEST,
                allow:   Vec::new(),
                salt:    credential::PRF_SALT.to_vec(),
            })
        );
        assert!(keyring.is_unlocked());
        assert_eq!(
            respond(&mut keyring, GET_CREDENTIAL_REQUEST, 200, credential_body(&output)),
            [Command::Fetch {
                request: LOGIN_REQUEST,
                method:  Method::Put,
                path:    String::from("/api/v1/session"),
                body:    login,
            }]
        );
        assert!(
            respond(&mut keyring, LOGIN_REQUEST, 200, session_body(&wrap_key, &root)).is_empty()
        );
        assert_eq!(keyring.session().map(|s| *s.root()), Some(root));
        let mut keyring = Keyring::LOCKED;
        submit(&mut keyring, "email=");
        assert!(matches!(
            respond(&mut keyring, GET_CREDENTIAL_REQUEST, 0, b"NotAllowedError".to_vec()).as_slice(),
            [Command::Error { error: Error::Credential(credential::CredentialError::Ceremony(name)) }]
                if name == "NotAllowedError"
        ));
        assert!(!keyring.is_unlocked());
        submit(&mut keyring, "email=");
        assert!(matches!(
            respond(&mut keyring, GET_CREDENTIAL_REQUEST, 200, credential_body(&[])).as_slice(),
            [Command::Error { error: Error::Credential(credential::CredentialError::Output(0)) }]
        ));
        assert!(!keyring.is_unlocked());

        let mut keyring = Keyring::LOCKED;
        let commands = submit(&mut keyring, "email=a%40example.jp&password=passphrase");
        assert!(matches!(commands.last(), Some(Command::Fetch { request: LOGIN_REQUEST, .. })));
        let root = vault::Root {
            generation: vault::FIRST_GENERATION,
            key:        [7u8; credential::KEY_LENGTH],
        };
        let commands = respond(
            &mut keyring,
            LOGIN_REQUEST,
            200,
            session_body(&credential::wrap_key(&password), &root),
        );
        let [Command::CreateCredential { request: CREATE_CREDENTIAL_REQUEST, user, name, salt }] =
            commands.as_slice()
        else {
            panic!("{commands:?}");
        };
        assert_eq!((user.len(), name.as_str()), (16, "a@example.jp"));
        assert_eq!(salt, credential::PRF_SALT);
        assert_eq!(
            respond(&mut keyring, CREATE_CREDENTIAL_REQUEST, 200, credential_body(&[])),
            [Command::GetCredential {
                request: GET_CREDENTIAL_REQUEST,
                allow:   vec![identity.clone()],
                salt:    credential::PRF_SALT.to_vec(),
            }]
        );
        let commands = respond(&mut keyring, GET_CREDENTIAL_REQUEST, 200, credential_body(&output));
        let [Command::Fetch { request: WRAPPER_REQUEST, method: Method::Put, path, body }] =
            commands.as_slice()
        else {
            panic!("{commands:?}");
        };
        assert_eq!(path, "/api/v1/account/wrapper");
        let mut rest = body.as_slice();
        assert_eq!(u8::decode(&mut rest), Some(credential::PASSKEY_PROTOCOL));
        assert_eq!(<&[u8]>::decode(&mut rest), Some(identity.as_slice()));
        assert_eq!(<credential::Key>::decode(&mut rest), Some(authentication_key));
        assert_eq!(vault::unwrap_root(&wrap_key, <&[u8]>::decode(&mut rest).unwrap()), Ok(root));
        assert!(rest.is_empty());
        assert_eq!(keyring.session().map(|s| *s.root()), Some(root));
    }
}

pub mod file {
    use alloc::{vec, vec::Vec};
    use core::{
        option::Option::{self, None, Some},
        primitive::{u8, u32, usize},
    };

    use crate::{
        event::FileEvent,
        host::{Command, dom},
    };

    #[derive(Debug, PartialEq)]
    pub enum Progress {
        Pending(Vec<Command>),
        Complete(Vec<u8>),
        Unreadable,
    }

    pub struct Read {
        request: u32,
        bytes:   Option<Vec<u8>>,
    }

    impl Read {
        pub const NONE: Self = Self { request: 0, bytes: None };

        pub fn start(&mut self, id: dom::Id) -> Command {
            self.request = self.request.wrapping_add(1);
            self.bytes = Some(Vec::new());
            Command::ReadFile { id, request: self.request, offset: 0 }
        }

        pub fn process(&mut self, id: dom::Id, request: u32, event: FileEvent) -> Progress {
            let Some(bytes) = self.bytes.as_mut().filter(|_| request == self.request) else {
                return Progress::Pending(vec![]);
            };
            let FileEvent::Part { size, bytes: part } = event else {
                self.bytes = None;
                return Progress::Unreadable;
            };
            bytes.extend_from_slice(&part);
            if bytes.len() >= size as usize {
                return Progress::Complete(self.bytes.take().unwrap_or_default());
            }
            if part.is_empty() {
                self.bytes = None;
                return Progress::Unreadable;
            }
            Progress::Pending(vec![Command::ReadFile { id, request, offset: bytes.len() as u32 }])
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::Rng;

        fn id() -> dom::Id {
            dom::Id::new(&[(dom::Tag::Main, 0), (dom::Tag::Input, 1)])
        }

        fn start(read: &mut Read) -> u32 {
            match read.start(id()) {
                Command::ReadFile { request, offset: 0, .. } => request,
                command => panic!("{command:?}"),
            }
        }

        fn part(size: usize, bytes: &[u8]) -> FileEvent {
            FileEvent::Part { size: size as u32, bytes: bytes.to_vec() }
        }

        #[test]
        fn parts_are_joined_in_order_until_the_size_is_reached() {
            for seed in 0..200 {
                let mut rng = Rng::new(seed);
                let length = rng.below(200);
                let file = rng.bytes(length);
                let mut read = Read::NONE;
                let request = start(&mut read);
                let mut offset = 0;
                let complete = loop {
                    let end = (offset + 1 + rng.below(40)).min(file.len());
                    match read.process(id(), request, part(file.len(), &file[offset..end])) {
                        Progress::Pending(commands) => {
                            assert_eq!(
                                commands,
                                [Command::ReadFile { id: id(), request, offset: end as u32 }],
                                "seed {seed}"
                            );
                            offset = end;
                        }
                        Progress::Complete(bytes) => break bytes,
                        Progress::Unreadable => panic!("seed {seed}: unreadable"),
                    }
                };
                assert_eq!(complete, file, "seed {seed}");
                assert_eq!(read.process(id(), request, part(0, &[])), Progress::Pending(vec![]));
            }
        }

        #[test]
        fn a_part_of_a_read_started_earlier_is_ignored() {
            let mut read = Read::NONE;
            assert_eq!(read.process(id(), 0, part(0, &[])), Progress::Pending(vec![]));
            let earlier = start(&mut read);
            let request = start(&mut read);
            assert_ne!(earlier, request);
            assert_eq!(read.process(id(), earlier, part(2, b"x")), Progress::Pending(vec![]));
            assert_eq!(
                read.process(id(), earlier, FileEvent::Unreadable),
                Progress::Pending(vec![])
            );
            assert_eq!(
                read.process(id(), request, part(2, b"ab")),
                Progress::Complete(b"ab".to_vec())
            );
        }

        #[test]
        fn a_read_ends_unreadable_on_a_failure_or_a_part_that_adds_nothing() {
            let mut read = Read::NONE;
            let request = start(&mut read);
            assert_eq!(read.process(id(), request, FileEvent::Unreadable), Progress::Unreadable);
            assert_eq!(read.process(id(), request, part(1, b"a")), Progress::Pending(vec![]));

            let request = start(&mut read);
            assert!(matches!(read.process(id(), request, part(3, b"a")), Progress::Pending(_)));
            assert_eq!(read.process(id(), request, part(3, &[])), Progress::Unreadable);
            assert_eq!(read.process(id(), request, part(3, b"bc")), Progress::Pending(vec![]));
        }
    }
}

pub mod store {
    use alloc::{string::String, vec, vec::Vec};
    use core::{
        cmp::PartialEq,
        iter::Iterator,
        mem::take,
        option::Option::{self, None, Some},
        primitive::{bool, u8, u32},
        result::Result::{self, Err, Ok},
    };

    use arbitrary_int::u2;

    use crate::{
        Error,
        event::{Event, Opened},
        file_store::{self, FileStore, FileStoreError, Mount},
        host::Command,
        object::{Body, ObjectError, Record},
    };

    crate::enumerate! {
        pub Persistence(u2) {
            Unsaved,
            Stored,
            Synced,
        }
    }

    impl Persistence {
        pub fn saved(self) -> bool {
            !matches!(self, Self::Unsaved)
        }
    }

    pub async fn open<S: Mount>(identifier: file_store::Identifier) -> Result<S, FileStoreError> {
        S::open(identifier, true).await.and_then(S::new)
    }

    pub fn lost<S: FileStore>(store: &mut Option<S>) -> Vec<(u32, Option<Vec<u8>>)> {
        match store.take() {
            Some(store) => {
                let pending = store.pending();
                store.close();
                pending
            }
            None => Vec::new(),
        }
    }

    pub fn opened<S: FileStore>(
        identifier: file_store::Identifier,
        store: &mut Option<S>,
        lost: &mut Vec<(u32, Option<Vec<u8>>)>,
        opened: Opened<S>,
    ) -> (Vec<Event>, Vec<Command>) {
        match opened.and_then(S::new) {
            Ok(mut reopened) => {
                reopened.replay(take(lost));
                *store = Some(reopened);
                (vec![Event::StoreAttached(identifier)], vec![])
            }
            Err(error) => {
                let reload = !matches!(error, FileStoreError::NoModificationAllowed(_));
                let mut commands = vec![Command::Error { error: Error::FileStore(error) }];
                if reload {
                    commands.push(Command::Reload);
                }
                (vec![], commands)
            }
        }
    }

    pub fn retryable(error: &FileStoreError) -> bool {
        matches!(error, FileStoreError::InvalidState(_) | FileStoreError::NoModificationAllowed(_))
    }

    pub fn failed(
        identifier: file_store::Identifier,
        error: FileStoreError,
    ) -> (Vec<Event>, Vec<Command>) {
        let events = if retryable(&error) { vec![Event::StoreLost(identifier)] } else { vec![] };
        (events, vec![Command::Error { error: Error::FileStore(error) }])
    }

    pub fn startup(
        identifier: file_store::Identifier,
        errors: &[Error],
    ) -> (Vec<Event>, Vec<Command>) {
        let mut failures = errors.iter().filter_map(|error| match error {
            Error::FileStore(error) => Some(error),
            _ => None,
        });
        match failures.next() {
            None => (vec![Event::StoreAttached(identifier)], vec![occupancy(identifier)]),
            Some(first) if retryable(first) || failures.any(retryable) => {
                (vec![Event::StoreLost(identifier)], vec![])
            }
            Some(_) => (vec![], vec![]),
        }
    }

    pub fn tenancy(identifier: file_store::Identifier) -> String {
        identifier.file("tenancy")
    }

    pub fn occupancy(identifier: file_store::Identifier) -> Command {
        Command::Occupancy { name: tenancy(identifier) }
    }

    pub fn vacancy(identifier: file_store::Identifier) -> Command {
        Command::Vacancy { name: tenancy(identifier) }
    }

    pub fn ids<B: Body>(store: &impl FileStore) -> impl Iterator<Item = u32> {
        store.range(0, u32::MAX).filter(|(_, bytes)| Record::<B>::matches(bytes)).map(|(id, _)| id)
    }

    pub fn list<B: Body>(store: &impl FileStore) -> Result<Vec<Record<B>>, ObjectError> {
        ids::<B>(store).map(|id| store.decode(id).ok_or(ObjectError::Decode(id))).collect()
    }
    #[cfg(test)]
    mod tests {
        use alloc::string::String;

        use super::*;
        use crate::{FrameError, Version};

        const IDENTIFIER: file_store::Identifier =
            file_store::Identifier { name: "x", version: Version([1, 0, 0]) };

        #[test]
        fn a_store_that_opened_is_occupied_and_one_that_may_open_later_is_lost() {
            let failed = |error| Error::FileStore(error);
            let busy = || failed(FileStoreError::NoModificationAllowed(String::new()));
            let broken = || failed(FileStoreError::Unsupported(String::new()));

            let (events, commands) = startup(IDENTIFIER, &[]);
            assert!(
                matches!(events[..], [Event::StoreAttached(identifier)] if identifier.name == IDENTIFIER.name)
            );
            assert_eq!(commands, [occupancy(IDENTIFIER)]);

            let (events, commands) = startup(IDENTIFIER, &[Error::Frame(FrameError::Decode)]);
            assert!(
                matches!(events[..], [Event::StoreAttached(identifier)] if identifier.name == IDENTIFIER.name)
            );
            assert_eq!(commands, [occupancy(IDENTIFIER)]);

            for errors in [vec![busy()], vec![broken(), busy()], vec![busy(), broken()]] {
                let (events, commands) = startup(IDENTIFIER, &errors);
                assert!(
                    matches!(events[..], [Event::StoreLost(identifier)] if identifier.name == IDENTIFIER.name)
                );
                assert!(commands.is_empty());
            }

            let (events, commands) = startup(IDENTIFIER, &[broken()]);
            assert!(events.is_empty());
            assert!(commands.is_empty());
        }

        #[test]
        fn occupancy_and_vacancy_name_the_same_tenancy() {
            assert_eq!(tenancy(IDENTIFIER), "x.000001.tenancy");
            assert_eq!(occupancy(IDENTIFIER), Command::Occupancy { name: tenancy(IDENTIFIER) });
            assert_eq!(vacancy(IDENTIFIER), Command::Vacancy { name: tenancy(IDENTIFIER) });
        }
    }
}

pub mod gesture {
    use core::{
        clone::Clone,
        cmp::{Eq, PartialEq},
        fmt::Debug,
        marker::Copy,
        mem::take,
        option::Option::{self, None, Some},
        primitive::{bool, f64, u32},
    };

    use crate::host::{ElementEvent, EventType};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Device {
        Touch,
        Mouse,
    }

    pub fn detect_device(pointer_coarse: bool) -> Device {
        if pointer_coarse { Device::Touch } else { Device::Mouse }
    }

    #[derive(Debug, Clone, Copy)]
    pub struct Thresholds {
        pub long_press_in_ms:         f64,
        pub long_press_slop_in_px:    f64,
        pub drag_start_in_px:         f64,
        pub swipe_min_in_px:          f64,
        pub swipe_min_velocity:       f64,
        pub swipe_max_in_ms:          f64,
        pub swipe_rest_max_in_ms:     f64,
        pub tap_max_in_ms:            f64,
        pub tap_slop_in_px:           f64,
        pub two_pointer_commit_in_px: f64,
        pub pinch_dot_max:            f64,
    }

    impl Thresholds {
        pub const MOUSE: Self = Self {
            long_press_in_ms:         251.0,
            long_press_slop_in_px:    9.0,
            drag_start_in_px:         10.0,
            swipe_min_in_px:          50.0,
            swipe_min_velocity:       0.5,
            swipe_max_in_ms:          250.0,
            swipe_rest_max_in_ms:     32.0,
            tap_max_in_ms:            250.0,
            tap_slop_in_px:           9.0,
            two_pointer_commit_in_px: 8.0,
            pinch_dot_max:            0.0,
        };

        pub const TOUCH: Self = Self {
            long_press_in_ms:         500.0,
            long_press_slop_in_px:    16.0,
            drag_start_in_px:         16.0,
            swipe_min_in_px:          50.0,
            swipe_min_velocity:       0.5,
            swipe_max_in_ms:          300.0,
            swipe_rest_max_in_ms:     32.0,
            tap_max_in_ms:            300.0,
            tap_slop_in_px:           16.0,
            two_pointer_commit_in_px: 8.0,
            pinch_dot_max:            0.0,
        };

        #[must_use]
        pub const fn for_device(device: Device) -> Self {
            match device {
                Device::Mouse => Self::MOUSE,
                Device::Touch => Self::TOUCH,
            }
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub enum Gesture {
        Tap,
        LongPress,
        SwipeUp,
        SwipeDown,
        SwipeLeft,
        SwipeRight,
        Drag { x: f64, y: f64 },
        DragEnd,
        DragCancel,
        Pinch { scale: f64, center_x: f64, center_y: f64 },
        PinchEnd,
    }

    fn measure_distance(x0: f64, y0: f64, x1: f64, y1: f64) -> f64 {
        let dx = x1 - x0;
        let dy = y1 - y0;
        libm::sqrt(dx * dx + dy * dy)
    }

    #[derive(Debug, Clone, Copy)]
    struct TrackedPointer {
        id:         u32,
        start_x:    f64,
        start_y:    f64,
        start_time: f64,
        current_x:  f64,
        current_y:  f64,
    }

    impl TrackedPointer {
        const fn new(id: u32, x: f64, y: f64, time: f64) -> Self {
            Self { id, start_x: x, start_y: y, start_time: time, current_x: x, current_y: y }
        }

        fn displacement(&self) -> (f64, f64) {
            (self.current_x - self.start_x, self.current_y - self.start_y)
        }

        fn travelled(&self) -> f64 {
            measure_distance(self.start_x, self.start_y, self.current_x, self.current_y)
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum TwoPointerMode {
        Pan,
        Pinch,
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum FoldedInput {
        Pan { x: f64, y: f64 },
        Pinch { scale: f64, center_x: f64, center_y: f64 },
        None,
    }

    #[derive(Debug, Clone, Copy)]
    struct TwoPointerState {
        primary:   Option<TrackedPointer>,
        secondary: Option<TrackedPointer>,
        mode:      Option<TwoPointerMode>,
    }

    impl TwoPointerState {
        const NONE: Self = Self { primary: None, secondary: None, mode: None };

        #[must_use]
        fn add(self, id: u32, x: f64, y: f64, time: f64) -> Self {
            match (self.primary, self.secondary) {
                (None, _) => Self { primary: Some(TrackedPointer::new(id, x, y, time)), ..self },
                (Some(_), None) => Self {
                    secondary: Some(TrackedPointer::new(id, x, y, time)),
                    mode: None,
                    ..self
                },
                (Some(_), Some(_)) => self,
            }
        }

        #[must_use]
        fn move_to(self, id: u32, x: f64, y: f64) -> Self {
            let moved = |p: TrackedPointer| TrackedPointer { current_x: x, current_y: y, ..p };
            if self.primary.is_some_and(|p| p.id == id) {
                Self { primary: self.primary.map(moved), ..self }
            } else if self.secondary.is_some_and(|s| s.id == id) {
                Self { secondary: self.secondary.map(moved), ..self }
            } else {
                self
            }
        }

        #[must_use]
        fn remove(self, id: u32) -> (Self, Option<TwoPointerMode>) {
            if self.primary.is_some_and(|p| p.id == id) {
                (Self { primary: self.secondary, secondary: None, mode: None }, self.mode)
            } else if self.secondary.is_some_and(|s| s.id == id) {
                (Self { secondary: None, mode: None, ..self }, self.mode)
            } else {
                (self, None)
            }
        }

        #[must_use]
        fn primary_id(&self) -> Option<u32> {
            self.primary.map(|p| p.id)
        }

        #[must_use]
        fn secondary_id(&self) -> Option<u32> {
            self.secondary.map(|p| p.id)
        }

        #[must_use]
        fn primary_position(&self) -> Option<(f64, f64)> {
            self.primary.map(|p| (p.current_x, p.current_y))
        }

        #[must_use]
        fn primary_start_time(&self) -> Option<f64> {
            self.primary.map(|p| p.start_time)
        }

        #[must_use]
        fn primary_start(&self) -> Option<(f64, f64)> {
            self.primary.map(|p| (p.start_x, p.start_y))
        }

        #[must_use]
        fn fold(&mut self, thresholds: &Thresholds) -> FoldedInput {
            let (Some(p), Some(s)) = (self.primary, self.secondary) else {
                return FoldedInput::None;
            };

            let mode = match self.mode {
                Some(mode) => mode,
                None => {
                    let commit = thresholds.two_pointer_commit_in_px;
                    if !(p.travelled() > commit && s.travelled() > commit) {
                        return FoldedInput::None;
                    }
                    let d1 = p.displacement();
                    let d2 = s.displacement();
                    let dot = d1.0 * d2.0 + d1.1 * d2.1;
                    let mode = if dot < thresholds.pinch_dot_max {
                        TwoPointerMode::Pinch
                    } else {
                        TwoPointerMode::Pan
                    };
                    self.mode = Some(mode);
                    mode
                }
            };

            let center_x = (p.current_x + s.current_x) / 2.0;
            let center_y = (p.current_y + s.current_y) / 2.0;
            match mode {
                TwoPointerMode::Pan => FoldedInput::Pan { x: center_x, y: center_y },
                TwoPointerMode::Pinch => {
                    let start_distance =
                        measure_distance(p.start_x, p.start_y, s.start_x, s.start_y);
                    if start_distance <= 0.0 {
                        return FoldedInput::None;
                    }
                    let current_distance =
                        measure_distance(p.current_x, p.current_y, s.current_x, s.current_y);
                    FoldedInput::Pinch {
                        scale: current_distance / start_distance,
                        center_x,
                        center_y,
                    }
                }
            }
        }
    }

    #[derive(Debug)]
    pub struct Pointer {
        is_down:          bool,
        start_x:          f64,
        start_y:          f64,
        current_x:        f64,
        current_y:        f64,
        start_time:       f64,
        last_move_x:      f64,
        last_move_y:      f64,
        last_move_time:   f64,
        move_velocity:    f64,
        is_dragging:      bool,
        long_press_fired: bool,
        cancelled:        bool,
        two_pointers:     TwoPointerState,
        panning:          bool,
        origin:           Option<ElementEvent>,
    }

    impl Pointer {
        pub const NONE: Self = Self {
            is_down:          false,
            start_x:          0.0,
            start_y:          0.0,
            current_x:        0.0,
            current_y:        0.0,
            start_time:       0.0,
            last_move_x:      0.0,
            last_move_y:      0.0,
            last_move_time:   0.0,
            move_velocity:    0.0,
            is_dragging:      false,
            long_press_fired: false,
            cancelled:        false,
            two_pointers:     TwoPointerState::NONE,
            panning:          false,
            origin:           None,
        };

        #[must_use]
        pub fn track(&mut self, event: &ElementEvent, thresholds: &Thresholds) -> Option<Gesture> {
            let (id, x, y, time) =
                (event.pointer_id, event.client_x, event.client_y, event.time_stamp);
            match event.event_type {
                EventType::PointerDown => self.track_down(event),
                EventType::PointerMove => self.track_move(id, x, y, time, thresholds),
                EventType::PointerUp | EventType::PointerCancel => {
                    self.track_up(&event.event_type, id, x, y, time, thresholds)
                }
                _ => None,
            }
        }

        #[must_use]
        pub const fn origin(&self) -> Option<&ElementEvent> {
            self.origin.as_ref()
        }

        #[must_use]
        pub const fn current(&self) -> (f64, f64) {
            (self.current_x, self.current_y)
        }

        fn distance(&self) -> f64 {
            measure_distance(self.start_x, self.start_y, self.current_x, self.current_y)
        }

        fn resynced(&self) -> bool {
            self.two_pointers
                .primary_start()
                .is_some_and(|(x, y)| x != self.start_x || y != self.start_y)
        }

        fn track_down(&mut self, event: &ElementEvent) -> Option<Gesture> {
            let (id, x, y, time) =
                (event.pointer_id, event.client_x, event.client_y, event.time_stamp);
            if self.two_pointers.primary_id() == Some(id)
                || self.two_pointers.secondary_id() == Some(id)
            {
                self.two_pointers = self.two_pointers.move_to(id, x, y);
                return None;
            }
            if self.two_pointers.primary_id().is_none() {
                self.start(event);
            }
            let second = self.two_pointers.secondary_id().is_none();
            self.two_pointers = self.two_pointers.add(id, x, y, time);
            if second && take(&mut self.is_dragging) { Some(Gesture::DragCancel) } else { None }
        }

        fn track_move(
            &mut self,
            id: u32,
            x: f64,
            y: f64,
            time: f64,
            thresholds: &Thresholds,
        ) -> Option<Gesture> {
            let is_primary = self.two_pointers.primary_id() == Some(id);
            let is_secondary = self.two_pointers.secondary_id() == Some(id);
            if !is_primary && !is_secondary {
                return None;
            }
            self.two_pointers = self.two_pointers.move_to(id, x, y);

            if self.two_pointers.secondary_id().is_some() {
                return self.track_fold(time, thresholds);
            }

            self.update(&EventType::PointerMove, x, y, time);
            self.detect(&EventType::PointerMove, time, thresholds)
        }

        fn track_up(
            &mut self,
            event_type: &EventType,
            id: u32,
            x: f64,
            y: f64,
            time: f64,
            thresholds: &Thresholds,
        ) -> Option<Gesture> {
            let is_primary = self.two_pointers.primary_id() == Some(id);
            let is_secondary = self.two_pointers.secondary_id() == Some(id);
            let had_secondary = self.two_pointers.secondary_id().is_some();

            if is_secondary || (is_primary && had_secondary) {
                let (next, ended) = self.two_pointers.remove(id);
                self.two_pointers = next;
                let gesture = self.end(event_type, ended, time, thresholds);
                self.resync_primary(is_primary);
                gesture
            } else if is_primary {
                self.update(event_type, x, y, time);
                let gesture = self.detect(event_type, time, thresholds);
                self.two_pointers = self.two_pointers.remove(id).0;
                gesture
            } else {
                None
            }
        }

        fn track_fold(&mut self, time: f64, thresholds: &Thresholds) -> Option<Gesture> {
            match self.two_pointers.fold(thresholds) {
                FoldedInput::None => None,
                FoldedInput::Pinch { scale, center_x, center_y } => {
                    Some(Gesture::Pinch { scale, center_x, center_y })
                }
                FoldedInput::Pan { x, y } => {
                    if !self.panning {
                        self.panning = true;
                        self.relocate(x, y);
                        return None;
                    }
                    self.update(&EventType::PointerMove, x, y, time);
                    self.detect(&EventType::PointerMove, time, thresholds)
                }
            }
        }

        fn end(
            &mut self,
            event_type: &EventType,
            ended: Option<TwoPointerMode>,
            time: f64,
            thresholds: &Thresholds,
        ) -> Option<Gesture> {
            match ended {
                None => None,
                Some(TwoPointerMode::Pinch) => Some(Gesture::PinchEnd),
                Some(TwoPointerMode::Pan) => {
                    if !take(&mut self.panning) {
                        return None;
                    }
                    let (cx, cy) = self.current();
                    self.update(event_type, cx, cy, time);
                    self.detect(event_type, time, thresholds)
                }
            }
        }

        fn resync_primary(&mut self, promoted: bool) {
            let Some((x, y)) = self.two_pointers.primary_position() else {
                return self.clear();
            };
            self.relocate(x, y);
            if promoted {
                let time = self.two_pointers.primary_start_time().unwrap_or(self.start_time);
                self.start_time = time;
                self.last_move_time = time;
                self.long_press_fired = false;
            }
        }

        fn start(&mut self, event: &ElementEvent) {
            let (x, y, time) = (event.client_x, event.client_y, event.time_stamp);
            *self = Self {
                is_down:          true,
                start_x:          x,
                start_y:          y,
                current_x:        x,
                current_y:        y,
                start_time:       time,
                last_move_x:      x,
                last_move_y:      y,
                last_move_time:   time,
                move_velocity:    0.0,
                is_dragging:      false,
                long_press_fired: false,
                cancelled:        false,
                two_pointers:     self.two_pointers,
                panning:          self.panning,
                origin:           Some(event.clone()),
            };
        }

        fn relocate(&mut self, x: f64, y: f64) {
            if x != self.start_x || y != self.start_y {
                self.origin = None;
            }
            self.start_x = x;
            self.start_y = y;
            self.current_x = x;
            self.current_y = y;
            self.last_move_x = x;
            self.last_move_y = y;
            self.move_velocity = 0.0;
            self.is_dragging = false;
            self.cancelled = false;
        }

        fn update(&mut self, event_type: &EventType, x: f64, y: f64, time: f64) {
            match event_type {
                EventType::PointerMove => {
                    let move_dt = time - self.last_move_time;
                    if move_dt > 0.0 {
                        self.move_velocity =
                            measure_distance(self.last_move_x, self.last_move_y, x, y) / move_dt;
                    }
                    self.current_x = x;
                    self.current_y = y;
                    self.last_move_x = x;
                    self.last_move_y = y;
                    self.last_move_time = time;
                }
                EventType::PointerUp | EventType::PointerCancel => {
                    self.is_down = false;
                    self.current_x = x;
                    self.current_y = y;
                    self.cancelled = matches!(event_type, EventType::PointerCancel);
                }
                _ => {}
            }
        }

        fn clear(&mut self) {
            *self = Self { two_pointers: self.two_pointers, panning: self.panning, ..Self::NONE };
        }

        fn detect(
            &mut self,
            event_type: &EventType,
            current_time: f64,
            thresholds: &Thresholds,
        ) -> Option<Gesture> {
            match event_type {
                EventType::PointerUp | EventType::PointerCancel => {
                    self.detect_release(current_time, thresholds)
                }
                EventType::PointerMove => self.detect_move(current_time, thresholds),
                _ => None,
            }
        }

        fn detect_release(
            &mut self,
            current_time: f64,
            thresholds: &Thresholds,
        ) -> Option<Gesture> {
            if self.is_dragging {
                self.is_dragging = false;
                return Some(if self.cancelled { Gesture::DragCancel } else { Gesture::DragEnd });
            }

            if self.cancelled || self.resynced() {
                return None;
            }

            let dt = current_time - self.start_time;
            if dt <= 0.0 {
                return None;
            }
            let distance = self.distance();

            let rest_dt = current_time - self.last_move_time;
            let release_velocity = if rest_dt > 0.0 {
                measure_distance(self.last_move_x, self.last_move_y, self.current_x, self.current_y)
                    / rest_dt
            } else {
                0.0
            };
            let velocity = if rest_dt <= thresholds.swipe_rest_max_in_ms {
                libm::fmax(self.move_velocity, release_velocity)
            } else {
                release_velocity
            };
            if velocity > thresholds.swipe_min_velocity
                && distance > thresholds.swipe_min_in_px
                && dt < thresholds.swipe_max_in_ms
            {
                let dx = self.current_x - self.start_x;
                let dy = self.current_y - self.start_y;
                return Some(if libm::fabs(dx) > libm::fabs(dy) {
                    if dx > 0.0 { Gesture::SwipeRight } else { Gesture::SwipeLeft }
                } else if dy > 0.0 {
                    Gesture::SwipeDown
                } else {
                    Gesture::SwipeUp
                });
            }

            if self.long_press_fired {
                return None;
            }

            if dt > thresholds.long_press_in_ms && distance < thresholds.long_press_slop_in_px {
                return Some(Gesture::LongPress);
            }

            if dt < thresholds.tap_max_in_ms && distance < thresholds.tap_slop_in_px {
                return Some(Gesture::Tap);
            }

            None
        }

        fn detect_move(&mut self, current_time: f64, thresholds: &Thresholds) -> Option<Gesture> {
            if !self.is_down {
                return None;
            }

            let distance = self.distance();

            if !self.long_press_fired
                && !self.is_dragging
                && !self.resynced()
                && distance < thresholds.long_press_slop_in_px
                && current_time - self.start_time > thresholds.long_press_in_ms
            {
                self.long_press_fired = true;
                return Some(Gesture::LongPress);
            }

            if distance <= thresholds.drag_start_in_px {
                return None;
            }

            if self.is_dragging {
                return Some(Gesture::Drag { x: self.current_x, y: self.current_y });
            }

            let dt = current_time - self.start_time;
            if dt > 0.0
                && dt < thresholds.swipe_max_in_ms
                && distance / dt > thresholds.swipe_min_velocity
            {
                return None;
            }

            self.is_dragging = true;
            Some(Gesture::Drag { x: self.current_x, y: self.current_y })
        }
    }

    #[cfg(test)]
    mod gesture_tests {
        use alloc::{string::String, vec::Vec};

        use super::*;
        use crate::{
            bit::Zero,
            host::{Flags, KeyName, dom::Id},
        };

        pub(super) fn element_event(
            event_type: EventType,
            pointer_id: u32,
            x: f64,
            y: f64,
            time: f64,
        ) -> ElementEvent {
            ElementEvent {
                event_type,
                id: Id(Vec::new()),
                key: KeyName::Other,
                flags: Flags::ZERO,
                value: String::new(),
                client_x: x,
                client_y: y,
                local_x: x,
                local_y: y,
                time_stamp: time,
                pointer_id,
            }
        }

        fn gestures_of(events: &[(EventType, f64, f64, f64)], th: &Thresholds) -> Vec<Gesture> {
            let mut pointer = Pointer::NONE;
            events
                .iter()
                .filter_map(|(event_type, x, y, time)| {
                    pointer.track(&element_event(*event_type, 1, *x, *y, *time), th)
                })
                .collect()
        }

        #[test]
        fn swipe_right_fires() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 100.0, 100.0, 0.0),
                    (EventType::PointerMove, 200.0, 100.0, 50.0),
                    (EventType::PointerUp, 260.0, 100.0, 100.0),
                ],
                &th,
            );
            assert_eq!(got, [Gesture::SwipeRight]);
        }

        #[test]
        fn swipe_direction_follows_the_dominant_axis() {
            let th = Thresholds::MOUSE;
            let release = |x: f64, y: f64| {
                gestures_of(
                    &[
                        (EventType::PointerDown, 100.0, 100.0, 0.0),
                        (EventType::PointerUp, x, y, 100.0),
                    ],
                    &th,
                )
            };
            assert_eq!(release(0.0, 110.0), [Gesture::SwipeLeft]);
            assert_eq!(release(90.0, 0.0), [Gesture::SwipeUp]);
            assert_eq!(release(110.0, 200.0), [Gesture::SwipeDown]);
        }

        #[test]
        fn a_swipe_fires_without_any_move_event() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 100.0, 100.0, 0.0),
                    (EventType::PointerUp, 260.0, 100.0, 100.0),
                ],
                &th,
            );
            assert_eq!(got, [Gesture::SwipeRight]);
        }

        #[test]
        fn swipe_fires_when_motion_continues_to_release() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 0.0, 0.0, 0.0),
                    (EventType::PointerMove, 100.0, 0.0, 50.0),
                    (EventType::PointerMove, 200.0, 0.0, 100.0),
                    (EventType::PointerUp, 260.0, 0.0, 120.0),
                ],
                &th,
            );
            assert_eq!(got, [Gesture::SwipeRight]);
        }

        #[test]
        fn swipe_does_not_fire_after_stopping_before_release() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 0.0, 0.0, 0.0),
                    (EventType::PointerMove, 150.0, 0.0, 20.0),
                    (EventType::PointerUp, 150.0, 0.0, 249.0),
                ],
                &th,
            );
            assert_eq!(got, []);
        }

        #[test]
        fn a_swipe_fires_through_move_events_at_display_rate() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 0.0, 0.0, 0.0),
                    (EventType::PointerMove, 24.0, 0.0, 16.0),
                    (EventType::PointerMove, 48.0, 0.0, 32.0),
                    (EventType::PointerMove, 72.0, 0.0, 48.0),
                    (EventType::PointerMove, 96.0, 0.0, 64.0),
                    (EventType::PointerMove, 120.0, 0.0, 80.0),
                    (EventType::PointerUp, 120.0, 0.0, 81.0),
                ],
                &th,
            );
            assert_eq!(got, [Gesture::SwipeRight]);
        }

        #[test]
        fn a_swipe_fires_when_release_repeats_the_last_move_position() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 0.0, 0.0, 0.0),
                    (EventType::PointerMove, 100.0, 0.0, 50.0),
                    (EventType::PointerUp, 100.0, 0.0, 51.0),
                ],
                &th,
            );
            assert_eq!(got, [Gesture::SwipeRight]);
        }

        fn stroke(
            dx: f64,
            dy: f64,
            interval_in_ms: f64,
            count: u32,
            rest_in_ms: f64,
        ) -> Vec<(EventType, f64, f64, f64)> {
            let mut events = Vec::from([(EventType::PointerDown, 0.0, 0.0, 0.0)]);
            for i in 1..=count {
                let n = f64::from(i);
                events.push((EventType::PointerMove, dx * n, dy * n, interval_in_ms * n));
            }
            let n = f64::from(count);
            events.push((EventType::PointerUp, dx * n, dy * n, interval_in_ms * n + rest_in_ms));
            events
        }

        #[test]
        fn a_swipe_fires_when_release_rests_up_to_the_rest_window() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(&stroke(24.0, 0.0, 16.0, 5, th.swipe_rest_max_in_ms), &th);
            assert_eq!(got, [Gesture::SwipeRight]);
        }

        #[test]
        fn a_swipe_does_not_fire_when_release_rests_past_the_rest_window() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(&stroke(24.0, 0.0, 16.0, 5, th.swipe_rest_max_in_ms + 1.0), &th);
            assert_eq!(got, []);
        }

        #[test]
        fn a_touch_swipe_fires_through_move_events_at_high_refresh_rate() {
            let th = Thresholds::TOUCH;
            let got = gestures_of(&stroke(0.0, -12.0, 8.0, 16, 1.0), &th);
            assert_eq!(got, [Gesture::SwipeUp]);
        }

        #[test]
        fn a_slow_move_at_display_rate_is_a_drag() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(&stroke(-5.0, 0.0, 16.0, 40, 1.0), &th);
            assert_eq!(got.first(), Some(&Gesture::Drag { x: -15.0, y: 0.0 }));
            assert_eq!(got.last(), Some(&Gesture::DragEnd));
            assert!(got.iter().all(|g| matches!(g, Gesture::Drag { .. } | Gesture::DragEnd)));
        }

        #[test]
        fn a_fast_move_beyond_the_swipe_duration_becomes_a_drag() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(&stroke(24.0, 0.0, 16.0, 20, 1.0), &th);
            assert_eq!(got.first(), Some(&Gesture::Drag { x: 384.0, y: 0.0 }));
            assert_eq!(got.last(), Some(&Gesture::DragEnd));
        }

        #[test]
        fn a_swipe_fires_when_the_pointer_speeds_up_at_release() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 0.0, 0.0, 0.0),
                    (EventType::PointerMove, 5.0, 0.0, 40.0),
                    (EventType::PointerUp, 105.0, 0.0, 60.0),
                ],
                &th,
            );
            assert_eq!(got, [Gesture::SwipeRight]);
        }

        #[test]
        fn a_fast_release_shorter_than_the_swipe_distance_is_not_a_swipe() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[(EventType::PointerDown, 0.0, 0.0, 0.0), (EventType::PointerUp, 40.0, 0.0, 20.0)],
                &th,
            );
            assert_eq!(got, []);
        }

        #[test]
        fn a_release_past_the_swipe_duration_is_not_a_swipe() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 0.0, 0.0, 0.0),
                    (EventType::PointerUp, 400.0, 0.0, th.swipe_max_in_ms),
                ],
                &th,
            );
            assert_eq!(got, []);
        }

        #[test]
        fn slow_move_is_drag() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 100.0, 100.0, 0.0),
                    (EventType::PointerMove, 150.0, 100.0, 400.0),
                    (EventType::PointerMove, 200.0, 100.0, 800.0),
                    (EventType::PointerUp, 200.0, 100.0, 900.0),
                ],
                &th,
            );
            assert_eq!(
                got,
                [
                    Gesture::Drag { x: 150.0, y: 100.0 },
                    Gesture::Drag { x: 200.0, y: 100.0 },
                    Gesture::DragEnd,
                ]
            );
        }

        #[test]
        fn cancel_is_distinct_from_end() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 100.0, 100.0, 0.0),
                    (EventType::PointerMove, 150.0, 100.0, 400.0),
                    (EventType::PointerCancel, 150.0, 100.0, 500.0),
                ],
                &th,
            );
            assert_eq!(got, [Gesture::Drag { x: 150.0, y: 100.0 }, Gesture::DragCancel]);
        }

        #[test]
        fn cancel_without_drag_is_silent() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 100.0, 100.0, 0.0),
                    (EventType::PointerCancel, 100.0, 100.0, 50.0),
                ],
                &th,
            );
            assert_eq!(got, []);
        }

        #[test]
        fn a_move_of_exactly_the_drag_start_distance_is_not_a_drag() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 0.0, 0.0, 0.0),
                    (EventType::PointerMove, th.drag_start_in_px, 0.0, 400.0),
                    (EventType::PointerUp, th.drag_start_in_px, 0.0, 500.0),
                ],
                &th,
            );
            assert_eq!(got, []);
        }

        #[test]
        fn quick_press_is_tap() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 100.0, 100.0, 0.0),
                    (EventType::PointerUp, 101.0, 100.0, 50.0),
                ],
                &th,
            );
            assert_eq!(got, [Gesture::Tap]);
        }

        #[test]
        fn long_press_fires_on_release() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 10.0, 10.0, 0.0),
                    (EventType::PointerUp, 10.0, 10.0, 400.0),
                ],
                &th,
            );
            assert_eq!(got, [Gesture::LongPress]);
        }

        #[test]
        fn long_press_fires_on_move_after_hold() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 10.0, 10.0, 0.0),
                    (EventType::PointerMove, 11.0, 10.0, 300.0),
                ],
                &th,
            );
            assert_eq!(got, [Gesture::LongPress]);
        }

        #[test]
        fn long_press_does_not_repeat() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 10.0, 10.0, 0.0),
                    (EventType::PointerMove, 11.0, 10.0, 300.0),
                    (EventType::PointerMove, 11.0, 10.0, 400.0),
                    (EventType::PointerUp, 11.0, 10.0, 500.0),
                ],
                &th,
            );
            assert_eq!(got, [Gesture::LongPress]);
        }

        #[test]
        fn long_press_is_suppressed_while_dragging() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 10.0, 10.0, 0.0),
                    (EventType::PointerMove, 40.0, 10.0, 100.0),
                    (EventType::PointerMove, 12.0, 10.0, 400.0),
                ],
                &th,
            );
            assert_eq!(got.first(), Some(&Gesture::Drag { x: 40.0, y: 10.0 }));
            assert!(!got.contains(&Gesture::LongPress));
        }

        #[test]
        fn a_long_hold_that_ends_far_away_is_not_a_long_press() {
            let th = Thresholds::MOUSE;
            let got = gestures_of(
                &[
                    (EventType::PointerDown, 10.0, 10.0, 0.0),
                    (EventType::PointerUp, 100.0, 10.0, 400.0),
                ],
                &th,
            );
            assert_eq!(got, []);
        }

        #[test]
        fn touch_thresholds_are_looser() {
            let mouse = Thresholds::for_device(Device::Mouse);
            let touch = Thresholds::for_device(Device::Touch);
            assert!(touch.long_press_in_ms > mouse.long_press_in_ms);
            assert!(touch.long_press_slop_in_px > mouse.long_press_slop_in_px);
            assert!(touch.drag_start_in_px > mouse.drag_start_in_px);
            assert!(touch.tap_slop_in_px > mouse.tap_slop_in_px);
            assert!(touch.tap_max_in_ms > mouse.tap_max_in_ms);
            assert!(touch.swipe_max_in_ms > mouse.swipe_max_in_ms);
        }

        #[test]
        fn same_input_differs_by_device() {
            let events = [
                (EventType::PointerDown, 10.0, 10.0, 0.0),
                (EventType::PointerUp, 10.0, 10.0, 300.0),
            ];
            assert_eq!(gestures_of(&events, &Thresholds::MOUSE), [Gesture::LongPress]);
            assert_eq!(gestures_of(&events, &Thresholds::TOUCH), []);
        }
    }

    #[cfg(test)]
    mod two_pointer_tests {
        use super::*;

        #[test]
        fn symmetric_pinch_out_increases_scale() {
            let th = Thresholds::MOUSE;
            let mut state =
                TwoPointerState::NONE.add(1, 140.0, 100.0, 0.0).add(2, 160.0, 100.0, 0.0);
            state = state.move_to(1, 100.0, 100.0).move_to(2, 200.0, 100.0);
            match state.fold(&th) {
                FoldedInput::Pinch { scale, .. } => assert!(scale > 1.0, "scale = {scale}"),
                other => panic!("expected Pinch, got {other:?}"),
            }
        }

        #[test]
        fn mode_latches_after_commit() {
            let th = Thresholds::MOUSE;
            let mut state =
                TwoPointerState::NONE.add(1, 100.0, 100.0, 0.0).add(2, 200.0, 100.0, 0.0);
            state = state.move_to(1, 140.0, 100.0).move_to(2, 160.0, 100.0);
            assert!(matches!(state.fold(&th), FoldedInput::Pinch { .. }));

            state = state.move_to(1, 160.0, 100.0).move_to(2, 260.0, 100.0);
            assert!(matches!(state.fold(&th), FoldedInput::Pinch { .. }));
        }

        #[test]
        fn new_pair_reclassifies_independently() {
            let th = Thresholds::MOUSE;
            let mut state =
                TwoPointerState::NONE.add(1, 100.0, 100.0, 0.0).add(2, 200.0, 100.0, 0.0);
            state = state.move_to(1, 140.0, 100.0).move_to(2, 160.0, 100.0);
            assert!(matches!(state.fold(&th), FoldedInput::Pinch { .. }));

            state = state.remove(2).0.remove(1).0;
            state = state.add(3, 0.0, 0.0, 0.0).add(4, 50.0, 0.0, 0.0);
            state = state.move_to(3, 0.0, 50.0).move_to(4, 50.0, 50.0);
            assert_eq!(state.fold(&th), FoldedInput::Pan { x: 25.0, y: 50.0 });
        }
    }

    #[cfg(test)]
    mod pointer_tests {
        use alloc::vec::Vec;

        use super::{gesture_tests::element_event, *};
        use crate::Rng;

        type PressEvent = (EventType, u32, f64, f64, f64);

        fn trace(events: &[PressEvent], th: &Thresholds) -> Vec<Option<Gesture>> {
            let mut pointer = Pointer::NONE;
            events
                .iter()
                .map(|(event_type, id, x, y, time)| {
                    pointer.track(&element_event(*event_type, *id, *x, *y, *time), th)
                })
                .collect()
        }

        fn origin_after(events: &[PressEvent]) -> Option<u32> {
            let mut pointer = Pointer::NONE;
            for (event_type, id, x, y, time) in events {
                let _ = pointer
                    .track(&element_event(*event_type, *id, *x, *y, *time), &Thresholds::MOUSE);
            }
            pointer.origin().map(|origin| origin.pointer_id)
        }

        #[test]
        fn the_origin_is_the_pointerdown_that_started_the_sequence() {
            assert_eq!(origin_after(&[]), None);
            let down = (EventType::PointerDown, 1, 100.0, 100.0, 0.0);
            assert_eq!(origin_after(&[down]), Some(1));
            assert_eq!(
                origin_after(&[down, (EventType::PointerDown, 2, 200.0, 100.0, 5.0)]),
                Some(1)
            );
            assert_eq!(
                origin_after(&[down, (EventType::PointerUp, 1, 100.0, 100.0, 50.0)]),
                Some(1)
            );
            assert_eq!(
                origin_after(&[
                    down,
                    (EventType::PointerMove, 1, 300.0, 100.0, 1000.0),
                    (EventType::PointerUp, 1, 300.0, 100.0, 1100.0),
                ]),
                Some(1)
            );
            assert_eq!(
                origin_after(&[
                    down,
                    (EventType::PointerUp, 1, 100.0, 100.0, 50.0),
                    (EventType::PointerDown, 3, 400.0, 100.0, 2000.0),
                ]),
                Some(3)
            );
        }

        #[test]
        fn the_origin_goes_once_the_start_is_relocated() {
            let down = [
                (EventType::PointerDown, 1, 100.0, 100.0, 0.0),
                (EventType::PointerDown, 2, 200.0, 100.0, 0.0),
            ];
            let after = |rest: &[PressEvent]| origin_after(&[&down[..], rest].concat());

            assert_eq!(after(&[(EventType::PointerUp, 2, 200.0, 100.0, 50.0)]), Some(1));
            assert_eq!(after(&[(EventType::PointerUp, 1, 100.0, 100.0, 50.0)]), None);
            assert_eq!(
                after(&[
                    (EventType::PointerMove, 1, 150.0, 100.0, 50.0),
                    (EventType::PointerUp, 2, 200.0, 100.0, 60.0),
                ]),
                None
            );
            assert_eq!(
                after(&[
                    (EventType::PointerMove, 1, 100.0, 150.0, 50.0),
                    (EventType::PointerMove, 2, 200.0, 150.0, 60.0),
                ]),
                None
            );
            assert_eq!(
                after(&[
                    (EventType::PointerUp, 1, 100.0, 100.0, 50.0),
                    (EventType::PointerUp, 2, 200.0, 100.0, 60.0),
                    (EventType::PointerDown, 3, 400.0, 100.0, 2000.0),
                ]),
                Some(3)
            );
        }

        fn random_press_events(
            rng: &mut Rng,
            pointers: u32,
            steps: usize,
        ) -> (Vec<PressEvent>, Vec<u32>) {
            let mut events = Vec::new();
            let mut down: Vec<u32> = Vec::new();
            let mut time = 0.0;
            for _ in 0..steps {
                time += rng.below(400) as f64;
                let free: Vec<u32> = (1..=pointers).filter(|id| !down.contains(id)).collect();
                let choice = rng.below(10);
                let (event_type, id) = if down.is_empty() || (choice < 3 && !free.is_empty()) {
                    (EventType::PointerDown, free[rng.below(free.len())])
                } else if choice < 7 {
                    (EventType::PointerMove, down[rng.below(down.len())])
                } else if choice < 9 {
                    (EventType::PointerUp, down[rng.below(down.len())])
                } else {
                    (EventType::PointerCancel, down[rng.below(down.len())])
                };
                match event_type {
                    EventType::PointerDown => down.push(id),
                    EventType::PointerUp | EventType::PointerCancel => {
                        down.retain(|held| *held != id)
                    }
                    _ => {}
                }
                events.push((event_type, id, rng.below(300) as f64, rng.below(300) as f64, time));
            }
            (events, down)
        }

        fn assert_drag_grammar(pointers: u32) {
            for seed in 0..3000 {
                let mut rng = Rng::new(seed);
                let th = if rng.chance(50) { Thresholds::MOUSE } else { Thresholds::TOUCH };
                let (events, _) = random_press_events(&mut rng, pointers, 40);
                let mut dragging = false;
                for (index, got) in trace(&events, &th).into_iter().enumerate() {
                    let Some(gesture) = got else { continue };
                    match gesture {
                        Gesture::Drag { .. } => dragging = true,
                        Gesture::DragEnd | Gesture::DragCancel => {
                            assert!(
                                dragging,
                                "seed {seed} event {index}: {gesture:?} without a drag"
                            );
                            dragging = false;
                        }
                        other => {
                            assert!(
                                !dragging,
                                "seed {seed} event {index}: {other:?} inside a drag"
                            );
                        }
                    }
                }
            }
        }

        #[test]
        fn a_single_pointer_never_breaks_the_drag_grammar() {
            assert_drag_grammar(1);
        }

        #[test]
        fn several_pointers_never_break_the_drag_grammar() {
            assert_drag_grammar(3);
        }

        #[test]
        fn any_pointer_traffic_ends_idle_once_every_pointer_is_released() {
            for seed in 0..5000 {
                let mut rng = Rng::new(seed);
                let th = if rng.chance(50) { Thresholds::MOUSE } else { Thresholds::TOUCH };
                let (mut events, down) = random_press_events(&mut rng, 3, 30);
                let mut time = events.last().map_or(0.0, |event| event.4);
                for id in down {
                    time += 10.0;
                    events.push((EventType::PointerUp, id, 5.0, 5.0, time));
                }
                time += 5000.0;
                events.push((EventType::PointerDown, 1, 100.0, 100.0, time));
                events.push((EventType::PointerUp, 1, 100.0, 100.0, time + 50.0));
                assert_eq!(trace(&events, &th).last(), Some(&Some(Gesture::Tap)), "seed {seed}");
            }
        }

        #[test]
        fn unpaired_pointer_events_never_panic() {
            let kinds = [
                EventType::PointerDown,
                EventType::PointerMove,
                EventType::PointerUp,
                EventType::PointerCancel,
            ];
            for seed in 0..3000 {
                let mut rng = Rng::new(seed);
                let events: Vec<_> = (0..40)
                    .map(|step| {
                        (
                            kinds[rng.below(kinds.len())],
                            rng.below(4) as u32,
                            rng.below(300) as f64,
                            rng.below(300) as f64,
                            step as f64 * rng.below(200) as f64,
                        )
                    })
                    .collect();
                let _ = trace(&events, &Thresholds::TOUCH);
            }
        }

        #[test]
        fn second_pointer_freezes_primary_until_pinch_commits() {
            let th = Thresholds::MOUSE;
            let got = trace(
                &[
                    (EventType::PointerDown, 1, 100.0, 100.0, 0.0),
                    (EventType::PointerDown, 2, 200.0, 100.0, 0.0),
                    (EventType::PointerMove, 1, 150.0, 100.0, 400.0),
                    (EventType::PointerMove, 2, 150.0, 100.0, 460.0),
                ],
                &th,
            );
            assert_eq!(
                got,
                [
                    None,
                    None,
                    None,
                    Some(Gesture::Pinch { scale: 0.0, center_x: 150.0, center_y: 100.0 }),
                ]
            );
        }

        #[test]
        fn pinch_end_fires_on_secondary_release() {
            let th = Thresholds::MOUSE;
            let got = trace(
                &[
                    (EventType::PointerDown, 1, 100.0, 100.0, 0.0),
                    (EventType::PointerDown, 2, 200.0, 100.0, 0.0),
                    (EventType::PointerMove, 1, 150.0, 100.0, 50.0),
                    (EventType::PointerMove, 2, 150.0, 100.0, 60.0),
                    (EventType::PointerUp, 2, 150.0, 100.0, 100.0),
                ],
                &th,
            );
            assert_eq!(got[4], Some(Gesture::PinchEnd));
        }

        #[test]
        fn primary_release_ends_the_pinch_without_a_tap() {
            let th = Thresholds::MOUSE;
            let got = trace(
                &[
                    (EventType::PointerDown, 1, 100.0, 100.0, 0.0),
                    (EventType::PointerDown, 2, 200.0, 100.0, 0.0),
                    (EventType::PointerMove, 1, 140.0, 100.0, 50.0),
                    (EventType::PointerMove, 2, 160.0, 100.0, 60.0),
                    (EventType::PointerUp, 1, 140.0, 100.0, 70.0),
                    (EventType::PointerMove, 2, 161.0, 100.0, 120.0),
                    (EventType::PointerUp, 2, 161.0, 100.0, 170.0),
                ],
                &th,
            );
            assert_eq!(
                got[3],
                Some(Gesture::Pinch { scale: 0.2, center_x: 150.0, center_y: 100.0 })
            );
            assert_eq!(got[4], Some(Gesture::PinchEnd));
            assert_eq!(got[5..], [None, None]);
        }

        #[test]
        fn two_pointer_pan_emits_drag_then_drag_end() {
            let th = Thresholds::MOUSE;
            let got = trace(
                &[
                    (EventType::PointerDown, 1, 0.0, 0.0, 0.0),
                    (EventType::PointerDown, 2, 100.0, 0.0, 0.0),
                    (EventType::PointerMove, 1, 30.0, 0.0, 50.0),
                    (EventType::PointerMove, 2, 130.0, 0.0, 60.0),
                    (EventType::PointerMove, 1, 60.0, 0.0, 120.0),
                    (EventType::PointerUp, 2, 130.0, 0.0, 200.0),
                ],
                &th,
            );
            assert_eq!(got[0..4], [None, None, None, None]);
            assert_eq!(got[4], Some(Gesture::Drag { x: 95.0, y: 0.0 }));
            assert_eq!(got[5], Some(Gesture::DragEnd));
        }

        #[test]
        fn a_second_two_pointer_pan_behaves_like_the_first() {
            let th = Thresholds::MOUSE;
            let pan = |offset: f64| {
                [
                    (EventType::PointerDown, 1, 0.0, 0.0, offset),
                    (EventType::PointerDown, 2, 100.0, 0.0, offset),
                    (EventType::PointerMove, 1, 30.0, 0.0, offset + 50.0),
                    (EventType::PointerMove, 2, 130.0, 0.0, offset + 60.0),
                    (EventType::PointerMove, 1, 60.0, 0.0, offset + 120.0),
                    (EventType::PointerUp, 2, 130.0, 0.0, offset + 200.0),
                    (EventType::PointerUp, 1, 60.0, 0.0, offset + 210.0),
                ]
            };
            let events = [pan(0.0), pan(1000.0)].concat();
            let got = trace(&events, &th);
            assert_eq!(got[0..7], got[7..14]);
            assert_eq!(got[4], Some(Gesture::Drag { x: 95.0, y: 0.0 }));
        }

        #[test]
        fn a_short_two_pointer_pan_is_not_a_tap() {
            let th = Thresholds::MOUSE;
            let got = trace(
                &[
                    (EventType::PointerDown, 1, 0.0, 0.0, 0.0),
                    (EventType::PointerDown, 2, 100.0, 0.0, 0.0),
                    (EventType::PointerMove, 1, 10.0, 0.0, 50.0),
                    (EventType::PointerMove, 2, 110.0, 0.0, 60.0),
                    (EventType::PointerMove, 1, 12.0, 0.0, 80.0),
                    (EventType::PointerUp, 2, 110.0, 0.0, 100.0),
                ],
                &th,
            );
            assert_eq!(got[5], None);
        }

        const PINCH_THEN_PRIMARY_UP: [PressEvent; 5] = [
            (EventType::PointerDown, 1, 100.0, 100.0, 0.0),
            (EventType::PointerDown, 2, 200.0, 100.0, 0.0),
            (EventType::PointerMove, 1, 140.0, 100.0, 50.0),
            (EventType::PointerMove, 2, 160.0, 100.0, 60.0),
            (EventType::PointerUp, 1, 140.0, 100.0, 70.0),
        ];

        #[test]
        fn a_second_pointer_during_a_drag_cancels_the_drag() {
            let th = Thresholds::MOUSE;
            let got = trace(
                &[
                    (EventType::PointerDown, 1, 100.0, 100.0, 0.0),
                    (EventType::PointerMove, 1, 150.0, 100.0, 400.0),
                    (EventType::PointerDown, 2, 300.0, 100.0, 500.0),
                    (EventType::PointerMove, 1, 200.0, 100.0, 600.0),
                    (EventType::PointerMove, 2, 250.0, 100.0, 700.0),
                ],
                &th,
            );
            assert_eq!(got[1], Some(Gesture::Drag { x: 150.0, y: 100.0 }));
            assert_eq!(got[2], Some(Gesture::DragCancel));
            assert!(matches!(got[4], Some(Gesture::Pinch { .. })));
        }

        #[test]
        fn a_pointer_left_over_from_a_pinch_can_still_drag() {
            let th = Thresholds::MOUSE;
            let events = [
                PINCH_THEN_PRIMARY_UP.as_slice(),
                &[
                    (EventType::PointerMove, 2, 200.0, 100.0, 500.0),
                    (EventType::PointerUp, 2, 200.0, 100.0, 600.0),
                ],
            ]
            .concat();
            let got = trace(&events, &th);
            assert_eq!(got[5], Some(Gesture::Drag { x: 200.0, y: 100.0 }));
            assert_eq!(got[6], Some(Gesture::DragEnd));
        }

        #[test]
        fn a_pointer_left_over_from_a_pinch_does_not_long_press() {
            let th = Thresholds::MOUSE;
            let events = [
                PINCH_THEN_PRIMARY_UP.as_slice(),
                &[(EventType::PointerUp, 2, 160.0, 100.0, 1000.0)],
            ]
            .concat();
            assert_eq!(trace(&events, &th)[5], None);
        }

        #[test]
        fn a_pointer_left_over_from_a_pinch_does_not_long_press_on_move() {
            let th = Thresholds::MOUSE;
            let events = [
                PINCH_THEN_PRIMARY_UP.as_slice(),
                &[(EventType::PointerMove, 2, 161.0, 100.0, 1000.0)],
            ]
            .concat();
            assert_eq!(trace(&events, &th)[5], None);
        }

        #[test]
        fn a_pointer_left_over_from_a_pinch_does_not_swipe() {
            let th = Thresholds::MOUSE;
            let events = [
                PINCH_THEN_PRIMARY_UP.as_slice(),
                &[
                    (EventType::PointerMove, 2, 220.0, 100.0, 100.0),
                    (EventType::PointerUp, 2, 260.0, 100.0, 130.0),
                ],
            ]
            .concat();
            assert_eq!(trace(&events, &th)[5..], [None, None]);
        }

        #[test]
        fn two_pointers_held_and_released_together_make_a_long_press() {
            let th = Thresholds::MOUSE;
            let got = trace(
                &[
                    (EventType::PointerDown, 1, 100.0, 100.0, 0.0),
                    (EventType::PointerDown, 2, 200.0, 100.0, 0.0),
                    (EventType::PointerUp, 2, 200.0, 100.0, 1000.0),
                    (EventType::PointerUp, 1, 100.0, 100.0, 1010.0),
                ],
                &th,
            );
            assert_eq!(got[2..], [None, Some(Gesture::LongPress)]);
        }

        #[test]
        fn a_second_pointer_touching_and_leaving_keeps_the_hold_time() {
            let th = Thresholds::MOUSE;
            let got = trace(
                &[
                    (EventType::PointerDown, 1, 100.0, 100.0, 0.0),
                    (EventType::PointerDown, 2, 200.0, 100.0, 400.0),
                    (EventType::PointerUp, 2, 200.0, 100.0, 500.0),
                    (EventType::PointerUp, 1, 100.0, 100.0, 600.0),
                ],
                &th,
            );
            assert_eq!(got[3], Some(Gesture::LongPress));
        }

        #[test]
        fn a_promoted_pointer_is_timed_from_its_own_contact() {
            let th = Thresholds::MOUSE;
            let got = trace(
                &[
                    (EventType::PointerDown, 1, 100.0, 100.0, 0.0),
                    (EventType::PointerDown, 2, 200.0, 100.0, 900.0),
                    (EventType::PointerUp, 1, 100.0, 100.0, 1000.0),
                    (EventType::PointerUp, 2, 200.0, 100.0, 1100.0),
                ],
                &th,
            );
            assert_eq!(got[3], Some(Gesture::Tap));
        }

        #[test]
        fn a_promoted_pointer_can_long_press_after_the_first_one_did() {
            let th = Thresholds::MOUSE;
            let got = trace(
                &[
                    (EventType::PointerDown, 1, 100.0, 100.0, 0.0),
                    (EventType::PointerMove, 1, 101.0, 100.0, 300.0),
                    (EventType::PointerDown, 2, 200.0, 100.0, 400.0),
                    (EventType::PointerUp, 1, 101.0, 100.0, 500.0),
                    (EventType::PointerUp, 2, 200.0, 100.0, 1000.0),
                ],
                &th,
            );
            assert_eq!(got[1], Some(Gesture::LongPress));
            assert_eq!(got[4], Some(Gesture::LongPress));
        }

        #[test]
        fn third_pointer_does_not_interfere() {
            let th = Thresholds::MOUSE;
            let got = trace(
                &[
                    (EventType::PointerDown, 1, 100.0, 100.0, 0.0),
                    (EventType::PointerDown, 2, 200.0, 100.0, 0.0),
                    (EventType::PointerDown, 3, 300.0, 100.0, 0.0),
                    (EventType::PointerMove, 3, 310.0, 100.0, 10.0),
                    (EventType::PointerUp, 3, 310.0, 100.0, 20.0),
                    (EventType::PointerMove, 1, 140.0, 100.0, 50.0),
                    (EventType::PointerMove, 2, 160.0, 100.0, 60.0),
                ],
                &th,
            );
            assert_eq!(got[0..5], [None, None, None, None, None]);
            assert_eq!(
                got[6],
                Some(Gesture::Pinch { scale: 0.2, center_x: 150.0, center_y: 100.0 })
            );
        }

        #[test]
        fn duplicate_pointer_down_does_not_reset_primary_state() {
            let th = Thresholds::MOUSE;
            let got = trace(
                &[
                    (EventType::PointerDown, 1, 100.0, 100.0, 0.0),
                    (EventType::PointerDown, 1, 105.0, 100.0, 10.0),
                    (EventType::PointerMove, 1, 115.0, 100.0, 50.0),
                    (EventType::PointerUp, 1, 115.0, 100.0, 100.0),
                ],
                &th,
            );
            assert_eq!(got[1], None);
            assert_eq!(got[2], Some(Gesture::Drag { x: 115.0, y: 100.0 }));
            assert_eq!(got[3], Some(Gesture::DragEnd));
        }

        #[test]
        fn duplicate_pointer_down_does_not_block_genuine_second_pointer() {
            let th = Thresholds::MOUSE;
            let got = trace(
                &[
                    (EventType::PointerDown, 1, 100.0, 100.0, 0.0),
                    (EventType::PointerDown, 1, 100.0, 100.0, 5.0),
                    (EventType::PointerDown, 2, 200.0, 100.0, 5.0),
                    (EventType::PointerMove, 1, 140.0, 100.0, 50.0),
                    (EventType::PointerMove, 2, 160.0, 100.0, 60.0),
                ],
                &th,
            );
            assert_eq!(
                got[4],
                Some(Gesture::Pinch { scale: 0.2, center_x: 150.0, center_y: 100.0 })
            );
        }
    }
}
