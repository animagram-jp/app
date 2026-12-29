use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::{
    clone::Clone,
    cmp::{Eq, PartialEq},
    fmt::Debug,
    iter::{Iterator, once},
    marker::Copy,
    option::Option::{self, None, Some},
    primitive::{char, f64, i32, i64, str, u8, u16, u64, usize},
    result::Result::{self, Err, Ok},
};

use rectgrid::BBox;

use crate::{
    Input, Language, Output,
    bit::Zero,
    calendar::{
        HOUR_MINUTE, Kind, YEAR_DAY,
        grid::{self, Clock, Grid},
        parse_date, parse_time,
    },
    host::{
        Attribute, Command,
        dom::{self, Id},
        parse_url_search_params,
    },
    object::{
        Body, Identifier, Merge, Record, Side,
        dispute::{self, Choice},
        select,
    },
    time::{Format, Length, Stamp, Unit, add, diff, display, shift},
};

crate::enumerate! {
    pub Parent(u8) {
        Other,
        Location,
        Status,
        Type,
    }
}

impl Parent {
    pub fn display(self, language: Language) -> &'static str {
        match self {
            Self::Other => Field::Other,
            Self::Location => Field::Spatial,
            Self::Status => Field::Status,
            Self::Type => Field::Type,
        }
        .display(language)
    }
}

