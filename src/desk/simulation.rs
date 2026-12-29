use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::String,
    vec,
    vec::Vec,
};
use core::iter;
use std::{fs, thread};

use super::*;
use crate::{
    Input, Output, Rng, credential,
    event::{
        GET_CREDENTIAL_REQUEST, Handler, LOGIN_REQUEST, LOGOUT_REQUEST, STATUS_OK,
        STATUS_UNAUTHORIZED,
    },
    file_store::{MemoryHandles, MemoryStore},
    host::{
        Flags, KeyName,
        dom::{Tag, html_id},
    },
    object::{
        Conflict, Identifier, Record, Side,
        dispute::{Describe, Dispute},
        explain_stranger, identify,
    },
    server::sync::{Collection, Entry as SyncEntry, PULL_SIZE_MAX},
    sync::is_state,
    vault,
};

pub(crate) const LIST: u16 = 0;
const USER: Identifier = Identifier([200; 16]);
const STRANGER: Identifier = Identifier([201; 16]);
const START_IN_MS: u64 = 1_790_900_000_000;
const DEVICES: usize = 3;
const SEEDS: u64 = 60;
const WORKERS: u64 = 4;
const CHAOS_IN_MS: u64 = 900_000;
const QUIET_IN_MS: u64 = 400_000;

pub(crate) trait Stage: Sized + 'static {
    const NAME: &'static str;
    const COUNT: u8;
    const FORM: bool;
    const FIELDS: [&'static str; 2];
    type Body: Describe;
    type Page: Layout;
    type Handler: Handler<Store = MemoryStore, Desk: Observe>;

    fn html() -> &'static Html;
    fn file() -> Vec<u8>;
    fn start(now_in_ms: u64) -> Self::Handler;
    fn desk(handler: &Self::Handler) -> &<Self::Handler as Handler>::Desk;
    fn seed(store: &mut MemoryStore);
    fn values(body: &Self::Body) -> [String; 2];
    fn set(body: &mut Self::Body, field: usize, value: &str);
    fn open(device: &mut Device<Self>, id: u32);
    fn write(device: &mut Device<Self>, id: u32, field: usize, value: &str) -> bool;
    fn delete(device: &mut Device<Self>);
    fn shown(device: &Device<Self>) -> BTreeSet<String>;
    fn expected(device: &Device<Self>) -> BTreeSet<String>;
}

pub(crate) trait Observe {
    fn set_now(&mut self, now_in_ms: u64);
    fn set_store(&mut self, store: MemoryStore);
    fn store(&self) -> Option<&MemoryStore>;
    fn is_unlocked(&self) -> bool;
    fn is_stranger(&self) -> bool;
}

impl<
    K: Kinds,
    P: Layout,
    E: Content,
    const LABEL_NUMBER: u16,
    const DL_NUMBER: u16,
    const SUBMIT_NUMBER: u16,
    const CANCEL_NUMBER: u16,
    const INPUT_NUMBER: u16,
> Observe
    for Desk<
        MemoryStore,
        K,
        P,
        E,
        LABEL_NUMBER,
        DL_NUMBER,
        SUBMIT_NUMBER,
        CANCEL_NUMBER,
        INPUT_NUMBER,
    >
{
    fn set_now(&mut self, now_in_ms: u64) {
        self.now_in_ms = now_in_ms;
    }

    fn set_store(&mut self, store: MemoryStore) {
        self.store = Some(store);
        self.stale = true;
    }

    fn store(&self) -> Option<&MemoryStore> {
        self.store.as_ref()
    }

    fn is_unlocked(&self) -> bool {
        self.keyring.is_unlocked()
    }

    fn is_stranger(&self) -> bool {
        matches!(self.dialog, Some(Dialog::Stranger))
    }
}

#[derive(PartialEq)]
enum ControlKind {
    Radio,
    Checkbox,
    Text,
}

struct Control {
    id:    String,
    name:  String,
    kind:  ControlKind,
    value: String,
}

pub(crate) struct Html {
    tags:     BTreeMap<String, String>,
    controls: Vec<Control>,
}

impl Html {
    pub(crate) fn read(name: &str) -> Self {
        let path = format!("{}/distribution/{name}/index.html", env!("CARGO_MANIFEST_DIR"));
        let tags: BTreeMap<String, String> = fs::read_to_string(path)
            .unwrap()
            .split('<')
            .filter_map(|tag| {
                let tag = tag.split('>').next()?;
                Some((String::from(attribute(tag, "id")?), String::from(tag)))
            })
            .collect();
        let controls = tags
            .iter()
            .filter(|(_, tag)| attribute(tag, "form") == Some("form") && !tag.starts_with("button"))
            .filter_map(|(id, tag)| {
                Some(Control {
                    id:    id.clone(),
                    name:  String::from(attribute(tag, "name")?),
                    kind:  match attribute(tag, "type") {
                        Some("radio") => ControlKind::Radio,
                        Some("checkbox") => ControlKind::Checkbox,
                        _ => ControlKind::Text,
                    },
                    value: String::from(attribute(tag, "value").unwrap_or_default()),
                })
            })
            .collect();
        Self { tags, controls }
    }
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    tag[start..].split('"').next()
}

pub(crate) struct Dom {
    html:              &'static Html,
    pub(crate) flags:  BTreeMap<(String, &'static str), bool>,
    texts:             BTreeMap<String, String>,
    pub(crate) values: BTreeMap<String, String>,
    pub(crate) open:   bool,
}

impl Dom {
    fn new(html: &'static Html) -> Self {
        Self {
            html,
            flags: BTreeMap::new(),
            texts: BTreeMap::new(),
            values: BTreeMap::new(),
            open: false,
        }
    }

