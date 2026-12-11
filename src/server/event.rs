use alloc::{string::String, vec::Vec};
use core::{
    num::NonZeroUsize,
    option::Option::{self, None, Some},
    primitive::{str, u8, u64, usize},
};

use crate::{
    Input,
    credential::Key,
    server::{
        Action, Resource,
        http::{Message, Method},
        meet::Kind,
        session::{self, CookieName, TOKEN_LENGTH, Token},
        sync::{CIPHERTEXT_SIZE_MAX, Entry, PUSH_COUNT_MAX, RECORD_SIZE_MIN},
    },
};

pub const API_VERSION: &str = "v1";
pub const BODY_SIZE_MAX: NonZeroUsize =
    NonZeroUsize::new(2 + PUSH_COUNT_MAX * (RECORD_SIZE_MIN + CIPHERTEXT_SIZE_MAX)).unwrap();
pub const STORE_NAME_LENGTH_MAX: usize = 32;

#[derive(Debug, PartialEq)]
pub enum Event {
    Request { token: Token, request: Request },
    Operation { session: session::Record, operation: Operation },
    Maintain,
}

#[derive(Debug, PartialEq)]
pub struct Credential {
    pub protocol:           u8,
    pub email:              String,
    pub authentication_key: Key,
}

impl Input<'_> for Credential {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self {
            protocol:           Input::decode(input)?,
            email:              Input::decode(input)?,
            authentication_key: Input::decode(input)?,
        })
    }
}

#[derive(Debug, PartialEq)]
pub enum Request {
    Health,
    Activate { credential: Credential, wrapped_root: Vec<u8> },
    Issue { credential: Credential },
    Revoke,
    Operation(Operation),
}

#[derive(Debug, PartialEq)]
pub enum Operation {
    Check,
    ChangePassword { current_key: Key, next_key: Key, wrapped_root: Vec<u8> },
    Poll,
    Signal { target: u64, kind: Kind, payload: Vec<u8> },
    Pull { store: String, since: u64 },
    Push { store: String, entries: Vec<Entry> },
}

