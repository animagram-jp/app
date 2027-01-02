use alloc::{string::String, vec::Vec};
#[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
use core::sync::atomic::Ordering;
use core::{
    clone::Clone,
    cmp::{Eq, PartialEq},
    fmt::Debug,
    marker::Copy,
    mem::size_of,
    option::Option::{self, None, Some},
    primitive::{bool, char, f32, f64, i32, str, u8, u16, u32, u64, usize},
    sync::atomic::AtomicBool,
};

use arbitrary_int::{traits::Integer, u1, u2};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::wasm_bindgen;

#[cfg(all(target_arch = "wasm32", any(feature = "file_store", target_feature = "atomics")))]
use crate::file_store::FileStoreError;
#[cfg(not(all(feature = "file_store", target_arch = "wasm32", not(test))))]
use crate::file_store::{MemoryRoot, MemoryStore, Opened};
use crate::{
    Error, Input, Output,
    arena::{ARENA, ArenaError, Ring},
    bit,
    event::{
        BODY_SIZE_MAX, ConnectionEvent, Event, FileEvent, Response, VisualViewportEvent,
        WindowEvent,
    },
    file_store::Identifier,
    queue::Queue,
};

pub const FETCH_SIZE_MAX: usize = size_of::<u8>()
    + size_of::<u32>()
    + size_of::<u8>()
    + size_of::<u16>()
    + u16::MAX as usize
    + size_of::<u16>()
    + BODY_SIZE_MAX;
pub const RESPONSE_SIZE_MAX: usize =
    size_of::<u8>() + size_of::<u32>() + size_of::<u16>() + size_of::<u16>() + BODY_SIZE_MAX;

#[derive(Debug, PartialEq)]
pub enum Command {
    Error { error: Error },
    Reload,
    SetText { id: dom::Id, value: String },
    SetValue { id: dom::Id, value: String },
    SetAttribute { id: dom::Id, attribute: Attribute, value: String },
    RemoveAttribute { id: dom::Id, attribute: Attribute },
    AddClass { id: dom::Id, class: ClassName },
    RemoveClass { id: dom::Id, class: ClassName },
    SetStyle { id: dom::Id, property: StyleProperty, value: StyleValue },
    RemoveStyle { id: dom::Id, property: StyleProperty },
    ShowModal { id: dom::Id },
    Close { id: dom::Id },
    Focus { id: dom::Id },
    JsFn { id: dom::Id, name: FnName },
    ReadFile { id: dom::Id, request: u32, offset: u32 },
    SetQueryParameter { value: String },
    SetTimeout { request: u32, delay_in_ms: u32 },
    Fetch { request: u32, method: Method, path: String, body: Vec<u8> },
    Persist,
    Occupancy { name: String },
    Vacancy { name: String },
    CreateCredential { request: u32, user: Vec<u8>, name: String, salt: Vec<u8> },
    GetCredential { request: u32, allow: Vec<Vec<u8>>, salt: Vec<u8> },
    Connection { connection: u32, command: ConnectionCommand },
}

#[derive(Debug, PartialEq)]
pub enum ConnectionCommand {
    Create { configuration: String },
    Negotiate,
    Description(Description),
    Candidate(Candidate),
    Data(Vec<u8>),
    Discard,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Description {
    pub sdp_type: SdpType,
    pub sdp:      String,
}

impl Output for Description {
    fn encode(&self, output: &mut Vec<u8>) {
        self.sdp_type.encode(output);
        str::encode(&self.sdp, output);
    }
}

impl Input<'_> for Description {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self { sdp_type: SdpType::from(u8::decode(input)?), sdp: Input::decode(input)? })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub media_line: u16,
    pub media_id:   String,
    pub candidate:  String,
}

impl Output for Candidate {
    fn encode(&self, output: &mut Vec<u8>) {
        self.media_line.encode(output);
        str::encode(&self.media_id, output);
        str::encode(&self.candidate, output);
    }
}

impl Input<'_> for Candidate {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self {
            media_line: Input::decode(input)?,
            media_id:   Input::decode(input)?,
            candidate:  Input::decode(input)?,
        })
    }
}

#[cfg(test)]
pub fn states(commands: &[Command], id: &dom::Id, attribute: Attribute) -> Vec<bool> {
    use core::iter::Iterator;

    commands
        .iter()
        .filter_map(|command| match command {
            Command::SetAttribute { id: target, attribute: a, .. }
                if target == id && *a == attribute =>
            {
                Some(true)
            }
            Command::RemoveAttribute { id: target, attribute: a }
                if target == id && *a == attribute =>
            {
                Some(false)
            }
            _ => None,
        })
        .collect()
}

/// host.js::Command.IDENTIFIER
///
/// ```
/// # use app::host::js;
/// # use std::collections::BTreeSet;
/// # use app::{
/// #     Error, FrameError, Output,
/// #     host::{
/// #         Attribute, Candidate, ClassName, Command, ConnectionCommand, Description, FnName, Method,
/// #         SdpType, StyleProperty, StyleValue, dom,
/// #     },
/// # };
/// macro_rules! address {
///     ($command:expr, $($pattern:pat),+ $(,)?) => {
///         match $command { $($pattern => js::address(stringify!($pattern)),)+ }
///     };
/// }
/// fn name(command: &Command) -> String {
///     address!(
///         command,
///         Command::Error { .. },
///         Command::Reload,
///         Command::SetText { .. },
///         Command::SetValue { .. },
///         Command::SetAttribute { .. },
///         Command::RemoveAttribute { .. },
///         Command::AddClass { .. },
///         Command::RemoveClass { .. },
///         Command::SetStyle { .. },
///         Command::RemoveStyle { .. },
///         Command::ShowModal { .. },
///         Command::Close { .. },
///         Command::Focus { .. },
///         Command::JsFn { .. },
///         Command::ReadFile { .. },
///         Command::SetQueryParameter { .. },
///         Command::SetTimeout { .. },
///         Command::Fetch { .. },
///         Command::Persist,
///         Command::Occupancy { .. },
///         Command::Vacancy { .. },
///         Command::CreateCredential { .. },
///         Command::GetCredential { .. },
///         Command::Connection { command: ConnectionCommand::Create { .. }, .. },
///         Command::Connection { command: ConnectionCommand::Negotiate, .. },
///         Command::Connection { command: ConnectionCommand::Description(_), .. },
///         Command::Connection { command: ConnectionCommand::Candidate(_), .. },
///         Command::Connection { command: ConnectionCommand::Data(_), .. },
///         Command::Connection { command: ConnectionCommand::Discard, .. },
///     )
/// }
/// let id = dom::Id::new(&[(dom::Tag::Body, 0)]);
/// let connection = |command| Command::Connection { connection: 0, command };
/// let commands = [
///     Command::Error { error: Error::Frame(FrameError::Decode) },
///     Command::Reload,
///     Command::SetText { id: id.clone(), value: String::new() },
///     Command::SetValue { id: id.clone(), value: String::new() },
///     Command::SetAttribute { id: id.clone(), attribute: Attribute::Hidden, value: String::new() },
///     Command::RemoveAttribute { id: id.clone(), attribute: Attribute::Hidden },
///     Command::AddClass { id: id.clone(), class: ClassName::Show },
///     Command::RemoveClass { id: id.clone(), class: ClassName::Show },
///     Command::SetStyle {
///         id:       id.clone(),
///         property: StyleProperty::Width,
///         value:    StyleValue::Integer(0),
///     },
///     Command::RemoveStyle { id: id.clone(), property: StyleProperty::Width },
///     Command::ShowModal { id: id.clone() },
///     Command::Close { id: id.clone() },
///     Command::Focus { id: id.clone() },
///     Command::JsFn { id: id.clone(), name: FnName::ShowToast },
///     Command::ReadFile { id: id.clone(), request: 0, offset: 0 },
///     Command::SetQueryParameter { value: String::new() },
///     Command::SetTimeout { request: 0, delay_in_ms: 0 },
///     Command::Fetch { request: 0, method: Method::Get, path: String::new(), body: Vec::new() },
///     Command::Persist,
///     Command::Occupancy { name: String::new() },
///     Command::Vacancy { name: String::new() },
///     Command::CreateCredential { request: 0, user: Vec::new(), name: String::new(), salt: Vec::new() },
///     Command::GetCredential { request: 0, allow: Vec::new(), salt: Vec::new() },
///     connection(ConnectionCommand::Create { configuration: String::new() }),
///     connection(ConnectionCommand::Negotiate),
///     connection(ConnectionCommand::Description(Description {
///         sdp_type: SdpType::Offer,
///         sdp:      String::new(),
///     })),
///     connection(ConnectionCommand::Candidate(Candidate {
///         media_line: 0,
///         media_id:   String::new(),
///         candidate:  String::new(),
///     })),
///     connection(ConnectionCommand::Data(Vec::new())),
///     connection(ConnectionCommand::Discard),
/// ];
/// let names: Vec<_> = js::identifiers("Command").into_iter().map(|(name, _)| name).collect();
/// assert_eq!(commands.iter().map(name).collect::<Vec<_>>(), names);
/// assert_eq!(js::references("Command.IDENTIFIER"), BTreeSet::from_iter(names.clone()));
/// for command in &commands {
///     let mut frame = Vec::new();
///     command.encode(&mut frame);
///     assert_eq!(frame[0], js::command(&name(command)), "{}", name(command));
/// }
/// let functions: BTreeSet<String> = names
///     .iter()
///     .filter_map(|name| name.strip_prefix("CONNECTION_"))
///     .map(str::to_lowercase)
///     .collect();
/// let functions: BTreeSet<&str> = functions.iter().map(String::as_str).collect();
/// assert!(functions.is_subset(&js::methods("Connection")));
/// assert_eq!(js::references("Connection"), functions);
/// ```
impl Output for Command {
    fn encode(&self, frame: &mut Vec<u8>) {
        match *self {
            Command::Error { ref error } => {
                frame.push(1);
                error.encode(frame);
            }
            Command::Reload => frame.push(2),
            Command::SetText { ref id, ref value } => {
                frame.push(3);
                id.encode(frame);
                str::encode(value, frame);
            }
            Command::SetValue { ref id, ref value } => {
                frame.push(4);
                id.encode(frame);
                str::encode(value, frame);
            }
            Command::SetAttribute { ref id, attribute, ref value } => {
                frame.push(5);
                id.encode(frame);
                attribute.encode(frame);
                str::encode(value, frame);
            }
            Command::RemoveAttribute { ref id, attribute } => {
                frame.push(6);
                id.encode(frame);
                attribute.encode(frame);
            }
            Command::AddClass { ref id, class } => {
                frame.push(7);
                id.encode(frame);
                class.encode(frame);
            }
            Command::RemoveClass { ref id, class } => {
                frame.push(8);
                id.encode(frame);
                class.encode(frame);
            }
            Command::SetStyle { ref id, property, ref value } => {
                frame.push(9);
                id.encode(frame);
                property.encode(frame);
                value.encode(frame);
            }
            Command::RemoveStyle { ref id, property } => {
                frame.push(10);
                id.encode(frame);
                property.encode(frame);
            }
            Command::ShowModal { ref id } => {
                frame.push(11);
                id.encode(frame);
            }
            Command::Close { ref id } => {
                frame.push(12);
                id.encode(frame);
            }
            Command::Focus { ref id } => {
                frame.push(13);
                id.encode(frame);
            }
            Command::JsFn { ref id, name } => {
                frame.push(14);
                id.encode(frame);
                name.encode(frame);
            }
            Command::ReadFile { ref id, request, offset } => {
                frame.push(15);
                id.encode(frame);
                request.encode(frame);
                offset.encode(frame);
            }
            Command::SetQueryParameter { ref value } => {
                frame.push(16);
                str::encode(value, frame);
            }
            Command::SetTimeout { request, delay_in_ms } => {
                frame.push(17);
                request.encode(frame);
                delay_in_ms.encode(frame);
            }
            Command::Fetch { request, method, ref path, ref body } => {
                frame.push(18);
                request.encode(frame);
                method.encode(frame);
                str::encode(path, frame);
                <[u8]>::encode(body, frame);
            }
            Command::Persist => frame.push(19),
            Command::Occupancy { ref name } => {
                frame.push(20);
                str::encode(name, frame);
            }
            Command::Vacancy { ref name } => {
                frame.push(21);
                str::encode(name, frame);
            }
            Command::CreateCredential { request, ref user, ref name, ref salt } => {
                frame.push(22);
                request.encode(frame);
                <[u8]>::encode(user, frame);
                str::encode(name, frame);
                <[u8]>::encode(salt, frame);
            }
            Command::GetCredential { request, ref allow, ref salt } => {
                frame.push(23);
                request.encode(frame);
                u16::try_from(allow.len()).expect("allow length exceeds u16").encode(frame);
                for identity in allow {
                    <[u8]>::encode(identity, frame);
                }
                <[u8]>::encode(salt, frame);
            }
            Command::Connection { connection, ref command } => {
                frame.push(match *command {
                    ConnectionCommand::Create { .. } => 24,
                    ConnectionCommand::Negotiate => 25,
                    ConnectionCommand::Description(_) => 26,
                    ConnectionCommand::Candidate(_) => 27,
                    ConnectionCommand::Data(_) => 28,
                    ConnectionCommand::Discard => 29,
                });
                connection.encode(frame);
                match *command {
                    ConnectionCommand::Create { ref configuration } => {
                        str::encode(configuration, frame);
                    }
                    ConnectionCommand::Description(ref description) => description.encode(frame),
                    ConnectionCommand::Candidate(ref candidate) => candidate.encode(frame),
                    ConnectionCommand::Data(ref data) => <[u8]>::encode(data, frame),
                    ConnectionCommand::Negotiate | ConnectionCommand::Discard => {}
                }
            }
        }
    }
}

