use alloc::{string::String, vec, vec::Vec};
use core::{
    clone::Clone,
    cmp::PartialEq,
    convert::{Infallible, Into},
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
    ColorScheme, Input, Language as Lang, Output,
    bit::{self, Bits, Zero},
    event::store::Persistence,
    file_store::FileStore,
    host::{
        Attribute, Command, FnName,
        dom::{Id, Segment, Tag},
        parse_url_search_params,
    },
    object::conflict::{Choice, Describe},
    parse,
    sync::is_state,
    time::{Stamp, Zone, from_unix_timestamp_in_ms},
};

pub mod conflict;

#[derive(Debug)]
pub enum ObjectError {
    Decode(u32),
    Identifier,
    Kind(u8),
    Merge,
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
    /// # use app::{bit::Zero, object::{Created, Head, Identifier, Modified, new_identifier}};
    /// let mut head = Head::ZERO;
    /// head.stamp(946684800000);
    /// assert_eq!(head.get::<Identifier>(), Identifier::ZERO);
    /// head.set(new_identifier(946684800000));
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

    pub fn matches(bytes: &[u8]) -> bool {
        bytes.first().is_some_and(|&kind| B::Kind::from(kind) == B::KIND)
    }
}

impl<B: Body> Input<'_> for Record<B> {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        if !Self::matches(input) {
            return None;
        }
        u8::decode(input)?;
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

pub fn identify(bytes: &[u8]) -> Option<Identifier> {
    Identifier::decode(&mut bytes.get(1..)?)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Local,
    Remote,
}

/// ```
/// # use app::object::{Side, select};
/// assert_eq!(select(Some(1), 1, 2, || unreachable!()), 2);
/// assert_eq!(select(Some(1), 2, 1, || unreachable!()), 2);
/// assert_eq!(select(None, 2, 2, || unreachable!()), 2);
/// assert_eq!(select(Some(1), 2, 3, || Side::Local), 2);
/// assert_eq!(select(None, 2, 3, || Side::Remote), 3);
/// ```
pub fn select<T: Copy + PartialEq>(
    ancestor: Option<T>,
    local: T,
    remote: T,
    choose: impl FnOnce() -> Side,
) -> T {
    if local == remote || ancestor == Some(local) {
        remote
    } else if ancestor == Some(remote) {
        local
    } else {
        match choose() {
            Side::Local => local,
            Side::Remote => remote,
        }
    }
}

pub trait Merge: Body + Clone + PartialEq {
    type Item: Bits<Value = u8> + Debug + PartialEq;
    const CONFLICT: Self::Kind;

    fn merge(
        ancestor: Option<&Self>,
        local: &Self,
        remote: &Self,
        choose: impl FnMut(Self::Item) -> Side,
    ) -> Self;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Conflict<B: Merge> {
    pub subject:     Identifier,
    pub items:       Vec<B::Item>,
    pub alternative: Option<Record<B>>,
}

impl<B: Merge> Conflict<B> {
    pub fn differences(&self, current: &B) -> Vec<B::Item> {
        let mut differences = Vec::new();
        if let Some(alternative) = &self.alternative {
            B::merge(None, current, &alternative.body, |item| {
                if self.items.contains(&item) {
                    differences.push(item);
                }
                Side::Local
            });
        }
        differences
    }

    pub fn adopt(&self, current: &B, items: &[B::Item]) -> Option<B> {
        let alternative = self.alternative.as_ref()?;
        Some(B::merge(None, current, &alternative.body, |item| {
            if self.items.contains(&item) && items.contains(&item) {
                Side::Remote
            } else {
                Side::Local
            }
        }))
    }
}

impl<B: Merge> Body for Conflict<B> {
    type Kind = B::Kind;
    const KIND: B::Kind = B::CONFLICT;
}

impl<B: Merge> Input<'_> for Conflict<B> {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        let subject = Identifier::decode(input)?;
        let items = Vec::<u8>::decode(input)?.into_iter().map(B::Item::from).collect();
        Some(Self { subject, items, alternative: Option::decode(input)? })
    }
}

impl<B: Merge> Output for Conflict<B> {
    fn encode(&self, output: &mut Vec<u8>) {
        self.subject.encode(output);
        let items: Vec<u8> = self.items.iter().map(|&item| item.into()).collect();
        items.encode(output);
        self.alternative.encode(output);
    }
}

