use alloc::{collections::BTreeMap, format, string::String, vec, vec::Vec};
use core::{
    clone::Clone,
    cmp::PartialEq,
    future::Future,
    iter::Iterator,
    marker::{Copy, PhantomData},
    mem::replace,
    option::Option::{self, None, Some},
    primitive::{bool, f64, i32, u8, u32, u64},
    result::Result::{self, Err, Ok},
};

use crate::{
    ColorScheme, Error, Language,
    bit::Zero,
    event::{
        ConnectionEvent, Event, FileEvent, Keyring, Login, Opened, Response, VisualViewportEvent,
        file,
        gesture::{Gesture, Pointer},
        store::{self, Persistence},
    },
    file_store::{self, FileStore, FileStoreError, Mount},
    host::{
        Attribute, Command, ElementEvent, EventType, FullscreenEvent, VisibilityState, dom::Id,
    },
    object::{
        Body, Content, Created, Dialog, Form, Identifier, Kinds, Preservation, Record, Toast,
        ToastPart,
        conflict::{self, Choice},
        identify,
    },
    sync::{
        Cipher, Standing,
        link::{self, Context, Link},
    },
};

pub trait Layout: Copy {
    const UNLOCK: Self;
    const IMPORT: Self;
    const RELOAD: Self;
    const PRESERVATION: Self;
    const CONFLICT: Self;

    fn to_dom(self) -> Id;
}

#[derive(Clone, Copy)]
pub enum Notice {
    Unreadable,
    Invalid,
    Skipped,
    Unsaved,
    Damaged,
}

impl Notice {
    /// ```
    /// # use app::{Language, handler::Notice};
    /// assert_eq!(Notice::Unreadable.display(Language::Ja), "データを読み込めませんでした");
    /// ```
    pub const fn display(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Unreadable, Language::En(_)) => "The data could not be read",
            (Self::Unreadable, Language::Ja) => "データを読み込めませんでした",
            (Self::Invalid, Language::En(_)) => "The data has an invalid value",
            (Self::Invalid, Language::Ja) => "データに不正な値があります",
            (Self::Skipped, Language::En(_)) => "Skipped",
            (Self::Skipped, Language::Ja) => "取り込めなかった項目",
            (Self::Unsaved, Language::En(_)) => "The data could not be saved",
            (Self::Unsaved, Language::Ja) => "データを保存できませんでした",
            (Self::Damaged, Language::En(_)) => "The saved data is damaged",
            (Self::Damaged, Language::Ja) => "保存データが壊れています",
        }
    }
}

pub struct State<S, K, P, E> {
    pub now_in_ms: u64,
    pub language:  Language,
    pub store:     Option<S>,
    pub dialog:    Option<Dialog<E>>,
    pub toast:     Toast,
    preservation:  Preservation,
    keyring:       Keyring,
    link:          Link,
    read:          file::Read,
    held:          Option<Vec<u8>>,
    stale:         bool,
    attached:      bool,
    lost:          Vec<(u32, Option<Vec<u8>>)>,
    startup:       Vec<Error>,
    identifier:    file_store::Identifier,
    app:           PhantomData<(K, P)>,
}

impl<S: FileStore, K: Kinds, P: Layout, E: Content> State<S, K, P, E> {
    pub fn new(identifier: file_store::Identifier, now_in_ms: u64) -> Self {
        Self {
            now_in_ms,
            language: Language::Ja,
            store: None,
            dialog: None,
            toast: Toast::ZERO,
            preservation: Preservation::new(P::PRESERVATION.to_dom(), Persistence::Stored),
            keyring: Keyring::LOCKED,
            link: Link::new(identifier.name),
            read: file::Read::NONE,
            held: None,
            stale: false,
            attached: false,
            lost: Vec::new(),
            startup: Vec::new(),
            identifier,
            app: PhantomData,
        }
    }

    pub fn saved(&self) -> bool {
        self.preservation.saved()
    }

    pub fn persistence(&self) -> Persistence {
        self.preservation.persistence()
    }

    pub fn is_unlocked(&self) -> bool {
        self.keyring.is_unlocked()
    }

