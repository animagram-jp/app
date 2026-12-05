use alloc::{string::String, vec, vec::Vec};
use core::{
    clone::Clone,
    cmp::PartialEq,
    fmt::Debug,
    marker::Copy,
    option::Option::{self, None, Some},
};

use crate::{
    ColorScheme, Language,
    coc7th::{
        Entry,
        investigator::{Possession, Profile, Section, join, sheet},
    },
    host::{
        Attribute, Command,
        dom::{Id, Tag},
    },
    object::{self, Authentication, Content, Submit, Toast, ToastPart},
};

pub const INVESTIGATOR_OPTIONS: u16 = 4;

impl Content for Entry {
    fn display(&self, _: Language) -> &'static str {
        ""
    }

    fn reveal(&self) -> Vec<Command> {
        Vec::new()
    }

    fn conceal() -> Vec<Command> {
        Vec::from([
            Command::SetText { id: Page::Heading.to_dom(), value: String::new() },
            Command::SetAttribute {
                id:        Page::Options.to_dom(),
                attribute: Attribute::Hidden,
                value:     String::new(),
            },
            Command::SetAttribute {
                id:        Page::Number.to_dom(),
                attribute: Attribute::Hidden,
                value:     String::new(),
            },
            Command::SetAttribute {
                id:        Page::NumberInput.to_dom(),
                attribute: Attribute::Disabled,
                value:     String::new(),
            },
        ])
    }
}

crate::enumerate! {
    pub Header(u8) {
        Other,
        Unlock,
        Investigator,
        Dice,
        Preservation,
        Appearance,
        Language,
    }
}

impl Header {
    pub const fn number(self) -> [u16; 2] {
        match self {
            Self::Other => [0, 0],
            Self::Unlock => [1, 0],
            Self::Investigator => [1, 1],
            Self::Dice | Self::Preservation => [2, 0],
            Self::Appearance => [3, 2],
            Self::Language => [4, 3],
        }
    }
}

crate::enumerate! {
    pub Dialog(u8) {
        Other,
        Authentication,
        Heading,
        Options,
        Number,
        Submit,
        Cancel,
    }
}

impl Dialog {
    pub const fn number(self) -> [u16; 1] {
        match self {
            Self::Other | Self::Heading | Self::Options => [0],
            Self::Authentication | Self::Submit => [1],
            Self::Cancel => [2],
            Self::Number => [4],
        }
    }
}

crate::enumerate! {
    pub MainSection(u8) {
        Other,
        Sheet,
        ChatLog,
        ChatBox,
    }
}

