pub mod grid;
pub mod handler;
pub mod import;
pub mod page;

use alloc::{string::String, vec::Vec};
use core::{
    clone::Clone,
    cmp::{Eq, PartialEq},
    fmt::Debug,
    iter::Iterator,
    marker::Copy,
    option::Option::{self, None, Some},
    primitive::{i64, str, u8, u16, u32, u64},
    result::Result::{self, Err, Ok},
};

use arbitrary_int::{traits::Integer, u4, u5, u13};

use crate::{
    Input, Output,
    bit::Zero,
    event::store,
    file_store::FileStore,
    object::{Body, Identifier, ObjectError, Record},
    parse,
    time::{Day, Length, Month, Stamp, Unit, YEARS, Year, days_in_month},
};

pub const YEAR_DAY: (Unit, Unit) = (Unit::Year, Unit::Day);
pub const MONTH_DAY: (Unit, Unit) = (Unit::Month, Unit::Day);
pub const HOUR_MINUTE: (Unit, Unit) = (Unit::Hour, Unit::Minute);

#[derive(Debug)]
pub enum CalendarError {
    Json(serde_json::Error),
    Missing(String),
    Shape(String),
    Value { kind: String, text: String },
    Kind(u8),
    Object(ObjectError),
}

impl From<ObjectError> for CalendarError {
    fn from(error: ObjectError) -> Self {
        CalendarError::Object(error)
    }
}

crate::enumerate! {
    pub Kind(u8) {
        Other,
        Tag,
        Appointment,
    }
}