    pub fn mark_unsaved(&mut self) -> Vec<Command> {
        self.stale = true;
        if self.preservation.saved() {
            self.preservation.mark(Persistence::Unsaved)
        } else {
            vec![]
        }
    }

    fn mark_saved(&mut self, persistence: Persistence) -> Vec<Command> {
        if self.preservation.saved() && self.preservation.persistence() != persistence {
            self.preservation.mark(persistence)
        } else {
            vec![]
        }
    }

    pub const fn mark_stale(&mut self) {
        self.stale = true;
    }

    pub fn notify(&mut self, notice: Notice) -> Vec<Command> {
        self.toast.show(notice.display(self.language))
    }

    pub fn hide(&mut self) -> Vec<Command> {
        self.dialog.take().map(|dialog| dialog.hide()).unwrap_or_default()
    }

    pub fn subjects(&self) -> Vec<u32> {
        let conflicts = self.store.as_ref().map(K::list_conflicts).unwrap_or_default();
        conflicts.into_iter().map(|(_, subject)| subject).collect()
    }

    pub fn draw_attachment(&self) -> Vec<Command> {
        let controls = [P::IMPORT.to_dom(), P::RELOAD.to_dom()];
        let mut commands = self.preservation.draw();
        if self.store.is_some() {
            commands.extend(
                controls.map(|id| Command::RemoveAttribute { id, attribute: Attribute::Disabled }),
            );
        } else {
            commands.extend([P::PRESERVATION.to_dom()].into_iter().chain(controls).map(|id| {
                Command::SetAttribute { id, attribute: Attribute::Disabled, value: String::new() }
            }));
        }
        commands
    }

    fn draw_lock(&self) -> Command {
        let id = P::UNLOCK.to_dom();
        if self.keyring.is_unlocked() {
            Command::SetAttribute { id, attribute: Attribute::Checked, value: String::new() }
        } else {
            Command::RemoveAttribute { id, attribute: Attribute::Checked }
        }
    }

    pub fn initial_draw(&mut self) -> (Vec<Event>, Vec<Command>) {
        let (events, mut commands) = store::startup(self.identifier, &self.startup);
        commands.extend(self.startup.drain(..).map(|error| Command::Error { error }));
        commands.push(self.draw_lock());
        (events, commands)
    }

    pub async fn open(&mut self, found: Result<file_store::Identifier, FileStoreError>)
    where
        S: Mount,
    {
        let opened = match found {
            Ok(identifier) => {
                self.identifier = identifier;
                store::open::<S>(identifier).await
            }
            Err(error) => Err(error),
        };
        match opened {
            Ok(store) => self.store = Some(store),
            Err(error) => self.startup.push(Error::FileStore(error)),
        }
    }

    pub fn process_element(
        &mut self,
        event: &ElementEvent,
        editing: bool,
    ) -> Option<(Vec<Event>, Vec<Command>)> {
        let id = &event.id;
        Some(match event.event_type {
            EventType::Change if *id == P::PRESERVATION.to_dom() => self.save(editing),
            EventType::Change if *id == P::IMPORT.to_dom() => {
                (vec![], vec![self.read.start(P::IMPORT.to_dom())])
            }
            EventType::Change if *id == P::UNLOCK.to_dom() => (vec![], self.toggle_lock()),
            EventType::Click if *id == P::RELOAD.to_dom() => self.discard(editing),
            EventType::Click if *id == P::CONFLICT.to_dom() => (vec![], self.show_choices()),
            EventType::Click => match Toast::from_dom(id)? {
                ToastPart::Slot(n) => (vec![], vec![Toast::hide(n)]),
                ToastPart::Text(_) => return None,
            },
            EventType::Close if *id == Dialog::<E>::to_dom() => (vec![], self.process_close()),
            EventType::Submit if *id == Dialog::<E>::to_form() => match self.dialog.as_ref()? {
                Dialog::Authentication => (vec![], self.unlock(&event.value)),
                Dialog::Conflict { .. } => (vec![], self.resolve(&event.value)),
                Dialog::Stranger => self.transfer(editing),
                Dialog::Entry(_) => return None,
            },
            _ => return None,
        })
    }

