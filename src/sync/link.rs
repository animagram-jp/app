use alloc::{format, string::String, vec::Vec};
use core::{
    mem,
    ops::Range,
    option::Option::{self, None, Some},
    primitive::{bool, str, u32, u64, usize},
    result::Result::{Err, Ok},
};

use crate::{
    Language,
    event::{Response, STATUS_OK, STATUS_UNAUTHORIZED},
    file_store::{FileStore, FileStoreError},
    host::{Command, Method, VisibilityState},
    object::{Identifier, Merger},
    sync::{Codec, Dispatch, Replica, Request, Standing},
};

pub const POLL_INTERVAL_IN_MS: u32 = 60_000;
pub const RESPONSE_LIMIT_IN_MS: u32 = 30_000;
pub const REQUESTS: Range<u32> = 1 << 31..(1 << 31) + (1 << 16);

#[cfg(feature = "meet")]
const _: () = assert!(crate::meet::FETCH_REQUESTS.end <= REQUESTS.start);
#[cfg(feature = "vault")]
const _: () = assert!(REQUESTS.end <= crate::event::WRAPPER_REQUEST);

pub struct Context<'a, S, C> {
    pub store:     &'a mut S,
    pub user:      Identifier,
    pub codec:     C,
    pub merge:     Merger,
    pub editing:   bool,
    pub now_in_ms: u64,
}

#[derive(Debug, PartialEq)]
pub enum Notice {
    Changed,
    Settled,
    Blocked { count: usize, grown: bool },
    Failed,
    Unauthorized,
    Expired,
    Stranger(Identifier),
    Store(FileStoreError),
}

impl Notice {
    /// ```
    /// # use app::{Language, sync::link::Notice};
    /// let blocked = |grown| Notice::Blocked { count: 2, grown };
    /// assert_eq!(blocked(true).display(Language::Ja), Some("2件を同期できません".into()));
    /// assert_eq!(blocked(false).display(Language::Ja), None);
    /// ```
    pub fn display(&self, language: Language) -> Option<String> {
        match (self, language) {
            (Self::Blocked { count, grown: true }, Language::En(_)) => {
                Some(format!("Cannot sync: {count}"))
            }
            (Self::Blocked { count, grown: true }, Language::Ja) => {
                Some(format!("{count}件を同期できません"))
            }
            (Self::Expired, Language::En(_)) => Some(String::from("Log in to sync")),
            (Self::Expired, Language::Ja) => Some(String::from("同期するにはログインが必要です")),
            _ => None,
        }
    }
}

struct Flight {
    request: Request,
    sent:    u64,
}

pub struct Link {
    name:     &'static str,
    replica:  Replica,
    flight:   Option<Flight>,
    current:  u32,
    standing: Option<Standing>,
    blocked:  usize,
    deferred: bool,
    renewing: bool,
    visible:  bool,
}

impl Link {
    pub const fn new(name: &'static str) -> Self {
        Self {
            name,
            replica: Replica::new(),
            flight: None,
            current: REQUESTS.start,
            standing: None,
            blocked: 0,
            deferred: false,
            renewing: false,
            visible: true,
        }
    }

    pub const fn standing(&self) -> Option<Standing> {
        self.standing
    }

    pub const fn deferred(&self) -> bool {
        self.deferred
    }

    pub fn await_login(&mut self) -> Option<Vec<Command>> {
        if self.renewing {
            return None;
        }
        let mut output = (Vec::new(), Vec::new());
        self.renewing = true;
        self.poll(&mut output);
        Some(output.1)
    }

    pub fn stop(&mut self) {
        self.advance();
        *self = Self { current: self.current, visible: self.visible, ..Self::new(self.name) };
    }

    pub fn start<S: FileStore, C: Codec>(
        &mut self,
        context: Option<Context<'_, S, C>>,
    ) -> (Vec<Notice>, Vec<Command>) {
        let mut output = (Vec::new(), Vec::new());
        match context {
            Some(mut context) => self.send(&mut context, &mut output),
            None if self.renewing => self.renew(&mut output),
            None => {}
        }
        output
    }

    pub fn resume<S: FileStore, C: Codec>(
        &mut self,
        context: Option<Context<'_, S, C>>,
    ) -> (Vec<Notice>, Vec<Command>) {
        match context {
            Some(context) if self.deferred && !context.editing => self.start(Some(context)),
            _ => (Vec::new(), Vec::new()),
        }
    }

    pub fn reset<S: FileStore, C: Codec>(
        &mut self,
        context: Context<'_, S, C>,
    ) -> (Vec<Notice>, Vec<Command>) {
        self.stop();
        match self.replica.reset(context.store, context.user) {
            Ok(_) => self.start(Some(context)),
            Err(error) => (Vec::from([Notice::Store(error)]), Vec::new()),
        }
    }

    pub fn process_attached<S: FileStore, C: Codec>(
        &mut self,
        context: Option<Context<'_, S, C>>,
    ) -> (Vec<Notice>, Vec<Command>) {
        let renewing = self.renewing;
        self.stop();
        self.renewing = renewing;
        self.start(context)
    }

