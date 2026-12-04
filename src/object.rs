use alloc::{string::String, vec, vec::Vec};
use core::{
    clone::Clone,
    cmp::PartialEq,
    convert::Into,
    fmt::{self, Debug, Display, Formatter},
    iter::Iterator,
    marker::Copy,
    ops::{Deref, DerefMut},
    option::Option::{self, None, Some},
    primitive::{i64, u8, u16, u32, u64, u128},
    result::Result::{self, Err, Ok},
    str::FromStr,
};

use arbitrary_int::u2;

use crate::{
    Input, Language, Output,
    bit::{self, Bits, Zero},
    event::store::Persistence,
    file_store::FileStore,
    host::{
        Attribute, Command, FnName,
        dom::{Id, Segment, Tag},
        parse_url_search_params,
    },
    time::{Stamp, Zone, from_unix_timestamp_in_ms},
};

#[derive(Debug)]
pub enum ObjectError {
    Decode(u32),
    Identifier,
}

bit::field! {
    /// ```
    /// # use app::object::Identifier;
    /// let identifier: Identifier = "01a225ea48597af5aa3b601e309f1071".parse().unwrap();
    /// assert_eq!(identifier, Identifier::from(0x01a225ea48597af5aa3b601e309f1071u128.to_le_bytes()));
    /// assert_eq!(format!("{identifier}"), "01a225ea48597af5aa3b601e309f1071");
    /// assert_eq!("01A225EA48597AF5AA3B601E309F1071".parse::<Identifier>().unwrap(), identifier);
    /// assert!("1".parse::<Identifier>().is_err());
    /// assert!("+1a225ea48597af5aa3b601e309f1071".parse::<Identifier>().is_err());
    /// assert!("01a225ea-4859-7af5-aa3b-601e309f1071".parse::<Identifier>().is_err());
    /// ```
    pub Identifier([u8; 16]),
    pub Created(Stamp),
    pub Modified(Stamp),
}

impl Input<'_> for Identifier {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self(Input::decode(input)?))
    }
}

impl Output for Identifier {
    fn encode(&self, output: &mut Vec<u8>) {
        self.0.encode(output);
    }
}

impl FromStr for Identifier {
    type Err = ObjectError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.len() != 32 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(ObjectError::Identifier);
        }
        let value = u128::from_str_radix(text, 16).map_err(|_| ObjectError::Identifier)?;
        Ok(Self(value.to_le_bytes()))
    }
}

impl Display for Identifier {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", u128::from_le_bytes(self.0))
    }
}

bit::composite! {
    /// ```
    /// # use app::{bit::Zero, object::{Created, Head, Identifier, Modified}};
    /// let mut head = Head::ZERO;
    /// head.stamp(946684800000);
    /// let (identifier, created) = (head.get::<Identifier>(), head.get::<Created>());
    /// assert_ne!(identifier, Identifier::ZERO);
    /// head.touch(946684860000);
    /// assert_eq!((head.get::<Identifier>(), head.get::<Created>()), (identifier, created));
    /// assert_ne!(head.get::<Modified>().0, created.0);
    /// ```
    pub struct Head { Identifier, Created, Modified }
}

impl Head {
    pub fn stamp(&mut self, now_in_ms: u64) {
        let now = from_unix_timestamp_in_ms(now_in_ms as i64, Zone::ZERO);
        self.set(new_identifier(now_in_ms));
        self.set(Created(now));
        self.set(Modified(now));
    }

    pub fn touch(&mut self, now_in_ms: u64) {
        self.set(Modified(from_unix_timestamp_in_ms(now_in_ms as i64, Zone::ZERO)));
    }
}

impl Input<'_> for Head {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        let head = Self::from_le_bytes(Input::decode(input)?);
        let valid = |stamp: Stamp| Stamp::decode(&mut &stamp.to_le_bytes()[..]).is_some();
        (valid(head.get::<Created>().0) && valid(head.get::<Modified>().0)).then_some(head)
    }
}

