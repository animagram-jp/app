use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::{
    fmt::{self, Display, Formatter},
    iter::Iterator,
    option::Option::{self, None, Some},
    primitive::{bool, str, u8, u16, u64},
    result::Result::{self, Err, Ok},
    slice::from_ref,
};

use serde_json::{Value, json};

use crate::{
    Input, Language,
    calendar::{
        Kind, YEAR_DAY,
        appointment::{Appointment, Cell, Parent, Spatial, Tag},
        parse_date, parse_time, tags,
    },
    event::store,
    file_store::FileStore,
    object::{Identifier, ObjectError, Record, identify},
    parse,
    time::{Format, Length, Stamp, display},
};

#[derive(Debug)]
pub enum ImportError {
    Json(serde_json::Error),
    Root,
    Missing(String),
    Shape(String),
    Value { kind: String, text: String },
}

impl Display for ImportError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

pub struct Imported {
    pub tags:         Vec<Record<Tag>>,
    pub appointments: Vec<Record<Appointment>>,
}

pub fn import(body: &[u8], now_in_ms: u64) -> Result<Imported, ImportError> {
    let root: Value = serde_json::from_slice(body).map_err(ImportError::Json)?;
    if !root.is_object() {
        return Err(ImportError::Root);
    }
    let page = |name: &str| field(&root, name)?.as_array().ok_or_else(|| shape(name));
    let mut tags = Vec::new();

    let mut identifiers: BTreeSet<Identifier> = BTreeSet::new();
    for (name, parent) in
        [("locations", Parent::Location), ("statuses", Parent::Status), ("types", Parent::Type)]
    {
        for item in page(name)? {
            let (identifier, title) = (identifier(item, "identifier")?, text(item, "title")?);
            if !identifiers.insert(identifier) {
                return Err(format_error("identifier", &identifier.to_string()));
            }
            let position = field(item, "position")?;
            let position = u8::decode(&mut from_ref(position))
                .ok_or_else(|| format_error("position", &position.to_string()))?;
            let mut record = Record::new(Tag::new(parent, position, title));
            record.head.stamp(now_in_ms);
            record.head.set(identifier);
            tags.push(record);
        }
    }

    let items = page("appointments")?;
    let mut appointments = Vec::with_capacity(items.len());
    for item in items {
        let identifier = identifier(item, "identifier")?;
        if !identifiers.insert(identifier) {
            return Err(format_error("identifier", &identifier.to_string()));
        }
        let cells = field(item, "cells")?
            .as_array()
            .ok_or_else(|| shape("cells"))?
            .iter()
            .map(|cell| {
                Ok(Cell {
                    day:     day(cell, "day")?,
                    spatial: Spatial(self::identifier(cell, "spatial")?),
                })
            })
            .collect::<Result<Vec<_>, ImportError>>()?;
        u16::try_from(cells.len())
            .map_err(|_| format_error("cells", &format!("{}", cells.len())))?;
        if cells.is_empty() {
            return Err(format_error("cells", &format!("appointment {identifier}")));
        }
        let types = field(item, "type")?
            .as_array()
            .ok_or_else(|| shape("type"))?
            .iter()
            .map(|value| {
                let text = value.as_str().ok_or_else(|| shape("type"))?;
                text.parse().map_err(|_| format_error("type", text))
            })
            .collect::<Result<Vec<Identifier>, ImportError>>()?;
        u16::try_from(types.len())
            .map_err(|_| format_error("type", &format!("{}", types.len())))?;
        let appointment = Appointment::new(
            &cells,
            time(item, "start")?,
            time(item, "end")?,
            text(item, "title")?,
            &types,
            self::identifier(item, "status")?,
            text(item, "note")?,
        );
        let mut record = Record::new(appointment);
        record.head.stamp(now_in_ms);
        record.head.set(identifier);
        appointments.push(record);
    }

    Ok(Imported { tags, appointments })
}

