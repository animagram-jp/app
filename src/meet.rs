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
    ops::Range,
    option::Option::{self, None, Some},
    primitive::{bool, u8, u32, u64, usize},
};

use crate::{
    Input, Output,
    event::{ConnectionEvent, Response, STATUS_NO_CONTENT, STATUS_OK},
    host::{Candidate, Command, ConnectionCommand, ConnectionState, Description, Method, SdpType},
    server::meet::Kind,
};

pub const ICE_PATH: &str = "/api/v1/meet/ice";
pub const POLL_PATH: &str = "/api/v1/meet/poll";
pub const SIGNAL_PATH: &str = "/api/v1/meet/signal";
pub const ICE_INTERVAL_IN_MS: u64 = 600_000;
pub const POLL_INTERVAL_IN_MS: u32 = 2_000;
pub const OPEN_LIMIT_IN_MS: u64 = 30_000;
pub const RESPONSE_LIMIT_IN_MS: u64 = 30_000;
pub const TIMEOUT_REQUEST: u32 = 1 << 30;
pub const FETCH_REQUESTS: Range<u32> = 1 << 30..(1 << 30) + (1 << 16);
pub const CANDIDATE_MAX: usize = 64;
pub const DATA_SIZE_MAX: usize = 1 << 14;
pub const MESSAGE_SIZE_MAX: usize = 1 << 18;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Payload {
    Description(Description),
    Candidate(Candidate),
}