impl MainSection {
    pub const fn number(self) -> u8 {
        self as u8
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Label {
    InvestigatorSheet,
    ManagementData,
    ChatLog,
    ChatBox,
    Pronunciation,
    Title,
    Initial,
    Change,
    Modifier,
    Sum,
    Specialization,
    BasePercent,
    OccupationPoints,
    InterestPoints,
    Name,
    Damage,
    UsesPerRound,
    Range,
    Ammunition,
    Malfunction,
    ArmorPoints,
    Notes,
}

impl Label {
    pub fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::InvestigatorSheet, Language::En(_)) => "Modern Investigator",
            (Self::InvestigatorSheet, Language::Ja) => "キャラクターシート",
            (Self::ManagementData, Language::En(_)) => "Management Data",
            (Self::ManagementData, Language::Ja) => "管理データ",
            (Self::ChatLog, Language::En(_)) => "Chat Log",
            (Self::ChatLog, Language::Ja) => "チャットログ",
            (Self::ChatBox, Language::En(_)) => "Chat Box",
            (Self::ChatBox, Language::Ja) => "チャットボックス",
            (Self::Pronunciation, Language::En(_)) => "Pronunciation",
            (Self::Pronunciation, Language::Ja) => "読み",
            (Self::Title, Language::En(_)) => "Title",
            (Self::Title, Language::Ja) => "肩書",
            (Self::Initial, Language::En(_)) => "Initial",
            (Self::Initial, Language::Ja) => "初期値",
            (Self::Change, Language::En(_)) => "Change",
            (Self::Change, Language::Ja) => "変動値",
            (Self::Modifier, Language::En(_)) => "Modifier",
            (Self::Modifier, Language::Ja) => "修正値",
            (Self::Sum, Language::En(_)) => "Sum",
            (Self::Sum, Language::Ja) => "合計",
            (Self::Specialization, Language::En(_)) => "Specialization",
            (Self::Specialization, Language::Ja) => "専門分野",
            (Self::BasePercent, Language::En(_)) => "Base",
            (Self::BasePercent, Language::Ja) => "基本値",
            (Self::OccupationPoints, Language::En(_)) => "Occupation",
            (Self::OccupationPoints, Language::Ja) => "職業PT",
            (Self::InterestPoints, Language::En(_)) => "Interest",
            (Self::InterestPoints, Language::Ja) => "興味PT",
            (Self::Name, Language::En(_)) => "Name",
            (Self::Name, Language::Ja) => "名称",
            (Self::Damage, Language::En(_)) => "Damage",
            (Self::Damage, Language::Ja) => "ダメージ",
            (Self::UsesPerRound, Language::En(_)) => "Uses per Round",
            (Self::UsesPerRound, Language::Ja) => "回数",
            (Self::Range, Language::En(_)) => "Range",
            (Self::Range, Language::Ja) => "射程",
            (Self::Ammunition, Language::En(_)) => "Ammo",
            (Self::Ammunition, Language::Ja) => "装弾数",
            (Self::Malfunction, Language::En(_)) => "Malf.",
            (Self::Malfunction, Language::Ja) => "故障",
            (Self::ArmorPoints, Language::En(_)) => "Armor Points",
            (Self::ArmorPoints, Language::Ja) => "装甲値",
            (Self::Notes, Language::En(_)) => "Notes",
            (Self::Notes, Language::Ja) => "備考",
        }
    }

    pub fn dom(&self) -> Vec<Id> {
        match self {
            Self::InvestigatorSheet => {
                vec![Id::new(&[
                    (Tag::Main, 0),
                    (Tag::Section, MainSection::Sheet.number().into()),
                    (Tag::H2, 0),
                ])]
            }
            Self::ManagementData => vec![join(sheet(1), &[(Tag::H3, 0)])],
            Self::ChatLog => {
                vec![Id::new(&[
                    (Tag::Main, 0),
                    (Tag::Section, MainSection::ChatLog.number().into()),
                    (Tag::H2, 0),
                ])]
            }
            Self::ChatBox => {
                vec![Id::new(&[
                    (Tag::Main, 0),
                    (Tag::Section, MainSection::ChatBox.number().into()),
                    (Tag::H2, 0),
                ])]
            }
            Self::Pronunciation => vec![join(
                sheet(Section::Profile.number()),
                &[(Tag::Dl, 0), (Tag::Dt, Profile::Name.numbers()[1])],
            )],
            Self::Title => vec![join(
                sheet(Section::Profile.number()),
                &[(Tag::Dl, 0), (Tag::Dt, Profile::Occupation.numbers()[2])],
            )],
            Self::Initial => vec![join(
                sheet(Section::Characteristic.number()),
                &[(Tag::Table, 0), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 2)],
            )],
            Self::Change => vec![
                join(
                    sheet(Section::Characteristic.number()),
                    &[(Tag::Table, 0), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 3)],
                ),
                join(
                    sheet(Section::Skill.number()),
                    &[(Tag::Table, 0), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 6)],
                ),
            ],
            Self::Modifier => vec![
                join(
                    sheet(Section::Characteristic.number()),
                    &[(Tag::Table, 0), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 4)],
                ),
                join(
                    sheet(Section::Skill.number()),
                    &[(Tag::Table, 0), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 7)],
                ),
            ],
            Self::Sum => vec![
                join(
                    sheet(Section::Characteristic.number()),
                    &[(Tag::Table, 0), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 5)],
                ),
                join(
                    sheet(Section::Skill.number()),
                    &[(Tag::Table, 0), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 8)],
                ),
            ],
            Self::Specialization => vec![join(
                sheet(Section::Skill.number()),
                &[(Tag::Table, 0), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 2)],
            )],
            Self::BasePercent => vec![join(
                sheet(Section::Skill.number()),
                &[(Tag::Table, 0), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 3)],
            )],
            Self::OccupationPoints => vec![join(
                sheet(Section::Skill.number()),
                &[(Tag::Table, 0), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 4)],
            )],
            Self::InterestPoints => vec![join(
                sheet(Section::Skill.number()),
                &[(Tag::Table, 0), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 5)],
            )],
            Self::Name => vec![
                join(
                    sheet(Section::Possession.number()),
                    &[(Tag::Table, 1), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 1)],
                ),
                join(
                    sheet(Section::Possession.number()),
                    &[(Tag::Table, 2), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 1)],
                ),
            ],
            Self::Damage => vec![join(
                sheet(Section::Possession.number()),
                &[(Tag::Table, 1), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 4)],
            )],
            Self::UsesPerRound => vec![join(
                sheet(Section::Possession.number()),
                &[(Tag::Table, 1), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 5)],
            )],
            Self::Range => vec![join(
                sheet(Section::Possession.number()),
                &[(Tag::Table, 1), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 6)],
            )],
            Self::Ammunition => vec![join(
                sheet(Section::Possession.number()),
                &[(Tag::Table, 1), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 7)],
            )],
            Self::Malfunction => vec![join(
                sheet(Section::Possession.number()),
                &[(Tag::Table, 1), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 8)],
            )],
            Self::ArmorPoints => vec![join(
                sheet(Section::Possession.number()),
                &[(Tag::Table, 2), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 3)],
            )],
            Self::Notes => vec![join(
                sheet(Section::Possession.number()),
                &[(Tag::Table, 2), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 4)],
            )],
        }
    }

    pub fn list() -> &'static [Label] {
        &[
            Self::InvestigatorSheet,
            Self::ManagementData,
            Self::ChatLog,
            Self::ChatBox,
            Self::Pronunciation,
            Self::Title,
            Self::Initial,
            Self::Change,
            Self::Modifier,
            Self::Sum,
            Self::Specialization,
            Self::BasePercent,
            Self::OccupationPoints,
            Self::InterestPoints,
            Self::Name,
            Self::Damage,
            Self::UsesPerRound,
            Self::Range,
            Self::Ammunition,
            Self::Malfunction,
            Self::ArmorPoints,
            Self::Notes,
        ]
    }
}

