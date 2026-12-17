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
    sync::atomic::Ordering,
};

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::wasm_bindgen;

#[cfg(any(test, all(target_arch = "wasm32", target_feature = "atomics")))]
use crate::arena::Timeouts;
#[cfg(feature = "calendar")]
use crate::calendar::handler::Handler;
#[cfg(all(feature = "coc7th", not(feature = "calendar")))]
use crate::coc7th::handler::Handler;
#[cfg(feature = "vault")]
use crate::event::{
    CREATE_CREDENTIAL_REQUEST, GET_CREDENTIAL_REQUEST, LOGIN_REQUEST, LOGOUT_REQUEST,
    REGISTER_REQUEST, WRAPPER_REQUEST,
};
use crate::{
    ColorScheme, Error, Input,
    arena::{APP, RUNNING, flush},
    event::{
        Event, EventError, Handler as _, Opened, Response, WindowEvent,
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

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub struct App {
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

impl App {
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
            self.commands.push(Command::Error { error: Error::Event(EventError::Decode) });
            return;
        };

        self.run(event);
    }

    #[cfg_attr(
        not(any(test, all(target_arch = "wasm32", target_feature = "atomics"))),
        expect(dead_code, reason = "only the worker loop in arena.rs drives the reopen flow")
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
        expect(dead_code, reason = "only the worker loop in arena.rs drives the reopen flow")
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
impl App {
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
        let mut app = App::new(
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

        app.visibility = VisibilityState::from(visibility_state);

        let (events, commands) = app.handler.initial_draw();
        app.commands.extend(commands);
        for event in events {
            app.run(event);
        }
        flush(&app.take_commands());

        let slot: *mut Option<App> = &raw mut APP;
        // SAFETY: `start` runs once on the single app thread before `process_event` /
        // `serve_event` start reading `APP`, so no other reference exists.
        unsafe { *slot = Some(app) };
    }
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
        Output, Rng, block_on,
        event::{ResponseChunk, gesture::Gesture},
        file_store::Mount,
        host::{dom, init_js},
    };

    const POINTER_DOWN: u8 = 16;
    const POINTER_UP: u8 = 18;

    fn new_app() -> App {
        App::new(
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

    fn origin_id(app: &App) -> Option<dom::Id> {
        app.origin.as_ref().map(|origin| origin.id.clone())
    }

    fn chunk(request: u32, status: u16, last: bool, bytes: &[u8]) -> Event {
        Event::ResponseChunk(ResponseChunk { request, status, last, bytes: bytes.to_vec() })
    }

    #[test]
    fn origin_follows_the_pointerdown_that_starts_a_sequence() {
        assert_eq!(EventType::from(POINTER_DOWN), EventType::PointerDown);
        assert_eq!(EventType::from(POINTER_UP), EventType::PointerUp);

        let mut app = new_app();
        assert_eq!(origin_id(&app), None);

        app.process(&button_frame(POINTER_DOWN, &section(1), 10.0, 1, 0.0, PointerButton::Main));
        assert_eq!(origin_id(&app), Some(section(1)));

        app.process(&button_frame(POINTER_UP, &section(1), 10.0, 1, 50.0, PointerButton::Main));
        assert_eq!(origin_id(&app), Some(section(1)));

        app.process(&button_frame(POINTER_DOWN, &section(2), 30.0, 2, 1000.0, PointerButton::Main));
        assert_eq!(origin_id(&app), Some(section(2)));
    }

    #[test]
    fn a_second_pointer_does_not_replace_the_origin() {
        let mut app = new_app();

        app.process(&button_frame(POINTER_DOWN, &section(1), 10.0, 1, 0.0, PointerButton::Main));
        app.process(&button_frame(POINTER_DOWN, &section(2), 200.0, 2, 5.0, PointerButton::Main));
        assert_eq!(origin_id(&app), Some(section(1)));
    }

    #[test]
    fn a_recognized_gesture_is_returned_as_an_event() {
        let mut app = new_app();
        app.process(&button_frame(POINTER_DOWN, &section(1), 10.0, 1, 0.0, PointerButton::Main));

        let Some(Event::Element(release)) = Event::decode(
            &mut &button_frame(POINTER_UP, &section(1), 10.0, 1, 50.0, PointerButton::Main)[..],
        ) else {
            panic!("not an element event");
        };
        let (events, commands) = app.dispatch(Event::Element(release));
        assert!(matches!(events.as_slice(), [Event::Gesture(Gesture::Tap)]));
        assert!(commands.is_empty());
    }

    #[test]
    fn a_secondary_button_press_is_not_recognized_as_a_gesture() {
        for button in [PointerButton::Secondary, PointerButton::Auxiliary, PointerButton::Other] {
            let mut app = new_app();
            let press = button_frame(POINTER_DOWN, &section(1), 10.0, 1, 0.0, button);
            let release = button_frame(POINTER_UP, &section(1), 10.0, 1, 50.0, button);

            app.process(&press);
            assert_eq!(origin_id(&app), None, "{button:?} started a sequence");

            let Some(Event::Element(release)) = Event::decode(&mut &release[..]) else {
                panic!("not an element event");
            };
            let (events, _) = app.dispatch(Event::Element(release));
            assert!(events.is_empty(), "{button:?} produced a gesture");
        }
    }

    #[test]
    fn held_timeouts_leave_the_commands_and_fire_when_due() {
        let mut app = new_app();
        app.take_commands();
        app.commands.push(Command::SetTimeout { request: 7, delay_in_ms: 50 });
        app.commands.push(Command::Persist);
        app.hold_timeouts(1_000);
        assert!(matches!(app.commands[..], [Command::Persist]));
        assert_eq!(app.next_timeout(), Some(1_050));
        app.fire_timeouts(1_049);
        assert_eq!(app.next_timeout(), Some(1_050));
        app.fire_timeouts(1_050);
        assert_eq!(app.next_timeout(), None);
        assert_eq!(app.handler.now_in_ms, 1_050);
    }

    #[cfg(all(feature = "coc7th", not(feature = "calendar")))]
    #[test]
    fn commands_accumulate_across_frames_and_a_bad_frame_does_not_break_the_queue() {
        use crate::{En, Language, coc7th::page::Page};

        const CLICK: u8 = 3;
        let english = Page::LanguageOption(Language::En(En::Gb)).to_dom();
        let japanese = Page::LanguageOption(Language::Ja).to_dom();
        let mut app = new_app();

        app.process(&button_frame(CLICK, &english, 0.0, 0, 0.0, PointerButton::Main));
        let [Command::SetAttribute { id: tagged, .. }, ..] = &app.commands[..] else {
            panic!("not tagged");
        };
        assert_eq!(*tagged, Page::Html.to_dom());
        let redrawn = app.commands.len();

        app.process(&[]);
        assert!(matches!(
            &app.commands[..],
            [.., Command::Error { error: Error::Event(EventError::Decode) }]
        ));
        assert_eq!(app.commands.len(), redrawn + 1);

        app.process(&button_frame(CLICK, &japanese, 0.0, 0, 0.0, PointerButton::Main));
        assert!(app.events.is_empty());

        assert_eq!(app.take_commands().len(), redrawn * 2 + 1);
        assert!(app.commands.is_empty());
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
        let mut app = new_app();
        app.handler.attach(Store::new(MemoryHandles::new()).unwrap());

        let chunks: Vec<&[u8]> = body.chunks(4000).collect();
        let last = chunks.len() - 1;
        for (index, chunk) in chunks.iter().enumerate() {
            assert!(!app.handler.loaded());
            app.process(&fetch_frame(1, 200, index == last, chunk));
        }
        assert_eq!(app.handler.appointment_ids().len(), 1116);
        assert!(app.responses.is_empty());
    }

    struct Queue {
        request: u32,
        status:  u16,
        chunks:  Vec<Vec<u8>>,
        body:    Vec<u8>,
    }

    #[test]
    fn random_chunked_responses_arrive_whole_and_exactly_once() {
        for seed in 0..1000 {
            let mut rng = Rng::new(seed);
            let mut app = new_app();
            let mut queues: Vec<Queue> = Vec::new();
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
                queues.push(Queue { request, status, chunks, body });
            }
            let mut delivered: Vec<(u32, u16, Vec<u8>)> = Vec::new();
            while queues.iter().any(|queue| !queue.chunks.is_empty()) {
                let pick = rng.below(queues.len());
                let Queue { request, status, chunks, .. } = &mut queues[pick];
                if chunks.is_empty() {
                    continue;
                }
                let bytes = chunks.remove(0);
                let last = chunks.is_empty();
                let (events, commands) = app.dispatch(chunk(*request, *status, last, &bytes));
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
            let expected: Vec<_> =
                queues.into_iter().map(|queue| (queue.request, queue.status, queue.body)).collect();
            assert_eq!(delivered, expected, "seed {seed}");
            assert!(app.responses.is_empty(), "seed {seed}");
        }
    }

    #[test]
    fn arbitrary_frames_never_panic_and_the_event_queue_stays_drained() {
        for seed in 0..400 {
            let mut rng = Rng::new(seed);
            let mut app = new_app();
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
                app.take_commands();
                app.process(&frame);
                assert!(app.events.is_empty(), "seed {seed} step {step}");
            }
        }
    }

    #[test]
    fn a_lost_store_is_remembered_once_for_the_serve_loop() {
        let mut app = new_app();
        assert!(app.reopen_wanted().is_none());
        let id = StoreId { name: "x", version: "0.0" };
        app.run(Event::StoreLost(id));
        assert_eq!(app.reopen_wanted().map(|id| (id.name, id.version)), Some(("x", "0.0")));
        assert!(app.reopen_wanted().is_none());
        app.opened(id, block_on(Store::open(id, true)));
        assert!(app.events.is_empty());
    }

    #[test]
    fn a_store_another_page_occupies_is_reopened_once_vacant_while_this_page_is_visible() {
        let visibility = |state| Event::Window(WindowEvent::Visibility { state });
        let mut app = new_app();
        app.take_commands();
        let id = StoreId { name: "x", version: "0.0" };

        app.opened(id, Err(FileStoreError::NoModificationAllowed(String::new())));
        assert!(app.take_commands().contains(&store::vacancy(id)));
        assert!(app.reopen_wanted().is_none());

        app.run(Event::Vacancy { name: String::from("y.0.0.tenancy") });
        assert!(app.reopen_wanted().is_none());

        app.run(visibility(VisibilityState::Hidden));
        app.run(Event::Vacancy { name: store::tenancy(id) });
        assert!(app.reopen_wanted().is_none());
        app.run(visibility(VisibilityState::Visible));
        assert_eq!(app.reopen_wanted().map(|id| (id.name, id.version)), Some(("x", "0.0")));
        app.run(visibility(VisibilityState::Hidden));
        app.run(visibility(VisibilityState::Visible));
        app.run(Event::Vacancy { name: store::tenancy(id) });
        assert!(app.reopen_wanted().is_none());

        app.take_commands();
        app.opened(id, block_on(Store::open(id, true)));
        assert!(app.take_commands().contains(&store::occupancy(id)));
    }

    #[test]
    fn a_store_that_fails_for_another_reason_is_not_awaited() {
        let mut app = new_app();
        app.take_commands();
        let id = StoreId { name: "x", version: "0.0" };

        app.opened(id, Err(FileStoreError::InvalidState(String::new())));
        assert!(!app.take_commands().contains(&store::vacancy(id)));
        app.run(Event::Vacancy { name: store::tenancy(id) });
        assert!(app.reopen_wanted().is_none());
    }
}