impl Payload {
    pub const fn kind(&self) -> Kind {
        match self {
            Self::Description(Description { sdp_type: SdpType::Offer, .. }) => Kind::Offer,
            Self::Description(Description { sdp_type: SdpType::Answer, .. }) => Kind::Answer,
            Self::Description(_) => Kind::Other,
            Self::Candidate(_) => Kind::Candidate,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signal {
    pub peer:            u64,
    pub from_connection: u32,
    pub to_connection:   u32,
    pub payload:         Payload,
}

impl Signal {
    fn parse(peer: u64, kind: Kind, mut bytes: &[u8]) -> Option<Self> {
        let from_connection = u32::decode(&mut bytes)?;
        let to_connection = u32::decode(&mut bytes)?;
        let sdp_type = match kind {
            Kind::Offer => SdpType::Offer,
            Kind::Answer => SdpType::Answer,
            Kind::Candidate => {
                let candidate = Candidate::decode(&mut bytes)?;
                return bytes.is_empty().then_some(Self {
                    peer,
                    from_connection,
                    to_connection,
                    payload: Payload::Candidate(candidate),
                });
            }
            Kind::Other => return None,
        };
        let sdp = String::from(core::str::from_utf8(bytes).ok()?);
        let payload = Payload::Description(Description { sdp_type, sdp });
        Some(Self { peer, from_connection, to_connection, payload })
    }
}

impl Output for Signal {
    fn encode(&self, output: &mut Vec<u8>) {
        self.peer.encode(output);
        self.payload.kind().encode(output);
        let mut bytes = Vec::new();
        self.from_connection.encode(&mut bytes);
        self.to_connection.encode(&mut bytes);
        match self.payload {
            Payload::Description(ref description) => {
                bytes.extend_from_slice(description.sdp.as_bytes());
            }
            Payload::Candidate(ref candidate) => candidate.encode(&mut bytes),
        }
        <[u8]>::encode(&bytes, output);
    }
}

impl Input<'_> for Signal {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        let peer = u64::decode(input)?;
        let kind = Kind::from(u8::decode(input)?);
        Self::parse(peer, kind, <&[u8]>::decode(input)?)
    }
}

/// ```
/// # use app::{
/// #     Input, Output,
/// #     host::{Candidate, Description, SdpType},
/// #     meet::{Payload, Signal, decode},
/// #     server::meet::{self as board, Kind},
/// # };
/// let description = |peer, sdp_type, from_connection, to_connection| Signal {
///     peer,
///     from_connection,
///     to_connection,
///     payload: Payload::Description(Description { sdp_type, sdp: "v=0".into() }),
/// };
/// let offer = description(7, SdpType::Offer, 3, 0);
/// let answer = description(8, SdpType::Answer, 5, 3);
/// let candidate = Signal {
///     peer:            9,
///     from_connection: 1,
///     to_connection:   2,
///     payload:         Payload::Candidate(Candidate {
///         media_line: 1,
///         media_id:   "0".into(),
///         candidate:  "c".into(),
///     }),
/// };
/// let posted = |signal: &Signal| board::Signal {
///     from:    signal.peer,
///     kind:    signal.payload.kind(),
///     payload: signal.to_bytes()[8 + 1 + 2..].to_vec(),
///     created: 0,
/// };
/// let broken = |kind, payload| board::Signal { from: 7, kind, payload, created: 0 };
/// let body = board::encode(&[
///     posted(&offer),
///     broken(Kind::Other, Vec::new()),
///     broken(Kind::Candidate, vec![0; 7]),
///     posted(&answer),
///     posted(&candidate),
/// ]);
/// assert_eq!(decode(&body), [offer.clone(), answer, candidate.clone()]);
/// assert!(decode(&[]).is_empty());
/// for signal in [offer, candidate] {
///     assert_eq!(Signal::from_bytes(&signal.to_bytes()), Ok(signal));
/// }
/// ```
pub fn decode(body: &[u8]) -> Vec<Signal> {
    let mut rest = body;
    let Some(count) = <u16 as Input>::decode(&mut rest) else { return Vec::new() };
    let mut signals = Vec::new();
    for _ in 0..count {
        let (Some(peer), Some(kind), Some(bytes)) =
            (u64::decode(&mut rest), u8::decode(&mut rest), <&[u8]>::decode(&mut rest))
        else {
            break;
        };
        signals.extend(Signal::parse(peer, Kind::from(kind), bytes));
    }
    signals
}

/// ```
/// # use app::meet::{DATA_SIZE_MAX, Assembly, split};
/// for length in [0, 1, DATA_SIZE_MAX - 2, DATA_SIZE_MAX - 1, DATA_SIZE_MAX, 3 * DATA_SIZE_MAX + 7] {
///     let message: Vec<u8> = (0..length).map(|index| (index % 251) as u8).collect();
///     let list = split(&message);
///     assert_eq!(list.len(), length.div_ceil(DATA_SIZE_MAX - 1).max(1));
///     assert!(list.iter().all(|data| data.len() <= DATA_SIZE_MAX));
///     let mut assembly = Assembly::new();
///     let (last, head) = list.split_last().unwrap();
///     for data in head {
///         assert_eq!(assembly.push(data), Ok(None));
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
            let mut data = Vec::with_capacity(1 + chunk.len());
            data.push(u8::from(index + 1 == count));
            data.extend_from_slice(chunk);
            data
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum AssemblyError {
    Empty,
    Last(u8),
    Oversized(usize),
}

pub struct Assembly(Vec<u8>);

impl Assembly {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn push(&mut self, data: &[u8]) -> Result<Option<Vec<u8>>, AssemblyError> {
        let (last, chunk) = data.split_first().ok_or(AssemblyError::Empty)?;
        if *last > 1 {
            return Err(AssemblyError::Last(*last));
        }
        if self.0.len() + chunk.len() > MESSAGE_SIZE_MAX {
            return Err(AssemblyError::Oversized(self.0.len() + chunk.len()));
        }
        self.0.extend_from_slice(chunk);
        Ok((*last == 1).then(|| mem::take(&mut self.0)))
    }
}

struct Peer {
    connection:        u32,
    remote_connection: u32,
    sdp_type:          SdpType,
    open:              bool,
    assembly:          Assembly,
    created:           u64,
}

struct Configuration {
    content: String,
    valid:   u64,
}

enum Fetch {
    Ice,
    Poll,
    Signal { peer: u64, connection: u32, kind: Kind },
}

#[derive(Debug, PartialEq, Eq)]
pub enum SendError {
    NotOpen(u64),
    Oversized(usize),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Notice {
    State(u64, ConnectionState),
    Message(u64, Vec<u8>),
}

pub struct Meet {
    own:             u64,
    peers:           BTreeMap<u64, Peer>,
    wanted:          Vec<u64>,
    candidates:      VecDeque<(u64, u32, Candidate)>,
    fetches:         BTreeMap<u32, (Fetch, u64)>,
    next_request:    u32,
    next_connection: u32,
    configuration:   Option<Configuration>,
}

impl Meet {
    pub const fn new(own: u64, now_in_ms: u64) -> Self {
        Self {
            own,
            peers: BTreeMap::new(),
            wanted: Vec::new(),
            candidates: VecDeque::new(),
            fetches: BTreeMap::new(),
            next_request: 0,
            next_connection: (now_in_ms.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) as u32,
            configuration: None,
        }
    }