    pub fn process_visibility<S: FileStore, C: Codec>(
        &mut self,
        state: VisibilityState,
        context: Option<Context<'_, S, C>>,
    ) -> (Vec<Notice>, Vec<Command>) {
        self.visible = state == VisibilityState::Visible;
        if self.visible { self.start(context) } else { (Vec::new(), Vec::new()) }
    }

    pub fn process_timeout<S: FileStore, C: Codec>(
        &mut self,
        request: u32,
        context: Option<Context<'_, S, C>>,
    ) -> Option<(Vec<Notice>, Vec<Command>)> {
        if !REQUESTS.contains(&request) {
            return None;
        }
        let mut output = (Vec::new(), Vec::new());
        if request == self.current {
            if self.flight.take().is_some() {
                self.fail(&mut output);
            } else if self.visible {
                return Some(self.start(context));
            }
        }
        Some(output)
    }

    pub fn process_response<S: FileStore, C: Codec>(
        &mut self,
        response: &Response,
        context: Option<Context<'_, S, C>>,
    ) -> Option<(Vec<Notice>, Vec<Command>)> {
        if !REQUESTS.contains(&response.request) {
            return None;
        }
        let mut output = (Vec::new(), Vec::new());
        if response.request != self.current {
            return Some(output);
        }
        let Some(Flight { request, .. }) = self.flight.take() else {
            return Some(output);
        };
        match (response.status, context) {
            (STATUS_OK, Some(context)) => {
                self.renewing = false;
                self.receive(&request, &response.body, context, &mut output);
            }
            (STATUS_UNAUTHORIZED, _) => {
                self.standing = None;
                if mem::replace(&mut self.renewing, true) {
                    self.stop();
                    output.0.push(Notice::Expired);
                } else {
                    self.renew(&mut output);
                }
            }
            _ => self.fail(&mut output),
        }
        Some(output)
    }

    fn send<S: FileStore, C: Codec>(
        &mut self,
        context: &mut Context<'_, S, C>,
        (notices, commands): &mut (Vec<Notice>, Vec<Command>),
    ) {
        let now_in_ms = context.now_in_ms;
        if self.flight.as_ref().is_some_and(|flight| {
            now_in_ms.saturating_sub(flight.sent) < u64::from(RESPONSE_LIMIT_IN_MS)
        }) {
            return;
        }
        self.flight = None;
        self.deferred = context.editing;
        if context.editing {
            return;
        }
        match self.replica.request(context.store, context.user, &mut context.codec) {
            Ok(Dispatch::Send(request)) => {
                self.advance();
                let action = match request {
                    Request::Pull { .. } => "pull",
                    Request::Push { .. } => "push",
                };
                commands.push(Command::Fetch {
                    request: self.current,
                    method:  Method::Post,
                    path:    format!("/api/v1/sync/{}/{action}", self.name),
                    body:    request.body(),
                });
                commands.push(self.timeout(RESPONSE_LIMIT_IN_MS));
                self.flight = Some(Flight { request, sent: now_in_ms });
            }
            Ok(Dispatch::Unsaved) => {}
            Ok(Dispatch::Stranger(user)) => notices.push(Notice::Stranger(user)),
            Err(error) => {
                self.standing = None;
                notices.push(Notice::Store(error));
            }
        }
    }

    fn receive<S: FileStore, C: Codec>(
        &mut self,
        request: &Request,
        body: &[u8],
        mut context: Context<'_, S, C>,
        output: &mut (Vec<Notice>, Vec<Command>),
    ) {
        if context.editing {
            self.deferred = true;
            return;
        }
        let Context { store, user, codec, merge, now_in_ms, .. } = &mut context;
        let merge = &mut |ancestor: Option<&[u8]>, local: Option<&[u8]>, remote: Option<&[u8]>| {
            merge(ancestor, local, remote, *now_in_ms).ok()
        };
        let answer = match self.replica.respond(*store, *user, request, body, codec, merge) {
            Ok(Some(answer)) => answer,
            Ok(None) => return self.fail(output),
            Err(error) => {
                self.standing = None;
                output.0.push(Notice::Store(error));
                return;
            }
        };
        self.standing = Some(answer.standing);
        if answer.changed {
            output.0.push(Notice::Changed);
        }
        let count = match answer.standing {
            Standing::Unsettled => return self.send(&mut context, output),
            Standing::Blocked => self.replica.blocked(context.store).len(),
            Standing::Settled => 0,
        };
        let grown = count > mem::replace(&mut self.blocked, count);
        output.0.push(match answer.standing {
            Standing::Blocked => Notice::Blocked { count, grown },
            _ => Notice::Settled,
        });
        self.poll(output);
    }

    fn renew(&mut self, output: &mut (Vec<Notice>, Vec<Command>)) {
        output.0.push(Notice::Unauthorized);
        self.poll(output);
    }

    fn fail(&mut self, output: &mut (Vec<Notice>, Vec<Command>)) {
        self.standing = None;
        output.0.push(Notice::Failed);
        self.poll(output);
    }

    fn poll(&mut self, (_, commands): &mut (Vec<Notice>, Vec<Command>)) {
        self.advance();
        commands.push(self.timeout(POLL_INTERVAL_IN_MS));
    }

