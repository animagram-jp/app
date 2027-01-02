pub mod appointment;
pub mod grid;
pub mod handler;
pub mod import;
pub mod page;

use alloc::vec::Vec;
use core::{
    clone::Clone,
    cmp::{Eq, PartialEq},
    fmt::Debug,
    iter::Iterator,
    marker::Copy,
    option::Option::{None, Some},
    primitive::{i64, str, u8, u32, u64},
    result::Result::{self, Err, Ok},
};

use arbitrary_int::{traits::Integer, u4, u5, u13};

use crate::{
    bit::Zero,
    calendar::appointment::{Appointment, Cell, Parent, Tag},
    event::store,
    file_store::FileStore,
    object::{ObjectError, Record},
    parse,
    time::{Day, Length, Month, Stamp, Unit, YEARS, Year, days_in_month},
};

pub const YEAR_DAY: (Unit, Unit) = (Unit::Year, Unit::Day);
pub const MONTH_DAY: (Unit, Unit) = (Unit::Month, Unit::Day);
pub const HOUR_MINUTE: (Unit, Unit) = (Unit::Hour, Unit::Minute);

#[derive(Debug)]
pub enum CalendarError {
    Kind(u8),
    Object(ObjectError),
}

crate::enumerate! {
    pub Kind(u8) {
        Other,
        Tag,
        Appointment,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Existing(u32),
    New(Vec<Cell>),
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
/// assert!(parse_time("9").is_none());
/// ```
pub fn parse_time(text: &str) -> Option<Length> {
    let (hour, minute) = text.split_once(':')?;
    let hour: u64 = hour.parse().ok()?;
    let minute: u64 = minute.parse().ok()?;
    if hour > 24 || minute > 59 {
        return None;
    }
    Some(Length::new(Unit::Hour, hour).with(Unit::Minute, minute))
}

/// ```
/// # use app::calendar::parse_date;
/// # use app::time::pack;
/// assert_eq!(parse_date("2026-10-02").unwrap(), pack(0, 0, 0, 0, 2, 10, 2026, 0, 0));
/// assert!(parse_date("2026/10/02").is_none());
/// assert!(parse_date("2026-02-29").is_none());
/// assert!(parse_date("2028-02-29").is_some());
/// assert!(parse_date("8191-12-31").is_some());
/// assert!(parse_date("8192-01-01").is_none());
/// ```
pub fn parse_date(text: &str) -> Option<Stamp> {
    let mut parts = text.split('-');
    let (Some(year), Some(month), Some(day), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    let year: i64 = year.parse().ok()?;
    let month: i64 = month.parse().ok()?;
    let day: i64 = day.parse().ok()?;
    if !YEARS.contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=days_in_month(year, month)).contains(&day)
    {
        return None;
    }
    let mut stamp = Stamp::ZERO;
    stamp.set(Day(u5::masked_new(day as u64)));
    stamp.set(Month(u4::masked_new(month as u64)));
    stamp.set(Year(u13::masked_new(year as u64)));
    Some(stamp)
}

#[cfg(test)]
mod tests {
    use alloc::{string::String, vec};
    use std::fs;

    use super::*;
    use crate::{
        Output,
        calendar::{appointment::Spatial, handler::Handler, import::import},
        event::store::list,
        file_store::{MemoryFile, MemoryStore},
        object::Identifier,
        time::pack,
    };

    pub(super) fn at(hour: u64, minute: u64) -> Length {
        Length::new(Unit::Hour, hour).with(Unit::Minute, minute)
    }

    fn location(value: u8, label: &str) -> Record<Tag> {
        let mut record = Record::new(Tag::new(Parent::Location, 0, label));
        record.head.set(Identifier([value; 16]));
        record
    }

    pub(super) fn sample() -> Vec<u8> {
        fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/reference/calendar.json")).unwrap()
    }

    #[test]
    fn the_stored_layout_is_frozen_for_the_store_version() {
        let mut tag = Record::new(Tag::new(Parent::Status, 3, "済"));
        tag.head.set(Identifier(1u128.to_le_bytes()));
        let cell = Cell {
            day:     pack(0, 0, 0, 0, 2, 10, 2026, 0, 0),
            spatial: Spatial(Identifier(2u128.to_le_bytes())),
        };
        let mut appointment = Record::new(Appointment::new(
            &[cell, cell],
            at(9, 30),
            at(10, 0),
            "題",
            &[Identifier(3u128.to_le_bytes())],
            Identifier(4u128.to_le_bytes()),
            "note",
        ));
        appointment.head.set(Identifier(5u128.to_le_bytes()));
        let bytes = [tag.to_bytes(), appointment.to_bytes()].concat();
        let [_, minor, major] = handler::STORE_IDENTIFIER.version.0;
        assert_eq!(
            ([major, minor], bytes.len(), crate::digest(&bytes)),
            ([0, 0], 172, 15_730_566_782_265_727_145)
        );
    }

    pub(super) fn stored(body: &[u8]) -> MemoryStore {
        let mut store = MemoryStore::new((MemoryFile::new(), MemoryFile::new())).unwrap();
        assert!(Handler::set_imported(&mut store, import(body, 0).unwrap()).unwrap());
        store
    }

    pub(super) fn imported() -> MemoryStore {
        stored(&sample())
    }

    #[test]
    fn a_record_survives_the_byte_round_trip() {
        let mut store = MemoryStore::new((MemoryFile::new(), MemoryFile::new())).unwrap();
        let (tag_key, appointment_key) = (store.issue_id(), store.issue_id());
        let mut tag = Record::new(Tag::new(Parent::Status, 7, "完了"));
        tag.head.stamp(946684800000);
        let mut appointment = Record::new(Appointment::new(
            &[
                Cell {
                    day:     pack(0, 0, 0, 0, 2, 10, 2026, 0, 0),
                    spatial: Spatial(Identifier([1; 16])),
                },
                Cell {
                    day:     pack(0, 0, 0, 0, 3, 10, 2026, 0, 0),
                    spatial: Spatial(Identifier([u8::MAX; 16])),
                },
            ],
            at(9, 30),
            at(24, 0),
            "t",
            &[Identifier([3; 16]), Identifier([5; 16])],
            Identifier([4; 16]),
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
            MemoryStore::new((MemoryFile::new(), MemoryFile::new()))
                .unwrap()
                .range(0, u32::MAX)
                .next()
                .is_none()
        );
        assert!(check(&MemoryStore::new((MemoryFile::new(), MemoryFile::new())).unwrap()).is_ok());
    }

    #[test]
    fn tags_follow_position_and_place_none_last_in_store_order() {
        let mut store = MemoryStore::new((MemoryFile::new(), MemoryFile::new())).unwrap();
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
        let valid = Cell {
            day:     pack(0, 0, 0, 0, 2, 10, 2026, 0, 0),
            spatial: Spatial(Identifier([1; 16])),
        };
        let broken = Cell {
            day:     pack(0, 0, 0, 0, 2, 13, 2026, 0, 0),
            spatial: Spatial(Identifier([2; 16])),
        };
        let mut store = MemoryStore::new((MemoryFile::new(), MemoryFile::new())).unwrap();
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
    fn a_reissued_element_id_does_not_revive_a_reference() {
        let disk = (MemoryFile::new(), MemoryFile::new());
        let mut store = MemoryStore::new(disk.clone()).unwrap();
        let (booked, gone) = (store.issue_id(), store.issue_id());
        let mut booking = Record::new(Appointment::new(
            &[Cell {
                day:     pack(1, 0, 0, 0, 0, 0, 0, 0, 0),
                spatial: Spatial(Identifier([42; 16])),
            }],
            at(10, 0),
            at(11, 0),
            "t",
            &[Identifier([3; 16])],
            Identifier([4; 16]),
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
