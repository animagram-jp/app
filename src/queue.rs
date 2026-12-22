use alloc::{
    collections::{BTreeMap, VecDeque},
    string::String,
    vec,
    vec::Vec,
};
use core::{
    iter::Extend,
    mem,
    option::Option::{None, Some},
    primitive::{bool, f64, i32, u8, u64},
    sync::atomic::{AtomicBool, Ordering},
};

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::wasm_bindgen;

#[cfg(feature = "calendar")]
use crate::calendar::handler::Handler;
#[cfg(all(feature = "coc7th", not(feature = "calendar")))]
use crate::coc7th::handler::Handler;
#[cfg(feature = "vault")]
use crate::event::{
    CREATE_CREDENTIAL_REQUEST, GET_CREDENTIAL_REQUEST, LOGIN_REQUEST, LOGOUT_REQUEST,
    REGISTER_REQUEST, WRAPPER_REQUEST,
};
#[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
use crate::file_store::Mount;
use crate::{
    ColorScheme, Error, FrameError, Input,
    arena::{ARENA, Ring, flush},
    event::{
        Event, Handler as _, Opened, Response, WindowEvent,
        gesture::{Pointer, Thresholds, detect_device},
        store,
    },
    file_store::{FileStoreError, StoreId},
    host::{Command, ElementEvent, EventType, PointerButton, VisibilityState},
};

#[cfg(all(feature = "file_store", not(test)))]
pub(crate) type Store = crate::file_store::OpfsStore;
#[cfg(not(all(feature = "file_store", not(test))))]
pub(crate) type Store = crate::file_store::MemoryStore;

pub fn now_in_ms() -> u64 {
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now() as u64
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::time::{SystemTime, UNIX_EPOCH};

        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
    }
}

pub static mut QUEUE: Option<Queue> = None;
pub static RUNNING: AtomicBool = AtomicBool::new(true);

#[cfg(any(test, all(target_arch = "wasm32", target_feature = "atomics")))]
pub(crate) struct Timeouts(Vec<(u64, u32)>);

#[cfg(any(test, all(target_arch = "wasm32", target_feature = "atomics")))]
impl Timeouts {
    pub(crate) const fn new() -> Self {
        Self(Vec::new())
    }

    pub(crate) fn hold(&mut self, commands: &mut Vec<Command>, now_in_ms: u64) {
        commands.retain(|command| match *command {
            Command::SetTimeout { request, delay_in_ms } => {
                self.0.push((now_in_ms + u64::from(delay_in_ms), request));
                false
            }
            _ => true,
        });
    }

    pub(crate) fn next_due(&self) -> Option<u64> {
        self.0.iter().map(|(due_in_ms, _)| *due_in_ms).min()
    }