pub trait Body: Output + for<'a> Input<'a> {
    type Kind: Bits<Value = u8> + PartialEq;
    const KIND: Self::Kind;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Record<B: Body> {
    pub head: Head,
    pub body: B,
}

impl<B: Body> Record<B> {
    pub fn new(body: B) -> Self {
        Self { head: Head::ZERO, body }
    }
}

impl<B: Body> Input<'_> for Record<B> {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        if B::Kind::from(u8::decode(input)?) != B::KIND {
            return None;
        }
        Some(Self { head: Head::decode(input)?, body: B::decode(input)? })
    }
}

impl<B: Body> Deref for Record<B> {
    type Target = B;

    fn deref(&self) -> &B {
        &self.body
    }
}

impl<B: Body> DerefMut for Record<B> {
    fn deref_mut(&mut self) -> &mut B {
        &mut self.body
    }
}

impl<B: Body> Output for Record<B> {
    fn encode(&self, output: &mut Vec<u8>) {
        let kind: u8 = B::KIND.into();
        kind.encode(output);
        self.head.encode(output);
        self.body.encode(output);
    }
}

pub fn new_identifier(now_in_ms: u64) -> Identifier {
    let unix_timestamp_in_ms = u128::from(now_in_ms);
    let mut bytes = [0u8; 10];
    getrandom::fill(&mut bytes).unwrap();
    let random_a = u128::from(u16::from_le_bytes([bytes[0], bytes[1]]) & 0x0FFF);
    let random_b = u128::from(u64::from_le_bytes(bytes[2..].try_into().unwrap()) >> 2);
    let value = (unix_timestamp_in_ms & 0xFFFF_FFFF_FFFF) << 80
        | 7 << 76
        | random_a << 64
        | 2 << 62
        | random_b;
    Identifier::from(value.to_le_bytes())
}

// --- store ---

pub fn keys<B: Body>(store: &impl FileStore) -> impl Iterator<Item = u32> {
    let kind: u8 = B::KIND.into();
    store
        .range(0, u32::MAX)
        .filter(move |(_, bytes)| bytes.first() == Some(&kind))
        .map(|(id, _)| id)
}

pub fn list<B: Body>(store: &impl FileStore) -> Result<Vec<Record<B>>, ObjectError> {
    keys::<B>(store).map(|id| store.decode(id).ok_or(ObjectError::Decode(id))).collect()
}

pub fn exists(store: &impl FileStore) -> bool {
    store.range(0, u32::MAX).next().is_some()
}

// --- list ---

/// ```
/// # use app::host::{Attribute, Command, dom::{Id, Tag}};
/// # use app::object::List;
/// let list = List::new(|n| Id::new(&[(Tag::Ul, None), (Tag::Li, Some(n))]), 3);
/// assert_eq!(list.to_dom(2), Id::new(&[(Tag::Ul, None), (Tag::Li, Some(2))]));
/// assert_eq!(
///     list.show(1),
///     [
///         Command::RemoveAttribute { id: list.to_dom(1), attribute: Attribute::Hidden },
///         Command::SetAttribute { id: list.to_dom(2), attribute: Attribute::Hidden, value: String::new() },
///         Command::SetAttribute { id: list.to_dom(3), attribute: Attribute::Hidden, value: String::new() },
///     ]
/// );
/// ```
pub struct List {
    to_dom:  fn(u32) -> Id,
    maximum: u32,
}

impl List {
    pub const fn new(to_dom: fn(u32) -> Id, maximum: u32) -> Self {
        Self { to_dom, maximum }
    }

    pub fn to_dom(&self, n: u32) -> Id {
        (self.to_dom)(n)
    }

    pub fn show(&self, count: u32) -> Vec<Command> {
        (1..=self.maximum)
            .map(|n| {
                let id = self.to_dom(n);
                if n > count {
                    Command::SetAttribute { id, attribute: Attribute::Hidden, value: String::new() }
                } else {
                    Command::RemoveAttribute { id, attribute: Attribute::Hidden }
                }
            })
            .collect()
    }
}

// --- toast ---

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ToastPart {
    Slot(u32),
    Text(u32),
}

pub struct Toast {
    last: u2,
}

impl Zero for Toast {
    const ZERO: Self = Self { last: u2::new(0) };
}

impl Toast {
    pub const SLOTS: u32 = 2;