    const fn advance(&mut self) {
        self.current += 1;
        if self.current == REQUESTS.end {
            self.current = REQUESTS.start;
        }
    }

    const fn timeout(&self, delay_in_ms: u32) -> Command {
        Command::SetTimeout { request: self.current, delay_in_ms }
    }
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
mod tests {
    use alloc::vec;
    use core::cell::Cell;

    use super::*;
    use crate::{
        bit::Zero,
        event::{STATUS_BAD_REQUEST, STATUS_INTERNAL_SERVER_ERROR},
        file_store::{MemoryFile, MemoryStore, cases::FaultInjector},
        object::{Merged, ObjectError},
        server::sync::{Flags, Outcome, Record, encode_pull, encode_push},
    };

    const USER: Identifier = Identifier([200; 16]);
    const EPOCH: u64 = 9;

    #[derive(Clone, Copy)]
    struct Plain;

    impl Codec for Plain {
        fn seal(&mut self, _: &Identifier, content: &[u8]) -> Option<Vec<u8>> {
            Some(content.to_vec())
        }

        fn open(&mut self, _: &Identifier, ciphertext: &[u8]) -> Option<Vec<u8>> {
            (!ciphertext.is_empty()).then(|| ciphertext.to_vec())
        }
    }

    const REFUSE: Merger = |_, _, _, _| Err(ObjectError::Merge);

    type Output = (Vec<Notice>, Vec<Command>);

    struct Device<S> {
        link:    Link,
        store:   S,
        editing: bool,
        now:     u64,
    }

    impl Device<MemoryStore> {
        fn new() -> Self {
            Self::with(MemoryStore::new((MemoryFile::new(), MemoryFile::new())).unwrap())
        }

        fn joined() -> Self {
            let mut device = Self::new();
            let output = device.start();
            let output = device.answer(&output, STATUS_OK, encode_pull(EPOCH, 0, &[], false));
            assert_eq!(output.0, [Notice::Settled]);
            device
        }
    }

    impl<S: FileStore> Device<S> {
        fn with(store: S) -> Self {
            Self { link: Link::new("calendar"), store, editing: false, now: 1_000 }
        }

        fn call<T>(
            &mut self,
            process: impl FnOnce(&mut Link, Option<Context<'_, S, Plain>>) -> T,
        ) -> T {
            let Self { link, store, editing, now } = self;
            let context = Context {
                store,
                user: USER,
                codec: Plain,
                merge: REFUSE,
                editing: *editing,
                now_in_ms: *now,
            };
            process(link, Some(context))
        }

        fn start(&mut self) -> Output {
            self.call(Link::start)
        }

        fn timeout(&mut self, request: u32) -> Output {
            self.call(|link, context| link.process_timeout(request, context)).unwrap()
        }

        fn answer(&mut self, output: &Output, status: u16, body: Vec<u8>) -> Output {
            let response = Response { request: fetch(output).0, status, body };
            self.call(|link, context| link.process_response(&response, context)).unwrap()
        }

        fn set(&mut self, number: u8, payload: &[u8]) {
            let id = self.store.issue_id();
            self.store.set(id, content(number, payload));
        }
    }

    fn absent() -> Option<Context<'static, MemoryStore, Plain>> {
        None
    }

    fn content(number: u8, payload: &[u8]) -> Vec<u8> {
        [&[1], &[number; 16][..], payload].concat()
    }

    fn record(number: u8, version: u64) -> Record {
        Record {
            identifier: Identifier([number; 16]),
            version,
            flags: Flags::ZERO,
            ciphertext: content(number, b"remote"),
        }
    }

    fn fetch(output: &Output) -> (u32, String) {
        match &output.1[..] {
            [
                Command::Fetch { request, method: Method::Post, path, .. },
                Command::SetTimeout { request: limit, delay_in_ms: RESPONSE_LIMIT_IN_MS },
            ] => {
                assert_eq!(request, limit);
                (*request, path.clone())
            }
            commands => panic!("{commands:?}"),
        }
    }

    fn poll(output: &Output) -> u32 {
        match output.1[..] {
            [Command::SetTimeout { request, delay_in_ms: POLL_INTERVAL_IN_MS }] => request,
            ref commands => panic!("{commands:?}"),
        }
    }

    const NOTHING: Output = (Vec::new(), Vec::new());

    #[test]
    fn an_exchange_goes_on_until_it_settles_and_is_repeated_by_the_poll() {
        let mut device = Device::new();
        device.set(1, b"local");
        device.store.save().unwrap();
        let output = device.start();
        assert_eq!(
            (&output.0[..], fetch(&output).1),
            (&[][..], "/api/v1/sync/calendar/pull".into())
        );
        assert_eq!(device.start(), NOTHING);

        let body = encode_pull(EPOCH, 1, &[record(2, 1)], false);
        let output = device.answer(&output, STATUS_OK, body);
        assert_eq!(output.0, [Notice::Changed]);
        assert_eq!(fetch(&output).1, "/api/v1/sync/calendar/push");
        assert_eq!(device.link.standing(), Some(Standing::Unsettled));

        let body = encode_push(EPOCH, 2, &[Outcome::Accepted(2)]);
        let output = device.answer(&output, STATUS_OK, body);
        assert_eq!(
            (&output.0[..], fetch(&output).1),
            (&[][..], "/api/v1/sync/calendar/pull".into())
        );

        let body = encode_pull(EPOCH, 2, &[], false);
        let output = device.answer(&output, STATUS_OK, body);
        assert_eq!(output.0, [Notice::Settled]);
        assert_eq!(device.link.standing(), Some(Standing::Settled));
        let request = poll(&output);
        assert_eq!(fetch(&device.timeout(request)).1, "/api/v1/sync/calendar/pull");
        assert_eq!(device.link.standing(), Some(Standing::Settled));
    }