crate::enumerate! {
    pub Field(u8) {
        Other,
        Title,
        Type,
        Status,
        Date,
        Spatial,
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
    /// # use app::calendar::appointment::Field;
    /// assert_eq!(Field::Title.number(), 1);
    /// assert_eq!(Field::Note.number(), 8);
    /// ```
    pub fn number(self) -> u16 {
        u16::from(u8::from(self))
    }

    /// ```
    /// # use app::calendar::appointment::{Field, Part};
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

    /// ```
    /// # use app::{Language, calendar::appointment::Field};
    /// assert_eq!(Field::Spatial.display(Language::Ja), "場所");
    /// ```
    pub fn display(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Other, _) => "",
            (Self::Title, Language::En(_)) => "Title",
            (Self::Title, Language::Ja) => "タイトル",
            (Self::Type, Language::En(_)) => "Type",
            (Self::Type, Language::Ja) => "種別",
            (Self::Status, Language::En(_)) => "Status",
            (Self::Status, Language::Ja) => "状態",
            (Self::Date, Language::En(_)) => "Date",
            (Self::Date, Language::Ja) => "日付",
            (Self::Spatial, Language::En(_)) => "Location",
            (Self::Spatial, Language::Ja) => "場所",
            (Self::Start, Language::En(_)) => "Start",
            (Self::Start, Language::Ja) => "開始",
            (Self::End, Language::En(_)) => "End",
            (Self::End, Language::Ja) => "終了",
            (Self::Note, Language::En(_)) => "Note",
            (Self::Note, Language::Ja) => "メモ",
        }
    }

    pub fn separator(self) -> Option<char> {
        match self {
            Self::Date => Some('-'),
            Self::Start | Self::End => Some(':'),
            _ => None,
        }
    }

    /// ```
    /// # use app::calendar::appointment::Field;
    /// # use app::host::dom::{Id, Tag};
    /// let field = |n, tag, k| Id::new(&[(Tag::Dialog, 0), (Tag::Dl, 5), (Tag::Dd, n), (tag, k)]);
    /// assert_eq!(Field::Status.to_dom::<5>(), [field(3, Tag::Select, 0)]);
    /// assert_eq!(Field::Start.to_dom::<5>(), [field(6, Tag::Input, 1), field(6, Tag::Input, 2)]);
    /// ```
    pub fn to_dom<const DL_NUMBER: u16>(self) -> Vec<Id> {
        let control = |tag: dom::Tag, n: u16| {
            Id::new(&[
                (dom::Tag::Dialog, 0),
                (dom::Tag::Dl, DL_NUMBER),
                (dom::Tag::Dd, self.number()),
                (tag, n),
            ])
        };
        match self {
            Self::Type | Self::Status | Self::Spatial => vec![control(dom::Tag::Select, 0)],
            Self::Note => vec![control(dom::Tag::Textarea, 0)],
            Self::Date | Self::Start | Self::End => {
                self.parts().iter().map(|part| control(dom::Tag::Input, part.number())).collect()
            }
            Self::Title | Self::Other => vec![control(dom::Tag::Input, 0)],
        }
    }

    fn draw<const DL_NUMBER: u16>(self, value: &str) -> Vec<Command> {
        let texts: Vec<&str> = match self.separator() {
            None => vec![value],
            Some(separator) => value.split(separator).collect(),
        };
        self.to_dom::<DL_NUMBER>()
            .into_iter()
            .zip(texts)
            .map(|(id, text)| Command::SetValue { id, value: String::from(text) })
            .collect()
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
    /// # use app::calendar::appointment::{Field, Part};
    /// assert_eq!(Part::Month.name(Field::Date), "4-2");
    /// ```
    pub fn name(self, field: Field) -> String {
        format!("{}-{}", field.number(), self.number())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CardPart {
    Status,
    Time,
    Title,
    Type,
    Note,
}

impl CardPart {
    pub fn list() -> &'static [Self] {
        &[Self::Status, Self::Time, Self::Title, Self::Type, Self::Note]
    }

    /// ```
    /// # use app::calendar::appointment::CardPart;
    /// # use app::host::dom::{Id, Tag};
    /// let card = [(Tag::Main, 0), (Tag::Section, 0), (Tag::Ol, 9), (Tag::Li, 2)];
    /// let title = [card.as_slice(), &[(Tag::H3, 0)]].concat();
    /// assert_eq!(CardPart::Title.to_dom::<9>(2), Id::new(&title));
    /// ```
    pub fn to_dom<const OL_NUMBER: u16>(self, n: u16) -> Id {
        item::<OL_NUMBER>(
            n,
            match self {
                Self::Status => &[(dom::Tag::P, 1), (dom::Tag::Span, 1)],
                Self::Time => &[(dom::Tag::P, 1), (dom::Tag::Span, 2)],
                Self::Title => &[(dom::Tag::H3, 0)],
                Self::Type => &[(dom::Tag::P, 2)],
                Self::Note => &[(dom::Tag::P, 3)],
            },
        )
    }
}

fn item<const OL_NUMBER: u16>(n: u16, tail: &[(dom::Tag, u16)]) -> Id {
    let mut path = vec![
        (dom::Tag::Main, 0),
        (dom::Tag::Section, 0),
        (dom::Tag::Ol, OL_NUMBER),
        (dom::Tag::Li, n),
    ];
    path.extend_from_slice(tail);
    Id::new(&path)
}

crate::enumerate! {
    pub TagItem(u8) {
        Other,
        Parent,
        Position,
        Title,
    }
}

impl TagItem {
    pub fn display(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Other, _) => "",
            (Self::Parent, Language::En(_)) => "Kind",
            (Self::Parent, Language::Ja) => "分類",
            (Self::Position, Language::En(_)) => "Order",
            (Self::Position, Language::Ja) => "並び順",
            (Self::Title, Language::En(_)) => "Name",
            (Self::Title, Language::Ja) => "名前",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub parent:   Parent,
    pub position: u8,
    pub title:    String,
}

impl Tag {
    pub fn new(parent: Parent, position: u8, title: &str) -> Self {
        Self { parent, position, title: String::from(title) }
    }

    pub fn to_name<const OL_NUMBER: u16>(n: u16) -> Id {
        item::<OL_NUMBER>(n, &[(dom::Tag::Strong, 0)])
    }

    /// ```
    /// # use app::calendar::appointment::{Parent, Tag};
    /// # use app::host::dom::{self, Id};
    /// let option = [
    ///     (dom::Tag::Dialog, 0),
    ///     (dom::Tag::Dl, 5),
    ///     (dom::Tag::Dd, 3),
    ///     (dom::Tag::Select, 0),
    ///     (dom::Tag::Option, 2),
    /// ];
    /// assert_eq!(Tag::to_option::<5>(Parent::Status, 2), Id::new(&option));
    /// ```
    pub fn to_option<const DL_NUMBER: u16>(parent: Parent, n: u16) -> Id {
        let field = match parent {
            Parent::Location => Field::Spatial,
            Parent::Status => Field::Status,
            Parent::Type => Field::Type,
            Parent::Other => Field::Other,
        };
        Id::new(&[
            (dom::Tag::Dialog, 0),
            (dom::Tag::Dl, DL_NUMBER),
            (dom::Tag::Dd, field.number()),
            (dom::Tag::Select, 0),
            (dom::Tag::Option, n),
        ])
    }

    pub fn project(record: &Record<Self>) -> (Identifier, &str) {
        (record.head.get(), &record.title)
    }

    pub fn describe(&self, item: TagItem, language: Language) -> String {
        match item {
            TagItem::Other => String::new(),
            TagItem::Parent => String::from(self.parent.display(language)),
            TagItem::Position => self.position.to_string(),
            TagItem::Title => self.title.clone(),
        }
    }

    pub fn draw_name<const OL_NUMBER: u16>(n: u16, record: Option<&Record<Self>>) -> Command {
        let title = record.map_or("", |record| Self::project(record).1);
        Command::SetText { id: Self::to_name::<OL_NUMBER>(n), value: String::from(title) }
    }

    pub fn draw_option<const DL_NUMBER: u16>(n: u16, record: &Record<Self>) -> [Command; 2] {
        let (_, title) = Self::project(record);
        let id = Self::to_option::<DL_NUMBER>(record.parent, n);
        [
            Command::SetText { id: id.clone(), value: String::from(title) },
            Command::RemoveAttribute { id, attribute: Attribute::Hidden },
        ]
    }
}

impl Body for Tag {
    type Kind = Kind;
    const KIND: Kind = Kind::Tag;
}

impl Merge for Tag {
    type Item = TagItem;
    const CONFLICT: Kind = Kind::TagConflict;

    fn merge(
        ancestor: Option<&Self>,
        local: &Self,
        remote: &Self,
        mut choose: impl FnMut(Self::Item) -> Side,
    ) -> Self {
        Self {
            parent:   select(ancestor.map(|a| a.parent), local.parent, remote.parent, || {
                choose(Self::Item::Parent)
            }),
            position: select(ancestor.map(|a| a.position), local.position, remote.position, || {
                choose(Self::Item::Position)
            }),
            title:    select(ancestor.map(|a| &a.title), &local.title, &remote.title, || {
                choose(Self::Item::Title)
            })
            .clone(),
        }
    }
}

impl Input<'_> for Tag {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self {
            parent:   Parent::from(u8::decode(input)?),
            position: u8::decode(input)?,
            title:    String::decode(input)?,
        })
    }
}