crate::wire_enum!(u16: Attribute, ClassName, FnName, Keyword, StyleProperty; u8: Method, SdpType, Unit);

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

#[derive(Clone, Debug)]
pub struct ElementEvent {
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
    /// host.js::flags
    ///
    /// ```
    /// # use app::host::js;
    /// # use app::{bit::Composite, host::{Alt, Ctrl, Flags, Meta, PointerButton, Repeat, Shift}};
    /// let body = js::function("flags");
    /// let shifts: Vec<u32> = body
    ///     .split("<< ")
    ///     .skip(1)
    ///     .map(|rest| rest.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap())
    ///     .collect();
    /// assert!(body.contains("return button_number(event)\n"));
    /// assert_eq!(<Flags as Composite<PointerButton>>::POSITION, 0);
    /// assert_eq!(
    ///     shifts,
    ///     [
    ///         <Flags as Composite<Alt>>::POSITION,
    ///         <Flags as Composite<Ctrl>>::POSITION,
    ///         <Flags as Composite<Meta>>::POSITION,
    ///         <Flags as Composite<Repeat>>::POSITION,
    ///         <Flags as Composite<Shift>>::POSITION,
    ///     ]
    /// );
    /// ```
    pub struct Flags { PointerButton, Alt, Ctrl, Meta, Repeat, Shift }
}

impl Input<'_> for Flags {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self::from_le_bytes([u8::decode(input)?]))
    }
}

impl ElementEvent {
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
    /// host.js::POINTER_BUTTON
    ///
    /// ```
    /// # use app::host::js;
    /// # use app::host::PointerButton;
    /// # use arbitrary_int::u2;
    /// let js = js::array("POINTER_BUTTON");
    /// let mut sorted = js.clone();
    /// sorted.sort();
    /// for (i, name) in sorted.iter().enumerate() {
    ///     let button = PointerButton::from(u2::new(i as u8 + 1));
    ///     assert_eq!(&format!("{button:?}").to_lowercase(), name, "rank {i}");
    /// }
    /// assert_eq!(js, ["main", "auxiliary", "secondary"]);
    /// assert_eq!(PointerButton::LIST.len(), js.len() + 1);
    /// assert_eq!(PointerButton::from(u2::new(0)), PointerButton::Other);
    /// ```
    pub PointerButton(u2) {
        Other,
        Auxiliary,
        Main,
        Secondary,
    }
}

/// host.js::ATTRIBUTE
///
/// ```
/// # use app::host::js;
/// # use app::host::Attribute;
/// let variants = [
///     (Attribute::AriaCurrent as usize, "aria-current"),
///     (Attribute::Checked as usize, "checked"),
///     (Attribute::Colspan as usize, "colspan"),
///     (Attribute::Content as usize, "content"),
///     (Attribute::DataColorScheme as usize, "data-color-scheme"),
///     (Attribute::DataInlineAlign as usize, "data-inline-align"),
///     (Attribute::DataSurround as usize, "data-surround"),
///     (Attribute::Disabled as usize, "disabled"),
///     (Attribute::Hidden as usize, "hidden"),
///     (Attribute::Href as usize, "href"),
///     (Attribute::Lang as usize, "lang"),
///     (Attribute::Max as usize, "max"),
///     (Attribute::Required as usize, "required"),
///     (Attribute::Src as usize, "src"),
///     (Attribute::Type as usize, "type"),
/// ];
/// let js = js::array("ATTRIBUTE");
/// assert_eq!(js[0], "");
/// assert_eq!(js.len(), variants.len() + 1);
/// for (value, name) in variants {
///     assert_eq!(js[value], name, "{value}");
/// }
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Attribute {
    AriaCurrent = 1,
    Checked,
    Colspan,
    Content,
    DataColorScheme,
    DataInlineAlign,
    DataSurround,
    Disabled,
    Hidden,
    Href,
    Lang,
    Max,
    Required,
    Src,
    Type,
}

/// host.js::CLASS_NAME
///
/// ```
/// # use app::host::js;
/// # use app::host::ClassName;
/// let variants = [
///     (ClassName::Hide as usize, "hide"),
///     (ClassName::Show as usize, "show"),
/// ];
/// let js = js::array("CLASS_NAME");
/// assert_eq!(js[0], "");
/// assert_eq!(js.len(), variants.len() + 1);
/// for (value, name) in variants {
///     assert_eq!(js[value], name, "{value}");
/// }
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClassName {
    Hide = 1,
    Show,
}

/// host.js::KEYWORD
///
/// ```
/// # use app::host::js;
/// # use app::host::Keyword;
/// let variants = [
///     (Keyword::Default as usize, "default"),
///     (Keyword::EwResize as usize, "ew-resize"),
///     (Keyword::Grab as usize, "grab"),
///     (Keyword::NeswResize as usize, "nesw-resize"),
///     (Keyword::NsResize as usize, "ns-resize"),
///     (Keyword::NwseResize as usize, "nwse-resize"),
/// ];
/// let js = js::array("KEYWORD");
/// assert_eq!(js[0], "");
/// assert_eq!(js.len(), variants.len() + 1);
/// for (value, name) in variants {
///     assert_eq!(js[value], name, "{value}");
/// }
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keyword {
    Default = 1,
    EwResize,
    Grab,
    NeswResize,
    NsResize,
    NwseResize,
}

/// host.js::STYLE_PROPERTY
///
/// ```
/// # use app::host::js;
/// # use app::host::StyleProperty;
/// let variants = [
///     (StyleProperty::Background as usize, "background"),
///     (StyleProperty::Color as usize, "color"),
///     (StyleProperty::Cursor as usize, "cursor"),
///     (StyleProperty::GridTemplateColumns as usize, "grid-template-columns"),
///     (StyleProperty::GridTemplateRows as usize, "grid-template-rows"),
///     (StyleProperty::Height as usize, "height"),
///     (StyleProperty::Translate as usize, "translate"),
///     (StyleProperty::Width as usize, "width"),
///     (StyleProperty::ZIndex as usize, "z-index"),
/// ];
/// let js = js::array("STYLE_PROPERTY");
/// assert_eq!(js[0], "");
/// assert_eq!(js.len(), variants.len() + 1);
/// for (value, name) in variants {
///     assert_eq!(js[value], name, "{value}");
/// }
/// ```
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

/// host.js::UNIT
///
/// ```
/// # use app::host::js;
/// # use app::host::Unit;
/// let variants = [
///     (Unit::Em as usize, "em"),
///     (Unit::Percentage as usize, "%"),
///     (Unit::Px as usize, "px"),
///     (Unit::Rem as usize, "rem"),
///     (Unit::Vh as usize, "vh"),
///     (Unit::Vmax as usize, "vmax"),
///     (Unit::Vmin as usize, "vmin"),
///     (Unit::Vw as usize, "vw"),
/// ];
/// let js = js::array("UNIT");
/// assert_eq!(js[0], "");
/// assert_eq!(js.len(), variants.len() + 1);
/// for (value, name) in variants {
///     assert_eq!(js[value], name, "{value}");
/// }
/// ```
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

/// host.js::style_value
///
/// ```
/// # use app::host::js;
/// # use std::collections::BTreeSet;
/// # use app::{Output, host::{Keyword, StyleValue, Unit}};
/// let values = [
///     StyleValue::Integer(0),
///     StyleValue::Keyword(Keyword::Default),
///     StyleValue::Length(0.0, Unit::Px),
///     StyleValue::List(Vec::new()),
///     StyleValue::Number(0.0),
///     StyleValue::Text(String::new()),
/// ];
/// let name = |value: &StyleValue| match value {
///     StyleValue::Integer(_) => "INTEGER",
///     StyleValue::Keyword(_) => "KEYWORD",
///     StyleValue::Length(..) => "LENGTH",
///     StyleValue::List(_) => "LIST",
///     StyleValue::Number(_) => "NUMBER",
///     StyleValue::Text(_) => "TEXT",
/// };
/// let identifiers: Vec<(String, u8)> = values
///     .iter()
///     .map(|value| {
///         let mut frame = Vec::new();
///         value.encode(&mut frame);
///         (String::from(name(value)), frame[0])
///     })
///     .collect();
/// let body = js::namespace("style_value");
/// let table = &body[body.find("IDENTIFIER: Object.freeze({\n").unwrap()..];
/// let js: Vec<(String, u8)> = table[..table.find("\n    }),").unwrap()]
///     .lines()
///     .skip(1)
///     .map(|line| {
///         let (name, number) = line.trim().trim_end_matches(',').split_once(": ").unwrap();
///         (String::from(name), number.parse().unwrap())
///     })
///     .collect();
/// assert_eq!(identifiers, js);
/// let cases: BTreeSet<&str> = body
///     .split("case style_value.IDENTIFIER.")
///     .skip(1)
///     .map(|rest| &rest[..rest.find(':').unwrap()])
///     .collect();
/// assert_eq!(cases, js.iter().map(|(name, _)| name.as_str()).collect());
/// ```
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