impl<B: Merge> Record<B> {
    pub fn merge(
        ancestor: Option<&Self>,
        local: Option<&Self>,
        remote: Option<&Self>,
    ) -> (Option<Self>, Option<Conflict<B>>) {
        let ancestor = ancestor.map(|record| &record.body);
        let (local, remote) = match (local, remote) {
            (Some(local), Some(remote)) => (local, remote),
            (Some(record), None) | (None, Some(record)) => {
                if ancestor == Some(&record.body) {
                    return (None, None);
                }
                let conflict = ancestor.map(|_| Conflict {
                    subject:     record.head.get(),
                    items:       Vec::new(),
                    alternative: None,
                });
                return (Some(record.clone()), conflict);
            }
            (None, None) => return (None, None),
        };
        let modified = (local.head.get::<Modified>(), remote.head.get::<Modified>());
        let (latest, alternative) =
            if modified.0 > modified.1 { (Side::Local, remote) } else { (Side::Remote, local) };
        let mut items = Vec::new();
        let body = B::merge(ancestor, &local.body, &remote.body, |item| {
            items.push(item);
            latest
        });
        let conflict = (!items.is_empty()).then(|| Conflict {
            subject: remote.head.get(),
            items,
            alternative: Some(alternative.clone()),
        });
        if body == remote.body {
            return (Some(remote.clone()), conflict);
        }
        let mut head = remote.head;
        head.set(modified.0.max(modified.1));
        (Some(Self { head, body }), conflict)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Merged {
    pub record:   Option<Vec<u8>>,
    pub conflict: Option<Vec<u8>>,
}

pub fn merge<B: Merge>(
    ancestor: Option<&[u8]>,
    local: Option<&[u8]>,
    remote: Option<&[u8]>,
    now_in_ms: u64,
) -> Result<Merged, ObjectError> {
    let decode = |bytes: Option<&[u8]>| {
        bytes.map(|bytes| parse::<Record<B>>(bytes).ok_or(ObjectError::Merge)).transpose()
    };
    let (ancestor, local, remote) = (decode(ancestor)?, decode(local)?, decode(remote)?);
    let (record, conflict) = Record::merge(ancestor.as_ref(), local.as_ref(), remote.as_ref());
    Ok(Merged {
        record:   record.map(|record| record.to_bytes()),
        conflict: conflict.map(|conflict| {
            let mut record = Record::new(conflict);
            record.head.set(new_identifier(now_in_ms));
            record.head.stamp(now_in_ms);
            record.to_bytes()
        }),
    })
}

pub type Merger = fn(
    ancestor: Option<&[u8]>,
    local: Option<&[u8]>,
    remote: Option<&[u8]>,
    now_in_ms: u64,
) -> Result<Merged, ObjectError>;

pub struct Rule<S> {
    decodable: fn(&[u8]) -> bool,
    merge:     Merger,
    subject:   fn(&S, u32) -> Option<u32>,
    settled:   fn(&S, u32) -> bool,
    name:      fn(&S, u32) -> Option<String>,
    choices:   fn(&S, u32, Lang) -> Vec<Choice>,
    resolve:   fn(&mut S, u32, &[usize], u64),
}

impl<S: FileStore> Rule<S> {
    pub const fn record<B: Merge>() -> Self {
        Self {
            decodable: |bytes| parse::<Record<B>>(bytes).is_some(),
            merge:     merge::<B>,
            subject:   |_, _| None,
            settled:   |_, _| false,
            name:      |_, _| None,
            choices:   |_, _, _| Vec::new(),
            resolve:   |_, _, _, _| {},
        }
    }

    pub const fn conflict<B: Describe>() -> Self {
        Self {
            decodable: |bytes| parse::<Record<Conflict<B>>>(bytes).is_some(),
            merge:     |_, local, remote, _| {
                Ok(Merged { record: local.and(remote).map(<[u8]>::to_vec), conflict: None })
            },
            subject:   |store, id| Conflict::<B>::find_subject(store, id),
            settled:   |store, id| Conflict::<B>::find_subject(store, id).is_none(),
            name:      |store, id| Conflict::<B>::find_name(store, id),
            choices:   |store, id, language| Conflict::<B>::list_choices(store, id, language),
            resolve:   |store, id, chosen, now_in_ms| {
                Conflict::<B>::resolve(store, id, chosen, now_in_ms);
            },
        }
    }
}

pub trait Kinds: From<u8> {
    fn rule<S: FileStore>(self) -> Option<Rule<S>>;

    fn find_rule<S: FileStore>(bytes: &[u8]) -> Option<Rule<S>> {
        Self::from(*bytes.first()?).rule()
    }

    fn check<S: FileStore>(store: &S) -> Result<(), ObjectError> {
        store.range(0, u32::MAX).filter(|(_, bytes)| !is_state(bytes)).try_for_each(
            |(id, bytes)| {
                let &kind = bytes.first().ok_or(ObjectError::Decode(id))?;
                let rule = Self::find_rule::<S>(bytes).ok_or(ObjectError::Kind(kind))?;
                if (rule.decodable)(bytes) { Ok(()) } else { Err(ObjectError::Decode(id)) }
            },
        )
    }

    fn list_conflicts<S: FileStore>(store: &S) -> Vec<(u32, u32)> {
        store
            .range(0, u32::MAX)
            .filter_map(|(id, bytes)| Some((id, (Self::find_rule(bytes)?.subject)(store, id)?)))
            .collect()
    }

    fn list_settled<S: FileStore>(store: &S) -> Vec<u32> {
        store
            .range(0, u32::MAX)
            .filter(|&(id, bytes)| {
                Self::find_rule(bytes).is_some_and(|rule| (rule.settled)(store, id))
            })
            .map(|(id, _)| id)
            .collect()
    }

    fn find_name(store: &impl FileStore, id: u32) -> Option<String> {
        (Self::find_rule(store.get(id)?)?.name)(store, id)
    }

    fn list_choices(store: &impl FileStore, id: u32, language: Lang) -> Vec<Choice> {
        let rule = store.get(id).and_then(Self::find_rule);
        rule.map(|rule| (rule.choices)(store, id, language)).unwrap_or_default()
    }

    fn resolve(store: &mut impl FileStore, id: u32, chosen: &[usize], now_in_ms: u64) {
        if let Some(rule) = store.get(id).and_then(Self::find_rule) {
            (rule.resolve)(store, id, chosen, now_in_ms);
        }
    }

    fn merge<S: FileStore>(
        ancestor: Option<&[u8]>,
        local: Option<&[u8]>,
        remote: Option<&[u8]>,
        now_in_ms: u64,
    ) -> Result<Merged, ObjectError> {
        let Some(bytes) = local.or(remote) else {
            return Ok(Merged { record: None, conflict: None });
        };
        let &kind = bytes.first().ok_or(ObjectError::Merge)?;
        let rule = Self::find_rule::<S>(bytes).ok_or(ObjectError::Kind(kind))?;
        (rule.merge)(ancestor, local, remote, now_in_ms)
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

/// ```
/// # use app::host::{Attribute, Command, dom::{Id, Tag}};
/// # use app::object::List;
/// let list = List::new(|n| Id::new(&[(Tag::Ul, 0), (Tag::Li, n)]), 3);
/// assert_eq!(list.to_dom(2), Id::new(&[(Tag::Ul, 0), (Tag::Li, 2)]));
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
    to_dom:  fn(u16) -> Id,
    maximum: u16,
}

impl List {
    pub const fn new(to_dom: fn(u16) -> Id, maximum: u16) -> Self {
        Self { to_dom, maximum }
    }

    pub fn to_dom(&self, n: u16) -> Id {
        (self.to_dom)(n)
    }

    pub fn show(&self, count: u16) -> Vec<Command> {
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ToastPart {
    Slot(u16),
    Text(u16),
}

pub struct Toast {
    last: u2,
}

impl Zero for Toast {
    const ZERO: Self = Self { last: u2::new(0) };
}

impl Toast {
    pub const SLOTS: u16 = 2;

    pub fn to_dom(part: ToastPart) -> Id {
        match part {
            ToastPart::Slot(n) => Id::new(&[(Tag::Toast, 0), (Tag::Button, n)]),
            ToastPart::Text(n) => Id::new(&[(Tag::Toast, 0), (Tag::Button, n), (Tag::P, 0)]),
        }
    }

    pub fn from_dom(id: &Id) -> Option<ToastPart> {
        let path: Vec<(Tag, u16)> = id.0.iter().map(|s| (s.tag, s.n)).collect();
        let part = match path.as_slice() {
            [(Tag::Toast, 0), (Tag::Button, n @ 1..)] => ToastPart::Slot(*n),
            [(Tag::Toast, 0), (Tag::Button, n @ 1..), (Tag::P, 0)] => ToastPart::Text(*n),
            _ => return None,
        };
        let (ToastPart::Slot(n) | ToastPart::Text(n)) = part;
        (1..=Self::SLOTS).contains(&n).then_some(part)
    }

    pub fn show(&mut self, message: impl Into<String>) -> Vec<Command> {
        let slot = u16::from(self.last.value()) % Self::SLOTS + 1;
        self.last = u2::new(slot as u8);
        vec![
            Command::SetText { id: Self::to_dom(ToastPart::Text(slot)), value: message.into() },
            Command::JsFn { id: Self::to_dom(ToastPart::Slot(slot)), name: FnName::ShowToast },
        ]
    }

    pub fn hide(slot: u16) -> Command {
        Command::JsFn { id: Self::to_dom(ToastPart::Slot(slot)), name: FnName::HideToast }
    }
}

#[cfg(test)]
impl Toast {
    pub fn parts() -> impl Iterator<Item = ToastPart> {
        (1..=Self::SLOTS).flat_map(|n| [ToastPart::Slot(n), ToastPart::Text(n)])
    }
}

pub struct Preservation {
    id:          Id,
    persistence: Persistence,
}

impl Preservation {
    pub const fn new(id: Id, persistence: Persistence) -> Self {
        Self { id, persistence }
    }

    pub fn persistence(&self) -> Persistence {
        self.persistence
    }

    pub fn saved(&self) -> bool {
        self.persistence.saved()
    }

    pub fn mark(&mut self, persistence: Persistence) -> Vec<Command> {
        self.persistence = persistence;
        self.draw()
    }

    pub fn draw(&self) -> Vec<Command> {
        vec![
            if self.persistence == Persistence::Synced {
                Command::SetAttribute {
                    id:        self.id.clone(),
                    attribute: Attribute::Checked,
                    value:     String::new(),
                }
            } else {
                Command::RemoveAttribute {
                    id:        self.id.clone(),
                    attribute: Attribute::Checked,
                }
            },
            if self.saved() {
                Command::SetAttribute {
                    id:        self.id.clone(),
                    attribute: Attribute::Disabled,
                    value:     String::new(),
                }
            } else {
                Command::RemoveAttribute {
                    id:        self.id.clone(),
                    attribute: Attribute::Disabled,
                }
            },
        ]
    }
}

/// ```
/// # use app::{ColorScheme, host::dom::{Id, Tag}};
/// # use app::object::Appearance;
/// assert_eq!(Appearance::<3, 2>::to_button(), Id::new(&[(Tag::Header, 0), (Tag::Button, 3)]));
/// assert_eq!(
///     Appearance::<3, 2>::to_dom(ColorScheme::LightLessContrast),
///     Id::new(&[(Tag::Header, 0), (Tag::Div, 2), (Tag::Label, 2), (Tag::Input, 0)])
/// );
/// let id = Appearance::<3, 2>::to_dom(ColorScheme::Dark);
/// assert_eq!(Appearance::<3, 2>::from_dom(&id), Some(ColorScheme::Dark));
/// assert_eq!(Appearance::<2, 2>::from_dom(&id), Some(ColorScheme::Dark));
/// assert_eq!(Appearance::<3, 3>::from_dom(&id), None);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Appearance<const BUTTON_NUMBER: u16, const DIV_NUMBER: u16>;

impl<const BUTTON_NUMBER: u16, const DIV_NUMBER: u16> Appearance<BUTTON_NUMBER, DIV_NUMBER> {
    const HUE: u16 = 1;

    pub fn to_button() -> Id {
        Id::new(&[(Tag::Header, 0), (Tag::Button, BUTTON_NUMBER)])
    }

    pub fn to_dom(color_scheme: ColorScheme) -> Id {
        Id::new(&[
            (Tag::Header, 0),
            (Tag::Div, DIV_NUMBER),
            (Tag::Label, Self::HUE + color_scheme.number()),
            (Tag::Input, 0),
        ])
    }

    pub fn from_dom(id: &Id) -> Option<ColorScheme> {
        ColorScheme::list().iter().copied().find(|&color_scheme| Self::to_dom(color_scheme) == *id)
    }

    pub fn draw(color_scheme: ColorScheme) -> Vec<Command> {
        vec![
            Command::SetAttribute {
                id:        Self::to_dom(color_scheme),
                attribute: Attribute::Checked,
                value:     String::new(),
            },
            Command::SetAttribute {
                id:        Id::new(&[(Tag::Html, 0)]),
                attribute: Attribute::DataColorScheme,
                value:     String::from(color_scheme.name()),
            },
        ]
    }
}

/// ```
/// # use app::{En, host::{Attribute, Command, dom::{Id, Tag}}};
/// # use app::object::Language;
/// assert_eq!(Language::<4, 3>::to_button(), Id::new(&[(Tag::Header, 0), (Tag::Button, 4)]));
/// let id = Language::<4, 3>::to_dom(app::Language::Ja);
/// assert_eq!(id, Id::new(&[(Tag::Header, 0), (Tag::Div, 3), (Tag::Button, 2)]));
/// assert_eq!(Language::<4, 3>::from_dom(&id), Some(app::Language::Ja));
/// assert_eq!(Language::<4, 2>::from_dom(&id), None);
/// assert_eq!(
///     Language::<4, 3>::draw(app::Language::En(En::Gb)),
///     Command::SetAttribute {
///         id:        Id::new(&[(Tag::Html, 0)]),
///         attribute: Attribute::Lang,
///         value:     "en-GB".into(),
///     }
/// );
/// assert_eq!(Language::<4, 3>::draw_options().len(), 2 * app::Language::list().len());
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Language<const BUTTON_NUMBER: u16, const DIV_NUMBER: u16>;

impl<const BUTTON_NUMBER: u16, const DIV_NUMBER: u16> Language<BUTTON_NUMBER, DIV_NUMBER> {
    pub fn to_button() -> Id {
        Id::new(&[(Tag::Header, 0), (Tag::Button, BUTTON_NUMBER)])
    }

    pub fn to_dom(language: Lang) -> Id {
        Id::new(&[(Tag::Header, 0), (Tag::Div, DIV_NUMBER), (Tag::Button, language.number())])
    }

    pub fn from_dom(id: &Id) -> Option<Lang> {
        Lang::list().iter().copied().find(|&language| Self::to_dom(language) == *id)
    }

    pub fn draw(language: Lang) -> Command {
        let (tag, _) = language.display();
        Command::SetAttribute {
            id:        Id::new(&[(Tag::Html, 0)]),
            attribute: Attribute::Lang,
            value:     tag.into(),
        }
    }

    pub fn draw_options() -> Vec<Command> {
        Lang::list()
            .iter()
            .flat_map(|&language| {
                let (tag, label) = language.display();
                let id = Self::to_dom(language);
                [
                    Command::SetAttribute {
                        id:        id.clone(),
                        attribute: Attribute::Lang,
                        value:     tag.into(),
                    },
                    Command::SetText { id, value: label.into() },
                ]
            })
            .collect()
    }
}

pub trait Content {
    fn title(&self, language: Lang) -> &'static str;
    fn display(&self, language: Lang) -> &'static str;
    fn reveal(&self, language: Lang) -> Vec<Command>;
    fn conceal() -> Vec<Command>;
}

impl Content for Infallible {
    fn title(&self, _: Lang) -> &'static str {
        match *self {}
    }

    fn display(&self, _: Lang) -> &'static str {
        match *self {}
    }

    fn reveal(&self, _: Lang) -> Vec<Command> {
        match *self {}
    }

    fn conceal() -> Vec<Command> {
        vec![]
    }
}

/// ```
/// # use app::{Language, host::{Command, dom::{Id, Tag}}};
/// # use app::object::{self, Content};
/// struct Entry;
/// impl Content for Entry {
///     fn title(&self, _: Language) -> &'static str { "" }
///     fn display(&self, _: Language) -> &'static str { "Save" }
///     fn reveal(&self, _: Language) -> Vec<Command> { vec![] }
///     fn conceal() -> Vec<Command> { vec![] }
/// }
/// type Dialog = object::Dialog<Entry>;
/// let dialog = Dialog::Authentication;
/// assert_eq!(Dialog::to_dom(), Id::new(&[(Tag::Dialog, 0)]));
/// assert_eq!(Dialog::to_heading(), Id::new(&[(Tag::Dialog, 0), (Tag::Header, 0), (Tag::H3, 0)]));
/// assert_eq!(Dialog::to_message(), Id::new(&[(Tag::Dialog, 0), (Tag::Output, 0)]));
/// assert_eq!(dialog.display(Language::Ja), "ログイン");
/// let shown = dialog.show(Language::Ja);
/// assert_eq!(shown.last(), Some(&Command::ShowModal { id: Dialog::to_dom() }));
/// assert!(shown.contains(&Command::SetText {
///     id:    Id::new(&[(Tag::Dialog, 0), (Tag::Button, 1)]),
///     value: "ログイン".into(),
/// }));
/// assert!(shown.contains(&Command::SetText {
///     id:    Id::new(&[(Tag::Dialog, 0), (Tag::Button, 2)]),
///     value: "キャンセル".into(),
/// }));
/// assert_eq!(Dialog::Entry(Entry).hide(), [Command::Close { id: Dialog::to_dom() }]);
/// assert_eq!(dialog.hide()[1..], dialog.reset());
/// ```
#[derive(Clone, Debug, PartialEq)]
pub enum Dialog<E> {
    Authentication,
    Entry(E),
    Conflict { id: u32, name: String, choices: Vec<Choice> },
    Stranger,
}

impl<E: Content> Dialog<E> {
    pub fn to_dom() -> Id {
        Id::new(&[(Tag::Dialog, 0)])
    }

    pub fn to_form() -> Id {
        Id::new(&[(Tag::Form, 0)])
    }

    pub fn to_heading() -> Id {
        Id::new(&[(Tag::Dialog, 0), (Tag::Header, 0), (Tag::H3, 0)])
    }

    pub fn to_message() -> Id {
        Id::new(&[(Tag::Dialog, 0), (Tag::Output, 0)])
    }

    pub fn display(&self, language: Lang) -> &'static str {
        match (self, language) {
            (Self::Authentication, Lang::En(_)) => "Login",
            (Self::Authentication, Lang::Ja) => "ログイン",
            (Self::Entry(entry), _) => entry.display(language),
            (Self::Conflict { .. }, Lang::En(_)) => "Apply",
            (Self::Conflict { .. }, Lang::Ja) => "決定",
            (Self::Stranger, Lang::En(_)) => "Move",
            (Self::Stranger, Lang::Ja) => "移す",
        }
    }

    fn display_cancel(&self, language: Lang) -> &'static str {
        match (self, language) {
            (Self::Stranger, Lang::En(_)) => "Log out",
            (Self::Stranger, Lang::Ja) => "ログアウト",
            _ => Cancel::display(language),
        }
    }

    fn explain(&self, language: Lang) -> [&str; 2] {
        match self {
            Self::Authentication => ["", ""],
            Self::Entry(entry) => [entry.title(language), ""],
            Self::Conflict { name, .. } => [name, conflict::explain(language)],
            Self::Stranger => explain_stranger(language),
        }
    }

    pub fn draw(&self, language: Lang) -> Vec<Command> {
        let mut commands: Vec<Command> = [Self::to_heading(), Self::to_message()]
            .into_iter()
            .zip(self.explain(language))
            .map(|(id, text)| Command::SetText { id, value: String::from(text) })
            .collect();
        commands.extend(if let Self::Authentication = self {
            Authentication::reveal()
        } else {
            Authentication::conceal()
        });
        commands.extend(Choice::conceal());
        commands.extend(match self {
            Self::Entry(entry) => entry.reveal(language),
            Self::Authentication | Self::Conflict { .. } | Self::Stranger => E::conceal(),
        });
        if let Self::Conflict { choices, .. } = self {
            commands.extend(Choice::reveal(choices, language));
        }
        commands.push(Command::SetText {
            id:    Submit::to_dom(),
            value: String::from(self.display(language)),
        });
        commands.push(Command::SetText {
            id:    Cancel::to_dom(),
            value: String::from(self.display_cancel(language)),
        });
        commands
    }

    pub fn show(&self, language: Lang) -> Vec<Command> {
        let mut commands = self.draw(language);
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
            Self::Authentication => Authentication::reset(),
            Self::Entry(_) | Self::Conflict { .. } | Self::Stranger => vec![],
        }
    }
}