    fn flag(&self, id: &str, name: &'static str) -> bool {
        self.flags.get(&(String::from(id), name)).copied().unwrap_or_else(|| {
            let tag = self.html.tags.get(id).unwrap_or_else(|| panic!("{id}"));
            tag.split(' ').any(|word| word == name)
        })
    }

    pub(crate) fn hidden(&self, id: &Id) -> bool {
        self.flag(&html_id(id), "hidden")
    }

    pub(crate) fn text(&self, id: &Id) -> &str {
        self.texts.get(&html_id(id)).map_or("", String::as_str)
    }

    fn set(&mut self, id: &Id, attribute: Attribute, on: bool) {
        let name = match attribute {
            Attribute::Hidden => "hidden",
            Attribute::Disabled => "disabled",
            Attribute::Checked => "checked",
            _ => return,
        };
        let id = html_id(id);
        if on && name == "checked" {
            self.check(&id);
        }
        self.flags.insert((id, name), on);
    }

    pub(crate) fn check(&mut self, id: &str) {
        if let Some(chosen) = self
            .html
            .controls
            .iter()
            .find(|control| control.id == id && control.kind == ControlKind::Radio)
        {
            for control in self
                .html
                .controls
                .iter()
                .filter(|c| c.kind == ControlKind::Radio && c.name == chosen.name)
            {
                self.flags.insert((control.id.clone(), "checked"), control.id == id);
            }
        }
    }

    fn apply(&mut self, command: &Command) {
        if let Command::SetText { id, .. }
        | Command::SetValue { id, .. }
        | Command::SetAttribute { id, .. }
        | Command::RemoveAttribute { id, .. } = command
        {
            assert!(self.html.tags.contains_key(&html_id(id)), "{}", html_id(id));
        }
        match command {
            Command::SetText { id, value } => {
                self.texts.insert(html_id(id), value.clone());
            }
            Command::SetValue { id, value } => {
                self.values.insert(html_id(id), value.clone());
            }
            Command::SetAttribute { id, attribute, .. } => self.set(id, *attribute, true),
            Command::RemoveAttribute { id, attribute } => self.set(id, *attribute, false),
            Command::ShowModal { id } => {
                assert_eq!(html_id(id), "dialog");
                assert!(!self.open);
                self.open = true;
            }
            Command::Close { .. } => {
                assert!(self.open);
                self.open = false;
            }
            _ => {}
        }
    }

    fn enabled(&self, id: &str) -> bool {
        let row = id.find("_fieldset").map(|at| &id[..at + "_fieldset".len()]);
        !self.flag(id, "disabled") && row.is_none_or(|row| !self.flag(row, "disabled"))
    }

    pub(crate) fn submission(&self) -> String {
        let pairs: Vec<String> = self
            .html
            .controls
            .iter()
            .filter(|control| self.enabled(&control.id))
            .filter(|control| {
                control.kind == ControlKind::Text || self.flag(&control.id, "checked")
            })
            .map(|control| {
                let value = if control.kind != ControlKind::Text {
                    &control.value
                } else {
                    self.values.get(&control.id).unwrap_or(&control.value)
                };
                let value: String = value.bytes().map(|byte| format!("%{byte:02X}")).collect();
                format!("{}={value}", control.name)
            })
            .collect();
        pairs.join("&")
    }
}

fn event(event_type: EventType, id: Id, value: String) -> ElementEvent {
    ElementEvent {
        event_type,
        id,
        key: KeyName::Other,
        flags: Flags::ZERO,
        value,
        client_x: 0.0,
        client_y: 0.0,
        local_x: 0.0,
        local_y: 0.0,
        time_stamp: 0.0,
        pointer_id: 0,
    }
}

fn root() -> vault::Root {
    vault::Root { generation: vault::FIRST_GENERATION, key: [7; credential::KEY_LENGTH] }
}

fn passkey() -> Vec<u8> {
    let mut body = Vec::new();
    [5u8; 16][..].encode(&mut body);
    [6u8; credential::KEY_LENGTH][..].encode(&mut body);
    body
}

fn admission(user: Identifier) -> Vec<u8> {
    let wrap_key = credential::wrap_key(&credential::extract(&[6; credential::KEY_LENGTH]));
    let mut body = Vec::new();
    user.encode(&mut body);
    1u16.encode(&mut body);
    9u64.encode(&mut body);
    vault::wrap_root(&wrap_key, &root()).unwrap().encode(&mut body);
    body
}

pub(crate) struct Device<A: Stage> {
    pub(crate) handler: A::Handler,
    pub(crate) handles: MemoryHandles,
    pub(crate) dom:     Dom,
    pub(crate) sent:    Vec<Command>,
}

impl<A: Stage> Device<A> {
    fn new(now_in_ms: u64) -> Self {
        let handles = MemoryHandles::new();
        let mut handler = A::start(now_in_ms);
        handler.desk().set_store(MemoryStore::new(handles.clone()).unwrap());
        let mut device = Self { handler, handles, dom: Dom::new(A::html()), sent: Vec::new() };
        device.act(|handler| handler.initial_draw());
        device
    }

    pub(crate) fn act(
        &mut self,
        process: impl FnOnce(&mut A::Handler) -> (Vec<Event>, Vec<Command>),
    ) {
        let (mut events, mut commands) = process(&mut self.handler);
        loop {
            let (more, resumed) = self.handler.resume();
            events.extend(more);
            commands.extend(resumed);
            for command in commands.drain(..) {
                self.dom.apply(&command);
                self.sent.push(command);
            }
            if events.is_empty() {
                return;
            }
            let (more, drawn) = match events.remove(0) {
                Event::StoreAttached(_) => self.handler.process_attached(),
                Event::StoreLost(_) => self.handler.process_lost(),
                _ => unreachable!(),
            };
            events.extend(more);
            commands.extend(drawn);
        }
    }

