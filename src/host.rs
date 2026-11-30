use alloc::{string::String, vec::Vec};
use core::{
    clone::Clone,
    cmp::{Eq, PartialEq},
    fmt::Debug,
    marker::Copy,
    option::Option::{self, None, Some},
    primitive::{bool, char, f32, f64, i32, str, u8, u16, u32},
};

use arbitrary_int::{traits::Integer, u1, u2};

use crate::{
    Error, Input, Output, bit,
    event::{Event, ResponseChunk, WindowEvent},
};

// === send operation ===

#[derive(Debug, PartialEq)]
pub enum Command {
    SetText { id: dom::Id, value: String },
    SetValue { id: dom::Id, value: String },
    SetAttribute { id: dom::Id, attribute: Attribute, value: String },
    RemoveAttribute { id: dom::Id, attribute: Attribute },
    AddClass { id: dom::Id, value: ClassName },
    RemoveClass { id: dom::Id, value: ClassName },
    SetStyle { id: dom::Id, property: StyleProperty, value: StyleValue },
    RemoveStyle { id: dom::Id, property: StyleProperty },
    ShowModal { id: dom::Id },
    Close { id: dom::Id },
    Focus { id: dom::Id },
    JsFn { id: dom::Id, name: FnName },
    Fetch { request: u32, method: Method, path: String, body: Vec<u8> },
    Reload,
    Error { error: Error },
    ReadFile { id: dom::Id, request: u32 },
    SetQueryParameter { value: String },
    SetTimeout { request: u32, delay_in_ms: u32 },
}

/// ```
/// # use app::{Output, host::{Command, dom}};
/// let mut frame = Vec::new();
/// Command::Focus { id: dom::Id::new(&[(dom::Tag::Body, None)]) }.encode(&mut frame);
/// assert_eq!(frame[0], 11);
/// ```
impl Output for Command {
    fn encode(&self, frame: &mut Vec<u8>) {
        match *self {
            Command::SetText { ref id, ref value } => {
                frame.push(1);
                id.encode(frame);
                str::encode(value, frame);
            }
            Command::SetValue { ref id, ref value } => {
                frame.push(2);
                id.encode(frame);
                str::encode(value, frame);
            }
            Command::SetAttribute { ref id, attribute, ref value } => {
                frame.push(3);
                id.encode(frame);
                attribute.encode(frame);
                str::encode(value, frame);
            }
            Command::RemoveAttribute { ref id, attribute } => {
                frame.push(4);
                id.encode(frame);
                attribute.encode(frame);
            }
            Command::AddClass { ref id, value } => {
                frame.push(5);
                id.encode(frame);
                value.encode(frame);
            }
            Command::RemoveClass { ref id, value } => {
                frame.push(6);
                id.encode(frame);
                value.encode(frame);
            }
            Command::SetStyle { ref id, property, ref value } => {
                frame.push(7);
                id.encode(frame);
                property.encode(frame);
                value.encode(frame);
            }
            Command::RemoveStyle { ref id, property } => {
                frame.push(8);
                id.encode(frame);
                property.encode(frame);
            }
            Command::ShowModal { ref id } => {
                frame.push(9);
                id.encode(frame);
            }
            Command::Close { ref id } => {
                frame.push(10);
                id.encode(frame);
            }
            Command::Focus { ref id } => {
                frame.push(11);
                id.encode(frame);
            }
            Command::JsFn { ref id, name } => {
                frame.push(12);
                id.encode(frame);
                name.encode(frame);
            }
            Command::Fetch { request, method, ref path, ref body } => {
                frame.push(14);
                request.encode(frame);
                method.encode(frame);
                str::encode(path, frame);
                <[u8]>::encode(body, frame);
            }
            Command::Reload => frame.push(15),
            Command::Error { ref error } => {
                frame.push(13);
                error.encode(frame);
            }
            Command::ReadFile { ref id, request } => {
                frame.push(16);
                id.encode(frame);
                request.encode(frame);
            }
            Command::SetQueryParameter { ref value } => {
                frame.push(17);
                str::encode(value, frame);
            }
            Command::SetTimeout { request, delay_in_ms } => {
                frame.push(18);
                request.encode(frame);
                delay_in_ms.encode(frame);
            }
        }
    }
}

crate::wire_enum!(u16: Attribute, ClassName, FnName, Keyword, StyleProperty; u8: Method, Unit);

/// ```
/// # use app::host::parse_url_search_params;
/// let pairs = parse_url_search_params("a=1&b=%E4%BA%88+%E5%AE%9A&a=2");
/// assert_eq!(
///     pairs,
///     [
///         (String::from("a"), String::from("1")),
///         (String::from("b"), String::from("予 定")),
///         (String::from("a"), String::from("2")),
///     ]
/// );
/// ```
pub fn parse_url_search_params(input: &str) -> Vec<(String, String)> {
    input
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode_component(key), decode_component(value))
        })
        .collect()
}

fn decode_component(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        index += 1;
        match byte {
            b'+' => decoded.push(b' '),
            b'%' => match bytes.get(index..index + 2).and_then(parse_hex) {
                Some(value) => {
                    decoded.push(value);
                    index += 2;
                }
                None => decoded.push(b'%'),
            },
            other => decoded.push(other),
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn parse_hex(digits: &[u8]) -> Option<u8> {
    let high = (digits[0] as char).to_digit(16)?;
    let low = (digits[1] as char).to_digit(16)?;
    Some((high << 4 | low) as u8)
}

// === receive (canvas event) ===

#[derive(Clone)]
pub struct CanvasEvent {
    pub event_type: EventType,
    pub id:         dom::Id,
    pub key:        KeyName,
    pub flags:      Flags,
    pub value:      String,
    pub client_x:   f64,
    pub client_y:   f64,
    pub local_x:    f64,
    pub local_y:    f64,
    pub time_stamp: f64,
    pub pointer_id: u32,
}

bit::field! {
    pub Alt(u1),
    pub Ctrl(u1),
    pub Meta(u1),
    pub Repeat(u1),
    pub Shift(u1),
}

bit::composite! {
    pub struct Flags { PointerButton, Alt, Ctrl, Meta, Repeat, Shift }
}

impl Input<'_> for Flags {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self::from_le_bytes([u8::decode(input)?]))
    }
}