/// ```
/// # use app::{Language, object::explain_stranger};
/// assert_eq!(explain_stranger(Language::Ja)[0], "別のアカウントのデータです");
/// ```
pub fn explain_stranger(language: Lang) -> [&'static str; 2] {
    match language {
        Lang::En(_) => [
            "This data belongs to another account",
            "Moving sends everything on this device to the account you are logged in to",
        ],
        Lang::Ja => [
            "別のアカウントのデータです",
            "移すと、この端末のデータをすべて、ログイン中のアカウントに送ります",
        ],
    }
}

crate::enumerate! {
    pub Authentication(u8) {
        Other,
        Email,
        Password,
        Create,
    }
}

/// ```
/// # use app::{Language, host::dom::{Id, Tag}};
/// # use app::object::Authentication;
/// assert_eq!(
///     Authentication::Email.to_dom(),
///     Id::new(&[(Tag::Dialog, 0), (Tag::Label, 1)])
/// );
/// assert_eq!(
///     Authentication::Create.to_name(),
///     Id::new(&[(Tag::Dialog, 0), (Tag::Label, 3), (Tag::Span, 0)])
/// );
/// assert_eq!(
///     Authentication::Password.to_input(),
///     Id::new(&[(Tag::Dialog, 0), (Tag::Label, 2), (Tag::Input, 1)])
/// );
/// assert_eq!(
///     Authentication::Email.to_input(),
///     Id::new(&[(Tag::Dialog, 0), (Tag::Label, 1), (Tag::Input, 0)])
/// );
/// assert_eq!(Authentication::Other.to_dom(), Id::new(&[(Tag::Dialog, 0), (Tag::Label, 0)]));
/// ```
impl Authentication {
    const ENTRY: u16 = 1;