impl Output for Tag {
    fn encode(&self, output: &mut Vec<u8>) {
        u8::from(self.parent).encode(output);
        self.position.encode(output);
        self.title.encode(output);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spatial(pub Identifier);

impl Input<'_> for Spatial {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self(Identifier::decode(input)?))
    }
}

impl Output for Spatial {
    fn encode(&self, output: &mut Vec<u8>) {
        self.0.encode(output);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub day:     Stamp,
    pub spatial: Spatial,
}

impl Cell {
    pub fn locate(
        base: Stamp,
        (day, location): (i32, u16),
        locations: &[Record<Tag>],
    ) -> Option<Self> {
        let (identifier, _) = Tag::project(locations.get(usize::from(location))?);
        Some(Self {
            day:     shift(base, Unit::Day, i64::from(day))?,
            spatial: Spatial(identifier),
        })
    }
}

impl Input<'_> for Cell {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self { day: Stamp::decode(input)?, spatial: Spatial::decode(input)? })
    }
}

impl Output for Cell {
    fn encode(&self, output: &mut Vec<u8>) {
        self.day.encode(output);
        self.spatial.encode(output);
    }
}

crate::enumerate! {
    pub AppointmentItem(u8) {
        Other,
        Place,
        Title,
        Types,
        Status,
        Note,
    }
}

impl AppointmentItem {
    pub fn display(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Other, _) => "",
            (Self::Place, Language::En(_)) => "Date and location",
            (Self::Place, Language::Ja) => "日時と場所",
            (Self::Title, _) => Field::Title.display(language),
            (Self::Types, _) => Field::Type.display(language),
            (Self::Status, _) => Field::Status.display(language),
            (Self::Note, _) => Field::Note.display(language),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Appointment {
    pub cells:  Vec<Cell>,
    pub start:  Length,
    pub end:    Length,
    pub title:  String,
    pub types:  Vec<Identifier>,
    pub status: Identifier,
    pub note:   String,
}

impl Appointment {
    pub fn new(
        cells: &[Cell],
        start: Length,
        end: Length,
        title: &str,
        types: &[Identifier],
        status: Identifier,
        note: &str,
    ) -> Self {
        Self {
            cells: cells.to_vec(),
            start,
            end,
            title: String::from(title),
            types: types.to_vec(),
            status,
            note: String::from(note),
        }
    }

