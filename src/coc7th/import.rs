use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use core::{
    array::from_fn,
    fmt::{self, Display, Formatter},
    iter::Iterator,
    option::Option::{self, None, Some},
    primitive::{str, u8, u16, u64},
    result::Result::{self, Err, Ok},
    slice::from_ref,
};

use serde_json::Value;

use crate::{
    En, Input, Language,
    bit::Zero,
    coc7th::investigator::{
        ArtAndCraft, Backstory, Characteristic, Fighting, Firearms, Investigator, MEMO_SLOTS, Memo,
        Occupation, Pilot, Science, Skill, SkillValue, Specialization, Specialty, Survival,
    },
    json,
    object::{Identifier, Record, new_identifier},
};

const EN: Language = Language::En(En::Gb);

#[derive(Debug)]
pub enum ImportError {
    Json(serde_json::Error),
    Root,
}

impl Display for ImportError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

pub struct Imported {
    pub investigator: Record<Investigator>,
    pub skipped:      Vec<String>,
}

pub fn import(body: &[u8], now_in_ms: u64) -> Result<Imported, ImportError> {
    let root = json::parse(body).map_err(ImportError::Json)?;
    if !root.is_object() {
        return Err(ImportError::Root);
    }
    let mut record = Record::new(Investigator::ZERO);
    record.head.stamp(now_in_ms);
    let mut skipped = Vec::new();
    let identifier = root.get("identifier").and_then(|identifier| {
        let identifier = Identifier::decode(&mut from_ref(identifier));
        if identifier.is_none() {
            skipped.push(String::from("identifier"));
        }
        identifier
    });
    record.head.set(identifier.unwrap_or_else(|| new_identifier(now_in_ms)));
    let investigator = &mut record.body;

    if let Some(profile) = root.get("Profile") {
        profile_into(investigator, profile, &mut skipped);
    }
    if let Some(characteristics) = root.get("Characteristics").and_then(Value::as_object) {
        for (key, value) in characteristics {
            match Characteristic::list().iter().find(|c| c.display(EN) == key.as_str()) {
                Some(characteristic) => match Input::decode(&mut numbers::<3>(value).as_slice()) {
                    Some(numbers) => {
                        investigator.characteristics[characteristic.index()] = numbers;
                    }
                    None => skipped.push(key.clone()),
                },
                None => skipped.push(key.clone()),
            }
        }
    }
    if let Some(secondary) = root.get("Secondary Attributes") {
        for (key, field) in [
            ("Hit Points", &mut investigator.hit_points),
            ("Magic Points", &mut investigator.magic_points),
            ("Luck", &mut investigator.luck),
            ("Sanity", &mut investigator.sanity),
            ("Move Rate", &mut investigator.move_rate),
        ] {
            read(secondary, key, field, &mut skipped);
        }
        read(secondary, "Build", &mut investigator.build, &mut skipped);
    }
    if let Some(skills) = root.get("Skills").and_then(Value::as_object) {
        for (key, value) in skills {
            let numbers = numbers::<5>(value);
            let mut input = numbers.as_slice();
            let decoded = u8::decode(&mut input).zip(SkillValue::decode(&mut input));
            if !decoded.is_some_and(|value| skill_into(investigator, key, value)) {
                skipped.push(key.clone());
            }
        }
    }
    if let Some(backstory) = root.get("Backstory").and_then(Value::as_object) {
        for (key, value) in backstory {
            let Some(text) = value.as_str() else {
                continue;
            };
            match backstory_of(key) {
                Some(_) if key == "Key Connection" => match backstory_of(text) {
                    Some(target) => investigator.key_connection = Some(target),
                    None => skipped.push(key.clone()),
                },
                Some(entry) => {
                    if let Some(index) = entry.index() {
                        investigator.backstory[index] = String::from(text);
                    }
                }
                None => skipped.push(key.clone()),
            }
        }
    }
    if let Some(notes) = root.get("Notes").and_then(Value::as_object) {
        for (key, value) in notes.iter().take(MEMO_SLOTS) {
            let body = match value {
                Value::String(text) => text.clone(),
                Value::Array(items) => {
                    items.iter().map(scenario_line).collect::<Vec<_>>().join("\n")
                }
                other => other.to_string(),
            };
            match u16::try_from(body.len()) {
                Ok(_) => investigator.memos.push(Memo { title: key.clone(), body }),
                Err(_) => skipped.push(key.clone()),
            }
        }
    }
    for key in ["Possessions", "Wealth"] {
        if root.get(key).is_some() {
            skipped.push(String::from(key));
        }
    }
    Ok(Imported { investigator: record, skipped })
}