    pub(crate) fn send(&mut self, event_type: EventType, id: Id, value: &str) {
        let event = event(event_type, id, String::from(value));
        self.act(|handler| handler.process_element(&event));
    }

    pub(crate) fn click(&mut self, id: Id) {
        assert!(!self.dom.hidden(&id));
        self.send(EventType::Click, id, "");
    }

    pub(crate) fn close(&mut self) {
        self.dom.open = false;
        self.send(EventType::Close, dialog(), "");
    }

    pub(crate) fn submit(&mut self) {
        let query = self.dom.submission();
        assert!(self.dom.open);
        self.send(EventType::Submit, Id::new(&[(Tag::Form, 0)]), &query);
        if !self.dom.open {
            self.send(EventType::Close, dialog(), "");
        }
    }

    fn respond(&mut self, request: u32, status: u16, body: Vec<u8>) {
        let response = Response { request, status, body };
        self.act(|handler| match request {
            LOGIN_REQUEST | GET_CREDENTIAL_REQUEST | LOGOUT_REQUEST => {
                handler.process_session(&response)
            }
            _ => handler.process_response(&response),
        });
    }

    fn unlock(&mut self) {
        self.send(EventType::Change, A::Page::UNLOCK.to_dom(), "on");
        self.submit();
        assert!(matches!(self.sent.pop(), Some(Command::GetCredential { .. })));
        self.respond(GET_CREDENTIAL_REQUEST, STATUS_OK, passkey());
    }

    fn log_out(&mut self) {
        self.send(EventType::Change, A::Page::UNLOCK.to_dom(), "");
        self.sent.clear();
    }

    pub(crate) fn save(&mut self) {
        let id = preservation();
        if !self.dom.flag(&html_id(&id), "disabled") {
            self.send(EventType::Change, id, "on");
        }
    }

    pub(crate) fn persistence(&self) -> (bool, bool) {
        let id = html_id(&preservation());
        (self.dom.flag(&id, "disabled"), self.dom.flag(&id, "checked"))
    }

    fn checked(&self) -> bool {
        self.dom.flag(&html_id(&A::Page::UNLOCK.to_dom()), "checked")
    }

    pub(crate) fn desk(&self) -> &<A::Handler as Handler>::Desk {
        A::desk(&self.handler)
    }

    pub(crate) fn store(&self) -> &MemoryStore {
        self.desk().store().unwrap()
    }

    fn records(&self) -> BTreeMap<Identifier, Vec<u8>> {
        let records = self.store().range(0, u32::MAX).filter(|(_, bytes)| !is_state(bytes));
        records.map(|(_, bytes)| (identify(bytes).unwrap(), bytes.to_vec())).collect()
    }

    pub(crate) fn bodies(&self) -> BTreeMap<Identifier, (u32, Record<A::Body>)> {
        store::ids::<A::Body>(self.store())
            .map(|id| (id, self.store().decode::<Record<A::Body>>(id).unwrap()))
            .map(|(id, record)| (record.head.get(), (id, record)))
            .collect()
    }

    pub(crate) fn disputes(&self) -> Vec<Dispute<A::Body>> {
        Dispute::list(self.store())
    }

    pub(crate) fn disputed(&self) -> String {
        format!("競合 {}", self.disputes().len())
    }

    fn fetches(&mut self) -> Vec<(u32, String, Vec<u8>)> {
        self.sent
            .drain(..)
            .filter_map(|command| match command {
                Command::Fetch { request, path, body, .. } => Some((request, path, body)),
                _ => None,
            })
            .collect()
    }

    fn timeouts(&self) -> Vec<(u32, u32)> {
        self.sent
            .iter()
            .filter_map(|command| match command {
                Command::SetTimeout { request, delay_in_ms } => Some((*request, *delay_in_ms)),
                _ => None,
            })
            .collect()
    }

    fn seed(&mut self) {
        A::seed(&mut MemoryStore::new(self.handles.clone()).unwrap());
        let store = MemoryStore::new(self.handles.clone()).unwrap();
        self.handler.desk().set_store(store);
        self.act(|_| (vec![], vec![]));
    }
}

fn dialog() -> Id {
    Id::new(&[(Tag::Dialog, 0)])
}

fn heading() -> Id {
    Id::new(&[(Tag::Dialog, 0), (Tag::Header, 0), (Tag::H3, 0)])
}

fn message() -> Id {
    Id::new(&[(Tag::Dialog, 0), (Tag::Output, 0)])
}

fn preservation() -> Id {
    Preservation::<2>::to_dom()
}

enum Step {
    Act { device: usize },
    Finish { device: usize },
    Attach { device: usize },
    Calm { device: usize },
    Arrive { device: usize, request: u32, path: String, body: Vec<u8> },
    Answer { device: usize, request: u32, status: u16, body: Vec<u8> },
    Timeout { device: usize, request: u32 },
}

struct World<A: Stage> {
    rng:        Rng,
    now:        u64,
    order:      u64,
    serial:     u32,
    steps:      BTreeMap<(u64, u64), Step>,
    devices:    Vec<Device<A>>,
    cookies:    [bool; DEVICES],
    visible:    [bool; DEVICES],
    seen:       [Option<(Identifier, u32, [String; 2])>; DEVICES],
    collection: Collection<MemoryStore>,
    alive:      BTreeSet<String>,
    disputed:   BTreeMap<String, Identifier>,
    deleted:    BTreeSet<Identifier>,
    counts:     BTreeMap<&'static str, usize>,
}

impl<A: Stage> World<A> {
    fn new(seed: u64) -> Self {
        let store = MemoryStore::new(MemoryHandles::new()).unwrap();
        let mut world = Self {
            rng:        Rng::new(seed),
            now:        0,
            order:      0,
            serial:     0,
            steps:      BTreeMap::new(),
            devices:    iter::repeat_with(|| Device::new(START_IN_MS)).take(DEVICES).collect(),
            cookies:    [false; DEVICES],
            visible:    [true; DEVICES],
            seen:       [const { None }; DEVICES],
            collection: Collection::new(store).unwrap(),
            alive:      BTreeSet::new(),
            disputed:   BTreeMap::new(),
            deleted:    BTreeSet::new(),
            counts:     BTreeMap::new(),
        };
        world.devices[0].seed();
        for (_, record) in world.devices[0].bodies().values() {
            world.alive.extend(A::values(record));
        }
        for device in 0..DEVICES {
            world.devices[device].unlock();
            world.settle(device);
            world.schedule(0, Step::Act { device });
            world.schedule(CHAOS_IN_MS, Step::Calm { device });
        }
        world
    }