    pub fn project(&self, parent: Parent) -> Vec<Identifier> {
        match parent {
            Parent::Location => self.cells.iter().map(|cell| cell.spatial.0).collect(),
            Parent::Status => vec![self.status],
            Parent::Type => self.types.clone(),
            Parent::Other => vec![],
        }
    }

    pub fn derive(&self, parent: Parent, tags: &[Record<Tag>]) -> Vec<Option<usize>> {
        self.project(parent)
            .into_iter()
            .map(|identifier| tags.iter().position(|tag| Tag::project(tag).0 == identifier))
            .collect()
    }

    pub fn format_times(&self, language: Language) -> [String; 2] {
        let day = self.cells.first().map_or(Stamp::ZERO, |cell| cell.day);
        [self.start, self.end].map(|time| {
            add(day, time).map_or_else(String::new, |stamp| {
                display(stamp, language, HOUR_MINUTE, Format::Iso)
            })
        })
    }

    pub fn describe(
        &self,
        item: AppointmentItem,
        tags: &[Record<Tag>],
        language: Language,
    ) -> String {
        let titles = |parent: Parent| -> Vec<&str> {
            self.derive(parent, tags)
                .into_iter()
                .map(|position| position.map_or("", |position| Tag::project(&tags[position]).1))
                .collect()
        };
        match item {
            AppointmentItem::Other => String::new(),
            AppointmentItem::Place => {
                let mut lines: Vec<String> = self
                    .cells
                    .iter()
                    .zip(titles(Parent::Location))
                    .map(|(cell, title)| {
                        format!("{} {title}", display(cell.day, language, YEAR_DAY, Format::Iso))
                    })
                    .collect();
                lines.push(self.format_times(language).join("–"));
                lines.join("\n")
            }
            AppointmentItem::Title => self.title.clone(),
            AppointmentItem::Types => titles(Parent::Type).join(", "),
            AppointmentItem::Status => titles(Parent::Status).join(", "),
            AppointmentItem::Note => self.note.clone(),
        }
    }

    pub fn draw_card<const OL_NUMBER: u16>(
        &self,
        n: u16,
        (base, size): ([f64; 2], [f64; 2]),
        statuses: &[Record<Tag>],
        types: &[Record<Tag>],
        disputed: bool,
        language: Language,
    ) -> Vec<Command> {
        let title = |parent: Parent, tags: &[Record<Tag>]| {
            let position = self.derive(parent, tags).first().copied().flatten();
            String::from(position.map_or("", |position| Tag::project(&tags[position]).1))
        };
        let card = item::<OL_NUMBER>(n, &[]);
        let mut commands = vec![Command::RemoveAttribute {
            id:        card.clone(),
            attribute: Attribute::Hidden,
        }];
        commands.extend(grid::draw_box(&card, base, size));
        commands.extend(CardPart::list().iter().map(|part| Command::SetText {
            id:    part.to_dom::<OL_NUMBER>(n),
            value: match part {
                CardPart::Status if disputed => {
                    format!("{} {}", dispute::display(language), title(Parent::Status, statuses))
                }
                CardPart::Status => title(Parent::Status, statuses),
                CardPart::Time => self.format_times(language).join("–"),
                CardPart::Title => self.title.clone(),
                CardPart::Type => title(Parent::Type, types),
                CardPart::Note => self.note.clone(),
            },
        }));
        commands
    }

    pub fn draw_form<const DL_NUMBER: u16>(
        &self,
        cell: usize,
        locations: &[Record<Tag>],
        statuses: &[Record<Tag>],
        types: &[Record<Tag>],
        language: Language,
    ) -> Vec<Command> {
        let option = |parent: Parent, tags: &[Record<Tag>], n: usize| {
            let position = self.derive(parent, tags).get(n).copied().flatten();
            position.map_or_else(String::new, |position| (position + 1).to_string())
        };
        let day = self
            .cells
            .get(cell)
            .map_or_else(String::new, |cell| display(cell.day, language, YEAR_DAY, Format::Iso));
        let [start, end] = self.format_times(language);
        [
            (Field::Title, self.title.clone()),
            (Field::Type, option(Parent::Type, types, 0)),
            (Field::Status, option(Parent::Status, statuses, 0)),
            (Field::Date, day),
            (Field::Spatial, option(Parent::Location, locations, cell)),
            (Field::Start, start),
            (Field::End, end),
            (Field::Note, self.note.clone()),
        ]
        .into_iter()
        .flat_map(|(field, value)| field.draw::<DL_NUMBER>(&value))
        .collect()
    }

