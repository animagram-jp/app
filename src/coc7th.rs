//! Call of Cthulhu 7th edition playing tool.
//!
//! # Rulebook
//!
//! Page numbers (`p.N`) refer to the Japanese translation of the 7th edition rulebook,
//! 『新クトゥルフ神話TRPG ルールブック』 (KADOKAWA), second printing.

pub mod handler;
pub mod import;
pub mod investigator;
pub mod page;
pub mod roll;

use alloc::string::String;
use core::{
    option::Option::{self, Some},
    primitive::str,
};

use crate::{
    Language,
    coc7th::investigator::{Investigator, InvestigatorItem},
    file_store::FileStore,
    object::{Kinds, Rule, conflict::Describe},
};

/// (count, sides, modifier)
pub type Dice = (i8, u8, i8);

pub mod dice {
    use alloc::{
        format,
        string::{String, ToString},
    };

    use rand::{RngExt as _, rand_core::UnwrapErr, rngs::SysRng};

    use super::Dice;

    pub fn display(dice: &[Dice]) -> String {
        let s = dice
            .iter()
            .map(|&(count, sides, modifier)| {
                let dice_str = if count == 0 || sides == 0 {
                    String::new()
                } else {
                    format!("{count}D{sides}")
                };
                let modifier_str = match modifier {
                    0 => String::new(),
                    m if m > 0 => format!("+{m}"),
                    m => format!("{m}"),
                };
                format!("{dice_str}{modifier_str}")
            })
            .collect::<String>();
        s.trim_start_matches('+').to_string()
    }
    pub fn roll(dice: &[Dice]) -> i32 {
        dice.iter()
            .map(|&(count, sides, modifier)| {
                let rolled = if count != 0 && sides > 0 {
                    let mut rng = UnwrapErr(SysRng);
                    let sum: i32 =
                        (0..count.unsigned_abs()).map(|_| rng.random_range(1..=sides as i32)).sum();
                    if count < 0 { -sum } else { sum }
                } else {
                    0
                };
                rolled + modifier as i32
            })
            .sum()
    }
    pub fn percent_roll(level: i8) -> u8 {
        let mut rng = UnwrapErr(SysRng);
        let ones: u8 = rng.random_range(0..=9u8);
        let offset: u8 = if ones == 0 { 1 } else { 0 };
        let rolls_count = 1 + level.unsigned_abs() as usize;
        let tens = if level > 0 {
            (0..rolls_count).map(|_| rng.random_range(0..=9u8) + offset).min().unwrap()
        } else if level < 0 {
            (0..rolls_count).map(|_| rng.random_range(0..=9u8) + offset).max().unwrap()
        } else {
            rng.random_range(0..=9u8) + offset
        };
        tens * 10 + ones
    }
}

crate::enumerate! {
    pub Kind(u8) {
        Other,
        Investigator,
        InvestigatorConflict,
    }
}

impl Kinds for Kind {
    fn rule<S: FileStore>(self) -> Option<Rule<S>> {
        Some(match self {
            Self::Investigator => Rule::record::<Investigator>(),
            Self::InvestigatorConflict => Rule::conflict::<Investigator>(),
            Self::Other => return None,
        })
    }
}

impl Describe for Investigator {
    fn name(&self) -> &str {
        &self.name
    }

    fn display(item: InvestigatorItem, language: Language) -> &'static str {
        item.display(language)
    }

    fn describe(&self, item: InvestigatorItem, _: &impl FileStore, language: Language) -> String {
        Investigator::describe(self, item, language)
    }
}

#[cfg(test)]
mod tests {
    use alloc::{format, string::String, vec, vec::Vec};

    use super::*;
    use crate::{
        Output, Rng,
        bit::Zero,
        coc7th::investigator::{
            Backstory, Characteristic, Memo, Row, Skill, Specialization, Specialty, points,
        },
        file_store::{MemoryFile, MemoryStore},
        object::{Conflict, Identifier, Merged, ObjectError, Record, conflict},
        parse,
    };

    const EARLIER: u64 = 946684860000;
    const LATER: u64 = 946684920000;

    fn sheet() -> Record<Investigator> {
        let specialization = |skill: Skill, name: &str| Specialization {
            specialty: Specialty::custom(&skill).unwrap(),
            name:      String::from(name),
            base:      5,
            points:    points(20, 0, 0, 0),
        };
        let mut record = Record::new(Investigator {
            name: String::from("鏖"),
            specializations: vec![
                specialization(Skill::Science, "a"),
                specialization(Skill::ArtAndCraft, "b"),
                specialization(Skill::Science, "c"),
            ],
            memos: vec![Memo { title: String::from("a"), body: String::from("b") }],
            ..Investigator::ZERO
        });
        record.head.set(Identifier::from(7u128.to_le_bytes()));
        record
    }