    fn chaos(&self) -> bool {
        self.now < CHAOS_IN_MS
    }

    fn schedule(&mut self, delay: u64, step: Step) {
        self.order += 1;
        self.steps.insert((self.now + delay, self.order), step);
    }

    fn delay(&mut self) -> u64 {
        let bound = if self.chaos() && self.rng.chance(10) { 45_000 } else { 200 };
        1 + self.rng.below(bound) as u64
    }

    fn lost(&mut self) -> bool {
        self.chaos() && self.rng.chance(10)
    }

    fn count(&mut self, name: &'static str) {
        *self.counts.entry(name).or_default() += 1;
    }

    fn settle(&mut self, device: usize) {
        for (request, delay) in self.devices[device].timeouts() {
            self.schedule(u64::from(delay), Step::Timeout { device, request });
        }
        for (request, path, body) in self.devices[device].fetches() {
            let delay = self.delay();
            if !self.lost() {
                self.schedule(delay, Step::Arrive { device, request, path, body });
            } else if request == LOGIN_REQUEST || self.rng.chance(50) {
                let answer = Step::Answer { device, request, status: 0, body: Vec::new() };
                self.schedule(delay, answer);
            }
        }
    }

    fn arrive(&mut self, device: usize, path: &str, body: &[u8]) -> (u16, Vec<u8>) {
        if path == "/api/v1/session" {
            self.cookies[device] = true;
            return (STATUS_OK, admission(USER));
        }
        if !self.cookies[device] {
            self.count("unauthorized");
            return (STATUS_UNAUTHORIZED, Vec::new());
        }
        let input = &mut &body[..];
        let epoch = u64::decode(input).unwrap();
        let answer = if path == format!("/api/v1/sync/{}/pull", A::NAME) {
            let budget = if self.rng.chance(50) { PULL_SIZE_MAX } else { 1 + self.rng.below(400) };
            self.collection.answer_pull(epoch, u64::decode(input).unwrap(), budget)
        } else {
            assert_eq!(path, format!("/api/v1/sync/{}/push", A::NAME));
            let entries = Vec::<SyncEntry>::decode(input).unwrap();
            self.collection.answer_push(epoch, &entries).unwrap()
        };
        (STATUS_OK, answer)
    }

    fn begin(&mut self, device: usize) {
        let entry = &mut self.devices[device];
        if entry.dom.open || entry.desk().store().is_none() {
            return;
        }
        if !entry.dom.hidden(&A::Page::CONFLICT.to_dom()) && self.rng.chance(50) {
            entry.click(A::Page::CONFLICT.to_dom());
        } else {
            let bodies = entry.bodies();
            if bodies.is_empty() {
                return;
            }
            let index = self.rng.below(bodies.len());
            let (identifier, (id, record)) = bodies.into_iter().nth(index).unwrap();
            let seen = A::values(&record);
            if !A::FORM {
                return self.edit(device, id, &seen);
            }
            A::open(entry, id);
            self.seen[device] = Some((identifier, id, seen));
        }
        let delay = 1 + self.rng.below(20_000) as u64;
        self.schedule(delay, Step::Finish { device });
    }

    fn edit(&mut self, device: usize, id: u32, seen: &[String; 2]) {
        self.serial += 1;
        let field = self.rng.below(2);
        let value = format!("v{}", self.serial);
        if !A::write(&mut self.devices[device], id, field, &value) {
            return;
        }
        self.alive.remove(&seen[field]);
        self.alive.insert(value);
        self.count("edited");
    }

    fn finish(&mut self, device: usize) {
        let entry = &mut self.devices[device];
        if !entry.dom.open {
            return;
        }
        if entry.desk().store().is_none() || self.rng.chance(20) {
            self.seen[device] = None;
            return entry.close();
        }
        match self.seen[device].take() {
            Some((subject, _, seen)) if self.rng.chance(5) => {
                self.deleted.insert(subject);
                A::delete(entry);
                seen.iter().for_each(|value| {
                    self.alive.remove(value);
                });
                self.count("deleted");
            }
            Some((_, id, seen)) => self.edit(device, id, &seen),
            None => self.decide(device),
        }
    }

