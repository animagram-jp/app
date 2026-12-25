#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
use alloc::collections::{BTreeMap, VecDeque};
use alloc::{
    string::{String, ToString},
    vec::Vec,
};
use core::{
    fmt::{self, Display, Formatter},
    mem::size_of,
    option::Option::{None, Some},
    primitive::{u8, u16, u64, usize},
};
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
use core::{
    num::{NonZeroU16, NonZeroU64},
    result::Result::{self, Err, Ok},
};

use crate::{Output, WireError, event::BODY_SIZE_MAX};

pub const PAYLOAD_MAX: usize = 16 * 1024;
pub const SIGNAL_SIZE_MIN: usize = size_of::<u64>() + size_of::<u8>() + size_of::<u16>();
pub const POLL_SIZE_MAX: usize = BODY_SIZE_MAX - size_of::<u16>();

const _: () = assert!(SIGNAL_SIZE_MIN + PAYLOAD_MAX <= POLL_SIZE_MAX);

crate::enumerate! {
    pub Kind(u8) {
        Other,
        Offer,
        Answer,
        Candidate,
    }
}

crate::wire_enum!(u8: Kind);

#[derive(Debug, PartialEq)]
pub enum MeetError {
    Payload(usize),
    SelfAddressed,
    Full(u64),
}

impl Display for MeetError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl WireError for MeetError {
    fn identifiers(&self, path: &mut Vec<u16>) {
        match self {
            MeetError::Payload(_) => path.push(2),
            MeetError::SelfAddressed => path.push(3),
            MeetError::Full(_) => path.push(4),
        }
    }