    pub fn reveal<const DL_NUMBER: u16>(language: Language) -> Vec<Command> {
        let names = Field::list().iter().map(|field| Command::SetText {
            id:    Choice::to_name::<DL_NUMBER>(field.number()),
            value: String::from(field.display(language)),
        });
        once(Command::RemoveAttribute {
            id:        Self::to_form::<DL_NUMBER>(),
            attribute: Attribute::Hidden,
        })
        .chain(
            Field::list()
                .iter()
                .flat_map(|field| field.to_dom::<DL_NUMBER>())
                .map(|id| Command::RemoveAttribute { id, attribute: Attribute::Disabled }),
        )
        .chain(names)
        .collect()
    }

    pub fn conceal<const DL_NUMBER: u16>() -> Vec<Command> {
        once((Self::to_form::<DL_NUMBER>(), Attribute::Hidden))
            .chain(
                Field::list()
                    .iter()
                    .flat_map(|field| field.to_dom::<DL_NUMBER>())
                    .map(|id| (id, Attribute::Disabled)),
            )
            .map(|(id, attribute)| Command::SetAttribute { id, attribute, value: String::new() })
            .collect()
    }

    pub fn to_form<const DL_NUMBER: u16>() -> Id {
        Id::new(&[(dom::Tag::Dialog, 0), (dom::Tag::Dl, DL_NUMBER)])
    }

