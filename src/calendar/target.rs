use alloc::{format, string::String, vec::Vec};
use core::{
    clone::Clone,
    cmp::PartialEq,
    fmt::Debug,
    marker::Copy,
    option::Option::{self, None, Some},
    primitive::u32,
};

use super::{
    Entry,
    grid::{AXES, Axis},
};
use crate::{
    ColorScheme, Language,
    host::{
        Attribute, Command,
        dom::{Id, Tag},
    },
    object::{self, Content, Field, Preservation, Toast, ToastPart, toggle},
};

crate::enumerate! {
    pub HeaderButton(u8) {
        Other,
        Reload,
    }
}

crate::enumerate! {
    pub HeaderInput(u8) {
        Other,
        Zoom,
        Preservation,
        Import,
    }
}

crate::enumerate! {
    pub HeaderDiv(u8) {
        Other,
        Step,
        Appearance,
        Language,
    }
}

crate::enumerate! {
    pub StepButton(u8) {
        Other,
        PreviousPage,
        Previous,
        Today,
        Next,
        NextPage,
    }
}

crate::enumerate! {
    pub SurfaceList(u8) {
        Other,
        Day,
        Location,
        Band,
        Card,
        Preview,
    }
}

crate::enumerate! {
    pub DialogLabel(u8) {
        Other,
        Email,
        Password,
        Create,
    }
}

crate::enumerate! {
    pub DialogButton(u8) {
        Other,
        Submit,
        Delete,
    }
}

crate::enumerate! {
    pub PasswordInput(u8) {
        Other,
        Entry,
        Reveal,
    }
}

crate::enumerate! {
    pub EditField(u8) {
        Other,
        Title,
        Category,
        Status,
        Date,
        SpatialCoverage,
        Start,
        End,
        Note,
    }
}