    pub fn to_dom(part: ToastPart) -> Id {
        match part {
            ToastPart::Slot(n) => Id::new(&[(Tag::Toast, None), (Tag::Button, Some(n))]),
            ToastPart::Text(n) => {
                Id::new(&[(Tag::Toast, None), (Tag::Button, Some(n)), (Tag::P, None)])
            }
        }
    }

    pub fn from_dom(id: &Id) -> Option<ToastPart> {
        let path: Vec<(Tag, Option<u32>)> = id.0.iter().map(|s| (s.tag, s.n)).collect();
        let part = match path.as_slice() {
            [(Tag::Toast, None), (Tag::Button, Some(n))] => ToastPart::Slot(*n),
            [(Tag::Toast, None), (Tag::Button, Some(n)), (Tag::P, None)] => ToastPart::Text(*n),
            _ => return None,
        };
        let (ToastPart::Slot(n) | ToastPart::Text(n)) = part;
        (1..=Self::SLOTS).contains(&n).then_some(part)
    }

    pub fn show(&mut self, message: impl Into<String>) -> Vec<Command> {
        let slot = u32::from(self.last.value()) % Self::SLOTS + 1;
        self.last = u2::new(slot as u8);
        vec![
            Command::SetText { id: Self::to_dom(ToastPart::Text(slot)), value: message.into() },
            Command::JsFn { id: Self::to_dom(ToastPart::Slot(slot)), name: FnName::ShowToast },
        ]
    }

    pub fn hide(slot: u32) -> Command {
        Command::JsFn { id: Self::to_dom(ToastPart::Slot(slot)), name: FnName::HideToast }
    }
}

#[cfg(test)]
impl Toast {
    pub fn parts() -> impl Iterator<Item = ToastPart> {
        (1..=Self::SLOTS).flat_map(|n| [ToastPart::Slot(n), ToastPart::Text(n)])
    }
}

// --- preservation ---

pub struct Preservation<const N: u32> {
    persistence: Persistence,
}

impl<const N: u32> Preservation<N> {
    pub const fn new(persistence: Persistence) -> Self {
        Self { persistence }
    }

    pub fn to_dom() -> Id {
        Id::new(&[(Tag::Header, None), (Tag::Input, Some(N))])
    }

    pub fn persistence(&self) -> Persistence {
        self.persistence
    }

    pub fn saved(&self) -> bool {
        self.persistence.saved()
    }

    pub fn mark(&mut self, persistence: Persistence) -> Command {
        self.persistence = persistence;
        self.draw()
    }

    pub fn draw(&self) -> Command {
        if self.saved() {
            Command::SetAttribute {
                id:        Self::to_dom(),
                attribute: Attribute::Checked,
                value:     String::new(),
            }
        } else {
            Command::RemoveAttribute { id: Self::to_dom(), attribute: Attribute::Checked }
        }
    }
}

// --- dialog ---

pub trait Content {
    fn display(&self, language: Language) -> &'static str;
    fn reveal(&self) -> Vec<Command>;
    fn conceal() -> Vec<Command>;
}

/// ```
/// # use app::{Language, host::{Command, dom::{Id, Tag}}};
/// # use app::object::{Authentication, Content, Dialog};
/// struct Entry;
/// impl Content for Entry {
///     fn display(&self, _: Language) -> &'static str { "Save" }
///     fn reveal(&self) -> Vec<Command> { vec![] }
///     fn conceal() -> Vec<Command> { vec![] }
/// }
/// let dialog = Dialog::<Entry, 1>::Authentication(Authentication);
/// assert_eq!(Dialog::<Entry, 1>::to_dom(), Id::new(&[(Tag::Dialog, None)]));
/// assert_eq!(dialog.display(Language::Ja), "ログイン");
/// let shown = dialog.show(Language::Ja);
/// assert_eq!(shown.last(), Some(&Command::ShowModal { id: Dialog::<Entry, 1>::to_dom() }));
/// assert!(shown.contains(&Command::SetText {
///     id:    Id::new(&[(Tag::Dialog, None), (Tag::Button, Some(1))]),
///     value: "ログイン".into(),
/// }));
/// let hidden = Dialog::<Entry, 1>::Entry(Entry).hide();
/// assert_eq!(hidden, [Command::Close { id: Dialog::<Entry, 1>::to_dom() }]);
/// assert_eq!(dialog.hide()[1..], dialog.reset());
/// ```
#[derive(Clone, Debug, PartialEq)]
pub enum Dialog<E, const N: u32> {
    Authentication(Authentication),
    Entry(E),
}