    #[test]
    fn nothing_is_sent_without_a_context_or_with_an_unsaved_edit() {
        let mut device = Device::joined();
        assert_eq!(device.link.start(absent()), NOTHING);
        device.set(1, b"local");
        assert_eq!(device.start(), NOTHING);
        assert_eq!(device.call(Link::resume), NOTHING);
        device.store.save().unwrap();
        assert_eq!(fetch(&device.start()).1, "/api/v1/sync/calendar/push");
    }

    #[test]
    fn an_exchange_met_by_editing_is_put_off_until_the_editing_ends() {
        for answered in [false, true] {
            let mut device = Device::joined();
            assert_eq!(device.call(Link::resume), NOTHING);
            if answered {
                let output = device.start();
                device.editing = true;
                let body = encode_pull(EPOCH, 1, &[record(1, 1)], false);
                assert_eq!(device.answer(&output, STATUS_OK, body), NOTHING);
                assert_eq!(device.store.range(0, u32::MAX).count(), 1);
            } else {
                device.editing = true;
                assert_eq!(device.start(), NOTHING);
            }
            assert_eq!(device.call(Link::resume), NOTHING);
            device.editing = false;
            assert_eq!(device.link.resume(absent()), NOTHING);
            let output = device.call(Link::resume);
            let body = encode_pull(EPOCH, 1, &[record(1, 1)], false);
            let output = device.answer(&output, STATUS_OK, body);
            assert_eq!(output.0, [Notice::Changed, Notice::Settled]);
            assert_eq!(device.call(Link::resume), NOTHING);
        }
    }

    #[test]
    fn a_failure_waits_for_the_poll() {
        let answers = [
            Some((0, Vec::new())),
            Some((STATUS_BAD_REQUEST, Vec::new())),
            Some((STATUS_INTERNAL_SERVER_ERROR, Vec::new())),
            Some((STATUS_OK, vec![1, 2, 3])),
            None,
        ];
        for answer in answers {
            let mut device = Device::joined();
            let sent = device.start();
            let output = match answer {
                Some((status, body)) => device.answer(&sent, status, body),
                None => device.timeout(fetch(&sent).0),
            };
            assert_eq!(output.0, [Notice::Failed]);
            assert_eq!(device.link.standing(), None);
            let body = encode_pull(EPOCH, 1, &[record(1, 1)], false);
            assert_eq!(device.answer(&sent, STATUS_OK, body), NOTHING);
            assert_eq!(device.timeout(fetch(&sent).0), NOTHING);
            fetch(&device.timeout(poll(&output)));
        }
    }

    #[test]
    fn an_exchange_that_is_not_answered_in_time_is_replaced_when_another_starts() {
        let mut device = Device::joined();
        let lost = device.start();
        device.now += u64::from(RESPONSE_LIMIT_IN_MS) - 1;
        assert_eq!(device.start(), NOTHING);
        device.now += 1;
        let output = device.start();
        assert_ne!(fetch(&output).0, fetch(&lost).0);
        assert_eq!(device.answer(&lost, 0, Vec::new()), NOTHING);
        assert_eq!(device.timeout(fetch(&lost).0), NOTHING);
        let body = encode_pull(EPOCH, 0, &[], false);
        assert_eq!(device.answer(&output, STATUS_OK, body).0, [Notice::Settled]);
    }

    #[test]
    fn a_rejected_session_is_renewed_once_and_asked_for_until_there_is_one() {
        let mut device = Device::joined();
        let sent = device.start();
        let output = device.answer(&sent, STATUS_UNAUTHORIZED, Vec::new());
        assert_eq!((&output.0[..], device.link.standing()), (&[Notice::Unauthorized][..], None));
        let request = poll(&output);
        let output = device.link.process_timeout(request, absent()).unwrap();
        assert_eq!(output.0, [Notice::Unauthorized]);
        poll(&output);
        let output = device.link.start(absent());
        assert_eq!(output.0, [Notice::Unauthorized]);
        poll(&output);

        let sent = device.start();
        let output = device.answer(&sent, STATUS_UNAUTHORIZED, Vec::new());
        assert_eq!(output, (vec![Notice::Expired], vec![]));
        assert_eq!(device.link.start(absent()), NOTHING);

        let sent = device.start();
        let output = device.answer(&sent, STATUS_UNAUTHORIZED, Vec::new());
        assert_eq!(output.0, [Notice::Unauthorized]);
        let sent = device.start();
        device.answer(&sent, STATUS_OK, encode_pull(EPOCH, 0, &[], false));
        let sent = device.start();
        let output = device.answer(&sent, STATUS_UNAUTHORIZED, Vec::new());
        assert_eq!(output.0, [Notice::Unauthorized]);
    }

