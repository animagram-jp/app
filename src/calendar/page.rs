use alloc::vec::Vec;
use core::{
    clone::Clone,
    cmp::PartialEq,
    fmt::Debug,
    marker::Copy,
    option::Option::{self, None, Some},
};

use crate::{
    ColorScheme, Language,
    calendar::grid::{AXES, Axis},
    handler::Layout,
    host::dom::{Id, Tag},
    object::{self, Submit, Toast, ToastPart},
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
        Conflict,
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
            Self::Preservation | Self::Conflict | Self::Import => [2, 0],
            Self::Appearance => [3, 2],
            Self::Language => [4, 3],
        }
    }
}

crate::enumerate! {
    pub Dialog(u8) {
        Other,
        Heading,
        List,
        Message,
        Delete,
    }
}

impl Dialog {
    pub const fn number(self) -> [u16; 1] {
        match self {
            Self::Other | Self::Heading | Self::List | Self::Message => [0],
            Self::Delete => [3],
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
    pub const fn number(self) -> [u16; 1] {
        match self {
            Self::Other => [0],
            Self::Day => [1],
            Self::Location => [2],
            Self::Band => [3],
            Self::Card => [4],
            Self::Preview => [5],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Html,
    Body,
    Title,
    Axis(Axis),
    AxisName(Axis),
    Step(StepButton),
    Zoom,
    Reload,
    Preservation,
    Conflict,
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
    Band(u16),
    BandLabel(u16),
    Card(u16),
    Preview,
    Dialog,
    Form,
    List,
    Heading,
    Message,
    Submit,
    Delete,
    Toast(ToastPart),
}

impl Layout for Page {
    const CONFLICT: Self = Self::Conflict;
    const IMPORT: Self = Self::Import;
    const PRESERVATION: Self = Self::Preservation;
    const RELOAD: Self = Self::Reload;
    const UNLOCK: Self = Self::Unlock;

    fn to_dom(self) -> Id {
        Self::to_dom(self)
    }
}

impl Page {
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
            path.extend([(Tag::Ol, list.number()[0]), (Tag::Li, item)]);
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
            Self::Preservation => join(header(), &[(Tag::Input, Header::Preservation.number()[0])]),
            Self::Conflict => join(header(), &[(Tag::Button, Header::Conflict.number()[0])]),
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
            Self::DayList => join(surface(), &[(Tag::Ol, SurfaceList::Day.number()[0])]),
            Self::BandList => join(surface(), &[(Tag::Ol, SurfaceList::Band.number()[0])]),
            Self::Day(n) => Id::new(&list(SurfaceList::Day, n)),
            Self::DayTitle(n) => join(list(SurfaceList::Day, n), &[(Tag::H3, 0)]),
            Self::Location(n) => Id::new(&list(SurfaceList::Location, n)),
            Self::Band(n) => Id::new(&list(SurfaceList::Band, n)),
            Self::BandLabel(n) => join(list(SurfaceList::Band, n), &[(Tag::Span, 0)]),
            Self::Card(n) => Id::new(&list(SurfaceList::Card, n)),
            Self::Preview => Id::new(&list(SurfaceList::Preview, 0)),
            Self::Dialog => Id::new(&[(Tag::Dialog, 0)]),
            Self::Form => Id::new(&[(Tag::Form, 0)]),
            Self::List => join(dialog(), &[(Tag::Dl, Dialog::List.number()[0])]),
            Self::Heading => {
                join(dialog(), &[(Tag::Header, Dialog::Heading.number()[0]), (Tag::H3, 0)])
            }
            Self::Message => join(dialog(), &[(Tag::Output, Dialog::Message.number()[0])]),
            Self::Submit => Submit::to_dom(),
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
            [(Tag::Header, 0), (Tag::Input, n)] if *n == Header::Preservation.number()[0] => {
                Self::Preservation
            }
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
            [(Tag::Header, 0), (Tag::Button, n)] if *n == Header::Conflict.number()[0] => {
                Self::Conflict
            }
            [(Tag::Main, 0), (Tag::Ol, 0)] => Self::TimeAxis,
            [(Tag::Main, 0), (Tag::Ol, 0), (Tag::Li, row @ 1..), (Tag::Span, side @ 1..)] => {
                Self::AxisLabel(*side, *row)
            }
            [(Tag::Main, 0), (Tag::Section, 0)] => Self::Surface,
            [(Tag::Main, 0), (Tag::Section, 0), (Tag::Ol, l), rest @ ..] => match rest {
                [] if *l == SurfaceList::Day.number()[0] => Self::DayList,
                [] if *l == SurfaceList::Band.number()[0] => Self::BandList,
                [(Tag::Li, n @ 1..)] if *l == SurfaceList::Day.number()[0] => Self::Day(*n),
                [(Tag::Li, n @ 1..), (Tag::H3, 0)] if *l == SurfaceList::Day.number()[0] => {
                    Self::DayTitle(*n)
                }
                [(Tag::Li, n @ 1..), ..] if *l == SurfaceList::Location.number()[0] => {
                    Self::Location(*n)
                }
                [(Tag::Li, n @ 1..)] if *l == SurfaceList::Band.number()[0] => Self::Band(*n),
                [(Tag::Li, n @ 1..), (Tag::Span, 0)] if *l == SurfaceList::Band.number()[0] => {
                    Self::BandLabel(*n)
                }
                [(Tag::Li, n @ 1..), ..] if *l == SurfaceList::Card.number()[0] => Self::Card(*n),
                [(Tag::Li, 0)] if *l == SurfaceList::Preview.number()[0] => Self::Preview,
                _ => Self::Surface,
            },
            [(Tag::Main, 0), (Tag::Section, 0), ..] => Self::Surface,
            [(Tag::Form, 0)] => Self::Form,
            [(Tag::Toast, 0), ..] => Self::Toast(Toast::from_dom(id)?),
            [(Tag::Dialog, 0), rest @ ..] => match rest {
                [] => Self::Dialog,
                [(Tag::Header, n), (Tag::H3, 0)] if *n == Dialog::Heading.number()[0] => {
                    Self::Heading
                }
                [(Tag::Output, n)] if *n == Dialog::Message.number()[0] => Self::Message,
                [(Tag::Button, _)] if Submit::from_dom(id).is_some() => Self::Submit,
                [(Tag::Button, n)] if *n == Dialog::Delete.number()[0] => Self::Delete,
                [(Tag::Dl, l), ..] if *l == Dialog::List.number()[0] => Self::List,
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
    use crate::{
        En,
        host::dom::{html_id, opening_tag},
    };

    fn every_page() -> Vec<Page> {
        let mut pages = Vec::from([
            Page::Html,
            Page::Body,
            Page::Title,
            Page::Zoom,
            Page::Reload,
            Page::Preservation,
            Page::Conflict,
            Page::Import,
            Page::Unlock,
            Page::LanguageOption(Language::En(En::Gb)),
            Page::LanguageOption(Language::Ja),
            Page::Surface,
            Page::DayList,
            Page::BandList,
            Page::Preview,
            Page::Dialog,
            Page::Form,
            Page::List,
            Page::Heading,
            Page::Message,
            Page::Submit,
            Page::Delete,
        ]);
        pages.extend(ColorScheme::list().iter().map(|&c| Page::AppearanceOption(c)));
        pages.extend(AXES.map(Page::Axis));
        pages.extend(AXES.map(Page::AxisName));
        pages.extend(StepButton::LIST[1..].iter().copied().map(Page::Step));
        pages.extend(Toast::parts().map(Page::Toast));
        pages.push(Page::TimeAxis);
        pages.extend((1..=35).flat_map(|n| [Page::Band(n), Page::BandLabel(n)]));
        for side in 1..=2 {
            pages.extend((2..=45).map(|row| Page::AxisLabel(side, row)));
        }
        for n in 1..=7 {
            pages.extend([Page::Day(n), Page::DayTitle(n), Page::Location(n)]);
        }
        pages.extend((1..=3).map(Page::Card));
        pages
    }

    #[test]
    fn every_positioned_page_carries_its_html_attribute() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/calendar/index.html"
        ))
        .unwrap();
        for (page, attribute) in [
            (Page::Zoom, "type=\"range\""),
            (Page::Import, "type=\"file\""),
            (Page::Reload, "data-facet=\"reload\""),
            (Page::Preservation, "data-facet=\"sync\""),
            (Page::Step(StepButton::PreviousPage), "aria-label=\"previous page\""),
            (Page::Step(StepButton::Previous), "aria-label=\"previous\""),
            (Page::Step(StepButton::Next), "aria-label=\"next\""),
            (Page::Step(StepButton::NextPage), "aria-label=\"next page\""),
            (Page::Submit, "type=\"submit\""),
            (Page::Delete, "type=\"button\" hidden disabled "),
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
            Header::Unlock | Header::Import => Vec::from([at(Tag::Label, first)]),
            Header::Axis => Vec::from([at(Tag::Fieldset, first)]),
            Header::Step => Vec::from([at(Tag::Div, first)]),
            Header::Zoom | Header::Preservation => Vec::from([at(Tag::Input, first)]),
            Header::Reload | Header::Conflict => Vec::from([at(Tag::Button, first)]),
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
            Dialog::Heading => Vec::from([at(Tag::Header, first)]),
            Dialog::List => Vec::from([at(Tag::Dl, first)]),
            Dialog::Message => Vec::from([at(Tag::Output, first)]),
            Dialog::Delete => Vec::from([at(Tag::Button, first)]),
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
    fn every_page_exists_in_the_html() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/calendar/index.html"
        ))
        .unwrap();
        let present = |id: &str| html.contains(&format!("id=\"{id}\""));
        for page in every_page() {
            let id = html_id(&page.to_dom());
            let pooled = matches!(page, Page::Card(_) | Page::Preview);
            assert!(pooled || present(&id), "{page:?} -> {id}");
        }
    }

    #[test]
    fn descendants_of_a_surface_item_resolve_to_the_item_and_other_content_to_the_surface() {
        let inside_card =
            Id::new(&[(Tag::Main, 0), (Tag::Section, 0), (Tag::Ol, 4), (Tag::Li, 2), (Tag::P, 1)]);
        assert_eq!(Page::from_dom(&inside_card), Some(Page::Card(2)));
        let inside_location = Id::new(&[
            (Tag::Main, 0),
            (Tag::Section, 0),
            (Tag::Ol, 2),
            (Tag::Li, 1),
            (Tag::Strong, 0),
        ]);
        assert_eq!(Page::from_dom(&inside_location), Some(Page::Location(1)));
        let elsewhere = Id::new(&[(Tag::Main, 0), (Tag::Section, 0), (Tag::Ol, 9)]);
        assert_eq!(Page::from_dom(&elsewhere), Some(Page::Surface));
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
            assert_eq!(Page::from_dom(&id), None);
        }
    }
}
