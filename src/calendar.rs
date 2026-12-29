pub mod appointment;
pub mod grid;
pub mod handler;
pub mod import;
pub mod page;

use alloc::{boxed::Box, string::String, vec::Vec};
use core::{
    clone::Clone,
    cmp::{Eq, PartialEq},
    fmt::Debug,
    iter::Iterator,
    marker::Copy,
    option::Option::{self, None, Some},
    primitive::{i64, str, u8, u32, u64, usize},
};

use arbitrary_int::{traits::Integer, u4, u5, u13};

use crate::{
    Language,
    bit::Zero,
    calendar::appointment::{Appointment, AppointmentItem, Cell, Parent, Tag, TagItem},
    event::store,
    file_store::FileStore,
    object::{
        Kinds, Record, Rule,
        dispute::{self, Choice, Describe, Dispute},
    },
    time::{Day, Length, Month, Stamp, Unit, YEARS, Year, days_in_month},
};

pub const YEAR_DAY: (Unit, Unit) = (Unit::Year, Unit::Day);
pub const MONTH_DAY: (Unit, Unit) = (Unit::Month, Unit::Day);
pub const HOUR_MINUTE: (Unit, Unit) = (Unit::Hour, Unit::Minute);

crate::enumerate! {
    pub Kind(u8) {
        Other,
        Tag,
        Appointment,
        TagConflict,
        AppointmentConflict,
    }
}

impl Kinds for Kind {
    type Disputed = Disputed;

