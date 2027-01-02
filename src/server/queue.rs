use alloc::{collections::VecDeque, vec, vec::Vec};
use core::{
    iter::Extend,
    mem,
    option::Option::Some,
    primitive::{u8, u64},
    result::Result::{Err, Ok},
};

use crate::{
    Error, FrameError,
    file_store::FileStore,
    server::{
        event::{Event, Request},
        handler::Handler,
        host::Command,
        session,
    },
};

pub struct Queue<S: FileStore> {
    events:   VecDeque<Event>,
    handler:  Handler<S>,
    commands: Vec<Command>,
}

impl<S: FileStore> Queue<S> {
    pub fn new(handler: Handler<S>) -> Self {
        Self { events: VecDeque::new(), handler, commands: Vec::new() }
    }

    fn dispatch(&mut self, now: u64, event: Event) -> (Vec<Event>, Vec<Command>) {
        let Self { handler, .. } = self;

        match event {
            Event::Request { cookie, request } => match request {
                Request::Health => handler.process_health(now),
                Request::Activate { email, credential, wrapped_root } => {
                    handler.process_activate(now, &email, &credential, &wrapped_root)
                }
                Request::Issue { credential } => handler.process_issue(now, &credential),
                Request::Revoke => handler.process_revoke(&cookie),
                Request::Session(request) => handler.admit(now, &cookie, request),
            },
            Event::Session { session, request } => match request {
                session::Request::Check => handler.process_check(),
                session::Request::ChangePassword { current_key, next_key, wrapped_root } => handler
                    .process_change_password(
                        now,
                        session.user,
                        &current_key,
                        &next_key,
                        &wrapped_root,
                    ),
                session::Request::AddWrapper { credential, wrapped_root } => {
                    handler.process_add_wrapper(now, session.user, &credential, &wrapped_root)
                }
                session::Request::Poll => handler.process_poll(now, session.peer),
                session::Request::Signal { target, kind, payload } => {
                    handler.process_signal(now, session.peer, target, kind, payload)
                }
                session::Request::Pull { store, epoch, since } => {
                    handler.process_pull(session.user, &store, epoch, since)
                }
                session::Request::Push { store, epoch, entries } => {
                    handler.process_push(session.user, &store, epoch, &entries)
                }
            },
            Event::Maintain => match handler.maintain(now) {
                Ok(()) => (vec![], vec![]),
                Err(error) => (vec![], vec![Command::Error { error }]),
            },
        }
    }

    pub(crate) fn run(&mut self, now: u64, event: Event) {
        self.events.push_back(event);

        while let Some(event) = self.events.pop_front() {
            let (new_events, new_commands) = self.dispatch(now, event);
            self.events.extend(new_events);
            self.commands.extend(new_commands);
        }
    }

    pub fn process(&mut self, now: u64, frame: &[u8]) {
        let Some(event) = Event::decode(&mut { frame }, &self.handler.config.session_cookie_name)
        else {
            self.commands.push(Command::reject(Error::Frame(FrameError::Decode)));
            return;
        };

        self.run(now, event);
    }