pub fn every_label(language: Language) -> Vec<(Id, &'static str)> {
    Label::list()
        .iter()
        .flat_map(|label| label.dom().into_iter().map(|id| (id, label.display(language))))
        .chain([
            (
                join(
                    sheet(Section::Skill.number()),
                    &[(Tag::Table, 0), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 1)],
                ),
                Section::Skill.display(language),
            ),
            (
                join(
                    sheet(Section::Possession.number()),
                    &[(Tag::Table, 1), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 2)],
                ),
                Possession::Weapon.display(language),
            ),
            (
                join(
                    sheet(Section::Possession.number()),
                    &[(Tag::Table, 1), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 3)],
                ),
                Section::Skill.display(language),
            ),
            (
                join(
                    sheet(Section::Possession.number()),
                    &[(Tag::Table, 2), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, 2)],
                ),
                Possession::Armor.display(language),
            ),
        ])
        .chain(Authentication::list().iter().map(|&authentication| {
            (
                authentication.to_name::<{ Dialog::Authentication.number()[0] }>(),
                authentication.display(language),
            )
        }))
        .collect()
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Html,
    Body,
    Investigator,
    InvestigatorOption(u16),
    Dice,
    Import,
    Appearance,
    AppearanceOption(ColorScheme),
    LanguageOption(Language),
    Unlock,
    Sheet,
    ChatLog,
    ChatInput,
    ChatSend,
    Dialog,
    Heading,
    Options,
    Number,
    NumberInput,
    Submit,
    Form,
    Toast(ToastPart),
}