    pub fn decode_form(
        value: &str,
        clock: &Clock,
        locations: &[Record<Tag>],
        statuses: &[Record<Tag>],
        types: &[Record<Tag>],
    ) -> Result<Self, &'static str> {
        let pairs = parse_url_search_params(value);
        let read = |name: String| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.clone())
                .ok_or("入力を読み取れません")
        };
        let field = |field: Field| match field.separator() {
            None => read(format!("{}", field.number())),
            Some(separator) => field
                .parts()
                .iter()
                .map(|part| read(part.name(field)))
                .collect::<Result<Vec<_>, _>>()
                .map(|texts| texts.join(&String::from(separator))),
        };
        let selected = |tags: &[Record<Tag>], value: &str| {
            let index = value.parse::<usize>().ok()?.checked_sub(1)?;
            tags.get(index).map(|tag| Tag::project(tag).0)
        };
        let [title, r#type, status, date, location, start, end, note] = [
            Field::Title,
            Field::Type,
            Field::Status,
            Field::Date,
            Field::Spatial,
            Field::Start,
            Field::End,
            Field::Note,
        ]
        .map(field);
        let (title, r#type, status, date) = (title?, r#type?, status?, date?);
        let (location, start, end, note) = (location?, start?, end?, note?);
        let day = parse_date(&date).ok_or("日付が不正です")?;
        let start = parse_time(&start).ok_or("開始時刻が不正です")?;
        let end = parse_time(&end).ok_or("終了時刻が不正です")?;
        if start >= end || start < clock.start() || end > clock.end() {
            return Err("時間帯が不正です");
        }
        let location = selected(locations, &location).ok_or("場所が不正です")?;
        let status = selected(statuses, &status).ok_or("状態が不正です")?;
        let r#type = selected(types, &r#type).ok_or("種別が不正です")?;
        let cell = Cell { day, spatial: Spatial(location) };
        Ok(Self::new(&[cell], start, end, &title, &[r#type], status, &note))
    }

    pub fn edit(&mut self, draft: Self, locations: &[Record<Tag>]) -> Result<(), &'static str> {
        let target = *draft.cells.first().ok_or("入力を読み取れません")?;
        let location = draft.derive(Parent::Location, locations)[0].ok_or("場所が不正です")?;
        let first = self.cells.first().ok_or("予約がありません")?;
        let positions = self.derive(Parent::Location, locations);
        self.cells = match positions[0] {
            None => vec![target],
            Some(_) if positions.contains(&None) => return Err("場所が不正です"),
            Some(origin) => {
                let days = diff(first.day, target.day, Unit::Day);
                let delta = location as i32 - origin as i32;
                self.shift((days, delta), locations).ok_or("範囲外です")?.cells
            }
        };
        (self.start, self.end) = (draft.start, draft.end);
        self.title = draft.title;
        if let Some(&first) = draft.types.first() {
            match self.types.first_mut() {
                Some(head) => *head = first,
                None => self.types.push(first),
            }
        }
        self.status = draft.status;
        self.note = draft.note;
        Ok(())
    }

    pub fn shift(&self, (days, delta): (i64, i32), locations: &[Record<Tag>]) -> Option<Self> {
        let cells = self
            .cells
            .iter()
            .zip(self.derive(Parent::Location, locations))
            .map(|(cell, position)| {
                let day = shift(cell.day, Unit::Day, days)?;
                if delta == 0 {
                    return Some(Cell { day, ..*cell });
                }
                let position = u16::try_from(position? as i32 + delta).ok()?;
                Cell::locate(day, (0, position), locations)
            })
            .collect::<Option<_>>()?;
        Some(Self { cells, ..self.clone() })
    }

    pub fn locate_cells(&self, base: Stamp, locations: &[Record<Tag>]) -> Vec<Option<(i32, u16)>> {
        self.cells
            .iter()
            .zip(self.derive(Parent::Location, locations))
            .map(|(cell, position)| {
                Some((diff(base, cell.day, Unit::Day) as i32, position? as u16))
            })
            .collect()
    }

    pub fn bbox(&self, base: Stamp, grid: &Grid, locations: &[Record<Tag>]) -> Option<BBox<2>> {
        let flats: Vec<i32> = self
            .locate_cells(base, locations)
            .into_iter()
            .flatten()
            .map(|(day, location)| grid.flat(day, location))
            .collect();
        let (first, last) = (*flats.iter().min()?, *flats.iter().max()?);
        grid.bbox_flat(first, last, self.start, self.end)
    }

    pub fn move_to(
        &self,
        pressed: usize,
        (target, start): (grid::Cell, Length),
        base: Stamp,
        grid: &Grid,
        locations: &[Record<Tag>],
    ) -> Option<Self> {
        let flats: Vec<Option<i32>> = self
            .locate_cells(base, locations)
            .into_iter()
            .map(|cell| cell.map(|(day, location)| grid.flat(day, location)))
            .collect();
        let delta =
            grid.flat(i32::from(target.day), target.spatial) - flats.get(pressed).copied()??;
        let cells = flats
            .into_iter()
            .map(|flat| Cell::locate(base, grid.locate(flat? + delta), locations))
            .collect::<Option<Vec<Cell>>>()?;
        let units = grid.clock.unit(self.end) - grid.clock.unit(self.start);
        let end = grid.clock.time(grid.clock.unit(start) + units)?;
        (cells != self.cells || start != self.start).then(|| Self {
            cells,
            start,
            end,
            ..self.clone()
        })
    }

    pub fn resize(
        &self,
        columns: Option<(i32, i32)>,
        rows: Option<(i32, i32)>,
        base: Stamp,
        grid: &Grid,
        locations: &[Record<Tag>],
    ) -> Option<Self> {
        let cells = columns.and_then(|(first, last)| {
            (first..last)
                .map(|flat| Cell::locate(base, grid.locate(flat), locations))
                .collect::<Option<Vec<Cell>>>()
        });
        let time = |row: i32| grid.clock.time(f64::from(row.max(0)));
        let range = rows
            .and_then(|(first, last)| Some((time(first)?, time(last)?)))
            .filter(|(start, end)| end > start);
        let (start, end) = range.unwrap_or((self.start, self.end));
        let cells = cells.unwrap_or_else(|| self.cells.clone());
        (cells != self.cells || (start, end) != (self.start, self.end)).then(|| Self {
            cells,
            start,
            end,
            ..self.clone()
        })
    }
}

impl Body for Appointment {
    type Kind = Kind;
    const KIND: Kind = Kind::Appointment;
}

impl Merge for Appointment {
    type Item = AppointmentItem;
    const CONFLICT: Kind = Kind::AppointmentConflict;

    fn merge(
        ancestor: Option<&Self>,
        local: &Self,
        remote: &Self,
        mut choose: impl FnMut(Self::Item) -> Side,
    ) -> Self {
        fn place(appointment: &Appointment) -> (&[Cell], Length, Length) {
            (&appointment.cells, appointment.start, appointment.end)
        }
        let (cells, start, end) =
            select(ancestor.map(place), place(local), place(remote), || choose(Self::Item::Place));
        Self {
            cells: cells.to_vec(),
            start,
            end,
            title: select(ancestor.map(|a| &a.title), &local.title, &remote.title, || {
                choose(Self::Item::Title)
            })
            .clone(),
            types: select(ancestor.map(|a| &a.types), &local.types, &remote.types, || {
                choose(Self::Item::Types)
            })
            .clone(),
            status: select(ancestor.map(|a| a.status), local.status, remote.status, || {
                choose(Self::Item::Status)
            }),
            note: select(ancestor.map(|a| &a.note), &local.note, &remote.note, || {
                choose(Self::Item::Note)
            })
            .clone(),
        }
    }
}

impl Input<'_> for Appointment {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        let minutes =
            |input: &mut &[u8]| Some(Length::new(Unit::Minute, u64::from(u16::decode(input)?)));
        Some(Self {
            cells:  Vec::decode(input)?,
            start:  minutes(input)?,
            end:    minutes(input)?,
            title:  String::decode(input)?,
            types:  Vec::decode(input)?,
            status: Identifier::decode(input)?,
            note:   String::decode(input)?,
        })
    }
}