/// host.js::JS_FN.NAME
///
/// ```
/// # use app::host::js;
/// # use app::host::FnName;
/// let variants = [
///     (FnName::CopyText as usize, "copy_text"),
///     (FnName::ExitFullscreen as usize, "exit_fullscreen"),
///     (FnName::HideToast as usize, "hide_toast"),
///     (FnName::Play as usize, "play"),
///     (FnName::RequestFullscreen as usize, "request_fullscreen"),
///     (FnName::ShowToast as usize, "show_toast"),
/// ];
/// let js = js::member("JS_FN", "NAME");
/// assert_eq!(js[0], "");
/// assert_eq!(js.len(), variants.len() + 1);
/// for (value, name) in variants {
///     assert_eq!(js[value], name, "{value}");
/// }
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FnName {
    CopyText = 1,
    ExitFullscreen,
    HideToast,
    Play,
    RequestFullscreen,
    ShowToast,
}

/// host.js::METHOD
///
/// ```
/// # use app::host::js;
/// # use app::host::Method;
/// let variants = [
///     (Method::Delete as usize, "DELETE"),
///     (Method::Get as usize, "GET"),
///     (Method::Post as usize, "POST"),
///     (Method::Put as usize, "PUT"),
/// ];
/// let js = js::array("METHOD");
/// assert_eq!(js[0], "");
/// assert_eq!(js.len(), variants.len() + 1);
/// for (value, name) in variants {
///     assert_eq!(js[value], name, "{value}");
/// }
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    Delete = 1,
    Get,
    Post,
    Put,
}