    pub fn start(&mut self, now_in_ms: u64) -> Vec<Command> {
        vec![self.fetch(Fetch::Ice, Vec::new(), now_in_ms), Self::timeout()]
    }

    pub fn is_open(&self, peer: u64) -> Option<bool> {
        self.peers.get(&peer).map(|entry| entry.open)
    }

    pub fn connections(&self) -> impl Iterator<Item = (u64, u32)> {
        self.peers.iter().map(|(peer, entry)| (*peer, entry.connection))
    }

    pub fn offer(&mut self, peer: u64, now_in_ms: u64) -> Vec<Command> {
        if peer == self.own {
            return Vec::new();
        }
        if self.configuration.is_none() {
            if !self.wanted.contains(&peer) {
                self.wanted.push(peer);
            }
            return Vec::new();
        }
        let mut commands = self.discard(peer);
        let (connection, create) = self.create(peer, SdpType::Offer, 0, now_in_ms);
        commands.push(create);
        commands.push(Command::Connection { connection, command: ConnectionCommand::Negotiate });
        commands
    }

    pub fn discard(&mut self, peer: u64) -> Vec<Command> {
        self.wanted.retain(|wanted| *wanted != peer);
        match self.peers.remove(&peer) {
            Some(entry) => vec![Command::Connection {
                connection: entry.connection,
                command:    ConnectionCommand::Discard,
            }],
            None => Vec::new(),
        }
    }

    pub fn send(&self, peer: u64, message: &[u8]) -> Result<Vec<Command>, SendError> {
        if message.len() > MESSAGE_SIZE_MAX {
            return Err(SendError::Oversized(message.len()));
        }
        match self.peers.get(&peer) {
            Some(entry) if entry.open => Ok(split(message)
                .into_iter()
                .map(|data| Command::Connection {
                    connection: entry.connection,
                    command:    ConnectionCommand::Data(data),
                })
                .collect()),
            _ => Err(SendError::NotOpen(peer)),
        }
    }

    pub fn process_timeout(
        &mut self,
        request: u32,
        now_in_ms: u64,
    ) -> Option<(Vec<Notice>, Vec<Command>)> {
        if request != TIMEOUT_REQUEST {
            return None;
        }
        let mut notices = Vec::new();
        let mut commands = Vec::new();
        let expired: Vec<u64> = self
            .peers
            .iter()
            .filter(|(_, entry)| {
                !entry.open && now_in_ms.saturating_sub(entry.created) >= OPEN_LIMIT_IN_MS
            })
            .map(|(peer, _)| *peer)
            .collect();
        for peer in expired {
            commands.extend(self.discard(peer));
            notices.push(Notice::State(peer, ConnectionState::Failed));
        }
        self.fetches.retain(|_, (_, at)| now_in_ms.saturating_sub(*at) < RESPONSE_LIMIT_IN_MS);
        let stale = self
            .configuration
            .as_ref()
            .is_none_or(|configuration| now_in_ms >= configuration.valid);
        if stale && !self.fetches.values().any(|(fetch, _)| matches!(fetch, Fetch::Ice)) {
            commands.push(self.fetch(Fetch::Ice, Vec::new(), now_in_ms));
        }
        if self.configuration.is_some()
            && !self.fetches.values().any(|(fetch, _)| matches!(fetch, Fetch::Poll))
        {
            commands.push(self.fetch(Fetch::Poll, Vec::new(), now_in_ms));
        }
        commands.push(Self::timeout());
        Some((notices, commands))
    }