impl<E, const N: u32> Dialog<E, N> {
    pub fn to_dom() -> Id {
        Id::new(&[(Tag::Dialog, None)])
    }
}

impl<E: Content, const N: u32> Dialog<E, N> {
    pub fn display(&self, language: Language) -> &'static str {
        match self {
            Self::Authentication(authentication) => authentication.display(language),
            Self::Entry(entry) => entry.display(language),
        }
    }

    pub fn show(&self, language: Language) -> Vec<Command> {
        let mut commands = match self {
            Self::Authentication(authentication) => {
                let mut commands = E::conceal();
                commands.extend(authentication.reveal());
                commands
            }
            Self::Entry(entry) => {
                let mut commands = Authentication::conceal();
                commands.extend(entry.reveal());
                commands
            }
        };
        commands.push(Command::SetText {
            id:    Submit::<N>::to_dom(),
            value: String::from(self.display(language)),
        });
        commands.push(Command::ShowModal { id: Self::to_dom() });
        commands
    }

    pub fn hide(&self) -> Vec<Command> {
        let mut commands = vec![Command::Close { id: Self::to_dom() }];
        commands.extend(self.reset());
        commands
    }

    pub fn reset(&self) -> Vec<Command> {
        match self {
            Self::Authentication(authentication) => authentication.reset(),
            Self::Entry(_) => vec![],
        }
    }
}

// --- authentication ---

/// ```
/// # use app::{Language, host::dom::{Id, Tag}};
/// # use app::object::{Authentication, Field};
/// assert_eq!(
///     Authentication::to_dom(Field::Email),
///     Id::new(&[(Tag::Dialog, None), (Tag::Label, Some(1))])
/// );
/// assert_eq!(
///     Authentication::to_name(Field::Create),
///     Id::new(&[(Tag::Dialog, None), (Tag::Label, Some(3)), (Tag::Span, None)])
/// );
/// assert_eq!(
///     Authentication::to_input(Field::Password),
///     Id::new(&[(Tag::Dialog, None), (Tag::Label, Some(2)), (Tag::Input, Some(1))])
/// );
/// assert_eq!(
///     Authentication::to_input(Field::Email),
///     Id::new(&[(Tag::Dialog, None), (Tag::Label, Some(1)), (Tag::Input, None)])
/// );
/// assert_eq!(Authentication.display(Language::Ja), "ログイン");
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Authentication;

impl Authentication {
    const ENTRY: u32 = 1;

    pub fn to_dom(field: Field) -> Id {
        Id::new(&[(Tag::Dialog, None), (Tag::Label, Some(field.number()))])
    }

    pub fn to_name(field: Field) -> Id {
        let mut id = Self::to_dom(field);
        id.0.push(Segment { tag: Tag::Span, n: None });
        id
    }

    pub fn to_input(field: Field) -> Id {
        let mut id = Self::to_dom(field);
        id.0.push(Segment {
            tag: Tag::Input,
            n:   (field == Field::Password).then_some(Self::ENTRY),
        });
        id
    }

    pub fn display(&self, language: Language) -> &'static str {
        match language {
            Language::En(_) => "Login",
            Language::Ja => "ログイン",
        }
    }

    fn reveal(&self) -> Vec<Command> {
        Self::draw(false)
    }

    fn conceal() -> Vec<Command> {
        Self::draw(true)
    }

    fn draw(concealed: bool) -> Vec<Command> {
        Field::list()
            .iter()
            .flat_map(|&field| {
                [
                    if concealed {
                        Command::SetAttribute {
                            id:        Self::to_dom(field),
                            attribute: Attribute::Hidden,
                            value:     String::new(),
                        }
                    } else {
                        Command::RemoveAttribute {
                            id:        Self::to_dom(field),
                            attribute: Attribute::Hidden,
                        }
                    },
                    if concealed {
                        Command::SetAttribute {
                            id:        Self::to_input(field),
                            attribute: Attribute::Disabled,
                            value:     String::new(),
                        }
                    } else {
                        Command::RemoveAttribute {
                            id:        Self::to_input(field),
                            attribute: Attribute::Disabled,
                        }
                    },
                ]
            })
            .collect()
    }

    fn reset(&self) -> Vec<Command> {
        vec![
            Command::SetValue { id: Self::to_input(Field::Password), value: String::new() },
            Command::RemoveAttribute {
                id:        Self::to_input(Field::Create),
                attribute: Attribute::Checked,
            },
        ]
    }
}