impl Output for Appointment {
    fn encode(&self, output: &mut Vec<u8>) {
        self.cells.encode(output);
        let minutes = |length: Length| {
            length.total(Unit::Minute).and_then(|m| u16::try_from(m).ok()).unwrap_or(u16::MAX)
        };
        minutes(self.start).encode(output);
        minutes(self.end).encode(output);
        self.title.encode(output);
        self.types.encode(output);
        self.status.encode(output);
        self.note.encode(output);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;
    use std::fs;

    use super::*;
    use crate::{calendar::grid::CLOCK, host::dom::html_id, time::pack};

    fn record(parent: Parent, value: u128, title: &str) -> Record<Tag> {
        let mut record = Record::new(Tag::new(parent, 0, title));
        record.head.set(Identifier::from(value.to_le_bytes()));
        record
    }

    fn day(n: i64) -> Stamp {
        shift(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), Unit::Day, n).unwrap()
    }

    fn at(hour: u64) -> Length {
        Length::new(Unit::Hour, hour)
    }

    fn appointment(cells: &[(i64, u128)]) -> Appointment {
        let cells: Vec<Cell> = cells
            .iter()
            .map(|(n, value)| Cell {
                day:     day(*n),
                spatial: Spatial(Identifier::from(value.to_le_bytes())),
            })
            .collect();
        let [status, r#type] = [5u128, 6].map(|value| Identifier::from(value.to_le_bytes()));
        Appointment::new(&cells, at(10), at(11), "t", &[r#type], status, "n")
    }

    fn locations() -> Vec<Record<Tag>> {
        (1..=4).map(|value| record(Parent::Location, value, "l")).collect()
    }

    fn id_of(command: &Command) -> Id {
        let (Command::SetText { id, .. }
        | Command::SetValue { id, .. }
        | Command::SetStyle { id, .. }
        | Command::SetAttribute { id, .. }
        | Command::RemoveAttribute { id, .. }) = command
        else {
            panic!("{command:?}");
        };
        id.clone()
    }

    fn drawn<const LOCATION: u16, const CARD: u16, const DL: u16>() -> Vec<Command> {
        let (locations, entry) = (locations(), appointment(&[(0, 1)]));
        let statuses = [record(Parent::Status, 5, "s")];
        let types = [record(Parent::Type, 6, "k")];
        let mut commands = Vec::from([Tag::draw_name::<LOCATION>(1, locations.first())]);
        for tag in [&locations[0], &statuses[0], &types[0]] {
            commands.extend(Tag::draw_option::<DL>(1, tag));
        }
        commands.extend(entry.draw_card::<CARD>(
            1,
            ([0.0; 2], [1.0; 2]),
            &statuses,
            &types,
            false,
            Language::Ja,
        ));
        commands.extend(entry.draw_form::<DL>(0, &locations, &statuses, &types, Language::Ja));
        commands.extend(Appointment::reveal::<DL>(Language::Ja));
        commands.extend(Appointment::conceal::<DL>());
        commands
    }

    #[test]
    fn every_drawn_element_is_placed_by_the_given_numbers() {
        for command in drawn::<7, 8, 9>() {
            let id = id_of(&command);
            let path: Vec<_> = id.0.iter().map(|segment| (&segment.tag, segment.n)).collect();
            assert!(
                matches!(
                    path.as_slice(),
                    [
                        (dom::Tag::Main, 0),
                        (dom::Tag::Section, 0),
                        (dom::Tag::Ol, 7),
                        (dom::Tag::Li, 1),
                        (dom::Tag::Strong, 0)
                    ] | [
                        (dom::Tag::Main, 0),
                        (dom::Tag::Section, 0),
                        (dom::Tag::Ol, 8),
                        (dom::Tag::Li, 1),
                        ..
                    ] | [(dom::Tag::Dialog, 0), (dom::Tag::Dl, 9), ..]
                ),
                "{path:?}"
            );
        }
    }

    #[test]
    fn every_drawn_element_outside_the_card_pool_exists_in_the_html() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/calendar/index.html"
        ))
        .unwrap();
        for command in drawn::<2, 4, 0>() {
            let id = id_of(&command);
            let pooled = id.0.get(2).is_some_and(|s| s.tag == dom::Tag::Ol && s.n == 4);
            let id = html_id(&id);
            assert!(pooled || html.contains(&format!("id=\"{id}\"")), "{id}");
        }
    }