impl Operation {
    pub fn access(&self, session: &session::Record) -> (Action, Resource) {
        match self {
            Self::Check => (Action::Read, Resource::Account(session.user)),
            Self::ChangePassword { .. } => (Action::Write, Resource::Account(session.user)),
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

fn is_store_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= STORE_NAME_LENGTH_MAX
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

impl Event {
    pub fn decode(input: &mut &[u8], cookie_name: &CookieName) -> Option<Self> {
        let message = Message::decode(input)?;
        let token = message
            .header("cookie")
            .and_then(|header| session::token_from_cookie(header, cookie_name))
            .unwrap_or([0; TOKEN_LENGTH]);
        let segments: Vec<&str> = message.segments().collect();
        let body = &mut { message.body };
        let request = match (message.method, segments.as_slice()) {
            (Method::Get, [API_VERSION, "health"]) => Request::Health,
            (Method::Put, [API_VERSION, "account"]) => Request::Activate {
                credential:   Input::decode(body)?,
                wrapped_root: Input::decode(body)?,
            },
            (Method::Put, [API_VERSION, "session"]) => {
                Request::Issue { credential: Input::decode(body)? }
            }
            (Method::Get, [API_VERSION, "session"]) => Request::Operation(Operation::Check),
            (Method::Delete, [API_VERSION, "session"]) => Request::Revoke,
            (Method::Put, [API_VERSION, "account", "password"]) => {
                Request::Operation(Operation::ChangePassword {
                    current_key:  Input::decode(body)?,
                    next_key:     Input::decode(body)?,
                    wrapped_root: Input::decode(body)?,
                })
            }
            (Method::Post, [API_VERSION, "meet", "poll"]) => Request::Operation(Operation::Poll),
            (Method::Post, [API_VERSION, "meet", "signal"]) => {
                Request::Operation(Operation::Signal {
                    target:  Input::decode(body)?,
                    kind:    Some(Kind::from(u8::decode(body)?))
                        .filter(|kind| *kind != Kind::Other)?,
                    payload: Input::decode(body)?,
                })
            }
            (Method::Post, [API_VERSION, "sync", store, "pull"]) if is_store_name(store) => {
                Request::Operation(Operation::Pull {
                    store: String::from(*store),
                    since: Input::decode(body)?,
                })
            }
            (Method::Post, [API_VERSION, "sync", store, "push"]) if is_store_name(store) => {
                Request::Operation(Operation::Push {
                    store:   String::from(*store),
                    entries: Some(Vec::<Entry>::decode(body)?)
                        .filter(|entries| entries.len() <= PUSH_COUNT_MAX)?,
                })
            }
            _ => return None,
        };
        body.is_empty().then_some(Event::Request { token, request })
    }
}

#[cfg(test)]
mod tests {
    use alloc::{format, vec};

    use super::*;
    use crate::{
        Output,
        bit::Zero,
        credential::PROTOCOL,
        object::Identifier,
        server::{handler::Config, http::raw_request, session::CookiePath, sync::Flags},
    };

    const NO_TOKEN: Token = [0; TOKEN_LENGTH];

    fn request(token: Token, request: Request) -> Option<Event> {
        Some(Event::Request { token, request })
    }

    fn operation(operation: Operation) -> Option<Event> {
        request(NO_TOKEN, Request::Operation(operation))
    }

    fn decode(method: &str, path: &str, body: &[u8]) -> Option<Event> {
        Event::decode(
            &mut &raw_request(method, path, &[], body)[..],
            &Config::new().session_cookie_name,
        )
    }

    #[test]
    fn a_request_selects_its_variant_by_method_and_path() {
        assert_eq!(decode("GET", "/v1/health", &[]), request(NO_TOKEN, Request::Health));
        assert_eq!(decode("GET", "/v1/session", &[]), operation(Operation::Check));
        assert_eq!(decode("DELETE", "/v1/session", &[]), request(NO_TOKEN, Request::Revoke));
        assert_eq!(decode("POST", "/v1/meet/poll", &[]), operation(Operation::Poll));
        assert_eq!(decode("POST", "/v1/health", &[]), None);
        assert_eq!(decode("GET", "/v0/health", &[]), None);
        assert_eq!(decode("GET", "/v1/nothing", &[]), None);
        assert_eq!(decode("POST", "/v1/sync/mismatched.name/pull", &0u64.to_le_bytes()), None);
        assert_eq!(decode("GET", "/v1/sync/calendar/pull", &0u64.to_le_bytes()), None);
    }

    #[test]
    fn a_request_decodes_its_body_without_trailing_bytes() {
        let mut body = Vec::new();
        PROTOCOL.encode(&mut body);
        "alice@example.jp".encode(&mut body);
        [3u8; 32].encode(&mut body);
        let credential = Credential {
            protocol:           PROTOCOL,
            email:              String::from("alice@example.jp"),
            authentication_key: [3u8; 32],
        };
        assert_eq!(
            decode("PUT", "/v1/session", &body),
            request(NO_TOKEN, Request::Issue { credential })
        );
        body.push(0);
        assert_eq!(decode("PUT", "/v1/session", &body), None);

        assert_eq!(
            decode("POST", "/v1/sync/calendar/pull", &9u64.to_le_bytes()),
            operation(Operation::Pull { store: String::from("calendar"), since: 9 })
        );
        assert_eq!(decode("POST", "/v1/sync/calendar/pull", &[0; 9]), None);
    }

    #[test]
    fn a_signal_with_an_unknown_kind_does_not_decode() {
        for value in [0u8, 4, 255] {
            let mut body = Vec::new();
            1u64.encode(&mut body);
            value.encode(&mut body);
            b""[..].encode(&mut body);
            assert_eq!(decode("POST", "/v1/meet/signal", &body), None);
        }
        let mut body = Vec::new();
        77u64.encode(&mut body);
        Kind::Answer.encode(&mut body);
        b"sdp"[..].encode(&mut body);
        assert_eq!(
            decode("POST", "/v1/meet/signal", &body),
            operation(Operation::Signal {
                target:  77,
                kind:    Kind::Answer,
                payload: b"sdp".to_vec(),
            })
        );
    }

    #[test]
    fn a_push_decodes_entries_up_to_the_count_limit() {
        let identifier = |number: u8| {
            let mut identifier = Identifier::ZERO;
            identifier.0.fill(number);
            identifier
        };
        let mut body = Vec::new();
        2u16.encode(&mut body);
        identifier(1).encode(&mut body);
        0u64.encode(&mut body);
        0u8.encode(&mut body);
        b"c1"[..].encode(&mut body);
        identifier(2).encode(&mut body);
        3u64.encode(&mut body);
        Flags::tombstone().encode(&mut body);
        b""[..].encode(&mut body);
        assert_eq!(
            decode("POST", "/v1/sync/calendar/push", &body),
            operation(Operation::Push {
                store:   String::from("calendar"),
                entries: vec![
                    Entry {
                        identifier: identifier(1),
                        base:       0,
                        flags:      Flags::ZERO,
                        ciphertext: b"c1".to_vec(),
                    },
                    Entry {
                        identifier: identifier(2),
                        base:       3,
                        flags:      Flags::tombstone(),
                        ciphertext: Vec::new(),
                    },
                ],
            })
        );

        let mut unknown_flags = Vec::new();
        1u16.encode(&mut unknown_flags);
        identifier(1).encode(&mut unknown_flags);
        0u64.encode(&mut unknown_flags);
        2u8.encode(&mut unknown_flags);
        b""[..].encode(&mut unknown_flags);
        assert_eq!(decode("POST", "/v1/sync/calendar/push", &unknown_flags), None);

        let mut oversized = Vec::new();
        (PUSH_COUNT_MAX as u16 + 1).encode(&mut oversized);
        for _ in 0..=PUSH_COUNT_MAX {
            identifier(1).encode(&mut oversized);
            0u64.encode(&mut oversized);
            0u8.encode(&mut oversized);
            b""[..].encode(&mut oversized);
        }
        assert_eq!(decode("POST", "/v1/sync/calendar/push", &oversized), None);
    }

    #[test]
    fn a_session_cookie_becomes_the_token_and_its_absence_is_zero() {
        let token = [5u8; TOKEN_LENGTH];
        let config = Config::new();
        let cookie = session::set_cookie(
            &token,
            config.session_lifetime_seconds,
            &config.session_cookie_name,
            &CookiePath::parse("/api").unwrap(),
        );
        let cookie = cookie.split(';').next().unwrap();
        let bytes = format!("GET /v1/session HTTP/1.1\r\nCookie: {cookie}\r\n\r\n").into_bytes();
        assert_eq!(
            Event::decode(&mut &bytes[..], &config.session_cookie_name),
            request(token, Request::Operation(Operation::Check))
        );
        assert_eq!(decode("GET", "/v1/session", &[]), operation(Operation::Check));
    }

    #[test]
    fn a_request_advances_the_input_by_one_frame() {
        let mut bytes = raw_request("GET", "/v1/health", &[], &[]);
        bytes.extend_from_slice(b"NEXT");
        let mut input = &bytes[..];
        assert_eq!(
            Event::decode(&mut input, &Config::new().session_cookie_name),
            request(NO_TOKEN, Request::Health)
        );
        assert_eq!(input, b"NEXT");
    }
}