// --- submit ---

/// ```
/// # use app::host::dom::{Id, Tag};
/// # use app::object::Submit;
/// assert_eq!(Submit::<1>::to_dom(), Id::new(&[(Tag::Dialog, None), (Tag::Button, Some(1))]));
/// assert_eq!(Submit::<0>::to_dom(), Id::new(&[(Tag::Dialog, None), (Tag::Button, None)]));
/// assert_eq!(Submit::<1>::from_dom(&Submit::<1>::to_dom()), Some(Submit));
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Submit<const N: u32>;

impl<const N: u32> Submit<N> {
    pub fn to_dom() -> Id {
        Id::new(&[(Tag::Dialog, None), (Tag::Button, (N > 0).then_some(N))])
    }

    pub fn from_dom(id: &Id) -> Option<Self> {
        (*id == Self::to_dom()).then_some(Self)
    }
}

// --- form ---

crate::enumerate! {
    pub Field(u8) {
        Other,
        Email,
        Password,
        Create,
    }
}

impl Field {
    pub fn list() -> &'static [Self] {
        &Self::LIST[1..]
    }

    /// ```
    /// # use app::object::Field;
    /// assert_eq!(Field::Email.number(), 1);
    /// assert_eq!(Field::Password.number(), 2);
    /// assert_eq!(Field::Create.number(), 3);
    /// ```
    pub fn number(self) -> u32 {
        u32::from(u8::from(self))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Other => "",
            Self::Email => "email",
            Self::Password => "password",
            Self::Create => "create",
        }
    }

    /// ```
    /// # use app::{Language, object::Field};
    /// assert_eq!(Field::Email.display(Language::Ja), "メールアドレス");
    /// assert_eq!(Field::Password.display(Language::Ja), "パスワード");
    /// assert_eq!(Field::Create.display(Language::Ja), "作成");
    /// ```
    pub fn display(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Other, _) => "",
            (Self::Email, Language::En(_)) => "Email",
            (Self::Email, Language::Ja) => "メールアドレス",
            (Self::Password, Language::En(_)) => "Password",
            (Self::Password, Language::Ja) => "パスワード",
            (Self::Create, Language::En(_)) => "Create",
            (Self::Create, Language::Ja) => "作成",
        }
    }
}

/// ```
/// # use app::object::Form;
/// assert_eq!(
///     Form::from("email=a%40example.jp&password=secret&create=on"),
///     Form { email: "a@example.jp".into(), password: "secret".into(), create: true }
/// );
/// assert_eq!(Form::from(""), Form { email: "".into(), password: "".into(), create: false });
/// ```
#[derive(Debug, PartialEq)]
pub struct Form {
    pub email:    String,
    pub password: String,
    pub create:   bool,
}

impl From<&str> for Form {
    fn from(value: &str) -> Self {
        let pairs = parse_url_search_params(value);
        let first = |field: Field| {
            pairs.iter().find(|(key, _)| key == field.name()).map(|(_, value)| value.clone())
        };
        Self {
            email:    first(Field::Email).unwrap_or_default(),
            password: first(Field::Password).unwrap_or_default(),
            create:   first(Field::Create).is_some(),
        }
    }
}

#[cfg(test)]
mod toast_tests {
    use alloc::format;

    use super::*;

    #[test]
    fn every_toast_part_survives_the_dom_round_trip_under_a_distinct_id() {
        let parts: Vec<ToastPart> = Toast::parts().collect();
        assert_eq!(parts.len(), 2 * Toast::SLOTS as usize);
        for (index, &part) in parts.iter().enumerate() {
            let id = Toast::to_dom(part);
            assert_eq!(Toast::from_dom(&id), Some(part), "{part:?}");
            for &other in &parts[index + 1..] {
                assert_ne!(id, Toast::to_dom(other), "{part:?} {other:?}");
            }
        }
    }