crate::enumerate! {
    pub Parent(u8) {
        Other,
        Location,
        Status,
        Type,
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
}

impl Body for Tag {
    type Kind = Kind;
    const KIND: Kind = Kind::Tag;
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

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Existing(u32),
    New(Vec<Cell>),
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
}

impl Body for Appointment {
    type Kind = Kind;
    const KIND: Kind = Kind::Appointment;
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

pub fn tags(store: &impl FileStore, parent: Parent) -> Vec<Record<Tag>> {
    let mut tags = store::list::<Tag>(store).unwrap_or_default();
    tags.retain(|tag| tag.parent == parent);
    tags.sort_by_key(|tag| tag.position.wrapping_sub(1));
    tags
}

pub fn check(store: &impl FileStore) -> Result<(), CalendarError> {
    for (id, bytes) in store.range(0, u32::MAX) {
        let decoded = match bytes.first().map(|&kind| Kind::from(kind)) {
            Some(Kind::Tag) => parse::<Record<Tag>>(bytes).is_some(),
            Some(Kind::Appointment) => parse::<Record<Appointment>>(bytes).is_some(),
            Some(Kind::Other) => return Err(CalendarError::Kind(bytes[0])),
            None => false,
        };
        if !decoded {
            return Err(CalendarError::Object(ObjectError::Decode(id)));
        }
    }
    Ok(())
}

/// ```
/// # use app::calendar::parse_time;
/// # use app::time::{Length, Unit};
/// assert_eq!(parse_time("09:30").unwrap(), Length::new(Unit::Minute, 570));
/// assert_eq!(parse_time("24:00").unwrap(), Length::new(Unit::Hour, 24));
/// assert_eq!(parse_time("00:00").unwrap(), Length::ZERO);
/// assert!(parse_time("9").is_err());
/// ```
pub fn parse_time(text: &str) -> Result<Length, CalendarError> {
    let (hour, minute) = text.split_once(':').ok_or_else(|| format_error("time", text))?;
    let hour: u64 = hour.parse().map_err(|_| format_error("time", text))?;
    let minute: u64 = minute.parse().map_err(|_| format_error("time", text))?;
    if hour > 24 || minute > 59 {
        return Err(format_error("time", text));
    }
    Ok(Length::new(Unit::Hour, hour).with(Unit::Minute, minute))
}

/// ```
/// # use app::calendar::parse_date;
/// # use app::time::pack;
/// assert_eq!(parse_date("2026-10-02").unwrap(), pack(0, 0, 0, 0, 2, 10, 2026, 0, 0));
/// assert!(parse_date("2026/10/02").is_err());
/// assert!(parse_date("2026-02-29").is_err());
/// assert!(parse_date("2028-02-29").is_ok());
/// assert!(parse_date("8191-12-31").is_ok());
/// assert!(parse_date("8192-01-01").is_err());
/// ```
pub fn parse_date(text: &str) -> Result<Stamp, CalendarError> {
    let mut parts = text.split('-');
    let (Some(year), Some(month), Some(day), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(format_error("day", text));
    };
    let year: i64 = year.parse().map_err(|_| format_error("day", text))?;
    let month: i64 = month.parse().map_err(|_| format_error("day", text))?;
    let day: i64 = day.parse().map_err(|_| format_error("day", text))?;
    if !YEARS.contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=days_in_month(year, month)).contains(&day)
    {
        return Err(format_error("day", text));
    }
    let mut stamp = Stamp::ZERO;
    stamp.set(Day(u5::masked_new(day as u64)));
    stamp.set(Month(u4::masked_new(month as u64)));
    stamp.set(Year(u13::masked_new(year as u64)));
    Ok(stamp)
}

fn format_error(kind: &str, text: &str) -> CalendarError {
    CalendarError::Value { kind: String::from(kind), text: String::from(text) }
}

#[cfg(test)]
mod tests {
    use alloc::{string::String, vec};
    use std::fs;

    use super::*;
    use crate::{
        calendar::import::import,
        event::store::list,
        file_store::{MemoryHandles, MemoryStore},
        time::pack,
    };

    pub(super) fn at(hour: u64, minute: u64) -> Length {
        Length::new(Unit::Hour, hour).with(Unit::Minute, minute)
    }

    fn identifier(value: u128) -> Identifier {
        Identifier::from(value.to_le_bytes())
    }

    fn location(value: u128, label: &str) -> Record<Tag> {
        let mut record = Record::new(Tag::new(Parent::Location, 0, label));
        record.head.set(identifier(value));
        record
    }

    pub(super) fn sample() -> Vec<u8> {
        fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/reference/calendar.json")).unwrap()
    }

    #[test]
    fn the_stored_layout_is_frozen_for_the_store_version() {
        let mut tag = Record::new(Tag::new(Parent::Status, 3, "済"));
        tag.head.set(identifier(1));
        let cell =
            Cell { day: pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), spatial: Spatial(identifier(2)) };
        let mut appointment = Record::new(Appointment::new(
            &[cell, cell],
            at(9, 30),
            at(10, 0),
            "題",
            &[identifier(3)],
            identifier(4),
            "note",
        ));
        appointment.head.set(identifier(5));
        let bytes = [tag.to_bytes(), appointment.to_bytes()].concat();
        let [_, minor, major] = handler::STORE.version.0;
        assert_eq!(
            ([major, minor], bytes.len(), crate::digest(&bytes)),
            ([0, 0], 172, 15_730_566_782_265_727_145)
        );
    }

    pub(super) fn imported() -> MemoryStore {
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        import(&mut store, &sample()).unwrap();
        store
    }

    #[test]
    fn a_record_survives_the_byte_round_trip() {
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        let (tag_key, appointment_key) = (store.issue_id(), store.issue_id());
        let mut tag = Record::new(Tag::new(Parent::Status, 7, "完了"));
        tag.head.stamp(946684800000);
        let mut appointment = Record::new(Appointment::new(
            &[
                Cell {
                    day:     pack(0, 0, 0, 0, 2, 10, 2026, 0, 0),
                    spatial: Spatial(identifier(1)),
                },
                Cell {
                    day:     pack(0, 0, 0, 0, 3, 10, 2026, 0, 0),
                    spatial: Spatial(identifier(u128::MAX)),
                },
            ],
            at(9, 30),
            at(24, 0),
            "t",
            &[identifier(3), identifier(5)],
            identifier(4),
            "note\n",
        ));
        appointment.head.stamp(946684800000);
        appointment.head.touch(946684860000);
        store.encode(tag_key, &tag);
        store.encode(appointment_key, &appointment);
        assert_eq!(store.decode(tag_key), Some(tag.clone()));
        assert_eq!(store.decode(appointment_key), Some(appointment.clone()));
        assert_eq!(store.decode::<Record<Appointment>>(tag_key), None);
        assert_eq!(store.decode::<Record<Tag>>(appointment_key), None);
        assert_eq!(list::<Tag>(&store).unwrap(), [tag]);
        assert_eq!(list::<Appointment>(&store).unwrap(), [appointment]);
    }

    #[test]
    fn check_rejects_unknown_kinds_and_corrupt_records() {
        let mut store = imported();
        assert!(check(&store).is_ok());
        let unknown = store.issue_id();
        store.set(unknown, vec![9]);
        assert!(matches!(check(&store), Err(CalendarError::Kind(9))));
        assert!(store.decode::<Record<Tag>>(unknown).is_none());
        for (bytes, kind) in [(Vec::from(*b"{"), Some(b'{')), (Vec::new(), None)] {
            let mut store = imported();
            store.set(1, bytes);
            match (check(&store), kind) {
                (Err(CalendarError::Kind(got)), Some(want)) => assert_eq!(got, want),
                (Err(CalendarError::Object(ObjectError::Decode(1))), None) => {}
                (other, _) => panic!("{other:?}"),
            }
        }
        let mut store = imported();
        let truncated = store.get(1).unwrap()[..20].to_vec();
        store.set(1, truncated);
        assert!(matches!(check(&store), Err(CalendarError::Object(ObjectError::Decode(1)))));
        assert!(matches!(list::<Tag>(&store), Err(ObjectError::Decode(1))));
        assert!(
            MemoryStore::new(MemoryHandles::new()).unwrap().range(0, u32::MAX).next().is_none()
        );
        assert!(check(&MemoryStore::new(MemoryHandles::new()).unwrap()).is_ok());
    }

    #[test]
    fn tags_follow_position_and_place_none_last_in_store_order() {
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        for (position, title) in [(2, "a"), (0, "b"), (u8::MAX, "c"), (1, "d"), (2, "e"), (0, "f")]
        {
            let id = store.issue_id();
            store.encode(id, &Record::new(Tag::new(Parent::Status, position, title)));
        }
        let id = store.issue_id();
        store.encode(id, &Record::new(Tag::new(Parent::Type, 0, "f")));
        let titles: Vec<String> =
            tags(&store, Parent::Status).into_iter().map(|t| t.body.title).collect();
        assert_eq!(titles, ["d", "a", "e", "c", "b", "f"]);
    }

    #[test]
    fn a_broken_place_rejects_the_whole_record() {
        let valid =
            Cell { day: pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), spatial: Spatial(identifier(1)) };
        let broken =
            Cell { day: pack(0, 0, 0, 0, 2, 13, 2026, 0, 0), spatial: Spatial(identifier(2)) };
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        let id = store.issue_id();
        let appointment =
            Appointment::new(&[valid, broken], at(9, 0), at(10, 0), "", &[], Identifier::ZERO, "");
        store.encode(id, &Record::new(appointment));
        assert!(store.decode::<Record<Appointment>>(id).is_none());
        assert!(
            matches!(check(&store), Err(CalendarError::Object(ObjectError::Decode(k))) if k == id)
        );
    }

    #[test]
    fn a_reissued_store_id_does_not_revive_a_reference() {
        let disk = MemoryHandles::new();
        let mut store = MemoryStore::new(disk.clone()).unwrap();
        let (booked, gone) = (store.issue_id(), store.issue_id());
        let mut booking = Record::new(Appointment::new(
            &[Cell { day: pack(1, 0, 0, 0, 0, 0, 0, 0, 0), spatial: Spatial(identifier(42)) }],
            at(10, 0),
            at(11, 0),
            "t",
            &[identifier(3)],
            identifier(4),
            "",
        ));
        booking.head.stamp(0);
        store.encode(booked, &booking);
        store.encode(gone, &location(42, "gone"));
        store.save().unwrap();

        store.delete(gone);
        store.save().unwrap();
        let mut reopened = MemoryStore::new(disk).unwrap();
        let id = reopened.issue_id();
        assert_eq!(id, gone, "the id of the deleted record is issued again");
        reopened.encode(id, &location(43, "new"));

        let locations = tags(&reopened, Parent::Location);
        let cell = list::<Appointment>(&reopened).unwrap()[0].cells[0];
        assert_eq!(locations.len(), 1);
        assert!(locations.iter().all(|r| r.head.get::<Identifier>() != cell.spatial.0));
        assert_eq!(reopened.decode(booked), Some(booking));
    }
}