impl Page {
    pub fn to_dom(self) -> Id {
        let header = |tail: &[(Tag, u16)]| {
            let mut path = Vec::from([(Tag::Header, 0)]);
            path.extend_from_slice(tail);
            Id::new(&path)
        };
        let main = |tail: &[(Tag, u16)]| {
            let mut path = Vec::from([(Tag::Main, 0)]);
            path.extend_from_slice(tail);
            Id::new(&path)
        };
        let dialog = |tail: &[(Tag, u16)]| {
            let mut path = Vec::from([(Tag::Dialog, 0)]);
            path.extend_from_slice(tail);
            Id::new(&path)
        };
        match self {
            Self::Html => Id::new(&[(Tag::Html, 0)]),
            Self::Body => Id::new(&[(Tag::Body, 0)]),
            Self::Investigator => header(&[(Tag::Button, Header::Investigator.number()[0])]),
            Self::InvestigatorOption(n) => {
                header(&[(Tag::Div, Header::Investigator.number()[1]), (Tag::Button, n)])
            }
            Self::Dice => header(&[(Tag::Button, Header::Dice.number()[0])]),
            Self::Import => {
                header(&[(Tag::Div, Header::Investigator.number()[1]), (Tag::Input, 0)])
            }
            Self::Appearance => object::Appearance::<
                { Header::Appearance.number()[0] },
                { Header::Appearance.number()[1] },
            >::to_button(),
            Self::AppearanceOption(c) => object::Appearance::<
                { Header::Appearance.number()[0] },
                { Header::Appearance.number()[1] },
            >::to_dom(c),
            Self::LanguageOption(l) => object::Language::<
                { Header::Language.number()[0] },
                { Header::Language.number()[1] },
            >::to_dom(l),
            Self::Unlock => header(&[(Tag::Input, Header::Unlock.number()[0])]),
            Self::Sheet => main(&[(Tag::Section, MainSection::Sheet.number().into())]),
            Self::ChatLog => main(&[(Tag::Section, MainSection::ChatLog.number().into())]),
            Self::ChatInput => {
                main(&[(Tag::Section, MainSection::ChatBox.number().into()), (Tag::Textarea, 0)])
            }
            Self::ChatSend => {
                main(&[(Tag::Section, MainSection::ChatBox.number().into()), (Tag::Button, 0)])
            }
            Self::Dialog => dialog(&[]),
            Self::Heading => dialog(&[(Tag::H3, Dialog::Heading.number()[0])]),
            Self::Options => dialog(&[(Tag::Div, Dialog::Options.number()[0])]),
            Self::Number => dialog(&[(Tag::Label, Dialog::Number.number()[0])]),
            Self::NumberInput => {
                dialog(&[(Tag::Label, Dialog::Number.number()[0]), (Tag::Input, 0)])
            }
            Self::Submit => Submit::<{ Dialog::Submit.number()[0] }>::to_dom(),
            Self::Form => Id::new(&[(Tag::Form, 0)]),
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
            [(Tag::Header, 0), (Tag::Button, n)] if *n == Header::Investigator.number()[0] => {
                Self::Investigator
            }
            [(Tag::Header, 0), (Tag::Button, n)] if *n == Header::Dice.number()[0] => Self::Dice,
            [(Tag::Header, 0), (Tag::Button, n)] if *n == Header::Appearance.number()[0] => {
                Self::Appearance
            }
            [(Tag::Header, 0), (Tag::Input, n)] if *n == Header::Unlock.number()[0] => Self::Unlock,
            [(Tag::Header, 0), (Tag::Div, list), (Tag::Input, 0)]
                if *list == Header::Investigator.number()[1] =>
            {
                Self::Import
            }
            [(Tag::Header, 0), (Tag::Div, list), (Tag::Button, n @ 1..)]
                if *list == Header::Investigator.number()[1]
                    && (1..=INVESTIGATOR_OPTIONS).contains(n) =>
            {
                Self::InvestigatorOption(*n)
            }
            [(Tag::Main, 0), (Tag::Section, n @ 1..), rest @ ..] => {
                match (MainSection::from(u8::try_from(*n).unwrap()), rest) {
                    (MainSection::Sheet, _) => Self::Sheet,
                    (MainSection::ChatLog, _) => Self::ChatLog,
                    (MainSection::ChatBox, [(Tag::Textarea, 0)]) => Self::ChatInput,
                    (MainSection::ChatBox, [(Tag::Button, 0)]) => Self::ChatSend,
                    _ => return None,
                }
            }
            [(Tag::Dialog, 0), (Tag::H3, n)] if *n == Dialog::Heading.number()[0] => Self::Heading,
            [(Tag::Dialog, 0), (Tag::Div, n)] if *n == Dialog::Options.number()[0] => Self::Options,
            [(Tag::Dialog, 0), (Tag::Button, n)] if *n == Dialog::Submit.number()[0] => {
                Self::Submit
            }
            [(Tag::Dialog, 0), (Tag::Label, n)] if *n == Dialog::Number.number()[0] => Self::Number,
            [(Tag::Dialog, 0), (Tag::Label, n), (Tag::Input, 0)]
                if *n == Dialog::Number.number()[0] =>
            {
                Self::NumberInput
            }
            [(Tag::Dialog, 0), ..] => Self::Dialog,
            [(Tag::Form, 0)] => Self::Form,
            [(Tag::Toast, 0), ..] => Self::Toast(Toast::from_dom(id)?),
            _ => return None,
        })
    }
}

#[cfg(test)]
impl Page {
    pub fn every() -> Vec<Self> {
        let mut pages = Vec::from([
            Self::Html,
            Self::Body,
            Self::Investigator,
            Self::Dice,
            Self::Import,
            Self::Appearance,
            Self::Unlock,
            Self::Sheet,
            Self::ChatLog,
            Self::ChatInput,
            Self::ChatSend,
            Self::Dialog,
            Self::Heading,
            Self::Options,
            Self::Number,
            Self::NumberInput,
            Self::Submit,
            Self::Form,
        ]);
        pages.extend((1..=INVESTIGATOR_OPTIONS).map(Self::InvestigatorOption));
        pages.extend(Toast::parts().map(Self::Toast));
        pages.extend(Language::list().iter().map(|&l| Self::LanguageOption(l)));
        pages.extend(ColorScheme::list().iter().map(|&c| Self::AppearanceOption(c)));
        pages
    }
}