pub fn overwrite(store: &mut impl FileStore, mut imported: Imported) -> Result<bool, ImportError> {
    let tags = imported.tags.iter().map(|tag| (tag.head.get::<Identifier>(), Some(tag.parent)));
    let appointments = imported.appointments.iter().map(|a| (a.head.get::<Identifier>(), None));
    let schemas: BTreeMap<Identifier, Option<Parent>> = tags.chain(appointments).collect();
    for (_, bytes) in store.range(0, u32::MAX) {
        let Some((identifier, schema)) = identify(bytes).and_then(|i| Some((i, *schemas.get(&i)?)))
        else {
            continue;
        };
        let agrees = match Kind::from(bytes[0]) {
            Kind::Tag => schema.is_some_and(|parent| {
                parse::<Record<Tag>>(bytes).is_none_or(|present| present.parent == parent)
            }),
            Kind::Appointment => schema.is_none(),
            Kind::Other | Kind::TagConflict | Kind::AppointmentConflict => true,
        };
        if !agrees {
            return Err(format_error("identifier", &identifier.to_string()));
        }
    }
    let tags = store::import(store, &mut imported.tags);
    let appointments = store::import(store, &mut imported.appointments);
    Ok(tags || appointments)
}

pub fn export(store: &impl FileStore) -> Result<Vec<u8>, ObjectError> {
    let date = |day: Stamp| display(day, Language::Ja, YEAR_DAY, Format::Iso);
    let page = |parent: Parent| {
        tags(store, parent)
            .iter()
            .map(|t| {
                json!({
                    "identifier": t.head.get::<Identifier>().to_string(),
                    "position": t.position,
                    "title": t.title,
                })
            })
            .collect::<Vec<_>>()
    };
    let appointments: Vec<Value> = store::list::<Appointment>(store)?
        .iter()
        .map(|a| {
            let [start, end] = a.format_times(Language::Ja);
            let cells: Vec<Value> = a
                .cells
                .iter()
                .map(|c| json!({"day": date(c.day), "spatial": c.spatial.0.to_string()}))
                .collect();
            json!({
                "identifier": a.head.get::<Identifier>().to_string(),
                "cells": cells,
                "start": start,
                "end": end,
                "title": a.title,
                "type": a.types.iter().map(|t| t.to_string()).collect::<Vec<_>>(),
                "status": a.status.to_string(),
                "note": a.note,
            })
        })
        .collect();
    let root = json!({
        "@context": {
            "dcterms": "http://purl.org/dc/terms/",
            "xsd": "http://www.w3.org/2001/XMLSchema#",
            "identifier": {
                "@id": "dcterms:identifier",
                "@type": "xsd:hexBinary"
            },
            "spatial": {
                "@id": "dcterms:spatial",
                "@type": "xsd:hexBinary"
            }
        },
        "locations": page(Parent::Location),
        "statuses": page(Parent::Status),
        "types": page(Parent::Type),
        "appointments": appointments,
    });
    Ok(serde_json::to_vec_pretty(&root).unwrap_or_default())
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value, ImportError> {
    value.get(key).ok_or_else(|| ImportError::Missing(String::from(key)))
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, ImportError> {
    let text = field(value, key)?.as_str().ok_or_else(|| shape(key))?;
    u16::try_from(text.len()).map_err(|_| format_error(key, &format!("{}", text.len())))?;
    Ok(text)
}

fn identifier(value: &Value, key: &str) -> Result<Identifier, ImportError> {
    let text = text(value, key)?;
    text.parse().map_err(|_| format_error(key, text))
}

fn day(value: &Value, key: &str) -> Result<Stamp, ImportError> {
    let text = text(value, key)?;
    parse_date(text).ok_or_else(|| format_error("day", text))
}

fn time(value: &Value, key: &str) -> Result<Length, ImportError> {
    let text = text(value, key)?;
    parse_time(text).ok_or_else(|| format_error("time", text))
}

fn shape(key: &str) -> ImportError {
    ImportError::Shape(String::from(key))
}

fn format_error(kind: &str, text: &str) -> ImportError {
    ImportError::Value { kind: String::from(kind), text: String::from(text) }
}

#[cfg(test)]
mod tests {
    use alloc::{format, string::String, vec};

    use super::*;
    use crate::{
        bit::Zero,
        calendar::tests::{at, imported, sample, stored},
        event::store::{ids, list},
        file_store::{MemoryHandles, MemoryStore},
        object::{Created, Modified},
        time::{Zone, from_unix_timestamp_in_ms},
    };

    fn value(bytes: &[u8]) -> serde_json::Value {
        serde_json::from_slice(bytes).unwrap()
    }

    fn rejected(text: &str) -> bool {
        import(text.as_bytes(), 0).is_err()
    }

    #[test]
    fn import_reads_every_page_of_the_sample_in_document_order() {
        let store = imported();
        assert_eq!(tags(&store, Parent::Location).len(), 4);
        assert_eq!(tags(&store, Parent::Status).len(), 4);
        assert_eq!(tags(&store, Parent::Type).len(), 4);
        assert_eq!(list::<Tag>(&store).unwrap().len(), 12);
        assert_eq!(list::<Appointment>(&store).unwrap().len(), 1116);
        let ids: Vec<u32> = ids::<Appointment>(&store).collect();
        assert_eq!(ids.len(), 1116);
        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
        let locations = tags(&store, Parent::Location);
        assert_eq!(
            locations.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(),
            ["Studio 1", "Studio 2", "Studio 3", "Studio 4"]
        );
        assert_eq!(store::ids::<Tag>(&store).next(), Some(1));
        assert!(
            list::<Tag>(&store)
                .unwrap()
                .iter()
                .all(|t| t.head.get::<Identifier>() != Identifier::ZERO)
        );
    }

    #[test]
    fn an_imported_record_is_created_now_and_keeps_its_identifier() {
        let now_in_ms = 946684800000;
        let imported = import(&sample(), now_in_ms).unwrap();
        let now = from_unix_timestamp_in_ms(now_in_ms as i64, Zone::ZERO);
        let heads = imported
            .tags
            .iter()
            .map(|tag| tag.head)
            .chain(imported.appointments.iter().map(|appointment| appointment.head));
        for head in heads {
            assert_eq!((head.get::<Created>().0, head.get::<Modified>().0), (now, now));
        }
        let text = String::from_utf8(sample()).unwrap();
        let first = text.split("\"identifier\": \"").nth(1).unwrap().split('"').next().unwrap();
        assert_eq!(imported.tags[0].head.get::<Identifier>(), first.parse().unwrap());
    }

    #[test]
    fn export_reproduces_the_imported_document() {
        let store = imported();
        assert_eq!(value(&export(&store).unwrap()), value(&sample()));
    }

    #[test]
    fn export_reflects_edits() {
        let mut store = imported();
        let locations = tags(&store, Parent::Location);
        let id = ids::<Appointment>(&store).next().unwrap();
        let mut first: Record<Appointment> = store.decode(id).unwrap();
        first.cells[0].spatial = Spatial(locations[3].head.get());
        first.start = at(11, 0);
        first.end = at(12, 15);
        store.encode(id, &first);
        let document = value(&export(&store).unwrap());
        let edited = &document["appointments"][0];
        assert_eq!(edited["start"], "11:00");
        assert_eq!(edited["end"], "12:15");
        assert_eq!(
            edited["cells"][0]["spatial"],
            locations[3].head.get::<Identifier>().to_string()
        );
    }

    #[test]
    fn import_accepts_a_reference_to_nothing() {
        let text = String::from_utf8(sample()).unwrap();
        let gone = |text: &str, key: &str, digit: &str| {
            let start = text.find(key).unwrap() + key.len();
            format!("{}{}{}", &text[..start], digit.repeat(32), &text[start + 32..])
        };
        let bad = gone(&text, "\"status\": \"", "e");
        let bad = gone(&bad, "\"spatial\": \"", "f");
        let store = stored(bad.as_bytes());
        assert_eq!(value(&export(&store).unwrap()), value(bad.as_bytes()));
    }

    #[test]
    fn import_rejects_malformed_documents() {
        assert!(matches!(import(b"{", 0), Err(ImportError::Json(_))));
        assert!(matches!(import(b"[]", 0), Err(ImportError::Root)));
        assert!(matches!(import(b"{}", 0), Err(ImportError::Missing(_))));
        let text = String::from_utf8(sample()).unwrap();
        assert!(rejected(&text.replacen("\"start\": \"", "\"start\": \"x", 1)));
        assert!(rejected(&text.replacen("\"identifier\": \"", "\"identifier\": \"0x", 1)));
        let identifiers: Vec<&str> = text
            .split("\"identifier\": \"")
            .skip(1)
            .map(|rest| rest.split('"').next().unwrap())
            .collect();
        assert!(rejected(&text.replacen(identifiers[1], identifiers[0], 1)));
        assert!(rejected(&text.replacen(identifiers[8], identifiers[4], 1)));
        assert!(rejected(&text.replacen("\"status\": \"", "\"status\": \"x", 1)));
        assert!(rejected(&text.replacen("\"title\": \"", "\"name\": \"", 1)));
        assert!(rejected(&text.replacen("\"position\": 1", "\"position\": 256", 1)));
        assert!(rejected(&text.replacen("\"position\": 1", "\"position\": -1", 1)));
        assert!(rejected(&text.replacen("\"position\": 1", "\"position\": \"1\"", 1)));
        assert!(rejected(&text.replacen("\"type\": [", "\"type\": [\"x\",", 1)));
        assert!(rejected(&text.replacen("\"type\": [", "\"type\": \"\", \"_\": [", 1)));
        let start = text.find("\"cells\": [").unwrap();
        let end = start + text[start..].find("],").unwrap() + 1;
        let empty = format!("{}\"cells\": []{}", &text[..start], &text[end..]);
        assert!(rejected(&empty));
        let note = |length: usize| {
            text.replacen("\"note\": \"\"", &format!("\"note\": \"{}\"", "a".repeat(length)), 1)
        };
        let fits = note(usize::from(u16::MAX));
        assert!(import(fits.as_bytes(), 0).is_ok());
        assert!(rejected(&note(usize::from(u16::MAX) + 1)));
    }

    fn document(replace: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
        let [location, status, r#type, appointment] =
            [1, 2, 3, 4].map(|n| Identifier([n; 16]).to_string());
        let mut document = serde_json::json!({
            "locations": [{ "identifier": location, "position": 1, "title": "a" }],
            "statuses": [{ "identifier": status, "position": 1, "title": "b" }],
            "types": [{ "identifier": r#type, "position": 1, "title": "c" }],
            "appointments": [{
                "identifier": appointment,
                "cells": [{ "day": "2026-10-02", "spatial": location }],
                "start": "09:00",
                "end": "10:00",
                "title": "d",
                "type": [r#type],
                "status": status,
                "note": "",
            }],
        });
        replace(&mut document);
        serde_json::to_vec(&document).unwrap()
    }

    fn pages(bytes: &[u8]) -> [serde_json::Value; 4] {
        let document = value(bytes);
        ["locations", "statuses", "types", "appointments"].map(|page| document[page].clone())
    }

    fn read(store: &mut MemoryStore, body: &[u8], now_in_ms: u64) -> Result<bool, ImportError> {
        overwrite(store, import(body, now_in_ms)?)
    }

    fn contents(store: &MemoryStore) -> Vec<(u32, Vec<u8>)> {
        store.range(0, u32::MAX).map(|(id, bytes)| (id, bytes.to_vec())).collect()
    }

    const EARLIER: u64 = 946684800000;
    const LATER: u64 = 946771200000;

    #[test]
    fn a_record_of_the_same_schema_and_identifier_is_overwritten_in_place() {
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        assert!(read(&mut store, &document(|_| {}), EARLIER).unwrap());
        let before = contents(&store);
        let body = document(|document| {
            document["types"][0]["title"] = "renamed".into();
            document["appointments"][0]["note"] = "edited".into();
        });
        assert!(read(&mut store, &body, LATER).unwrap());
        let after = contents(&store);
        assert_eq!(after.len(), 4);
        for (index, (before, after)) in before.iter().zip(&after).enumerate() {
            assert_eq!(before.0, after.0);
            assert_eq!(before.1 == after.1, index < 2);
        }
        assert_eq!(pages(&export(&store).unwrap()), pages(&body));
        let at = |now_in_ms: u64| from_unix_timestamp_in_ms(now_in_ms as i64, Zone::ZERO);
        let heads =
            [tags(&store, Parent::Type)[0].head, list::<Appointment>(&store).unwrap()[0].head];
        for head in heads {
            assert_eq!(
                (head.get::<Created>().0, head.get::<Modified>().0),
                (at(EARLIER), at(LATER))
            );
        }
    }

    #[test]
    fn a_record_of_a_new_identifier_is_added_and_an_unnamed_one_stays() {
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        read(&mut store, &document(|_| {}), EARLIER).unwrap();
        let before = contents(&store);
        let body = document(|document| {
            for page in ["locations", "statuses", "types"] {
                document[page] = serde_json::json!([]);
            }
            document["locations"] = serde_json::json!([{ "identifier": Identifier([5; 16]).to_string(), "position": 2, "title": "e" }]);
            document["appointments"][0]["identifier"] = Identifier([6; 16]).to_string().into();
        });
        assert!(read(&mut store, &body, LATER).unwrap());
        let after = contents(&store);
        assert_eq!(after[..before.len()], before);
        assert_eq!(after.len(), before.len() + 2);
        assert_eq!(tags(&store, Parent::Location).len(), 2);
        assert_eq!(list::<Appointment>(&store).unwrap().len(), 2);
    }

    #[test]
    fn a_document_already_held_changes_nothing() {
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        assert!(read(&mut store, &sample(), EARLIER).unwrap());
        store.save().unwrap();
        let before = contents(&store);
        assert!(!read(&mut store, &sample(), LATER).unwrap());
        assert_eq!(contents(&store), before);
        assert!(store.pending().is_empty());
    }

    #[test]
    fn an_identifier_held_under_another_schema_rejects_the_whole_document() {
        let swapped = [
            document(|document| {
                document["locations"][0]["identifier"] = Identifier([2; 16]).to_string().into();
                document["statuses"][0]["identifier"] = Identifier([5; 16]).to_string().into();
            }),
            document(|document| {
                document["types"][0]["identifier"] = Identifier([4; 16]).to_string().into();
                document["appointments"][0]["identifier"] = Identifier([5; 16]).to_string().into();
            }),
            document(|document| {
                document["types"] = serde_json::json!([]);
                document["appointments"][0]["identifier"] = Identifier([3; 16]).to_string().into();
            }),
        ];
        for body in swapped {
            let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
            read(&mut store, &document(|_| {}), EARLIER).unwrap();
            let before = contents(&store);
            assert!(matches!(
                read(&mut store, &body, LATER),
                Err(ImportError::Value { kind, .. }) if kind == "identifier"
            ));
            assert_eq!(contents(&store), before);
        }
    }

    #[test]
    fn a_damaged_record_is_overwritten_and_other_records_are_left_alone() {
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        read(&mut store, &document(|_| {}), EARLIER).unwrap();
        let ids: Vec<u32> = contents(&store).into_iter().map(|(id, _)| id).collect();
        for id in [ids[0], ids[3]] {
            let bytes = store.get(id).unwrap();
            let cut = bytes[..bytes.len() - 1].to_vec();
            store.set(id, cut);
        }
        let mut state = vec![u8::MAX];
        state.extend([4; 16]);
        let other = store.issue_id();
        store.set(other, state.clone());
        assert!(read(&mut store, &document(|_| {}), LATER).unwrap());
        assert_eq!(contents(&store).len(), 5);
        assert_eq!(store.get(other), Some(&state[..]));
        assert_eq!(pages(&export(&store).unwrap()), pages(&document(|_| {})));
    }
}
