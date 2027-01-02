use alloc::{collections::VecDeque, string::String, vec, vec::Vec};
use core::{
    iter::Extend,
    mem,
    option::Option::{None, Some},
    primitive::{bool, f64, i32, u8, u64},
    sync::atomic::Ordering,
};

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
    ColorScheme, Error, FrameError, Input,
    event::{
        Event, WindowEvent,
        gesture::{Pointer, Thresholds, detect_device},
        store,
    },
    file_store::{self, FileStoreError, Opened},
    handler::Handler as _,
    host::{Command, EventType, PointerButton, QUEUE, RUNNING, Store, VisibilityState},
};

pub struct Queue {
    pointer:    Pointer,
    thresholds: Thresholds,
    events:     VecDeque<Event>,
    handler:    Handler<Store>,
    commands:   Vec<Command>,
    reopen:     Option<file_store::Identifier>,
    awaited:    Option<file_store::Identifier>,
    vacant:     Option<file_store::Identifier>,
    visibility: VisibilityState,
}

impl Queue {
    pub(crate) const IDENTIFIER: file_store::Identifier =
        <Handler<Store> as crate::handler::Handler>::IDENTIFIER;

    pub(crate) fn new(pointer_coarse: bool, handler: Handler<Store>) -> Self {
        Self {
            pointer: Pointer::NONE,
            thresholds: Thresholds::for_device(detect_device(pointer_coarse)),
            events: VecDeque::new(),
            handler,
            commands: Vec::new(),
            reopen: None,
            awaited: None,
            vacant: None,
            visibility: VisibilityState::Visible,
        }
    }

    pub(crate) fn start(
        identifier: file_store::Identifier,
        opened: Opened<Store>,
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
        let handler = Handler::ready(
            identifier,
            opened,
            viewport_width_in_px,
            viewport_height_in_px,
            rem_in_px,
            now_in_ms,
            timezone_offset_minutes,
            ColorScheme::from_name(&color_scheme).unwrap_or(ColorScheme::Light),
            query,
        );
        let mut queue = Queue::new(pointer_coarse, handler);

        queue.visibility = VisibilityState::from(visibility_state);

        for (events, commands) in
            [queue.handler.process_visibility(queue.visibility), queue.handler.initial_draw()]
        {
            queue.commands.extend(commands);
            for event in events {
                queue.run(now_in_ms, event);
            }
        }

        RUNNING.store(true, Ordering::Relaxed);
        let slot: *mut Option<Queue> = &raw mut QUEUE;
        // SAFETY: `start` runs once on the single app thread before `process_event` /
        // `serve` start reading `QUEUE`, so no other reference exists.
        unsafe { *slot = Some(queue) };
    }

    fn dispatch(&mut self, event: Event) -> (Vec<Event>, Vec<Command>) {
        let Self { handler, pointer, thresholds, .. } = self;

        match event {
            Event::Element(element_event) => {
                if matches!(element_event.event_type, EventType::PointerDown | EventType::PointerUp)
                    && element_event.button() != PointerButton::Main
                {
                    return handler.process_element(&element_event);
                }
                match pointer.track(&element_event, thresholds) {
                    Some(gesture) => (vec![Event::Gesture(gesture)], vec![]),
                    None => match element_event.event_type {
                        EventType::PointerMove
                        | EventType::PointerUp
                        | EventType::PointerCancel => (vec![], vec![]),
                        _ => handler.process_element(&element_event),
                    },
                }
            }
            Event::Gesture(gesture) => handler.process_gesture(&gesture, pointer),
            Event::Window(WindowEvent::Resize { width_in_px, height_in_px }) => {
                handler.process_resize(width_in_px, height_in_px)
            }
            Event::Window(WindowEvent::Scroll { x_in_px, y_in_px }) => {
                handler.process_scroll(x_in_px, y_in_px)
            }
            Event::Window(WindowEvent::PageHide) => {
                RUNNING.store(false, Ordering::Relaxed);
                (vec![], self.handler.close())
            }
            Event::Window(WindowEvent::Visibility { state }) => {
                self.visibility = state;
                self.claim();
                self.handler.process_visibility(state)
            }
            Event::Window(WindowEvent::Fullscreen(event)) => handler.process_fullscreen(event),
            Event::VisualViewport(event) => handler.process_visual_viewport(&event),
            Event::File { request, event } => handler.process_file(request, event),
            Event::Timeout(request) => handler.process_timeout(request),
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
            Event::StoreLost(identifier) => {
                self.reopen = Some(identifier);
                handler.process_lost()
            }
            Event::StoreAttached(_) => handler.process_attached(),
            Event::Persistent => handler.process_persistent(),
            Event::BestEffort => handler.process_best_effort(),
            Event::Vacancy { name } => {
                if self.awaited.is_some_and(|identifier| store::tenancy(identifier) == name) {
                    self.vacant = self.awaited.take();
                }
                self.claim();
                (vec![], vec![])
            }
            Event::Connection { connection, event } => {
                handler.process_connection(connection, event)
            }
        }
    }

