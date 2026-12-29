use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::iter;
use std::{fs, sync::LazyLock, thread};

use super::*;
use crate::{
    En, Input, Output, Rng, credential,
    event::{
        GET_CREDENTIAL_REQUEST, LOGIN_REQUEST, LOGOUT_REQUEST, STATUS_OK, STATUS_UNAUTHORIZED,
    },
    file_store::{MemoryHandles, MemoryStore},
    host::{
        Flags, KeyName,
        dom::{Id, html_id},
    },
    object::Side,
    server::sync::{Collection, Entry as SyncEntry, PULL_SIZE_MAX},
    sync::is_state,
    time::pack,
    vault,
};

const LIST: u16 = Dialog::List.number()[0];
const USER: Identifier = Identifier([200; 16]);
const STRANGER: Identifier = Identifier([201; 16]);
const START_IN_MS: u64 = 1_790_900_000_000;
const DEVICES: usize = 3;
const APPOINTMENTS: u8 = 3;
const TAGS_PER_CALENDAR: usize = 3;
const SEEDS: u64 = 60;
const WORKERS: u64 = 4;
const CHAOS_IN_MS: u64 = 900_000;
const QUIET_IN_MS: u64 = 400_000;

static HTML: LazyLock<String> = LazyLock::new(|| {
    fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/distribution/calendar/index.html"))
        .unwrap()
});

#[derive(PartialEq)]
enum Kind {
    Radio,
    Checkbox,
    Text,
}

struct Control {
    id:    String,
    name:  String,
    kind:  Kind,
    value: String,
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    tag[start..].split('"').next()
}

static TAGS: LazyLock<BTreeMap<String, &'static str>> = LazyLock::new(|| {
    HTML.split('<')
        .filter_map(|tag| {
            let tag = tag.split('>').next()?;
            Some((String::from(attribute(tag, "id")?), tag))
        })
        .collect()
});

static CONTROLS: LazyLock<Vec<Control>> = LazyLock::new(|| {
    TAGS.iter()
        .filter(|(_, tag)| attribute(tag, "form") == Some("form") && !tag.starts_with("button"))
        .map(|(id, tag)| Control {
            id:    id.clone(),
            name:  String::from(attribute(tag, "name").unwrap()),
            kind:  match attribute(tag, "type") {
                Some("radio") => Kind::Radio,
                Some("checkbox") => Kind::Checkbox,
                _ => Kind::Text,
            },
            value: String::from(attribute(tag, "value").unwrap_or_default()),
        })
        .collect()
});

struct Dom {
    flags:  BTreeMap<(String, &'static str), bool>,
    texts:  BTreeMap<String, String>,
    values: BTreeMap<String, String>,
    open:   bool,
}

impl Dom {
    fn new() -> Self {
        Self {
            flags:  BTreeMap::new(),
            texts:  BTreeMap::new(),
            values: BTreeMap::new(),
            open:   false,
        }
    }

    fn flag(&self, id: &str, name: &'static str) -> bool {
        self.flags.get(&(String::from(id), name)).copied().unwrap_or_else(|| {
            let tag = TAGS.get(id).unwrap_or_else(|| panic!("{id}"));
            tag.split(' ').any(|word| word == name)
        })
    }

    fn hidden(&self, id: &Id) -> bool {
        self.flag(&html_id(id), "hidden")
    }