    pub fn process_response(
        &mut self,
        response: &Response,
        now_in_ms: u64,
    ) -> Option<(Vec<Notice>, Vec<Command>)> {
        if !FETCH_REQUESTS.contains(&response.request) {
            return None;
        }
        let mut notices = Vec::new();
        let mut commands = Vec::new();
        match self.fetches.remove(&response.request) {
            Some((Fetch::Ice, _)) => {
                let fetched = (response.status == STATUS_OK)
                    .then(|| core::str::from_utf8(&response.body).ok().map(String::from))
                    .flatten();
                let first = self.configuration.is_none();
                let content = fetched
                    .or_else(|| self.configuration.take().map(|previous| previous.content))
                    .unwrap_or_default();
                let valid = now_in_ms.saturating_add(ICE_INTERVAL_IN_MS);
                self.configuration = Some(Configuration { content, valid });
                if first {
                    commands.push(self.fetch(Fetch::Poll, Vec::new(), now_in_ms));
                    for peer in mem::take(&mut self.wanted) {
                        commands.extend(self.offer(peer, now_in_ms));
                    }
                }
            }
            Some((Fetch::Poll, _)) => {
                if response.status == STATUS_OK {
                    for signal in decode(&response.body) {
                        self.process_signal(signal, now_in_ms, &mut notices, &mut commands);
                    }
                }
            }
            Some((Fetch::Signal { peer, connection, kind }, _))
                if response.status != STATUS_NO_CONTENT
                    && kind != Kind::Candidate
                    && self
                        .peers
                        .get(&peer)
                        .is_some_and(|entry| entry.connection == connection && !entry.open) =>
            {
                commands.extend(self.discard(peer));
                notices.push(Notice::State(peer, ConnectionState::Failed));
            }
            Some((Fetch::Signal { .. }, _)) | None => {}
        }
        Some((notices, commands))
    }

    pub fn process_connection(
        &mut self,
        connection: u32,
        event: ConnectionEvent,
        now_in_ms: u64,
    ) -> Option<(Vec<Notice>, Vec<Command>)> {
        let (peer, entry) =
            self.peers.iter_mut().find(|(_, entry)| entry.connection == connection)?;
        let peer = *peer;
        let to_connection = entry.remote_connection;
        let mut notices = Vec::new();
        let mut commands = Vec::new();
        let mut state = None;
        let payload = match event {
            ConnectionEvent::Description(description) => (description.sdp_type == entry.sdp_type)
                .then_some(Payload::Description(description)),
            ConnectionEvent::Candidate(candidate) => Some(Payload::Candidate(candidate)),
            ConnectionEvent::Data(data) => {
                match entry.assembly.push(&data) {
                    Ok(Some(message)) => notices.push(Notice::Message(peer, message)),
                    Ok(None) => {}
                    Err(_) => state = Some(ConnectionState::Failed),
                }
                None
            }
            ConnectionEvent::State(ConnectionState::Open) => {
                if !entry.open {
                    entry.open = true;
                    notices.push(Notice::State(peer, ConnectionState::Open));
                }
                None
            }
            ConnectionEvent::State(ConnectionState::Other) => None,
            ConnectionEvent::State(ended) => {
                state = Some(ended);
                None
            }
        };
        if let Some(state) = state {
            commands.extend(self.discard(peer));
            notices.push(Notice::State(peer, state));
        }
        if let Some(payload) = payload {
            let kind = payload.kind();
            let signal = Signal { peer, from_connection: connection, to_connection, payload };
            let fetch = Fetch::Signal { peer, connection, kind };
            commands.push(self.fetch(fetch, signal.to_bytes(), now_in_ms));
        }
        Some((notices, commands))
    }

    fn process_signal(
        &mut self,
        signal: Signal,
        now_in_ms: u64,
        notices: &mut Vec<Notice>,
        commands: &mut Vec<Command>,
    ) {
        let Signal { peer, from_connection, to_connection, payload } = signal;
        if peer == self.own || from_connection == 0 {
            return;
        }
        match payload {
            Payload::Description(description) if description.sdp_type == SdpType::Offer => {
                if let Some(entry) = self.peers.get(&peer) {
                    if entry.remote_connection == from_connection
                        || entry.sdp_type == SdpType::Offer && !entry.open && self.own < peer
                    {
                        return;
                    }
                    if entry.open {
                        notices.push(Notice::State(peer, ConnectionState::Closed));
                    }
                }
                commands.extend(self.discard(peer));
                let (connection, create) =
                    self.create(peer, SdpType::Answer, from_connection, now_in_ms);
                commands.push(create);
                commands.push(Command::Connection {
                    connection,
                    command: ConnectionCommand::Description(description),
                });
                commands.push(Command::Connection {
                    connection,
                    command: ConnectionCommand::Negotiate,
                });
                commands.extend(self.take_candidates(peer, from_connection, connection));
            }
            Payload::Description(description) if description.sdp_type == SdpType::Answer => {
                let Some(entry) = self.peers.get_mut(&peer) else { return };
                if entry.sdp_type != SdpType::Offer
                    || entry.remote_connection != 0
                    || entry.connection != to_connection
                {
                    return;
                }
                entry.remote_connection = from_connection;
                let connection = entry.connection;
                commands.push(Command::Connection {
                    connection,
                    command: ConnectionCommand::Description(description),
                });
                commands.extend(self.take_candidates(peer, from_connection, connection));
            }
            Payload::Description(_) => {}
            Payload::Candidate(candidate) => match self.peers.get(&peer) {
                Some(entry) if entry.remote_connection == from_connection => {
                    commands.push(Command::Connection {
                        connection: entry.connection,
                        command:    ConnectionCommand::Candidate(candidate),
                    });
                }
                _ => {
                    if self.candidates.len() == CANDIDATE_MAX {
                        self.candidates.pop_front();
                    }
                    self.candidates.push_back((peer, from_connection, candidate));
                }
            },
        }
    }

