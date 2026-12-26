use alloc::{
    collections::BTreeSet,
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::{
    iter::Iterator,
    primitive::{str, u8, u16, u32},
    result::Result::{self, Err, Ok},
};

use serde_json::{Value, json};

use crate::{
    Language, Output,
    bit::Zero,
    calendar::{
        Appointment, CalendarError, Cell, HOUR_MINUTE, Parent, Spatial, Tag, YEAR_DAY,
        format_error, parse_date, parse_time, tags,
    },
    event::store,
    file_store::FileStore,
    object::{Identifier, Record},
    time::{Format, Stamp, add, display},
};

pub fn import(store: &mut impl FileStore, body: &[u8]) -> Result<(), CalendarError> {
    let root: Value = serde_json::from_slice(body).map_err(CalendarError::Json)?;
    let page = |name: &str| field(&root, name)?.as_array().ok_or_else(|| shape(name));
    let mut staged: Vec<(u32, Vec<u8>)> = Vec::new();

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
            let position = position
                .as_u64()
                .and_then(|position| u8::try_from(position).ok())
                .ok_or_else(|| format_error("position", &position.to_string()))?;
            let id = store.issue_id();
            let mut record = Record::new(Tag::new(parent, position, title));
            record.head.set(identifier);
            staged.push((id, record.to_bytes()));
        }
    }

    for item in page("appointments")? {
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
                    day:     parse_date(text(cell, "day")?)?,
                    spatial: Spatial(self::identifier(cell, "spatial")?),
                })
            })
            .collect::<Result<Vec<_>, CalendarError>>()?;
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
            .collect::<Result<Vec<Identifier>, CalendarError>>()?;
        u16::try_from(types.len())
            .map_err(|_| format_error("type", &format!("{}", types.len())))?;
        let appointment = Appointment::new(
            &cells,
            parse_time(text(item, "start")?)?,
            parse_time(text(item, "end")?)?,
            text(item, "title")?,
            &types,
            self::identifier(item, "status")?,
            text(item, "note")?,
        );
        let id = store.issue_id();
        let mut record = Record::new(appointment);
        record.head.set(identifier);
        staged.push((id, record.to_bytes()));
    }

    for (id, bytes) in staged {
        store.set(id, bytes);
    }
    Ok(())
}

pub fn export(store: &impl FileStore) -> Result<Vec<u8>, CalendarError> {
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
            let anchor = a.cells.first().map_or(Stamp::ZERO, |c| c.day);
            let cells: Vec<Value> = a
                .cells
                .iter()
                .map(|c| json!({"day": date(c.day), "spatial": c.spatial.0.to_string()}))
                .collect();
            json!({
                "identifier": a.head.get::<Identifier>().to_string(),
                "cells": cells,
                "start": add(anchor, a.start).map_or_else(String::new, |stamp| {
                    display(stamp, Language::Ja, HOUR_MINUTE, Format::Iso)
                }),
                "end": add(anchor, a.end).map_or_else(String::new, |stamp| {
                    display(stamp, Language::Ja, HOUR_MINUTE, Format::Iso)
                }),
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

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a Value, CalendarError> {
    value.get(key).ok_or_else(|| CalendarError::Missing(String::from(key)))
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, CalendarError> {
    let text = field(value, key)?.as_str().ok_or_else(|| shape(key))?;
    u16::try_from(text.len()).map_err(|_| format_error(key, &format!("{}", text.len())))?;
    Ok(text)
}

fn identifier(value: &Value, key: &str) -> Result<Identifier, CalendarError> {
    let text = text(value, key)?;
    text.parse().map_err(|_| format_error(key, text))
}

fn shape(key: &str) -> CalendarError {
    CalendarError::Shape(String::from(key))
}

#[cfg(test)]
mod tests {
    use alloc::{format, string::String};

    use super::*;
    use crate::{
        calendar::tests::{at, imported, sample},
        event::store::{ids, list},
        file_store::{MemoryHandles, MemoryStore},
    };

    fn value(bytes: &[u8]) -> serde_json::Value {
        serde_json::from_slice(bytes).unwrap()
    }

    fn rejected(text: &str) -> bool {
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        let result = import(&mut store, text.as_bytes());
        assert!(
            store.range(0, u32::MAX).next().is_none(),
            "a rejected document left records behind"
        );
        result.is_err()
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
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        import(&mut store, bad.as_bytes()).unwrap();
        assert_eq!(value(&export(&store).unwrap()), value(bad.as_bytes()));
    }

    #[test]
    fn import_rejects_malformed_documents() {
        assert!(matches!(
            import(&mut MemoryStore::new(MemoryHandles::new()).unwrap(), b"{"),
            Err(CalendarError::Json(_))
        ));
        assert!(matches!(
            import(&mut MemoryStore::new(MemoryHandles::new()).unwrap(), b"{}"),
            Err(CalendarError::Missing(_))
        ));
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
        assert!(
            import(&mut MemoryStore::new(MemoryHandles::new()).unwrap(), fits.as_bytes()).is_ok()
        );
        assert!(rejected(&note(usize::from(u16::MAX) + 1)));
    }
}