    #[test]
    fn a_merge_takes_the_time_of_the_exchange() {
        let content = |payload: &[u8]| [&[1], &[1; 16][..], payload].concat();
        let mut device = Device::joined();
        let id = device.store.issue_id();
        device.store.set(id, content(b"a"));
        device.store.save().unwrap();
        let sent = device.start();
        device.now = 5_000;
        let conflict = Outcome::Conflict(Record {
            identifier: Identifier([1; 16]),
            version:    1,
            flags:      Flags::ZERO,
            ciphertext: content(b"b"),
        });
        let body = encode_push(EPOCH, 1, &[conflict]);
        let response = Response { request: fetch(&sent).0, status: STATUS_OK, body };
        device.call(|link, context| {
            let merge: Merger = |_, local, _, now_in_ms| {
                let record = [local.unwrap(), &now_in_ms.to_le_bytes()].concat();
                Ok(Merged { record: Some(record), conflict: None })
            };
            link.process_response(&response, context.map(|context| Context { merge, ..context }))
        });
        let merged = [content(b"a"), 5_000u64.to_le_bytes().to_vec()].concat();
        assert_eq!(device.store.get(id), Some(&merged[..]));
    }

    #[test]
    fn a_store_of_another_user_is_not_sent_until_it_is_reset() {
        let mut device = Device::joined();
        let mut call = |reset: bool| {
            let Device { link, store, .. } = &mut device;
            let user = Identifier([201; 16]);
            let context =
                Context { store, user, codec: Plain, merge: REFUSE, editing: false, now_in_ms: 0 };
            if reset { link.reset(context) } else { link.start(Some(context)) }
        };
        assert_eq!(call(false), (vec![Notice::Stranger(USER)], vec![]));
        let output = call(true);
        assert_eq!(
            (&output.0[..], fetch(&output).1),
            (&[][..], "/api/v1/sync/calendar/pull".into())
        );
    }

    #[test]
    fn a_blocked_record_is_reported_as_grown_only_when_there_are_more() {
        let mut device = Device::joined();
        let sealed = |number, version| Record { ciphertext: vec![], ..record(number, version) };
        let pages = [
            (vec![sealed(1, 1)], 1, true),
            (vec![], 1, false),
            (vec![sealed(2, 2), sealed(3, 3)], 3, true),
            (vec![record(1, 4)], 2, false),
            (vec![sealed(4, 5)], 3, true),
        ];
        let mut head = 0;
        for (page, count, grown) in pages {
            head += page.len() as u64;
            let sent = device.start();
            let output = device.answer(&sent, STATUS_OK, encode_pull(EPOCH, head, &page, false));
            assert_eq!(output.0.last(), Some(&Notice::Blocked { count, grown }), "{head}");
            assert_eq!(device.link.standing(), Some(Standing::Blocked));
            poll(&output);
        }
    }

    #[test]
    fn a_store_that_fails_stops_the_exchange_without_a_poll() {
        for pushed in [false, true] {
            let store = FaultInjector::<MemoryStore>::new((MemoryFile::new(), MemoryFile::new()));
            let mut device = Device::with(store.unwrap());
            let sent = device.start();
            let output = if pushed {
                device.answer(&sent, STATUS_OK, encode_pull(EPOCH, 0, &[], false));
                device.set(1, b"local");
                device.store.save().unwrap();
                fail(&device.store.fail_flushes_of);
                device.start()
            } else {
                fail(&device.store.fail_flushes_of);
                device.answer(&sent, STATUS_OK, encode_pull(EPOCH, 0, &[], false))
            };
            assert!(matches!(output.0[..], [Notice::Store(_)]), "{:?}", output.0);
            assert_eq!((output.1, device.link.standing()), (vec![], None));
            device.store.fail_flushes_of.set(None);
            fetch(&device.start());
        }
    }

    fn fail(flushes: &Cell<Option<&'static str>>) {
        flushes.set(Some("log"));
    }

    #[test]
    fn a_hidden_page_does_not_poll_and_starts_when_it_is_shown() {
        let mut device = Device::joined();
        let sent = device.start();
        let hidden =
            device.call(|link, context| link.process_visibility(VisibilityState::Hidden, context));
        assert_eq!(hidden, NOTHING);
        let output = device.answer(&sent, STATUS_OK, encode_pull(EPOCH, 0, &[], false));
        assert_eq!(device.timeout(poll(&output)), NOTHING);
        device.link.stop();
        assert_eq!(device.timeout(device.link.current), NOTHING);
        let shown =
            device.call(|link, context| link.process_visibility(VisibilityState::Visible, context));
        fetch(&shown);
    }

    #[test]
    fn a_link_that_stopped_ignores_what_it_had_sent() {
        let mut device = Device::joined();
        let sent = device.start();
        device.link.stop();
        let body = encode_pull(EPOCH, 1, &[record(1, 1)], false);
        assert_eq!(device.answer(&sent, STATUS_OK, body), NOTHING);
        assert_eq!(device.timeout(fetch(&sent).0), NOTHING);
        assert_eq!(device.link.standing(), None);
        assert_ne!(fetch(&device.start()).0, fetch(&sent).0);
    }