    fn decide(&mut self, device: usize) {
        let entry = &mut self.devices[device];
        let mut n = 1;
        while n <= Choice::COUNT && !entry.dom.hidden(&Choice::to_dom::<LIST>(n)) {
            assert!(!entry.dom.text(&Choice::to_name::<LIST>(n)).is_empty());
            let [current, other] = [Side::Local, Side::Remote]
                .map(|side| String::from(entry.dom.text(&Choice::to_value::<LIST>(n, side))));
            let other_chosen = self.rng.chance(50);
            if other_chosen {
                let id = html_id(&Choice::to_input::<LIST>(n, Side::Remote));
                entry.dom.check(&id);
            }
            if (current.as_str(), other.as_str()) == ("残す", "削除する") {
                if other_chosen {
                    let dispute = entry.disputes().swap_remove(0);
                    self.deleted.insert(dispute.conflict.subject);
                    for value in A::values(&dispute.current) {
                        self.alive.remove(&value);
                    }
                }
            } else {
                self.alive.remove(if other_chosen { &current } else { &other });
            }
            n += 1;
        }
        assert!(n > 1);
        entry.submit();
        self.count("decided");
        if self.devices[device].dom.open {
            let delay = 1 + self.rng.below(5_000) as u64;
            self.schedule(delay, Step::Finish { device });
        }
    }

    fn act(&mut self, device: usize) {
        let entry = &mut self.devices[device];
        if !entry.dom.open && !entry.desk().is_unlocked() {
            self.count("expired");
            return self.devices[device].unlock();
        }
        if !self.chaos() {
            return;
        }
        match self.rng.below(12) {
            0..5 => self.begin(device),
            5..9 => self.devices[device].save(),
            9 => {
                self.visible[device] = !self.visible[device];
                self.show(device);
            }
            10 => {
                let entry = &mut self.devices[device];
                if entry.desk().store().is_some() && !entry.dom.open {
                    entry.act(|handler| handler.process_lost());
                    self.schedule(5_000, Step::Attach { device });
                }
            }
            _ => self.cookies[device] = false,
        }
    }

    fn show(&mut self, device: usize) {
        let state =
            if self.visible[device] { VisibilityState::Visible } else { VisibilityState::Hidden };
        self.devices[device].act(|handler| handler.process_visibility(state));
    }

    fn attach(&mut self, device: usize) {
        let entry = &mut self.devices[device];
        if entry.desk().store().is_none() {
            entry.handles = entry.handles.duplicate();
            let handles = entry.handles.clone();
            entry.act(|handler| handler.process_opened(Ok(handles)));
            self.count("attached");
        }
    }

    fn run(&mut self, step: Step) {
        let (Step::Act { device }
        | Step::Finish { device }
        | Step::Attach { device }
        | Step::Calm { device }
        | Step::Arrive { device, .. }
        | Step::Answer { device, .. }
        | Step::Timeout { device, .. }) = step;
        self.devices[device].handler.desk().set_now(START_IN_MS + self.now);
        match step {
            Step::Act { .. } => {
                self.act(device);
                let delay = 1 + self.rng.below(15_000) as u64;
                self.schedule(delay, Step::Act { device });
            }
            Step::Finish { .. } => self.finish(device),
            Step::Attach { .. } => self.attach(device),
            Step::Calm { .. } => {
                self.attach(device);
                if self.devices[device].dom.open {
                    self.devices[device].close();
                    self.seen[device] = None;
                }
                self.devices[device].save();
                if !self.devices[device].desk().is_unlocked() {
                    self.devices[device].unlock();
                }
                self.visible[device] = true;
                self.show(device);
            }
            Step::Arrive { request, path, body, .. } => {
                let (status, body) = self.arrive(device, &path, &body);
                let delay = self.delay();
                if !self.lost() {
                    self.schedule(delay, Step::Answer { device, request, status, body });
                } else if request == LOGIN_REQUEST {
                    let answer = Step::Answer { device, request, status: 0, body: Vec::new() };
                    self.schedule(delay, answer);
                }
            }
            Step::Answer { request, status, body, .. } => {
                self.devices[device].respond(request, status, body);
            }
            Step::Timeout { request, .. } => {
                self.devices[device].act(|handler| handler.process_timeout(request));
            }
        }
        self.check(device);
        self.settle(device);
    }

    fn check(&mut self, device: usize) {
        let entry = &self.devices[device];
        assert_eq!(entry.dom.open, entry.desk().editing());
        assert_eq!(entry.checked(), entry.desk().is_unlocked());
        let Some(store) = entry.desk().store() else { return };
        assert_eq!(entry.persistence().0, store.is_saved());
        for conflict in store::list::<Conflict<A::Body>>(store).unwrap() {
            if let Some(alternative) = &conflict.alternative {
                let subject = conflict.subject;
                self.disputed.extend(A::values(alternative).map(|value| (value, subject)));
            }
        }
        if entry.dom.open {
            return;
        }
        let count = entry.disputes().len();
        assert_eq!(entry.dom.hidden(&A::Page::CONFLICT.to_dom()), count == 0);
        if count > 0 {
            assert_eq!(entry.dom.text(&A::Page::CONFLICT.to_dom()), entry.disputed());
        }
        assert_eq!(A::shown(entry), A::expected(entry));
    }
}

fn run<A: Stage>(seed: u64) -> BTreeMap<&'static str, usize> {
    let mut world = World::<A>::new(seed);
    while let Some(((now, _), step)) = world.steps.pop_first() {
        if now > CHAOS_IN_MS + QUIET_IN_MS {
            break;
        }
        world.now = now;
        world.run(step);
    }
    let first = world.devices[0].records();
    for (index, device) in world.devices.iter().enumerate() {
        assert_eq!(device.records(), first, "seed {seed} device {index}");
        assert_eq!(device.persistence(), (true, true), "seed {seed} device {index}");
    }
    let mut present = BTreeSet::new();
    for (_, record) in world.devices[0].bodies().values() {
        present.extend(A::values(record));
    }
    for dispute in world.devices[0].disputes() {
        present.extend(dispute.conflict.alternative.iter().flat_map(|a| A::values(a)));
    }
    for value in world.alive.difference(&present) {
        let subject = world.disputed.get(value);
        assert!(
            subject.is_some_and(|subject| world.deleted.contains(subject)),
            "seed {seed}: {value} {present:?}"
        );
    }
    world.counts
}