    fn rule(self) -> Option<Rule> {
        Some(match self {
            Self::Tag => Rule::record::<Tag>(),
            Self::Appointment => Rule::record::<Appointment>(),
            Self::TagConflict => Rule::conflict::<Tag>(),
            Self::AppointmentConflict => Rule::conflict::<Appointment>(),
            Self::Other => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Existing(u32),
    New(Vec<Cell>),
}

impl Describe for Tag {
    fn name(&self) -> &str {
        &self.title
    }

    fn display(item: TagItem, language: Language) -> &'static str {
        item.display(language)
    }

    fn describe(&self, item: TagItem, _: &impl FileStore, language: Language) -> String {
        Tag::describe(self, item, language)
    }
}

impl Describe for Appointment {
    fn name(&self) -> &str {
        &self.title
    }

    fn display(item: AppointmentItem, language: Language) -> &'static str {
        item.display(language)
    }

    fn describe(
        &self,
        item: AppointmentItem,
        store: &impl FileStore,
        language: Language,
    ) -> String {
        let tags = store::list(store).unwrap_or_default();
        Appointment::describe(self, item, &tags, language)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Disputed {
    Tag(Box<Dispute<Tag>>),
    Appointment(Box<Dispute<Appointment>>),
}

impl dispute::Disputed for Disputed {
    fn list(store: &impl FileStore) -> Vec<Self> {
        let tags = Dispute::list(store).into_iter().map(Box::new).map(Self::Tag);
        let appointments = Dispute::list(store).into_iter().map(Box::new).map(Self::Appointment);
        tags.chain(appointments).collect()
    }

    fn settled(store: &impl FileStore) -> Vec<u32> {
        let mut settled = Dispute::<Tag>::settled(store);
        settled.extend(Dispute::<Appointment>::settled(store));
        settled
    }

    fn subject(&self) -> u32 {
        match self {
            Self::Tag(dispute) => dispute.subject(),
            Self::Appointment(dispute) => dispute.subject(),
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Tag(dispute) => dispute.name(),
            Self::Appointment(dispute) => dispute.name(),
        }
    }

    fn choices(&self, store: &impl FileStore, language: Language) -> Vec<Choice> {
        match self {
            Self::Tag(dispute) => dispute.choices(store, language),
            Self::Appointment(dispute) => dispute.choices(store, language),
        }
    }

    fn resolve(&self, store: &mut impl FileStore, chosen: &[usize], now_in_ms: u64) {
        match self {
            Self::Tag(dispute) => dispute.resolve(store, chosen, now_in_ms),
            Self::Appointment(dispute) => dispute.resolve(store, chosen, now_in_ms),
        }
    }
}

pub fn tags(store: &impl FileStore, parent: Parent) -> Vec<Record<Tag>> {
    let mut tags = store::list::<Tag>(store).unwrap_or_default();
    tags.retain(|tag| tag.parent == parent);
    tags.sort_by_key(|tag| tag.position.wrapping_sub(1));
    tags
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
    use alloc::{format, string::String, vec};
    use std::fs;

    use super::*;
    use crate::{
        Output,
        calendar::{appointment::Spatial, handler::Handler, import::import},
        desk::check,
        event::store::list,
        file_store::{MemoryHandles, MemoryStore},
        object::{Conflict, Identifier, Merged, ObjectError, dispute},
        parse,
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
    fn every_item_has_its_own_name_and_shows_its_edits() {
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        let parents = [Parent::Location, Parent::Status, Parent::Type];
        for (value, parent) in (1..).zip(parents) {
            let mut tag = Record::new(Tag::new(parent, 0, parent.display(crate::Language::Ja)));
            tag.head.set(Identifier([value; 16]));
            store.encode(value.into(), &tag);
        }
        dispute::tests::every_item_has_its_own_name_and_shows_its_edits(
            &store,
            &Tag::new(Parent::Location, 0, "a"),
            &TagItem::LIST[1..],
            |tag, item| match item {
                TagItem::Other => {}
                TagItem::Parent => tag.parent = Parent::Type,
                TagItem::Position => tag.position = 1,
                TagItem::Title => tag.title = String::from("b"),
            },
        );
        let cell = |spatial| Cell {
            day:     pack(0, 0, 0, 0, 2, 10, 2026, 0, 0),
            spatial: Spatial(Identifier([spatial; 16])),
        };
        let appointment =
            Appointment::new(&[cell(9)], at(9, 0), at(10, 0), "a", &[], Identifier::ZERO, "a");
        dispute::tests::every_item_has_its_own_name_and_shows_its_edits(
            &store,
            &appointment,
            &AppointmentItem::LIST[1..],
            |appointment, item| match item {
                AppointmentItem::Other => {}
                AppointmentItem::Coverage => appointment.cells = vec![cell(1)],
                AppointmentItem::Title => appointment.title = String::from("b"),
                AppointmentItem::Types => appointment.types = vec![Identifier([3; 16])],
                AppointmentItem::Status => appointment.status = Identifier([2; 16]),
                AppointmentItem::Note => appointment.note = String::from("b"),
            },
        );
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
            ([0, 1], 172, 15_730_566_782_265_727_145)
        );
        let chosen = Conflict {
            subject:     Identifier(5u128.to_le_bytes()),
            items:       AppointmentItem::LIST[1..].to_vec(),
            alternative: Some(appointment),
        };
        let deleted = Conflict::<Tag> {
            subject:     Identifier(1u128.to_le_bytes()),
            items:       TagItem::LIST[1..].to_vec(),
            alternative: None,
        };
        let bytes = [Record::new(chosen).to_bytes(), Record::new(deleted).to_bytes()].concat();
        assert_eq!(
            ([major, minor], bytes.len(), crate::digest(&bytes)),
            ([0, 1], 244, 979_536_995_741_491_616)
        );
    }

    pub(super) fn stored(body: &[u8]) -> MemoryStore {
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        assert!(Handler::set_imported(&mut store, import(body, 0).unwrap()).unwrap());
        store
    }

    pub(super) fn imported() -> MemoryStore {
        stored(&sample())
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
        assert!(check::<Kind>(&store).is_ok());
        let unknown = store.issue_id();
        store.set(unknown, vec![9]);
        assert!(matches!(check::<Kind>(&store), Err(ObjectError::Kind(9))));
        assert!(store.decode::<Record<Tag>>(unknown).is_none());
        for (bytes, kind) in [(Vec::from(*b"{"), Some(b'{')), (Vec::new(), None)] {
            let mut store = imported();
            store.set(1, bytes);
            match (check::<Kind>(&store), kind) {
                (Err(ObjectError::Kind(got)), Some(want)) => assert_eq!(got, want),
                (Err(ObjectError::Decode(1)), None) => {}
                (other, _) => panic!("{other:?}"),
            }
        }
        let mut store = imported();
        let truncated = store.get(1).unwrap()[..20].to_vec();
        store.set(1, truncated);
        assert!(matches!(check::<Kind>(&store), Err(ObjectError::Decode(1))));
        assert!(matches!(list::<Tag>(&store), Err(ObjectError::Decode(1))));
        assert!(
            MemoryStore::new(MemoryHandles::new()).unwrap().range(0, u32::MAX).next().is_none()
        );
        assert!(check::<Kind>(&MemoryStore::new(MemoryHandles::new()).unwrap()).is_ok());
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
        let valid = Cell {
            day:     pack(0, 0, 0, 0, 2, 10, 2026, 0, 0),
            spatial: Spatial(Identifier([1; 16])),
        };
        let broken = Cell {
            day:     pack(0, 0, 0, 0, 2, 13, 2026, 0, 0),
            spatial: Spatial(Identifier([2; 16])),
        };
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        let id = store.issue_id();
        let appointment =
            Appointment::new(&[valid, broken], at(9, 0), at(10, 0), "", &[], Identifier::ZERO, "");
        store.encode(id, &Record::new(appointment));
        assert!(store.decode::<Record<Appointment>>(id).is_none());
        assert!(matches!(check::<Kind>(&store), Err(ObjectError::Decode(k)) if k == id));
    }

    #[test]
    fn a_reissued_element_id_does_not_revive_a_reference() {
        let disk = MemoryHandles::new();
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

    fn booking() -> Record<Appointment> {
        let mut record = Record::new(Appointment::new(
            &[Cell {
                day:     pack(0, 0, 0, 0, 2, 10, 2026, 0, 0),
                spatial: Spatial(Identifier([1; 16])),
            }],
            at(9, 30),
            at(10, 0),
            "title",
            &[Identifier([3; 16])],
            Identifier([4; 16]),
            "note",
        ));
        record.head.stamp(946684800000);
        parse(&record.to_bytes()).unwrap()
    }

    fn edit(
        record: &Record<Appointment>,
        now_in_ms: u64,
        change: impl FnOnce(&mut Appointment),
    ) -> Record<Appointment> {
        let mut record = record.clone();
        change(&mut record);
        record.head.touch(now_in_ms);
        parse(&record.to_bytes()).unwrap()
    }

    fn meet(
        ancestor: Option<&Record<Appointment>>,
        local: Option<&Record<Appointment>>,
        remote: Option<&Record<Appointment>>,
    ) -> (Option<Record<Appointment>>, Option<Conflict<Appointment>>) {
        let [ancestor, local, remote] =
            [ancestor, local, remote].map(|record| record.map(Output::to_bytes));
        let merged =
            Kind::merge(ancestor.as_deref(), local.as_deref(), remote.as_deref(), LATER).unwrap();
        (
            merged.record.map(|bytes| parse(&bytes).unwrap()),
            merged
                .conflict
                .map(|bytes| parse::<Record<Conflict<Appointment>>>(&bytes).unwrap().body),
        )
    }

    fn merged(
        ancestor: Option<&Record<Appointment>>,
        local: Option<&Record<Appointment>>,
        remote: Option<&Record<Appointment>>,
    ) -> Option<Record<Appointment>> {
        meet(ancestor, local, remote).0
    }

    const EARLIER: u64 = 946684860000;
    const LATER: u64 = 946684920000;

    #[test]
    fn merge_keeps_the_edits_of_both_sides_to_different_items() {
        let ancestor = booking();
        let local = edit(&ancestor, EARLIER, |a| {
            a.title = String::from("local");
            a.status = Identifier([5; 16]);
        });
        let remote = edit(&ancestor, LATER, |a| {
            a.note = String::from("remote");
            a.types = vec![Identifier([6; 16]), Identifier([3; 16])];
        });
        let expected = edit(&ancestor, LATER, |a| {
            a.title = String::from("local");
            a.status = Identifier([5; 16]);
            a.note = String::from("remote");
            a.types = vec![Identifier([6; 16]), Identifier([3; 16])];
        });
        assert_eq!(merged(Some(&ancestor), Some(&local), Some(&remote)), Some(expected.clone()));
        assert_eq!(merged(Some(&ancestor), Some(&remote), Some(&local)), Some(expected));
    }

    #[test]
    fn merge_takes_the_side_modified_later_for_an_item_both_sides_edited() {
        let ancestor = booking();
        let earlier = edit(&ancestor, EARLIER, |a| a.title = String::from("earlier"));
        let later = edit(&ancestor, LATER, |a| a.title = String::from("later"));
        for ancestor in [Some(&ancestor), None] {
            assert_eq!(merged(ancestor, Some(&earlier), Some(&later)), Some(later.clone()));
            assert_eq!(merged(ancestor, Some(&later), Some(&earlier)), Some(later.clone()));
        }
        let other = edit(&ancestor, LATER, |a| a.title = String::from("other"));
        assert_eq!(merged(Some(&ancestor), Some(&later), Some(&other)), Some(other));
    }

    #[test]
    fn merge_takes_the_day_the_place_and_the_time_from_one_side() {
        let ancestor = booking();
        let moved = edit(&ancestor, EARLIER, |a| a.cells[0].spatial = Spatial(Identifier([2; 16])));
        let delayed = edit(&ancestor, LATER, |a| (a.start, a.end) = (at(14, 0), at(15, 0)));
        assert_eq!(merged(Some(&ancestor), Some(&moved), Some(&delayed)), Some(delayed.clone()));
        assert_eq!(merged(Some(&ancestor), Some(&delayed), Some(&moved)), Some(delayed));
    }

    #[test]
    fn merge_deletes_a_record_only_when_the_other_side_did_not_edit_it() {
        let ancestor = booking();
        let touched = edit(&ancestor, LATER, |_| {});
        let edited = edit(&ancestor, EARLIER, |a| a.note = String::from("edited"));
        for (kept, expected) in [(&ancestor, None), (&touched, None), (&edited, Some(&edited))] {
            assert_eq!(merged(Some(&ancestor), Some(kept), None), expected.cloned());
            assert_eq!(merged(Some(&ancestor), None, Some(kept)), expected.cloned());
        }
        assert_eq!(merged(Some(&ancestor), None, None), None);
    }

    #[test]
    fn merge_returns_the_remote_bytes_when_the_local_edit_adds_nothing() {
        let ancestor = booking();
        let remote = edit(&ancestor, EARLIER, |a| a.title = String::from("same"));
        let local = edit(&ancestor, LATER, |a| a.title = String::from("same"));
        assert_eq!(merged(Some(&ancestor), Some(&local), Some(&remote)), Some(remote));
    }

    #[test]
    fn merge_combines_the_items_of_a_tag() {
        let tag = |position, title| {
            let mut record = Record::new(Tag::new(Parent::Status, position, title));
            record.head.set(Identifier([1; 16]));
            record.to_bytes()
        };
        assert_eq!(
            Kind::merge(Some(&tag(1, "a")), Some(&tag(2, "a")), Some(&tag(1, "b")), LATER).unwrap(),
            Merged { record: Some(tag(2, "b")), conflict: None }
        );
    }

    #[test]
    fn merge_refuses_bytes_that_are_not_records_of_one_kind() {
        let appointment = booking().to_bytes();
        let tag = location(1, "a").to_bytes();
        let cut = &appointment[..appointment.len() - 1];
        for remote in [&tag[..], cut, &[]] {
            assert!(matches!(
                Kind::merge(None, Some(&appointment), Some(remote), LATER),
                Err(ObjectError::Merge)
            ));
        }
        assert!(matches!(Kind::merge(None, Some(&[9]), None, LATER), Err(ObjectError::Kind(9))));
        assert!(matches!(Kind::merge(None, Some(&[]), None, LATER), Err(ObjectError::Merge)));
    }

    fn rewrite(record: &Record<Appointment>, now_in_ms: u64, day: i64) -> Record<Appointment> {
        edit(record, now_in_ms, |a| {
            a.cells[0].day = pack(0, 0, 0, 0, day, 10, 2026, 0, 0);
            a.title = format!("title {day}");
            a.types = vec![Identifier([day as u8; 16])];
            a.status = Identifier([day as u8; 16]);
            a.note = format!("note {day}");
        })
    }

    #[test]
    fn a_conflict_holds_the_side_not_taken_for_every_item_both_sides_edited() {
        let ancestor = booking();
        let (earlier, later) = (rewrite(&ancestor, EARLIER, 13), rewrite(&ancestor, LATER, 14));
        for (local, remote) in [(&earlier, &later), (&later, &earlier)] {
            let (record, conflict) = meet(Some(&ancestor), Some(local), Some(remote));
            let conflict = conflict.unwrap();
            assert_eq!(record.as_ref(), Some(&later));
            assert_eq!(conflict.subject, ancestor.head.get());
            assert_eq!(conflict.items, AppointmentItem::LIST[1..]);
            assert_eq!(conflict.alternative.as_ref(), Some(&earlier));
            assert_eq!(conflict.differences(&later), AppointmentItem::LIST[1..]);
            assert_eq!(conflict.adopt(&later, AppointmentItem::LIST), Some(earlier.body.clone()));
        }
    }

    #[test]
    fn a_conflict_names_only_the_items_both_sides_edited() {
        let ancestor = booking();
        let local = edit(&ancestor, EARLIER, |a| {
            a.title = String::from("local");
            a.note = String::from("local");
        });
        let remote = edit(&ancestor, LATER, |a| {
            a.title = String::from("remote");
            a.status = Identifier([5; 16]);
        });
        let (record, conflict) = meet(Some(&ancestor), Some(&local), Some(&remote));
        let (record, conflict) = (record.unwrap(), conflict.unwrap());
        assert_eq!(conflict.items, [AppointmentItem::Title]);
        assert_eq!(conflict.differences(&record), [AppointmentItem::Title]);
        let adopted = conflict.adopt(&record, &[AppointmentItem::Title]).unwrap();
        assert_eq!((&adopted.title[..], &adopted.note[..]), ("local", "local"));
        assert_eq!(adopted.status, Identifier([5; 16]));
        assert!(conflict.differences(&adopted).is_empty());
        assert_eq!(meet(Some(&ancestor), Some(&local), Some(&ancestor)).1, None);
    }

    #[test]
    fn adopting_an_item_keeps_what_was_edited_after_the_merge() {
        let ancestor = booking();
        let (earlier, later) = (rewrite(&ancestor, EARLIER, 13), rewrite(&ancestor, LATER, 14));
        let (record, conflict) = meet(Some(&ancestor), Some(&earlier), Some(&later));
        let conflict = conflict.unwrap();
        let mut current = record.unwrap().body;
        current.note = String::from("after");
        let adopted = conflict.adopt(&current, &[AppointmentItem::Status]).unwrap();
        assert_eq!(adopted, Appointment { status: Identifier([13; 16]), ..current });
    }

    #[test]
    fn a_deletion_not_taken_is_a_conflict_without_an_alternative() {
        let ancestor = booking();
        let edited = edit(&ancestor, EARLIER, |a| a.note = String::from("edited"));
        for (local, remote) in [(Some(&edited), None), (None, Some(&edited))] {
            let conflict = meet(Some(&ancestor), local, remote).1.unwrap();
            assert_eq!(conflict.subject, ancestor.head.get());
            assert_eq!((conflict.items.len(), conflict.alternative.is_none()), (0, true));
            assert!(conflict.differences(&edited).is_empty());
            assert_eq!(conflict.adopt(&edited, AppointmentItem::LIST), None);
        }
        assert_eq!(meet(Some(&ancestor), Some(&ancestor), None), (None, None));
        assert_eq!(meet(None, Some(&edited), None), (Some(edited), None));
    }

    #[test]
    fn a_conflict_is_a_record_of_the_store_that_a_deletion_ends() {
        let ancestor = booking();
        let (earlier, later) = (rewrite(&ancestor, EARLIER, 13), rewrite(&ancestor, LATER, 14));
        let bytes = [&ancestor, &earlier, &later].map(Output::to_bytes);
        let merged = Kind::merge(Some(&bytes[0]), Some(&bytes[1]), Some(&bytes[2]), LATER).unwrap();
        let conflict = merged.conflict.unwrap();
        let again = Kind::merge(Some(&bytes[0]), Some(&bytes[1]), Some(&bytes[2]), LATER).unwrap();
        let identifier = |bytes: &[u8]| -> Identifier {
            parse::<Record<Conflict<Appointment>>>(bytes).unwrap().head.get()
        };
        assert_ne!(identifier(&conflict), Identifier::ZERO);
        assert_ne!(identifier(&conflict), identifier(&again.conflict.unwrap()));
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        let (subject, id) = (store.issue_id(), store.issue_id());
        store.set(subject, merged.record.unwrap());
        store.set(id, conflict.clone());
        assert!(check::<Kind>(&store).is_ok());
        assert_eq!(list::<Appointment>(&store).unwrap(), [later]);
        assert_eq!(list::<Conflict<Appointment>>(&store).unwrap().len(), 1);
        assert!(list::<Conflict<Tag>>(&store).unwrap().is_empty());
        for (local, remote) in [(Some(&conflict[..]), None), (None, Some(&conflict[..]))] {
            assert_eq!(
                Kind::merge(None, local, remote, LATER).unwrap(),
                Merged { record: None, conflict: None }
            );
        }
    }
}