    fn claim(&mut self) {
        if self.visibility == VisibilityState::Visible
            && let Some(identifier) = self.vacant.take()
        {
            self.reopen = Some(identifier);
        }
    }

    pub(crate) fn run(&mut self, now_in_ms: u64, event: Event) {
        self.handler.state.now_in_ms = now_in_ms;
        self.events.push_back(event);

        while let Some(event) = self.events.pop_front() {
            let dispatched = self.dispatch(event);
            for (events, commands) in [dispatched, self.handler.resume()] {
                self.events.extend(events);
                self.commands.extend(commands);
            }
        }
    }

    /// Decode a event frame and dispatch it together with every event
    /// it derives, in FIFO order, appending the resulting commands.
    pub fn process(&mut self, now_in_ms: u64, frame: &[u8]) {
        let Some(event) = Event::decode(&mut { frame }) else {
            self.commands.push(Command::Error { error: Error::Frame(FrameError::Decode) });
            return;
        };

        self.run(now_in_ms, event);
    }

    #[cfg_attr(
        not(any(test, all(target_arch = "wasm32", target_feature = "atomics"))),
        expect(dead_code, reason = "only `serve` drives the reopen flow")
    )]
    pub(crate) fn opened(
        &mut self,
        now_in_ms: u64,
        identifier: file_store::Identifier,
        opened: Opened<Store>,
    ) {
        match &opened {
            Ok(_) => self.commands.push(store::occupancy(identifier)),
            Err(FileStoreError::NoModificationAllowed(_)) => {
                self.awaited = Some(identifier);
                self.commands.push(store::vacancy(identifier));
            }
            Err(_) => {}
        }
        self.handler.state.now_in_ms = now_in_ms;
        let (events, commands) = self.handler.process_opened(opened);
        self.commands.extend(commands);
        for event in events {
            self.run(now_in_ms, event);
        }
    }

    #[cfg_attr(
        not(any(test, all(target_arch = "wasm32", target_feature = "atomics"))),
        expect(dead_code, reason = "only `serve` drives the reopen flow")
    )]
    pub(crate) fn reopen_wanted(&mut self) -> Option<file_store::Identifier> {
        self.reopen.take()
    }

    pub fn take_commands(&mut self) -> Vec<Command> {
        mem::take(&mut self.commands)
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;
    #[cfg(feature = "calendar")]
    use std::fs;

    use super::*;
    use crate::{
        Output, Rng, VERSION,
        event::gesture::Gesture,
        file_store::MemoryRoot,
        host::{dom, js},
    };
    #[cfg(feature = "calendar")]
    use crate::{
        calendar::page::Page,
        file_store::{FileStore, MemoryFile},
    };

    const POINTER_DOWN: u8 = 15;
    const POINTER_UP: u8 = 17;

    fn new_queue() -> Queue {
        let (version, opened) =
            Store::handles(&MemoryRoot::new(), Queue::IDENTIFIER.name, Queue::IDENTIFIER.version);
        let handler = Handler::<Store>::ready(
            file_store::Identifier { version, ..Queue::IDENTIFIER },
            opened,
            0.0,
            0.0,
            16.0,
            0,
            0,
            ColorScheme::Light,
            String::new(),
        );
        Queue::new(false, handler)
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
        frame.push(js::event("ELEMENT"));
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
        queue.pointer.origin().map(|origin| origin.id.clone())
    }

    #[test]
    fn origin_follows_the_pointerdown_that_starts_a_sequence() {
        assert_eq!(EventType::from(POINTER_DOWN), EventType::PointerDown);
        assert_eq!(EventType::from(POINTER_UP), EventType::PointerUp);

        let mut queue = new_queue();
        assert_eq!(origin_id(&queue), None);

        queue.process(
            0,
            &button_frame(POINTER_DOWN, &section(1), 10.0, 1, 0.0, PointerButton::Main),
        );
        assert_eq!(origin_id(&queue), Some(section(1)));

        queue
            .process(0, &button_frame(POINTER_UP, &section(1), 10.0, 1, 50.0, PointerButton::Main));
        assert_eq!(origin_id(&queue), Some(section(1)));

        queue.process(
            0,
            &button_frame(POINTER_DOWN, &section(2), 30.0, 2, 1000.0, PointerButton::Main),
        );
        assert_eq!(origin_id(&queue), Some(section(2)));
    }

    #[test]
    fn a_second_pointer_does_not_replace_the_origin() {
        let mut queue = new_queue();

        queue.process(
            0,
            &button_frame(POINTER_DOWN, &section(1), 10.0, 1, 0.0, PointerButton::Main),
        );
        queue.process(
            0,
            &button_frame(POINTER_DOWN, &section(2), 200.0, 2, 5.0, PointerButton::Main),
        );
        assert_eq!(origin_id(&queue), Some(section(1)));
    }

    #[test]
    fn a_recognized_gesture_is_returned_as_an_event() {
        let mut queue = new_queue();
        queue.process(
            0,
            &button_frame(POINTER_DOWN, &section(1), 10.0, 1, 0.0, PointerButton::Main),
        );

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

            queue.process(0, &press);
            assert_eq!(origin_id(&queue), None, "{button:?} started a sequence");

            let Some(Event::Element(release)) = Event::decode(&mut &release[..]) else {
                panic!("not an element event");
            };
            let (events, _) = queue.dispatch(Event::Element(release));
            assert!(events.is_empty(), "{button:?} produced a gesture");
        }
    }

    #[test]
    fn the_time_given_with_an_event_reaches_the_handler() {
        let mut queue = new_queue();
        queue.run(1_050, Event::Timeout(0));
        assert_eq!(queue.handler.state.now_in_ms, 1_050);
    }

    #[cfg(all(feature = "coc7th", not(feature = "calendar")))]
    #[test]
    fn commands_accumulate_across_frames_and_a_bad_frame_does_not_break_the_queue() {
        use crate::{En, Language, coc7th::page::Page};

        const CLICK: u8 = 3;
        let english = Page::LanguageOption(Language::En(En::Gb)).to_dom();
        let japanese = Page::LanguageOption(Language::Ja).to_dom();
        let mut queue = new_queue();

        queue.process(0, &button_frame(CLICK, &english, 0.0, 0, 0.0, PointerButton::Main));
        let [Command::SetAttribute { id: tagged, .. }, ..] = &queue.commands[..] else {
            panic!("not tagged");
        };
        assert_eq!(*tagged, Page::Html.to_dom());
        let redrawn = queue.commands.len();

        queue.process(0, &[]);
        assert!(matches!(
            &queue.commands[..],
            [.., Command::Error { error: Error::Frame(FrameError::Decode) }]
        ));
        assert_eq!(queue.commands.len(), redrawn + 1);

        queue.process(0, &button_frame(CLICK, &japanese, 0.0, 0, 0.0, PointerButton::Main));
        assert!(queue.events.is_empty());

        assert_eq!(queue.take_commands().len(), redrawn * 2 + 1);
        assert!(queue.commands.is_empty());
    }

    #[cfg(feature = "calendar")]
    fn file_part_frame(request: u32, size: usize, bytes: &[u8]) -> Vec<u8> {
        let mut frame = Vec::new();
        frame.push(js::event("FILE_PART"));
        request.encode(&mut frame);
        (size as u32).encode(&mut frame);
        bytes.encode(&mut frame);
        frame
    }

    #[cfg(feature = "calendar")]
    #[test]
    fn a_file_is_read_part_by_part_until_its_size_is_reached() {
        let file =
            fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/reference/calendar.json")).unwrap();
        let mut queue = new_queue();
        queue.handler.attach(Store::new((MemoryFile::new(), MemoryFile::new())).unwrap());
        queue.take_commands();

        const CHANGE: u8 = 2;
        let import = Page::Import.to_dom();
        queue.process(0, &button_frame(CHANGE, &import, 0.0, 0, 0.0, PointerButton::Main));
        let request = match queue.take_commands().as_slice() {
            [Command::ReadFile { id, request, offset: 0 }] if *id == import => *request,
            commands => panic!("{commands:?}"),
        };

        let parts: Vec<&[u8]> = file.chunks(60000).collect();
        assert!(parts.len() > 1);
        let mut offset = 0;
        for part in &parts[..parts.len() - 1] {
            queue.process(0, &file_part_frame(request, file.len(), part));
            offset += part.len();
            assert!(!queue.handler.loaded());
            assert_eq!(
                queue.take_commands(),
                [Command::ReadFile { id: import.clone(), request, offset: offset as u32 }]
            );
        }
        queue.process(0, &file_part_frame(request, file.len(), parts[parts.len() - 1]));
        assert_eq!(queue.handler.appointment_ids().len(), 1116);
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
                        frame.push(js::event("RESPONSE"));
                        (1 + rng.below(3) as u32).encode(&mut frame);
                        frame.extend_from_slice(&(200 + rng.below(300) as u16).to_le_bytes());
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
                queue.process(0, &frame);
                assert!(queue.events.is_empty(), "seed {seed} step {step}");
            }
        }
    }

    #[test]
    fn a_lost_store_is_remembered_once_for_the_serve_loop() {
        let mut queue = new_queue();
        assert!(queue.reopen_wanted().is_none());
        let identifier = file_store::Identifier { name: "x", version: VERSION };
        queue.run(0, Event::StoreLost(identifier));
        assert_eq!(queue.reopen_wanted().map(|i| (i.name, i.version)), Some(("x", VERSION)));
        assert!(queue.reopen_wanted().is_none());
        queue.opened(
            0,
            identifier,
            Store::handles(&MemoryRoot::new(), identifier.name, identifier.version).1,
        );
        assert!(queue.events.is_empty());
    }

    #[test]
    fn a_store_another_page_occupies_is_reopened_once_vacant_while_this_page_is_visible() {
        let visibility = |state| Event::Window(WindowEvent::Visibility { state });
        let mut queue = new_queue();
        queue.take_commands();
        let identifier = file_store::Identifier { name: "x", version: VERSION };

        queue.opened(0, identifier, Err(FileStoreError::NoModificationAllowed(String::new())));
        assert!(queue.take_commands().contains(&store::vacancy(identifier)));
        assert!(queue.reopen_wanted().is_none());

        queue.run(
            0,
            Event::Vacancy {
                name: store::tenancy(file_store::Identifier { name: "y", version: VERSION }),
            },
        );
        assert!(queue.reopen_wanted().is_none());

        queue.run(0, visibility(VisibilityState::Hidden));
        queue.run(0, Event::Vacancy { name: store::tenancy(identifier) });
        assert!(queue.reopen_wanted().is_none());
        queue.run(0, visibility(VisibilityState::Visible));
        assert_eq!(queue.reopen_wanted().map(|i| (i.name, i.version)), Some(("x", VERSION)));
        queue.run(0, visibility(VisibilityState::Hidden));
        queue.run(0, visibility(VisibilityState::Visible));
        queue.run(0, Event::Vacancy { name: store::tenancy(identifier) });
        assert!(queue.reopen_wanted().is_none());

        queue.take_commands();
        queue.opened(
            0,
            identifier,
            Store::handles(&MemoryRoot::new(), identifier.name, identifier.version).1,
        );
        assert!(queue.take_commands().contains(&store::occupancy(identifier)));
    }

    #[test]
    fn a_store_that_fails_for_another_reason_is_not_awaited() {
        let mut queue = new_queue();
        queue.take_commands();
        let identifier = file_store::Identifier { name: "x", version: VERSION };

        queue.opened(0, identifier, Err(FileStoreError::InvalidState(String::new())));
        assert!(!queue.take_commands().contains(&store::vacancy(identifier)));
        queue.run(0, Event::Vacancy { name: store::tenancy(identifier) });
        assert!(queue.reopen_wanted().is_none());
    }
}