fn profile_into(investigator: &mut Investigator, profile: &Value, skipped: &mut Vec<String>) {
    let text = |key: &str| profile.get(key).and_then(Value::as_str).map(String::from);
    investigator.name = text("Name").unwrap_or_default();
    investigator.pronunciation = text("Pronunciation").unwrap_or_default();
    if let Some(occupation) = text("Occupation") {
        let kind = Occupation::list().iter().find(|kind| kind.display(EN) == occupation).copied();
        match kind {
            Some(kind) => investigator.occupation = kind,
            None => {
                investigator.occupation = Occupation::Custom;
                investigator.occupation_name = occupation;
            }
        }
    }
    investigator.title = text("Title").unwrap_or_default();
    investigator.birthplace = text("Birthplace").unwrap_or_default();
    investigator.pronoun = text("Pronoun").unwrap_or_default();
    investigator.residence = text("Residence").unwrap_or_default();
    read(profile, "Age", &mut investigator.age, skipped);
}

fn skill_into(
    investigator: &mut Investigator,
    key: &str,
    (base, points): (u8, SkillValue),
) -> bool {
    let (name, specialization) = split_name(key);
    let skill = match name {
        "Art/Craft" => Some(Skill::ArtAndCraft),
        "Electrical Repair" => Some(Skill::ElectricalRepair),
        "Mechanical Repair" => Some(Skill::MechanicalRepair),
        "Language (Own)" => Some(Skill::LanguageOwn),
        "Language, Other" => Some(Skill::LanguageOther),
        _ => Skill::list().iter().find(|skill| skill.display(EN) == name).cloned(),
    };
    let Some(skill) = skill else {
        return false;
    };
    let blank = specialization.is_none() && points == SkillValue::ZERO;
    let spec = specialization.unwrap_or("");
    let known = |candidates: &[Specialty]| {
        candidates.iter().find(|candidate| candidate.display(EN) == spec).copied()
    };
    let specialty = match skill {
        Skill::LanguageOwn => Specialty::LanguageOwn,
        Skill::LanguageOther if blank => return true,
        Skill::LanguageOther => Specialty::LanguageOther,
        Skill::Custom => return false,
        Skill::ArtAndCraft => known(
            &ArtAndCraft::list().iter().map(|a| Specialty::ArtAndCraft(*a)).collect::<Vec<_>>(),
        )
        .unwrap_or(Specialty::ArtAndCraft(ArtAndCraft::Custom)),
        Skill::Fighting => {
            known(&Fighting::list().iter().map(|f| Specialty::Fighting(*f)).collect::<Vec<_>>())
                .unwrap_or(Specialty::Fighting(Fighting::Custom))
        }
        Skill::Firearms => {
            known(&Firearms::list().iter().map(|f| Specialty::Firearms(*f)).collect::<Vec<_>>())
                .unwrap_or(Specialty::Firearms(Firearms::Custom))
        }
        Skill::Pilot => {
            known(&Pilot::list().iter().map(|p| Specialty::Pilot(*p)).collect::<Vec<_>>())
                .unwrap_or(Specialty::Pilot(Pilot::Custom))
        }
        Skill::Science => {
            known(&Science::list().iter().map(|s| Specialty::Science(*s)).collect::<Vec<_>>())
                .unwrap_or(Specialty::Science(Science::Custom))
        }
        Skill::Survival => {
            known(&Survival::list().iter().map(|s| Specialty::Survival(*s)).collect::<Vec<_>>())
                .unwrap_or(Specialty::Survival(Survival::Custom))
        }
        plain => {
            investigator.skills[plain.index()] = points;
            return true;
        }
    };
    if !specialty.known() && blank {
        return true;
    }
    investigator.specializations.push(Specialization {
        specialty,
        name: if specialty.known() { String::new() } else { String::from(spec) },
        base: if specialty.known() { specialty.base_percent() as u8 } else { base },
        points,
    });
    true
}

fn split_name(key: &str) -> (&str, Option<&str>) {
    let trimmed = key.trim();
    match trimmed.strip_suffix(')').and_then(|head| head.rsplit_once(" (")) {
        Some((name, specialization)) if name != "Language" => (name, Some(specialization)),
        _ => (trimmed, None),
    }
}