    fn detail(&self) -> String {
        self.to_string()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Signal {
    pub from:    u64,
    pub kind:    Kind,
    pub payload: Vec<u8>,
    pub created: u64,
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
impl Signal {
    fn is_expired(&self, now: u64, lifetime_seconds: NonZeroU64) -> bool {
        now.saturating_sub(self.created) >= lifetime_seconds.get()
    }

    fn size(&self) -> usize {
        SIGNAL_SIZE_MIN + self.payload.len()
    }
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub struct Board {
    by_target: BTreeMap<u64, VecDeque<Signal>>,
    last_seen: BTreeMap<u64, u64>,
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
impl Board {
    pub const fn new() -> Self {
        Self { by_target: BTreeMap::new(), last_seen: BTreeMap::new() }
    }

    pub fn len(&self) -> usize {
        self.by_target.values().map(VecDeque::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.by_target.values().all(VecDeque::is_empty)
    }

    pub fn post(
        &mut self,
        now: u64,
        from: u64,
        target: u64,
        kind: Kind,
        payload: Vec<u8>,
        lifetime_seconds: NonZeroU64,
        queue_max: NonZeroU16,
    ) -> Result<(), MeetError> {
        if payload.len() > PAYLOAD_MAX {
            return Err(MeetError::Payload(payload.len()));
        }
        if from == target {
            return Err(MeetError::SelfAddressed);
        }
        let queue = self.by_target.entry(target).or_default();
        queue.retain(|signal| !signal.is_expired(now, lifetime_seconds));
        if queue.len() >= usize::from(queue_max.get()) {
            return Err(MeetError::Full(target));
        }
        queue.push_back(Signal { from, kind, payload, created: now });
        Ok(())
    }

    pub fn poll(&mut self, now: u64, peer: u64, lifetime_seconds: NonZeroU64) -> Vec<Signal> {
        self.last_seen.insert(peer, now);
        let Some(queue) = self.by_target.get_mut(&peer) else {
            return Vec::new();
        };
        queue.retain(|signal| !signal.is_expired(now, lifetime_seconds));
        let mut size = 0;
        let mut signals = Vec::new();
        while let Some(signal) = queue.pop_front_if(|signal| {
            size += signal.size();
            size <= POLL_SIZE_MAX
        }) {
            signals.push(signal);
        }
        if queue.is_empty() {
            self.by_target.remove(&peer);
        }
        signals
    }

    pub fn is_online(&self, now: u64, peer: u64, presence_seconds: NonZeroU64) -> bool {
        self.last_seen
            .get(&peer)
            .is_some_and(|seen| now.saturating_sub(*seen) < presence_seconds.get())
    }

    pub fn sweep(&mut self, now: u64, lifetime_seconds: NonZeroU64, presence_seconds: NonZeroU64) {
        for queue in self.by_target.values_mut() {
            queue.retain(|signal| !signal.is_expired(now, lifetime_seconds));
        }
        self.by_target.retain(|_, queue| !queue.is_empty());
        self.last_seen.retain(|_, seen| now.saturating_sub(*seen) < presence_seconds.get());
    }
}

pub fn encode(signals: &[Signal]) -> Vec<u8> {
    let mut output = Vec::new();
    (signals.len() as u16).encode(&mut output);
    for signal in signals {
        signal.from.encode(&mut output);
        signal.kind.encode(&mut output);
        signal.payload.encode(&mut output);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Input;

    #[test]
    fn signals_encode_in_order() {
        let signals = [
            Signal { from: 5, kind: Kind::Offer, payload: b"v=0".to_vec(), created: 1 },
            Signal { from: 6, kind: Kind::Candidate, payload: Vec::new(), created: 2 },
        ];
        let bytes = encode(&signals);
        let mut rest = &bytes[..];
        assert_eq!(u16::decode(&mut rest), Some(2));
        assert_eq!(u64::decode(&mut rest), Some(5));
        assert_eq!(u8::decode(&mut rest), Some(Kind::Offer as u8));
        assert_eq!(<&[u8]>::decode(&mut rest), Some(&b"v=0"[..]));
        assert_eq!(u64::decode(&mut rest), Some(6));
        assert_eq!(u8::decode(&mut rest), Some(Kind::Candidate as u8));
        assert_eq!(<&[u8]>::decode(&mut rest), Some(&b""[..]));
        assert!(rest.is_empty());
    }
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
mod board_tests {
    use alloc::format;

    use super::*;
    use crate::Rng;

    const LIFETIME_SECONDS: NonZeroU64 = NonZeroU64::new(60).unwrap();
    const PRESENCE_SECONDS: NonZeroU64 = NonZeroU64::new(60).unwrap();
    const QUEUE_MAX: NonZeroU16 = NonZeroU16::new(32).unwrap();

    #[test]
    fn poll_returns_posted_signals_in_order() {
        let mut board = Board::new();
        board.post(10, 1, 2, Kind::Offer, b"o".to_vec(), LIFETIME_SECONDS, QUEUE_MAX).unwrap();
        board.post(11, 1, 2, Kind::Candidate, b"c".to_vec(), LIFETIME_SECONDS, QUEUE_MAX).unwrap();
        board.post(11, 3, 2, Kind::Offer, b"x".to_vec(), LIFETIME_SECONDS, QUEUE_MAX).unwrap();
        assert_eq!(board.len(), 3);
        let got = board.poll(12, 2, LIFETIME_SECONDS);
        assert_eq!(
            got.iter().map(|signal| (signal.from, signal.kind)).collect::<Vec<_>>(),
            [(1, Kind::Offer), (1, Kind::Candidate), (3, Kind::Offer)]
        );
        assert!(board.poll(12, 2, LIFETIME_SECONDS).is_empty());
        assert!(board.is_empty());
    }

    #[test]
    fn poll_returns_the_leading_signals_up_to_the_size_limit() {
        let mut board = Board::new();
        for from in 1..=5 {
            let payload = alloc::vec![from as u8; PAYLOAD_MAX];
            board.post(10, from, 9, Kind::Offer, payload, LIFETIME_SECONDS, QUEUE_MAX).unwrap();
        }
        let first = board.poll(11, 9, LIFETIME_SECONDS);
        assert_eq!(first.iter().map(|signal| signal.from).collect::<Vec<_>>(), [1, 2, 3]);
        assert!(encode(&first).len() <= BODY_SIZE_MAX);
        let rest = board.poll(12, 9, LIFETIME_SECONDS);
        assert_eq!(rest.iter().map(|signal| signal.from).collect::<Vec<_>>(), [4, 5]);
        assert!(board.is_empty());
    }

    #[test]
    fn post_rejects_a_self_addressed_or_oversized_signal() {
        let mut board = Board::new();
        assert_eq!(
            board.post(0, 1, 1, Kind::Offer, Vec::new(), LIFETIME_SECONDS, QUEUE_MAX),
            Err(MeetError::SelfAddressed)
        );
        let oversized = alloc::vec![0u8; PAYLOAD_MAX + 1];
        assert_eq!(
            board.post(0, 1, 2, Kind::Offer, oversized, LIFETIME_SECONDS, QUEUE_MAX),
            Err(MeetError::Payload(PAYLOAD_MAX + 1))
        );
        assert!(
            board
                .post(
                    0,
                    1,
                    2,
                    Kind::Answer,
                    alloc::vec![0u8; PAYLOAD_MAX],
                    LIFETIME_SECONDS,
                    QUEUE_MAX
                )
                .is_ok()
        );
    }

    #[test]
    fn a_full_queue_accepts_again_after_expiry() {
        let mut board = Board::new();
        for i in 0..QUEUE_MAX.get() {
            board
                .post(i as u64, 1, 2, Kind::Candidate, Vec::new(), LIFETIME_SECONDS, QUEUE_MAX)
                .unwrap();
        }
        assert_eq!(
            board.post(
                QUEUE_MAX.get() as u64,
                1,
                2,
                Kind::Candidate,
                Vec::new(),
                LIFETIME_SECONDS,
                QUEUE_MAX
            ),
            Err(MeetError::Full(2))
        );
        board
            .post(
                LIFETIME_SECONDS.get(),
                1,
                2,
                Kind::Candidate,
                b"late".to_vec(),
                LIFETIME_SECONDS,
                QUEUE_MAX,
            )
            .unwrap();
        let got = board.poll(LIFETIME_SECONDS.get(), 2, LIFETIME_SECONDS);
        assert_eq!(got.len(), usize::from(QUEUE_MAX.get()));
        assert_eq!(got.last().unwrap().payload, b"late");
    }

    #[test]
    fn poll_drops_expired_signals() {
        let mut board = Board::new();
        board.post(0, 1, 2, Kind::Offer, Vec::new(), LIFETIME_SECONDS, QUEUE_MAX).unwrap();
        board.post(5, 1, 2, Kind::Offer, Vec::new(), LIFETIME_SECONDS, QUEUE_MAX).unwrap();
        let got = board.poll(LIFETIME_SECONDS.get() + 2, 2, LIFETIME_SECONDS);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].created, 5);
    }

    #[test]
    fn sweep_forgets_expired_signals_and_presence() {
        let mut board = Board::new();
        assert!(!board.is_online(0, 9, PRESENCE_SECONDS));
        board.poll(100, 9, LIFETIME_SECONDS);
        assert!(board.is_online(100 + PRESENCE_SECONDS.get() - 1, 9, PRESENCE_SECONDS));
        assert!(!board.is_online(100 + PRESENCE_SECONDS.get(), 9, PRESENCE_SECONDS));
        board.post(100, 9, 8, Kind::Offer, Vec::new(), LIFETIME_SECONDS, QUEUE_MAX).unwrap();
        board.post(150, 9, 7, Kind::Offer, Vec::new(), LIFETIME_SECONDS, QUEUE_MAX).unwrap();
        board.sweep(100 + LIFETIME_SECONDS.get(), LIFETIME_SECONDS, PRESENCE_SECONDS);
        assert_eq!(board.len(), 1);
        assert!(!board.by_target.contains_key(&8));
        assert!(!board.is_online(100 + LIFETIME_SECONDS.get(), 9, PRESENCE_SECONDS));
        board.sweep(150 + LIFETIME_SECONDS.get(), LIFETIME_SECONDS, PRESENCE_SECONDS);
        assert!(board.is_empty());
    }

    #[test]
    fn a_random_walk_matches_the_model() {
        for seed in 0..50 {
            let mut rng = Rng::new(seed);
            let mut board = Board::new();
            let mut model: BTreeMap<u64, Vec<(u64, u64)>> = BTreeMap::new();
            let mut now = 0u64;
            for step in 0..200 {
                now += rng.below(10) as u64;
                let context = format!("seed {seed} step {step}");
                match rng.below(10) {
                    0..7 => {
                        let from = rng.below(4) as u64;
                        let target = rng.below(4) as u64;
                        let result = board.post(
                            now,
                            from,
                            target,
                            Kind::Candidate,
                            Vec::new(),
                            LIFETIME_SECONDS,
                            QUEUE_MAX,
                        );
                        if from == target {
                            assert_eq!(result, Err(MeetError::SelfAddressed), "{context}");
                            continue;
                        }
                        let queue = model.entry(target).or_default();
                        queue.retain(|(_, at)| now - at < LIFETIME_SECONDS.get());
                        if queue.len() >= usize::from(QUEUE_MAX.get()) {
                            assert_eq!(result, Err(MeetError::Full(target)), "{context}");
                        } else {
                            assert_eq!(result, Ok(()), "{context}");
                            queue.push((from, now));
                        }
                    }
                    7..9 => {
                        let peer = rng.below(4) as u64;
                        let got: Vec<(u64, u64)> = board
                            .poll(now, peer, LIFETIME_SECONDS)
                            .iter()
                            .map(|s| (s.from, s.created))
                            .collect();
                        let mut expected = model.remove(&peer).unwrap_or_default();
                        expected.retain(|(_, at)| now - at < LIFETIME_SECONDS.get());
                        assert_eq!(got, expected, "{context}");
                    }
                    _ => {
                        board.sweep(now, LIFETIME_SECONDS, PRESENCE_SECONDS);
                        for queue in model.values_mut() {
                            queue.retain(|(_, at)| now - at < LIFETIME_SECONDS.get());
                        }
                        model.retain(|_, queue| !queue.is_empty());
                        assert_eq!(
                            board.len(),
                            model.values().map(Vec::len).sum::<usize>(),
                            "{context}"
                        );
                    }
                }
            }
        }
    }
}
