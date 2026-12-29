use alloc::{string::String, vec::Vec};
use core::{
    clone::Clone,
    cmp::PartialEq,
    fmt::Debug,
    marker::Copy,
    option::Option::{self, None, Some},
};

use crate::{
    ColorScheme, Language,
    coc7th::Entry,
    desk::Layout,
    host::{
        Attribute, Command,
        dom::{Id, Tag},
    },
    object::{self, Authentication, Content, Submit, Toast, ToastPart},
};

pub const INVESTIGATOR_OPTIONS: u16 = 4;

crate::enumerate! {
    pub Header(u8) {
        Other,
        Unlock,
        Investigator,
        Dice,
        Reload,
        Preservation,
        Conflict,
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
            Self::Reload => [3, 0],
            Self::Conflict => [4, 0],
            Self::Appearance => [5, 2],
            Self::Language => [6, 3],
        }
    }
}

crate::enumerate! {
    pub Dialog(u8) {
        Other,
        Authentication,
        Heading,
        List,
        Options,
        Number,
        Message,
        Submit,
        Cancel,
    }
}

impl Dialog {
    pub const fn number(self) -> [u16; 1] {
        match self {
            Self::Other | Self::Heading | Self::List | Self::Options | Self::Message => [0],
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
    pub const fn number(self) -> [u16; 1] {
        match self {
            Self::Other => [0],
            Self::Sheet => [1],
            Self::ChatLog => [2],
            Self::ChatBox => [3],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Label {
    ChatLog,
    ChatBox,
}

impl Label {
    pub fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::ChatLog, Language::En(_)) => "Chat Log",
            (Self::ChatLog, Language::Ja) => "チャットログ",
            (Self::ChatBox, Language::En(_)) => "Chat Box",
            (Self::ChatBox, Language::Ja) => "チャットボックス",
        }
    }

    pub fn dom(&self) -> Id {
        let section = match self {
            Self::ChatLog => MainSection::ChatLog,
            Self::ChatBox => MainSection::ChatBox,
        };
        Id::new(&[(Tag::Main, 0), (Tag::Section, section.number()[0]), (Tag::H2, 0)])
    }

    pub fn list() -> &'static [Label] {
        &[Self::ChatLog, Self::ChatBox]
    }
}

impl Layout for Page {
    const CONFLICT: Self = Self::Conflict;
    const IMPORT: Self = Self::Import;
    const RELOAD: Self = Self::Reload;
    const UNLOCK: Self = Self::Unlock;

    fn to_dom(self) -> Id {
        Self::to_dom(self)
    }
}

impl Content for Entry {
    fn title(&self, _: Language) -> &'static str {
        ""
    }