fn backstory_of(name: &str) -> Option<Backstory> {
    if name == "Key Connection" {
        return Some(Backstory::KeyConnection(alloc::boxed::Box::new(
            Backstory::PersonalDescription,
        )));
    }
    let wanted = match name {
        "Traits" => "Trait",
        "Meaningful Locations" => "Meaningful Location",
        "Treasured Possessions" => "Treasured Possession",
        other => other,
    };
    Backstory::list().into_iter().find(|entry| entry.display(EN) == wanted)
}

fn scenario_line(item: &Value) -> String {
    let scenario = item.get("scenario").and_then(Value::as_str).unwrap_or("");
    match item.get("text").and_then(Value::as_str) {
        Some(text) => format!("{scenario}: {text}"),
        None => String::from(scenario),
    }
}

fn read<'a, T: Input<'a, Value>>(
    object: &'a Value,
    key: &str,
    field: &mut T,
    skipped: &mut Vec<String>,
) {
    let Some(value) = object.get(key).filter(|value| !value.is_null()) else {
        return;
    };
    match T::decode(&mut from_ref(value)) {
        Some(value) => *field = value,
        None => skipped.push(String::from(key)),
    }
}

fn numbers<const N: usize>(value: &Value) -> [Value; N] {
    let items = value.as_array().map_or(from_ref(value), Vec::as_slice);
    from_fn(|i| match items.get(i) {
        None | Some(Value::Null) => Value::from(0),
        Some(item) => item.clone(),
    })
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use serde_json::{json, to_vec};

    use super::*;
    use crate::{Output, Rng, parse};

    const SAMPLE: &str = r#"{
        "Profile": {
            "Name": "鏖", "Pronunciation": "じん", "Occupation": "Soldier",
            "Birthplace": "日本", "Residence": null, "Pronoun": "he/him", "Age": 39
        },
        "Characteristics": { "STR": [75, 0, 0], "EDU": [75, 5, 0] },
        "Secondary Attributes": { "Hit Points": 13, "Luck": 35, "Build": 1, "Damage Bonus": "+1D4" },
        "Skills": {
            "Dodge": [22, 48, 0, 0, 0],
            "Fighting (Sword)": [20, 60, 0, 0, 0],
            "Language, Other (English)": [1, 29, 0, 0, 0],
            "Language (Own)": [80, 0, 0, 0, 0],
            "Art/Craft": [5, 0, 0, 0, 0],
            "Art/Craft (Origami)": [5, 0, 10, 0, 0],
            "Cthulhu Mythos": [0, 0, 0, 24, 0],
            "Operate Heavy Machinery": [1, 0, 0, 0, 0]
        },
        "Possessions": [],
        "Backstory": {
            "Key Connection": "Ideology & Beliefs",
            "Ideology & Beliefs": "後悔無きように",
            "Traits": "低音声"
        },
        "Notes": {
            "Personality": "快楽殺人鬼",
            "Scenarios": [{ "scenario": "A" }, { "scenario": "B", "text": "共闘" }]
        }
    }"#;

    fn imported() -> Imported {
        import(SAMPLE.as_bytes(), 0).unwrap()
    }

    #[test]
    fn the_identifier_is_kept_and_is_issued_when_absent_or_unreadable() {
        let read = |text: &str| import(text.as_bytes(), 0).unwrap();
        let given = read(r#"{ "identifier": "01a225ea48597af5aa3b601e309f1071" }"#);
        assert_eq!(
            given.investigator.head.get::<Identifier>(),
            "01a225ea48597af5aa3b601e309f1071".parse().unwrap()
        );
        assert!(given.skipped.is_empty());
        let absent = read("{}");
        assert_ne!(absent.investigator.head.get::<Identifier>(), Identifier::ZERO);
        assert!(absent.skipped.is_empty());
        let unreadable = read(r#"{ "identifier": "0x1" }"#);
        assert_ne!(unreadable.investigator.head.get::<Identifier>(), Identifier::ZERO);
        assert_eq!(unreadable.skipped, ["identifier"]);
    }

    #[test]
    fn the_profile_is_read_into_the_sheet() {
        let sheet = imported().investigator;
        assert_eq!((sheet.name.as_str(), sheet.pronunciation.as_str()), ("鏖", "じん"));
        assert_eq!(sheet.occupation.display(EN), "Soldier");
        assert_eq!(sheet.birthplace, "日本");
        assert_eq!(sheet.pronoun, "he/him");
        assert_eq!(sheet.age, 39);
    }

    #[test]
    fn characteristics_and_secondary_attributes_are_read() {
        let sheet = imported().investigator;
        assert_eq!(Characteristic::Strength.project(&sheet), [75, 0, 0]);
        assert_eq!(Characteristic::Education.project(&sheet), [75, 5, 0]);
        assert_eq!((sheet.hit_points, sheet.luck, sheet.build), (13, 35, 1));
    }

    #[test]
    fn skills_are_placed_by_name_and_specialization() {
        let sheet = imported().investigator;
        let dodge = Skill::Dodge.project(&sheet);
        assert_eq!(dodge[0].1[1], 48);
        let mythos = Skill::CthulhuMythos.project(&sheet);
        assert_eq!(mythos[0].1, [0, 0, 0, 24, 0]);
        let fighting = Skill::Fighting.project(&sheet);
        let sword = fighting[0].0.unwrap();
        assert_eq!(sword.specialty, Specialty::Fighting(Fighting::Sword));
        assert_eq!(fighting[0].1, [20, 60, 0, 0, 0]);
        assert!(fighting[1].0.is_none());
        let other = Skill::LanguageOther.project(&sheet);
        let english = other[0].0.unwrap();
        assert_eq!((english.name.as_str(), other[0].1[1]), ("English", 29));
        let own = Skill::LanguageOwn.project(&sheet);
        assert!(own[0].0.is_none());
        assert_eq!(own[0].1[0], 80);
        let art = Skill::ArtAndCraft.project(&sheet);
        assert!(art[0].0.is_none());
        let origami = art[1].0.unwrap();
        assert_eq!((origami.name.as_str(), art[1].1[2]), ("Origami", 10));
    }

    #[test]
    fn a_number_outside_the_stored_range_is_reported_and_not_read() {
        let read = |text: &str| import(text.as_bytes(), 0).unwrap();
        let outside = read(
            r#"{
            "Profile": { "Age": 65536 },
            "Characteristics": { "STR": [-1, 0, 0], "CON": [50, 0, 32768], "SIZ": ["a", 0, 0] },
            "Secondary Attributes": {
                "Hit Points": -1, "Magic Points": 256, "Luck": 0.5, "Sanity": "a",
                "Build": 128, "Move Rate": 1e30
            },
            "Skills": {
                "Accounting": [5, 512, 0, 0, 0], "Climb": [20, 0, -1, 0, 0],
                "Dodge": [0, 0, 0, 512, 0], "Jump": [20, 0, 0, 0, -513],
                "Language (Own)": [256, 0, 0, 0, 0]
            }
        }"#,
        );
        assert_eq!(outside.investigator.body, Investigator::ZERO);
        let mut skipped = outside.skipped;
        skipped.sort();
        assert_eq!(
            skipped,
            [
                "Accounting",
                "Age",
                "Build",
                "CON",
                "Climb",
                "Dodge",
                "Hit Points",
                "Jump",
                "Language (Own)",
                "Luck",
                "Magic Points",
                "Move Rate",
                "SIZ",
                "STR",
                "Sanity",
            ]
        );
        let edge = read(
            r#"{
            "Profile": { "Age": 65535 },
            "Characteristics": { "STR": [65535, -32768, 32767], "CON": 50, "SIZ": [40, null] },
            "Secondary Attributes": { "Hit Points": 255, "Luck": null, "Build": -128 },
            "Skills": { "Accounting": [5, 511, 511, -512, 511] }
        }"#,
        );
        assert!(edge.skipped.is_empty());
        let sheet = edge.investigator;
        assert_eq!((sheet.age, sheet.hit_points, sheet.luck, sheet.build), (65535, 255, 0, -128));
        for (characteristic, numbers) in [
            (Characteristic::Strength, [65535, -32768, 32767]),
            (Characteristic::Constitution, [50, 0, 0]),
            (Characteristic::Size, [40, 0, 0]),
        ] {
            assert_eq!(characteristic.project(&sheet), numbers);
        }
        assert_eq!(Skill::Accounting.project(&sheet)[0].1, [5, 511, 511, -512, 511]);
        assert_eq!(parse::<Investigator>(&sheet.body.to_bytes()), Some(sheet.body));
    }

    #[test]
    fn unknown_entries_are_reported_and_the_rest_is_kept() {
        let skipped = imported().skipped;
        assert_eq!(skipped, Vec::from(["Operate Heavy Machinery", "Possessions"]));
    }

    #[test]
    fn backstory_and_notes_are_read() {
        let sheet = imported().investigator;
        assert_eq!(Backstory::IdeologyAndBeliefs.project(&sheet), ("後悔無きように", true));
        assert_eq!(Backstory::Trait.project(&sheet), ("低音声", false));
        assert_eq!(
            sheet.memos,
            [
                Memo { title: "Personality".to_string(), body: "快楽殺人鬼".to_string() },
                Memo { title: "Scenarios".to_string(), body: "A\nB: 共闘".to_string() },
            ]
        );
    }

    #[test]
    fn a_sheet_is_refused_or_encodes_whatever_the_lengths_are() {
        const MAX: usize = u16::MAX as usize;
        let (mut refused, mut skipped, mut kept) = (0, 0, 0);
        for seed in 0..300 {
            let mut rng = Rng::new(seed);
            let length = |rng: &mut Rng, share: usize| {
                if rng.chance(50) { rng.below(8) } else { MAX / share - 4 + rng.below(6) }
            };
            let name = "a".repeat(length(&mut rng, 1));
            let skill = format!("Science ({})", "b".repeat(length(&mut rng, 1)));
            let text = "c".repeat(length(&mut rng, 1));
            let lines: Vec<(String, Option<String>)> = (0..1 + rng.below(3))
                .map(|_| {
                    let scenario = "d".repeat(length(&mut rng, 3));
                    (scenario, rng.chance(50).then(|| "e".repeat(length(&mut rng, 3))))
                })
                .collect();
            let value = "g".repeat(length(&mut rng, 1));
            let object = json!({ "f": value });
            let document = json!({
                "Profile": { "Name": name },
                "Skills": { skill.as_str(): [1, 2, 0, 0, 0] },
                "Notes": {
                    "1": text,
                    "2": lines
                        .iter()
                        .map(|(scenario, text)| match text {
                            Some(text) => json!({ "scenario": scenario, "text": text }),
                            None => json!({ "scenario": scenario }),
                        })
                        .collect::<Vec<_>>(),
                    "3": object,
                },
            });
            let read = [name.len(), skill.len(), text.len(), value.len()]
                .into_iter()
                .chain(lines.iter().flat_map(|(scenario, text)| {
                    [scenario.len(), text.as_ref().map_or(0, String::len)]
                }))
                .all(|bytes| bytes <= MAX);
            let joined = lines
                .iter()
                .map(|(scenario, text)| match text {
                    Some(text) => format!("{scenario}: {text}"),
                    None => scenario.clone(),
                })
                .collect::<Vec<_>>()
                .join("\n");
            let memos = [("1", text), ("2", joined), ("3", object.to_string())];
            let imported = import(&to_vec(&document).unwrap(), 0);
            if !read {
                assert!(matches!(imported, Err(ImportError::Json(_))), "seed {seed}");
                refused += 1;
                continue;
            }
            let imported = imported.unwrap();
            let fit = |(_, body): &&(&str, String)| body.len() <= MAX;
            assert_eq!(
                imported.skipped,
                memos.iter().filter(|memo| !fit(memo)).map(|(title, _)| *title).collect::<Vec<_>>(),
                "seed {seed}"
            );
            let sheet = imported.investigator.body;
            assert_eq!(
                sheet.memos,
                memos
                    .iter()
                    .filter(fit)
                    .map(|(title, body)| Memo { title: title.to_string(), body: body.clone() })
                    .collect::<Vec<_>>(),
                "seed {seed}"
            );
            assert!(parse::<Investigator>(&sheet.to_bytes()) == Some(sheet.clone()), "seed {seed}");
            match sheet.memos.len() {
                3 => kept += 1,
                _ => skipped += 1,
            }
        }
        assert!(refused > 20 && skipped > 20 && kept > 20, "{refused} {skipped} {kept}");
    }

    #[test]
    fn broken_json_is_a_json_error_and_a_list_is_a_root_error() {
        assert!(matches!(import(b"{", 0), Err(ImportError::Json(_))));
        assert!(matches!(import(b"[]", 0), Err(ImportError::Root)));
    }
}