    pub fn list() -> &'static [Self] {
        &Self::LIST[1..]
    }

    /// ```
    /// # use app::object::Authentication;
    /// assert_eq!(Authentication::Email.number(), 1);
    /// assert_eq!(Authentication::Password.number(), 2);
    /// assert_eq!(Authentication::Create.number(), 3);
    /// ```
    pub fn number(self) -> u16 {
        u16::from(u8::from(self))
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
    /// # use app::{Language, object::Authentication};
    /// assert_eq!(Authentication::Email.display(Language::Ja), "メールアドレス");
    /// assert_eq!(Authentication::Password.display(Language::Ja), "パスワード");
    /// assert_eq!(Authentication::Create.display(Language::Ja), "作成");
    /// ```
    pub fn display(self, language: Lang) -> &'static str {
        match (self, language) {
            (Self::Other, _) => "",
            (Self::Email, Lang::En(_)) => "Email",
            (Self::Email, Lang::Ja) => "メールアドレス",
            (Self::Password, Lang::En(_)) => "Password",
            (Self::Password, Lang::Ja) => "パスワード",
            (Self::Create, Lang::En(_)) => "Create",
            (Self::Create, Lang::Ja) => "作成",
        }
    }

    pub fn to_dom(self) -> Id {
        Id::new(&[(Tag::Dialog, 0), (Tag::Label, self.number())])
    }

    pub fn to_name(self) -> Id {
        let mut id = self.to_dom();
        id.0.push(Segment { tag: Tag::Span, n: 0 });
        id
    }

    pub fn to_input(self) -> Id {
        let mut id = self.to_dom();
        id.0.push(Segment {
            tag: Tag::Input,
            n:   if self == Self::Password { Self::ENTRY } else { 0 },
        });
        id
    }

    fn reveal() -> Vec<Command> {
        Self::draw(false)
    }

    fn conceal() -> Vec<Command> {
        Self::draw(true)
    }

    fn draw(concealed: bool) -> Vec<Command> {
        Self::list()
            .iter()
            .flat_map(|&authentication| {
                let (dom, input) = (authentication.to_dom(), authentication.to_input());
                if concealed {
                    [
                        Command::SetAttribute {
                            id:        dom,
                            attribute: Attribute::Hidden,
                            value:     String::new(),
                        },
                        Command::SetAttribute {
                            id:        input,
                            attribute: Attribute::Disabled,
                            value:     String::new(),
                        },
                    ]
                } else {
                    [
                        Command::RemoveAttribute { id: dom, attribute: Attribute::Hidden },
                        Command::RemoveAttribute {
                            id:        input,
                            attribute: Attribute::Disabled,
                        },
                    ]
                }
            })
            .collect()
    }

    fn reset() -> Vec<Command> {
        vec![
            Command::SetValue { id: Self::Password.to_input(), value: String::new() },
            Command::RemoveAttribute {
                id:        Self::Create.to_input(),
                attribute: Attribute::Checked,
            },
        ]
    }
}

