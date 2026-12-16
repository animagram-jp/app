use alloc::{
    collections::{BTreeMap, VecDeque},
    string::String,
    vec,
    vec::Vec,
};
use core::{
    cmp::{Eq, PartialEq},
    fmt::Debug,
    mem,
    option::Option::{self, None, Some},
    primitive::{u8, u16, u32, u64, usize},
};

use crate::{
    Input, Output,
    event::{ConnectionEvent, Response, STATUS_NO_CONTENT, STATUS_OK, STATUS_UNAUTHORIZED},
    host::{Command, ConnectionState, Method, Role, SdpType},
    server::meet::{Kind, PAYLOAD_MAX},
};

pub const POLL_PATH: &str = "/api/v1/meet/poll";
pub const SIGNAL_PATH: &str = "/api/v1/meet/signal";
pub const POLL_INTERVAL_IN_MS: u32 = 2_000;
pub const OPENING_LIMIT_IN_MS: u64 = 30_000;
pub const REQUEST_FIRST: u32 = 1 << 30;
pub const REQUEST_COUNT: u32 = 1 << 16;
pub const POLL_TIMER: u32 = REQUEST_FIRST;
pub const CANDIDATE_MAX: usize = 32;
pub const STRAY_MAX: usize = 64;
pub const DATA_SIZE_MAX: usize = PAYLOAD_MAX;
pub const MESSAGE_SIZE_MAX: usize = 1 << 18;
pub const POLL_LIMIT_IN_MS: u64 = 30_000;
const FRAME_MORE: u8 = 0;
const FRAME_FINAL: u8 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub media_line: u16,
    pub media_id:   String,
    pub candidate:  String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Payload {
    Description(String),
    Candidate(Candidate),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signal {
    pub from:            u64,
    pub kind:            Kind,
    pub from_connection: u32,
    pub to_connection:   u32,
    pub payload:         Payload,
}

impl Signal {
    fn parse(from: u64, kind: Kind, mut bytes: &[u8]) -> Option<Self> {
        let from_connection = u32::decode(&mut bytes)?;
        let to_connection = u32::decode(&mut bytes)?;
        let payload = match kind {
            Kind::Offer | Kind::Answer => {
                Payload::Description(String::from(core::str::from_utf8(bytes).ok()?))
            }
            Kind::Candidate => {
                let media_line = u16::decode(&mut bytes)?;
                let media_id = String::decode(&mut bytes)?;
                let candidate = String::decode(&mut bytes)?;
                bytes.is_empty().then_some(Payload::Candidate(Candidate {
                    media_line,
                    media_id,
                    candidate,
                }))?
            }
            Kind::Other => return None,
        };
        Some(Self { from, kind, from_connection, to_connection, payload })
    }
}

/// ```
/// # use app::{Output, meet::{Outgoing, Payload, Signal, decode_polled}, server::meet::{self, Kind}};
/// let description = Payload::Description("v=0".into());
/// let body = |kind, from_connection, to_connection| {
///     let outgoing = Outgoing { target: 9, kind, from_connection, to_connection, payload: &description };
///     outgoing.to_bytes()[9 + 2..].to_vec()
/// };
/// let posted = [
///     meet::Signal { from: 7, kind: Kind::Offer, payload: body(Kind::Offer, 3, 0), at: 0 },
///     meet::Signal { from: 7, kind: Kind::Other, payload: Vec::new(), at: 0 },
///     meet::Signal { from: 7, kind: Kind::Candidate, payload: vec![0; 7], at: 0 },
///     meet::Signal { from: 8, kind: Kind::Answer, payload: body(Kind::Answer, 5, 3), at: 0 },
/// ];
/// let signal = |from, kind, from_connection, to_connection| Signal {
///     from,
///     kind,
///     from_connection,
///     to_connection,
///     payload: description.clone(),
/// };
/// assert_eq!(
///     decode_polled(&meet::encode(&posted)),
///     [signal(7, Kind::Offer, 3, 0), signal(8, Kind::Answer, 5, 3)]
/// );
/// assert!(decode_polled(&[]).is_empty());
/// ```
pub fn decode_polled(body: &[u8]) -> Vec<Signal> {
    let mut rest = body;
    let Some(count) = u16::decode(&mut rest) else { return Vec::new() };
    let mut signals = Vec::new();
    for _ in 0..count {
        let (Some(from), Some(kind), Some(bytes)) =
            (u64::decode(&mut rest), u8::decode(&mut rest), <&[u8]>::decode(&mut rest))
        else {
            break;
        };
        signals.extend(Signal::parse(from, Kind::from(kind), bytes));
    }
    signals
}

pub struct Outgoing<'a> {
    pub target:          u64,
    pub kind:            Kind,
    pub from_connection: u32,
    pub to_connection:   u32,
    pub payload:         &'a Payload,
}