    fn rewrite(investigator: &mut Investigator, item: InvestigatorItem, value: u8) {
        let text = format!("{item:?} {value}");
        let index = |first: InvestigatorItem| item as usize - first as usize;
        match item {
            InvestigatorItem::Other => {}
            InvestigatorItem::Name => investigator.name = text,
            InvestigatorItem::Pronunciation => investigator.pronunciation = text,
            InvestigatorItem::Occupation => investigator.occupation_name = text,
            InvestigatorItem::Title => investigator.title = text,
            InvestigatorItem::Birthplace => investigator.birthplace = text,
            InvestigatorItem::Pronoun => investigator.pronoun = text,
            InvestigatorItem::Residence => investigator.residence = text,
            InvestigatorItem::Age => investigator.age = 100 + u16::from(value),
            InvestigatorItem::HitPoints => investigator.hit_points = 100 + value,
            InvestigatorItem::MagicPoints => investigator.magic_points = 100 + value,
            InvestigatorItem::Luck => investigator.luck = 100 + value,
            InvestigatorItem::Sanity => investigator.sanity = 100 + value,
            InvestigatorItem::Build => investigator.build = 100 + value as i8,
            InvestigatorItem::MoveRate => investigator.move_rate = 100 + value,
            InvestigatorItem::KeyConnection => {
                investigator.key_connection = Backstory::list().into_iter().nth(value.into());
            }
            InvestigatorItem::Memos => {
                investigator.memos.push(Memo { title: text, body: String::new() });
            }
            InvestigatorItem::Weapon => {
                investigator.weapons.push(Row([const { String::new() }; 8]));
                investigator.weapons[0].0[1] = text;
            }
            InvestigatorItem::Armor => {
                investigator.armors.push(Row([const { String::new() }; 4]));
                investigator.armors[0].0[0] = text;
            }
            InvestigatorItem::Equipment => {
                investigator.equipment.push(Row([const { String::new() }; 4]));
                investigator.equipment[0].0[3] = text;
            }
            InvestigatorItem::SpendingLevel | InvestigatorItem::Cash | InvestigatorItem::Assets => {
                investigator.wealth[index(InvestigatorItem::SpendingLevel)] = text;
            }
            _ if item as usize >= InvestigatorItem::PersonalDescription as usize => {
                investigator.backstory[index(InvestigatorItem::PersonalDescription)] = text;
            }
            _ if item as usize >= InvestigatorItem::Accounting as usize => {
                let skill = &Skill::list()[index(InvestigatorItem::Accounting)];
                let points = points(100 + i32::from(value), 0, 0, 0);
                match Specialty::custom(skill) {
                    Some(specialty) => investigator.specializations.push(Specialization {
                        specialty,
                        name: text,
                        base: value,
                        points,
                    }),
                    None => investigator.skills[skill.index()] = points,
                }
            }
            _ => {
                investigator.characteristics[index(InvestigatorItem::Strength)].1 =
                    100 + i16::from(value);
            }
        }
    }

    fn edit(
        record: &Record<Investigator>,
        now_in_ms: u64,
        items: &[InvestigatorItem],
        value: u8,
    ) -> Record<Investigator> {
        let mut edited = record.clone();
        for &item in items {
            rewrite(&mut edited, item, value);
        }
        edited.head.touch(now_in_ms);
        edited
    }

    fn meet(
        ancestor: Option<&Record<Investigator>>,
        local: Option<&Record<Investigator>>,
        remote: Option<&Record<Investigator>>,
    ) -> (Option<Record<Investigator>>, Option<Conflict<Investigator>>) {
        let bytes = [ancestor, local, remote].map(|record| record.map(Output::to_bytes));
        let [ancestor, local, remote] = bytes.each_ref().map(Option::as_deref);
        let merged = Kind::merge::<MemoryStore>(ancestor, local, remote, LATER).unwrap();
        (
            merged.record.map(|bytes| parse(&bytes).unwrap()),
            merged
                .conflict
                .map(|bytes| parse::<Record<Conflict<Investigator>>>(&bytes).unwrap().body),
        )
    }

    fn ordered(investigator: &Investigator) -> Investigator {
        let mut investigator = investigator.clone();
        investigator.specializations.sort_by_key(|s| s.specialty.skill().index());
        investigator
    }

    #[test]
    fn the_items_follow_the_lists_they_name() {
        let names = |first: InvestigatorItem, count: usize| {
            InvestigatorItem::LIST[first as usize..][..count]
                .iter()
                .map(|item| format!("{item:?}"))
                .collect::<Vec<_>>()
        };
        let characteristics: Vec<String> =
            Characteristic::list().iter().map(|c| format!("{c:?}")).collect();
        assert_eq!(names(InvestigatorItem::Strength, characteristics.len()), characteristics);
        let skills: Vec<String> = Skill::list().iter().map(|skill| format!("{skill:?}")).collect();
        assert_eq!(names(InvestigatorItem::Accounting, skills.len()), skills);
        let backstory: Vec<String> =
            Backstory::list().iter().map(|entry| format!("{entry:?}")).collect();
        assert_eq!(names(InvestigatorItem::PersonalDescription, backstory.len()), backstory);
    }