    #[test]
    fn ids_outside_the_slots_belong_to_no_toast() {
        for n in [0, Toast::SLOTS + 1, u32::MAX - 1] {
            assert_eq!(Toast::from_dom(&Toast::to_dom(ToastPart::Slot(n))), None, "{n}");
            assert_eq!(Toast::from_dom(&Toast::to_dom(ToastPart::Text(n))), None, "{n}");
        }
        let mut deeper = Toast::to_dom(ToastPart::Text(1));
        deeper.0.push(Segment { tag: Tag::Span, n: None });
        assert_eq!(Toast::from_dom(&deeper), None);
        assert_eq!(Toast::from_dom(&Id::new(&[(Tag::Toast, None)])), None);
    }

    #[test]
    fn each_message_takes_the_slot_after_the_last_one() {
        let mut toast = Toast::ZERO;
        for index in 0..(4 * Toast::SLOTS) {
            let slot = index % Toast::SLOTS + 1;
            let message = format!("message {index}");
            assert_eq!(
                toast.show(message.clone()),
                [
                    Command::SetText {
                        id:    Toast::to_dom(ToastPart::Text(slot)),
                        value: message,
                    },
                    Command::JsFn {
                        id:   Toast::to_dom(ToastPart::Slot(slot)),
                        name: FnName::ShowToast,
                    },
                ],
                "{index}"
            );
            assert_eq!(
                Toast::hide(slot),
                Command::JsFn {
                    id:   Toast::to_dom(ToastPart::Slot(slot)),
                    name: FnName::HideToast,
                }
            );
        }
    }
}

#[cfg(test)]
mod preservation_tests {
    use super::*;

    #[test]
    fn the_checkbox_sits_at_the_header_input_given_by_its_type() {
        assert_eq!(
            Preservation::<1>::to_dom(),
            Id::new(&[(Tag::Header, None), (Tag::Input, Some(1))])
        );
        assert_eq!(
            Preservation::<2>::to_dom(),
            Id::new(&[(Tag::Header, None), (Tag::Input, Some(2))])
        );
    }

    #[test]
    fn every_mark_checks_the_box_exactly_when_the_new_persistence_is_saved() {
        for &from in Persistence::LIST {
            for &to in Persistence::LIST {
                let mut preservation = Preservation::<2>::new(from);
                let command = preservation.mark(to);
                let id = Preservation::<2>::to_dom();
                let expected = if to.saved() {
                    Command::SetAttribute {
                        id,
                        attribute: Attribute::Checked,
                        value: String::new(),
                    }
                } else {
                    Command::RemoveAttribute { id, attribute: Attribute::Checked }
                };
                assert_eq!(command, expected, "{from:?} -> {to:?}");
                assert_eq!(preservation.persistence(), to, "{from:?} -> {to:?}");
                assert_eq!(preservation.draw(), expected, "{from:?} -> {to:?}");
            }
        }
    }
}

#[cfg(test)]
mod dialog_tests {
    use alloc::format;
    use std::fs;

    use super::*;
    use crate::En;

    struct Entry;

    impl Content for Entry {
        fn display(&self, _: Language) -> &'static str {
            "Save"
        }

        fn reveal(&self) -> Vec<Command> {
            vec![Command::SetText {
                id:    Id::new(&[(Tag::Dialog, None), (Tag::H3, None)]),
                value: String::from("revealed"),
            }]
        }