impl CanvasEvent {
    pub fn root_origin(&self) -> (f64, f64) {
        (self.client_x - self.local_x, self.client_y - self.local_y)
    }

    pub fn alt(&self) -> bool {
        self.flags.get::<Alt>().0 == u1::MAX
    }

    pub fn ctrl(&self) -> bool {
        self.flags.get::<Ctrl>().0 == u1::MAX
    }

    pub fn meta(&self) -> bool {
        self.flags.get::<Meta>().0 == u1::MAX
    }

    pub fn repeat(&self) -> bool {
        self.flags.get::<Repeat>().0 == u1::MAX
    }

    pub fn shift(&self) -> bool {
        self.flags.get::<Shift>().0 == u1::MAX
    }

    pub fn button(&self) -> PointerButton {
        self.flags.get::<PointerButton>()
    }
}

crate::enumerate! {
    /// init.js key_flags BUTTONS
    pub PointerButton(u2) {
        Other,
        Auxiliary,
        Main,
        Secondary,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Attribute {
    AriaCurrent = 1,
    Checked,
    Content,
    DataColorScheme,
    DataInlineAlign,
    DataSurround,
    Disabled,
    Hidden,
    Href,
    Lang,
    Max,
    Src,
    Type,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClassName {
    Hide = 1,
    Show,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keyword {
    Default = 1,
    EwResize,
    Grab,
    NeswResize,
    NsResize,
    NwseResize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StyleProperty {
    Background = 1,
    Color,
    Cursor,
    GridTemplateColumns,
    GridTemplateRows,
    Height,
    Translate,
    Width,
    ZIndex,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unit {
    Em = 1,
    Percentage,
    Px,
    Rem,
    Vh,
    Vmax,
    Vmin,
    Vw,
}

#[derive(Clone, PartialEq, Debug)]
pub enum StyleValue {
    Integer(i32),
    Keyword(Keyword),
    Length(f32, Unit),
    List(Vec<StyleValue>),
    Number(f32),
    Text(String),
}

impl Output for StyleValue {
    fn encode(&self, frame: &mut Vec<u8>) {
        match self {
            Self::Integer(value) => {
                frame.push(1);
                value.encode(frame);
            }
            Self::Keyword(keyword) => {
                frame.push(2);
                keyword.encode(frame);
            }
            Self::Length(value, unit) => {
                frame.push(3);
                value.encode(frame);
                unit.encode(frame);
            }
            Self::List(items) => {
                frame.push(4);
                frame.push(items.len() as u8);
                for item in items {
                    item.encode(frame);
                }
            }
            Self::Number(value) => {
                frame.push(5);
                value.encode(frame);
            }
            Self::Text(text) => {
                frame.push(6);
                str::encode(text, frame);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FnName {
    CopyText = 1,
    ExitFullscreen,
    HideToast,
    RequestFullscreen,
    ShowToast,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    Delete = 1,
    Get,
    Post,
    Put,
}

crate::enumerate! {
    /// init.js EVENT_TYPES
    pub EventType(u8) {
        Other,
        Cancel,
        Change,
        Click,
        Close,
        ContextMenu,
        Copy,
        Cut,
        Drop,
        FocusIn,
        FocusOut,
        Input,
        KeyDown,
        KeyUp,
        Paste,
        PointerCancel,
        PointerDown,
        PointerMove,
        PointerUp,
        Scroll,
        Submit,
    }
}

crate::enumerate! {
    pub KeyName(u8) {
        Other,
        A,
        Alt,
        AltGraph,
        Ampersand,
        Apostrophe,
        ArrowDown,
        ArrowLeft,
        ArrowRight,
        ArrowUp,
        Asterisk,
        B,
        Backspace,
        C,
        CapsLock,
        CircumflexAccent,
        Colon,
        Comma,
        CommercialAt,
        ContextMenu,
        Control,
        D,
        Delete,
        DigitEight,
        DigitFive,
        DigitFour,
        DigitNine,
        DigitOne,
        DigitSeven,
        DigitSix,
        DigitThree,
        DigitTwo,
        DigitZero,
        DollarSign,
        E,
        End,
        Enter,
        EqualsSign,
        Escape,
        ExclamationMark,
        F,
        F1,
        F2,
        F3,
        F4,
        F5,
        F6,
        F7,
        F8,
        F9,
        F10,
        F11,
        F12,
        FullStop,
        G,
        GraveAccent,
        GreaterThanSign,
        H,
        Home,
        HyphenMinus,
        I,
        Insert,
        J,
        K,
        L,
        LeftCurlyBracket,
        LeftParenthesis,
        LeftSquareBracket,
        LessThanSign,
        LowLine,
        M,
        Meta,
        N,
        NumberSign,
        O,
        P,
        PageDown,
        PageUp,
        PercentSign,
        PlusSign,
        Q,
        QuestionMark,
        QuotationMark,
        R,
        ReverseSolidus,
        RightCurlyBracket,
        RightParenthesis,
        RightSquareBracket,
        S,
        Semicolon,
        Shift,
        Solidus,
        Space,
        T,
        Tab,
        Tilde,
        U,
        V,
        VerticalLine,
        W,
        X,
        Y,
        Z,
    }
}

crate::enumerate! {
    pub FullscreenEvent(u8) {
        Other,
        Change,
        Error,
    }
}

crate::enumerate! {
    /// init.js VISIBILITY_STATES
    pub VisibilityState(u8) {
        Other,
        Hidden,
        Visible,
    }
}

// === receive (event frame) ===

/// ```
/// # use app::{Input, event::{Event, WindowEvent}};
/// assert!(matches!(Event::decode(&mut &[8][..]), Some(Event::Window(WindowEvent::PageHide))));
/// assert!(Event::decode(&mut &[200][..]).is_none());
/// assert!(Event::decode(&mut &[][..]).is_none());
/// ```
impl Input<'_> for Event {
    fn decode(source: &mut &[u8]) -> Option<Self> {
        let mut input = *source;
        let kind = u8::decode(&mut input)?;
        let event = match kind {
            1 => Event::Canvas(CanvasEvent {
                event_type: EventType::from(u8::decode(&mut input)?),
                id:         Input::decode(&mut input)?,
                key:        KeyName::from(u8::decode(&mut input)?),
                flags:      Input::decode(&mut input)?,
                value:      Input::decode(&mut input)?,
                client_x:   f32::decode(&mut input)? as f64,
                client_y:   f32::decode(&mut input)? as f64,
                local_x:    f32::decode(&mut input)? as f64,
                local_y:    f32::decode(&mut input)? as f64,
                time_stamp: Input::decode(&mut input)?,
                pointer_id: Input::decode(&mut input)?,
            }),
            2 => Event::Window(WindowEvent::Resize {
                width_in_px:  f32::decode(&mut input)? as f64,
                height_in_px: f32::decode(&mut input)? as f64,
            }),
            3 => Event::Window(WindowEvent::Scroll {
                x_in_px: f32::decode(&mut input)? as f64,
                y_in_px: f32::decode(&mut input)? as f64,
            }),
            4 => Event::Window(WindowEvent::Visibility {
                state: VisibilityState::from(u8::decode(&mut input)?),
            }),
            5 => Event::ResponseChunk(ResponseChunk {
                request: Input::decode(&mut input)?,
                status:  Input::decode(&mut input)?,
                last:    u8::decode(&mut input)? != 0,
                bytes:   Input::decode(&mut input)?,
            }),
            6 => Event::Window(WindowEvent::Fullscreen(FullscreenEvent::from(u8::decode(
                &mut input,
            )?))),
            8 => Event::Window(WindowEvent::PageHide),
            9 => Event::Timeout(Input::decode(&mut input)?),
            _ => return None,
        };
        *source = input;
        Some(event)
    }
}

#[cfg(test)]
mod event_frame_tests {
    use alloc::vec::Vec;
    use core::matches;

    use super::{identifier, *};
    use crate::{
        Rng,
        event::{Event, WindowEvent},
    };

    fn decode_event(frame: &[u8]) -> Option<Event> {
        Event::decode(&mut { frame })
    }

    type Part<'a> = dyn Fn(&mut Vec<u8>) + 'a;

    fn pack(kind: u8, parts: &[&Part<'_>]) -> Vec<u8> {
        let mut frame = Vec::new();
        frame.push(kind);
        for part in parts {
            part(&mut frame);
        }
        frame
    }

    fn float(rng: &mut Rng) -> f32 {
        (rng.next_u64() as i32) as f32 / 8.0
    }

    fn assert_decodes_only_whole(frame: &[u8], seed: u64) {
        assert!(decode_event(frame).is_some(), "seed {seed}");
        for cut in 0..frame.len() {
            assert!(decode_event(&frame[..cut]).is_none(), "seed {seed} cut {cut}");
        }
    }

    #[test]
    fn random_frames_decode_to_their_fields_and_every_proper_prefix_is_rejected() {
        let names = [
            "CANVAS",
            "RESIZE",
            "SCROLL",
            "VISIBILITY",
            "RESPONSE_CHUNK",
            "FULLSCREEN",
            "PAGEHIDE",
            "TIMEOUT",
        ];
        assert_eq!(identifier::names("EVENT_IDENTIFIER"), names);
        for seed in 0..500 {
            let mut rng = Rng::new(seed);
            match names[rng.below(names.len())] {
                "CANVAS" => {
                    let (kind, key, flags) =
                        (rng.next_u64() as u8, rng.next_u64() as u8, rng.next_u64() as u8);
                    let (id, value) = (rng.id(), rng.string());
                    let coordinates =
                        [float(&mut rng), float(&mut rng), float(&mut rng), float(&mut rng)];
                    let (time, pointer) =
                        (rng.next_u64() as i32 as f64 / 4.0, rng.next_u64() as u32);
                    let frame = pack(
                        identifier::event("CANVAS"),
                        &[
                            &|f| f.push(kind),
                            &|f| id.encode(f),
                            &|f| f.push(key),
                            &|f| f.push(flags),
                            &|f| str::encode(&value, f),
                            &|f| coordinates.iter().for_each(|c| c.encode(f)),
                            &|f| time.encode(f),
                            &|f| pointer.encode(f),
                        ],
                    );
                    assert_decodes_only_whole(&frame, seed);
                    let Some(Event::Canvas(event)) = decode_event(&frame) else {
                        panic!("seed {seed}: not a canvas event");
                    };
                    assert_eq!(event.event_type, EventType::from(kind), "seed {seed}");
                    assert_eq!(event.key, KeyName::from(key), "seed {seed}");
                    assert_eq!(
                        (&event.id, &event.value, event.flags),
                        (&id, &value, Flags::from_le_bytes([flags])),
                        "seed {seed}"
                    );
                    let [x, y, local_x, local_y] = coordinates.map(f64::from);
                    assert_eq!(
                        (event.client_x, event.client_y, event.local_x, event.local_y),
                        (x, y, local_x, local_y)
                    );
                    assert_eq!(
                        (event.time_stamp, event.pointer_id),
                        (time, pointer),
                        "seed {seed}"
                    );
                    assert_eq!(event.root_origin(), (x - local_x, y - local_y), "seed {seed}");
                }
                name @ ("RESIZE" | "SCROLL") => {
                    let (a, b) = (float(&mut rng), float(&mut rng));
                    let frame =
                        pack(identifier::event(name), &[&|f| a.encode(f), &|f| b.encode(f)]);
                    assert_decodes_only_whole(&frame, seed);
                    let (a, b) = (f64::from(a), f64::from(b));
                    match decode_event(&frame) {
                        Some(Event::Window(WindowEvent::Resize { width_in_px, height_in_px }))
                            if name == "RESIZE" =>
                        {
                            assert_eq!((width_in_px, height_in_px), (a, b), "seed {seed}")
                        }
                        Some(Event::Window(WindowEvent::Scroll { x_in_px, y_in_px }))
                            if name == "SCROLL" =>
                        {
                            assert_eq!((x_in_px, y_in_px), (a, b), "seed {seed}")
                        }
                        _ => panic!("seed {seed}: wrong window event"),
                    }
                }
                "VISIBILITY" => {
                    let state = rng.next_u64() as u8;
                    let frame = pack(identifier::event("VISIBILITY"), &[&|f| f.push(state)]);
                    assert_decodes_only_whole(&frame, seed);
                    let Some(Event::Window(WindowEvent::Visibility { state: decoded })) =
                        decode_event(&frame)
                    else {
                        panic!("seed {seed}: not a visibility event");
                    };
                    assert_eq!(decoded, VisibilityState::from(state), "seed {seed}");
                }
                "FULLSCREEN" => {
                    let event = rng.next_u64() as u8;
                    let frame = pack(identifier::event("FULLSCREEN"), &[&|f| f.push(event)]);
                    assert_decodes_only_whole(&frame, seed);
                    let Some(Event::Window(WindowEvent::Fullscreen(decoded))) =
                        decode_event(&frame)
                    else {
                        panic!("seed {seed}: not a fullscreen event");
                    };
                    assert_eq!(decoded, FullscreenEvent::from(event), "seed {seed}");
                }
                "RESPONSE_CHUNK" => {
                    let (request, status, last) =
                        (rng.next_u64() as u32, rng.next_u64() as u16, rng.next_u64() as u8);
                    let length = rng.below(40);
                    let bytes = rng.bytes(length);
                    let frame = pack(
                        identifier::event("RESPONSE_CHUNK"),
                        &[&|f| request.encode(f), &|f| status.encode(f), &|f| f.push(last), &|f| {
                            <[u8]>::encode(&bytes, f)
                        }],
                    );
                    assert_decodes_only_whole(&frame, seed);
                    let Some(Event::ResponseChunk(chunk)) = decode_event(&frame) else {
                        panic!("seed {seed}: not a response chunk");
                    };
                    assert_eq!(
                        (chunk.request, chunk.status, chunk.last, chunk.bytes),
                        (request, status, last != 0, bytes)
                    );
                }
                "TIMEOUT" => {
                    let request = rng.next_u64() as u32;
                    let frame = pack(identifier::event("TIMEOUT"), &[&|f| request.encode(f)]);
                    assert_decodes_only_whole(&frame, seed);
                    let Some(Event::Timeout(decoded)) = decode_event(&frame) else {
                        panic!("seed {seed}: not a timeout");
                    };
                    assert_eq!(decoded, request);
                }
                _ => assert!(matches!(
                    decode_event(&[identifier::event("PAGEHIDE")]),
                    Some(Event::Window(WindowEvent::PageHide))
                )),
            }
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic_and_unknown_kinds_are_rejected() {
        let known = [
            "CANVAS",
            "RESIZE",
            "SCROLL",
            "VISIBILITY",
            "RESPONSE_CHUNK",
            "FULLSCREEN",
            "PAGEHIDE",
            "TIMEOUT",
        ]
        .map(identifier::event);
        for seed in 0..2000 {
            let mut rng = Rng::new(seed);
            let length = rng.below(80);
            let mut frame = rng.bytes(length);
            if rng.chance(30) && !frame.is_empty() {
                frame[0] = known[rng.below(known.len())];
            }
            let decoded = decode_event(&frame);
            if frame.first().is_none_or(|kind| !known.contains(kind)) {
                assert!(decoded.is_none(), "seed {seed}");
            }
        }
    }
}

// === dom (rust item <=> element id) ===

pub mod dom {
    use alloc::vec::Vec;
    use core::{
        clone::Clone,
        cmp::PartialEq,
        fmt::Debug,
        iter::Iterator,
        option::Option::{self, None, Some},
        primitive::{u8, u32, usize},
    };

    use super::{Input, Output};

    crate::enumerate! {
        /// init.js::TAGS
        pub Tag(u8) {
            Other,
            A,
            Article,
            Body,
            Button,
            Code,
            Dd,
            Dialog,
            Div,
            Dl,
            Dt,
            Em,
            Fieldset,
            Footer,
            Form,
            H1,
            H2,
            H3,
            H4,
            H5,
            Header,
            Hgroup,
            Html,
            Input,
            Kbd,
            Label,
            Li,
            Main,
            Meta,
            Nav,
            Ol,
            Option,
            Output,
            P,
            Section,
            Select,
            Small,
            Span,
            Strong,
            Table,
            Tbody,
            Td,
            Textarea,
            Th,
            Thead,
            Title,
            Toast,
            Tr,
            Ul,
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Segment {
        pub tag: Tag,
        pub n:   Option<u32>,
    }

    /// element id
    #[derive(Debug, Clone, PartialEq)]
    pub struct Id(pub Vec<Segment>);

    impl Id {
        pub fn new(segs: &[(Tag, Option<u32>)]) -> Self {
            Self(segs.iter().map(|(tag, n)| Segment { tag: *tag, n: *n }).collect())
        }
    }

    impl Output for Id {
        fn encode(&self, output: &mut Vec<u8>) {
            output.push(self.0.len() as u8);
            for segment in &self.0 {
                output.push(u8::from(segment.tag));
                segment.n.unwrap_or(u32::MAX).encode(output);
            }
        }
    }

    impl Input<'_> for Id {
        fn decode(input: &mut &[u8]) -> Option<Self> {
            let count = u8::decode(input)? as usize;
            let mut segments = Vec::with_capacity(count);
            for _ in 0..count {
                let tag = Tag::from(u8::decode(input)?);
                let number = u32::decode(input)?;
                segments
                    .push(Segment { tag, n: if number == u32::MAX { None } else { Some(number) } });
            }
            Some(Self(segments))
        }
    }
}

#[cfg(test)]
mod wire_tests {
    use alloc::{format, string::String, vec, vec::Vec};

    use super::*;
    use crate::{
        Rng,
        arena::{ArenaError, PanicError},
        bit::Composite,
        event::EventError,
    };

    const INIT_JS: &str = include_str!("../distribution/init.js");

    const SYMBOLS: [(&str, &str); 42] = [
        ("Ampersand", "&"),
        ("Apostrophe", "'"),
        ("Asterisk", "*"),
        ("CircumflexAccent", "^"),
        ("Colon", ":"),
        ("Comma", ","),
        ("CommercialAt", "@"),
        ("DigitEight", "8"),
        ("DigitFive", "5"),
        ("DigitFour", "4"),
        ("DigitNine", "9"),
        ("DigitOne", "1"),
        ("DigitSeven", "7"),
        ("DigitSix", "6"),
        ("DigitThree", "3"),
        ("DigitTwo", "2"),
        ("DigitZero", "0"),
        ("DollarSign", "$"),
        ("EqualsSign", "="),
        ("ExclamationMark", "!"),
        ("FullStop", "."),
        ("GraveAccent", "`"),
        ("GreaterThanSign", ">"),
        ("HyphenMinus", "-"),
        ("LeftCurlyBracket", "{"),
        ("LeftParenthesis", "("),
        ("LeftSquareBracket", "["),
        ("LessThanSign", "<"),
        ("LowLine", "_"),
        ("NumberSign", "#"),
        ("PercentSign", "%"),
        ("PlusSign", "+"),
        ("QuestionMark", "?"),
        ("QuotationMark", "\""),
        ("ReverseSolidus", "\\"),
        ("RightCurlyBracket", "}"),
        ("RightParenthesis", ")"),
        ("RightSquareBracket", "]"),
        ("Semicolon", ";"),
        ("Solidus", "/"),
        ("Tilde", "~"),
        ("VerticalLine", "|"),
    ];

    fn unquote(entry: &str) -> String {
        let inner = &entry[1..entry.len() - 1];
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                out.push(chars.next().unwrap());
            } else {
                out.push(c);
            }
        }
        out
    }

    fn js_array(name: &str) -> Vec<String> {
        let head = format!("const {name} = [\n");
        let start = INIT_JS.find(&head).unwrap_or_else(|| panic!("{name} not found")) + head.len();
        let end = start + INIT_JS[start..].find("\n];").unwrap();
        INIT_JS[start..end]
            .lines()
            .map(|line| {
                let entry = line.trim().trim_end_matches(',');
                if entry == "null" { String::new() } else { unquote(entry) }
            })
            .collect()
    }

    fn snake(name: &str) -> String {
        let mut out = String::new();
        for (i, c) in name.chars().enumerate() {
            if c.is_ascii_uppercase() {
                if i > 0 {
                    out.push('_');
                }
                out.push(c.to_ascii_lowercase());
            } else {
                out.push(c);
            }
        }
        out
    }

    fn key_string(key: KeyName) -> String {
        let name = format!("{key:?}");
        if name == "Space" {
            return String::from(" ");
        }
        if name.len() == 1 {
            return name.to_lowercase();
        }
        match SYMBOLS.iter().find(|(variant, _)| *variant == name) {
            Some((_, key)) => String::from(*key),
            None => name,
        }
    }

    fn id_bytes() -> [u8; 11] {
        [2, 20, 255, 255, 255, 255, 4, 3, 0, 0, 0]
    }

    fn header_button_3() -> dom::Id {
        dom::Id::new(&[(dom::Tag::Header, None), (dom::Tag::Button, Some(3))])
    }

    #[test]
    fn buttons_match_init_js() {
        // index == MouseEvent.button, value == alphabetical rank
        let js = js_array("BUTTONS");
        let mut sorted = js.clone();
        sorted.sort();
        for (i, name) in sorted.iter().enumerate() {
            let button = PointerButton::from(u2::new(i as u8 + 1));
            assert_eq!(&format!("{button:?}").to_lowercase(), name, "rank {i}");
        }
        assert_eq!(js, ["main", "auxiliary", "secondary"]);
        assert_eq!(PointerButton::LIST.len(), js.len() + 1);
        assert_eq!(PointerButton::from(u2::new(0)), PointerButton::Other);
    }

    #[test]
    fn key_names_match_init_js() {
        let js = js_array("KEY_NAMES");
        assert_eq!(js[0], "");
        for (i, name) in js.iter().enumerate().skip(1) {
            assert_eq!(&key_string(KeyName::from(i as u8)), name, "index {i}");
        }
        assert_eq!(KeyName::from(js.len() as u8), KeyName::Other);
        assert_eq!(KeyName::from(0), KeyName::Other);
    }

    #[test]
    fn event_types_match_init_js() {
        let js = js_array("EVENT_TYPES");
        assert_eq!(js[0], "");
        for (i, name) in js.iter().enumerate().skip(1) {
            let event_type = EventType::from(i as u8);
            assert_eq!(&format!("{event_type:?}").to_lowercase(), name, "index {i}");
        }
        assert_eq!(EventType::from(js.len() as u8), EventType::Other);
        assert_eq!(EventType::from(0), EventType::Other);
    }

    #[test]
    fn tags_match_init_js() {
        let js = js_array("TAGS");
        assert_eq!(js[0], "");
        for (i, name) in js.iter().enumerate().skip(1) {
            let tag = dom::Tag::from(i as u8);
            assert_eq!(&format!("{tag:?}").to_lowercase(), name, "index {i}");
            assert_eq!(u8::from(tag) as usize, i);
        }
        assert_eq!(dom::Tag::from(js.len() as u8), dom::Tag::Other);
        assert_eq!(u8::from(dom::Tag::Other), 0);
    }

    #[test]
    fn visibility_states_match_init_js() {
        let js = js_array("VISIBILITY_STATES");
        assert_eq!(js[0], "");
        for (i, name) in js.iter().enumerate().skip(1) {
            let state = VisibilityState::from(i as u8);
            assert_eq!(&format!("{state:?}").to_lowercase(), name, "index {i}");
        }
        assert_eq!(VisibilityState::from(js.len() as u8), VisibilityState::Other);
        assert_eq!(VisibilityState::from(0), VisibilityState::Other);
    }

    #[test]
    fn fullscreen_events_match_init_js() {
        let js = js_array("FULLSCREEN_EVENTS");
        assert_eq!(js[0], "");
        for (i, name) in js.iter().enumerate().skip(1) {
            let event = FullscreenEvent::from(i as u8);
            assert_eq!(&format!("fullscreen{event:?}").to_lowercase(), name, "index {i}");
        }
        assert_eq!(FullscreenEvent::from(js.len() as u8), FullscreenEvent::Other);
        assert_eq!(FullscreenEvent::from(0), FullscreenEvent::Other);
    }

    #[test]
    fn command_tables_match_init_js() {
        let tables: [(&str, Vec<(u16, String)>); 2] = [
            (
                "CLASS_NAMES",
                vec![
                    (ClassName::Hide as u16, format!("{:?}", ClassName::Hide)),
                    (ClassName::Show as u16, format!("{:?}", ClassName::Show)),
                ],
            ),
            (
                "FN_NAMES",
                vec![
                    (FnName::CopyText as u16, format!("{:?}", FnName::CopyText)),
                    (FnName::ExitFullscreen as u16, format!("{:?}", FnName::ExitFullscreen)),
                    (FnName::HideToast as u16, format!("{:?}", FnName::HideToast)),
                    (FnName::RequestFullscreen as u16, format!("{:?}", FnName::RequestFullscreen)),
                    (FnName::ShowToast as u16, format!("{:?}", FnName::ShowToast)),
                ],
            ),
        ];
        for (name, variants) in tables {
            let js = js_array(name);
            assert_eq!(js[0], "", "{name}[0]");
            assert_eq!(js.len(), variants.len() + 1, "{name} length");
            for (value, debug) in variants {
                assert!(value >= 1, "{name} uses 0");
                assert_eq!(js[value as usize], snake(&debug), "{name}[{value}]");
            }
        }
    }

    #[test]
    fn style_tables_match_init_js() {
        let tables: [(&str, Vec<(u16, &str)>); 4] = [
            (
                "ATTRIBUTES",
                vec![
                    (Attribute::AriaCurrent as u16, "aria-current"),
                    (Attribute::Checked as u16, "checked"),
                    (Attribute::Content as u16, "content"),
                    (Attribute::DataColorScheme as u16, "data-color-scheme"),
                    (Attribute::DataInlineAlign as u16, "data-inline-align"),
                    (Attribute::DataSurround as u16, "data-surround"),
                    (Attribute::Disabled as u16, "disabled"),
                    (Attribute::Hidden as u16, "hidden"),
                    (Attribute::Href as u16, "href"),
                    (Attribute::Lang as u16, "lang"),
                    (Attribute::Max as u16, "max"),
                    (Attribute::Src as u16, "src"),
                    (Attribute::Type as u16, "type"),
                ],
            ),
            (
                "STYLE_KEYWORDS",
                vec![
                    (Keyword::Default as u16, "default"),
                    (Keyword::EwResize as u16, "ew-resize"),
                    (Keyword::Grab as u16, "grab"),
                    (Keyword::NeswResize as u16, "nesw-resize"),
                    (Keyword::NsResize as u16, "ns-resize"),
                    (Keyword::NwseResize as u16, "nwse-resize"),
                ],
            ),
            (
                "STYLE_PROPERTIES",
                vec![
                    (StyleProperty::Background as u16, "background"),
                    (StyleProperty::Color as u16, "color"),
                    (StyleProperty::Cursor as u16, "cursor"),
                    (StyleProperty::GridTemplateColumns as u16, "grid-template-columns"),
                    (StyleProperty::GridTemplateRows as u16, "grid-template-rows"),
                    (StyleProperty::Height as u16, "height"),
                    (StyleProperty::Translate as u16, "translate"),
                    (StyleProperty::Width as u16, "width"),
                    (StyleProperty::ZIndex as u16, "z-index"),
                ],
            ),
            (
                "STYLE_UNITS",
                vec![
                    (Unit::Em as u16, "em"),
                    (Unit::Percentage as u16, "%"),
                    (Unit::Px as u16, "px"),
                    (Unit::Rem as u16, "rem"),
                    (Unit::Vh as u16, "vh"),
                    (Unit::Vmax as u16, "vmax"),
                    (Unit::Vmin as u16, "vmin"),
                    (Unit::Vw as u16, "vw"),
                ],
            ),
        ];
        for (name, variants) in tables {
            let js = js_array(name);
            assert_eq!(js[0], "", "{name}[0]");
            assert_eq!(js.len(), variants.len() + 1, "{name} length");
            for (value, expected) in variants {
                assert!(value >= 1, "{name} uses 0");
                assert_eq!(js[value as usize], expected, "{name}[{value}]");
            }
        }
        let start = INIT_JS.find("function get_style_value(").unwrap();
        let body = &INIT_JS[start..start + INIT_JS[start..].find("\n}\n").unwrap()];
        for tag in 1..=6 {
            assert!(body.contains(&format!("case {tag}:")), "style value tag {tag} missing");
        }
    }

    #[test]
    fn commands_lead_with_their_identifier_in_init_js() {
        let id = header_button_3();
        let commands = [
            ("SET_TEXT", Command::SetText { id: id.clone(), value: String::new() }),
            ("SET_VALUE", Command::SetValue { id: id.clone(), value: String::new() }),
            (
                "SET_ATTRIBUTE",
                Command::SetAttribute {
                    id:        id.clone(),
                    attribute: Attribute::Hidden,
                    value:     String::new(),
                },
            ),
            (
                "REMOVE_ATTRIBUTE",
                Command::RemoveAttribute { id: id.clone(), attribute: Attribute::Hidden },
            ),
            ("ADD_CLASS", Command::AddClass { id: id.clone(), value: ClassName::Show }),
            ("REMOVE_CLASS", Command::RemoveClass { id: id.clone(), value: ClassName::Show }),
            (
                "SET_STYLE",
                Command::SetStyle {
                    id:       id.clone(),
                    property: StyleProperty::Width,
                    value:    StyleValue::Integer(0),
                },
            ),
            (
                "REMOVE_STYLE",
                Command::RemoveStyle { id: id.clone(), property: StyleProperty::Width },
            ),
            ("SHOW_MODAL", Command::ShowModal { id: id.clone() }),
            ("CLOSE", Command::Close { id: id.clone() }),
            ("FOCUS", Command::Focus { id: id.clone() }),
            ("JS_FN", Command::JsFn { id: id.clone(), name: FnName::ShowToast }),
            ("ERROR", Command::Error { error: Error::Event(EventError::Decode) }),
            (
                "FETCH",
                Command::Fetch {
                    request: 0,
                    method:  Method::Get,
                    path:    String::new(),
                    body:    Vec::new(),
                },
            ),
            ("RELOAD", Command::Reload),
            ("READ_FILE", Command::ReadFile { id: id.clone(), request: 0 }),
            ("SET_QUERY_PARAMETER", Command::SetQueryParameter { value: String::new() }),
            ("SET_TIMEOUT", Command::SetTimeout { request: 0, delay_in_ms: 0 }),
        ];
        assert_eq!(
            identifier::names("COMMAND_IDENTIFIER"),
            commands.iter().map(|(name, _)| *name).collect::<Vec<_>>()
        );
        for (name, command) in commands {
            let mut frame = Vec::new();
            command.encode(&mut frame);
            assert_eq!(frame[0], identifier::command(name), "{name}");
            assert!(INIT_JS.contains(&format!("COMMAND_IDENTIFIER.{name}")), "{name} not executed");
        }
    }

    #[test]
    fn methods_match_init_js() {
        assert_eq!(js_array("METHODS"), ["", "DELETE", "GET", "POST", "PUT"]);
        let mut methods = Vec::new();
        for method in [Method::Delete, Method::Get, Method::Post, Method::Put] {
            method.encode(&mut methods);
        }
        assert_eq!(methods, [1, 2, 3, 4]);
    }

    #[test]
    fn key_flags_match_init_js() {
        let start = INIT_JS.find("function key_flags(").unwrap();
        let body = &INIT_JS[start..start + INIT_JS[start..].find("\n}\n").unwrap()];
        let shifts: Vec<u32> = body
            .split("<< ")
            .skip(1)
            .map(|rest| {
                rest.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap()
            })
            .collect();
        assert!(body.contains("return button_index(e)\n"));
        assert_eq!(<Flags as Composite<PointerButton>>::POSITION, 0);
        assert_eq!(
            shifts,
            [
                <Flags as Composite<Alt>>::POSITION,
                <Flags as Composite<Ctrl>>::POSITION,
                <Flags as Composite<Meta>>::POSITION,
                <Flags as Composite<Repeat>>::POSITION,
                <Flags as Composite<Shift>>::POSITION,
            ]
        );
    }

    #[test]
    fn canvas_event_flags_are_independent_bits() {
        let event = |flags| CanvasEvent {
            event_type: EventType::KeyDown,
            id:         dom::Id::new(&[]),
            key:        KeyName::Enter,
            flags:      Flags::from_le_bytes([flags]),
            value:      String::new(),
            client_x:   0.0,
            client_y:   0.0,
            local_x:    0.0,
            local_y:    0.0,
            time_stamp: 0.0,
            pointer_id: 0,
        };
        let positions = [
            <Flags as Composite<Alt>>::POSITION,
            <Flags as Composite<Ctrl>>::POSITION,
            <Flags as Composite<Meta>>::POSITION,
            <Flags as Composite<Repeat>>::POSITION,
            <Flags as Composite<Shift>>::POSITION,
        ];
        for bit in 0..8u32 {
            let e = event(1 << bit);
            let got = [e.alt(), e.ctrl(), e.meta(), e.repeat(), e.shift()];
            let want = positions.map(|position| position == bit);
            assert_eq!(got, want, "bit {bit}");
        }
        let all = event(0xFF);
        assert!(all.alt() && all.ctrl() && all.meta() && all.repeat() && all.shift());

        for (flags, button) in [
            (0b00, PointerButton::Other),
            (0b01, PointerButton::Auxiliary),
            (0b10, PointerButton::Main),
            (0b11, PointerButton::Secondary),
        ] {
            let e = event(flags);
            assert_eq!(e.button(), button);
            assert!(!e.alt() && !e.ctrl() && !e.meta() && !e.repeat() && !e.shift());
        }
    }

    #[test]
    fn url_search_params_split_decode_and_keep_order() {
        let pairs = parse_url_search_params;
        let owned = |list: &[(&str, &str)]| {
            list.iter()
                .map(|(key, value)| (String::from(*key), String::from(*value)))
                .collect::<Vec<_>>()
        };
        assert!(pairs("").is_empty());
        assert_eq!(pairs("a=1&b=2"), owned(&[("a", "1"), ("b", "2")]));
        assert_eq!(pairs("a=1&a=2&a=3"), owned(&[("a", "1"), ("a", "2"), ("a", "3")]));
        assert_eq!(
            pairs("note=a+b%26c%3D%2B&empty=&bare"),
            owned(&[("note", "a b&c=+"), ("empty", ""), ("bare", ""),])
        );
        assert_eq!(pairs("t=%E4%BA%88%E5%AE%9A&&"), owned(&[("t", "予定")]));
        assert_eq!(pairs("a=%zz&b=%4&c=%"), owned(&[("a", "%zz"), ("b", "%4"), ("c", "%")]));
        assert_eq!(pairs("a=%FF"), owned(&[("a", "\u{FFFD}")]));
        assert_eq!(pairs("a%20b=c=d"), owned(&[("a b", "c=d")]));
    }

    #[test]
    fn random_frames_round_trip_and_every_proper_prefix_is_rejected() {
        type Fields = (u8, u16, u32, i32, u32, u64, String, Vec<u8>, dom::Id);
        fn decode_all(input: &mut &[u8]) -> Option<Fields> {
            Some((
                u8::decode(input)?,
                u16::decode(input)?,
                u32::decode(input)?,
                i32::decode(input)?,
                f32::decode(input)?.to_bits(),
                f64::decode(input)?.to_bits(),
                String::decode(input)?,
                <Vec<u8>>::decode(input)?,
                dom::Id::decode(input)?,
            ))
        }
        for seed in 0..500 {
            let mut rng = Rng::new(seed);
            let text = rng.string();
            let length = rng.below(30);
            let bytes = rng.bytes(length);
            let id = rng.id();
            let fields: Fields = (
                rng.next_u64() as u8,
                rng.next_u64() as u16,
                rng.next_u64() as u32,
                rng.next_u64() as i32,
                rng.next_u64() as u32,
                rng.next_u64(),
                text,
                bytes,
                id,
            );

            let mut frame = Vec::new();
            fields.0.encode(&mut frame);
            fields.1.encode(&mut frame);
            fields.2.encode(&mut frame);
            fields.3.encode(&mut frame);
            f32::from_bits(fields.4).encode(&mut frame);
            f64::from_bits(fields.5).encode(&mut frame);
            str::encode(&fields.6, &mut frame);
            <[u8]>::encode(&fields.7, &mut frame);
            fields.8.encode(&mut frame);

            let mut input = &frame[..];
            assert_eq!(decode_all(&mut input), Some(fields), "seed {seed}");
            assert!(input.is_empty(), "seed {seed}");
            for cut in 0..frame.len() {
                assert_eq!(decode_all(&mut &frame[..cut]), None, "seed {seed} cut {cut}");
            }
        }
    }

    #[test]
    fn strings_reject_invalid_utf8_and_overlong_lengths() {
        let mut invalid = Vec::new();
        2u16.encode(&mut invalid);
        invalid.extend_from_slice(&[0xFF, 0xFE]);
        assert_eq!(String::decode(&mut &invalid[..]), None);

        let mut too_long = Vec::new();
        5u16.encode(&mut too_long);
        too_long.extend_from_slice(b"abcd");
        assert_eq!(String::decode(&mut &too_long[..]), None);
    }

    #[test]
    fn commands_encode_to_their_documented_layouts() {
        let id = header_button_3();
        let with_id = |operation: u8, tail: &[u8]| {
            let mut frame = vec![operation];
            frame.extend_from_slice(&id_bytes());
            frame.extend_from_slice(tail);
            frame
        };
        let encode = |command: Command| {
            let mut frame = Vec::new();
            command.encode(&mut frame);
            frame
        };

        assert_eq!(
            encode(Command::SetText { id: id.clone(), value: String::from("hi") }),
            with_id(1, &[2, 0, b'h', b'i'])
        );
        assert_eq!(
            encode(Command::SetAttribute {
                id:        id.clone(),
                attribute: Attribute::Hidden,
                value:     String::from("x"),
            }),
            with_id(3, &[8, 0, 1, 0, b'x'])
        );
        assert_eq!(
            encode(Command::AddClass { id: id.clone(), value: ClassName::Show }),
            with_id(5, &[2, 0])
        );
        assert_eq!(
            encode(Command::SetStyle {
                id:       id.clone(),
                property: StyleProperty::Width,
                value:    StyleValue::Length(1.5, Unit::Px),
            }),
            with_id(7, &[8, 0, 3, 0, 0, 192, 63, 3])
        );
        assert_eq!(
            encode(Command::SetStyle {
                id:       id.clone(),
                property: StyleProperty::ZIndex,
                value:    StyleValue::Integer(-1),
            }),
            with_id(7, &[9, 0, 1, 255, 255, 255, 255])
        );
        assert_eq!(
            encode(Command::SetStyle {
                id:       id.clone(),
                property: StyleProperty::Cursor,
                value:    StyleValue::Keyword(Keyword::Grab),
            }),
            with_id(7, &[3, 0, 2, 3, 0])
        );
        assert_eq!(
            encode(Command::SetStyle {
                id:       id.clone(),
                property: StyleProperty::Background,
                value:    StyleValue::Text(String::from("red")),
            }),
            with_id(7, &[1, 0, 6, 3, 0, b'r', b'e', b'd'])
        );
        assert_eq!(
            encode(Command::SetStyle {
                id:       id.clone(),
                property: StyleProperty::Translate,
                value:    StyleValue::List(vec![
                    StyleValue::Length(1.5, Unit::Px),
                    StyleValue::Length(-2.5, Unit::Rem),
                ]),
            }),
            with_id(7, &[7, 0, 4, 2, 3, 0, 0, 192, 63, 3, 3, 0, 0, 32, 192, 4])
        );
        assert_eq!(
            encode(Command::SetStyle {
                id:       id.clone(),
                property: StyleProperty::Height,
                value:    StyleValue::Number(0.5),
            }),
            with_id(7, &[6, 0, 5, 0, 0, 0, 63])
        );
        assert_eq!(
            encode(Command::RemoveStyle { id: id.clone(), property: StyleProperty::Cursor }),
            with_id(8, &[3, 0])
        );
        assert_eq!(encode(Command::Focus { id: id.clone() }), with_id(11, &[]));
        assert_eq!(
            encode(Command::JsFn { id: id.clone(), name: FnName::ShowToast }),
            with_id(12, &[5, 0])
        );
        assert_eq!(
            encode(Command::Error { error: Error::Event(EventError::Decode) }),
            [13, 2, 2, 0, 1, 0, 0, 0]
        );
        assert_eq!(
            encode(Command::Error { error: Error::Arena(ArenaError::CommandOverflow) }),
            [13, 2, 1, 0, 1, 0, 0, 0]
        );
        let panic = encode(Command::Error {
            error: Error::Panic(PanicError {
                location: String::from("a.rs:1"),
                message:  String::from("boom"),
            }),
        });
        assert_eq!(&panic[..6], [13, 2, 3, 0, 1, 0]);
        assert_eq!(encode(Command::Reload), [15]);
        assert_eq!(
            encode(Command::ReadFile { id: id.clone(), request: 258 }),
            with_id(16, &[2, 1, 0, 0])
        );
        assert_eq!(
            encode(Command::SetQueryParameter { value: String::from("a=1") }),
            [17, 3, 0, b'a', b'=', b'1']
        );
        assert_eq!(
            encode(Command::SetTimeout { request: 258, delay_in_ms: 1500 }),
            [18, 2, 1, 0, 0, 220, 5, 0, 0]
        );
        assert_eq!(
            encode(Command::Fetch {
                request: 258,
                method:  Method::Post,
                path:    String::from("/a"),
                body:    vec![9, 8],
            }),
            [14, 2, 1, 0, 0, 3, 2, 0, b'/', b'a', 2, 0, 9, 8]
        );
        assert_eq!(
            &panic[6..],
            [12, 0, b'a', b'.', b'r', b's', b':', b'1', b':', b' ', b'b', b'o', b'o', b'm']
        );
    }
}

#[cfg(test)]
pub(crate) mod identifier {
    use alloc::{format, vec::Vec};
    use core::{
        iter::Iterator,
        option::Option::Some,
        primitive::{str, u8},
    };

    const INIT_JS: &str = include_str!("../distribution/init.js");

    fn entries(object: &str) -> impl Iterator<Item = (&'static str, &'static str)> {
        let head = format!("const {object} = Object.freeze({{\n");
        let start =
            INIT_JS.find(&head).unwrap_or_else(|| panic!("{object} not found")) + head.len();
        let end = start + INIT_JS[start..].find("\n});").unwrap();
        INIT_JS[start..end]
            .lines()
            .filter_map(|line| line.trim().trim_end_matches(',').split_once(": "))
    }

    pub(crate) fn names(object: &str) -> Vec<&'static str> {
        entries(object).map(|(name, _)| name).collect()
    }

    fn read(object: &str, name: &str) -> u8 {
        entries(object)
            .find_map(|(key, value)| if key == name { Some(value.parse().unwrap()) } else { None })
            .unwrap_or_else(|| panic!("{object}.{name} not found"))
    }

    pub(crate) fn command(name: &str) -> u8 {
        read("COMMAND_IDENTIFIER", name)
    }

    pub(crate) fn event(name: &str) -> u8 {
        read("EVENT_IDENTIFIER", name)
    }
}