    fn display(&self, _: Language) -> &'static str {
        ""
    }

    fn reveal(&self, _: Language) -> Vec<Command> {
        Vec::new()
    }

    fn conceal() -> Vec<Command> {
        Vec::from([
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Html,
    Body,
    Investigator,
    InvestigatorOption(u16),
    Dice,
    Import,
    Reload,
    Conflict,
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
    List,
    Options,
    Number,
    NumberInput,
    Message,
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
            Self::Reload => header(&[(Tag::Button, Header::Reload.number()[0])]),
            Self::Conflict => header(&[(Tag::Button, Header::Conflict.number()[0])]),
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
            Self::Sheet => main(&[(Tag::Section, MainSection::Sheet.number()[0])]),
            Self::ChatLog => main(&[(Tag::Section, MainSection::ChatLog.number()[0])]),
            Self::ChatInput => {
                main(&[(Tag::Section, MainSection::ChatBox.number()[0]), (Tag::Textarea, 0)])
            }
            Self::ChatSend => {
                main(&[(Tag::Section, MainSection::ChatBox.number()[0]), (Tag::Button, 0)])
            }
            Self::Dialog => dialog(&[]),
            Self::Heading => dialog(&[(Tag::Header, Dialog::Heading.number()[0]), (Tag::H3, 0)]),
            Self::List => dialog(&[(Tag::Dl, Dialog::List.number()[0])]),
            Self::Options => dialog(&[(Tag::Div, Dialog::Options.number()[0])]),
            Self::Number => dialog(&[(Tag::Label, Dialog::Number.number()[0])]),
            Self::NumberInput => {
                dialog(&[(Tag::Label, Dialog::Number.number()[0]), (Tag::Input, 0)])
            }
            Self::Message => dialog(&[(Tag::Output, Dialog::Message.number()[0])]),
            Self::Submit => Submit::<{ Dialog::Submit.number()[0] }>::to_dom(),
            Self::Form => Id::new(&[(Tag::Form, 0)]),
            Self::Toast(part) => Toast::to_dom(part),
        }
    }

    pub fn draw_label(language: Language) -> Vec<Command> {
        let labels = Label::list().iter().map(|label| (label.dom(), label.display(language)));
        let authentications = Authentication::list().iter().map(|&authentication| {
            (
                authentication.to_name::<{ Dialog::Authentication.number()[0] }>(),
                authentication.display(language),
            )
        });
        labels
            .chain(authentications)
            .map(|(id, label)| Command::SetText { id, value: String::from(label) })
            .collect()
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
            [(Tag::Header, 0), (Tag::Button, n)] if *n == Header::Reload.number()[0] => {
                Self::Reload
            }
            [(Tag::Header, 0), (Tag::Button, n)] if *n == Header::Conflict.number()[0] => {
                Self::Conflict
            }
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
            [(Tag::Main, 0), (Tag::Section, n), ..] if *n == MainSection::Sheet.number()[0] => {
                Self::Sheet
            }
            [(Tag::Main, 0), (Tag::Section, n), ..] if *n == MainSection::ChatLog.number()[0] => {
                Self::ChatLog
            }
            [(Tag::Main, 0), (Tag::Section, n), (Tag::Textarea, 0)]
                if *n == MainSection::ChatBox.number()[0] =>
            {
                Self::ChatInput
            }
            [(Tag::Main, 0), (Tag::Section, n), (Tag::Button, 0)]
                if *n == MainSection::ChatBox.number()[0] =>
            {
                Self::ChatSend
            }
            [(Tag::Dialog, 0), (Tag::Header, n), (Tag::H3, 0)]
                if *n == Dialog::Heading.number()[0] =>
            {
                Self::Heading
            }
            [(Tag::Dialog, 0), (Tag::Dl, n), ..] if *n == Dialog::List.number()[0] => Self::List,
            [(Tag::Dialog, 0), (Tag::Output, n)] if *n == Dialog::Message.number()[0] => {
                Self::Message
            }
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
mod tests {
    use alloc::{format, string::String, vec::Vec};
    use std::fs;

    use super::*;
    use crate::host::dom::{html_id, opening_tag};

    fn every_page() -> Vec<Page> {
        let mut pages = Vec::from([
            Page::Html,
            Page::Body,
            Page::Investigator,
            Page::Dice,
            Page::Import,
            Page::Reload,
            Page::Conflict,
            Page::Appearance,
            Page::Unlock,
            Page::Sheet,
            Page::ChatLog,
            Page::ChatInput,
            Page::ChatSend,
            Page::Dialog,
            Page::Heading,
            Page::List,
            Page::Options,
            Page::Number,
            Page::NumberInput,
            Page::Message,
            Page::Submit,
            Page::Form,
        ]);
        pages.extend((1..=INVESTIGATOR_OPTIONS).map(Page::InvestigatorOption));
        pages.extend(Toast::parts().map(Page::Toast));
        pages.extend(Language::list().iter().map(|&l| Page::LanguageOption(l)));
        pages.extend(ColorScheme::list().iter().map(|&c| Page::AppearanceOption(c)));
        pages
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
            (Page::Reload, "data-facet=\"reload\""),
            (Page::Conflict, " hidden "),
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
        for page in every_page() {
            assert_eq!(Page::from_dom(&page.to_dom()), Some(page), "{page:?}");
        }
    }

    #[test]
    fn distinct_pages_have_distinct_dom_ids() {
        let pages = every_page();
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
            Header::Dice | Header::Reload | Header::Conflict => Vec::from([at(Tag::Button, first)]),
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
            Dialog::Heading => Vec::from([at(Tag::Header, first)]),
            Dialog::List => Vec::from([at(Tag::Dl, first)]),
            Dialog::Message => Vec::from([at(Tag::Output, first)]),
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
        for page in every_page() {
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
        for command in Page::draw_label(Language::Ja) {
            let Command::SetText { id, .. } = command else {
                panic!("{command:?}");
            };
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
            Id::new(&[(Tag::Header, 0), (Tag::Button, 7)]),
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