    fn text(&self, id: &Id) -> &str {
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

    fn check(&mut self, id: &str) {
        if let Some(chosen) =
            CONTROLS.iter().find(|control| control.id == id && control.kind == Kind::Radio)
        {
            for control in
                CONTROLS.iter().filter(|c| c.kind == Kind::Radio && c.name == chosen.name)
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
            assert!(TAGS.contains_key(&html_id(id)), "{}", html_id(id));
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
                assert_eq!(*id, Page::Dialog.to_dom());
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

    fn submission(&self) -> String {
        let pairs: Vec<String> = CONTROLS
            .iter()
            .filter(|control| self.enabled(&control.id))
            .filter(|control| control.kind == Kind::Text || self.flag(&control.id, "checked"))
            .map(|control| {
                let value = if control.kind != Kind::Text {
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

struct Device {
    handler: Handler<MemoryStore>,
    handles: MemoryHandles,
    dom:     Dom,
    sent:    Vec<Command>,
}

impl Device {
    fn new(now_in_ms: u64) -> Self {
        let handles = MemoryHandles::new();
        let mut handler = Handler::new(1500.0, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), 16.0);
        handler.now_in_ms = now_in_ms;
        handler.attach(MemoryStore::new(handles.clone()).unwrap());
        let mut device = Self { handler, handles, dom: Dom::new(), sent: Vec::new() };
        device.act(|handler| handler.initial_draw());
        device
    }

    fn act(
        &mut self,
        process: impl FnOnce(&mut Handler<MemoryStore>) -> (Vec<Event>, Vec<Command>),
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

    fn send(&mut self, event_type: EventType, id: Id, value: &str) {
        let event = event(event_type, id, String::from(value));
        self.act(|handler| handler.process_element(&event));
    }

    fn click(&mut self, page: Page) {
        assert!(!self.dom.hidden(&page.to_dom()));
        self.send(EventType::Click, page.to_dom(), "");
    }

    fn close(&mut self) {
        self.dom.open = false;
        self.send(EventType::Close, Page::Dialog.to_dom(), "");
    }

    fn submit(&mut self) {
        let query = self.dom.submission();
        let open = self.dom.open;
        assert!(open);
        self.send(EventType::Submit, Page::Form.to_dom(), &query);
        if !self.dom.open {
            self.send(EventType::Close, Page::Dialog.to_dom(), "");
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
        self.send(EventType::Change, Page::Unlock.to_dom(), "on");
        self.submit();
        assert!(matches!(self.sent.pop(), Some(Command::GetCredential { .. })));
        self.respond(GET_CREDENTIAL_REQUEST, STATUS_OK, passkey());
    }

    fn save(&mut self) {
        let id = Preservation::<{ Header::Preservation.number()[0] }>::to_dom();
        if !self.dom.flag(&html_id(&id), "disabled") {
            self.send(EventType::Change, id, "on");
        }
    }

    fn persistence(&self) -> (bool, bool) {
        let id = html_id(&Preservation::<{ Header::Preservation.number()[0] }>::to_dom());
        (self.dom.flag(&id, "disabled"), self.dom.flag(&id, "checked"))
    }

    fn store(&self) -> &MemoryStore {
        self.handler.store.as_ref().unwrap()
    }

    fn records(&self) -> BTreeMap<Identifier, Vec<u8>> {
        let records = self.store().range(0, u32::MAX).filter(|(_, bytes)| !is_state(bytes));
        records.map(|(_, bytes)| (identify(bytes).unwrap(), bytes.to_vec())).collect()
    }

    fn appointments(&self) -> BTreeMap<Identifier, (u32, Record<Appointment>)> {
        self.handler
            .appointment_ids()
            .into_iter()
            .map(|id| (id, self.handler.appointment(id).unwrap()))
            .map(|(id, record)| (record.head.get(), (id, record)))
            .collect()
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
        let tag = |parent, number: u8, title: &str| {
            let mut tag = Record::new(Tag::new(parent, 1, title));
            tag.head.set(Identifier([number; 16]));
            tag
        };
        let tags = [
            (Parent::Location, 101, "Studio"),
            (Parent::Status, 102, "s"),
            (Parent::Type, 103, "t"),
        ]
        .map(|(parent, number, title)| tag(parent, number, title));
        let day = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let cell = Cell { day, spatial: calendar::appointment::Spatial(Identifier([101; 16])) };
        let store = self.handler.store.as_mut().unwrap();
        for tag in &tags {
            let id = store.issue_id();
            store.encode(id, tag);
        }
        for number in 1..=APPOINTMENTS {
            let hour = |hour: u8| Length::new(TimeUnit::Hour, u64::from(9 + hour));
            let mut record = Record::new(Appointment::new(
                &[cell],
                hour(number),
                hour(number + 1),
                &format!("title{number}"),
                &[Identifier([103; 16])],
                Identifier([102; 16]),
                &format!("note{number}"),
            ));
            record.head.set(Identifier([number; 16]));
            let id = store.issue_id();
            store.encode(id, &record);
        }
        store.save().unwrap();
        let commands = self.handler.redraw();
        commands.iter().for_each(|command| self.dom.apply(command));
    }
}

fn values(record: &Appointment) -> [String; 2] {
    [record.title.clone(), record.note.clone()]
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

struct World {
    rng:        Rng,
    now:        u64,
    order:      u64,
    serial:     u32,
    steps:      BTreeMap<(u64, u64), Step>,
    devices:    Vec<Device>,
    cookies:    [bool; DEVICES],
    visible:    [bool; DEVICES],
    seen:       [Option<(Identifier, [String; 2])>; DEVICES],
    collection: Collection<MemoryStore>,
    alive:      BTreeSet<String>,
    disputed:   BTreeMap<String, Identifier>,
    deleted:    BTreeSet<Identifier>,
    counts:     BTreeMap<&'static str, usize>,
}

impl World {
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
        for number in 1..=APPOINTMENTS {
            world.alive.extend([format!("title{number}"), format!("note{number}")]);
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
        let answer = if path == "/api/v1/sync/calendar/pull" {
            let budget = if self.rng.chance(50) { PULL_SIZE_MAX } else { 1 + self.rng.below(400) };
            self.collection.answer_pull(epoch, u64::decode(input).unwrap(), budget)
        } else {
            assert_eq!(path, "/api/v1/sync/calendar/push");
            let entries = Vec::<SyncEntry>::decode(input).unwrap();
            self.collection.answer_push(epoch, &entries).unwrap()
        };
        (STATUS_OK, answer)
    }

    fn begin(&mut self, device: usize) {
        let entry = &mut self.devices[device];
        if entry.dom.open || entry.handler.store.is_none() {
            return;
        }
        if !entry.dom.hidden(&Page::Conflict.to_dom()) && self.rng.chance(50) {
            entry.click(Page::Conflict);
        } else {
            let appointments = entry.appointments();
            if appointments.is_empty() {
                return;
            }
            let index = self.rng.below(appointments.len());
            let (identifier, (id, record)) = appointments.into_iter().nth(index).unwrap();
            entry.act(|handler| (vec![], handler.edit_commands(id, 0)));
            self.seen[device] = Some((identifier, values(&record)));
        }
        let delay = 1 + self.rng.below(20_000) as u64;
        self.schedule(delay, Step::Finish { device });
    }

    fn finish(&mut self, device: usize) {
        let entry = &mut self.devices[device];
        if !entry.dom.open {
            return;
        }
        if entry.handler.store.is_none() || self.rng.chance(20) {
            self.seen[device] = None;
            return entry.close();
        }
        match self.seen[device].take() {
            Some((subject, seen)) if self.rng.chance(5) => {
                self.deleted.insert(subject);
                entry.click(Page::Delete);
                entry.send(EventType::Close, Page::Dialog.to_dom(), "");
                seen.iter().for_each(|value| {
                    self.alive.remove(value);
                });
                self.count("deleted");
            }
            Some((_, seen)) => {
                self.serial += 1;
                let index = self.rng.below(2);
                let value = format!("v{}", self.serial);
                let field = [Field::Title, Field::Note][index];
                let control = html_id(&field.to_dom::<LIST>()[0]);
                assert_eq!(entry.dom.values[&control], seen[index]);
                entry.dom.values.insert(control, value.clone());
                entry.submit();
                if entry.dom.open {
                    assert!(store::list::<Tag>(entry.store()).unwrap().len() < TAGS_PER_CALENDAR);
                    return entry.close();
                }
                self.alive.remove(&seen[index]);
                self.alive.insert(value);
                self.count("edited");
            }
            None => self.decide(device),
        }
    }

    fn decide(&mut self, device: usize) {
        let entry = &mut self.devices[device];
        let mut n = 1;
        while n <= CHOICE_MAX_COUNT && !entry.dom.hidden(&Choice::to_dom::<LIST>(n)) {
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
                    let disputed = entry.handler.disputes().swap_remove(0);
                    let Disputed::Appointment(dispute) = disputed else { unreachable!() };
                    self.deleted.insert(dispute.conflict.subject);
                    for value in values(&dispute.current) {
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
        if !entry.dom.open && !entry.handler.keyring.is_unlocked() {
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
                if entry.handler.store.is_some() && !entry.dom.open {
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
        if entry.handler.store.is_none() {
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
        self.devices[device].handler.now_in_ms = START_IN_MS + self.now;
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
                if !self.devices[device].handler.keyring.is_unlocked() {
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
        assert_eq!(entry.dom.open, entry.handler.dialog.is_some());
        let unlock = html_id(&Page::Unlock.to_dom());
        assert_eq!(entry.dom.flag(&unlock, "checked"), entry.handler.keyring.is_unlocked());
        let Some(store) = &entry.handler.store else { return };
        assert_eq!(entry.persistence().0, store.is_saved());
        for conflict in store::list::<object::Conflict<Appointment>>(store).unwrap() {
            if let Some(alternative) = &conflict.alternative {
                let subject = conflict.subject;
                self.disputed.extend(values(alternative).map(|value| (value, subject)));
            }
        }
        let disputes = entry.handler.disputes().len();
        assert_eq!(entry.dom.hidden(&Page::Conflict.to_dom()), disputes == 0);
        if disputes > 0 {
            assert_eq!(entry.dom.text(&Page::Conflict.to_dom()), format!("競合 {disputes}"));
        }
        let shown: BTreeSet<String> = (1..=APPOINTMENTS)
            .map(u16::from)
            .filter(|&n| {
                !entry
                    .dom
                    .flags
                    .get(&(html_id(&Page::Card(n).to_dom()), "hidden"))
                    .copied()
                    .unwrap_or(true)
            })
            .map(|n| {
                let part = |part: calendar::appointment::CardPart| {
                    entry.dom.text(&part.to_dom::<{ SurfaceList::Card.number()[0] }>(n)).to_string()
                };
                format!(
                    "{}|{}|{}",
                    part(calendar::appointment::CardPart::Title),
                    part(calendar::appointment::CardPart::Note),
                    part(calendar::appointment::CardPart::Status).starts_with("競合"),
                )
            })
            .collect();
        let subjects: Vec<u32> = entry
            .handler
            .disputes()
            .iter()
            .filter_map(|disputed| match disputed {
                Disputed::Appointment(dispute) => Some(dispute.subject),
                Disputed::Tag(_) => None,
            })
            .collect();
        let expected: BTreeSet<String> = entry
            .appointments()
            .values()
            .filter(|_| entry.handler.count_locations() > 0)
            .map(|(id, r)| format!("{}|{}|{}", r.title, r.note, subjects.contains(id)))
            .collect();
        assert_eq!(shown, expected);
    }
}

fn run(seed: u64) -> BTreeMap<&'static str, usize> {
    let mut world = World::new(seed);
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
    for (_, record) in world.devices[0].appointments().values() {
        present.extend(values(record));
    }
    for disputed in world.devices[0].handler.disputes() {
        if let Disputed::Appointment(dispute) = disputed {
            present.extend(dispute.conflict.alternative.iter().flat_map(|a| values(a)));
        }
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

#[test]
fn every_device_shows_every_value_nobody_replaced_once_the_world_is_quiet() {
    let counts = thread::scope(|scope| {
        let workers: Vec<_> = (0..WORKERS)
            .map(|worker| {
                let seeds = (worker..SEEDS).step_by(WORKERS as usize);
                scope.spawn(move || seeds.map(run).collect::<Vec<_>>())
            })
            .collect();
        workers.into_iter().flat_map(|worker| worker.join().unwrap()).collect::<Vec<_>>()
    });
    for name in ["edited", "deleted", "decided", "unauthorized", "attached", "expired"] {
        let count: usize = counts.iter().filter_map(|counts| counts.get(name)).sum();
        assert!(count > 20, "{name} {count}");
    }
}

struct Peer {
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

    fn settle(&mut self, device: &mut Device) {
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

fn pair() -> (Peer, [Device; 2]) {
    let mut peer = Peer::new();
    let mut devices = [(); 2].map(|()| Device::new(START_IN_MS));
    devices[0].seed();
    for device in &mut devices {
        device.unlock();
        peer.settle(device);
    }
    (peer, devices)
}

fn synchronize(peer: &mut Peer, device: &mut Device) {
    device.act(|handler| handler.process_visibility(VisibilityState::Visible));
    peer.settle(device);
}

fn open(device: &mut Device, number: u8) {
    let (id, _) = device.appointments()[&Identifier([number; 16])];
    device.act(|handler| (vec![], handler.edit_commands(id, 0)));
}

fn edit(device: &mut Device, number: u8, field: Field, value: &str) {
    open(device, number);
    device.dom.values.insert(html_id(&field.to_dom::<LIST>()[0]), String::from(value));
    device.submit();
    assert!(!device.dom.open);
}

fn choice(device: &Device, n: u16) -> [&str; 3] {
    [
        device.dom.text(&Choice::to_name::<LIST>(n)),
        device.dom.text(&Choice::to_value::<LIST>(n, Side::Local)),
        device.dom.text(&Choice::to_value::<LIST>(n, Side::Remote)),
    ]
}

fn content(device: &Device, number: u8) -> [String; 2] {
    values(&device.appointments()[&Identifier([number; 16])].1)
}

fn disputed_pair() -> (Peer, [Device; 2]) {
    let (mut peer, mut devices) = pair();
    for (index, device) in devices.iter_mut().enumerate() {
        device.handler.now_in_ms += 1_000 * (index as u64 + 1);
        edit(device, 1, Field::Title, ["a", "b"][index]);
        edit(device, 1, Field::Note, ["", "d"][index]);
        device.save();
        peer.settle(device);
    }
    synchronize(&mut peer, &mut devices[0]);
    (peer, devices)
}

#[test]
fn a_dispute_shows_both_values_in_the_rows_of_the_entry_form() {
    let (_, [mut device, _]) = disputed_pair();
    assert_eq!(content(&device, 1), ["b", "d"]);
    assert_eq!(device.dom.text(&Page::Conflict.to_dom()), "競合 1");
    device.click(Page::Conflict);
    assert_eq!(device.dom.text(&Page::Heading.to_dom()), "b");
    let shown: Vec<_> = (1..=CHOICE_MAX_COUNT)
        .filter(|&n| !device.dom.hidden(&Choice::to_row::<LIST>(n)))
        .map(|n| choice(&device, n))
        .collect();
    assert_eq!(shown, [["タイトル", "b", "a"], ["メモ", "d", "なし"]]);
    assert_eq!(device.dom.submission(), "1=%31&2=%31");
}

#[test]
fn the_chosen_values_reach_every_device_and_close_the_dispute() {
    let (mut peer, mut devices) = disputed_pair();
    let device = &mut devices[0];
    device.click(Page::Conflict);
    device.dom.check(&html_id(&Choice::to_input::<LIST>(1, Side::Remote)));
    device.handler.now_in_ms += 60_000;
    device.submit();
    assert!(!device.dom.open);
    assert_eq!(device.persistence(), (false, false));
    let (_, resolved) = &device.appointments()[&Identifier([1; 16])];
    let mut touched = resolved.clone();
    touched.head.touch(device.handler.now_in_ms);
    assert_eq!(*resolved, touched);
    device.save();
    peer.settle(device);
    synchronize(&mut peer, &mut devices[1]);
    for device in &devices {
        assert_eq!(content(device, 1), ["a", "d"]);
        assert!(device.dom.hidden(&Page::Conflict.to_dom()));
        assert_eq!(device.persistence(), (true, true));
        assert!(store::ids::<object::Conflict<Appointment>>(device.store()).next().is_none());
    }
}

#[test]
fn a_dispute_that_changed_while_it_was_open_is_shown_again_and_adopts_nothing() {
    let (_, [mut device, _]) = disputed_pair();
    device.click(Page::Conflict);
    device.dom.check(&html_id(&Choice::to_input::<LIST>(1, Side::Remote)));
    let (id, mut record) = device.appointments()[&Identifier([1; 16])].clone();
    record.body.title = String::from("c");
    let handles = device.handles.duplicate();
    let mut other = MemoryStore::new(handles.clone()).unwrap();
    other.encode(id, &record);
    other.save().unwrap();
    drop(other);
    device.act(|handler| handler.process_lost());
    device.act(|handler| handler.process_opened(Ok(handles)));
    device.submit();
    assert!(device.dom.open);
    assert_eq!(content(&device, 1), ["c", "d"]);
    assert_eq!(choice(&device, 1), ["タイトル", "c", "a"]);
    assert_eq!(device.dom.submission(), "1=%31&2=%31");
}

#[test]
fn the_next_dispute_replaces_the_rows_of_the_one_before_it() {
    for noted in [1, 2] {
        let (mut peer, mut devices) = pair();
        for (index, device) in devices.iter_mut().enumerate() {
            device.handler.now_in_ms += 1_000 * (index as u64 + 1);
            for number in [1, 2] {
                edit(device, number, Field::Title, ["a", "b"][index]);
            }
            edit(device, noted, Field::Note, ["c", "d"][index]);
            device.save();
            peer.settle(device);
        }
        let device = &mut devices[0];
        synchronize(&mut peer, device);
        assert_eq!(device.dom.text(&Page::Conflict.to_dom()), "競合 2");
        device.click(Page::Conflict);
        let mut submissions = Vec::new();
        while device.dom.open {
            let query = device.dom.submission();
            let rows = (1..=CHOICE_MAX_COUNT)
                .filter(|&n| !device.dom.hidden(&Choice::to_row::<LIST>(n)))
                .count();
            assert_eq!(query.split('&').count(), rows);
            submissions.push(rows);
            device.submit();
        }
        submissions.sort_unstable();
        assert_eq!(submissions, [1, 2]);
    }
}

#[test]
fn an_entry_form_after_a_dispute_has_its_own_controls_again() {
    let (_, [mut device, _]) = disputed_pair();
    open(&mut device, 2);
    let expected = device.dom.submission();
    device.close();
    device.click(Page::Conflict);
    device.close();
    open(&mut device, 2);
    assert_eq!(device.dom.submission(), expected);
    for n in 1..=CHOICE_MAX_COUNT {
        assert!(!device.dom.hidden(&Choice::to_row::<LIST>(n)));
        assert!(device.dom.hidden(&Choice::to_dom::<LIST>(n)));
    }
}

#[test]
fn a_deletion_that_met_an_edit_is_offered_again() {
    for delete in [false, true] {
        let (mut peer, mut devices) = pair();
        open(&mut devices[0], 1);
        devices[0].click(Page::Delete);
        devices[0].send(EventType::Close, Page::Dialog.to_dom(), "");
        edit(&mut devices[1], 1, Field::Title, "b");
        for index in [0, 1, 0] {
            devices[index].save();
            synchronize(&mut peer, &mut devices[index]);
        }
        let device = &mut devices[0];
        assert_eq!(content(device, 1), ["b", "note1"]);
        device.click(Page::Conflict);
        assert_eq!(choice(device, 1), ["削除", "残す", "削除する"]);
        if delete {
            device.dom.check(&html_id(&Choice::to_input::<LIST>(1, Side::Remote)));
        }
        device.submit();
        assert_eq!(device.appointments().contains_key(&Identifier([1; 16])), !delete);
        assert!(device.dom.hidden(&Page::Conflict.to_dom()));
    }
}

#[test]
fn a_pull_waits_for_the_open_form_and_nothing_is_overwritten() {
    let (mut peer, mut devices) = pair();
    let [first, second] = &mut devices;
    edit(second, 1, Field::Note, "far");
    second.save();
    peer.settle(second);
    open(first, 1);
    synchronize(&mut peer, first);
    assert_eq!(content(first, 1), ["title1", "note1"]);
    first.dom.values.insert(html_id(&Field::Title.to_dom::<LIST>()[0]), String::from("near"));
    first.submit();
    first.save();
    peer.settle(first);
    synchronize(&mut peer, first);
    assert_eq!(content(first, 1), ["near", "far"]);
    assert!(first.dom.hidden(&Page::Conflict.to_dom()));
}

#[test]
fn a_login_shows_its_outcome_and_keeps_the_lock_true_to_the_session() {
    let cases = [
        (STATUS_UNAUTHORIZED, Vec::new(), Login::Refused, false),
        (0, Vec::new(), Login::Unreachable, true),
        (500, Vec::new(), Login::Unreachable, true),
        (STATUS_OK, vec![1, 2, 3], Login::Abandoned, false),
    ];
    for (status, body, login, unlocked) in cases {
        let mut device = Device::new(START_IN_MS);
        device.unlock();
        device.fetches();
        device.respond(LOGIN_REQUEST, status, body);
        let unlock = html_id(&Page::Unlock.to_dom());
        assert_eq!(device.dom.flag(&unlock, "checked"), unlocked, "{status}");
        assert_eq!(device.dom.flag(&unlock, "checked"), device.handler.keyring.is_unlocked());
        let shown = |message| device.dom.texts.values().any(|text| text == message);
        assert!(login.display(Language::Ja).is_none_or(shown), "{status}");
    }
}

#[test]
fn an_unreachable_server_is_asked_again_and_then_synchronized() {
    let mut peer = Peer::new();
    let mut device = Device::new(START_IN_MS);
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

#[test]
fn a_login_after_a_logout_does_not_wait_for_the_answer_the_logout_abandoned() {
    let (mut peer, [mut device, _]) = pair();
    device.act(|handler| handler.process_visibility(VisibilityState::Visible));
    let abandoned = device.fetches().pop().unwrap();
    device.send(EventType::Change, Page::Unlock.to_dom(), "");
    assert_eq!(device.persistence(), (true, false));
    device.sent.clear();
    device.unlock();
    peer.settle(&mut device);
    assert_eq!(device.persistence(), (true, true));
    device.respond(abandoned.0, STATUS_UNAUTHORIZED, Vec::new());
    assert!(device.fetches().is_empty());
    assert_eq!(device.persistence(), (true, true));
}

fn strange() -> (Peer, Device) {
    let (_, [mut device, _]) = pair();
    device.send(EventType::Change, Page::Unlock.to_dom(), "");
    device.sent.clear();
    let mut peer = Peer { user: STRANGER, ..Peer::new() };
    device.unlock();
    peer.settle(&mut device);
    (peer, device)
}

#[test]
fn another_account_is_asked_about_before_anything_is_sent() {
    let (peer, device) = strange();
    assert!(device.dom.open);
    let shown =
        [Page::Heading, Page::Message].map(|page| String::from(device.dom.text(&page.to_dom())));
    assert_eq!(shown, object::explain_stranger(Language::Ja));
    assert!(peer.collection.pull(0, PULL_SIZE_MAX).0.is_empty());
}

#[test]
fn moving_a_store_to_another_account_sends_every_record() {
    let (mut peer, mut device) = strange();
    let records = device.records();
    device.submit();
    peer.settle(&mut device);
    assert_eq!(device.persistence(), (true, true));
    assert_eq!(device.records(), records);
    assert_eq!(peer.collection.pull(0, PULL_SIZE_MAX).0.len(), records.len());
}

#[test]
fn declining_another_account_logs_out_and_keeps_every_record() {
    let (peer, mut device) = strange();
    let records = device.records();
    device.close();
    assert!(!device.handler.keyring.is_unlocked());
    assert!(!device.dom.flag(&html_id(&Page::Unlock.to_dom()), "checked"));
    assert_eq!(device.records(), records);
    assert!(peer.collection.pull(0, PULL_SIZE_MAX).0.is_empty());
}

#[test]
fn another_account_waits_for_the_open_form() {
    let (_, [mut device, _]) = pair();
    device.send(EventType::Change, Page::Unlock.to_dom(), "");
    device.sent.clear();
    let mut peer = Peer { user: STRANGER, ..Peer::new() };
    device.unlock();
    open(&mut device, 1);
    peer.settle(&mut device);
    assert!(matches!(device.handler.dialog, Some(object::Dialog::Entry(_))));
    device.close();
    peer.settle(&mut device);
    assert!(matches!(device.handler.dialog, Some(object::Dialog::Stranger)));
    assert!(device.dom.open);
}

#[test]
fn the_entry_form_names_its_rows_in_the_chosen_language() {
    let (_, [mut device, _]) = pair();
    device.click(Page::LanguageOption(Language::En(En::Gb)));
    open(&mut device, 1);
    assert_eq!(device.dom.text(&Choice::to_name::<LIST>(1)), "Title");
}