    pub fn take_commands(&mut self) -> Vec<Command> {
        mem::take(&mut self.commands)
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::{String, ToString};
    use core::net::SocketAddr;

    use super::*;
    use crate::{
        Input, Output,
        credential::{self, Key, PROTOCOL},
        file_store::MemoryStore,
        object::Identifier,
        server::{
            account::parse_allowlist,
            handler::Config,
            host,
            http::{Response, raw_request},
            meet,
            sync::{Flags, Status},
        },
    };

    const PEPPER: &[u8] = b"pepper pepper pepper pepper pepper";
    const ROOT: [u8; 72] = [7u8; 72];

    struct Harness {
        queue: Queue<MemoryStore>,
        now:   u64,
    }

    fn header<'a>(response: &'a Response, name: &str) -> Option<&'a str> {
        response.headers.iter().find(|(field, _)| field == name).map(|(_, value)| value.as_str())
    }

    impl Harness {
        fn new() -> Self {
            let handler = Handler::<MemoryStore>::open(
                crate::server::handles,
                100,
                PEPPER.to_vec(),
                parse_allowlist("alice@example.jp\nbob@example.jp\n"),
                Config::new(),
            )
            .unwrap();
            Self { queue: Queue::new(handler), now: 100 }
        }

        fn send(
            &mut self,
            method: &str,
            path: &str,
            headers: &[(&str, &str)],
            body: &[u8],
        ) -> Response {
            self.queue.process(self.now, &raw_request(method, path, headers, body));
            let mut commands = self.queue.take_commands();
            assert_eq!(commands.len(), 1);
            let address = SocketAddr::from(([127, 0, 0, 1], 0));
            let Ok(response) = commands.remove(0).response(&host::Config::new(address)) else {
                panic!("a request answers with a response");
            };
            response
        }

        fn activate(&mut self, email: &str, authentication_key: &Key) -> Response {
            let mut output = Vec::new();
            PROTOCOL.encode(&mut output);
            email.encode(&mut output);
            authentication_key.encode(&mut output);
            ROOT[..].encode(&mut output);
            self.send("PUT", "/v1/account", &[], &output)
        }

        fn issue(&mut self, email: &str, authentication_key: &Key) -> (Response, String) {
            let mut output = Vec::new();
            PROTOCOL.encode(&mut output);
            email.encode(&mut output);
            authentication_key.encode(&mut output);
            let response = self.send("PUT", "/v1/session", &[], &output);
            let cookie = header(&response, "Set-Cookie")
                .map(|value| value.split(';').next().unwrap().to_string())
                .unwrap_or_default();
            (response, cookie)
        }
    }

    fn error_path(response: &Response) -> Vec<u16> {
        let mut input = &response.body[..];
        let depth = u8::decode(&mut input).unwrap();
        (0..depth).map(|_| u16::decode(&mut input).unwrap()).collect()
    }

    #[test]
    fn health_answers_and_unknown_routes_do_not_decode() {
        let mut harness = Harness::new();
        harness.now = 160;
        let response = harness.send("GET", "/v1/health", &[], &[]);
        assert_eq!(response.status, 200);
        let mut input = &response.body[..];
        assert_eq!((u8::decode(&mut input), u64::decode(&mut input)), (Some(1), Some(60)));

        let missing = harness.send("GET", "/v1/nothing", &[], &[]);
        assert_eq!(missing.status, 400);
        assert_eq!(error_path(&missing), [1, 1]);
        assert_eq!(harness.send("POST", "/v1/health", &[], &[]).status, 400);
    }

    #[test]
    fn an_account_activates_issues_and_revokes_a_session() {
        let mut harness = Harness::new();
        let key = credential::authentication_key(&[1u8; 32]);
        let created = harness.activate("alice@example.jp", &key);
        assert_eq!(created.status, 201);
        let user = Identifier::decode(&mut &created.body[..]);
        assert!(user.is_some());
        assert_eq!(harness.activate("alice@example.jp", &key).status, 409);
        assert_eq!(harness.activate("carol@example.jp", &key).status, 403);
        assert_eq!(harness.activate("alice", &key).status, 400);
        assert_eq!(harness.send("PUT", "/v1/account", &[], &[1, 2]).status, 400);

        let (response, cookie) = harness.issue("alice@example.jp", &key);
        assert_eq!(response.status, 200);
        assert!(cookie.starts_with("session="));
        let mut input = &response.body[..];
        assert_eq!((Identifier::decode(&mut input), u16::decode(&mut input)), (user, Some(1)));
        let peer = u64::decode(&mut input).unwrap();
        assert_ne!(peer, 0);
        assert_eq!(<&[u8]>::decode(&mut input), Some(&ROOT[..]));
        assert!(input.is_empty());

        let (wrong, _) = harness.issue("alice@example.jp", &[0u8; 32]);
        assert_eq!(wrong.status, 401);
        let (unknown, _) = harness.issue("nobody@example.jp", &key);
        assert_eq!(unknown.status, 401);
        assert_eq!(error_path(&wrong), error_path(&unknown));
        assert_eq!(wrong.body, unknown.body);

        assert_eq!(harness.send("GET", "/v1/session", &[("Cookie", &cookie)], &[]).status, 204);
        assert_eq!(harness.send("GET", "/v1/session", &[], &[]).status, 401);
        assert_eq!(
            harness.send("GET", "/v1/session", &[("Cookie", "session=00")], &[]).status,
            401
        );

        harness.now += harness.queue.handler.config.session_inactivity_seconds.get();
        assert_eq!(harness.send("GET", "/v1/session", &[("Cookie", &cookie)], &[]).status, 401);

        let (_, cookie) = harness.issue("alice@example.jp", &key);
        let revoked = harness.send("DELETE", "/v1/session", &[("Cookie", &cookie)], &[]);
        assert_eq!(revoked.status, 204);
        assert!(header(&revoked, "Set-Cookie").is_some_and(|value| value.contains("Max-Age=0")));
        assert_eq!(harness.send("DELETE", "/v1/session", &[("Cookie", &cookie)], &[]).status, 401);
        assert_eq!(harness.send("GET", "/v1/session", &[("Cookie", &cookie)], &[]).status, 401);
    }

    #[test]
    fn a_password_change_revokes_every_session() {
        let mut harness = Harness::new();
        let old = credential::authentication_key(&[1u8; 32]);
        let new = credential::authentication_key(&[2u8; 32]);
        harness.activate("bob@example.jp", &old);
        let (_, first) = harness.issue("bob@example.jp", &old);
        let (_, second) = harness.issue("bob@example.jp", &old);

        let mut body = Vec::new();
        old.encode(&mut body);
        new.encode(&mut body);
        [9u8; 72][..].encode(&mut body);
        assert_eq!(harness.send("PUT", "/v1/account/password", &[], &body).status, 401);
        let mut mismatched = Vec::new();
        new.encode(&mut mismatched);
        new.encode(&mut mismatched);
        [9u8; 72][..].encode(&mut mismatched);
        assert_eq!(
            harness.send("PUT", "/v1/account/password", &[("Cookie", &first)], &mismatched).status,
            401
        );
        assert_eq!(
            harness.send("PUT", "/v1/account/password", &[("Cookie", &first)], &body[..10]).status,
            400
        );
        assert_eq!(
            harness.send("PUT", "/v1/account/password", &[("Cookie", &first)], &body).status,
            204
        );

        assert_eq!(harness.send("GET", "/v1/session", &[("Cookie", &first)], &[]).status, 401);
        assert_eq!(harness.send("GET", "/v1/session", &[("Cookie", &second)], &[]).status, 401);
        assert_eq!(harness.issue("bob@example.jp", &old).0.status, 401);
        let (response, _) = harness.issue("bob@example.jp", &new);
        assert_eq!(response.status, 200);
        let mut input = &response.body[..];
        Identifier::decode(&mut input).unwrap();
        u16::decode(&mut input).unwrap();
        u64::decode(&mut input).unwrap();
        assert_eq!(<&[u8]>::decode(&mut input), Some(&[9u8; 72][..]));
    }

    #[test]
    fn a_signal_reaches_only_the_target_peer() {
        let mut harness = Harness::new();
        let key = credential::authentication_key(&[1u8; 32]);
        harness.activate("alice@example.jp", &key);
        harness.activate("bob@example.jp", &key);
        let (alice, alice_cookie) = harness.issue("alice@example.jp", &key);
        let (bob, bob_cookie) = harness.issue("bob@example.jp", &key);
        let peer = |response: &Response| {
            let mut input = &response.body[..];
            Identifier::decode(&mut input).unwrap();
            u16::decode(&mut input).unwrap();
            u64::decode(&mut input).unwrap()
        };
        let (alice_peer, bob_peer) = (peer(&alice), peer(&bob));

        let mut offer = Vec::new();
        bob_peer.encode(&mut offer);
        meet::Kind::Offer.encode(&mut offer);
        b"v=0"[..].encode(&mut offer);
        assert_eq!(harness.send("POST", "/v1/meet/signal", &[], &offer).status, 401);
        assert_eq!(
            harness.send("POST", "/v1/meet/signal", &[("Cookie", &alice_cookie)], &offer).status,
            204
        );
        let mut unknown = Vec::new();
        alice_peer.encode(&mut unknown);
        9u8.encode(&mut unknown);
        b""[..].encode(&mut unknown);
        assert_eq!(
            harness.send("POST", "/v1/meet/signal", &[("Cookie", &alice_cookie)], &unknown).status,
            400
        );

        let empty = harness.send("POST", "/v1/meet/poll", &[("Cookie", &alice_cookie)], &[]);
        assert_eq!(u16::decode(&mut &empty.body[..]), Some(0));
        let polled = harness.send("POST", "/v1/meet/poll", &[("Cookie", &bob_cookie)], &[]);
        assert_eq!(polled.status, 200);
        let mut input = &polled.body[..];
        assert_eq!(u16::decode(&mut input), Some(1));
        assert_eq!(u64::decode(&mut input), Some(alice_peer));
        assert_eq!(u8::decode(&mut input), Some(meet::Kind::Offer as u8));
        assert_eq!(<&[u8]>::decode(&mut input), Some(&b"v=0"[..]));
    }

    #[test]
    fn sync_stores_are_isolated_per_user() {
        let mut harness = Harness::new();
        let key = credential::authentication_key(&[1u8; 32]);
        harness.activate("alice@example.jp", &key);
        harness.activate("bob@example.jp", &key);
        let (_, alice) = harness.issue("alice@example.jp", &key);
        let (_, bob) = harness.issue("bob@example.jp", &key);

        let opened =
            harness.send("POST", "/v1/sync/calendar/pull", &[("Cookie", &alice)], &[0; 16]);
        let epoch = u64::decode(&mut &opened.body[..]).unwrap();
        let mut output = Vec::new();
        epoch.encode(&mut output);
        2u16.encode(&mut output);
        [1u8; 16].encode(&mut output);
        0u64.encode(&mut output);
        0u8.encode(&mut output);
        b"c1"[..].encode(&mut output);
        [2u8; 16].encode(&mut output);
        0u64.encode(&mut output);
        0u8.encode(&mut output);
        b"c2"[..].encode(&mut output);
        let pushed = harness.send("POST", "/v1/sync/calendar/push", &[("Cookie", &alice)], &output);
        assert_eq!(pushed.status, 200);
        let mut input = &pushed.body[..];
        assert_eq!(u64::decode(&mut input), Some(epoch));
        assert_eq!((u64::decode(&mut input), u16::decode(&mut input)), (Some(2), Some(2)));
        assert_eq!(
            (u8::decode(&mut input), u64::decode(&mut input)),
            (Some(Status::Accepted as u8), Some(1))
        );

        let mut output = Vec::new();
        epoch.encode(&mut output);
        1u16.encode(&mut output);
        [1u8; 16].encode(&mut output);
        0u64.encode(&mut output);
        Flags::tombstone().encode(&mut output);
        b""[..].encode(&mut output);
        let conflict =
            harness.send("POST", "/v1/sync/calendar/push", &[("Cookie", &alice)], &output);
        let mut input = &conflict.body[..];
        u64::decode(&mut input).unwrap();
        u64::decode(&mut input).unwrap();
        u16::decode(&mut input).unwrap();
        assert_eq!(
            (
                u8::decode(&mut input),
                u64::decode(&mut input),
                u8::decode(&mut input),
                <&[u8]>::decode(&mut input)
            ),
            (Some(Status::Conflict as u8), Some(1), Some(0), Some(&b"c1"[..]))
        );

        let pulled = harness.send(
            "POST",
            "/v1/sync/calendar/pull",
            &[("Cookie", &alice)],
            &[epoch, 1].map(u64::to_le_bytes).concat(),
        );
        assert_eq!(pulled.status, 200);
        let mut input = &pulled.body[..];
        assert_eq!(u64::decode(&mut input), Some(epoch));
        assert_eq!(
            (u64::decode(&mut input), u8::decode(&mut input), u16::decode(&mut input)),
            (Some(2), Some(0), Some(1))
        );
        assert_eq!(<[u8; 16]>::decode(&mut input), Some([2u8; 16]));

        for (cookie, path) in [(&alice, "/v1/sync/memo/pull"), (&bob, "/v1/sync/calendar/pull")] {
            let pulled = harness.send("POST", path, &[("Cookie", cookie)], &[0; 16]);
            let mut input = &pulled.body[..];
            assert_ne!(u64::decode(&mut input), Some(epoch));
            assert_eq!(
                (u64::decode(&mut input), u8::decode(&mut input), u16::decode(&mut input)),
                (Some(0), Some(0), Some(0))
            );
        }

        assert_eq!(
            harness.send("POST", "/v1/sync/calendar/pull", &[("Cookie", &alice)], &[1]).status,
            400
        );
        assert_eq!(harness.send("POST", "/v1/sync/calendar/push", &[], &[0; 10]).status, 401);
    }
}