impl Output for Outgoing<'_> {
    fn encode(&self, output: &mut Vec<u8>) {
        self.target.encode(output);
        self.kind.encode(output);
        let mut bytes = Vec::new();
        self.from_connection.encode(&mut bytes);
        self.to_connection.encode(&mut bytes);
        match self.payload {
            Payload::Description(sdp) => bytes.extend_from_slice(sdp.as_bytes()),
            Payload::Candidate(candidate) => {
                candidate.media_line.encode(&mut bytes);
                str::encode(&candidate.media_id, &mut bytes);
                str::encode(&candidate.candidate, &mut bytes);
            }
        }
        <[u8]>::encode(&bytes, output);
    }
}

/// ```
/// # use app::meet::{DATA_SIZE_MAX, Assembly, split};
/// for length in [0, 1, DATA_SIZE_MAX - 2, DATA_SIZE_MAX - 1, DATA_SIZE_MAX, 3 * DATA_SIZE_MAX + 7] {
///     let message: Vec<u8> = (0..length).map(|index| (index % 251) as u8).collect();
///     let frames = split(&message);
///     assert_eq!(frames.len(), length.div_ceil(DATA_SIZE_MAX - 1).max(1));
///     assert!(frames.iter().all(|frame| frame.len() <= DATA_SIZE_MAX));
///     let mut assembly = Assembly::new();
///     let (last, head) = frames.split_last().unwrap();
///     for frame in head {
///         assert_eq!(assembly.push(frame), Ok(None));
///     }
///     assert_eq!(assembly.push(last), Ok(Some(message)));
/// }
/// assert!(Assembly::new().push(&[]).is_err());
/// assert!(Assembly::new().push(&[2, 0]).is_err());
/// ```
pub fn split(message: &[u8]) -> Vec<Vec<u8>> {
    let size = DATA_SIZE_MAX - 1;
    let count = message.len().div_ceil(size).max(1);
    (0..count)
        .map(|index| {
            let chunk = &message[index * size..message.len().min((index + 1) * size)];
            let mut frame = Vec::with_capacity(1 + chunk.len());
            frame.push(if index + 1 == count { FRAME_FINAL } else { FRAME_MORE });
            frame.extend_from_slice(chunk);
            frame
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum AssemblyError {
    Empty,
    Flag(u8),
    Oversized(usize),
}

pub struct Assembly(Vec<u8>);

impl Assembly {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn push(&mut self, frame: &[u8]) -> Result<Option<Vec<u8>>, AssemblyError> {
        let (flag, chunk) = frame.split_first().ok_or(AssemblyError::Empty)?;
        if !matches!(*flag, FRAME_MORE | FRAME_FINAL) {
            return Err(AssemblyError::Flag(*flag));
        }
        if self.0.len() + chunk.len() > MESSAGE_SIZE_MAX {
            return Err(AssemblyError::Oversized(self.0.len() + chunk.len()));
        }
        self.0.extend_from_slice(chunk);
        Ok((*flag == FRAME_FINAL).then(|| mem::take(&mut self.0)))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Opening,
    Described,
    Connected,
}

struct Peer {
    connection: u32,
    remote:     u32,
    role:       Role,
    phase:      Phase,
    held:       Vec<(u32, Candidate)>,
    assembly:   Assembly,
    opened_at:  u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SendError {
    Closed(u64),
    Oversized(usize),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Notice {
    Opened(u64),
    Closed(u64),
    Data(u64, Vec<u8>),
    Unauthorized,
}

pub struct Meet {
    own:             u64,
    peers:           BTreeMap<u64, Peer>,
    strays:          VecDeque<(u64, u32, Candidate)>,
    signals:         BTreeMap<u32, (u64, u32, Kind)>,
    next_request:    u32,
    next_connection: u32,
    poll_request:    Option<u32>,
    polled_at:       u64,
}

impl Meet {
    pub const fn new(own: u64, now_in_ms: u64) -> Self {
        Self {
            own,
            peers: BTreeMap::new(),
            strays: VecDeque::new(),
            signals: BTreeMap::new(),
            next_request: 0,
            next_connection: (now_in_ms.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) as u32,
            poll_request: None,
            polled_at: now_in_ms,
        }
    }

    pub fn start(&mut self, now_in_ms: u64) -> Vec<Command> {
        vec![self.poll(now_in_ms), Self::arm()]
    }

    pub fn phase(&self, peer: u64) -> Option<Phase> {
        self.peers.get(&peer).map(|entry| entry.phase)
    }

    pub fn connections(&self) -> impl Iterator<Item = (u64, u32)> {
        self.peers.iter().map(|(peer, entry)| (*peer, entry.connection))
    }

    pub fn connect(&mut self, peer: u64, now_in_ms: u64) -> Vec<Command> {
        if peer == self.own {
            return Vec::new();
        }
        let mut commands = self.drop_peer(peer);
        commands.push(self.open(peer, Role::Offerer, 0, now_in_ms));
        commands
    }

    pub fn close(&mut self, peer: u64) -> Vec<Command> {
        self.drop_peer(peer)
    }

    pub fn send(&self, peer: u64, message: &[u8]) -> Result<Vec<Command>, SendError> {
        if message.len() > MESSAGE_SIZE_MAX {
            return Err(SendError::Oversized(message.len()));
        }
        match self.peers.get(&peer) {
            Some(entry) if entry.phase == Phase::Connected => Ok(split(message)
                .into_iter()
                .map(|data| Command::SendData { connection: entry.connection, data })
                .collect()),
            _ => Err(SendError::Closed(peer)),
        }
    }

    pub fn process_timeout(
        &mut self,
        request: u32,
        now_in_ms: u64,
    ) -> Option<(Vec<Notice>, Vec<Command>)> {
        if request != POLL_TIMER {
            return None;
        }
        let mut notices = Vec::new();
        let mut commands = Vec::new();
        let expired: Vec<u64> = self
            .peers
            .iter()
            .filter(|(_, entry)| {
                entry.phase != Phase::Connected
                    && now_in_ms.saturating_sub(entry.opened_at) >= OPENING_LIMIT_IN_MS
            })
            .map(|(peer, _)| *peer)
            .collect();
        for peer in expired {
            commands.extend(self.drop_peer(peer));
            notices.push(Notice::Closed(peer));
        }
        if self.poll_request.is_none()
            || now_in_ms.saturating_sub(self.polled_at) >= POLL_LIMIT_IN_MS
        {
            commands.push(self.poll(now_in_ms));
        }
        commands.push(Self::arm());
        Some((notices, commands))
    }

    pub fn process_response(
        &mut self,
        response: &Response,
        now_in_ms: u64,
    ) -> Option<(Vec<Notice>, Vec<Command>)> {
        if !(REQUEST_FIRST..REQUEST_FIRST + REQUEST_COUNT).contains(&response.request) {
            return None;
        }
        let mut notices = Vec::new();
        let mut commands = Vec::new();
        if response.status == STATUS_UNAUTHORIZED {
            notices.push(Notice::Unauthorized);
        }
        if self.poll_request == Some(response.request) {
            self.poll_request = None;
            if response.status == STATUS_OK {
                for signal in decode_polled(&response.body) {
                    self.process_signal(signal, now_in_ms, &mut notices, &mut commands);
                }
            }
        } else if let Some((peer, connection, kind)) = self.signals.remove(&response.request)
            && response.status != STATUS_NO_CONTENT
            && kind != Kind::Candidate
            && self.peers.get(&peer).is_some_and(|entry| {
                entry.connection == connection && entry.phase != Phase::Connected
            })
        {
            commands.extend(self.drop_peer(peer));
            notices.push(Notice::Closed(peer));
        }
        Some((notices, commands))
    }

    pub fn process_connection(&mut self, event: ConnectionEvent) -> (Vec<Notice>, Vec<Command>) {
        let connection = match event {
            ConnectionEvent::Description { connection, .. }
            | ConnectionEvent::Candidate { connection, .. }
            | ConnectionEvent::Data { connection, .. }
            | ConnectionEvent::State { connection, .. } => connection,
        };
        let Some((peer, role, remote)) = self
            .peers
            .iter()
            .find(|(_, entry)| entry.connection == connection)
            .map(|(peer, entry)| (*peer, entry.role, entry.remote))
        else {
            return (Vec::new(), Vec::new());
        };
        let mut notices = Vec::new();
        let mut commands = Vec::new();
        match event {
            ConnectionEvent::Description { kind, sdp, .. } => {
                let expected = match role {
                    Role::Offerer => (SdpType::Offer, Kind::Offer),
                    _ => (SdpType::Answer, Kind::Answer),
                };
                if kind == expected.0 {
                    let payload = Payload::Description(sdp);
                    commands.push(self.signal(peer, connection, remote, expected.1, &payload));
                }
            }
            ConnectionEvent::Candidate { media_line, media_id, candidate, .. } => {
                let payload = Payload::Candidate(Candidate { media_line, media_id, candidate });
                commands.push(self.signal(peer, connection, remote, Kind::Candidate, &payload));
            }
            ConnectionEvent::Data { data, .. } => {
                let pushed = self.peers.get_mut(&peer).map(|entry| entry.assembly.push(&data));
                match pushed {
                    Some(Ok(Some(message))) => notices.push(Notice::Data(peer, message)),
                    Some(Ok(None)) | None => {}
                    Some(Err(_)) => {
                        commands.extend(self.drop_peer(peer));
                        notices.push(Notice::Closed(peer));
                    }
                }
            }
            ConnectionEvent::State { state, .. } => match state {
                ConnectionState::Open => {
                    if let Some(entry) = self.peers.get_mut(&peer)
                        && entry.phase != Phase::Connected
                    {
                        entry.phase = Phase::Connected;
                        notices.push(Notice::Opened(peer));
                    }
                }
                ConnectionState::Closed | ConnectionState::Failed => {
                    commands.extend(self.drop_peer(peer));
                    notices.push(Notice::Closed(peer));
                }
                ConnectionState::Connecting | ConnectionState::Other => {}
            },
        }
        (notices, commands)
    }

    fn process_signal(
        &mut self,
        signal: Signal,
        now_in_ms: u64,
        notices: &mut Vec<Notice>,
        commands: &mut Vec<Command>,
    ) {
        let Signal { from, kind, from_connection, to_connection, payload } = signal;
        if from == self.own || from_connection == 0 {
            return;
        }
        match (kind, payload) {
            (Kind::Offer, Payload::Description(sdp)) => {
                if let Some(entry) = self.peers.get(&from) {
                    if entry.remote == from_connection
                        || entry.role == Role::Offerer
                            && entry.phase != Phase::Connected
                            && self.own < from
                    {
                        return;
                    }
                    if entry.phase == Phase::Connected {
                        notices.push(Notice::Closed(from));
                    }
                }
                commands.extend(self.drop_peer(from));
                commands.push(self.open(from, Role::Answerer, from_connection, now_in_ms));
                let connection = self.next_connection;
                commands.push(Command::SetRemoteDescription {
                    connection,
                    kind: SdpType::Offer,
                    sdp,
                });
                let (matched, rest): (Vec<_>, Vec<_>) =
                    mem::take(&mut self.strays).into_iter().partition(|stray| stray.0 == from);
                self.strays = rest.into();
                commands.extend(
                    matched
                        .into_iter()
                        .filter(|stray| stray.1 == from_connection)
                        .map(|stray| add(connection, stray.2)),
                );
            }
            (Kind::Answer, Payload::Description(sdp)) => {
                if let Some(entry) = self.peers.get_mut(&from)
                    && entry.role == Role::Offerer
                    && entry.phase == Phase::Opening
                    && entry.connection == to_connection
                {
                    entry.phase = Phase::Described;
                    entry.remote = from_connection;
                    let connection = entry.connection;
                    commands.push(Command::SetRemoteDescription {
                        connection,
                        kind: SdpType::Answer,
                        sdp,
                    });
                    commands.extend(
                        mem::take(&mut entry.held)
                            .into_iter()
                            .filter(|held| held.0 == from_connection)
                            .map(|held| add(connection, held.1)),
                    );
                }
            }
            (Kind::Candidate, Payload::Candidate(candidate)) => match self.peers.get_mut(&from) {
                Some(entry) if entry.remote == from_connection => {
                    commands.push(add(entry.connection, candidate));
                }
                Some(entry)
                    if entry.phase == Phase::Opening && entry.connection == to_connection =>
                {
                    if entry.held.len() < CANDIDATE_MAX {
                        entry.held.push((from_connection, candidate));
                    }
                }
                _ => {
                    if self.strays.len() == STRAY_MAX {
                        self.strays.pop_front();
                    }
                    self.strays.push_back((from, from_connection, candidate));
                }
            },
            _ => {}
        }
    }

    fn open(&mut self, peer: u64, role: Role, remote: u32, now_in_ms: u64) -> Command {
        self.next_connection = self.next_connection.wrapping_add(1).max(1);
        let connection = self.next_connection;
        self.peers.insert(
            peer,
            Peer {
                connection,
                remote,
                role,
                phase: if remote == 0 { Phase::Opening } else { Phase::Described },
                held: Vec::new(),
                assembly: Assembly::new(),
                opened_at: now_in_ms,
            },
        );
        Command::OpenConnection { connection, role }
    }

    fn drop_peer(&mut self, peer: u64) -> Vec<Command> {
        match self.peers.remove(&peer) {
            Some(entry) => vec![Command::CloseConnection { connection: entry.connection }],
            None => Vec::new(),
        }
    }

    fn signal(
        &mut self,
        target: u64,
        connection: u32,
        remote: u32,
        kind: Kind,
        payload: &Payload,
    ) -> Command {
        let request = self.issue();
        self.signals.insert(request, (target, connection, kind));
        Command::Fetch {
            request,
            method: Method::Post,
            path: String::from(SIGNAL_PATH),
            body: Outgoing {
                target,
                kind,
                from_connection: connection,
                to_connection: remote,
                payload,
            }
            .to_bytes(),
        }
    }

    fn poll(&mut self, now_in_ms: u64) -> Command {
        let request = self.issue();
        self.poll_request = Some(request);
        self.polled_at = now_in_ms;
        Command::Fetch {
            request,
            method: Method::Post,
            path: String::from(POLL_PATH),
            body: Vec::new(),
        }
    }

    const fn arm() -> Command {
        Command::SetTimeout { request: POLL_TIMER, delay_in_ms: POLL_INTERVAL_IN_MS }
    }

    fn issue(&mut self) -> u32 {
        loop {
            self.next_request = self.next_request % (REQUEST_COUNT - 1) + 1;
            let request = REQUEST_FIRST + self.next_request;
            if self.poll_request != Some(request) && !self.signals.contains_key(&request) {
                return request;
            }
        }
    }
}

fn add(connection: u32, candidate: Candidate) -> Command {
    Command::AddCandidate {
        connection,
        media_line: candidate.media_line,
        media_id: candidate.media_id,
        candidate: candidate.candidate,
    }
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
mod tests {
    use alloc::{collections::BTreeSet, format};
    use core::num::{NonZeroU16, NonZeroU64};

    use super::*;
    use crate::{
        Rng,
        event::STATUS_CONFLICT,
        server::meet::{self as board, Board, MeetError},
    };

    const LIFETIME_SECONDS: NonZeroU64 = NonZeroU64::new(60).unwrap();
    const QUEUE_MAX: NonZeroU16 = NonZeroU16::new(32).unwrap();
    const STATUS_BAD_REQUEST: u16 = 400;
    const CHAOS_IN_MS: u64 = 120_000;
    const QUIET_IN_MS: u64 = 240_000;

    enum Incoming {
        Connection(ConnectionEvent),
        Response(Response),
        Timeout(u32),
    }

    enum Step {
        Host { device: usize, epoch: u32, incoming: Incoming },
        Arrive { device: usize, epoch: u32, request: u32, path: String, body: Vec<u8> },
        Connect { device: usize, epoch: u32, peer: usize },
        Reload { device: usize },
        Break { device: usize },
    }

    struct Fake {
        serial:     u64,
        role:       Role,
        remote:     Option<u64>,
        candidates: bool,
        open:       bool,
    }

    struct Device {
        id:       u64,
        epoch:    u32,
        meet:     Meet,
        fakes:    BTreeMap<u32, Fake>,
        used:     BTreeSet<u32>,
        ready_at: u64,
        received: Vec<(u64, Vec<u8>)>,
    }

    struct World {
        rng:     Rng,
        now:     u64,
        order:   u64,
        serial:  u64,
        chaos:   bool,
        steps:   BTreeMap<(u64, u64), Step>,
        devices: Vec<Device>,
        serials: BTreeMap<u64, (usize, u32)>,
        board:   Board,
        opened:  usize,
        closed:  usize,
    }

    impl World {
        fn new(seed: u64, count: usize) -> Self {
            let mut world = Self {
                rng:     Rng::new(seed),
                now:     0,
                order:   0,
                serial:  0,
                chaos:   true,
                steps:   BTreeMap::new(),
                devices: Vec::new(),
                serials: BTreeMap::new(),
                board:   Board::new(),
                opened:  0,
                closed:  0,
            };
            for device in 0..count {
                let id = 100 + device as u64;
                world.devices.push(Device {
                    id,
                    epoch: 0,
                    meet: Meet::new(id, 0),
                    fakes: BTreeMap::new(),
                    used: BTreeSet::new(),
                    ready_at: 0,
                    received: Vec::new(),
                });
                world.boot(device);
            }
            for _ in 0..world.rng.below(6) {
                let device = world.rng.below(count);
                let at = world.rng.below(CHAOS_IN_MS as usize) as u64;
                world.schedule(at, Step::Reload { device });
            }
            for _ in 0..world.rng.below(6) {
                let device = world.rng.below(count);
                let at = world.rng.below(CHAOS_IN_MS as usize) as u64;
                world.schedule(at, Step::Break { device });
            }
            world
        }

        fn schedule(&mut self, at: u64, step: Step) {
            self.order += 1;
            self.steps.insert((at, self.order), step);
        }

        fn delay(&mut self, calm: usize, wild: usize) -> u64 {
            let bound = if self.chaos && self.rng.chance(20) { wild } else { calm };
            1 + self.rng.below(bound) as u64
        }

        fn index(&self, id: u64) -> usize {
            self.devices.iter().position(|device| device.id == id).unwrap()
        }

        fn boot(&mut self, device: usize) {
            let commands = self.devices[device].meet.start(self.now);
            self.execute(device, commands);
            let epoch = self.devices[device].epoch;
            for peer in 0..self.devices.len() {
                if peer != device {
                    let at = self.now + self.rng.below(3_000) as u64;
                    self.schedule(at, Step::Connect { device, epoch, peer });
                }
            }
        }

        fn emit(&mut self, device: usize, event: ConnectionEvent) {
            let at = (self.now + self.delay(20, 400)).max(self.devices[device].ready_at);
            self.devices[device].ready_at = at;
            let epoch = self.devices[device].epoch;
            self.schedule(at, Step::Host { device, epoch, incoming: Incoming::Connection(event) });
        }

        fn describe(&mut self, device: usize, connection: u32, kind: SdpType, sdp: String) {
            let serial = self.devices[device].fakes[&connection].serial;
            self.emit(device, ConnectionEvent::Description { connection, kind, sdp });
            for media_line in 0..1 + self.rng.below(3) as u16 {
                self.emit(
                    device,
                    ConnectionEvent::Candidate {
                        connection,
                        media_line,
                        media_id: String::from("0"),
                        candidate: format!("{serial}"),
                    },
                );
            }
        }

        fn remote_of(&self, device: usize, connection: u32) -> Option<(usize, u32)> {
            let fake = self.devices[device].fakes.get(&connection)?;
            let (remote_device, remote_connection) = *self.serials.get(&fake.remote?)?;
            let remote = self.devices[remote_device].fakes.get(&remote_connection)?;
            (remote.serial == fake.remote? && remote.remote == Some(fake.serial))
                .then_some((remote_device, remote_connection))
        }

        fn link(&mut self, device: usize, connection: u32) {
            let Some((remote_device, remote_connection)) = self.remote_of(device, connection)
            else {
                return;
            };
            let ends = [(device, connection), (remote_device, remote_connection)];
            if ends.iter().any(|(device, connection)| {
                let fake = &self.devices[*device].fakes[connection];
                !fake.candidates || fake.open
            }) {
                return;
            }
            if self.chaos && self.rng.chance(10) {
                let (device, connection) = ends[self.rng.below(2)];
                self.devices[device].fakes.remove(&connection);
                self.emit(
                    device,
                    ConnectionEvent::State { connection, state: ConnectionState::Failed },
                );
                return;
            }
            for (device, connection) in ends {
                self.devices[device].fakes.get_mut(&connection).unwrap().open = true;
                self.emit(
                    device,
                    ConnectionEvent::State { connection, state: ConnectionState::Connecting },
                );
                self.emit(
                    device,
                    ConnectionEvent::State { connection, state: ConnectionState::Open },
                );
            }
        }

        fn sever(&mut self, device: usize, connection: u32) {
            let remote = self.remote_of(device, connection);
            let Some(fake) = self.devices[device].fakes.remove(&connection) else { return };
            if let Some((remote_device, remote_connection)) = remote
                && fake.open
            {
                self.devices[remote_device].fakes.remove(&remote_connection);
                self.emit(
                    remote_device,
                    ConnectionEvent::State {
                        connection: remote_connection,
                        state:      ConnectionState::Closed,
                    },
                );
            }
        }

        fn execute(&mut self, device: usize, commands: Vec<Command>) {
            for command in commands {
                match command {
                    Command::Fetch { request, method, path, body } => {
                        assert_eq!(method, Method::Post);
                        let at = self.now + self.delay(200, 4_000);
                        let epoch = self.devices[device].epoch;
                        self.schedule(at, Step::Arrive { device, epoch, request, path, body });
                    }
                    Command::SetTimeout { request, delay_in_ms } => {
                        let at = self.now + u64::from(delay_in_ms) + self.delay(5, 3_000);
                        let epoch = self.devices[device].epoch;
                        let incoming = Incoming::Timeout(request);
                        self.schedule(at, Step::Host { device, epoch, incoming });
                    }
                    Command::OpenConnection { connection, role } => {
                        assert_ne!(connection, 0);
                        assert!(self.devices[device].used.insert(connection), "reused connection");
                        self.serial += 1;
                        let serial = self.serial;
                        self.serials.insert(serial, (device, connection));
                        self.devices[device].fakes.insert(
                            connection,
                            Fake { serial, role, remote: None, candidates: false, open: false },
                        );
                        match role {
                            Role::Offerer => {
                                let sdp = format!("{serial}:0");
                                self.describe(device, connection, SdpType::Offer, sdp);
                            }
                            Role::Answerer => {}
                            Role::Other => panic!("role"),
                        }
                    }
                    Command::SetRemoteDescription { connection, kind, sdp } => {
                        assert!(self.devices[device].used.contains(&connection));
                        let (from, to) = sdp.split_once(':').unwrap();
                        let (from, to): (u64, u64) = (from.parse().unwrap(), to.parse().unwrap());
                        let Some(fake) = self.devices[device].fakes.get_mut(&connection) else {
                            continue;
                        };
                        assert_eq!(fake.remote, None, "second remote description");
                        fake.remote = Some(from);
                        let serial = fake.serial;
                        match (fake.role, kind) {
                            (Role::Answerer, SdpType::Offer) => {
                                assert_eq!(to, 0);
                                let sdp = format!("{serial}:{from}");
                                self.describe(device, connection, SdpType::Answer, sdp);
                            }
                            (Role::Offerer, SdpType::Answer) => {
                                assert_eq!(to, serial, "answer to another offer");
                            }
                            (role, kind) => panic!("{kind:?} to {role:?}"),
                        }
                        self.link(device, connection);
                    }
                    Command::AddCandidate { connection, candidate, .. } => {
                        assert!(self.devices[device].used.contains(&connection));
                        let Some(fake) = self.devices[device].fakes.get_mut(&connection) else {
                            continue;
                        };
                        assert_eq!(
                            fake.remote,
                            Some(candidate.parse().unwrap()),
                            "candidate before or outside the remote description"
                        );
                        fake.candidates = true;
                        self.link(device, connection);
                    }
                    Command::SendData { connection, data } => {
                        assert!(self.devices[device].used.contains(&connection));
                        assert!(data.len() <= DATA_SIZE_MAX);
                        let open = self.devices[device]
                            .fakes
                            .get(&connection)
                            .is_some_and(|fake| fake.open);
                        if let Some((remote_device, remote_connection)) =
                            self.remote_of(device, connection)
                            && open
                        {
                            self.emit(
                                remote_device,
                                ConnectionEvent::Data { connection: remote_connection, data },
                            );
                        }
                    }
                    Command::CloseConnection { connection } => {
                        assert!(self.devices[device].used.contains(&connection));
                        self.sever(device, connection);
                    }
                    _ => panic!("command"),
                }
            }
        }

        fn serve(&mut self, device: usize, path: &str, mut body: &[u8]) -> (u16, Vec<u8>) {
            let id = self.devices[device].id;
            let now = self.now / 1_000;
            if path == POLL_PATH {
                assert!(body.is_empty());
                return (STATUS_OK, board::encode(&self.board.poll(now, id, LIFETIME_SECONDS)));
            }
            assert_eq!(path, SIGNAL_PATH);
            let target = u64::decode(&mut body).unwrap();
            let kind = Kind::from(u8::decode(&mut body).unwrap());
            let payload = <&[u8]>::decode(&mut body).unwrap().to_vec();
            assert!(body.is_empty());
            assert_ne!(kind, Kind::Other);
            let posted =
                self.board.post(now, id, target, kind, payload, LIFETIME_SECONDS, QUEUE_MAX);
            let status = match posted {
                Ok(()) => STATUS_NO_CONTENT,
                Err(MeetError::Full(_)) => STATUS_CONFLICT,
                Err(_) => STATUS_BAD_REQUEST,
            };
            assert_ne!(status, STATUS_BAD_REQUEST);
            (status, Vec::new())
        }

        fn process(&mut self, device: usize, incoming: Incoming) {
            let now = self.now;
            let meet = &mut self.devices[device].meet;
            let (notices, commands) = match incoming {
                Incoming::Connection(event) => meet.process_connection(event),
                Incoming::Response(response) => meet.process_response(&response, now).unwrap(),
                Incoming::Timeout(request) => meet.process_timeout(request, now).unwrap(),
            };
            let epoch = self.devices[device].epoch;
            for notice in notices {
                match notice {
                    Notice::Opened(_) => self.opened += 1,
                    Notice::Closed(peer) => {
                        self.closed += 1;
                        let peer = self.index(peer);
                        let at = now + 500 + self.rng.below(5_000) as u64;
                        self.schedule(at, Step::Connect { device, epoch, peer });
                    }
                    Notice::Data(peer, message) => {
                        self.devices[device].received.push((peer, message));
                    }
                    Notice::Unauthorized => panic!("unauthorized"),
                }
            }
            self.execute(device, commands);
        }

        fn step(&mut self, step: Step) {
            match step {
                Step::Host { device, epoch, incoming } => {
                    if self.devices[device].epoch == epoch {
                        self.process(device, incoming);
                    }
                }
                Step::Arrive { device, epoch, request, path, body } => {
                    let lost = if self.chaos { self.rng.below(10) } else { 9 };
                    let (status, body) =
                        if lost == 0 { (0, Vec::new()) } else { self.serve(device, &path, &body) };
                    let response = match lost {
                        0 | 1 => Response { request, status: 0, body: Vec::new() },
                        _ => Response { request, status, body },
                    };
                    let at = self.now + self.delay(200, 4_000);
                    let incoming = Incoming::Response(response);
                    self.schedule(at, Step::Host { device, epoch, incoming });
                }
                Step::Connect { device, epoch, peer } => {
                    let id = self.devices[peer].id;
                    if self.devices[device].epoch == epoch
                        && self.devices[device].meet.phase(id).is_none()
                    {
                        let commands = self.devices[device].meet.connect(id, self.now);
                        self.execute(device, commands);
                    }
                }
                Step::Reload { device } => {
                    let connections: Vec<u32> =
                        self.devices[device].fakes.keys().copied().collect();
                    for connection in connections {
                        self.sever(device, connection);
                    }
                    let entry = &mut self.devices[device];
                    entry.epoch += 1;
                    entry.used.clear();
                    entry.ready_at = 0;
                    entry.meet = Meet::new(entry.id, self.now);
                    self.boot(device);
                }
                Step::Break { device } => {
                    let open: Vec<u32> = self.devices[device]
                        .fakes
                        .iter()
                        .filter(|(_, fake)| fake.open)
                        .map(|(connection, _)| *connection)
                        .collect();
                    if !open.is_empty() {
                        let connection = open[self.rng.below(open.len())];
                        self.sever(device, connection);
                        self.emit(
                            device,
                            ConnectionEvent::State { connection, state: ConnectionState::Failed },
                        );
                    }
                }
            }
        }

        fn run_until(&mut self, end: u64) {
            while let Some(entry) = self.steps.first_entry() {
                if entry.key().0 > end {
                    break;
                }
                let ((at, _), step) = entry.remove_entry();
                self.now = at;
                self.step(step);
            }
            self.now = end;
        }

        fn assert_meshed(&self, seed: u64) {
            for (device, entry) in self.devices.iter().enumerate() {
                let held: BTreeSet<u32> =
                    entry.meet.connections().map(|(_, connection)| connection).collect();
                let live: BTreeSet<u32> = entry.fakes.keys().copied().collect();
                assert_eq!(held, live, "seed {seed} device {device}");
                for (peer, other) in self.devices.iter().enumerate() {
                    if peer == device {
                        continue;
                    }
                    assert_eq!(
                        entry.meet.phase(other.id),
                        Some(Phase::Connected),
                        "seed {seed} device {device} peer {peer}"
                    );
                    let (_, connection) =
                        entry.meet.connections().find(|(id, _)| *id == other.id).unwrap();
                    let remote = self.remote_of(device, connection);
                    assert_eq!(remote.map(|(remote, _)| remote), Some(peer), "seed {seed}");
                    assert!(entry.fakes[&connection].open, "seed {seed}");
                }
            }
        }
    }

    #[test]
    fn devices_mesh_after_losses_reloads_and_glare() {
        let mut opened = 0;
        let mut closed = 0;
        for seed in 0..300 {
            let count = 2 + (seed % 3) as usize;
            let mut world = World::new(seed, count);
            world.run_until(CHAOS_IN_MS);
            world.chaos = false;
            world.run_until(CHAOS_IN_MS + QUIET_IN_MS);
            world.assert_meshed(seed);

            let mut sent = Vec::new();
            for device in 0..count {
                for peer in 0..count {
                    if peer == device {
                        continue;
                    }
                    for length in [0, 1, DATA_SIZE_MAX - 1, DATA_SIZE_MAX, MESSAGE_SIZE_MAX] {
                        let message = world.rng.bytes(length);
                        let id = world.devices[peer].id;
                        let commands = world.devices[device].meet.send(id, &message).unwrap();
                        world.execute(device, commands);
                        sent.push((peer, world.devices[device].id, message));
                    }
                    let id = world.devices[peer].id;
                    assert_eq!(
                        world.devices[device].meet.send(id, &vec![0; MESSAGE_SIZE_MAX + 1]),
                        Err(SendError::Oversized(MESSAGE_SIZE_MAX + 1))
                    );
                }
            }
            let end = world.now + 10_000;
            world.run_until(end);
            world.assert_meshed(seed);
            for (peer, entry) in world.devices.iter().enumerate() {
                let expected: Vec<_> = sent
                    .iter()
                    .filter(|(target, ..)| *target == peer)
                    .map(|(_, from, message)| (*from, message.clone()))
                    .collect();
                for from in world.devices.iter().map(|device| device.id) {
                    let pick = |list: &[(u64, Vec<u8>)]| -> Vec<Vec<u8>> {
                        list.iter()
                            .filter(|(id, _)| *id == from)
                            .map(|(_, message)| message.clone())
                            .collect()
                    };
                    assert!(pick(&entry.received) == pick(&expected), "seed {seed} peer {peer}");
                }
            }
            opened += world.opened;
            closed += world.closed;
        }
        assert!(opened > 0 && closed > 0);
    }

    #[test]
    fn a_closed_peer_refuses_to_send() {
        let mut meet = Meet::new(1, 0);
        assert_eq!(meet.send(2, b"x"), Err(SendError::Closed(2)));
        assert!(meet.connect(1, 0).is_empty());
        let commands = meet.connect(2, 0);
        assert!(matches!(commands[..], [Command::OpenConnection { role: Role::Offerer, .. }]));
        assert_eq!(meet.phase(2), Some(Phase::Opening));
        assert_eq!(meet.send(2, b"x"), Err(SendError::Closed(2)));
        assert!(matches!(meet.close(2)[..], [Command::CloseConnection { .. }]));
        assert_eq!(meet.phase(2), None);
    }

    #[test]
    fn an_opening_peer_expires() {
        let mut meet = Meet::new(1, 0);
        meet.start(0);
        meet.connect(2, 1_000);
        let (notices, _) = meet.process_timeout(POLL_TIMER, OPENING_LIMIT_IN_MS + 999).unwrap();
        assert!(notices.is_empty());
        let (notices, commands) =
            meet.process_timeout(POLL_TIMER, OPENING_LIMIT_IN_MS + 1_000).unwrap();
        assert_eq!(notices, [Notice::Closed(2)]);
        assert!(matches!(commands[0], Command::CloseConnection { .. }));
        assert_eq!(meet.process_timeout(POLL_TIMER + 1, 0), None);
    }
}