pub(crate) fn every_device_shows_every_value_nobody_replaced_once_the_world_is_quiet<A: Stage>() {
    let counts = thread::scope(|scope| {
        let workers: Vec<_> = (0..WORKERS)
            .map(|worker| {
                let seeds = (worker..SEEDS).step_by(WORKERS as usize);
                scope.spawn(move || seeds.map(run::<A>).collect::<Vec<_>>())
            })
            .collect();
        workers.into_iter().flat_map(|worker| worker.join().unwrap()).collect::<Vec<_>>()
    });
    for name in ["edited", "deleted", "decided", "unauthorized", "attached", "expired"] {
        let count: usize = counts.iter().filter_map(|counts| counts.get(name)).sum();
        assert_eq!(count > 20, A::FORM || name != "deleted", "{name} {count}");
    }
}

pub(crate) struct Peer {
    collection: Collection<MemoryStore>,
    user:       Identifier,
}

impl Peer {
    fn new() -> Self {
        let store = MemoryStore::new(MemoryHandles::new()).unwrap();
        Self { collection: Collection::new(store).unwrap(), user: USER }
    }

    fn answer(&mut self, path: &str, body: &[u8]) -> Vec<u8> {
        if path == "/api/v1/session" {
            return admission(self.user);
        }
        let input = &mut &body[..];
        let epoch = u64::decode(input).unwrap();
        if path.ends_with("/pull") {
            self.collection.answer_pull(epoch, u64::decode(input).unwrap(), PULL_SIZE_MAX)
        } else {
            let entries = Vec::<SyncEntry>::decode(input).unwrap();
            self.collection.answer_push(epoch, &entries).unwrap()
        }
    }

    pub(crate) fn settle<A: Stage>(&mut self, device: &mut Device<A>) {
        loop {
            let fetches = device.fetches();
            if fetches.is_empty() {
                return;
            }
            for (request, path, body) in fetches {
                let answer = self.answer(&path, &body);
                device.respond(request, STATUS_OK, answer);
            }
        }
    }
}

pub(crate) fn pair<A: Stage>() -> (Peer, [Device<A>; 2]) {
    let mut peer = Peer::new();
    let mut devices = [(); 2].map(|()| Device::new(START_IN_MS));
    devices[0].seed();
    for device in &mut devices {
        device.unlock();
        peer.settle(device);
    }
    (peer, devices)
}

pub(crate) fn synchronize<A: Stage>(peer: &mut Peer, device: &mut Device<A>) {
    device.act(|handler| handler.process_visibility(VisibilityState::Visible));
    peer.settle(device);
}

pub(crate) fn edit<A: Stage>(device: &mut Device<A>, number: u8, field: usize, value: &str) {
    let (id, _) = device.bodies()[&Identifier([number; 16])];
    assert!(A::write(device, id, field, value));
}

pub(crate) fn choice<A: Stage>(device: &Device<A>, n: u16) -> [&str; 3] {
    [
        device.dom.text(&Choice::to_name::<LIST>(n)),
        device.dom.text(&Choice::to_value::<LIST>(n, Side::Local)),
        device.dom.text(&Choice::to_value::<LIST>(n, Side::Remote)),
    ]
}

pub(crate) fn choices<A: Stage>(device: &Device<A>) -> Vec<[&str; 3]> {
    (1..=Choice::COUNT)
        .filter(|&n| !device.dom.hidden(&Choice::to_row::<LIST>(n)))
        .map(|n| choice(device, n))
        .collect()
}

pub(crate) fn content<A: Stage>(device: &Device<A>, number: u8) -> [String; 2] {
    A::values(&device.bodies()[&Identifier([number; 16])].1)
}

pub(crate) fn advance<A: Stage>(device: &mut Device<A>, now_in_ms: u64) {
    device.handler.desk().set_now(START_IN_MS + now_in_ms);
}

pub(crate) fn disputed_pair<A: Stage>() -> (Peer, [Device<A>; 2]) {
    let (mut peer, mut devices) = pair();
    for (index, device) in devices.iter_mut().enumerate() {
        advance(device, 1_000 * (index as u64 + 1));
        edit(device, 1, 0, ["a", "b"][index]);
        edit(device, 1, 1, ["", "d"][index]);
        device.save();
        peer.settle(device);
    }
    synchronize(&mut peer, &mut devices[0]);
    (peer, devices)
}

pub(crate) fn a_dispute_shows_both_values_in_the_shared_rows<A: Stage>() {
    let (_, [mut device, _]) = disputed_pair::<A>();
    assert_eq!(content(&device, 1), ["b", "d"]);
    assert_eq!(device.dom.text(&A::Page::CONFLICT.to_dom()), "競合 1");
    device.click(A::Page::CONFLICT.to_dom());
    assert_eq!(device.dom.text(&heading()), "b");
    assert_eq!(device.dom.text(&message()), dispute::explain(Language::Ja));
    let [first, second] = A::FIELDS;
    assert_eq!(choices(&device), [[first, "b", "a"], [second, "d", "なし"]]);
    assert_eq!(device.dom.submission(), "1=%31&2=%31");
}