    #[test]
    fn a_store_attached_again_starts_anew_and_still_asks_for_a_session() {
        let mut device = Device::joined();
        let sent = device.start();
        let output = device.call(Link::process_attached);
        assert_ne!(fetch(&output).0, fetch(&sent).0);
        assert_eq!(device.link.standing(), None);
        device.answer(&output, STATUS_UNAUTHORIZED, Vec::new());
        assert_eq!(device.link.process_attached(absent()).0, [Notice::Unauthorized]);
        device.link.stop();
        assert_eq!(device.link.process_attached(absent()), NOTHING);
    }

    #[test]
    fn requests_of_others_are_left_to_them_and_the_numbers_go_around() {
        let mut device = Device::joined();
        for request in [0, REQUESTS.start - 1, REQUESTS.end, u32::MAX] {
            let response = Response { request, status: STATUS_OK, body: Vec::new() };
            assert_eq!(device.link.process_response(&response, absent()), None);
            assert_eq!(device.link.process_timeout(request, absent()), None);
        }
        device.link.current = REQUESTS.end - 1;
        assert_eq!(fetch(&device.start()).0, REQUESTS.start);
    }
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
mod simulation {
    use alloc::{collections::BTreeMap, string::String};

    use super::*;
    use crate::{
        Input, Rng,
        event::STATUS_INTERNAL_SERVER_ERROR,
        file_store::{MemoryFile, MemoryStore, duplicate},
        object::{Merged, ObjectError, identify},
        server::sync::{Collection, Entry, PULL_SIZE_MAX},
        sync::is_state,
    };

    const USER: Identifier = Identifier([200; 16]);
    const DEVICES: usize = 3;
    const IDENTIFIERS: usize = 4;
    const FIELDS: usize = 2;
    const CHAOS_IN_MS: u64 = 1_200_000;
    const QUIET_IN_MS: u64 = 400_000;

    type Fields = [u32; FIELDS];
    type View = BTreeMap<Identifier, Fields>;

    #[derive(Clone, Copy)]
    struct Mask;

    fn encode(identifier: Identifier, fields: Fields) -> Vec<u8> {
        let mut bytes = [&[1], &identifier.0[..]].concat();
        bytes.extend(fields.iter().flat_map(|field| field.to_le_bytes()));
        bytes
    }

    fn decode(bytes: &[u8]) -> Fields {
        let mut fields = bytes[17..].chunks(4).map(|field| field.try_into().unwrap());
        [(); FIELDS].map(|()| u32::from_le_bytes(fields.next().unwrap()))
    }

    fn merge(
        ancestor: Option<&[u8]>,
        local: Option<&[u8]>,
        remote: Option<&[u8]>,
        _: u64,
    ) -> Result<Merged, ObjectError> {
        let (Some(local), Some(remote)) = (local, remote) else { return Err(ObjectError::Merge) };
        let ancestor = ancestor.map(decode);
        let (ours, theirs) = (decode(local), decode(remote));
        let mut fields = theirs;
        for (index, field) in fields.iter_mut().enumerate() {
            match ancestor.map(|fields| fields[index]) {
                Some(old) if old == ours[index] => {}
                Some(old) if old == theirs[index] => *field = ours[index],
                _ => *field = ours[index].max(theirs[index]),
            }
        }
        let identifier = identify(local).ok_or(ObjectError::Merge)?;
        Ok(Merged { record: Some(encode(identifier, fields)), conflict: None })
    }

    impl Codec for Mask {
        fn seal(&mut self, _: &Identifier, content: &[u8]) -> Option<Vec<u8>> {
            Some(content.iter().map(|byte| byte ^ 0xA5).collect())
        }

        fn open(&mut self, identifier: &Identifier, ciphertext: &[u8]) -> Option<Vec<u8>> {
            self.seal(identifier, ciphertext)
        }
    }

    fn view(store: &MemoryStore) -> View {
        store
            .range(0, u32::MAX)
            .filter(|(_, bytes)| !is_state(bytes))
            .map(|(_, bytes)| (identify(bytes).unwrap(), decode(bytes)))
            .collect()
    }

    enum Step {
        Act { device: usize },
        Close { device: usize },
        Attach { device: usize },
        Unlock { device: usize },
        Calm { device: usize },
        Revoke { device: usize },
        Arrive { device: usize, request: u32, path: String, body: Vec<u8> },
        Answer { device: usize, response: Response },
        Login { device: usize },
        Admitted { device: usize },
        Timeout { device: usize, request: u32 },
    }

    #[derive(Clone, Copy)]
    struct Form {
        identifier: Identifier,
        fields:     Fields,
    }

    struct Device {
        link:    Link,
        handles: (MemoryFile, MemoryFile),
        store:   Option<MemoryStore>,
        session: bool,
        cookie:  bool,
        visible: bool,
        form:    Option<Form>,
        view:    View,
        synced:  bool,
    }