    fn process_close(&mut self) -> Vec<Command> {
        let Some(dialog) = self.dialog.take() else {
            return vec![];
        };
        let mut commands = dialog.reset();
        if let Dialog::Stranger = dialog {
            commands.extend(self.log_out());
        }
        commands
    }

    pub fn save(&mut self, editing: bool) -> (Vec<Event>, Vec<Command>) {
        let Some(store) = self.store.as_mut() else {
            let mut commands = self.notify(Notice::Unsaved);
            commands.extend(self.draw_attachment());
            return (vec![], commands);
        };
        if self.link.standing() == Some(Standing::Settled) {
            for id in K::list_settled(store) {
                store.delete(id);
            }
        }
        if let Err(error) = store.save() {
            let (events, mut commands) = store::failed(self.identifier, error);
            commands.extend(self.preservation.mark(Persistence::Unsaved));
            return (events, commands);
        }
        let commands = self.preservation.mark(Persistence::Stored);
        self.synchronize_after(commands, editing, Link::start)
    }

    fn discard(&mut self, editing: bool) -> (Vec<Event>, Vec<Command>) {
        let Some(store) = self.store.as_mut() else {
            return (vec![], vec![]);
        };
        if let Err(error) = store.discard() {
            return store::failed(self.identifier, error);
        }
        self.stale = true;
        let commands = self.preservation.mark(Persistence::Stored);
        self.synchronize_after(commands, editing, Link::start)
    }

    fn draw_choices(&mut self) -> Vec<Command> {
        let next = self.store.as_ref().and_then(|store| {
            let &(id, _) = K::list_conflicts(store).first()?;
            let name = K::find_name(store, id)?;
            let choices = K::list_choices(store, id, self.language);
            Some(Dialog::Conflict { id, name, choices })
        });
        match next {
            Some(dialog) => {
                let commands = dialog.draw(self.language);
                self.dialog = Some(dialog);
                commands
            }
            None => self.hide(),
        }
    }

    fn show_choices(&mut self) -> Vec<Command> {
        let mut commands = self.draw_choices();
        if self.dialog.is_some() {
            commands.push(Command::ShowModal { id: Dialog::<E>::to_dom() });
        }
        commands
    }

    fn resolve(&mut self, value: &str) -> Vec<Command> {
        let mut commands = vec![];
        if let Some(Dialog::Conflict { id, name, choices }) = &self.dialog
            && let Some(store) = self.store.as_mut()
            && K::find_name(store, *id).as_ref() == Some(name)
            && K::list_choices(store, *id, self.language) == *choices
        {
            K::resolve(store, *id, &Choice::decode(value), self.now_in_ms);
            commands = self.mark_unsaved();
        }
        commands.extend(self.draw_choices());
        commands
    }

    fn show(&mut self, dialog: Dialog<E>) -> Vec<Command> {
        let commands = dialog.show(self.language);
        self.dialog = Some(dialog);
        commands
    }

    fn log_out(&mut self) -> Vec<Command> {
        let mut commands = self.keyring.lock();
        self.link.stop();
        commands.push(self.draw_lock());
        commands.extend(self.mark_saved(Persistence::Stored));
        commands
    }

    fn toggle_lock(&mut self) -> Vec<Command> {
        if self.keyring.is_unlocked() {
            return self.log_out();
        }
        let mut commands = vec![self.draw_lock()];
        commands.extend(self.show(Dialog::Authentication));
        commands
    }

    fn unlock(&mut self, value: &str) -> Vec<Command> {
        let unlocked = match self.keyring.unlock(&Form::from(value)) {
            Ok(unlocked) => unlocked,
            Err(error) => return vec![Command::Error { error }],
        };
        let mut commands = self.hide();
        commands.push(self.draw_lock());
        commands.extend(unlocked);
        commands
    }

    fn transfer(&mut self, editing: bool) -> (Vec<Event>, Vec<Command>) {
        let commands = self.hide();
        self.synchronize_after(commands, editing, |link, context| match context {
            Some(context) => link.reset(context),
            None => (vec![], vec![]),
        })
    }