    fn take_candidates(
        &mut self,
        peer: u64,
        from_connection: u32,
        connection: u32,
    ) -> impl Iterator<Item = Command> + use<> {
        let (taken, rest): (Vec<_>, Vec<_>) =
            mem::take(&mut self.candidates).into_iter().partition(|held| held.0 == peer);
        self.candidates = rest.into();
        taken.into_iter().filter(move |held| held.1 == from_connection).map(move |held| {
            Command::Connection { connection, command: ConnectionCommand::Candidate(held.2) }
        })
    }

    fn create(
        &mut self,
        peer: u64,
        sdp_type: SdpType,
        remote_connection: u32,
        now_in_ms: u64,
    ) -> (u32, Command) {
        self.next_connection = self.next_connection.wrapping_add(1).max(1);
        let connection = self.next_connection;
        self.peers.insert(
            peer,
            Peer {
                connection,
                remote_connection,
                sdp_type,
                open: false,
                assembly: Assembly::new(),
                created: now_in_ms,
            },
        );
        let configuration = self
            .configuration
            .as_ref()
            .map_or_else(String::new, |configuration| configuration.content.clone());
        (
            connection,
            Command::Connection {
                connection,
                command: ConnectionCommand::Create { configuration },
            },
        )
    }

    fn fetch(&mut self, fetch: Fetch, body: Vec<u8>, now_in_ms: u64) -> Command {
        let (method, path) = match fetch {
            Fetch::Ice => (Method::Get, ICE_PATH),
            Fetch::Poll => (Method::Post, POLL_PATH),
            Fetch::Signal { .. } => (Method::Post, SIGNAL_PATH),
        };
        let request = loop {
            self.next_request =
                (self.next_request + 1) % (FETCH_REQUESTS.end - FETCH_REQUESTS.start);
            let request = FETCH_REQUESTS.start + self.next_request;
            if !self.fetches.contains_key(&request) {
                break request;
            }
        };
        self.fetches.insert(request, (fetch, now_in_ms));
        Command::Fetch { request, method, path: String::from(path), body }
    }

    const fn timeout() -> Command {
        Command::SetTimeout { request: TIMEOUT_REQUEST, delay_in_ms: POLL_INTERVAL_IN_MS }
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
        Connection(u32, ConnectionEvent),
        Response(Response),
        Timeout(u32),
    }

    enum Step {
        Host { device: usize, epoch: u32, incoming: Incoming },
        Arrive { device: usize, epoch: u32, request: u32, path: String, body: Vec<u8> },
        Offer { device: usize, epoch: u32, peer: usize },
        Reload { device: usize },
        Break { device: usize },
    }

    struct Fake {
        serial:     u64,
        local:      Option<SdpType>,
        remote:     Option<(SdpType, u64)>,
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
        ice:     Option<String>,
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
                ice:     (!seed.is_multiple_of(4)).then(|| format!("{{\"iceServers\":[{seed}]}}")),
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
                    self.schedule(at, Step::Offer { device, epoch, peer });
                }
            }
        }

        fn emit(&mut self, device: usize, connection: u32, event: ConnectionEvent) {
            let at = (self.now + self.delay(20, 400)).max(self.devices[device].ready_at);
            self.devices[device].ready_at = at;
            let epoch = self.devices[device].epoch;
            let incoming = Incoming::Connection(connection, event);
            self.schedule(at, Step::Host { device, epoch, incoming });
        }

        fn describe(&mut self, device: usize, connection: u32, sdp_type: SdpType, to: u64) {
            let serial = self.devices[device].fakes[&connection].serial;
            let sdp = format!("{serial}:{to}");
            let description = Description { sdp_type, sdp };
            self.emit(device, connection, ConnectionEvent::Description(description));
            for media_line in 0..1 + self.rng.below(3) as u16 {
                let candidate = Candidate {
                    media_line,
                    media_id: String::from("0"),
                    candidate: format!("{serial}"),
                };
                self.emit(device, connection, ConnectionEvent::Candidate(candidate));
            }
        }