    struct World {
        rng:        Rng,
        now:        u64,
        order:      u64,
        serial:     u32,
        steps:      BTreeMap<(u64, u64), Step>,
        devices:    Vec<Device>,
        collection: Collection<MemoryStore>,
        greatest:   View,
        counts:     BTreeMap<&'static str, usize>,
    }

    impl World {
        fn new(seed: u64) -> Self {
            let store = MemoryStore::new((MemoryFile::new(), MemoryFile::new())).unwrap();
            let mut world = Self {
                rng:        Rng::new(seed),
                now:        0,
                order:      0,
                serial:     0,
                steps:      BTreeMap::new(),
                devices:    Vec::new(),
                collection: Collection::new(store).unwrap(),
                greatest:   View::new(),
                counts:     BTreeMap::new(),
            };
            for device in 0..DEVICES {
                let handles = (MemoryFile::new(), MemoryFile::new());
                world.devices.push(Device {
                    link: Link::new("memo"),
                    store: Some(MemoryStore::new(handles.clone()).unwrap()),
                    handles,
                    session: false,
                    cookie: false,
                    visible: true,
                    form: None,
                    view: View::new(),
                    synced: false,
                });
                world.schedule(0, Step::Act { device });
                world.schedule(0, Step::Unlock { device });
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

        fn call(
            &mut self,
            device: usize,
            process: impl FnOnce(
                &mut Link,
                Option<Context<'_, MemoryStore, Mask>>,
            ) -> (Vec<Notice>, Vec<Command>),
        ) {
            let Device { link, store, session, form, .. } = &mut self.devices[device];
            let context = store.as_mut().filter(|_| *session).map(|store| Context {
                store,
                user: USER,
                codec: Mask,
                merge,
                editing: form.is_some(),
                now_in_ms: self.now,
            });
            let (notices, commands) = process(link, context);
            for notice in notices {
                self.notice(device, notice);
            }
            for command in commands {
                self.execute(device, command);
            }
        }

        fn notice(&mut self, device: usize, notice: Notice) {
            let entry = &mut self.devices[device];
            match notice {
                Notice::Changed => {
                    assert!(entry.form.is_none());
                    entry.view = view(entry.store.as_ref().unwrap());
                    self.count("changed");
                }
                Notice::Settled => {
                    assert!(entry.store.as_ref().unwrap().is_saved());
                    entry.synced = true;
                    self.count("settled");
                }
                Notice::Failed => {
                    entry.synced = false;
                    self.count("failed");
                }
                Notice::Unauthorized => {
                    entry.session = false;
                    entry.synced = false;
                    let delay = self.delay();
                    if !self.lost() {
                        self.schedule(delay, Step::Login { device });
                    }
                    self.count("unauthorized");
                }
                Notice::Expired => {
                    entry.session = false;
                    entry.synced = false;
                    let delay = self.delay();
                    self.schedule(delay, Step::Unlock { device });
                    self.count("expired");
                }
                Notice::Blocked { .. } | Notice::Stranger(_) | Notice::Store(_) => {
                    panic!("{notice:?}")
                }
            }
        }

        fn execute(&mut self, device: usize, command: Command) {
            match command {
                Command::Fetch { request, method: Method::Post, path, body } => {
                    let entry = &self.devices[device];
                    assert!(entry.session && entry.form.is_none());
                    assert!(entry.store.as_ref().unwrap().is_saved());
                    let delay = self.delay();
                    if !self.lost() {
                        self.schedule(delay, Step::Arrive { device, request, path, body });
                    } else if self.rng.chance(50) {
                        let response = Response { request, status: 0, body: Vec::new() };
                        self.schedule(delay, Step::Answer { device, response });
                    }
                }
                Command::SetTimeout { request, delay_in_ms } => {
                    self.schedule(u64::from(delay_in_ms), Step::Timeout { device, request });
                }
                command => panic!("{command:?}"),
            }
        }

        fn arrive(&mut self, device: usize, path: &str, body: &[u8]) -> (u16, Vec<u8>) {
            if !self.devices[device].cookie {
                return (STATUS_UNAUTHORIZED, Vec::new());
            }
            if self.chaos() && self.rng.chance(3) {
                return (STATUS_INTERNAL_SERVER_ERROR, Vec::new());
            }
            let input = &mut &body[..];
            let epoch = u64::decode(input).unwrap();
            let body = match path {
                "/api/v1/sync/memo/pull" => {
                    let budget =
                        if self.rng.chance(50) { PULL_SIZE_MAX } else { 1 + self.rng.below(80) };
                    self.collection.answer_pull(epoch, u64::decode(input).unwrap(), budget)
                }
                "/api/v1/sync/memo/push" => {
                    let entries = Vec::<Entry>::decode(input).unwrap();
                    self.collection.answer_push(epoch, &entries).unwrap()
                }
                path => panic!("{path}"),
            };
            (STATUS_OK, body)
        }

        fn open_form(&mut self, device: usize) {
            let identifier = Identifier([1 + self.rng.below(IDENTIFIERS) as u8; 16]);
            let entry = &mut self.devices[device];
            if entry.store.is_some() && entry.form.is_none() {
                let fields = entry.view.get(&identifier).copied().unwrap_or_default();
                entry.form = Some(Form { identifier, fields });
            }
        }

        fn close_form(&mut self, device: usize) {
            let Some(mut form) = self.devices[device].form.take() else { return };
            if self.devices[device].store.is_some() && self.rng.chance(70) {
                self.serial += 1;
                let index = self.rng.below(FIELDS);
                form.fields[index] = self.serial;
                self.greatest.entry(form.identifier).or_default()[index] = self.serial;
                let entry = &mut self.devices[device];
                let store = entry.store.as_mut().unwrap();
                let id = store
                    .range(0, u32::MAX)
                    .find(|(_, bytes)| !is_state(bytes) && identify(bytes) == Some(form.identifier))
                    .map(|(id, _)| id);
                let id = id.unwrap_or_else(|| store.issue_id());
                store.set(id, encode(form.identifier, form.fields));
                entry.view.insert(form.identifier, form.fields);
                entry.synced = false;
                self.count("edited");
            }
            self.call(device, Link::resume);
        }

        fn save(&mut self, device: usize) {
            let Some(store) = self.devices[device].store.as_mut() else { return };
            if !store.is_saved() {
                store.save().unwrap();
                self.call(device, Link::start);
            }
        }

        fn attach(&mut self, device: usize) {
            let entry = &mut self.devices[device];
            if entry.store.is_some() {
                return;
            }
            entry.handles = duplicate(&entry.handles);
            let store = MemoryStore::new(entry.handles.clone()).unwrap();
            entry.view = view(&store);
            entry.store = Some(store);
            self.call(device, Link::process_attached);
        }

        fn show(&mut self, device: usize, state: VisibilityState) {
            self.devices[device].visible = state == VisibilityState::Visible;
            self.call(device, |link, context| link.process_visibility(state, context));
        }

        fn act(&mut self, device: usize) {
            match self.rng.below(12) {
                0..4 => {
                    self.open_form(device);
                    let delay = 1 + self.rng.below(20_000) as u64;
                    self.schedule(delay, Step::Close { device });
                }
                4..8 => self.save(device),
                8 | 9 => {
                    let state = match self.devices[device].visible {
                        true => VisibilityState::Hidden,
                        false => VisibilityState::Visible,
                    };
                    self.show(device, state);
                }
                10 => {
                    let entry = &mut self.devices[device];
                    if entry.form.is_none() && entry.store.as_ref().is_some_and(FileStore::is_saved)
                    {
                        entry.store = None;
                        self.schedule(5_000, Step::Attach { device });
                    }
                }
                _ => self.schedule(0, Step::Revoke { device }),
            }
        }

        fn run(&mut self, step: Step) {
            match step {
                Step::Act { device } => {
                    if self.chaos() {
                        self.act(device);
                        let delay = 1 + self.rng.below(15_000) as u64;
                        self.schedule(delay, Step::Act { device });
                    }
                }
                Step::Close { device } => self.close_form(device),
                Step::Attach { device } => self.attach(device),
                Step::Revoke { device } => self.devices[device].cookie = false,
                Step::Calm { device } => {
                    self.attach(device);
                    self.close_form(device);
                    self.save(device);
                    self.show(device, VisibilityState::Visible);
                }
                Step::Unlock { device } | Step::Login { device } => {
                    self.devices[device].cookie = true;
                    let delay = self.delay();
                    self.schedule(delay, Step::Admitted { device });
                }
                Step::Admitted { device } => {
                    self.devices[device].session = true;
                    self.call(device, Link::start);
                }
                Step::Arrive { device, request, path, body } => {
                    let (status, body) = self.arrive(device, &path, &body);
                    let delay = self.delay();
                    if !self.lost() {
                        let response = Response { request, status, body };
                        self.schedule(delay, Step::Answer { device, response });
                    }
                }
                Step::Answer { device, response } => self.call(device, |link, context| {
                    link.process_response(&response, context).unwrap()
                }),
                Step::Timeout { device, request } => self
                    .call(device, |link, context| link.process_timeout(request, context).unwrap()),
            }
        }
    }

    #[test]
    fn every_device_shows_the_last_edit_of_every_field_once_the_world_is_quiet() {
        let mut counts = BTreeMap::new();
        for seed in 0..200 {
            let mut world = World::new(seed);
            while let Some(((now, _), step)) = world.steps.pop_first() {
                if now > CHAOS_IN_MS + QUIET_IN_MS {
                    break;
                }
                world.now = now;
                world.run(step);
            }
            for (index, device) in world.devices.iter().enumerate() {
                let store = device.store.as_ref().unwrap();
                assert_eq!(view(store), world.greatest, "seed {seed} device {index}");
                assert_eq!(device.view, world.greatest, "seed {seed} device {index}");
                assert!(device.synced && store.is_saved(), "seed {seed} device {index}");
                assert_eq!(device.link.standing(), Some(Standing::Settled));
            }
            for (name, count) in world.counts {
                *counts.entry(name).or_insert(0) += count;
            }
        }
        for name in ["changed", "settled", "failed", "unauthorized", "expired", "edited"] {
            assert!(counts.get(name).is_some_and(|count| *count > 100), "{name}: {counts:?}");
        }
    }
}