    #[test]
    fn every_item_has_its_own_name_and_shows_its_edits() {
        conflict::tests::every_item_has_its_own_name_and_shows_its_edits(
            &MemoryStore::new((MemoryFile::new(), MemoryFile::new())).unwrap(),
            &sheet().body,
            &InvestigatorItem::LIST[1..],
            |investigator, item| rewrite(investigator, item, 1),
        );
    }

    #[test]
    fn merge_keeps_every_single_edit_and_holds_every_side_not_taken() {
        let ancestor = sheet();
        for seed in 0..100 {
            let mut rng = Rng::new(seed);
            let mut edited = [vec![], vec![], vec![]];
            for &item in &InvestigatorItem::LIST[1..] {
                if let Some(side) = edited.get_mut(rng.below(4)) {
                    side.push(item);
                }
            }
            let [first, second, both] = edited;
            let earlier = edit(&edit(&ancestor, EARLIER, &first, 1), EARLIER, &both, 1);
            let later = edit(&edit(&ancestor, LATER, &second, 2), LATER, &both, 2);
            let expected = edit(&edit(&ancestor, LATER, &first, 1), LATER, &second, 2);
            let expected = edit(&expected, LATER, &both, 2);
            for (local, remote) in [(&earlier, &later), (&later, &earlier)] {
                let (record, conflict) = meet(Some(&ancestor), Some(local), Some(remote));
                let (record, conflict) = (record.unwrap(), conflict.unwrap());
                assert_eq!(record.head, expected.head, "seed {seed}");
                assert_eq!(ordered(&record), ordered(&expected), "seed {seed}");
                assert_eq!(conflict.items, both, "seed {seed}");
                assert_eq!(conflict.alternative.as_ref(), Some(&earlier), "seed {seed}");
                assert_eq!(conflict.differences(&record), both, "seed {seed}");
                let kept = conflict.adopt(&record, &[]).unwrap();
                assert_eq!(ordered(&kept), ordered(&record), "seed {seed}");
                let adopted = conflict.adopt(&record, &both).unwrap();
                let expected = edit(&edit(&ancestor, LATER, &first, 1), LATER, &second, 2);
                let expected = edit(&expected, LATER, &both, 1);
                assert_eq!(ordered(&adopted), ordered(&expected), "seed {seed}");
            }
        }
    }

    #[test]
    fn merge_returns_the_side_that_holds_every_edit_as_it_is() {
        let ancestor = sheet();
        let edited = edit(&ancestor, EARLIER, &InvestigatorItem::LIST[1..], 1);
        let mut reversed = edited.clone();
        reversed.specializations.reverse();
        for edited in [&edited, &reversed] {
            for (local, remote) in [(edited, &ancestor), (&ancestor, edited), (edited, edited)] {
                let (record, conflict) = meet(Some(&ancestor), Some(local), Some(remote));
                assert_eq!((record.as_ref(), conflict), (Some(edited), None));
            }
        }
    }

    #[test]
    fn merge_takes_the_occupation_its_name_and_its_skill_points_from_one_side() {
        let ancestor = sheet();
        let named = edit(&ancestor, EARLIER, &[InvestigatorItem::Occupation], 1);
        let mut pointed = edit(&ancestor, LATER, &[], 2);
        pointed.occupation_skill_points =
            Some((Characteristic::Education, Characteristic::Dexterity));
        let (record, conflict) = meet(Some(&ancestor), Some(&named), Some(&pointed));
        assert_eq!(record, Some(pointed));
        assert_eq!(conflict.unwrap().items, [InvestigatorItem::Occupation]);
    }

    #[test]
    fn an_edited_sheet_outlives_a_deletion_and_a_conflict_ends_with_one() {
        let ancestor = sheet();
        let edited = edit(&ancestor, EARLIER, &[InvestigatorItem::Sanity], 1);
        for (local, remote) in [(Some(&edited), None), (None, Some(&edited))] {
            let (record, conflict) = meet(Some(&ancestor), local, remote);
            assert_eq!(record.as_ref(), Some(&edited));
            assert_eq!(conflict.unwrap().alternative, None);
        }
        assert_eq!(meet(Some(&ancestor), Some(&ancestor), None), (None, None));
        let conflict = Record::new(meet(Some(&ancestor), Some(&edited), None).1.unwrap());
        assert_eq!(
            Kind::merge::<MemoryStore>(None, None, Some(&conflict.to_bytes()), LATER).unwrap(),
            Merged { record: None, conflict: None }
        );
    }

    #[test]
    fn merge_refuses_bytes_that_are_not_an_investigator() {
        let bytes = sheet().to_bytes();
        for remote in [&bytes[..bytes.len() - 1], &[]] {
            assert!(matches!(
                Kind::merge::<MemoryStore>(None, Some(&bytes), Some(remote), LATER),
                Err(ObjectError::Merge)
            ));
        }
        assert!(matches!(
            Kind::merge::<MemoryStore>(None, Some(&[9]), None, LATER),
            Err(ObjectError::Kind(9))
        ));
    }
}
