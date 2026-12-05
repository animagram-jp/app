use alloc::{format, string::String, vec::Vec};
use core::{
    clone::Clone,
    cmp::PartialEq,
    fmt::Debug,
    marker::Copy,
    option::Option::{self, None, Some},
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
    object::{self, Content, Toast, ToastPart},
};

crate::enumerate! {
    pub Header(u8) {
        Other,
        Unlock,
        Axis,
        Step,
        Zoom,
        Reload,
        Preservation,
        Appearance,
        Language,
        Import,
    }
}

impl Header {
    pub const fn number(self) -> [u16; 2] {
        match self {
            Self::Other | Self::Axis => [0, 0],
            Self::Unlock | Self::Step | Self::Zoom | Self::Reload => [1, 0],
            Self::Preservation | Self::Import => [2, 0],
            Self::Appearance => [2, 2],
            Self::Language => [3, 3],
        }
    }
}

crate::enumerate! {
    pub Dialog(u8) {
        Other,
        Authentication,
        Heading,
        List,
        Message,
        Submit,
        Delete,
        Cancel,
    }
}

impl Dialog {
    pub const fn number(self) -> [u16; 1] {
        match self {
            Self::Other | Self::Heading | Self::List | Self::Message => [0],
            Self::Authentication | Self::Submit => [1],
            Self::Delete => [2],
            Self::Cancel => [3],
        }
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

impl StepButton {
    pub const fn number(self) -> u8 {
        self as u8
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

impl SurfaceList {
    pub const fn number(self) -> u8 {
        self as u8
    }
}

crate::enumerate! {
    pub Field(u8) {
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

impl Field {
    pub fn list() -> &'static [Self] {
        &Self::LIST[1..]
    }

    /// ```
    /// # use app::calendar::target::Field;
    /// assert_eq!(Field::Title.number(), 1);
    /// assert_eq!(Field::Note.number(), 8);
    /// ```
    pub fn number(self) -> u16 {
        u16::from(u8::from(self))
    }

    /// ```
    /// # use app::calendar::target::{Field, Part};
    /// assert_eq!(Field::Date.parts(), [Part::Year, Part::Month, Part::Day]);
    /// assert_eq!(Field::Start.parts(), [Part::Hour, Part::Minute]);
    /// assert!(Field::Title.parts().is_empty());
    /// ```
    pub fn parts(self) -> &'static [Part] {
        match self {
            Self::Date => &[Part::Year, Part::Month, Part::Day],
            Self::Start | Self::End => &[Part::Hour, Part::Minute],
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
            [] => Vec::from([Target::Field(self)]),
            parts => parts.iter().map(|&part| Target::Part(self, part)).collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Year,
    Month,
    Day,
    Hour,
    Minute,
}

impl Part {
    pub fn number(self) -> u16 {
        match self {
            Self::Year | Self::Hour => 1,
            Self::Month | Self::Minute => 2,
            Self::Day => 3,
        }
    }

    /// ```
    /// # use app::calendar::target::{Field, Part};
    /// assert_eq!(Part::Month.name(Field::Date), "4-2");
    /// ```
    pub fn name(self, field: Field) -> String {
        format!("{}-{}", field.number(), self.number())
    }
}

impl Content for Entry {
    fn display(&self, language: Language) -> &'static str {
        match language {
            Language::En(_) => "Save",
            Language::Ja => "保存",
        }
    }

    fn reveal(&self) -> Vec<Command> {
        let mut commands = Vec::from([Command::RemoveAttribute {
            id:        Target::List.to_dom(),
            attribute: Attribute::Hidden,
        }]);
        commands.extend(Field::list().iter().flat_map(|&field| field.controls()).map(|target| {
            Command::RemoveAttribute { id: target.to_dom(), attribute: Attribute::Disabled }
        }));
        commands.push(if matches!(self, Self::New(_)) {
            Command::SetAttribute {
                id:        Target::Delete.to_dom(),
                attribute: Attribute::Hidden,
                value:     String::new(),
            }
        } else {
            Command::RemoveAttribute {
                id:        Target::Delete.to_dom(),
                attribute: Attribute::Hidden,
            }
        });
        commands.push(Command::RemoveAttribute {
            id:        Target::Delete.to_dom(),
            attribute: Attribute::Disabled,
        });
        commands
    }

    fn conceal() -> Vec<Command> {
        let mut commands = Vec::from([
            Command::SetText { id: Target::Heading.to_dom(), value: String::new() },
            Command::SetText { id: Target::Message.to_dom(), value: String::new() },
            Command::SetAttribute {
                id:        Target::List.to_dom(),
                attribute: Attribute::Hidden,
                value:     String::new(),
            },
        ]);
        commands.extend(Field::list().iter().flat_map(|&field| field.controls()).map(|target| {
            Command::SetAttribute {
                id:        target.to_dom(),
                attribute: Attribute::Disabled,
                value:     String::new(),
            }
        }));
        commands.push(Command::SetAttribute {
            id:        Target::Delete.to_dom(),
            attribute: Attribute::Hidden,
            value:     String::new(),
        });
        commands.push(Command::SetAttribute {
            id:        Target::Delete.to_dom(),
            attribute: Attribute::Disabled,
            value:     String::new(),
        });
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
    Import,
    LanguageOption(Language),
    AppearanceOption(ColorScheme),
    Unlock,
    TimeAxis,
    AxisLabel(u16, u16),
    Surface,
    DayList,
    BandList,
    Day(u16),
    DayTitle(u16),
    Location(u16),
    LocationName(u16),
    Band(u16),
    BandLabel(u16),
    Card(u16),
    CardPart(u16, CardPart),
    Preview,
    Dialog,
    Form,
    List,
    Heading,
    Field(Field),
    Part(Field, Part),
    CategoryOption(u16),
    StatusOption(u16),
    SpatialCoverageOption(u16),
    Message,
    Submit,
    Delete,
    Toast(ToastPart),
}

impl Target {
    pub fn display(self, language: Language) -> Option<&'static str> {
        match (self, language) {
            (Self::Step(StepButton::Today), Language::En(_)) => Some("Today"),
            (Self::Step(StepButton::Today), Language::Ja) => Some("本日"),
            _ => None,
        }
    }

    pub fn to_dom(self) -> Id {
        let header = || Vec::from([(Tag::Header, 0)]);
        let surface = || Vec::from([(Tag::Main, 0), (Tag::Section, 0)]);
        let dialog = || Vec::from([(Tag::Dialog, 0)]);
        let list = |list: SurfaceList, item| {
            let mut path = surface();
            path.extend([(Tag::Ol, list.number().into()), (Tag::Li, item)]);
            path
        };
        let join = |mut path: Vec<(Tag, u16)>, tail: &[(Tag, u16)]| {
            path.extend_from_slice(tail);
            Id::new(&path)
        };
        let axis_tail = |axis: Axis, tag: Tag| {
            let n = AXES.iter().position(|a| *a == axis).map_or(0, |i| i as u16 + 1);
            join(header(), &[(Tag::Fieldset, Header::Axis.number()[0]), (Tag::Label, n), (tag, 0)])
        };
        let option = |field: Field| {
            let mut path = dialog();
            path.extend([
                (Tag::Dl, Dialog::List.number()[0]),
                (Tag::Dd, field.number()),
                (Tag::Select, 0),
            ]);
            path
        };
        match self {
            Self::Html => Id::new(&[(Tag::Html, 0)]),
            Self::Body => Id::new(&[(Tag::Body, 0)]),
            Self::Title => {
                join(header(), &[(Tag::Label, Header::Unlock.number()[0]), (Tag::Strong, 0)])
            }
            Self::Axis(axis) => axis_tail(axis, Tag::Input),
            Self::AxisName(axis) => axis_tail(axis, Tag::Span),
            Self::Step(button) => join(
                header(),
                &[(Tag::Div, Header::Step.number()[0]), (Tag::Button, button.number().into())],
            ),
            Self::Zoom => join(header(), &[(Tag::Input, Header::Zoom.number()[0])]),
            Self::Reload => join(header(), &[(Tag::Button, Header::Reload.number()[0])]),
            Self::Import => {
                join(header(), &[(Tag::Label, Header::Import.number()[0]), (Tag::Input, 0)])
            }
            Self::LanguageOption(l) => object::Language::<
                { Header::Language.number()[0] },
                { Header::Language.number()[1] },
            >::to_dom(l),
            Self::AppearanceOption(c) => object::Appearance::<
                { Header::Appearance.number()[0] },
                { Header::Appearance.number()[1] },
            >::to_dom(c),
            Self::Unlock => {
                join(header(), &[(Tag::Label, Header::Unlock.number()[0]), (Tag::Input, 0)])
            }
            Self::TimeAxis => Id::new(&[(Tag::Main, 0), (Tag::Ol, 0)]),
            Self::AxisLabel(side, row) => {
                Id::new(&[(Tag::Main, 0), (Tag::Ol, 0), (Tag::Li, row), (Tag::Span, side)])
            }
            Self::Surface => Id::new(&surface()),
            Self::DayList => join(surface(), &[(Tag::Ol, SurfaceList::Day.number().into())]),
            Self::BandList => join(surface(), &[(Tag::Ol, SurfaceList::Band.number().into())]),
            Self::Day(n) => Id::new(&list(SurfaceList::Day, n)),
            Self::DayTitle(n) => join(list(SurfaceList::Day, n), &[(Tag::H3, 0)]),
            Self::Location(n) => Id::new(&list(SurfaceList::Location, n)),
            Self::LocationName(n) => join(list(SurfaceList::Location, n), &[(Tag::Strong, 0)]),
            Self::Band(n) => Id::new(&list(SurfaceList::Band, n)),
            Self::BandLabel(n) => join(list(SurfaceList::Band, n), &[(Tag::Span, 0)]),
            Self::Card(n) => Id::new(&list(SurfaceList::Card, n)),
            Self::CardPart(n, part) => join(
                list(SurfaceList::Card, n),
                match part {
                    CardPart::Status => &[(Tag::P, 1), (Tag::Span, 1)],
                    CardPart::Time => &[(Tag::P, 1), (Tag::Span, 2)],
                    CardPart::Title => &[(Tag::H3, 0)],
                    CardPart::Category => &[(Tag::P, 2)],
                    CardPart::Note => &[(Tag::P, 3)],
                },
            ),
            Self::Preview => Id::new(&list(SurfaceList::Preview, 0)),
            Self::Dialog => Id::new(&[(Tag::Dialog, 0)]),
            Self::Form => Id::new(&[(Tag::Form, 0)]),
            Self::List => join(dialog(), &[(Tag::Dl, Dialog::List.number()[0])]),
            Self::Heading => {
                join(dialog(), &[(Tag::Header, Dialog::Heading.number()[0]), (Tag::H3, 0)])
            }
            Self::Field(field) => {
                let n = field.number();
                let tail = match field {
                    Field::Category | Field::Status | Field::SpatialCoverage => Some(Tag::Select),
                    Field::Note => Some(Tag::Textarea),
                    Field::Date | Field::Start | Field::End => None,
                    _ => Some(Tag::Input),
                };
                let mut path = dialog();
                path.extend([(Tag::Dl, Dialog::List.number()[0]), (Tag::Dd, n)]);
                path.extend(tail.map(|tag| (tag, 0)));
                Id::new(&path)
            }
            Self::Part(field, part) => join(
                dialog(),
                &[
                    (Tag::Dl, Dialog::List.number()[0]),
                    (Tag::Dd, field.number()),
                    (Tag::Input, part.number()),
                ],
            ),
            Self::CategoryOption(n) => join(option(Field::Category), &[(Tag::Option, n)]),
            Self::StatusOption(n) => join(option(Field::Status), &[(Tag::Option, n)]),
            Self::SpatialCoverageOption(n) => {
                join(option(Field::SpatialCoverage), &[(Tag::Option, n)])
            }
            Self::Message => join(dialog(), &[(Tag::Output, Dialog::Message.number()[0])]),
            Self::Submit => object::Submit::<{ Dialog::Submit.number()[0] }>::to_dom(),
            Self::Delete => join(dialog(), &[(Tag::Button, Dialog::Delete.number()[0])]),
            Self::Toast(part) => Toast::to_dom(part),
        }
    }

    pub fn from_dom(id: &Id) -> Option<Self> {
        if let Some(l) = object::Language::<
            { Header::Language.number()[0] },
            { Header::Language.number()[1] },
        >::from_dom(id)
        {
            return Some(Self::LanguageOption(l));
        }
        if let Some(c) = object::Appearance::<
            { Header::Appearance.number()[0] },
            { Header::Appearance.number()[1] },
        >::from_dom(id)
        {
            return Some(Self::AppearanceOption(c));
        }
        let path: Vec<(&Tag, u16)> = id.0.iter().map(|s| (&s.tag, s.n)).collect();
        Some(match path.as_slice() {
            [(Tag::Html, 0)] => Self::Html,
            [(Tag::Body, 0)] => Self::Body,
            [(Tag::Header, 0), (Tag::Label, n), (Tag::Strong, 0)]
                if *n == Header::Unlock.number()[0] =>
            {
                Self::Title
            }
            [(Tag::Header, 0), (Tag::Fieldset, f), (Tag::Label, n @ 1..), (Tag::Input, 0)]
                if *f == Header::Axis.number()[0] =>
            {
                Self::Axis(*AXES.get(n.checked_sub(1)? as usize)?)
            }
            [(Tag::Header, 0), (Tag::Fieldset, f), (Tag::Label, n @ 1..), (Tag::Span, 0)]
                if *f == Header::Axis.number()[0] =>
            {
                Self::AxisName(*AXES.get(n.checked_sub(1)? as usize)?)
            }
            [(Tag::Header, 0), (Tag::Div, n), (Tag::Button, k @ 1..)]
                if *n == Header::Step.number()[0] =>
            {
                match StepButton::from(u8::try_from(*k).ok()?) {
                    StepButton::Other => return None,
                    button => Self::Step(button),
                }
            }
            [(Tag::Header, 0), (Tag::Input, n)] if *n == Header::Zoom.number()[0] => Self::Zoom,
            [(Tag::Header, 0), (Tag::Label, n), (Tag::Input, 0)]
                if *n == Header::Import.number()[0] =>
            {
                Self::Import
            }
            [(Tag::Header, 0), (Tag::Label, n), (Tag::Input, 0)]
                if *n == Header::Unlock.number()[0] =>
            {
                Self::Unlock
            }
            [(Tag::Header, 0), (Tag::Button, n)] if *n == Header::Reload.number()[0] => {
                Self::Reload
            }
            [(Tag::Main, 0), (Tag::Ol, 0)] => Self::TimeAxis,
            [(Tag::Main, 0), (Tag::Ol, 0), (Tag::Li, row @ 1..), (Tag::Span, side @ 1..)] => {
                Self::AxisLabel(*side, *row)
            }
            [(Tag::Main, 0), (Tag::Section, 0)] => Self::Surface,
            [(Tag::Main, 0), (Tag::Section, 0), (Tag::Ol, list @ 1..), rest @ ..] => {
                match (SurfaceList::from(u8::try_from(*list).unwrap()), rest) {
                    (SurfaceList::Day, []) => Self::DayList,
                    (SurfaceList::Band, []) => Self::BandList,
                    (SurfaceList::Day, [(Tag::Li, n @ 1..)]) => Self::Day(*n),
                    (SurfaceList::Day, [(Tag::Li, n @ 1..), (Tag::H3, 0)]) => Self::DayTitle(*n),
                    (SurfaceList::Location, [(Tag::Li, n @ 1..)]) => Self::Location(*n),
                    (SurfaceList::Location, [(Tag::Li, n @ 1..), (Tag::Strong, 0)]) => {
                        Self::LocationName(*n)
                    }
                    (SurfaceList::Band, [(Tag::Li, n @ 1..)]) => Self::Band(*n),
                    (SurfaceList::Band, [(Tag::Li, n @ 1..), (Tag::Span, 0)]) => {
                        Self::BandLabel(*n)
                    }
                    (SurfaceList::Card, [(Tag::Li, n @ 1..), tail @ ..]) => match tail {
                        [(Tag::P, 1), (Tag::Span, 1)] => Self::CardPart(*n, CardPart::Status),
                        [(Tag::P, 1), (Tag::Span, 2)] => Self::CardPart(*n, CardPart::Time),
                        [(Tag::H3, 0)] => Self::CardPart(*n, CardPart::Title),
                        [(Tag::P, 2)] => Self::CardPart(*n, CardPart::Category),
                        [(Tag::P, 3)] => Self::CardPart(*n, CardPart::Note),
                        _ => Self::Card(*n),
                    },
                    (SurfaceList::Preview, [(Tag::Li, 0)]) => Self::Preview,
                    _ => Self::Surface,
                }
            }
            [(Tag::Main, 0), (Tag::Section, 0), ..] => Self::Surface,
            [(Tag::Form, 0)] => Self::Form,
            [(Tag::Toast, 0), ..] => Self::Toast(Toast::from_dom(id)?),
            [(Tag::Dialog, 0), rest @ ..] => match rest {
                [] => Self::Dialog,
                [(Tag::Header, n), (Tag::H3, 0)] if *n == Dialog::Heading.number()[0] => {
                    Self::Heading
                }
                [(Tag::Output, n)] if *n == Dialog::Message.number()[0] => Self::Message,
                [(Tag::Button, n)] if *n == Dialog::Submit.number()[0] => Self::Submit,
                [(Tag::Button, n)] if *n == Dialog::Delete.number()[0] => Self::Delete,
                [(Tag::Dl, l), tail @ ..] if *l == Dialog::List.number()[0] => match tail {
                    [] => Self::List,
                    [(Tag::Dd, n @ 1..), (Tag::Select, 0), (Tag::Option, k @ 1..)] => {
                        match Field::list().get(n.checked_sub(1)? as usize)? {
                            Field::Category => Self::CategoryOption(*k),
                            Field::Status => Self::StatusOption(*k),
                            Field::SpatialCoverage => Self::SpatialCoverageOption(*k),
                            _ => return None,
                        }
                    }
                    [(Tag::Dd, n @ 1..)] => {
                        let field = *Field::list().get(n.checked_sub(1)? as usize)?;
                        (!field.parts().is_empty()).then_some(Self::Field(field))?
                    }
                    [(Tag::Dd, n @ 1..), (Tag::Input, k @ 1..)] => {
                        let field = *Field::list().get(n.checked_sub(1)? as usize)?;
                        let part = *field.parts().iter().find(|part| part.number() == *k)?;
                        Self::Part(field, part)
                    }
                    [(Tag::Dd, n @ 1..), (tag, 0)] => {
                        let field = *Field::list().get(n.checked_sub(1)? as usize)?;
                        let expected = Self::Field(field).to_dom();
                        (expected.0.last()?.tag == **tag).then_some(Self::Field(field))?
                    }
                    _ => return None,
                },
                _ => return None,
            },
            _ => return None,
        })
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
            Target::Import,
            Target::Unlock,
            Target::LanguageOption(Language::En(En::Gb)),
            Target::LanguageOption(Language::Ja),
            Target::Surface,
            Target::DayList,
            Target::BandList,
            Target::Preview,
            Target::Dialog,
            Target::Form,
            Target::List,
            Target::Heading,
            Target::Message,
            Target::Submit,
            Target::Delete,
        ]);
        targets.extend(ColorScheme::list().iter().map(|&c| Target::AppearanceOption(c)));
        targets.extend(AXES.map(Target::Axis));
        targets.extend(AXES.map(Target::AxisName));
        targets.extend(Field::list().iter().copied().map(Target::Field));
        targets.extend(
            Field::list().iter().flat_map(|&field| {
                field.parts().iter().map(move |&part| Target::Part(field, part))
            }),
        );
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
                0 => name,
                n => format!("{name}-{n}"),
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
            (Target::Import, "type=\"file\""),
            (Target::Reload, "data-facet=\"reload\""),
            (Target::Step(StepButton::PreviousPage), "aria-label=\"previous page\""),
            (Target::Step(StepButton::Previous), "aria-label=\"previous\""),
            (Target::Step(StepButton::Next), "aria-label=\"next\""),
            (Target::Step(StepButton::NextPage), "aria-label=\"next page\""),
            (Target::Submit, "type=\"submit\""),
            (Target::Delete, "type=\"button\""),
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

    fn locate_header(header: Header) -> Vec<Id> {
        let [first, second] = header.number();
        let at = |tag: Tag, n: u16| Id::new(&[(Tag::Header, 0), (tag, n)]);
        match header {
            Header::Other => Vec::new(),
            Header::Unlock | Header::Import => Vec::from([at(Tag::Label, first)]),
            Header::Axis => Vec::from([at(Tag::Fieldset, first)]),
            Header::Step => Vec::from([at(Tag::Div, first)]),
            Header::Zoom | Header::Preservation => Vec::from([at(Tag::Input, first)]),
            Header::Reload => Vec::from([at(Tag::Button, first)]),
            Header::Appearance | Header::Language => {
                Vec::from([at(Tag::Button, first), at(Tag::Div, second)])
            }
        }
    }

    fn locate_dialog(dialog: Dialog) -> Vec<Id> {
        let [first] = dialog.number();
        let at = |tag: Tag, n: u16| Id::new(&[(Tag::Dialog, 0), (tag, n)]);
        match dialog {
            Dialog::Other => Vec::new(),
            Dialog::Authentication => (first..)
                .take(object::Authentication::list().len())
                .map(|n| at(Tag::Label, n))
                .collect(),
            Dialog::Heading => Vec::from([at(Tag::Header, first)]),
            Dialog::List => Vec::from([at(Tag::Dl, first)]),
            Dialog::Message => Vec::from([at(Tag::Output, first)]),
            Dialog::Submit | Dialog::Delete | Dialog::Cancel => Vec::from([at(Tag::Button, first)]),
        }
    }

    #[test]
    fn every_dialog_element_exists_in_the_html_under_a_distinct_id() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/calendar/index.html"
        ))
        .unwrap();
        let ids: Vec<String> = Dialog::LIST
            .iter()
            .flat_map(|&dialog| locate_dialog(dialog))
            .map(|id| html_id(&id))
            .collect();
        for (index, id) in ids.iter().enumerate() {
            assert!(html.contains(&format!("id=\"{id}\"")), "{id}");
            assert!(!ids[index + 1..].contains(id), "{id}");
        }
    }

    #[test]
    fn every_header_element_exists_in_the_html_under_a_distinct_id() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/calendar/index.html"
        ))
        .unwrap();
        let ids: Vec<String> = Header::LIST
            .iter()
            .flat_map(|&header| locate_header(header))
            .map(|id| html_id(&id))
            .collect();
        for (index, id) in ids.iter().enumerate() {
            assert!(html.contains(&format!("id=\"{id}\"")), "{id}");
            assert!(!ids[index + 1..].contains(id), "{id}");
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
        let inside_card =
            Id::new(&[(Tag::Main, 0), (Tag::Section, 0), (Tag::Ol, 4), (Tag::Li, 2), (Tag::P, 1)]);
        assert_eq!(Target::from_dom(&inside_card), Some(Target::Card(2)));
        let elsewhere = Id::new(&[(Tag::Main, 0), (Tag::Section, 0), (Tag::Ol, 9)]);
        assert_eq!(Target::from_dom(&elsewhere), Some(Target::Surface));
    }

    #[test]
    fn unknown_ids_resolve_to_nothing() {
        let unknown = [
            Id::new(&[(Tag::Footer, 0)]),
            Id::new(&[(Tag::Header, 0), (Tag::Div, 2), (Tag::Button, 5)]),
            Id::new(&[(Tag::Header, 0), (Tag::Button, 9)]),
            Id::new(&[(Tag::Header, 0), (Tag::Div, 3), (Tag::Button, 3)]),
            Id::new(&[(Tag::Dialog, 0), (Tag::Form, 3)]),
        ];
        for id in unknown {
            assert_eq!(Target::from_dom(&id), None);
        }
    }
}