        fn conceal() -> Vec<Command> {
            vec![Command::SetText {
                id:    Id::new(&[(Tag::Dialog, None), (Tag::H3, None)]),
                value: String::new(),
            }]
        }
    }

    type Subject = Dialog<Entry, 2>;

    fn state(commands: &[Command], id: &Id, attribute: Attribute) -> Option<bool> {
        commands.iter().rev().find_map(|command| match command {
            Command::SetAttribute { id: i, attribute: a, .. } if i == id && *a == attribute => {
                Some(true)
            }
            Command::RemoveAttribute { id: i, attribute: a } if i == id && *a == attribute => {
                Some(false)
            }
            _ => None,
        })
    }

    #[test]
    fn showing_one_content_conceals_the_other() {
        for language in [Language::Ja, Language::En(En::Gb)] {
            for (dialog, authenticating) in
                [(Subject::Authentication(Authentication), true), (Subject::Entry(Entry), false)]
            {
                let commands = dialog.show(language);
                for &field in Field::list() {
                    let label = Authentication::to_dom(field);
                    let input = Authentication::to_input(field);
                    assert_eq!(state(&commands, &label, Attribute::Hidden), Some(!authenticating));
                    assert_eq!(
                        state(&commands, &input, Attribute::Disabled),
                        Some(!authenticating)
                    );
                }
                let heading = if authenticating { "" } else { "revealed" };
                assert!(commands.contains(&Command::SetText {
                    id:    Id::new(&[(Tag::Dialog, None), (Tag::H3, None)]),
                    value: String::from(heading),
                }));
                assert!(commands.contains(&Command::SetText {
                    id:    Submit::<2>::to_dom(),
                    value: String::from(dialog.display(language)),
                }));
                assert_eq!(commands.last(), Some(&Command::ShowModal { id: Subject::to_dom() }));
            }
        }
    }

    #[test]
    fn hiding_authentication_closes_first_and_forgets_the_password_and_the_creation() {
        assert_eq!(
            Subject::Authentication(Authentication).hide(),
            [
                Command::Close { id: Subject::to_dom() },
                Command::SetValue {
                    id:    Id::new(&[
                        (Tag::Dialog, None),
                        (Tag::Label, Some(2)),
                        (Tag::Input, Some(1))
                    ]),
                    value: String::new(),
                },
                Command::RemoveAttribute {
                    id:        Id::new(&[
                        (Tag::Dialog, None),
                        (Tag::Label, Some(3)),
                        (Tag::Input, None)
                    ]),
                    attribute: Attribute::Checked,
                },
            ]
        );
    }

    #[test]
    fn every_authentication_part_exists_in_each_html_with_its_form_name() {
        let opening = |html: &str, id: &Id| {
            let name =
                id.0.iter()
                    .map(|segment| {
                        let tag = format!("{:?}", segment.tag).to_lowercase();
                        segment.n.map_or(tag.clone(), |n| format!("{tag}-{n}"))
                    })
                    .collect::<Vec<String>>()
                    .join("_");
            let at = html.find(&format!("id=\"{name}\"")).expect(&name);
            let start = html[..at].rfind('<').unwrap();
            String::from(&html[start..at + html[at..].find('>').unwrap()])
        };
        for app in ["calendar", "coc7th"] {
            let path = format!("{}/distribution/{app}/index.html", env!("CARGO_MANIFEST_DIR"));
            let html = fs::read_to_string(path).unwrap();
            for &field in Field::list() {
                opening(&html, &Authentication::to_dom(field));
                opening(&html, &Authentication::to_name(field));
                let input = opening(&html, &Authentication::to_input(field));
                assert!(input.contains(&format!("name=\"{}\"", field.name())), "{app}: {input}");
            }
        }
    }

    #[test]
    fn ids_of_other_numbers_belong_to_no_submit() {
        assert_eq!(Submit::<1>::from_dom(&Submit::<0>::to_dom()), None);
        assert_eq!(Submit::<0>::from_dom(&Submit::<1>::to_dom()), None);
        assert_eq!(Submit::<1>::from_dom(&Subject::to_dom()), None);
    }
}

#[cfg(test)]
mod form_tests {
    use alloc::format;

    use super::*;
    use crate::Rng;

    #[test]
    fn a_form_takes_the_first_value_of_each_field_and_ignores_other_names() {
        let names = ["email", "password", "create", "1", "2", "8", "x"];
        for seed in 0..500 {
            let mut rng = Rng::new(seed);
            let pairs: Vec<(&str, String)> = (0..rng.below(7))
                .map(|_| (names[rng.below(names.len())], format!("v{}", rng.below(100))))
                .collect();
            let value = pairs
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<String>>()
                .join("&");
            let first = |name: &str| {
                pairs.iter().find(|(key, _)| *key == name).map(|(_, value)| value.clone())
            };
            let expected = Form {
                email:    first("email").unwrap_or_default(),
                password: first("password").unwrap_or_default(),
                create:   first("create").is_some(),
            };
            assert_eq!(Form::from(value.as_str()), expected, "{value}");
        }
    }
}