pub(crate) fn the_chosen_values_reach_every_device_and_close_the_dispute<A: Stage>() {
    let (mut peer, mut devices) = disputed_pair::<A>();
    let device = &mut devices[0];
    device.click(A::Page::CONFLICT.to_dom());
    device.dom.check(&html_id(&Choice::to_input::<LIST>(1, Side::Remote)));
    advance(device, 60_000);
    device.submit();
    assert!(!device.dom.open);
    assert_eq!(device.persistence(), (false, false));
    let (_, resolved) = &device.bodies()[&Identifier([1; 16])];
    let mut touched = resolved.clone();
    touched.head.touch(START_IN_MS + 60_000);
    assert_eq!(resolved.head, touched.head);
    device.save();
    peer.settle(device);
    synchronize(&mut peer, &mut devices[1]);
    for device in &devices {
        assert_eq!(content(device, 1), ["a", "d"]);
        assert_eq!(A::shown(device), A::expected(device));
        assert!(device.dom.hidden(&A::Page::CONFLICT.to_dom()));
        assert_eq!(device.persistence(), (true, true));
        assert!(store::ids::<Conflict<A::Body>>(device.store()).next().is_none());
    }
}

fn rewrite_elsewhere<A: Stage>(device: &mut Device<A>, number: u8, value: &str) {
    let (id, mut record) = device.bodies()[&Identifier([number; 16])].clone();
    A::set(&mut record.body, 0, value);
    let handles = device.handles.duplicate();
    let mut other = MemoryStore::new(handles.clone()).unwrap();
    other.encode(id, &record);
    other.save().unwrap();
    drop(other);
    device.act(|handler| handler.process_lost());
    device.act(|handler| handler.process_opened(Ok(handles)));
}

pub(crate) fn the_page_behind_an_open_dialog_is_drawn_again_once_it_closes<A: Stage>() {
    let (_, [mut device, _]) = disputed_pair::<A>();
    let shown = A::shown(&device);
    device.click(A::Page::CONFLICT.to_dom());
    rewrite_elsewhere(&mut device, 2, "c");
    assert_eq!(A::shown(&device), shown);
    device.close();
    assert_eq!(A::shown(&device), A::expected(&device));
    assert_ne!(A::shown(&device), shown);
}

pub(crate) fn a_conflict_with_nothing_left_to_show_ends_with_the_next_save<A: Stage>() {
    let (mut peer, [mut device, mut other]) = disputed_pair::<A>();
    edit(&mut device, 1, 0, "a");
    edit(&mut device, 1, 1, "");
    assert!(device.dom.hidden(&A::Page::CONFLICT.to_dom()));
    assert_eq!(store::ids::<Conflict<A::Body>>(device.store()).count(), 1);
    device.save();
    peer.settle(&mut device);
    synchronize(&mut peer, &mut other);
    for device in [&device, &other] {
        assert_eq!(store::ids::<Conflict<A::Body>>(device.store()).count(), 0);
        assert_eq!(content(device, 1), ["a", ""]);
    }
}

pub(crate) fn a_dispute_that_changed_while_it_was_open_is_shown_again_and_adopts_nothing<
    A: Stage,
>() {
    let (_, [mut device, _]) = disputed_pair::<A>();
    device.click(A::Page::CONFLICT.to_dom());
    device.dom.check(&html_id(&Choice::to_input::<LIST>(1, Side::Remote)));
    rewrite_elsewhere(&mut device, 1, "c");
    device.submit();
    assert!(device.dom.open);
    assert_eq!(content(&device, 1), ["c", "d"]);
    assert_eq!(choice(&device, 1), [A::FIELDS[0], "c", "a"]);
    assert_eq!(device.dom.submission(), "1=%31&2=%31");
}

pub(crate) fn the_next_dispute_replaces_the_rows_of_the_one_before_it<A: Stage>() {
    for noted in [1, 2] {
        let (mut peer, mut devices) = pair::<A>();
        for (index, device) in devices.iter_mut().enumerate() {
            advance(device, 1_000 * (index as u64 + 1));
            for number in [1, 2] {
                edit(device, number, 0, ["a", "b"][index]);
            }
            edit(device, noted, 1, ["c", "d"][index]);
            device.save();
            peer.settle(device);
        }
        let device = &mut devices[0];
        synchronize(&mut peer, device);
        assert_eq!(device.dom.text(&A::Page::CONFLICT.to_dom()), "競合 2");
        device.click(A::Page::CONFLICT.to_dom());
        let mut submissions = Vec::new();
        while device.dom.open {
            let rows = choices(device).len();
            assert_eq!(device.dom.submission().split('&').count(), rows);
            submissions.push(rows);
            device.submit();
        }
        submissions.sort_unstable();
        assert_eq!(submissions, [1, 2]);
    }
}

pub(crate) fn a_login_shows_its_outcome_and_keeps_the_lock_true_to_the_session<A: Stage>() {
    let cases = [
        (STATUS_UNAUTHORIZED, Vec::new(), Login::Refused, false),
        (0, Vec::new(), Login::Unreachable, true),
        (500, Vec::new(), Login::Unreachable, true),
        (STATUS_OK, vec![1, 2, 3], Login::Abandoned, false),
    ];
    for (status, body, login, unlocked) in cases {
        let mut device = Device::<A>::new(START_IN_MS);
        device.unlock();
        device.fetches();
        device.respond(LOGIN_REQUEST, status, body);
        assert_eq!(device.checked(), unlocked, "{status}");
        assert_eq!(device.checked(), device.desk().is_unlocked());
        let shown = |message| device.dom.texts.values().any(|text| text == message);
        assert!(login.display(Language::Ja).is_none_or(shown), "{status}");
    }
}