crate::enumerate! {
    /// host.js::EVENT_TYPE
    ///
    /// ```
    /// # use app::host::js;
    /// # use app::host::EventType;
    /// let js = js::array("EVENT_TYPE");
    /// assert_eq!(js[0], "");
    /// for (i, name) in js.iter().enumerate().skip(1) {
    ///     assert_eq!(&format!("{:?}", EventType::from(i as u8)).to_lowercase(), name, "index {i}");
    /// }
    /// assert_eq!(EventType::from(js.len() as u8), EventType::Other);
    /// assert_eq!(EventType::from(0), EventType::Other);
    /// ```
    pub EventType(u8) {
        Other,
        Cancel,
        Change,
        Click,
        Close,
        ContextMenu,
        Copy,
        Cut,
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
    /// host.js::KEY_NAME
    ///
    /// ```
    /// # use app::host::js;
    /// # use app::host::KeyName;
    /// const SYMBOLS: [(&str, &str); 42] = [
    ///     ("Ampersand", "&"),
    ///     ("Apostrophe", "'"),
    ///     ("Asterisk", "*"),
    ///     ("CircumflexAccent", "^"),
    ///     ("Colon", ":"),
    ///     ("Comma", ","),
    ///     ("CommercialAt", "@"),
    ///     ("DigitEight", "8"),
    ///     ("DigitFive", "5"),
    ///     ("DigitFour", "4"),
    ///     ("DigitNine", "9"),
    ///     ("DigitOne", "1"),
    ///     ("DigitSeven", "7"),
    ///     ("DigitSix", "6"),
    ///     ("DigitThree", "3"),
    ///     ("DigitTwo", "2"),
    ///     ("DigitZero", "0"),
    ///     ("DollarSign", "$"),
    ///     ("EqualsSign", "="),
    ///     ("ExclamationMark", "!"),
    ///     ("FullStop", "."),
    ///     ("GraveAccent", "`"),
    ///     ("GreaterThanSign", ">"),
    ///     ("HyphenMinus", "-"),
    ///     ("LeftCurlyBracket", "{"),
    ///     ("LeftParenthesis", "("),
    ///     ("LeftSquareBracket", "["),
    ///     ("LessThanSign", "<"),
    ///     ("LowLine", "_"),
    ///     ("NumberSign", "#"),
    ///     ("PercentSign", "%"),
    ///     ("PlusSign", "+"),
    ///     ("QuestionMark", "?"),
    ///     ("QuotationMark", "\""),
    ///     ("ReverseSolidus", "\\"),
    ///     ("RightCurlyBracket", "}"),
    ///     ("RightParenthesis", ")"),
    ///     ("RightSquareBracket", "]"),
    ///     ("Semicolon", ";"),
    ///     ("Solidus", "/"),
    ///     ("Tilde", "~"),
    ///     ("VerticalLine", "|"),
    /// ];
    /// fn key_string(key: KeyName) -> String {
    ///     let name = format!("{key:?}");
    ///     if name == "Space" {
    ///         return String::from(" ");
    ///     }
    ///     if name.len() == 1 {
    ///         return name.to_lowercase();
    ///     }
    ///     match SYMBOLS.iter().find(|(variant, _)| *variant == name) {
    ///         Some((_, key)) => String::from(*key),
    ///         None => name,
    ///     }
    /// }
    /// let js = js::array("KEY_NAME");
    /// assert_eq!(js[0], "");
    /// for (i, name) in js.iter().enumerate().skip(1) {
    ///     assert_eq!(&key_string(KeyName::from(i as u8)), name, "index {i}");
    /// }
    /// assert_eq!(KeyName::from(js.len() as u8), KeyName::Other);
    /// assert_eq!(KeyName::from(0), KeyName::Other);
    /// ```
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
    /// host.js::FULLSCREEN_EVENT
    ///
    /// ```
    /// # use app::host::js;
    /// # use app::host::FullscreenEvent;
    /// let js = js::array("FULLSCREEN_EVENT");
    /// assert_eq!(js[0], "");
    /// for (i, name) in js.iter().enumerate().skip(1) {
    ///     let event = FullscreenEvent::from(i as u8);
    ///     assert_eq!(&format!("fullscreen{event:?}").to_lowercase(), name, "index {i}");
    /// }
    /// assert_eq!(FullscreenEvent::from(js.len() as u8), FullscreenEvent::Other);
    /// assert_eq!(FullscreenEvent::from(0), FullscreenEvent::Other);
    /// ```
    pub FullscreenEvent(u8) {
        Other,
        Change,
        Error,
    }
}

crate::enumerate! {
    /// host.js::VISIBILITY_STATE
    ///
    /// ```
    /// # use app::host::js;
    /// # use app::host::VisibilityState;
    /// let js = js::array("VISIBILITY_STATE");
    /// assert_eq!(js[0], "");
    /// for (i, name) in js.iter().enumerate().skip(1) {
    ///     assert_eq!(&format!("{:?}", VisibilityState::from(i as u8)).to_lowercase(), name, "index {i}");
    /// }
    /// assert_eq!(VisibilityState::from(js.len() as u8), VisibilityState::Other);
    /// assert_eq!(VisibilityState::from(0), VisibilityState::Other);
    /// ```
    pub VisibilityState(u8) {
        Other,
        Hidden,
        Visible,
    }
}

crate::enumerate! {
    /// host.js::CONNECTION_STATE
    ///
    /// ```
    /// # use app::host::js;
    /// # use app::host::ConnectionState;
    /// let js = js::array("CONNECTION_STATE");
    /// assert_eq!(js[0], "");
    /// for (i, name) in js.iter().enumerate().skip(1) {
    ///     assert_eq!(&format!("{:?}", ConnectionState::from(i as u8)).to_lowercase(), name, "index {i}");
    /// }
    /// assert_eq!(ConnectionState::from(js.len() as u8), ConnectionState::Other);
    /// let emitted = js::literals("Event.IDENTIFIER.CONNECTION_STATE, ");
    /// assert_eq!(emitted, js[1..].iter().map(String::as_str).collect());
    /// ```
    pub ConnectionState(u8) {
        Other,
        Open,
        Closed,
        Failed,
    }
}

crate::enumerate! {
    /// host.js::SDP_TYPE
    ///
    /// ```
    /// # use app::host::js;
    /// # use app::host::SdpType;
    /// let js = js::array("SDP_TYPE");
    /// assert_eq!(js[0], "");
    /// for (i, name) in js.iter().enumerate().skip(1) {
    ///     assert_eq!(&format!("{:?}", SdpType::from(i as u8)).to_lowercase(), name, "index {i}");
    /// }
    /// assert_eq!(SdpType::from(js.len() as u8), SdpType::Other);
    /// ```
    pub SdpType(u8) {
        Other,
        Offer,
        Answer,
    }
}

/// host.js::Event.IDENTIFIER
///
/// ```
/// # use app::host::js;
/// # use std::collections::BTreeSet;
/// # use app::{Input, event::{ConnectionEvent, Event, FileEvent, VisualViewportEvent, WindowEvent}};
/// macro_rules! address {
///     ($event:expr, $($pattern:pat),+ $(,)?) => {
///         match $event {
///             $($pattern => Some(js::address(stringify!($pattern))),)+
///             Event::Gesture(_) | Event::StoreLost(_) | Event::StoreAttached(_) => None,
///         }
///     };
/// }
/// fn name(event: &Event) -> Option<String> {
///     address!(
///         event,
///         Event::Element(_),
///         Event::Window(WindowEvent::Resize { .. }),
///         Event::Window(WindowEvent::Scroll { .. }),
///         Event::Window(WindowEvent::PageHide),
///         Event::Window(WindowEvent::Visibility { .. }),
///         Event::Window(WindowEvent::Fullscreen(_)),
///         Event::VisualViewport(VisualViewportEvent::Resize { .. }),
///         Event::VisualViewport(VisualViewportEvent::Scroll { .. }),
///         Event::File { event: FileEvent::Part { .. }, .. },
///         Event::File { event: FileEvent::Unreadable, .. },
///         Event::Timeout(_),
///         Event::Response(_),
///         Event::Persistent,
///         Event::BestEffort,
///         Event::Vacancy { .. },
///         Event::Connection { event: ConnectionEvent::Description(_), .. },
///         Event::Connection { event: ConnectionEvent::Candidate(_), .. },
///         Event::Connection { event: ConnectionEvent::Data(_), .. },
///         Event::Connection { event: ConnectionEvent::State(_), .. },
///     )
/// }
/// let names: Vec<_> = js::identifiers("Event").into_iter().map(|(name, _)| name).collect();
/// assert_eq!(js::references("Event.IDENTIFIER"), BTreeSet::from_iter(names.clone()));
/// for expected in names {
///     let mut frame = vec![js::event(expected)];
///     frame.resize(64, 0);
///     let event = Event::decode(&mut &frame[..]).unwrap_or_else(|| panic!("{expected}"));
///     assert_eq!(name(&event).as_deref(), Some(expected));
/// }
/// assert!(Event::decode(&mut &[200][..]).is_none());
/// assert!(Event::decode(&mut &[][..]).is_none());
/// ```
impl Input<'_> for Event {
    fn decode(source: &mut &[u8]) -> Option<Self> {
        let mut input = *source;
        let identifier = u8::decode(&mut input)?;
        let event = match identifier {
            1 => Event::Element(ElementEvent {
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
            4 => Event::Window(WindowEvent::PageHide),
            5 => Event::Window(WindowEvent::Visibility {
                state: VisibilityState::from(u8::decode(&mut input)?),
            }),
            6 => Event::Window(WindowEvent::Fullscreen(FullscreenEvent::from(u8::decode(
                &mut input,
            )?))),
            7 => Event::VisualViewport(VisualViewportEvent::Resize {
                width_in_px:  f32::decode(&mut input)? as f64,
                height_in_px: f32::decode(&mut input)? as f64,
                scale:        f32::decode(&mut input)? as f64,
            }),
            8 => Event::VisualViewport(VisualViewportEvent::Scroll {
                x_in_px: f32::decode(&mut input)? as f64,
                y_in_px: f32::decode(&mut input)? as f64,
            }),
            9 => Event::File {
                request: Input::decode(&mut input)?,
                event:   FileEvent::Part {
                    size:  Input::decode(&mut input)?,
                    bytes: Input::decode(&mut input)?,
                },
            },
            10 => {
                Event::File { request: Input::decode(&mut input)?, event: FileEvent::Unreadable }
            }
            11 => Event::Timeout(Input::decode(&mut input)?),
            12 => Event::Response(Response {
                request: Input::decode(&mut input)?,
                status:  Input::decode(&mut input)?,
                body:    Input::decode(&mut input)?,
            }),
            13 => Event::Persistent,
            14 => Event::BestEffort,
            15 => Event::Vacancy { name: Input::decode(&mut input)? },
            16..=19 => {
                let connection = Input::decode(&mut input)?;
                let event = match identifier {
                    16 => ConnectionEvent::Description(Input::decode(&mut input)?),
                    17 => ConnectionEvent::Candidate(Input::decode(&mut input)?),
                    18 => ConnectionEvent::Data(Input::decode(&mut input)?),
                    _ => ConnectionEvent::State(ConnectionState::from(u8::decode(&mut input)?)),
                };
                Event::Connection { connection, event }
            }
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

    use super::{js, *};
    use crate::{
        Rng,
        event::{Event, VisualViewportEvent, WindowEvent},
    };

    fn decode_event(frame: &[u8]) -> Option<Event> {
        Event::decode(&mut { frame })
    }

    type Part<'a> = dyn Fn(&mut Vec<u8>) + 'a;

    fn decode_connection(frame: &[u8]) -> (u32, ConnectionEvent) {
        match decode_event(frame) {
            Some(Event::Connection { connection, event }) => (connection, event),
            _ => panic!("not a connection event"),
        }
    }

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
        let names: Vec<_> = js::identifiers("Event").into_iter().map(|(name, _)| name).collect();
        for seed in 0..500 {
            let mut rng = Rng::new(seed);
            match names[rng.below(names.len())] {
                "ELEMENT" => {
                    let (kind, key, flags) =
                        (rng.next_u64() as u8, rng.next_u64() as u8, rng.next_u64() as u8);
                    let (id, value) = (rng.id(), rng.string());
                    let coordinates =
                        [float(&mut rng), float(&mut rng), float(&mut rng), float(&mut rng)];
                    let (time, pointer) =
                        (rng.next_u64() as i32 as f64 / 4.0, rng.next_u64() as u32);
                    let frame = pack(
                        js::event("ELEMENT"),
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
                    let Some(Event::Element(event)) = decode_event(&frame) else {
                        panic!("seed {seed}: not an element event");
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
                name @ ("WINDOW_RESIZE" | "WINDOW_SCROLL") => {
                    let (a, b) = (float(&mut rng), float(&mut rng));
                    let frame = pack(js::event(name), &[&|f| a.encode(f), &|f| b.encode(f)]);
                    assert_decodes_only_whole(&frame, seed);
                    let (a, b) = (f64::from(a), f64::from(b));
                    match decode_event(&frame) {
                        Some(Event::Window(WindowEvent::Resize { width_in_px, height_in_px }))
                            if name == "WINDOW_RESIZE" =>
                        {
                            assert_eq!((width_in_px, height_in_px), (a, b), "seed {seed}")
                        }
                        Some(Event::Window(WindowEvent::Scroll { x_in_px, y_in_px }))
                            if name == "WINDOW_SCROLL" =>
                        {
                            assert_eq!((x_in_px, y_in_px), (a, b), "seed {seed}")
                        }
                        _ => panic!("seed {seed}: wrong window event"),
                    }
                }
                "WINDOW_VISIBILITY" => {
                    let state = rng.next_u64() as u8;
                    let frame = pack(js::event("WINDOW_VISIBILITY"), &[&|f| f.push(state)]);
                    assert_decodes_only_whole(&frame, seed);
                    let Some(Event::Window(WindowEvent::Visibility { state: decoded })) =
                        decode_event(&frame)
                    else {
                        panic!("seed {seed}: not a visibility event");
                    };
                    assert_eq!(decoded, VisibilityState::from(state), "seed {seed}");
                }
                "WINDOW_FULLSCREEN" => {
                    let event = rng.next_u64() as u8;
                    let frame = pack(js::event("WINDOW_FULLSCREEN"), &[&|f| f.push(event)]);
                    assert_decodes_only_whole(&frame, seed);
                    let Some(Event::Window(WindowEvent::Fullscreen(decoded))) =
                        decode_event(&frame)
                    else {
                        panic!("seed {seed}: not a fullscreen event");
                    };
                    assert_eq!(decoded, FullscreenEvent::from(event), "seed {seed}");
                }
                "RESPONSE" => {
                    let (request, status) = (rng.next_u64() as u32, rng.next_u64() as u16);
                    let length = rng.below(40);
                    let bytes = rng.bytes(length);
                    let frame = pack(
                        js::event("RESPONSE"),
                        &[&|f| request.encode(f), &|f| status.encode(f), &|f| {
                            <[u8]>::encode(&bytes, f)
                        }],
                    );
                    assert_decodes_only_whole(&frame, seed);
                    let Some(Event::Response(response)) = decode_event(&frame) else {
                        panic!("seed {seed}: not a response");
                    };
                    assert_eq!(
                        (response.request, response.status, response.body),
                        (request, status, bytes)
                    );
                }
                "FILE_PART" => {
                    let (request, size) = (rng.next_u64() as u32, rng.next_u64() as u32);
                    let length = rng.below(40);
                    let bytes = rng.bytes(length);
                    let frame = pack(
                        js::event("FILE_PART"),
                        &[&|f| request.encode(f), &|f| size.encode(f), &|f| {
                            <[u8]>::encode(&bytes, f)
                        }],
                    );
                    assert_decodes_only_whole(&frame, seed);
                    let Some(Event::File { request: decoded, event }) = decode_event(&frame) else {
                        panic!("seed {seed}: not a file part");
                    };
                    assert_eq!((decoded, event), (request, FileEvent::Part { size, bytes }));
                }
                "FILE_UNREADABLE" => {
                    let request = rng.next_u64() as u32;
                    let frame = pack(js::event("FILE_UNREADABLE"), &[&|f| request.encode(f)]);
                    assert_decodes_only_whole(&frame, seed);
                    let Some(Event::File { request: decoded, event }) = decode_event(&frame) else {
                        panic!("seed {seed}: not a file event");
                    };
                    assert_eq!((decoded, event), (request, FileEvent::Unreadable));
                }
                "TIMEOUT" => {
                    let request = rng.next_u64() as u32;
                    let frame = pack(js::event("TIMEOUT"), &[&|f| request.encode(f)]);
                    assert_decodes_only_whole(&frame, seed);
                    let Some(Event::Timeout(decoded)) = decode_event(&frame) else {
                        panic!("seed {seed}: not a timeout");
                    };
                    assert_eq!(decoded, request);
                }
                "WINDOW_PAGE_HIDE" => assert!(matches!(
                    decode_event(&[js::event("WINDOW_PAGE_HIDE")]),
                    Some(Event::Window(WindowEvent::PageHide))
                )),
                "PERSISTENT" => assert!(matches!(
                    decode_event(&[js::event("PERSISTENT")]),
                    Some(Event::Persistent)
                )),
                "BEST_EFFORT" => assert!(matches!(
                    decode_event(&[js::event("BEST_EFFORT")]),
                    Some(Event::BestEffort)
                )),
                "CONNECTION_DESCRIPTION" => {
                    let (connection, sdp_type) = (rng.next_u64() as u32, rng.next_u64() as u8);
                    let sdp = rng.string();
                    let frame = pack(
                        js::event("CONNECTION_DESCRIPTION"),
                        &[&|f| connection.encode(f), &|f| f.push(sdp_type), &|f| {
                            str::encode(&sdp, f)
                        }],
                    );
                    assert_decodes_only_whole(&frame, seed);
                    let description = Description { sdp_type: SdpType::from(sdp_type), sdp };
                    assert_eq!(
                        decode_connection(&frame),
                        (connection, ConnectionEvent::Description(description)),
                        "seed {seed}"
                    );
                }
                "CONNECTION_CANDIDATE" => {
                    let (connection, media_line) = (rng.next_u64() as u32, rng.next_u64() as u16);
                    let (media_id, candidate) = (rng.string(), rng.string());
                    let frame = pack(
                        js::event("CONNECTION_CANDIDATE"),
                        &[
                            &|f| connection.encode(f),
                            &|f| media_line.encode(f),
                            &|f| str::encode(&media_id, f),
                            &|f| str::encode(&candidate, f),
                        ],
                    );
                    assert_decodes_only_whole(&frame, seed);
                    let candidate = Candidate { media_line, media_id, candidate };
                    assert_eq!(
                        decode_connection(&frame),
                        (connection, ConnectionEvent::Candidate(candidate)),
                        "seed {seed}"
                    );
                }
                "CONNECTION_DATA" => {
                    let connection = rng.next_u64() as u32;
                    let length = rng.below(40);
                    let data = rng.bytes(length);
                    let frame = pack(
                        js::event("CONNECTION_DATA"),
                        &[&|f| connection.encode(f), &|f| <[u8]>::encode(&data, f)],
                    );
                    assert_decodes_only_whole(&frame, seed);
                    assert_eq!(
                        decode_connection(&frame),
                        (connection, ConnectionEvent::Data(data)),
                        "seed {seed}"
                    );
                }
                "CONNECTION_STATE" => {
                    let (connection, state) = (rng.next_u64() as u32, rng.next_u64() as u8);
                    let frame = pack(
                        js::event("CONNECTION_STATE"),
                        &[&|f| connection.encode(f), &|f| f.push(state)],
                    );
                    assert_decodes_only_whole(&frame, seed);
                    assert_eq!(
                        decode_connection(&frame),
                        (connection, ConnectionEvent::State(ConnectionState::from(state))),
                        "seed {seed}"
                    );
                }
                "VACANCY" => {
                    let name = rng.string();
                    let frame = pack(js::event("VACANCY"), &[&|f| str::encode(&name, f)]);
                    assert_decodes_only_whole(&frame, seed);
                    let Some(Event::Vacancy { name: decoded }) = decode_event(&frame) else {
                        panic!("seed {seed}: not a vacancy event");
                    };
                    assert_eq!(decoded, name, "seed {seed}");
                }
                "VISUAL_VIEWPORT_RESIZE" => {
                    let (a, b, c) = (float(&mut rng), float(&mut rng), float(&mut rng));
                    let frame = pack(
                        js::event("VISUAL_VIEWPORT_RESIZE"),
                        &[&|f| a.encode(f), &|f| b.encode(f), &|f| c.encode(f)],
                    );
                    assert_decodes_only_whole(&frame, seed);
                    let Some(Event::VisualViewport(decoded)) = decode_event(&frame) else {
                        panic!("seed {seed}: not a visual viewport event");
                    };
                    assert_eq!(
                        decoded,
                        VisualViewportEvent::Resize {
                            width_in_px:  f64::from(a),
                            height_in_px: f64::from(b),
                            scale:        f64::from(c),
                        },
                        "seed {seed}"
                    );
                }
                "VISUAL_VIEWPORT_SCROLL" => {
                    let (a, b) = (float(&mut rng), float(&mut rng));
                    let frame = pack(
                        js::event("VISUAL_VIEWPORT_SCROLL"),
                        &[&|f| a.encode(f), &|f| b.encode(f)],
                    );
                    assert_decodes_only_whole(&frame, seed);
                    let Some(Event::VisualViewport(decoded)) = decode_event(&frame) else {
                        panic!("seed {seed}: not a visual viewport event");
                    };
                    assert_eq!(
                        decoded,
                        VisualViewportEvent::Scroll {
                            x_in_px: f64::from(a),
                            y_in_px: f64::from(b),
                        },
                        "seed {seed}"
                    );
                }
                name => panic!("{name} not decoded"),
            }
        }
    }

    #[test]
    fn the_largest_response_is_the_response_size_limit() {
        let body = alloc::vec![7; BODY_SIZE_MAX];
        let frame = pack(
            js::event("RESPONSE"),
            &[&|f| 1u32.encode(f), &|f| 200u16.encode(f), &|f| <[u8]>::encode(&body, f)],
        );
        assert_eq!(frame.len(), RESPONSE_SIZE_MAX);
        let Some(Event::Response(response)) = decode_event(&frame) else {
            panic!("not a response");
        };
        assert_eq!(response.body, body);
    }

    #[test]
    fn arbitrary_bytes_never_panic_and_unknown_kinds_are_rejected() {
        let known: Vec<u8> =
            js::identifiers("Event").into_iter().map(|(name, _)| js::event(name)).collect();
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

pub mod dom {
    use alloc::vec::Vec;
    use core::{
        clone::Clone,
        cmp::PartialEq,
        fmt::Debug,
        iter::Iterator,
        option::Option::{self, None, Some},
        primitive::{u8, usize},
    };

    use super::{Input, Output};

    crate::enumerate! {
        /// host.js::TAG
        ///
        /// ```
        /// # use app::host::js;
        /// # use app::host::dom::Tag;
        /// let js = js::array("TAG");
        /// assert_eq!(js[0], "");
        /// for (i, name) in js.iter().enumerate().skip(1) {
        ///     let tag = Tag::from(i as u8);
        ///     assert_eq!(&format!("{tag:?}").to_lowercase(), name, "index {i}");
        ///     assert_eq!(u8::from(tag) as usize, i);
        /// }
        /// assert_eq!(Tag::from(js.len() as u8), Tag::Other);
        /// assert_eq!(u8::from(Tag::Other), 0);
        /// ```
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
        pub n:   u16,
    }

    /// element id
    #[derive(Debug, Clone, PartialEq)]
    pub struct Id(pub Vec<Segment>);

    impl Id {
        pub fn new(segs: &[(Tag, u16)]) -> Self {
            Self(segs.iter().map(|(tag, n)| Segment { tag: *tag, n: *n }).collect())
        }
    }

    impl Output for Id {
        fn encode(&self, output: &mut Vec<u8>) {
            output.push(self.0.len() as u8);
            for segment in &self.0 {
                output.push(u8::from(segment.tag));
                segment.n.encode(output);
            }
        }
    }

    impl Input<'_> for Id {
        fn decode(input: &mut &[u8]) -> Option<Self> {
            let count = u8::decode(input)? as usize;
            let mut segments = Vec::with_capacity(count);
            for _ in 0..count {
                let tag = Tag::from(u8::decode(input)?);
                segments.push(Segment { tag, n: u16::decode(input)? });
            }
            Some(Self(segments))
        }
    }

    #[cfg(test)]
    pub fn html_id(id: &Id) -> alloc::string::String {
        use alloc::format;

        let mut parts = Vec::new();
        for segment in &id.0 {
            let name = format!("{:?}", segment.tag).to_lowercase();
            parts.push(match segment.n {
                0 => name,
                n => format!("{name}-{n}"),
            });
        }
        parts.join("_")
    }

    #[cfg(test)]
    pub fn opening_tag<'a>(html: &'a str, id: &Id) -> &'a str {
        use alloc::format;

        let at = html.find(&format!("id=\"{}\"", html_id(id))).unwrap();
        let start = html[..at].rfind('<').unwrap();
        let end = at + html[at..].find('>').unwrap();
        &html[start..end]
    }
}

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
pub(crate) struct Timer(Vec<(u64, u32)>);

#[cfg(any(test, all(target_arch = "wasm32", target_feature = "atomics")))]
impl Timer {
    pub(crate) const NONE: Self = Self(Vec::new());

    pub(crate) fn hold(&mut self, commands: &mut Vec<Command>, now_in_ms: u64) {
        commands.retain(|command| match *command {
            Command::SetTimeout { request, delay_in_ms } => {
                self.0.push((now_in_ms + u64::from(delay_in_ms), request));
                false
            }
            _ => true,
        });
    }

    pub(crate) fn due(&self) -> Option<u64> {
        self.0.iter().map(|(due_in_ms, _)| *due_in_ms).min()
    }

    pub(crate) fn take(&mut self, now_in_ms: u64) -> Vec<u32> {
        let mut due: Vec<(u64, u32)> =
            self.0.extract_if(.., |(due_in_ms, _)| *due_in_ms <= now_in_ms).collect();
        due.sort_by_key(|(due_in_ms, _)| *due_in_ms);
        due.into_iter().map(|(_, request)| request).collect()
    }
}

#[cfg(all(feature = "file_store", target_arch = "wasm32", not(test)))]
pub(crate) type Store = OpfsStore;
#[cfg(not(all(feature = "file_store", target_arch = "wasm32", not(test))))]
pub(crate) type Store = MemoryStore;

#[cfg(all(feature = "file_store", target_arch = "wasm32", not(test)))]
use opfs_store::handles;

#[cfg(not(all(feature = "file_store", target_arch = "wasm32", not(test))))]
async fn handles(
    root_path: &mut Option<MemoryRoot>,
    identifier: Identifier,
) -> (Identifier, Opened<Store>) {
    let (version, opened) = MemoryStore::handles(
        root_path.get_or_insert_with(MemoryRoot::new),
        identifier.name,
        identifier.version,
    );
    (Identifier { version, ..identifier }, opened)
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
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
    let (identifier, opened) = handles(&mut None, Queue::IDENTIFIER).await;
    Queue::start(
        identifier,
        opened,
        pointer_coarse,
        viewport_width_in_px,
        viewport_height_in_px,
        rem_in_px,
        now_in_ms,
        timezone_offset_minutes,
        color_scheme,
        query,
        visibility_state,
    );
}

#[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
pub const REOPEN_INTERVAL_IN_MS: u64 = 250;
#[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
pub const REOPEN_ATTEMPTS: u32 = 40;

#[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
#[wasm_bindgen]
pub async fn serve(
    pointer_coarse: bool,
    viewport_width_in_px: f64,
    viewport_height_in_px: f64,
    rem_in_px: f64,
    started_in_ms: u64,
    timezone_offset_minutes: i32,
    color_scheme: String,
    query: String,
    visibility_state: u8,
) {
    let mut root_path = None;
    let (identifier, opened) = handles(&mut root_path, Queue::IDENTIFIER).await;
    Queue::start(
        identifier,
        opened,
        pointer_coarse,
        viewport_width_in_px,
        viewport_height_in_px,
        rem_in_px,
        started_in_ms,
        timezone_offset_minutes,
        color_scheme,
        query,
        visibility_state,
    );
    let mut timer = Timer::NONE;
    let mut retry: Option<(Identifier, u32, u64)> = None;
    while RUNNING.load(Ordering::Relaxed) {
        {
            let slot: *mut Option<Queue> = &raw mut QUEUE;
            // SAFETY: same as `process_event`; the reference is dropped before the `await`
            // and taken again after it.
            let wanted = unsafe { (*slot).as_mut() }.and_then(|queue| {
                let now_in_ms = now_in_ms();
                ARENA.read_ring(Ring::EVENT, |frame| queue.process(now_in_ms, frame));
                for request in timer.take(now_in_ms) {
                    queue.run(now_in_ms, Event::Timeout(request));
                }
                let mut commands = queue.take_commands();
                timer.hold(&mut commands, now_in_ms);
                flush(&commands);
                queue.reopen_wanted()
            });
            if let Some(identifier) = wanted {
                retry = Some((identifier, 0, 0));
            }
            if let Some((identifier, attempts, due_in_ms)) = retry
                && now_in_ms() >= due_in_ms
            {
                let (found, opened) = handles(&mut root_path, identifier).await;
                match opened {
                    Err(FileStoreError::NoModificationAllowed(_)) if attempts < REOPEN_ATTEMPTS => {
                        retry =
                            Some((identifier, attempts + 1, now_in_ms() + REOPEN_INTERVAL_IN_MS));
                    }
                    opened => {
                        retry = None;
                        // SAFETY: same as above; nothing else borrows `QUEUE` across the `await`.
                        if let Some(queue) = unsafe { (*slot).as_mut() } {
                            let now_in_ms = now_in_ms();
                            queue.opened(now_in_ms, found, opened);
                            let mut commands = queue.take_commands();
                            timer.hold(&mut commands, now_in_ms);
                            flush(&commands);
                        }
                    }
                }
                continue;
            }
        }
        let write = ARENA.get_write_count(Ring::EVENT);
        if RUNNING.load(Ordering::Relaxed) && ARENA.get_read_count(Ring::EVENT) == write {
            let due = [retry.map(|(_, _, due_in_ms)| due_in_ms), timer.due()];
            let timeout_in_ns =
                due.into_iter().flatten().min().map_or(-1, |due_in_ms| {
                    (due_in_ms.saturating_sub(now_in_ms()) * 1_000_000) as i64
                });
            // SAFETY: `serve` only runs in the dedicated worker agent.
            unsafe { ARENA.wait(Ring::EVENT, write, timeout_in_ns) };
        }
    }
    let slot: *mut Option<Queue> = &raw mut QUEUE;
    // SAFETY: same as `process_event`. `QUEUE` holds JS handles of this instance, so it is
    // dropped here, not in the next worker's `Queue::start`.
    drop(unsafe { (*slot).take() });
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
    let now_in_ms = now_in_ms();
    ARENA.read_ring(Ring::EVENT, |frame| queue.process(now_in_ms, frame));
    flush(&queue.take_commands());
}

pub(crate) fn flush(commands: &[Command]) {
    let mut frame = Vec::new();
    let emitted = commands.iter().all(|command| {
        frame.clear();
        command.encode(&mut frame);
        emit(&frame)
    });
    if !emitted {
        report_error(Error::Arena(ArenaError::CommandOverflow));
    }
}

pub fn emit(frame: &[u8]) -> bool {
    assert!(
        frame.len() <= FETCH_SIZE_MAX,
        "command frame too large: {} > {}",
        frame.len(),
        FETCH_SIZE_MAX,
    );
    let written = ARENA.write_ring(Ring::COMMAND, frame);
    #[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
    ARENA.notify(Ring::COMMAND);
    written
}

pub fn report_error(error: Error) {
    let mut frame = Vec::new();
    Command::Error { error }.encode(&mut frame);
    let _ = emit(&frame);
}

#[cfg(all(feature = "file_store", target_arch = "wasm32"))]
mod opfs_store {
    use alloc::{format, string::ToString, vec::Vec};
    use core::primitive::{u8, u32, usize};

    use js_sys;
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{
        DomException, FileSystemDirectoryHandle, FileSystemFileHandle, FileSystemGetFileOptions,
        FileSystemReadWriteOptions, FileSystemSyncAccessHandle, WorkerGlobalScope,
    };

    use crate::{
        Version,
        file_store::{File, FilePath, FileStore, FileStoreError, Identifier, Index, Opened},
    };

    /// Classify a `JsValue` error (expected: `DOMException` or `TypeError`) into
    /// a `FileStoreError`. `context` names the failing operation and is used in
    /// messages only, never for classification.
    ///
    /// Paths where `TypeError` means something else must use a
    /// dedicated classifier (see `classify_get_file_handle`).
    fn classify(context: &str, error: JsValue) -> FileStoreError {
        if let Some(exception) = error.dyn_ref::<DomException>() {
            let message = format!("{}: {} ({})", context, exception.message(), exception.name());
            return match exception.name().as_str() {
                "InvalidStateError" => FileStoreError::InvalidState(message),
                "QuotaExceededError" => FileStoreError::QuotaExceeded(message),
                "NoModificationAllowedError" => FileStoreError::NoModificationAllowed(message),
                _ => FileStoreError::Unknown(message),
            };
        }
        // TypeError is not a DOMException, so it has no name() to match on.
        FileStoreError::Unsupported(format!("{}: {:?}", context, error))
    }

    /// Classifier dedicated to `getFileHandle`: there, `TypeError` means "name
    /// is not a valid file name" (whatwg/fs) — not the unsupported-offset
    /// meaning `classify()` assumes — so it maps to `InvalidName` instead.
    /// A genuine `DOMException` (NotAllowedError / NotFoundError /
    /// TypeMismatchError, …) still goes through the common classification.
    fn classify_get_file_handle(context: &str, error: JsValue) -> FileStoreError {
        if error.is_instance_of::<DomException>() {
            return classify(context, error);
        }
        FileStoreError::InvalidName(format!("{}: {:?}", context, error))
    }

    /// Read/write options positioned at byte offset.
    fn options_at(at: u32) -> FileSystemReadWriteOptions {
        let options = FileSystemReadWriteOptions::new();
        options.set_at(at as f64);
        options
    }

    /// Open `path` under `root_path`, creating the file when absent, and take its
    /// `SyncAccessHandle` (an exclusive lock on the file).
    async fn open(
        root_path: &FileSystemDirectoryHandle,
        path: &FilePath,
    ) -> Result<FileSystemSyncAccessHandle, FileStoreError> {
        let filename = path.join('.');
        let options = FileSystemGetFileOptions::new();
        options.set_create(true);
        let file_handle =
            JsFuture::from(root_path.get_file_handle_with_options(&filename, &options))
                .await
                .map_err(|e| classify_get_file_handle(&format!("getFileHandle {}", filename), e))?;

        // Per spec createSyncAccessHandle never throws TypeError (DOMExceptions
        // only), so the common classifier is sufficient on this path.
        let handle = JsFuture::from(
            file_handle.unchecked_ref::<FileSystemFileHandle>().create_sync_access_handle(),
        )
        .await
        .map_err(|e| classify(&format!("createSyncAccessHandle {}", filename), e))?;

        Ok(handle.unchecked_into())
    }

    async fn list(
        root_path: &FileSystemDirectoryHandle,
        path: &FilePath,
    ) -> Result<Vec<Version>, FileStoreError> {
        let keys = root_path.keys();
        let mut paths = Vec::new();
        loop {
            let next = keys.next().map_err(|e| classify("keys", e))?;
            let next: js_sys::IteratorNext =
                JsFuture::from(next).await.map_err(|e| classify("keys", e))?.unchecked_into();
            if next.done() {
                break;
            }
            paths.extend(next.value().as_string().and_then(|name| FilePath::split('.', &name)));
        }
        Ok(path.versions(paths.into_iter()))
    }

    /// OPFS-backed store: sync access handles to the snapshot/log pair plus the RAM
    /// index holding the entire current state.
    ///
    /// `unsaved` / `deleted` form the pending diff against the last successful
    /// `save()`; they are the only route by which mutations reach the disk.
    ///
    /// # Examples
    ///
    /// Full lifecycle (requires a dedicated worker agent, hence `no_run`):
    ///
    /// ```ignore
    /// let root_path = root_path().await?;
    /// let mut store = OpfsStore::handles(&root_path, "tenant", VERSION).await.1.and_then(OpfsStore::new)?;
    /// let id = store.issue_id();
    /// store.set(id, b"payload".to_vec());
    /// store.save()?;                                  // durable from here
    /// assert_eq!(store.get(id), Some(&b"payload"[..]));
    /// store.compact()?;                               // fold the log into the snapshot
    /// store.close();                                  // once, right before worker shutdown
    /// ```
    pub struct OpfsStore {
        snapshot: FileSystemSyncAccessHandle,
        log:      FileSystemSyncAccessHandle,
        index:    Index,
    }

    impl OpfsStore {
        /// Opens the snapshot and the log of `name`, creating them when absent, at
        /// the greatest existing version with the major and minor of `version`, or
        /// at `version` itself when there is none. Returns that version with the
        /// handles.
        async fn handles(
            root_path: &FileSystemDirectoryHandle,
            name: &str,
            version: Version,
        ) -> (Version, Opened<Self>) {
            let versions = match FilePath::new(name, version, File::Snapshot) {
                Ok(path) => list(root_path, &path).await,
                Err(error) => Err(error),
            };
            let found = match versions {
                Ok(versions) => version.find(&versions),
                Err(error) => return (version, Err(error)),
            };
            let opened = async {
                let (snapshot, log) = (
                    FilePath::new(name, found, File::Snapshot)?,
                    FilePath::new(name, found, File::Log)?,
                );
                let snapshot = open(root_path, &snapshot).await?;
                match open(root_path, &log).await {
                    Ok(log) => Ok((snapshot, log)),
                    Err(error) => {
                        snapshot.close();
                        Err(error)
                    }
                }
            }
            .await;
            (found, opened)
        }

        fn handle(&self, file: File) -> &FileSystemSyncAccessHandle {
            match file {
                File::Snapshot => &self.snapshot,
                File::Log => &self.log,
            }
        }
    }

    impl FileStore for OpfsStore {
        type Handle = FileSystemSyncAccessHandle;

        fn from_handles(
            (snapshot, log): (FileSystemSyncAccessHandle, FileSystemSyncAccessHandle),
        ) -> Self {
            Self { snapshot, log, index: Index::new() }
        }

        fn index(&self) -> &Index {
            &self.index
        }

        fn index_mut(&mut self) -> &mut Index {
            &mut self.index
        }

        fn size(&self, file: File) -> Result<u32, FileStoreError> {
            self.handle(file).get_size().map(|size| size as u32).map_err(|e| classify("getSize", e))
        }

        fn read_at(&self, file: File, buffer: &mut [u8], at: u32) -> Result<usize, FileStoreError> {
            self.handle(file)
                .read_with_u8_array_and_options(buffer, &options_at(at))
                .map(|read| read as usize)
                .map_err(|e| classify("read", e))
        }

        fn write_at(&self, file: File, data: &[u8], at: u32) -> Result<usize, FileStoreError> {
            self.handle(file)
                .write_with_u8_array_and_options(data, &options_at(at))
                .map(|written| written as usize)
                .map_err(|e| classify("write", e))
        }

        fn flush(&self, file: File) -> Result<(), FileStoreError> {
            self.handle(file).flush().map_err(|e| classify("flush", e))
        }

        fn truncate(&self, file: File, size: u32) -> Result<(), FileStoreError> {
            self.handle(file).truncate_with_u32(size).map_err(|e| classify("truncate", e))
        }

        fn close(&self) {
            self.snapshot.close();
            self.log.close();
        }
    }

    async fn root_path() -> Result<FileSystemDirectoryHandle, FileStoreError> {
        let worker: WorkerGlobalScope = js_sys::global()
            .dyn_into()
            .map_err(|_| FileStoreError::Unknown("not in WorkerGlobalScope".to_string()))?;
        let root_path = JsFuture::from(worker.navigator().storage().get_directory())
            .await
            .map_err(|e| classify("getDirectory", e))?;
        Ok(root_path.unchecked_into())
    }

    pub(super) async fn handles(
        root_path: &mut Option<FileSystemDirectoryHandle>,
        identifier: Identifier,
    ) -> (Identifier, Opened<OpfsStore>) {
        let found = match root_path.take() {
            Some(found) => found,
            None => match self::root_path().await {
                Ok(found) => found,
                Err(error) => return (identifier, Err(error)),
            },
        };
        let (version, opened) =
            OpfsStore::handles(root_path.insert(found), identifier.name, identifier.version).await;
        (Identifier { version, ..identifier }, opened)
    }

    #[cfg(test)]
    mod opfs_tests {
        //! Runs against real OPFS inside a dedicated worker agent
        //! (`run_in_dedicated_worker` — the environment
        //! `FileSystemSyncAccessHandle` requires).
        use wasm_bindgen_test::*;

        use super::*;
        use crate::{
            VERSION,
            file_store::cases::{self, Method, sever_record},
        };

        wasm_bindgen_test_configure!(run_in_dedicated_worker);

        fn open(
            root_path: &FileSystemDirectoryHandle,
        ) -> impl AsyncFn(
            Identifier,
        ) -> Result<
            (FileSystemSyncAccessHandle, FileSystemSyncAccessHandle),
            FileStoreError,
        > {
            async move |identifier: Identifier| {
                Ok((
                    super::open(
                        root_path,
                        &FilePath::new(identifier.name, identifier.version, File::Snapshot)?,
                    )
                    .await?,
                    super::open(
                        root_path,
                        &FilePath::new(identifier.name, identifier.version, File::Log)?,
                    )
                    .await?,
                ))
            }
        }

        /// Append raw torn bytes (half a record header) to an OPFS file — exactly
        /// the artifact a crash mid-save leaves behind. The store must be closed
        /// first: the SyncAccessHandle lock is exclusive.
        async fn tear_log(identifier: Identifier) {
            let worker: WorkerGlobalScope = js_sys::global().dyn_into().unwrap();
            let root_path =
                JsFuture::from(worker.navigator().storage().get_directory()).await.unwrap();
            let dir = root_path.unchecked_ref::<FileSystemDirectoryHandle>();
            let handle = super::open(
                dir,
                &FilePath::new(identifier.name, identifier.version, File::Log).unwrap(),
            )
            .await
            .unwrap();
            let size = handle.get_size().unwrap() as u32;
            handle.write_with_u8_array_and_options(&sever_record(), &options_at(size)).unwrap();
            handle.flush().unwrap();
            handle.close();
        }

        /// # i/o helpers and the single-writer premise
        #[wasm_bindgen_test]
        async fn short_reads_and_writes_are_looped_to_completion() {
            let root_path = root_path().await.unwrap();
            cases::trickle_io::<OpfsStore>(&open(&root_path), "opfs_short_io").await;
        }

        #[wasm_bindgen_test]
        async fn stalled_io_fails_as_unknown_instead_of_looping() {
            let root_path = root_path().await.unwrap();
            cases::stall_io::<OpfsStore>(&open(&root_path), "opfs_stalled_io").await;
        }

        #[wasm_bindgen_test]
        async fn every_method_refuses_a_shrunken_log() {
            let root_path = root_path().await.unwrap();
            cases::shrink_log::<OpfsStore>(&open(&root_path), "opfs_shrunken_log").await;
        }

        /// # save
        #[wasm_bindgen_test]
        async fn save_survives_a_fault_at_every_step() {
            let root_path = root_path().await.unwrap();
            cases::sweep::<OpfsStore>(&open(&root_path), "opfs_save_sweep", Method::Save).await;
        }

        /// # discard
        #[wasm_bindgen_test]
        async fn discard_survives_a_fault_at_every_step() {
            let root_path = root_path().await.unwrap();
            cases::sweep::<OpfsStore>(&open(&root_path), "opfs_discard_sweep", Method::Discard)
                .await;
        }

        /// # compact
        #[wasm_bindgen_test]
        async fn compact_survives_a_fault_at_every_step() {
            let root_path = root_path().await.unwrap();
            cases::sweep::<OpfsStore>(&open(&root_path), "opfs_compact_sweep", Method::Compact)
                .await;
        }

        /// # close
        #[wasm_bindgen_test]
        async fn a_reopened_store_inherits_the_pending_diff_of_a_closed_one() {
            let root_path = root_path().await.unwrap();
            let identifier = Identifier { name: "opfs_lost", version: VERSION };
            let kept = format!("kept {}", js_sys::Date::now());
            let mut store = OpfsStore::handles(&root_path, identifier.name, identifier.version)
                .await
                .1
                .and_then(OpfsStore::new)
                .unwrap();
            store.set(1, kept.clone().into_bytes());
            let diff = store.pending();

            assert!(
                OpfsStore::handles(&root_path, identifier.name, identifier.version)
                    .await
                    .1
                    .is_err()
            );
            store.close();
            assert!(matches!(store.save(), Err(FileStoreError::InvalidState(_))));

            let mut reopened = OpfsStore::handles(&root_path, identifier.name, identifier.version)
                .await
                .1
                .and_then(OpfsStore::new)
                .unwrap();
            reopened.replay(diff);
            reopened.save().unwrap();
            reopened.close();

            let again = OpfsStore::handles(&root_path, identifier.name, identifier.version)
                .await
                .1
                .and_then(OpfsStore::new)
                .unwrap();
            assert_eq!(again.get(1), Some(kept.as_bytes()));
            again.close();
        }

        /// # scenario
        #[wasm_bindgen_test]
        async fn a_random_walk_with_faults_matches_the_model() {
            let root_path = root_path().await.unwrap();
            cases::walk::<OpfsStore>(&open(&root_path), "opfs_model", 6, 40, tear_log).await;
        }

        /// # recorded behavior
        #[wasm_bindgen_test]
        async fn compact_rewrites_an_untouched_snapshot_in_full() {
            let root_path = root_path().await.unwrap();
            cases::pin_compact_rewrite::<OpfsStore>(&open(&root_path), "opfs_untouched").await;
        }

        /// # names
        #[wasm_bindgen_test]
        async fn the_versions_of_a_store_are_listed_while_one_is_open() {
            let root_path = root_path().await.unwrap();
            let versions = async |identifier: Identifier| {
                list(
                    &root_path,
                    &FilePath::new(identifier.name, identifier.version, File::Snapshot)?,
                )
                .await
            };
            cases::list_versions::<OpfsStore>(&open(&root_path), &versions, "opfs_versions").await;
        }

        #[wasm_bindgen_test]
        async fn handles_take_the_root_once_and_keep_it() {
            let identifier = Identifier { name: "opfs_root", version: Version([1, 0, 0]) };
            let mut root_path = None;
            let (found, opened) = handles(&mut root_path, identifier).await;
            assert_eq!((found.name, found.version), (identifier.name, identifier.version));
            OpfsStore::new(opened.unwrap()).unwrap().close();
            let taken: JsValue = root_path.clone().unwrap().into();
            let (_, opened) = handles(&mut root_path, identifier).await;
            OpfsStore::new(opened.unwrap()).unwrap().close();
            assert!(taken == JsValue::from(root_path.unwrap()));
        }

        #[wasm_bindgen_test]
        async fn a_store_is_found_by_the_major_and_minor_of_its_version() {
            let root_path = root_path().await.unwrap();
            let handles = async |name, version| OpfsStore::handles(&root_path, name, version).await;
            cases::find_version::<OpfsStore>(&open(&root_path), &handles, "opfs_found").await;
        }
    }
}

#[cfg(all(feature = "file_store", target_arch = "wasm32"))]
pub use opfs_store::OpfsStore;

#[cfg(test)]
mod emit_tests {
    use alloc::vec;

    use super::*;

    #[test]
    #[should_panic(expected = "command frame too large")]
    fn emit_panics_over_the_frame_limit() {
        emit(&vec![0; FETCH_SIZE_MAX + 1]);
    }
}

#[cfg(test)]
mod timer_tests {
    use alloc::vec;

    use super::*;

    #[test]
    fn a_timer_holds_set_timeout_and_gives_the_requests_due_in_order() {
        let mut timer = Timer::NONE;
        assert_eq!(timer.due(), None);
        let mut commands = vec![
            Command::SetTimeout { request: 1, delay_in_ms: 300 },
            Command::Persist,
            Command::SetTimeout { request: 2, delay_in_ms: 100 },
            Command::Reload,
            Command::SetTimeout { request: 3, delay_in_ms: 100 },
        ];
        timer.hold(&mut commands, 1_000);
        assert!(matches!(commands[..], [Command::Persist, Command::Reload]));
        assert_eq!(timer.due(), Some(1_100));
        assert!(timer.take(1_099).is_empty());
        assert_eq!(timer.take(1_100), [2, 3]);
        assert_eq!(timer.due(), Some(1_300));
        let mut commands = vec![Command::SetTimeout { request: 4, delay_in_ms: 0 }];
        timer.hold(&mut commands, 1_200);
        assert!(commands.is_empty());
        assert_eq!(timer.take(5_000), [4, 1]);
        assert_eq!(timer.due(), None);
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
    use crate::arena::initialize;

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
            emit_event(&[js::event("WINDOW_PAGE_HIDE")]);
            process_event();
        }
        // SAFETY: same as above.
        drop(unsafe { (*slot).take() });

        for restart in 0..RESTARTS {
            let worker = spawn();
            assert_ne!(receive(&worker, "ready", restart).await, 0.0, "restart {restart}");
            emit_event(&[js::event("WINDOW_PAGE_HIDE")]);
            assert_eq!(receive(&worker, "done", restart).await, 0.0, "restart {restart}");
            // SAFETY: same as `process_event`; the worker has ended.
            assert!(unsafe { (*slot).is_none() }, "restart {restart}");
        }
    }
}

#[cfg(test)]
mod wire_tests {
    use alloc::{string::String, vec, vec::Vec};

    use super::*;
    use crate::{
        FrameError, Rng,
        arena::{ArenaError, PanicError},
        bit::Composite,
    };

    fn id_bytes() -> [u8; 7] {
        [2, 20, 0, 0, 4, 3, 0]
    }

    #[test]
    fn element_event_flags_are_independent_bits() {
        let event = |flags| ElementEvent {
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
    fn the_largest_fetch_is_the_fetch_size_limit() {
        let fetch = Command::Fetch {
            request: 1,
            method:  Method::Post,
            path:    "a".repeat(u16::MAX as usize),
            body:    vec![7; BODY_SIZE_MAX],
        };
        assert_eq!(fetch.to_bytes().len(), FETCH_SIZE_MAX);
    }

    #[test]
    fn commands_encode_to_their_documented_layouts() {
        let id = dom::Id::new(&[(dom::Tag::Header, 0), (dom::Tag::Button, 3)]);
        let framed = |name: &str, tail: &[u8]| {
            let mut frame = vec![js::command(name)];
            frame.extend_from_slice(tail);
            frame
        };
        let with_id = |name: &str, tail: &[u8]| framed(name, &[&id_bytes()[..], tail].concat());
        let encode = |command: Command| {
            let mut frame = Vec::new();
            command.encode(&mut frame);
            frame
        };

        assert_eq!(
            encode(Command::SetText { id: id.clone(), value: String::from("hi") }),
            with_id("SET_TEXT", &[2, 0, b'h', b'i'])
        );
        assert_eq!(
            encode(Command::SetAttribute {
                id:        id.clone(),
                attribute: Attribute::Hidden,
                value:     String::from("x"),
            }),
            with_id("SET_ATTRIBUTE", &[9, 0, 1, 0, b'x'])
        );
        assert_eq!(
            encode(Command::AddClass { id: id.clone(), class: ClassName::Show }),
            with_id("ADD_CLASS", &[2, 0])
        );
        assert_eq!(
            encode(Command::SetStyle {
                id:       id.clone(),
                property: StyleProperty::Width,
                value:    StyleValue::Length(1.5, Unit::Px),
            }),
            with_id("SET_STYLE", &[8, 0, 3, 0, 0, 192, 63, 3])
        );
        assert_eq!(
            encode(Command::SetStyle {
                id:       id.clone(),
                property: StyleProperty::ZIndex,
                value:    StyleValue::Integer(-1),
            }),
            with_id("SET_STYLE", &[9, 0, 1, 255, 255, 255, 255])
        );
        assert_eq!(
            encode(Command::SetStyle {
                id:       id.clone(),
                property: StyleProperty::Cursor,
                value:    StyleValue::Keyword(Keyword::Grab),
            }),
            with_id("SET_STYLE", &[3, 0, 2, 3, 0])
        );
        assert_eq!(
            encode(Command::SetStyle {
                id:       id.clone(),
                property: StyleProperty::Background,
                value:    StyleValue::Text(String::from("red")),
            }),
            with_id("SET_STYLE", &[1, 0, 6, 3, 0, b'r', b'e', b'd'])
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
            with_id("SET_STYLE", &[7, 0, 4, 2, 3, 0, 0, 192, 63, 3, 3, 0, 0, 32, 192, 4])
        );
        assert_eq!(
            encode(Command::SetStyle {
                id:       id.clone(),
                property: StyleProperty::Height,
                value:    StyleValue::Number(0.5),
            }),
            with_id("SET_STYLE", &[6, 0, 5, 0, 0, 0, 63])
        );
        assert_eq!(
            encode(Command::RemoveStyle { id: id.clone(), property: StyleProperty::Cursor }),
            with_id("REMOVE_STYLE", &[3, 0])
        );
        assert_eq!(encode(Command::Focus { id: id.clone() }), with_id("FOCUS", &[]));
        assert_eq!(
            encode(Command::JsFn { id: id.clone(), name: FnName::ShowToast }),
            with_id("JS_FN", &[6, 0])
        );
        assert_eq!(
            encode(Command::Error { error: Error::Frame(FrameError::Decode) }),
            framed("ERROR", &[2, 1, 0, 1, 0, 6, 0, b'D', b'e', b'c', b'o', b'd', b'e'])
        );
        assert_eq!(
            encode(Command::Error { error: Error::Arena(ArenaError::CommandOverflow) }),
            framed("ERROR", &[2, 2, 0, 1, 0, 0, 0])
        );
        let panic = encode(Command::Error {
            error: Error::Panic(PanicError {
                location: String::from("a.rs:1"),
                message:  String::from("boom"),
            }),
        });
        assert_eq!(&panic[..6], framed("ERROR", &[2, 3, 0, 1, 0]));
        assert_eq!(encode(Command::Reload), framed("RELOAD", &[]));
        assert_eq!(
            encode(Command::ReadFile { id: id.clone(), request: 258, offset: 65535 }),
            with_id("READ_FILE", &[2, 1, 0, 0, 255, 255, 0, 0])
        );
        assert_eq!(
            encode(Command::SetQueryParameter { value: String::from("a=1") }),
            framed("SET_QUERY_PARAMETER", &[3, 0, b'a', b'=', b'1'])
        );
        assert_eq!(
            encode(Command::SetTimeout { request: 258, delay_in_ms: 1500 }),
            framed("SET_TIMEOUT", &[2, 1, 0, 0, 220, 5, 0, 0])
        );
        assert_eq!(encode(Command::Persist), framed("PERSIST", &[]));
        let connection = |command| encode(Command::Connection { connection: 258, command });
        assert_eq!(
            connection(ConnectionCommand::Create { configuration: String::from("{}") }),
            framed("CONNECTION_CREATE", &[2, 1, 0, 0, 2, 0, b'{', b'}'])
        );
        assert_eq!(
            connection(ConnectionCommand::Negotiate),
            framed("CONNECTION_NEGOTIATE", &[2, 1, 0, 0])
        );
        assert_eq!(
            connection(ConnectionCommand::Description(Description {
                sdp_type: SdpType::Answer,
                sdp:      String::from("v"),
            })),
            framed("CONNECTION_DESCRIPTION", &[2, 1, 0, 0, 2, 1, 0, b'v'])
        );
        assert_eq!(
            connection(ConnectionCommand::Candidate(Candidate {
                media_line: 3,
                media_id:   String::from("0"),
                candidate:  String::from("c"),
            })),
            framed("CONNECTION_CANDIDATE", &[2, 1, 0, 0, 3, 0, 1, 0, b'0', 1, 0, b'c'])
        );
        assert_eq!(
            connection(ConnectionCommand::Data(vec![9, 8])),
            framed("CONNECTION_DATA", &[2, 1, 0, 0, 2, 0, 9, 8])
        );
        assert_eq!(
            connection(ConnectionCommand::Discard),
            framed("CONNECTION_DISCARD", &[2, 1, 0, 0])
        );
        assert_eq!(
            encode(Command::Occupancy { name: String::from("a") }),
            framed("OCCUPANCY", &[1, 0, b'a'])
        );
        assert_eq!(
            encode(Command::Vacancy { name: String::from("a") }),
            framed("VACANCY", &[1, 0, b'a'])
        );
        assert_eq!(
            encode(Command::Fetch {
                request: 258,
                method:  Method::Post,
                path:    String::from("/a"),
                body:    vec![9, 8],
            }),
            framed("FETCH", &[2, 1, 0, 0, 3, 2, 0, b'/', b'a', 2, 0, 9, 8])
        );
        assert_eq!(
            encode(Command::CreateCredential {
                request: 258,
                user:    vec![7],
                name:    String::from("a"),
                salt:    vec![9, 8],
            }),
            framed("CREATE_CREDENTIAL", &[2, 1, 0, 0, 1, 0, 7, 1, 0, b'a', 2, 0, 9, 8])
        );
        assert_eq!(
            encode(Command::GetCredential {
                request: 258,
                allow:   vec![vec![5], vec![6, 7]],
                salt:    vec![9],
            }),
            framed("GET_CREDENTIAL", &[2, 1, 0, 0, 2, 0, 1, 0, 5, 2, 0, 6, 7, 1, 0, 9])
        );
        assert_eq!(
            &panic[6..],
            [12, 0, b'a', b'.', b'r', b's', b':', b'1', b':', b' ', b'b', b'o', b'o', b'm']
        );
    }
}

#[cfg(any(test, not(target_arch = "wasm32")))]
#[doc(hidden)]
pub mod js {
    use alloc::{collections::BTreeSet, format, string::String, vec::Vec};
    use core::{
        option::Option::Some,
        primitive::{char, str, u8},
    };

    pub const SOURCE: &str = concat!(
        include_str!("../distribution/js/arena.js"),
        include_str!("../distribution/host.js"),
    );

    fn after(head: &str) -> &'static str {
        let start = SOURCE.find(head).unwrap_or_else(|| panic!("{head} not found")) + head.len();
        &SOURCE[start..]
    }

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

    fn entries(body: &str) -> Vec<String> {
        body.lines()
            .map(|line| {
                let entry = line.trim().trim_end_matches(',');
                if entry == "null" { String::new() } else { unquote(entry) }
            })
            .collect()
    }

    pub fn array(name: &str) -> Vec<String> {
        let rest = after(&format!("const {name} = [\n"));
        entries(&rest[..rest.find("\n];").unwrap()])
    }

    pub fn member(object: &str, name: &str) -> Vec<String> {
        let rest = after(&format!("const {object} = {{\n"));
        let head = format!("    {name}: [\n");
        let rest = &rest[rest.find(&head).unwrap() + head.len()..];
        entries(&rest[..rest.find("\n    ],").unwrap()])
    }

    pub fn object(head: &str) -> Vec<(&'static str, &'static str)> {
        let rest = after(&format!("{head} = "));
        let rest = &rest[rest.find("{\n").unwrap() + 2..];
        rest[..rest.find("\n}").unwrap()]
            .lines()
            .filter_map(|line| line.trim().trim_end_matches(',').split_once(": "))
            .collect()
    }

    pub fn function(name: &str) -> &'static str {
        let rest = after(&format!("function {name}("));
        &rest[..rest.find("\n}\n").unwrap()]
    }

    /// `static IDENTIFIER` of `class {name}`.
    pub fn identifiers(name: &str) -> Vec<(&'static str, &'static str)> {
        let rest = after(&format!("class {name} {{\n    static IDENTIFIER = Object.freeze({{\n"));
        rest[..rest.find("\n    });").unwrap()]
            .lines()
            .filter_map(|line| line.trim().trim_end_matches(',').split_once(": "))
            .collect()
    }

    pub fn namespace(name: &str) -> &'static str {
        let rest = after(&format!("const {name} = {{\n"));
        &rest[..rest.find("\n};\n").unwrap()]
    }

    pub fn references(object: &str) -> BTreeSet<&'static str> {
        let head = format!("{object}.");
        SOURCE
            .match_indices(&head)
            .map(|(start, _)| {
                let rest = &SOURCE[start + head.len()..];
                &rest[..rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap()]
            })
            .collect()
    }

    pub fn methods(name: &str) -> BTreeSet<&'static str> {
        let rest = after(&format!("class {name} {{\n"));
        rest[..rest.find("\n}\n").unwrap()]
            .lines()
            .filter_map(|line| line.strip_prefix("    static "))
            .filter_map(|rest| rest.split_once('(').map(|(name, _)| name))
            .filter(|name| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
            .collect()
    }

    pub fn literals(head: &str) -> BTreeSet<&'static str> {
        SOURCE
            .match_indices(head)
            .map(|(start, _)| {
                let rest = &SOURCE[start + head.len()..];
                let rest =
                    rest.strip_prefix('"').unwrap_or_else(|| panic!("{head} without literal"));
                &rest[..rest.find('"').unwrap()]
            })
            .collect()
    }

    pub fn address(pattern: &str) -> String {
        let mut segments = Vec::new();
        for (start, _) in pattern.match_indices("::") {
            let rest = pattern[start + 2..].trim_start();
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
            let mut segment = String::new();
            for c in rest[..end].chars() {
                if c.is_ascii_uppercase() && !segment.is_empty() {
                    segment.push('_');
                }
                segment.push(c.to_ascii_uppercase());
            }
            segments.push(segment);
        }
        segments.join("_")
    }

    fn identifier(class: &str, name: &str) -> u8 {
        let (_, value) = identifiers(class)
            .into_iter()
            .find(|(key, _)| *key == name)
            .unwrap_or_else(|| panic!("{class}.IDENTIFIER.{name} not found"));
        value.parse().unwrap()
    }

    pub fn command(name: &str) -> u8 {
        identifier("Command", name)
    }

    pub fn event(name: &str) -> u8 {
        identifier("Event", name)
    }
}