        fn remote_of(&self, device: usize, connection: u32) -> Option<(usize, u32)> {
            let fake = self.devices[device].fakes.get(&connection)?;
            let (_, serial) = fake.remote?;
            let (remote_device, remote_connection) = *self.serials.get(&serial)?;
            let remote = self.devices[remote_device].fakes.get(&remote_connection)?;
            (remote.remote.map(|(_, serial)| serial) == Some(fake.serial)
                && fake.local.is_some()
                && remote.local.is_some())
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
                self.emit(device, connection, ConnectionEvent::State(ConnectionState::Failed));
                return;
            }
            for (device, connection) in ends {
                self.devices[device].fakes.get_mut(&connection).unwrap().open = true;
                self.emit(device, connection, ConnectionEvent::State(ConnectionState::Open));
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
                    remote_connection,
                    ConnectionEvent::State(ConnectionState::Closed),
                );
            }
        }

        fn execute(&mut self, device: usize, commands: Vec<Command>) {
            for command in commands {
                match command {
                    Command::Fetch { request, method, path, body } => {
                        assert_eq!(method == Method::Get, path == ICE_PATH);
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
                    Command::Connection { connection, command } => {
                        self.execute_connection(device, connection, command);
                    }
                    _ => panic!("command"),
                }
            }
        }

        fn execute_connection(
            &mut self,
            device: usize,
            connection: u32,
            command: ConnectionCommand,
        ) {
            if let ConnectionCommand::Create { configuration } = command {
                assert_ne!(connection, 0);
                assert!(self.devices[device].used.insert(connection), "reused connection");
                assert!(configuration.is_empty() || Some(&configuration) == self.ice.as_ref());
                self.serial += 1;
                let serial = self.serial;
                self.serials.insert(serial, (device, connection));
                self.devices[device].fakes.insert(
                    connection,
                    Fake { serial, local: None, remote: None, candidates: false, open: false },
                );
                return;
            }
            assert!(self.devices[device].used.contains(&connection));
            if matches!(command, ConnectionCommand::Discard) {
                self.sever(device, connection);
                return;
            }
            let Some(fake) = self.devices[device].fakes.get_mut(&connection) else { return };
            match command {
                ConnectionCommand::Negotiate => {
                    assert_eq!(fake.local, None, "second local description");
                    let (sdp_type, to) = match fake.remote {
                        None => (SdpType::Offer, 0),
                        Some((SdpType::Offer, serial)) => (SdpType::Answer, serial),
                        Some((sdp_type, _)) => panic!("negotiate after {sdp_type:?}"),
                    };
                    fake.local = Some(sdp_type);
                    self.describe(device, connection, sdp_type, to);
                    self.link(device, connection);
                }
                ConnectionCommand::Description(Description { sdp_type, sdp }) => {
                    let (from, to) = sdp.split_once(':').unwrap();
                    let (from, to): (u64, u64) = (from.parse().unwrap(), to.parse().unwrap());
                    assert_eq!(fake.remote, None, "second remote description");
                    match (fake.local, sdp_type) {
                        (None, SdpType::Offer) => assert_eq!(to, 0),
                        (Some(SdpType::Offer), SdpType::Answer) => {
                            assert_eq!(to, fake.serial, "answer to another offer");
                        }
                        (local, sdp_type) => panic!("{sdp_type:?} to {local:?}"),
                    }
                    fake.remote = Some((sdp_type, from));
                    self.link(device, connection);
                }
                ConnectionCommand::Candidate(candidate) => {
                    assert_eq!(
                        fake.remote.map(|(_, serial)| serial),
                        Some(candidate.candidate.parse().unwrap()),
                        "candidate before or outside the remote description"
                    );
                    fake.candidates = true;
                    self.link(device, connection);
                }
                ConnectionCommand::Data(data) => {
                    assert!(data.len() <= DATA_SIZE_MAX);
                    let open = fake.open;
                    if let Some((remote_device, remote_connection)) =
                        self.remote_of(device, connection)
                        && open
                    {
                        self.emit(remote_device, remote_connection, ConnectionEvent::Data(data));
                    }
                }
                ConnectionCommand::Create { .. } | ConnectionCommand::Discard => {}
            }
        }

        fn serve(&mut self, device: usize, path: &str, mut body: &[u8]) -> (u16, Vec<u8>) {
            let id = self.devices[device].id;
            let now = self.now / 1_000;
            if path == ICE_PATH {
                assert!(body.is_empty());
                return match self.ice {
                    Some(ref ice) => (STATUS_OK, ice.clone().into_bytes()),
                    None => (404, Vec::new()),
                };
            }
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
                Incoming::Connection(connection, event) => {
                    meet.process_connection(connection, event, now).unwrap_or_default()
                }
                Incoming::Response(response) => meet.process_response(&response, now).unwrap(),
                Incoming::Timeout(request) => meet.process_timeout(request, now).unwrap(),
            };
            let epoch = self.devices[device].epoch;
            for notice in notices {
                match notice {
                    Notice::State(_, ConnectionState::Open) => self.opened += 1,
                    Notice::State(peer, _) => {
                        self.closed += 1;
                        let peer = self.index(peer);
                        let at = now + 500 + self.rng.below(5_000) as u64;
                        self.schedule(at, Step::Offer { device, epoch, peer });
                    }
                    Notice::Message(peer, message) => {
                        self.devices[device].received.push((peer, message));
                    }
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
                Step::Offer { device, epoch, peer } => {
                    let id = self.devices[peer].id;
                    if self.devices[device].epoch == epoch
                        && self.devices[device].meet.is_open(id).is_none()
                    {
                        let commands = self.devices[device].meet.offer(id, self.now);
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
                            connection,
                            ConnectionEvent::State(ConnectionState::Failed),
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
                        entry.meet.is_open(other.id),
                        Some(true),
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

    fn configure(meet: &mut Meet, status: u16, body: &[u8], now_in_ms: u64) -> Vec<Command> {
        let commands = meet.start(now_in_ms);
        let [
            Command::Fetch { request, method: Method::Get, ref path, .. },
            Command::SetTimeout { .. },
        ] = commands[..]
        else {
            panic!("start");
        };
        assert_eq!(path, ICE_PATH);
        let response = Response { request, status, body: body.to_vec() };
        let (notices, commands) = meet.process_response(&response, now_in_ms).unwrap();
        assert!(notices.is_empty());
        commands
    }

    fn created(commands: &[Command]) -> Vec<&str> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::Connection {
                    command: ConnectionCommand::Create { configuration },
                    ..
                } => Some(configuration.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_offer_waits_for_the_configuration() {
        let mut meet = Meet::new(1, 0);
        assert!(meet.offer(2, 0).is_empty());
        assert!(meet.offer(2, 0).is_empty());
        assert!(meet.offer(3, 0).is_empty());
        assert!(meet.discard(3).is_empty());
        assert_eq!(meet.is_open(2), None);
        let commands = configure(&mut meet, STATUS_OK, b"{}", 0);
        assert!(matches!(commands[0], Command::Fetch { method: Method::Post, .. }));
        assert_eq!(created(&commands), ["{}"]);
        assert!(matches!(
            commands[2],
            Command::Connection { command: ConnectionCommand::Negotiate, .. }
        ));
        assert_eq!(commands.len(), 3);
        assert_eq!(meet.is_open(2), Some(false));
        assert_eq!(meet.is_open(3), None);
    }

    #[test]
    fn a_configuration_that_fails_to_load_is_empty_and_a_failed_refresh_keeps_the_loaded_one() {
        let mut meet = Meet::new(1, 0);
        configure(&mut meet, 404, b"no", 0);
        assert_eq!(created(&meet.offer(2, 0)), [""]);

        let (_, commands) = meet.process_timeout(TIMEOUT_REQUEST, ICE_INTERVAL_IN_MS - 1).unwrap();
        assert!(
            !commands
                .iter()
                .any(|command| matches!(command, Command::Fetch { method: Method::Get, .. }))
        );
        let (_, commands) = meet.process_timeout(TIMEOUT_REQUEST, ICE_INTERVAL_IN_MS).unwrap();
        let request = commands
            .iter()
            .find_map(|command| match command {
                Command::Fetch { request, method: Method::Get, .. } => Some(*request),
                _ => None,
            })
            .unwrap();
        let response = Response { request, status: STATUS_OK, body: b"{\"a\":1}".to_vec() };
        meet.process_response(&response, ICE_INTERVAL_IN_MS).unwrap();
        assert_eq!(created(&meet.offer(3, ICE_INTERVAL_IN_MS)), ["{\"a\":1}"]);

        let (_, commands) = meet.process_timeout(TIMEOUT_REQUEST, 2 * ICE_INTERVAL_IN_MS).unwrap();
        let request = commands
            .iter()
            .find_map(|command| match command {
                Command::Fetch { request, method: Method::Get, .. } => Some(*request),
                _ => None,
            })
            .unwrap();
        let response = Response { request, status: 0, body: Vec::new() };
        meet.process_response(&response, 2 * ICE_INTERVAL_IN_MS).unwrap();
        assert_eq!(created(&meet.offer(4, 2 * ICE_INTERVAL_IN_MS)), ["{\"a\":1}"]);
    }

    #[test]
    fn a_repeated_offer_is_ignored() {
        let mut meet = Meet::new(1, 0);
        let commands = configure(&mut meet, STATUS_OK, b"{}", 0);
        let [Command::Fetch { request, .. }] = commands[..] else { panic!("poll") };
        let description = Description { sdp_type: SdpType::Offer, sdp: String::from("v=0") };
        let offer = Signal {
            peer:            2,
            from_connection: 7,
            to_connection:   0,
            payload:         Payload::Description(description),
        };
        let posted = board::Signal {
            from:    2,
            kind:    Kind::Offer,
            payload: offer.to_bytes()[8 + 1 + 2..].to_vec(),
            created: 0,
        };
        let body = board::encode(&[posted.clone(), posted]);
        let response = Response { request, status: STATUS_OK, body };
        let (notices, commands) = meet.process_response(&response, 0).unwrap();
        assert!(notices.is_empty());
        assert!(matches!(
            commands[..],
            [
                Command::Connection { command: ConnectionCommand::Create { .. }, .. },
                Command::Connection { command: ConnectionCommand::Description(_), .. },
                Command::Connection { command: ConnectionCommand::Negotiate, .. },
            ]
        ));
    }

    #[test]
    fn a_peer_that_is_not_open_refuses_to_send() {
        let mut meet = Meet::new(1, 0);
        configure(&mut meet, STATUS_OK, b"{}", 0);
        assert_eq!(meet.send(2, b"x"), Err(SendError::NotOpen(2)));
        assert!(meet.offer(1, 0).is_empty());
        let commands = meet.offer(2, 0);
        let [
            Command::Connection { connection, command: ConnectionCommand::Create { .. } },
            Command::Connection { command: ConnectionCommand::Negotiate, .. },
        ] = commands[..]
        else {
            panic!("offer");
        };
        assert_eq!(meet.is_open(2), Some(false));
        assert_eq!(meet.send(2, b"x"), Err(SendError::NotOpen(2)));
        let open = ConnectionEvent::State(ConnectionState::Open);
        let (notices, _) = meet.process_connection(connection, open, 0).unwrap();
        assert_eq!(notices, [Notice::State(2, ConnectionState::Open)]);
        assert!(meet.send(2, b"x").is_ok());
        assert_eq!(
            meet.discard(2),
            [Command::Connection { connection, command: ConnectionCommand::Discard }]
        );
        assert_eq!(meet.is_open(2), None);
        let open = ConnectionEvent::State(ConnectionState::Open);
        assert_eq!(meet.process_connection(connection, open, 0), None);
    }

    #[test]
    fn a_peer_that_does_not_open_expires() {
        let mut meet = Meet::new(1, 0);
        configure(&mut meet, STATUS_OK, b"{}", 0);
        meet.offer(2, 1_000);
        let (notices, _) = meet.process_timeout(TIMEOUT_REQUEST, OPEN_LIMIT_IN_MS + 999).unwrap();
        assert!(notices.is_empty());
        let (notices, commands) =
            meet.process_timeout(TIMEOUT_REQUEST, OPEN_LIMIT_IN_MS + 1_000).unwrap();
        assert_eq!(notices, [Notice::State(2, ConnectionState::Failed)]);
        assert!(matches!(
            commands[0],
            Command::Connection { command: ConnectionCommand::Discard, .. }
        ));
        assert_eq!(meet.process_timeout(TIMEOUT_REQUEST + 1, 0), None);
        let other =
            Response { request: FETCH_REQUESTS.end, status: STATUS_OK, body: Vec::new() };
        assert_eq!(meet.process_response(&other, 0), None);
    }
}