pub(crate) fn an_unreachable_server_is_asked_again_and_then_synchronized<A: Stage>() {
    let mut peer = Peer::new();
    let mut device = Device::<A>::new(START_IN_MS);
    device.seed();
    device.unlock();
    device.fetches();
    device.respond(LOGIN_REQUEST, 0, Vec::new());
    let (request, delay) = device.timeouts().pop().unwrap();
    assert_eq!(delay, 60_000);
    device.act(|handler| handler.process_timeout(request));
    peer.settle(&mut device);
    assert_eq!(device.persistence(), (true, true));
}

pub(crate) fn a_login_after_a_logout_does_not_wait_for_the_answer_the_logout_abandoned<A: Stage>() {
    let (mut peer, [mut device, _]) = pair::<A>();
    device.act(|handler| handler.process_visibility(VisibilityState::Visible));
    let abandoned = device.fetches().pop().unwrap();
    device.log_out();
    assert_eq!(device.persistence(), (true, false));
    device.unlock();
    peer.settle(&mut device);
    assert_eq!(device.persistence(), (true, true));
    device.respond(abandoned.0, STATUS_UNAUTHORIZED, Vec::new());
    assert!(device.fetches().is_empty());
    assert_eq!(device.persistence(), (true, true));
}

fn strange<A: Stage>() -> (Peer, Device<A>) {
    let (_, [mut device, _]) = pair();
    device.log_out();
    let mut peer = Peer { user: STRANGER, ..Peer::new() };
    device.unlock();
    peer.settle(&mut device);
    (peer, device)
}

pub(crate) fn another_account_is_asked_about_before_anything_is_sent<A: Stage>() {
    let (peer, device) = strange::<A>();
    assert!(device.dom.open);
    let shown = [heading(), message()].map(|id| String::from(device.dom.text(&id)));
    assert_eq!(shown, explain_stranger(Language::Ja));
    assert!(peer.collection.pull(0, PULL_SIZE_MAX).0.is_empty());
}

pub(crate) fn moving_a_store_to_another_account_sends_every_record<A: Stage>() {
    let (mut peer, mut device) = strange::<A>();
    let records = device.records();
    device.submit();
    peer.settle(&mut device);
    assert_eq!(device.persistence(), (true, true));
    assert_eq!(device.records(), records);
    assert_eq!(peer.collection.pull(0, PULL_SIZE_MAX).0.len(), records.len());
}

pub(crate) fn declining_another_account_logs_out_and_keeps_every_record<A: Stage>() {
    let (peer, mut device) = strange::<A>();
    let records = device.records();
    device.close();
    assert!(!device.desk().is_unlocked());
    assert!(!device.checked());
    assert_eq!(device.records(), records);
    assert!(peer.collection.pull(0, PULL_SIZE_MAX).0.is_empty());
}

pub(crate) fn another_account_waits_for_the_open_dialog<A: Stage>() {
    let (_, [mut device, _]) = disputed_pair::<A>();
    device.log_out();
    let mut peer = Peer { user: STRANGER, ..Peer::new() };
    device.unlock();
    device.click(A::Page::CONFLICT.to_dom());
    peer.settle(&mut device);
    assert!(device.dom.open && !device.desk().is_stranger());
    device.close();
    peer.settle(&mut device);
    assert!(device.dom.open && device.desk().is_stranger());
}

pub(crate) fn a_file_read_while_the_store_is_away_is_imported_once_it_is_back<A: Stage>() {
    let (_, [mut device, _]) = pair::<A>();
    let before = device.records();
    device.send(EventType::Change, A::Page::IMPORT.to_dom(), "");
    let request = device
        .sent
        .iter()
        .find_map(|command| match command {
            Command::ReadFile { request, .. } => Some(*request),
            _ => None,
        })
        .unwrap();
    let bytes = A::file();
    device.act(|handler| handler.process_lost());
    let size = bytes.len() as u32;
    device.act(|handler| handler.process_file(request, FileEvent::Part { size, bytes }));
    device.act(|handler| handler.process_attached());
    let handles = device.handles.duplicate();
    device.act(|handler| handler.process_opened(Ok(handles)));
    assert!(device.records().len() > before.len());
    assert!(before.iter().all(|(id, bytes)| device.records().get(id) == Some(bytes)));
    assert_eq!(device.persistence(), (false, false));
    assert_eq!(A::shown(&device), A::expected(&device));
}

macro_rules! tests {
    ($stage:ty) => {
        $crate::desk::simulation::tests! {
            $stage:
            every_device_shows_every_value_nobody_replaced_once_the_world_is_quiet,
            a_dispute_shows_both_values_in_the_shared_rows,
            the_chosen_values_reach_every_device_and_close_the_dispute,
            a_dispute_that_changed_while_it_was_open_is_shown_again_and_adopts_nothing,
            a_conflict_with_nothing_left_to_show_ends_with_the_next_save,
            the_page_behind_an_open_dialog_is_drawn_again_once_it_closes,
            the_next_dispute_replaces_the_rows_of_the_one_before_it,
            a_login_shows_its_outcome_and_keeps_the_lock_true_to_the_session,
            an_unreachable_server_is_asked_again_and_then_synchronized,
            a_login_after_a_logout_does_not_wait_for_the_answer_the_logout_abandoned,
            another_account_is_asked_about_before_anything_is_sent,
            moving_a_store_to_another_account_sends_every_record,
            declining_another_account_logs_out_and_keeps_every_record,
            another_account_waits_for_the_open_dialog,
            a_file_read_while_the_store_is_away_is_imported_once_it_is_back,
        }
    };
    ($stage:ty: $($name:ident,)*) => {
        $(
            #[test]
            fn $name() {
                $crate::desk::simulation::$name::<$stage>();
            }
        )*
    };
}
pub(crate) use tests;