    fn synchronize<O>(
        &mut self,
        editing: bool,
        act: impl FnOnce(&mut Link, Option<Context<'_, S, Cipher>>) -> O,
    ) -> O {
        let editing = editing || self.dialog.is_some();
        let Self { link, store, keyring, identifier, now_in_ms, .. } = self;
        let context = store.as_mut().zip(keyring.session()).map(|(store, session)| Context {
            store,
            user: session.user,
            codec: Cipher::new(session.root(), identifier.name),
            merge: K::merge::<S>,
            editing,
            now_in_ms: *now_in_ms,
        });
        act(link, context)
    }

    fn synchronize_after(
        &mut self,
        mut commands: Vec<Command>,
        editing: bool,
        act: impl FnOnce(&mut Link, Option<Context<'_, S, Cipher>>) -> (Vec<link::Notice>, Vec<Command>),
    ) -> (Vec<Event>, Vec<Command>) {
        let output = self.synchronize(editing, act);
        let (events, announced) = self.announce(output);
        commands.extend(announced);
        (events, commands)
    }

    fn announce(
        &mut self,
        (notices, mut commands): (Vec<link::Notice>, Vec<Command>),
    ) -> (Vec<Event>, Vec<Command>) {
        let mut events = vec![];
        for notice in notices {
            if let Some(message) = notice.display(self.language) {
                commands.extend(self.toast.show(message));
            }
            commands.extend(match notice {
                link::Notice::Changed => {
                    self.stale = true;
                    vec![]
                }
                link::Notice::Settled => self.mark_saved(Persistence::Synced),
                link::Notice::Blocked { .. } | link::Notice::Failed => {
                    self.mark_saved(Persistence::Stored)
                }
                link::Notice::Unauthorized => {
                    let mut commands = self.mark_saved(Persistence::Stored);
                    commands.extend(self.keyring.renew());
                    commands
                }
                link::Notice::Expired => self.log_out(),
                link::Notice::Stranger(_) => self.show(Dialog::Stranger),
                link::Notice::Store(error) => {
                    let (lost, mut commands) = store::failed(self.identifier, error);
                    events.extend(lost);
                    self.stale = true;
                    if !self.store.as_ref().is_some_and(FileStore::is_saved) {
                        commands.extend(self.preservation.mark(Persistence::Unsaved));
                    }
                    commands
                }
            });
        }
        (events, commands)
    }

    fn process_login(&mut self, login: Login, editing: bool) -> (Vec<Event>, Vec<Command>) {
        let mut commands = vec![];
        match login {
            Login::Accepted => return self.synchronize_after(commands, editing, Link::start),
            Login::Unreachable => match self.link.await_login() {
                Some(awaiting) => commands.extend(awaiting),
                None => return (vec![], commands),
            },
            Login::Refused | Login::Unregistered | Login::Abandoned => {
                commands.extend(self.log_out());
            }
        }
        if let Some(message) = login.display(self.language) {
            commands.extend(self.toast.show(message));
        }
        (vec![], commands)
    }

    fn close(&self) {
        if let Some(store) = &self.store {
            store.close();
        }
    }

    fn draw_conflict(&self) -> Vec<Command> {
        let id = P::CONFLICT.to_dom();
        let count = self.subjects().len();
        vec![
            Command::SetText {
                id:    id.clone(),
                value: format!("{} {count}", conflict::display(self.language)),
            },
            if count == 0 {
                Command::SetAttribute { id, attribute: Attribute::Hidden, value: String::new() }
            } else {
                Command::RemoveAttribute { id, attribute: Attribute::Hidden }
            },
        ]
    }

    fn resume(&mut self) -> (Vec<Event>, Vec<Command>) {
        if self.link.deferred() {
            self.synchronize_after(vec![], false, Link::resume)
        } else {
            (vec![], vec![])
        }
    }

    fn process_file(&mut self, request: u32, event: FileEvent) -> Result<Vec<u8>, Vec<Command>> {
        match self.read.process(P::IMPORT.to_dom(), request, event) {
            file::Progress::Complete(bytes) if self.store.is_some() => Ok(bytes),
            file::Progress::Complete(bytes) => {
                self.held = Some(bytes);
                Err(vec![])
            }
            file::Progress::Pending(commands) => Err(commands),
            file::Progress::Unreadable => Err(self.notify(Notice::Unreadable)),
        }
    }

    fn process_visibility(
        &mut self,
        state: VisibilityState,
        editing: bool,
    ) -> (Vec<Event>, Vec<Command>) {
        self.synchronize_after(vec![], editing, |link, context| {
            link.process_visibility(state, context)
        })
    }

    fn process_timeout(&mut self, request: u32, editing: bool) -> (Vec<Event>, Vec<Command>) {
        let output =
            self.synchronize(editing, |link, context| link.process_timeout(request, context));
        output.map(|output| self.announce(output)).unwrap_or_default()
    }

    fn process_response(
        &mut self,
        response: &Response,
        editing: bool,
    ) -> (Vec<Event>, Vec<Command>) {
        let output =
            self.synchronize(editing, |link, context| link.process_response(response, context));
        output.map(|output| self.announce(output)).unwrap_or_default()
    }

    fn process_session(
        &mut self,
        response: &Response,
        editing: bool,
    ) -> (Vec<Event>, Vec<Command>) {
        let (login, mut commands) = self.keyring.process_session(response);
        let Some(login) = login else {
            return (vec![], commands);
        };
        let (events, announced) = self.process_login(login, editing);
        commands.extend(announced);
        (events, commands)
    }

    fn process_lost(&mut self) -> (Vec<Event>, Vec<Command>) {
        self.lost = store::lost(&mut self.store);
        (vec![], self.draw_attachment())
    }

    fn process_opened(&mut self, opened: Opened<S>) -> (Vec<Event>, Vec<Command>) {
        store::opened(self.identifier, &mut self.store, &mut self.lost, opened)
    }

    fn process_attached(&mut self, editing: bool) -> (Vec<Event>, Vec<Command>) {
        let mut commands = self.draw_attachment();
        if !replace(&mut self.attached, true)
            && self.store.as_ref().is_some_and(|store| K::check(store).is_err())
        {
            commands.extend(self.notify(Notice::Damaged));
        }
        self.stale = true;
        self.synchronize_after(commands, editing, Link::process_attached)
    }
}

pub trait Handler: Sized {
    type Store: FileStore;
    type Kind: Kinds;
    type Page: Layout;
    type Entry: Content;

    fn state(&mut self) -> &mut State<Self::Store, Self::Kind, Self::Page, Self::Entry>;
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
        self.state().close();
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
        self.state().process_visibility(state, editing)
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
        let commands = match self.state().process_file(request, event) {
            Ok(bytes) => self.import(&bytes),
            Err(commands) => commands,
        };
        (vec![], commands)
    }

    fn process_timeout(&mut self, request: u32) -> (Vec<Event>, Vec<Command>) {
        let editing = self.editing();
        self.state().process_timeout(request, editing)
    }

    fn process_response(&mut self, response: &Response) -> (Vec<Event>, Vec<Command>) {
        let editing = self.editing();
        self.state().process_response(response, editing)
    }

    fn process_session(&mut self, response: &Response) -> (Vec<Event>, Vec<Command>) {
        let editing = self.editing();
        self.state().process_session(response, editing)
    }

    fn resume(&mut self) -> (Vec<Event>, Vec<Command>) {
        if self.editing() || self.state().dialog.is_some() {
            return (vec![], vec![]);
        }
        let (events, mut commands) = self.state().resume();
        if replace(&mut self.state().stale, false) {
            commands.extend(self.redraw());
            commands.extend(self.state().draw_conflict());
        }
        (events, commands)
    }

    fn process_lost(&mut self) -> (Vec<Event>, Vec<Command>) {
        self.state().process_lost()
    }

    fn process_opened(&mut self, opened: Opened<Self::Store>) -> (Vec<Event>, Vec<Command>) {
        self.state().process_opened(opened)
    }

    fn process_attached(&mut self) -> (Vec<Event>, Vec<Command>) {
        let state = self.state();
        let held = if state.store.is_some() { state.held.take() } else { None };
        let mut commands = held.map(|bytes| self.import(&bytes)).unwrap_or_default();
        let editing = self.editing();
        let (events, attached) = self.state().process_attached(editing);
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

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
pub(crate) mod simulation;