    #[test]
    fn a_reference_without_its_tag_derives_nothing() {
        let entry = appointment(&[(0, 3), (0, 9)]);
        assert_eq!(entry.derive(Parent::Location, &locations()), [Some(2), None]);
        assert_eq!(entry.derive(Parent::Status, &[]), [None]);
        assert_eq!(entry.derive(Parent::Type, &[record(Parent::Type, 6, "k")]), [Some(0)]);
    }

    #[test]
    fn a_move_keeps_the_shape_and_the_duration_and_returns_nothing_when_unchanged() {
        let grid = Grid::new(7, 4, CLOCK);
        let entry = appointment(&[(0, 4), (1, 1)]);
        let move_to = |day, spatial, start| {
            let target = (grid::Cell { day, spatial }, start);
            entry.move_to(0, target, self::day(0), &grid, &locations())
        };
        assert_eq!(move_to(0, 3, at(10)), None);
        let moved = move_to(1, 0, at(12)).unwrap();
        assert_eq!(moved.cells, appointment(&[(1, 1), (1, 2)]).cells);
        assert_eq!((moved.start, moved.end), (at(12), at(13)));
    }

    #[test]
    fn a_shift_moves_every_cell_and_keeps_an_unknown_location_only_in_place() {
        let entry = appointment(&[(0, 1), (1, 9)]);
        let shifted = entry.shift((2, 0), &locations()).unwrap();
        assert_eq!(shifted.cells, appointment(&[(2, 1), (3, 9)]).cells);
        assert_eq!(entry.shift((0, 1), &locations()), None);
        let entry = appointment(&[(0, 1), (0, 3)]);
        let shifted = entry.shift((1, 1), &locations()).unwrap();
        assert_eq!(shifted.cells, appointment(&[(1, 2), (1, 4)]).cells);
        assert_eq!(entry.shift((0, 2), &locations()), None);
    }

    #[test]
    fn an_edit_with_an_unknown_location_is_rejected_unless_it_is_the_first() {
        let draft = appointment(&[(3, 2)]);
        let edited = |cells: &[(i64, u128)]| {
            let mut entry = appointment(cells);
            entry.edit(draft.clone(), &locations()).map(|()| entry.cells)
        };
        assert_eq!(edited(&[(0, 9), (0, 1)]), Ok(draft.cells.clone()));
        assert_eq!(edited(&[(0, 2), (0, 9)]), Err("場所が不正です"));
        assert_eq!(edited(&[(0, 1), (0, 4)]), Err("範囲外です"));
        assert_eq!(edited(&[(0, 1), (1, 3)]), Ok(appointment(&[(3, 2), (4, 4)]).cells));
    }

    #[test]
    fn a_resize_replaces_only_the_given_axes() {
        let grid = Grid::new(7, 4, CLOCK);
        let entry = appointment(&[(0, 1)]);
        let resize = |columns, rows| entry.resize(columns, rows, day(0), &grid, &locations());
        assert_eq!(resize(None, None), None);
        let wider = resize(Some((0, 2)), None).unwrap();
        assert_eq!(wider.cells, appointment(&[(0, 1), (0, 2)]).cells);
        assert_eq!((wider.start, wider.end), (at(10), at(11)));
        let taller = resize(None, Some((4, 12))).unwrap();
        assert_eq!(taller.cells, entry.cells);
        assert_eq!((taller.start, taller.end), (at(10), at(12)));
    }
}