impl EditField {
    pub fn list() -> &'static [Self] {
        &Self::LIST[1..]
    }

    /// ```
    /// # use app::calendar::target::EditField;
    /// assert_eq!(EditField::Title.number(), 1);
    /// assert_eq!(EditField::Note.number(), 8);
    /// ```
    pub fn number(self) -> u32 {
        u32::from(u8::from(self))
    }

    /// ```
    /// # use app::calendar::target::{EditField, EditPart};
    /// assert_eq!(EditField::Date.parts(), [EditPart::Year, EditPart::Month, EditPart::Day]);
    /// assert_eq!(EditField::Start.parts(), [EditPart::Hour, EditPart::Minute]);
    /// assert!(EditField::Title.parts().is_empty());
    /// ```
    pub fn parts(self) -> &'static [EditPart] {
        match self {
            Self::Date => &[EditPart::Year, EditPart::Month, EditPart::Day],
            Self::Start | Self::End => &[EditPart::Hour, EditPart::Minute],
            _ => &[],
        }
    }

    pub fn separator(self) -> Option<char> {
        match self {
            Self::Date => Some('-'),
            Self::Start | Self::End => Some(':'),
            _ => None,
        }
    }

    pub fn controls(self) -> Vec<Target> {
        match self.parts() {
            [] => Vec::from([Target::EditField(self)]),
            parts => parts.iter().map(|&part| Target::EditPart(self, part)).collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditPart {
    Year,
    Month,
    Day,
    Hour,
    Minute,
}

impl EditPart {
    pub fn number(self) -> u32 {
        match self {
            Self::Year | Self::Hour => 1,
            Self::Month | Self::Minute => 2,
            Self::Day => 3,
        }
    }

    /// ```
    /// # use app::calendar::target::{EditField, EditPart};
    /// assert_eq!(EditPart::Month.name(EditField::Date), "4-2");
    /// ```
    pub fn name(self, field: EditField) -> String {
        format!("{}-{}", field.number(), self.number())
    }
}

pub type Dialog = object::Dialog<Entry, { DialogButton::Submit as u32 }>;

impl Content for Entry {
    fn display(&self, language: Language) -> &'static str {
        match language {
            Language::En(_) => "Save",
            Language::Ja => "保存",
        }
    }

    fn reveal(&self) -> Vec<Command> {
        let mut commands = Vec::from([toggle(Target::EditList.to_dom(), Attribute::Hidden, false)]);
        commands.extend(
            EditField::list()
                .iter()
                .flat_map(|&field| field.controls())
                .map(|target| toggle(target.to_dom(), Attribute::Disabled, false)),
        );
        commands.push(toggle(
            Target::Delete.to_dom(),
            Attribute::Hidden,
            matches!(self, Self::New(_)),
        ));
        commands.push(toggle(Target::Delete.to_dom(), Attribute::Disabled, false));
        commands
    }

    fn conceal() -> Vec<Command> {
        let mut commands = Vec::from([
            Command::SetText { id: Target::EditHeading.to_dom(), value: String::new() },
            Command::SetText { id: Target::EditMessage.to_dom(), value: String::new() },
            toggle(Target::EditList.to_dom(), Attribute::Hidden, true),
        ]);
        commands.extend(
            EditField::list()
                .iter()
                .flat_map(|&field| field.controls())
                .map(|target| toggle(target.to_dom(), Attribute::Disabled, true)),
        );
        commands.push(toggle(Target::Delete.to_dom(), Attribute::Hidden, true));
        commands.push(toggle(Target::Delete.to_dom(), Attribute::Disabled, true));
        commands
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CardPart {
    Status,
    Time,
    Title,
    Category,
    Note,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Html,
    Body,
    Title,
    Axis(Axis),
    AxisName(Axis),
    Step(StepButton),
    Zoom,
    Reload,
    Preservation,
    Import,
    LanguageOption(Language),
    AppearanceOption(ColorScheme),
    Unlock,
    UnlockName,
    TimeAxis,
    AxisLabel(u32, u32),
    Surface,
    DayList,
    BandList,
    Day(u32),
    DayTitle(u32),
    Location(u32),
    LocationName(u32),
    Band(u32),
    BandLabel(u32),
    Card(u32),
    CardPart(u32, CardPart),
    Preview,
    Modal,
    Credential(Field),
    CredentialName(Field),
    CredentialInput(Field),
    Form,
    EditList,
    EditHeading,
    EditField(EditField),
    EditPart(EditField, EditPart),
    CategoryOption(u32),
    StatusOption(u32),
    SpatialCoverageOption(u32),
    EditMessage,
    Submit,
    Delete,
    Toast(ToastPart),
}

impl Target {
    pub fn display(self, language: Language) -> Option<&'static str> {
        match (self, language) {
            (Self::Step(StepButton::Today), Language::En(_)) => Some("Today"),
            (Self::Step(StepButton::Today), Language::Ja) => Some("本日"),
            (Self::UnlockName, Language::En(_)) => Some("Login"),
            (Self::UnlockName, Language::Ja) => Some("ログイン"),
            (Self::CredentialName(field), _) => Some(field.display(language)),
            _ => None,
        }
    }

    pub fn to_dom(self) -> Id {
        let header = || Vec::from([(Tag::Header, None)]);
        let surface = || Vec::from([(Tag::Main, None), (Tag::Section, None)]);
        let dialog = || Vec::from([(Tag::Dialog, None)]);
        let list = |list: SurfaceList, item| {
            let mut path = surface();
            path.extend([(Tag::Ol, Some(list as u32)), (Tag::Li, item)]);
            path
        };
        let join = |mut path: Vec<(Tag, Option<u32>)>, tail: &[(Tag, Option<u32>)]| {
            path.extend_from_slice(tail);
            Id::new(&path)
        };
        let axis_tail = |axis: Axis, tag: Tag| {
            let n = AXES.iter().position(|a| *a == axis).map_or(0, |i| i as u32 + 1);
            join(header(), &[(Tag::Fieldset, None), (Tag::Label, Some(n)), (tag, None)])
        };
        let option = |field: EditField| {
            let mut path = dialog();
            path.extend([(Tag::Dl, None), (Tag::Dd, Some(field.number())), (Tag::Select, None)]);
            path
        };
        match self {
            Self::Html => Id::new(&[(Tag::Html, None)]),
            Self::Body => Id::new(&[(Tag::Body, None)]),
            Self::Title => Id::new(&[(Tag::Header, None), (Tag::Span, None), (Tag::Strong, None)]),
            Self::Axis(axis) => axis_tail(axis, Tag::Input),
            Self::AxisName(axis) => axis_tail(axis, Tag::Span),
            Self::Step(button) => join(
                header(),
                &[(Tag::Div, Some(HeaderDiv::Step as u32)), (Tag::Button, Some(button as u32))],
            ),
            Self::Zoom => join(header(), &[(Tag::Input, Some(HeaderInput::Zoom as u32))]),
            Self::Reload => join(header(), &[(Tag::Button, Some(HeaderButton::Reload as u32))]),
            Self::Preservation => Preservation::<{ HeaderInput::Preservation as u32 }>::to_dom(),
            Self::Import => join(header(), &[(Tag::Input, Some(HeaderInput::Import as u32))]),
            Self::LanguageOption(l) => join(
                header(),
                &[(Tag::Div, Some(HeaderDiv::Language as u32)), (Tag::Button, Some(l.number()))],
            ),
            Self::AppearanceOption(c) => join(
                header(),
                &[
                    (Tag::Div, Some(HeaderDiv::Appearance as u32)),
                    (Tag::Label, Some(c.number())),
                    (Tag::Input, None),
                ],
            ),
            Self::Unlock => join(header(), &[(Tag::Label, None), (Tag::Input, None)]),
            Self::UnlockName => join(header(), &[(Tag::Label, None), (Tag::Span, None)]),
            Self::TimeAxis => Id::new(&[(Tag::Main, None), (Tag::Ol, None)]),
            Self::AxisLabel(side, row) => Id::new(&[
                (Tag::Main, None),
                (Tag::Ol, None),
                (Tag::Li, Some(row)),
                (Tag::Span, Some(side)),
            ]),
            Self::Surface => Id::new(&surface()),
            Self::DayList => join(surface(), &[(Tag::Ol, Some(SurfaceList::Day as u32))]),
            Self::BandList => join(surface(), &[(Tag::Ol, Some(SurfaceList::Band as u32))]),
            Self::Day(n) => Id::new(&list(SurfaceList::Day, Some(n))),
            Self::DayTitle(n) => join(list(SurfaceList::Day, Some(n)), &[(Tag::H3, None)]),
            Self::Location(n) => Id::new(&list(SurfaceList::Location, Some(n))),
            Self::LocationName(n) => {
                join(list(SurfaceList::Location, Some(n)), &[(Tag::Strong, None)])
            }
            Self::Band(n) => Id::new(&list(SurfaceList::Band, Some(n))),
            Self::BandLabel(n) => join(list(SurfaceList::Band, Some(n)), &[(Tag::Span, None)]),
            Self::Card(n) => Id::new(&list(SurfaceList::Card, Some(n))),
            Self::CardPart(n, part) => join(
                list(SurfaceList::Card, Some(n)),
                match part {
                    CardPart::Status => &[(Tag::P, Some(1)), (Tag::Span, Some(1))],
                    CardPart::Time => &[(Tag::P, Some(1)), (Tag::Span, Some(2))],
                    CardPart::Title => &[(Tag::H3, None)],
                    CardPart::Category => &[(Tag::P, Some(2))],
                    CardPart::Note => &[(Tag::P, Some(3))],
                },
            ),
            Self::Preview => Id::new(&list(SurfaceList::Preview, None)),
            Self::Modal => Dialog::to_dom(),
            Self::Credential(field) => {
                join(dialog(), &[(Tag::Label, Some(to_label(field) as u32))])
            }
            Self::CredentialName(field) => {
                join(dialog(), &[(Tag::Label, Some(to_label(field) as u32)), (Tag::Span, None)])
            }
            Self::CredentialInput(field) => join(
                dialog(),
                &[(Tag::Label, Some(to_label(field) as u32)), (Tag::Input, to_input_number(field))],
            ),
            Self::Form => Id::new(&[(Tag::Form, None)]),
            Self::EditList => join(dialog(), &[(Tag::Dl, None)]),
            Self::EditHeading => join(dialog(), &[(Tag::Header, None), (Tag::H3, None)]),
            Self::EditField(field) => {
                let n = field.number();
                let tail = match field {
                    EditField::Category | EditField::Status | EditField::SpatialCoverage => {
                        Some(Tag::Select)
                    }
                    EditField::Note => Some(Tag::Textarea),
                    EditField::Date | EditField::Start | EditField::End => None,
                    _ => Some(Tag::Input),
                };
                let mut path = dialog();
                path.extend([(Tag::Dl, None), (Tag::Dd, Some(n))]);
                path.extend(tail.map(|tag| (tag, None)));
                Id::new(&path)
            }
            Self::EditPart(field, part) => join(
                dialog(),
                &[
                    (Tag::Dl, None),
                    (Tag::Dd, Some(field.number())),
                    (Tag::Input, Some(part.number())),
                ],
            ),
            Self::CategoryOption(n) => join(option(EditField::Category), &[(Tag::Option, Some(n))]),
            Self::StatusOption(n) => join(option(EditField::Status), &[(Tag::Option, Some(n))]),
            Self::SpatialCoverageOption(n) => {
                join(option(EditField::SpatialCoverage), &[(Tag::Option, Some(n))])
            }
            Self::EditMessage => join(dialog(), &[(Tag::Output, None)]),
            Self::Submit => object::Submit::<{ DialogButton::Submit as u32 }>::to_dom(),
            Self::Delete => join(dialog(), &[(Tag::Button, Some(DialogButton::Delete as u32))]),
            Self::Toast(part) => Toast::to_dom(part),
        }
    }

    pub fn from_dom(id: &Id) -> Option<Self> {
        let path: Vec<(&Tag, Option<u32>)> = id.0.iter().map(|s| (&s.tag, s.n)).collect();
        Some(match path.as_slice() {
            [(Tag::Html, None)] => Self::Html,
            [(Tag::Body, None)] => Self::Body,
            [(Tag::Header, None), (Tag::Span, None), (Tag::Strong, None)] => Self::Title,
            [
                (Tag::Header, None),
                (Tag::Fieldset, None),
                (Tag::Label, Some(n)),
                (Tag::Input, None),
            ] => Self::Axis(*AXES.get(n.checked_sub(1)? as usize)?),
            [
                (Tag::Header, None),
                (Tag::Fieldset, None),
                (Tag::Label, Some(n)),
                (Tag::Span, None),
            ] => Self::AxisName(*AXES.get(n.checked_sub(1)? as usize)?),
            [(Tag::Header, None), (Tag::Div, Some(n)), (Tag::Button, Some(k))] => {
                match HeaderDiv::from(u8::try_from(*n).unwrap()) {
                    HeaderDiv::Step => match StepButton::from(u8::try_from(*k).unwrap()) {
                        StepButton::Other => return None,
                        button => Self::Step(button),
                    },
                    HeaderDiv::Language => {
                        Self::LanguageOption(*Language::list().iter().find(|l| l.number() == *k)?)
                    }
                    _ => return None,
                }
            }
            [(Tag::Header, None), (Tag::Input, Some(n))] => {
                match HeaderInput::from(u8::try_from(*n).unwrap()) {
                    HeaderInput::Zoom => Self::Zoom,
                    HeaderInput::Preservation => Self::Preservation,
                    HeaderInput::Import => Self::Import,
                    HeaderInput::Other => return None,
                }
            }
            [(Tag::Header, None), (Tag::Label, None), (Tag::Input, None)] => Self::Unlock,
            [(Tag::Header, None), (Tag::Label, None), (Tag::Span, None)] => Self::UnlockName,
            [(Tag::Header, None), (Tag::Button, Some(n))] => {
                match HeaderButton::from(u8::try_from(*n).unwrap()) {
                    HeaderButton::Reload => Self::Reload,
                    HeaderButton::Other => return None,
                }
            }
            [(Tag::Main, None), (Tag::Ol, None)] => Self::TimeAxis,
            [(Tag::Main, None), (Tag::Ol, None), (Tag::Li, Some(row)), (Tag::Span, Some(side))] => {
                Self::AxisLabel(*side, *row)
            }
            [(Tag::Main, None), (Tag::Section, None)] => Self::Surface,
            [(Tag::Main, None), (Tag::Section, None), (Tag::Ol, Some(list)), rest @ ..] => {
                match (SurfaceList::from(u8::try_from(*list).unwrap()), rest) {
                    (SurfaceList::Day, []) => Self::DayList,
                    (SurfaceList::Band, []) => Self::BandList,
                    (SurfaceList::Day, [(Tag::Li, Some(n))]) => Self::Day(*n),
                    (SurfaceList::Day, [(Tag::Li, Some(n)), (Tag::H3, None)]) => Self::DayTitle(*n),
                    (SurfaceList::Location, [(Tag::Li, Some(n))]) => Self::Location(*n),
                    (SurfaceList::Location, [(Tag::Li, Some(n)), (Tag::Strong, None)]) => {
                        Self::LocationName(*n)
                    }
                    (SurfaceList::Band, [(Tag::Li, Some(n))]) => Self::Band(*n),
                    (SurfaceList::Band, [(Tag::Li, Some(n)), (Tag::Span, None)]) => {
                        Self::BandLabel(*n)
                    }
                    (SurfaceList::Card, [(Tag::Li, Some(n)), tail @ ..]) => match tail {
                        [(Tag::P, Some(1)), (Tag::Span, Some(1))] => {
                            Self::CardPart(*n, CardPart::Status)
                        }
                        [(Tag::P, Some(1)), (Tag::Span, Some(2))] => {
                            Self::CardPart(*n, CardPart::Time)
                        }
                        [(Tag::H3, None)] => Self::CardPart(*n, CardPart::Title),
                        [(Tag::P, Some(2))] => Self::CardPart(*n, CardPart::Category),
                        [(Tag::P, Some(3))] => Self::CardPart(*n, CardPart::Note),
                        _ => Self::Card(*n),
                    },
                    (SurfaceList::Preview, [(Tag::Li, None)]) => Self::Preview,
                    _ => Self::Surface,
                }
            }
            [(Tag::Main, None), (Tag::Section, None), ..] => Self::Surface,
            [(Tag::Form, None)] => Self::Form,
            [(Tag::Toast, None), ..] => Self::Toast(Toast::from_dom(id)?),
            [(Tag::Dialog, None), rest @ ..] => match rest {
                [] => Self::Modal,
                [(Tag::Label, Some(n)), tail @ ..] => {
                    let field = to_field(DialogLabel::from(u8::try_from(*n).unwrap()))?;
                    match tail {
                        [] => Self::Credential(field),
                        [(Tag::Span, None)] => Self::CredentialName(field),
                        [(Tag::Input, input)] if *input == to_input_number(field) => {
                            Self::CredentialInput(field)
                        }
                        _ => return None,
                    }
                }
                [(Tag::Dl, None)] => Self::EditList,
                [(Tag::Header, None), (Tag::H3, None)] => Self::EditHeading,
                [(Tag::Output, None)] => Self::EditMessage,
                [(Tag::Button, Some(n))] => match DialogButton::from(u8::try_from(*n).unwrap()) {
                    DialogButton::Submit => Self::Submit,
                    DialogButton::Delete => Self::Delete,
                    DialogButton::Other => return None,
                },
                [
                    (Tag::Dl, None),
                    (Tag::Dd, Some(n)),
                    (Tag::Select, None),
                    (Tag::Option, Some(k)),
                ] => match EditField::list().get(n.checked_sub(1)? as usize)? {
                    EditField::Category => Self::CategoryOption(*k),
                    EditField::Status => Self::StatusOption(*k),
                    EditField::SpatialCoverage => Self::SpatialCoverageOption(*k),
                    _ => return None,
                },
                [(Tag::Dl, None), (Tag::Dd, Some(n))] => {
                    let field = *EditField::list().get(n.checked_sub(1)? as usize)?;
                    (!field.parts().is_empty()).then_some(Self::EditField(field))?
                }
                [(Tag::Dl, None), (Tag::Dd, Some(n)), (Tag::Input, Some(k))] => {
                    let field = *EditField::list().get(n.checked_sub(1)? as usize)?;
                    let part = *field.parts().iter().find(|part| part.number() == *k)?;
                    Self::EditPart(field, part)
                }
                [(Tag::Dl, None), (Tag::Dd, Some(n)), (tag, None)] => {
                    let field = *EditField::list().get(n.checked_sub(1)? as usize)?;
                    let expected = Self::EditField(field).to_dom();
                    (expected.0.last()?.tag == **tag).then_some(Self::EditField(field))?
                }
                _ => return None,
            },
            [
                (Tag::Header, None),
                (Tag::Div, Some(list)),
                (Tag::Label, Some(n)),
                (Tag::Input, None),
            ] if HeaderDiv::from(u8::try_from(*list).unwrap()) == HeaderDiv::Appearance => {
                Self::AppearanceOption(*ColorScheme::list().iter().find(|c| c.number() == *n)?)
            }
            _ => return None,
        })
    }
}

fn to_input_number(field: Field) -> Option<u32> {
    (field == Field::Password).then_some(PasswordInput::Entry as u32)
}

fn to_label(field: Field) -> DialogLabel {
    match field {
        Field::Email => DialogLabel::Email,
        Field::Password => DialogLabel::Password,
        Field::Create => DialogLabel::Create,
        Field::Other => DialogLabel::Other,
    }
}

fn to_field(label: DialogLabel) -> Option<Field> {
    match label {
        DialogLabel::Email => Some(Field::Email),
        DialogLabel::Password => Some(Field::Password),
        DialogLabel::Create => Some(Field::Create),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use alloc::{format, string::String, vec::Vec};
    use std::fs;

    use super::*;
    use crate::En;

    fn every_target() -> Vec<Target> {
        let mut targets = Vec::from([
            Target::Html,
            Target::Body,
            Target::Title,
            Target::Zoom,
            Target::Reload,
            Target::Preservation,
            Target::Import,
            Target::Unlock,
            Target::UnlockName,
            Target::LanguageOption(Language::En(En::Gb)),
            Target::LanguageOption(Language::Ja),
            Target::Surface,
            Target::DayList,
            Target::BandList,
            Target::Preview,
            Target::Modal,
            Target::Form,
            Target::EditList,
            Target::EditHeading,
            Target::EditMessage,
            Target::Submit,
            Target::Delete,
        ]);
        targets.extend(ColorScheme::list().iter().map(|&c| Target::AppearanceOption(c)));
        targets.extend(AXES.map(Target::Axis));
        targets.extend(AXES.map(Target::AxisName));
        targets.extend(EditField::list().iter().copied().map(Target::EditField));
        targets.extend(EditField::list().iter().flat_map(|&field| {
            field.parts().iter().map(move |&part| Target::EditPart(field, part))
        }));
        targets.extend(Field::list().iter().flat_map(|&field| {
            [
                Target::Credential(field),
                Target::CredentialName(field),
                Target::CredentialInput(field),
            ]
        }));
        targets.extend((1..=4).flat_map(|n| {
            [Target::CategoryOption(n), Target::StatusOption(n), Target::SpatialCoverageOption(n)]
        }));
        targets.extend(StepButton::LIST[1..].iter().copied().map(Target::Step));
        targets.extend(Toast::parts().map(Target::Toast));
        targets.push(Target::TimeAxis);
        targets.extend((1..=35).flat_map(|n| [Target::Band(n), Target::BandLabel(n)]));
        for side in 1..=2 {
            targets.extend((2..=45).map(|row| Target::AxisLabel(side, row)));
        }
        for n in 1..=7 {
            targets.extend([Target::Day(n), Target::DayTitle(n), Target::Location(n)]);
            targets.push(Target::LocationName(n));
        }
        for n in 1..=3 {
            targets.push(Target::Card(n));
            targets.extend(
                [
                    CardPart::Status,
                    CardPart::Time,
                    CardPart::Title,
                    CardPart::Category,
                    CardPart::Note,
                ]
                .map(|part| Target::CardPart(n, part)),
            );
        }
        targets
    }

    fn html_id(id: &Id) -> String {
        let mut parts = Vec::new();
        for segment in &id.0 {
            let name = format!("{:?}", segment.tag).to_lowercase();
            parts.push(match segment.n {
                Some(n) => format!("{name}-{n}"),
                None => name,
            });
        }
        parts.join("_")
    }

    fn opening_tag<'a>(html: &'a str, id: &Id) -> &'a str {
        let at = html.find(&format!("id=\"{}\"", html_id(id))).unwrap();
        let start = html[..at].rfind('<').unwrap();
        let end = at + html[at..].find('>').unwrap();
        &html[start..end]
    }

    #[test]
    fn every_positioned_target_carries_its_html_attribute() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/calendar/index.html"
        ))
        .unwrap();
        for (target, attribute) in [
            (Target::Zoom, "type=\"range\""),
            (Target::Preservation, "data-facet=\"sync\""),
            (Target::Import, "type=\"file\""),
            (Target::Reload, "data-facet=\"reload\""),
            (Target::Step(StepButton::PreviousPage), "aria-label=\"previous page\""),
            (Target::Step(StepButton::Previous), "aria-label=\"previous\""),
            (Target::Step(StepButton::Next), "aria-label=\"next\""),
            (Target::Step(StepButton::NextPage), "aria-label=\"next page\""),
            (Target::Submit, "type=\"submit\""),
            (Target::Delete, "type=\"button\""),
            (Target::CredentialInput(Field::Email), "name=\"email\""),
            (Target::CredentialInput(Field::Password), "name=\"password\""),
            (Target::CredentialInput(Field::Create), "name=\"create\""),
        ] {
            let tag = opening_tag(&html, &target.to_dom());
            assert!(tag.contains(attribute), "{target:?}: {tag}");
        }
    }

    #[test]
    fn every_target_survives_the_dom_round_trip() {
        for target in every_target() {
            assert_eq!(Target::from_dom(&target.to_dom()), Some(target), "{target:?}");
        }
    }

    #[test]
    fn distinct_targets_have_distinct_dom_ids() {
        let targets = every_target();
        for (i, a) in targets.iter().enumerate() {
            for b in &targets[i + 1..] {
                assert_ne!(a.to_dom(), b.to_dom(), "{a:?} / {b:?}");
            }
        }
    }

    #[test]
    fn every_target_exists_in_the_html() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/calendar/index.html"
        ))
        .unwrap();
        let present = |id: &str| html.contains(&format!("id=\"{id}\""));
        for target in every_target() {
            let id = html_id(&target.to_dom());
            let pooled = matches!(target, Target::Card(_) | Target::CardPart(..) | Target::Preview);
            assert!(pooled || present(&id), "{target:?} -> {id}");
        }
    }

    #[test]
    fn descendants_of_a_card_resolve_to_the_card_and_other_surface_content_to_the_surface() {
        let inside_card = Id::new(&[
            (Tag::Main, None),
            (Tag::Section, None),
            (Tag::Ol, Some(4)),
            (Tag::Li, Some(2)),
            (Tag::P, Some(1)),
        ]);
        assert_eq!(Target::from_dom(&inside_card), Some(Target::Card(2)));
        let elsewhere = Id::new(&[(Tag::Main, None), (Tag::Section, None), (Tag::Ol, Some(9))]);
        assert_eq!(Target::from_dom(&elsewhere), Some(Target::Surface));
    }

    #[test]
    fn unknown_ids_resolve_to_nothing() {
        let unknown = [
            Id::new(&[(Tag::Footer, None)]),
            Id::new(&[(Tag::Header, None), (Tag::Div, Some(2)), (Tag::Button, Some(5))]),
            Id::new(&[(Tag::Header, None), (Tag::Button, Some(9))]),
            Id::new(&[(Tag::Header, None), (Tag::Div, Some(3)), (Tag::Button, Some(3))]),
            Id::new(&[(Tag::Dialog, None), (Tag::Form, Some(3))]),
        ];
        for id in unknown {
            assert_eq!(Target::from_dom(&id), None);
        }
    }
}