#[cfg(test)]
mod tests {
    use alloc::{format, string::String, vec::Vec};
    use std::fs;

    use super::*;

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
    fn every_positioned_page_carries_its_html_attribute() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/coc7th/index.html"
        ))
        .unwrap();
        for (page, attribute) in [
            (Page::Investigator, "aria-haspopup=\"listbox\""),
            (Page::Dice, "aria-label=\"Dice\""),
            (Page::Appearance, "aria-label=\"Appearance\""),
            (Page::Import, "type=\"file\""),
            (Page::Sheet, "aria-label=\"Character Sheet\""),
            (Page::ChatLog, "aria-label=\"Chat Log\""),
            (Page::NumberInput, "inputmode=\"numeric\""),
        ] {
            let tag = opening_tag(&html, &page.to_dom());
            assert!(tag.contains(attribute), "{page:?}: {tag}");
        }
    }

    #[test]
    fn every_page_survives_the_dom_round_trip() {
        for page in Page::every() {
            assert_eq!(Page::from_dom(&page.to_dom()), Some(page), "{page:?}");
        }
    }

    #[test]
    fn distinct_pages_have_distinct_dom_ids() {
        let pages = Page::every();
        for (i, a) in pages.iter().enumerate() {
            for b in &pages[i + 1..] {
                assert_ne!(a.to_dom(), b.to_dom(), "{a:?} / {b:?}");
            }
        }
    }

    fn locate_header(header: Header) -> Vec<Id> {
        let [first, second] = header.number();
        let at = |tag: Tag, n: u16| Id::new(&[(Tag::Header, 0), (tag, n)]);
        match header {
            Header::Other => Vec::new(),
            Header::Unlock | Header::Preservation => Vec::from([at(Tag::Input, first)]),
            Header::Dice => Vec::from([at(Tag::Button, first)]),
            Header::Investigator | Header::Appearance | Header::Language => {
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
            Dialog::Heading => Vec::from([at(Tag::H3, first)]),
            Dialog::Options => Vec::from([at(Tag::Div, first)]),
            Dialog::Number => Vec::from([at(Tag::Label, first)]),
            Dialog::Submit | Dialog::Cancel => Vec::from([at(Tag::Button, first)]),
        }
    }

    #[test]
    fn every_dialog_element_exists_in_the_html_under_a_distinct_id() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/coc7th/index.html"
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
            "/distribution/coc7th/index.html"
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
    fn every_page_exists_in_the_html() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/coc7th/index.html"
        ))
        .unwrap();
        for page in Page::every() {
            let id = html_id(&page.to_dom());
            assert!(html.contains(&format!("id=\"{id}\"")), "{page:?} -> {id}");
        }
    }

    #[test]
    fn every_label_has_a_home_in_the_html() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/coc7th/index.html"
        ))
        .unwrap();
        let labels = every_label(Language::Ja);
        assert_eq!(labels.len(), 33);
        for (id, _) in labels {
            let id = html_id(&id);
            assert!(html.contains(&format!("id=\"{id}\"")), "{id}");
        }
    }

    #[test]
    fn descendants_of_the_sheet_resolve_to_the_sheet() {
        let inside = Id::new(&[
            (Tag::Main, 0),
            (Tag::Section, 1),
            (Tag::Section, 10),
            (Tag::Dl, 0),
            (Tag::Dd, 10),
            (Tag::Input, 0),
        ]);
        assert_eq!(Page::from_dom(&inside), Some(Page::Sheet));
    }

    #[test]
    fn unknown_ids_resolve_to_nothing() {
        let unknown = [
            Id::new(&[(Tag::Footer, 0)]),
            Id::new(&[(Tag::Header, 0), (Tag::Button, 5)]),
            Id::new(&[(Tag::Header, 0), (Tag::Div, 1), (Tag::Button, 5)]),
            Id::new(&[(Tag::Header, 0), (Tag::Div, 3), (Tag::Button, 3)]),
            Id::new(&[(Tag::Main, 0), (Tag::Section, 4)]),
            Id::new(&[(Tag::Main, 0), (Tag::H2, 0)]),
        ];
        for id in unknown {
            assert_eq!(Page::from_dom(&id), None);
        }
    }
}