    pub(crate) fn take_due(&mut self, now_in_ms: u64) -> Vec<u32> {
        let mut due: Vec<(u64, u32)> =
            self.0.extract_if(.., |(due_in_ms, _)| *due_in_ms <= now_in_ms).collect();
        due.sort_by_key(|(due_in_ms, _)| *due_in_ms);
        due.into_iter().map(|(_, request)| request).collect()
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub struct Queue {
    pointer:    Pointer,
    thresholds: Thresholds,
    events:     VecDeque<Event>,
    handler:    Handler<Store>,
    commands:   Vec<Command>,
    origin:     Option<ElementEvent>,
    responses:  BTreeMap<u32, Vec<u8>>,
    reopen:     Option<StoreId>,
    awaited:    Option<StoreId>,
    vacant:     Option<StoreId>,
    visibility: VisibilityState,
    #[cfg(any(test, all(target_arch = "wasm32", target_feature = "atomics")))]
    timeouts:   Timeouts,
}

impl Queue {
    pub(crate) fn new(pointer_coarse: bool, handler: Handler<Store>) -> Self {
        Self {
            pointer: Pointer::NONE,
            thresholds: Thresholds::for_device(detect_device(pointer_coarse)),
            events: VecDeque::new(),
            handler,
            commands: Vec::new(),
            origin: None,
            responses: BTreeMap::new(),
            reopen: None,
            awaited: None,
            vacant: None,
            visibility: VisibilityState::Visible,
            #[cfg(any(test, all(target_arch = "wasm32", target_feature = "atomics")))]
            timeouts: Timeouts::new(),
        }
    }

    fn dispatch(&mut self, event: Event) -> (Vec<Event>, Vec<Command>) {
        let Self { handler, pointer, thresholds, origin, responses, .. } = self;

        match event {
            Event::Element(element_event) => {
                if matches!(element_event.event_type, EventType::PointerDown | EventType::PointerUp)
                    && element_event.button() != PointerButton::Main
                {
                    return handler.process_element(&element_event, pointer);
                }
                if element_event.event_type == EventType::PointerDown && !pointer.is_down() {
                    *origin = Some(element_event.clone());
                }
                match pointer.track(
                    &element_event.event_type,
                    element_event.pointer_id,
                    element_event.client_x,
                    element_event.client_y,
                    element_event.time_stamp,
                    thresholds,
                ) {
                    Some(gesture) => (vec![Event::Gesture(gesture)], vec![]),
                    None => match element_event.event_type {
                        EventType::PointerMove
                        | EventType::PointerUp
                        | EventType::PointerCancel => (vec![], vec![]),
                        _ => handler.process_element(&element_event, pointer),
                    },
                }
            }
            Event::Gesture(gesture) => handler.process_gesture(&gesture, pointer, origin.as_ref()),
            Event::Window(WindowEvent::Resize { width_in_px, height_in_px }) => {
                handler.process_resize(width_in_px, height_in_px)
            }
            Event::Window(WindowEvent::Scroll { x_in_px, y_in_px }) => {
                handler.process_scroll(x_in_px, y_in_px)
            }
            Event::Window(WindowEvent::Visibility { state }) => {
                self.visibility = state;
                self.claim();
                self.handler.process_visibility(state)
            }
            Event::Window(WindowEvent::Fullscreen(event)) => handler.process_fullscreen(event),
            Event::VisualViewport(event) => handler.process_visual_viewport(&event),
            Event::ResponseChunk(chunk) => {
                let body = responses.entry(chunk.request).or_default();
                body.extend_from_slice(&chunk.bytes);
                if !chunk.last {
                    return (vec![], vec![]);
                }
                let body = responses.remove(&chunk.request).unwrap_or_default();
                let response = Response { request: chunk.request, status: chunk.status, body };
                (vec![Event::Response(response)], vec![])
            }
            #[cfg(feature = "vault")]
            Event::Response(response)
                if matches!(
                    response.request,
                    LOGIN_REQUEST
                        | LOGOUT_REQUEST
                        | REGISTER_REQUEST
                        | CREATE_CREDENTIAL_REQUEST
                        | GET_CREDENTIAL_REQUEST
                        | WRAPPER_REQUEST
                ) =>
            {
                handler.process_session(&response)
            }
            Event::Response(response) => handler.process_response(&response),
            Event::StoreLost(id) => {
                self.reopen = Some(id);
                handler.process_lost()
            }
            Event::Timeout(request) => handler.process_timeout(request),
            Event::Persistent => handler.process_persistent(),
            Event::BestEffort => handler.process_best_effort(),
            Event::Connection { connection, event } => {
                handler.process_connection(connection, event)
            }
            Event::Vacancy { name } => {
                if self.awaited.is_some_and(|id| store::tenancy(id) == name) {
                    self.vacant = self.awaited.take();
                }
                self.claim();
                (vec![], vec![])
            }
            Event::Window(WindowEvent::PageHide) => {
                RUNNING.store(false, Ordering::Relaxed);
                (vec![], self.handler.close())
            }
        }
    }

    fn claim(&mut self) {
        if self.visibility == VisibilityState::Visible
            && let Some(id) = self.vacant.take()
        {
            self.reopen = Some(id);
        }
    }

    pub(crate) fn run(&mut self, event: Event) {
        self.events.push_back(event);

        while let Some(event) = self.events.pop_front() {
            let (new_events, new_commands) = self.dispatch(event);
            self.events.extend(new_events);
            self.commands.extend(new_commands);
        }
    }

    /// Decode a event frame and dispatch it together with every event
    /// it derives, in FIFO order, appending the resulting commands.
    pub fn process(&mut self, frame: &[u8]) {
        self.handler.now_in_ms = now_in_ms();
        let Some(event) = Event::decode(&mut { frame }) else {
            self.commands.push(Command::Error { error: Error::Frame(FrameError::Decode) });
            return;
        };

        self.run(event);
    }

    #[cfg_attr(
        not(any(test, all(target_arch = "wasm32", target_feature = "atomics"))),
        expect(dead_code, reason = "only `serve_event` drives the reopen flow")
    )]
    pub(crate) fn opened(&mut self, id: StoreId, opened: Opened<Store>) {
        match &opened {
            Ok(_) => self.commands.push(store::occupancy(id)),
            Err(FileStoreError::NoModificationAllowed(_)) => {
                self.awaited = Some(id);
                self.commands.push(store::vacancy(id));
            }
            Err(_) => {}
        }
        let (events, commands) = self.handler.process_opened(opened);
        self.commands.extend(commands);
        for event in events {
            self.run(event);
        }
    }