/// ```
/// # use app::host::dom::{Id, Tag};
/// # use app::object::Submit;
/// assert_eq!(Submit::to_dom(), Id::new(&[(Tag::Dialog, 0), (Tag::Button, 1)]));
/// assert_eq!(Submit::from_dom(&Submit::to_dom()), Some(Submit));
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Submit;

impl Submit {
    pub fn to_dom() -> Id {
        Id::new(&[(Tag::Dialog, 0), (Tag::Button, 1)])
    }

    pub fn from_dom(id: &Id) -> Option<Self> {
        (*id == Self::to_dom()).then_some(Self)
    }
}

/// ```
/// # use app::{Language, host::dom::{Id, Tag}};
/// # use app::object::Cancel;
/// assert_eq!(Cancel::to_dom(), Id::new(&[(Tag::Dialog, 0), (Tag::Button, 2)]));
/// assert_eq!(Cancel::display(Language::Ja), "キャンセル");
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cancel;

impl Cancel {
    pub fn to_dom() -> Id {
        Id::new(&[(Tag::Dialog, 0), (Tag::Button, 2)])
    }

    pub fn display(language: Lang) -> &'static str {
        match language {
            Lang::En(_) => "Cancel",
            Lang::Ja => "キャンセル",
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
        let first = |authentication: Authentication| {
            pairs
                .iter()
                .find(|(key, _)| key == authentication.name())
                .map(|(_, value)| value.clone())
        };
        Self {
            email:    first(Authentication::Email).unwrap_or_default(),
            password: first(Authentication::Password).unwrap_or_default(),
            create:   first(Authentication::Create).is_some(),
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
        for n in [0, Toast::SLOTS + 1, u16::MAX - 1] {
            assert_eq!(Toast::from_dom(&Toast::to_dom(ToastPart::Slot(n))), None, "{n}");
            assert_eq!(Toast::from_dom(&Toast::to_dom(ToastPart::Text(n))), None, "{n}");
        }
        let mut deeper = Toast::to_dom(ToastPart::Text(1));
        deeper.0.push(Segment { tag: Tag::Span, n: 0 });
        assert_eq!(Toast::from_dom(&deeper), None);
        assert_eq!(Toast::from_dom(&Id::new(&[(Tag::Toast, 0)])), None);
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
    fn every_mark_checks_the_box_once_synced_and_disables_it_once_saved() {
        for &from in Persistence::LIST {
            for &to in Persistence::LIST {
                let id = Id::new(&[(Tag::Header, 0), (Tag::Input, 2)]);
                let mut preservation = Preservation::new(id.clone(), from);
                let commands = preservation.mark(to);
                let expected = vec![
                    if to == Persistence::Synced {
                        Command::SetAttribute {
                            id:        id.clone(),
                            attribute: Attribute::Checked,
                            value:     String::new(),
                        }
                    } else {
                        Command::RemoveAttribute {
                            id:        id.clone(),
                            attribute: Attribute::Checked,
                        }
                    },
                    if to.saved() {
                        Command::SetAttribute {
                            id,
                            attribute: Attribute::Disabled,
                            value: String::new(),
                        }
                    } else {
                        Command::RemoveAttribute { id, attribute: Attribute::Disabled }
                    },
                ];
                assert_eq!(commands, expected, "{from:?} -> {to:?}");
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
    use crate::{En, host::states};

    struct Entry;

    impl Content for Entry {
        fn title(&self, _: Lang) -> &'static str {
            "title"
        }

        fn display(&self, _: Lang) -> &'static str {
            "Save"
        }

        fn reveal(&self, _: Lang) -> Vec<Command> {
            vec![Command::RemoveAttribute { id: part(), attribute: Attribute::Hidden }]
        }

        fn conceal() -> Vec<Command> {
            vec![Command::SetAttribute {
                id:        part(),
                attribute: Attribute::Hidden,
                value:     String::new(),
            }]
        }
    }

    fn part() -> Id {
        Id::new(&[(Tag::Dialog, 0), (Tag::Div, 0)])
    }

    type Subject = Dialog<Entry>;

    #[test]
    fn showing_one_content_conceals_the_others() {
        for language in [Lang::Ja, Lang::En(En::Gb)] {
            let choice = Choice { name: String::from("a"), values: ["b", "c"].map(String::from) };
            let cases = [
                (Subject::Authentication, ["", ""], "Cancel"),
                (Subject::Entry(Entry), ["title", ""], "Cancel"),
                (
                    Subject::Conflict {
                        id:      1,
                        name:    String::from("a"),
                        choices: vec![choice],
                    },
                    ["a", conflict::explain(language)],
                    "Cancel",
                ),
                (Subject::Stranger, explain_stranger(language), "Log out"),
            ];
            for (dialog, texts, cancel) in cases {
                let authenticating = matches!(dialog, Subject::Authentication);
                let commands = dialog.show(language);
                assert_eq!(
                    states(&commands, &part(), Attribute::Hidden).last().copied(),
                    Some(!matches!(dialog, Subject::Entry(_)))
                );
                assert_eq!(
                    states(&commands, &Choice::to_dom(1), Attribute::Hidden).last().copied(),
                    Some(!matches!(dialog, Subject::Conflict { .. }))
                );
                for &authentication in Authentication::list() {
                    let label = authentication.to_dom();
                    let input = authentication.to_input();
                    assert_eq!(
                        states(&commands, &label, Attribute::Hidden).last().copied(),
                        Some(!authenticating)
                    );
                    assert_eq!(
                        states(&commands, &input, Attribute::Disabled).last().copied(),
                        Some(!authenticating)
                    );
                }
                for (id, text) in [Subject::to_heading(), Subject::to_message()].iter().zip(texts) {
                    assert!(commands.contains(&Command::SetText {
                        id:    id.clone(),
                        value: String::from(text),
                    }));
                }
                assert!(commands.contains(&Command::SetText {
                    id:    Submit::to_dom(),
                    value: String::from(dialog.display(language)),
                }));
                assert!(commands.contains(&Command::SetText {
                    id:    Cancel::to_dom(),
                    value: String::from(match language {
                        Lang::En(_) => cancel,
                        Lang::Ja if cancel == "Cancel" => "キャンセル",
                        Lang::Ja => "ログアウト",
                    }),
                }));
                assert_eq!(commands.last(), Some(&Command::ShowModal { id: Subject::to_dom() }));
            }
        }
    }

    #[test]
    fn hiding_authentication_closes_first_and_forgets_the_password_and_the_creation() {
        assert_eq!(
            Subject::Authentication.hide(),
            [
                Command::Close { id: Subject::to_dom() },
                Command::SetValue {
                    id:    Id::new(&[(Tag::Dialog, 0), (Tag::Label, 2), (Tag::Input, 1)]),
                    value: String::new(),
                },
                Command::RemoveAttribute {
                    id:        Id::new(&[(Tag::Dialog, 0), (Tag::Label, 3), (Tag::Input, 0)]),
                    attribute: Attribute::Checked,
                },
            ]
        );
    }

    #[test]
    fn every_shared_part_exists_in_each_html_with_its_form_name_and_role() {
        let opening = |html: &str, id: &Id| {
            let name =
                id.0.iter()
                    .map(|segment| {
                        let tag = format!("{:?}", segment.tag).to_lowercase();
                        if segment.n == 0 { tag } else { format!("{tag}-{}", segment.n) }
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
            for (id, attribute) in [
                (Subject::to_dom(), "id=\"dialog\""),
                (Subject::to_form(), "method=\"dialog\""),
                (Subject::to_heading(), "id=\"dialog_header_h3\""),
                (Subject::to_message(), "id=\"dialog_output\""),
                (Submit::to_dom(), "type=\"submit\""),
                (Cancel::to_dom(), "command=\"request-close\""),
            ] {
                let tag = opening(&html, &id);
                assert!(tag.contains(attribute), "{app}: {tag}");
            }
            for &authentication in Authentication::list() {
                opening(&html, &authentication.to_dom());
                opening(&html, &authentication.to_name());
                let input = opening(&html, &authentication.to_input());
                assert!(
                    input.contains(&format!("name=\"{}\"", authentication.name())),
                    "{app}: {input}"
                );
            }
        }
    }

    #[test]
    fn ids_of_other_numbers_belong_to_no_submit() {
        for n in 0..5 {
            let id = Id::new(&[(Tag::Dialog, 0), (Tag::Button, n)]);
            assert_eq!(Submit::from_dom(&id), (id == Submit::to_dom()).then_some(Submit));
        }
        assert_eq!(Submit::from_dom(&Subject::to_dom()), None);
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