    #[cfg_attr(
        not(any(test, all(target_arch = "wasm32", target_feature = "atomics"))),
        expect(dead_code, reason = "only `serve_event` drives the reopen flow")
    )]
    pub(crate) fn reopen_wanted(&mut self) -> Option<StoreId> {
        self.reopen.take()
    }

    #[cfg(any(test, all(target_arch = "wasm32", target_feature = "atomics")))]
    pub(crate) fn hold_timeouts(&mut self, now_in_ms: u64) {
        self.timeouts.hold(&mut self.commands, now_in_ms);
    }

    #[cfg(any(test, all(target_arch = "wasm32", target_feature = "atomics")))]
    pub(crate) fn fire_timeouts(&mut self, now_in_ms: u64) {
        for request in self.timeouts.take_due(now_in_ms) {
            self.handler.now_in_ms = now_in_ms;
            self.run(Event::Timeout(request));
        }
    }

    #[cfg(any(test, all(target_arch = "wasm32", target_feature = "atomics")))]
    pub(crate) fn next_timeout(&self) -> Option<u64> {
        self.timeouts.next_due()
    }

    pub fn take_commands(&mut self) -> Vec<Command> {
        #[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
        self.hold_timeouts(now_in_ms());
        mem::take(&mut self.commands)
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
impl Queue {
    pub async fn start(
        pointer_coarse: bool,
        viewport_width_in_px: f64,
        viewport_height_in_px: f64,
        rem_in_px: f64,
        now_in_ms: u64,
        timezone_offset_minutes: i32,
        color_scheme: String,
        query: String,
        visibility_state: u8,
    ) {
        let mut queue = Queue::new(
            pointer_coarse,
            Handler::ready(
                viewport_width_in_px,
                viewport_height_in_px,
                rem_in_px,
                now_in_ms,
                timezone_offset_minutes,
                ColorScheme::from_name(&color_scheme).unwrap_or(ColorScheme::Light),
                query,
            )
            .await,
        );

        queue.visibility = VisibilityState::from(visibility_state);

        let (events, commands) = queue.handler.initial_draw();
        queue.commands.extend(commands);
        for event in events {
            queue.run(event);
        }
        flush(&queue.take_commands());

        RUNNING.store(true, Ordering::Relaxed);
        let slot: *mut Option<Queue> = &raw mut QUEUE;
        // SAFETY: `start` runs once on the single app thread before `process_event` /
        // `serve_event` start reading `QUEUE`, so no other reference exists.
        unsafe { *slot = Some(queue) };
    }
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub fn process_event() {
    let slot: *mut Option<Queue> = &raw mut QUEUE;
    // SAFETY: `QUEUE` is only touched from the single app thread, and the JS event loop
    // calls the exported functions one at a time, so no other reference exists while
    // this one is alive.
    let Some(queue) = (unsafe { (*slot).as_mut() }) else {
        return;
    };
    let processed = ARENA.read_ring(Ring::EVENT, |frame| queue.process(frame));
    if processed.is_some() {
        flush(&queue.take_commands());
    }
}

#[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
pub const REOPEN_INTERVAL_IN_MS: u64 = 250;
#[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
pub const REOPEN_ATTEMPTS: u32 = 40;

#[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
#[wasm_bindgen]
pub async fn serve_event() {
    let mut retry: Option<(StoreId, u32, u64)> = None;
    while RUNNING.load(Ordering::Relaxed) {
        process_event();
        let timeout_due;
        {
            let slot: *mut Option<Queue> = &raw mut QUEUE;
            // SAFETY: same as `process_event`; the reference is dropped before the `await`
            // and taken again after it.
            let (wanted, due) = unsafe { (*slot).as_mut() }.map_or((None, None), |queue| {
                queue.fire_timeouts(now_in_ms());
                flush(&queue.take_commands());
                (queue.reopen_wanted(), queue.next_timeout())
            });
            timeout_due = due;
            if let Some(id) = wanted {
                retry = Some((id, 0, 0));
            }
            if let Some((id, attempts, due_in_ms)) = retry
                && now_in_ms() >= due_in_ms
            {
                match Store::open(id, true).await {
                    Err(FileStoreError::NoModificationAllowed(_)) if attempts < REOPEN_ATTEMPTS => {
                        retry = Some((id, attempts + 1, now_in_ms() + REOPEN_INTERVAL_IN_MS));
                    }
                    opened => {
                        retry = None;
                        // SAFETY: same as above; nothing else borrows `QUEUE` across the `await`.
                        if let Some(queue) = unsafe { (*slot).as_mut() } {
                            queue.opened(id, opened);
                            flush(&queue.take_commands());
                        }
                    }
                }
                continue;
            }
        }
        let write = ARENA.get_write_count(Ring::EVENT);
        if RUNNING.load(Ordering::Relaxed) && ARENA.get_read_count(Ring::EVENT) == write {
            let due = [retry.map(|(_, _, due_in_ms)| due_in_ms), timeout_due];
            let timeout_in_ns =
                due.into_iter().flatten().min().map_or(-1, |due_in_ms| {
                    (due_in_ms.saturating_sub(now_in_ms()) * 1_000_000) as i64
                });
            // SAFETY: `serve_event` only runs in the dedicated worker agent.
            unsafe { ARENA.wait(Ring::EVENT, write, timeout_in_ns) };
        }
    }
    let slot: *mut Option<Queue> = &raw mut QUEUE;
    // SAFETY: same as `process_event`. `QUEUE` holds JS handles of this instance, so it is
    // dropped here, not in the next worker's `Queue::start`.
    drop(unsafe { (*slot).take() });
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;
    #[cfg(feature = "calendar")]
    use std::fs;

    use super::*;
    #[cfg(feature = "calendar")]
    use crate::file_store::{FileStore, MemoryHandles};
    use crate::{
        Output, Rng, VERSION, block_on,
        event::{ResponseChunk, gesture::Gesture},
        file_store::Mount,
        host::{dom, init_js},
    };

    const POINTER_DOWN: u8 = 16;
    const POINTER_UP: u8 = 18;

    fn new_queue() -> Queue {
        Queue::new(
            false,
            block_on(Handler::<Store>::ready(
                0.0,
                0.0,
                16.0,
                0,
                0,
                ColorScheme::Light,
                String::new(),
            )),
        )
    }

    fn section(n: u16) -> dom::Id {
        dom::Id::new(&[(dom::Tag::Main, 0), (dom::Tag::Section, n)])
    }

    fn button_frame(
        event_type: u8,
        id: &dom::Id,
        x: f32,
        pointer_id: u32,
        time: f64,
        button: PointerButton,
    ) -> Vec<u8> {
        let mut frame = Vec::new();
        frame.push(init_js::event("ELEMENT"));
        frame.push(event_type);
        id.encode(&mut frame);
        frame.push(0);
        frame.push(button as u8);
        str::encode("", &mut frame);
        x.encode(&mut frame);
        0.0f32.encode(&mut frame);
        x.encode(&mut frame);
        0.0f32.encode(&mut frame);
        frame.extend_from_slice(&time.to_le_bytes());
        pointer_id.encode(&mut frame);
        frame
    }

    fn origin_id(queue: &Queue) -> Option<dom::Id> {
        queue.origin.as_ref().map(|origin| origin.id.clone())
    }

    fn chunk(request: u32, status: u16, last: bool, bytes: &[u8]) -> Event {
        Event::ResponseChunk(ResponseChunk { request, status, last, bytes: bytes.to_vec() })
    }

    #[test]
    fn origin_follows_the_pointerdown_that_starts_a_sequence() {
        assert_eq!(EventType::from(POINTER_DOWN), EventType::PointerDown);
        assert_eq!(EventType::from(POINTER_UP), EventType::PointerUp);

        let mut queue = new_queue();
        assert_eq!(origin_id(&queue), None);

        queue.process(&button_frame(POINTER_DOWN, &section(1), 10.0, 1, 0.0, PointerButton::Main));
        assert_eq!(origin_id(&queue), Some(section(1)));

        queue.process(&button_frame(POINTER_UP, &section(1), 10.0, 1, 50.0, PointerButton::Main));
        assert_eq!(origin_id(&queue), Some(section(1)));

        queue.process(&button_frame(
            POINTER_DOWN,
            &section(2),
            30.0,
            2,
            1000.0,
            PointerButton::Main,
        ));
        assert_eq!(origin_id(&queue), Some(section(2)));
    }

    #[test]
    fn a_second_pointer_does_not_replace_the_origin() {
        let mut queue = new_queue();

        queue.process(&button_frame(POINTER_DOWN, &section(1), 10.0, 1, 0.0, PointerButton::Main));
        queue.process(&button_frame(POINTER_DOWN, &section(2), 200.0, 2, 5.0, PointerButton::Main));
        assert_eq!(origin_id(&queue), Some(section(1)));
    }

    #[test]
    fn a_recognized_gesture_is_returned_as_an_event() {
        let mut queue = new_queue();
        queue.process(&button_frame(POINTER_DOWN, &section(1), 10.0, 1, 0.0, PointerButton::Main));

        let Some(Event::Element(release)) = Event::decode(
            &mut &button_frame(POINTER_UP, &section(1), 10.0, 1, 50.0, PointerButton::Main)[..],
        ) else {
            panic!("not an element event");
        };
        let (events, commands) = queue.dispatch(Event::Element(release));
        assert!(matches!(events.as_slice(), [Event::Gesture(Gesture::Tap)]));
        assert!(commands.is_empty());
    }

    #[test]
    fn a_secondary_button_press_is_not_recognized_as_a_gesture() {
        for button in [PointerButton::Secondary, PointerButton::Auxiliary, PointerButton::Other] {
            let mut queue = new_queue();
            let press = button_frame(POINTER_DOWN, &section(1), 10.0, 1, 0.0, button);
            let release = button_frame(POINTER_UP, &section(1), 10.0, 1, 50.0, button);

            queue.process(&press);
            assert_eq!(origin_id(&queue), None, "{button:?} started a sequence");

            let Some(Event::Element(release)) = Event::decode(&mut &release[..]) else {
                panic!("not an element event");
            };
            let (events, _) = queue.dispatch(Event::Element(release));
            assert!(events.is_empty(), "{button:?} produced a gesture");
        }
    }

    #[test]
    fn held_timeouts_leave_the_commands_and_fire_when_due() {
        let mut queue = new_queue();
        queue.take_commands();
        queue.commands.push(Command::SetTimeout { request: 7, delay_in_ms: 50 });
        queue.commands.push(Command::Persist);
        queue.hold_timeouts(1_000);
        assert!(matches!(queue.commands[..], [Command::Persist]));
        assert_eq!(queue.next_timeout(), Some(1_050));
        queue.fire_timeouts(1_049);
        assert_eq!(queue.next_timeout(), Some(1_050));
        queue.fire_timeouts(1_050);
        assert_eq!(queue.next_timeout(), None);
        assert_eq!(queue.handler.now_in_ms, 1_050);
    }

    #[cfg(all(feature = "coc7th", not(feature = "calendar")))]
    #[test]
    fn commands_accumulate_across_frames_and_a_bad_frame_does_not_break_the_queue() {
        use crate::{En, Language, coc7th::page::Page};

        const CLICK: u8 = 3;
        let english = Page::LanguageOption(Language::En(En::Gb)).to_dom();
        let japanese = Page::LanguageOption(Language::Ja).to_dom();
        let mut queue = new_queue();

        queue.process(&button_frame(CLICK, &english, 0.0, 0, 0.0, PointerButton::Main));
        let [Command::SetAttribute { id: tagged, .. }, ..] = &queue.commands[..] else {
            panic!("not tagged");
        };
        assert_eq!(*tagged, Page::Html.to_dom());
        let redrawn = queue.commands.len();

        queue.process(&[]);
        assert!(matches!(
            &queue.commands[..],
            [.., Command::Error { error: Error::Frame(FrameError::Decode) }]
        ));
        assert_eq!(queue.commands.len(), redrawn + 1);

        queue.process(&button_frame(CLICK, &japanese, 0.0, 0, 0.0, PointerButton::Main));
        assert!(queue.events.is_empty());

        assert_eq!(queue.take_commands().len(), redrawn * 2 + 1);
        assert!(queue.commands.is_empty());
    }

    #[cfg(feature = "calendar")]
    fn fetch_frame(request: u32, status: u16, last: bool, bytes: &[u8]) -> Vec<u8> {
        let mut frame = Vec::new();
        frame.push(init_js::event("RESPONSE_CHUNK"));
        request.encode(&mut frame);
        frame.extend_from_slice(&status.to_le_bytes());
        frame.push(last as u8);
        (bytes.len() as u16).encode(&mut frame);
        frame.extend_from_slice(bytes);
        frame
    }

    #[cfg(feature = "calendar")]
    #[test]
    fn fetch_chunks_are_joined_until_the_last_one() {
        let body =
            fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/reference/calendar.json")).unwrap();
        let mut queue = new_queue();
        queue.handler.attach(Store::new(MemoryHandles::new()).unwrap());

        let chunks: Vec<&[u8]> = body.chunks(4000).collect();
        let last = chunks.len() - 1;
        for (index, chunk) in chunks.iter().enumerate() {
            assert!(!queue.handler.loaded());
            queue.process(&fetch_frame(1, 200, index == last, chunk));
        }
        assert_eq!(queue.handler.appointment_ids().len(), 1116);
        assert!(queue.responses.is_empty());
    }

    struct Transfer {
        request: u32,
        status:  u16,
        chunks:  Vec<Vec<u8>>,
        body:    Vec<u8>,
    }

    #[test]
    fn random_chunked_responses_arrive_whole_and_exactly_once() {
        for seed in 0..1000 {
            let mut rng = Rng::new(seed);
            let mut queue = new_queue();
            let mut transfers: Vec<Transfer> = Vec::new();
            for request in 1..=1 + rng.below(3) as u32 {
                let length = rng.below(50);
                let body = rng.bytes(length);
                let mut chunks = Vec::new();
                let mut rest = &body[..];
                while !rest.is_empty() {
                    let take = 1 + rng.below(rest.len().min(10));
                    chunks.push(rest[..take].to_vec());
                    rest = &rest[take..];
                }
                chunks.push(Vec::new());
                let status = if seed % 2 == 0 { 200 } else { 200 + request as u16 };
                transfers.push(Transfer { request, status, chunks, body });
            }
            let mut delivered: Vec<(u32, u16, Vec<u8>)> = Vec::new();
            while transfers.iter().any(|transfer| !transfer.chunks.is_empty()) {
                let pick = rng.below(transfers.len());
                let Transfer { request, status, chunks, .. } = &mut transfers[pick];
                if chunks.is_empty() {
                    continue;
                }
                let bytes = chunks.remove(0);
                let last = chunks.is_empty();
                let (events, commands) = queue.dispatch(chunk(*request, *status, last, &bytes));
                assert!(commands.is_empty(), "seed {seed}");
                for event in events {
                    let Event::Response(response) = event else {
                        panic!("seed {seed}: not a response")
                    };
                    assert!(last, "seed {seed}: delivered before the last chunk");
                    delivered.push((response.request, response.status, response.body));
                }
            }
            delivered.sort_by_key(|(request, ..)| *request);
            let expected: Vec<_> = transfers
                .into_iter()
                .map(|transfer| (transfer.request, transfer.status, transfer.body))
                .collect();
            assert_eq!(delivered, expected, "seed {seed}");
            assert!(queue.responses.is_empty(), "seed {seed}");
        }
    }

    #[test]
    fn arbitrary_frames_never_panic_and_the_event_queue_stays_drained() {
        for seed in 0..400 {
            let mut rng = Rng::new(seed);
            let mut queue = new_queue();
            for step in 0..60 {
                let frame = match rng.below(4) {
                    0 => {
                        let id = rng.id();
                        button_frame(
                            rng.below(40) as u8,
                            &id,
                            rng.below(400) as f32,
                            rng.below(3) as u32,
                            step as f64 * 30.0,
                            PointerButton::Main,
                        )
                    }
                    1 => {
                        let length = rng.below(60);
                        rng.bytes(length)
                    }
                    2 => {
                        let length = rng.below(20);
                        let bytes = rng.bytes(length);
                        let mut frame = Vec::new();
                        frame.push(init_js::event("RESPONSE_CHUNK"));
                        (1 + rng.below(3) as u32).encode(&mut frame);
                        frame.extend_from_slice(&(200 + rng.below(300) as u16).to_le_bytes());
                        frame.push(rng.below(2) as u8);
                        <[u8]>::encode(&bytes, &mut frame);
                        frame
                    }
                    _ => {
                        let mut frame = Vec::new();
                        frame.push(2 + rng.below(3) as u8);
                        (rng.below(800) as f32).encode(&mut frame);
                        (rng.below(800) as f32).encode(&mut frame);
                        frame
                    }
                };
                queue.take_commands();
                queue.process(&frame);
                assert!(queue.events.is_empty(), "seed {seed} step {step}");
            }
        }
    }

    #[test]
    fn a_lost_store_is_remembered_once_for_the_serve_loop() {
        let mut queue = new_queue();
        assert!(queue.reopen_wanted().is_none());
        let id = StoreId { name: "x", version: VERSION };
        queue.run(Event::StoreLost(id));
        assert_eq!(queue.reopen_wanted().map(|id| (id.name, id.version)), Some(("x", VERSION)));
        assert!(queue.reopen_wanted().is_none());
        queue.opened(id, block_on(Store::open(id, true)));
        assert!(queue.events.is_empty());
    }

    #[test]
    fn a_store_another_page_occupies_is_reopened_once_vacant_while_this_page_is_visible() {
        let visibility = |state| Event::Window(WindowEvent::Visibility { state });
        let mut queue = new_queue();
        queue.take_commands();
        let id = StoreId { name: "x", version: VERSION };

        queue.opened(id, Err(FileStoreError::NoModificationAllowed(String::new())));
        assert!(queue.take_commands().contains(&store::vacancy(id)));
        assert!(queue.reopen_wanted().is_none());

        queue.run(Event::Vacancy { name: store::tenancy(StoreId { name: "y", version: VERSION }) });
        assert!(queue.reopen_wanted().is_none());

        queue.run(visibility(VisibilityState::Hidden));
        queue.run(Event::Vacancy { name: store::tenancy(id) });
        assert!(queue.reopen_wanted().is_none());
        queue.run(visibility(VisibilityState::Visible));
        assert_eq!(queue.reopen_wanted().map(|id| (id.name, id.version)), Some(("x", VERSION)));
        queue.run(visibility(VisibilityState::Hidden));
        queue.run(visibility(VisibilityState::Visible));
        queue.run(Event::Vacancy { name: store::tenancy(id) });
        assert!(queue.reopen_wanted().is_none());

        queue.take_commands();
        queue.opened(id, block_on(Store::open(id, true)));
        assert!(queue.take_commands().contains(&store::occupancy(id)));
    }

    #[test]
    fn a_store_that_fails_for_another_reason_is_not_awaited() {
        let mut queue = new_queue();
        queue.take_commands();
        let id = StoreId { name: "x", version: VERSION };

        queue.opened(id, Err(FileStoreError::InvalidState(String::new())));
        assert!(!queue.take_commands().contains(&store::vacancy(id)));
        queue.run(Event::Vacancy { name: store::tenancy(id) });
        assert!(queue.reopen_wanted().is_none());
    }

    #[test]
    fn timeouts_hold_set_timeout_and_fire_in_due_order() {
        let mut timeouts = Timeouts::new();
        assert_eq!(timeouts.next_due(), None);
        let mut commands = vec![
            Command::SetTimeout { request: 1, delay_in_ms: 300 },
            Command::Persist,
            Command::SetTimeout { request: 2, delay_in_ms: 100 },
            Command::Reload,
            Command::SetTimeout { request: 3, delay_in_ms: 100 },
        ];
        timeouts.hold(&mut commands, 1_000);
        assert!(matches!(commands[..], [Command::Persist, Command::Reload]));
        assert_eq!(timeouts.next_due(), Some(1_100));
        assert!(timeouts.take_due(1_099).is_empty());
        assert_eq!(timeouts.take_due(1_100), [2, 3]);
        assert_eq!(timeouts.next_due(), Some(1_300));
        let mut commands = vec![Command::SetTimeout { request: 4, delay_in_ms: 0 }];
        timeouts.hold(&mut commands, 1_200);
        assert!(commands.is_empty());
        assert_eq!(timeouts.take_due(5_000), [4, 1]);
        assert_eq!(timeouts.next_due(), None);
    }
}

#[cfg(all(test, target_arch = "wasm32", target_feature = "atomics"))]
mod worker_tests {
    use alloc::string::String;

    use js_sys::{Array, Function, Object, Promise, Reflect, global};
    use wasm_bindgen::{JsCast, JsValue, closure::Closure, memory, module};
    use wasm_bindgen_futures::JsFuture;
    use wasm_bindgen_test::wasm_bindgen_test;
    use web_sys::{
        Blob, BlobPropertyBag, ErrorEvent, MessageEvent, Url, Worker, WorkerGlobalScope,
        WorkerOptions, WorkerType,
    };

    use super::*;
    use crate::{arena::initialize, host::init_js};

    const RESTARTS: u32 = 4;
    const TIMEOUT_IN_MS: i32 = 20_000;

    const PROBE: &str = "
const instantiate = WebAssembly.instantiate;
let exports = null;
WebAssembly.instantiate = async (...args) => {
    const result = await instantiate(...args);
    exports = (result.instance ?? result).exports;
    return result;
};
const post = self.postMessage.bind(self);
self.postMessage = (message) => post({ ...message, stack_alloc: exports.__stack_alloc.value });
";

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(thread_local_v2, js_namespace = ["import", "meta"], js_name = url)]
        static SCRIPT_URL: String;
    }

    fn set(target: &JsValue, key: &str, value: &JsValue) {
        Reflect::set(target, &JsValue::from_str(key), value).unwrap();
    }

    fn spawn() -> Worker {
        let parts = Array::of2(
            &JsValue::from_str(PROBE),
            &JsValue::from_str(include_str!("../distribution/worker.js")),
        );
        let property = BlobPropertyBag::new();
        property.set_type("text/javascript");
        let blob = Blob::new_with_str_sequence_and_options(&parts, &property).unwrap();
        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let worker =
            Worker::new_with_options(&Url::create_object_url_with_blob(&blob).unwrap(), &options)
                .unwrap();

        let payload = Object::new();
        set(&payload, "module", &module());
        set(&payload, "memory", &memory());
        let environment = Array::new();
        environment.push(&JsValue::FALSE);
        environment.push(&JsValue::from_f64(1024.0));
        environment.push(&JsValue::from_f64(768.0));
        environment.push(&JsValue::from_f64(16.0));
        environment.push(&JsValue::bigint_from_str("0"));
        environment.push(&JsValue::from_f64(0.0));
        environment.push(&JsValue::from_str("light"));
        environment.push(&JsValue::from_str(""));
        environment.push(&JsValue::from_f64(2.0));
        set(&payload, "environment", &environment);
        set(&payload, "app_url", &JsValue::from_str(&SCRIPT_URL.with(String::clone)));
        let message = Object::new();
        set(&message, "type", &JsValue::from_str("start"));
        set(&message, "payload", &payload);
        worker.post_message(&message).unwrap();
        worker
    }

    async fn receive(worker: &Worker, kind: &'static str, restart: u32) -> f64 {
        let promise = Promise::new(&mut |resolve: Function, reject: Function| {
            let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
                let data = event.data();
                let found = Reflect::get(&data, &JsValue::from_str("type")).unwrap();
                if found.as_string().as_deref() == Some(kind) {
                    resolve.call1(&JsValue::NULL, &data).unwrap();
                }
            });
            let on_error = {
                let reject = reject.clone();
                Closure::<dyn FnMut(ErrorEvent)>::new(move |event: ErrorEvent| {
                    event.prevent_default();
                    reject.call1(&JsValue::NULL, &JsValue::from_str(&event.message())).unwrap();
                })
            };
            worker
                .add_event_listener_with_callback("message", on_message.as_ref().unchecked_ref())
                .unwrap();
            worker
                .add_event_listener_with_callback("error", on_error.as_ref().unchecked_ref())
                .unwrap();
            on_message.forget();
            on_error.forget();
            global()
                .unchecked_into::<WorkerGlobalScope>()
                .set_timeout_with_callback_and_timeout_and_arguments_0(&reject, TIMEOUT_IN_MS)
                .unwrap();
        });
        let message = JsFuture::from(promise)
            .await
            .unwrap_or_else(|error| panic!("restart {restart}: no {kind}: {error:?}"));
        Reflect::get(&message, &JsValue::from_str("stack_alloc")).unwrap().as_f64().unwrap()
    }

    fn emit_event(frame: &[u8]) {
        assert!(ARENA.write_ring(Ring::EVENT, frame));
        ARENA.notify(Ring::EVENT);
    }

    #[wasm_bindgen_test]
    async fn every_worker_ends_on_page_hide_freeing_its_stack_and_queue() {
        let slot: *mut Option<Queue> = &raw mut QUEUE;
        initialize();
        // SAFETY: same as `process_event`; no worker is running yet.
        if unsafe { (*slot).is_some() } {
            emit_event(&[init_js::event("WINDOW_PAGE_HIDE")]);
            process_event();
        }
        // SAFETY: same as above.
        drop(unsafe { (*slot).take() });

        for restart in 0..RESTARTS {
            let worker = spawn();
            assert_ne!(receive(&worker, "ready", restart).await, 0.0, "restart {restart}");
            emit_event(&[init_js::event("WINDOW_PAGE_HIDE")]);
            assert_eq!(receive(&worker, "done", restart).await, 0.0, "restart {restart}");
            // SAFETY: same as `process_event`; the worker has ended.
            assert!(unsafe { (*slot).is_none() }, "restart {restart}");
        }
    }
}
