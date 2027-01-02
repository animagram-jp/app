use alloc::{borrow::Cow, boxed::Box, format, string::String, vec, vec::Vec};
use core::{
    array::from_fn,
    clone::Clone,
    cmp::{Eq, PartialEq},
    fmt::Debug,
    iter::{Iterator, once},
    marker::Copy,
    mem::replace,
    option::Option::{self, None, Some},
    primitive::{bool, f64, i8, i16, i32, i64, str, u8, u16, usize},
    slice::from_ref,
};

use arbitrary_int::{i10, u9};

use crate::{
    Input, Language, Output,
    bit::{self, Zero},
    coc7th::{Dice, Kind, dice},
    host::{
        Attribute, Command,
        dom::{Id, Tag},
    },
    object::{Body, Created, Merge, Modified, Record, Side, conflict, select},
    take,
    time::{self, Format, Stamp, Unit},
};

pub const SKILL_COUNT: usize = 47;
pub const BACKSTORY_COUNT: usize = 10;
pub const MEMO_SLOTS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Profile,
    Characteristic,
    SecondaryAttribute,
    Skill,
    Possession,
    Backstory,
    Memo,
}

impl Section {
    pub const fn number(&self) -> u16 {
        match self {
            Self::Profile => 10,
            Self::Characteristic => 20,
            Self::SecondaryAttribute => 30,
            Self::Skill => 40,
            Self::Possession => 150,
            Self::Backstory => 160,
            Self::Memo => 170,
        }
    }

    pub fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Profile, Language::En(_)) => "Profile",
            (Self::Profile, Language::Ja) => "プロフィール",
            (Self::Characteristic, Language::En(_)) => "Characteristics",
            (Self::Characteristic, Language::Ja) => "能力値",
            (Self::SecondaryAttribute, Language::En(_)) => "Secondary Attributes",
            (Self::SecondaryAttribute, Language::Ja) => "ほかの属性",
            (Self::Skill, Language::En(_)) => "Skills",
            (Self::Skill, Language::Ja) => "技能",
            (Self::Possession, Language::En(_)) => "Gear & Possessions",
            (Self::Possession, Language::Ja) => "装備と所持品",
            (Self::Backstory, Language::En(_)) => "Backstory",
            (Self::Backstory, Language::Ja) => "バックストーリー",
            (Self::Memo, Language::En(_)) => "Memo",
            (Self::Memo, Language::Ja) => "メモ",
        }
    }

    pub fn list() -> &'static [Section] {
        &[
            Self::Profile,
            Self::Characteristic,
            Self::SecondaryAttribute,
            Self::Skill,
            Self::Possession,
            Self::Backstory,
            Self::Memo,
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Profile {
    Created,
    Modified,
    Name,
    Birthplace,
    Pronoun,
    Occupation,
    Residence,
    Age,
}

impl Profile {
    pub fn numbers(&self) -> &'static [u16] {
        const BASE: u16 = Section::Profile.number();
        match self {
            Self::Created => &[BASE],
            Self::Modified => &[BASE + 1],
            Self::Name => &[BASE + 2, BASE + 3],
            Self::Birthplace => &[BASE + 4],
            Self::Pronoun => &[BASE + 5],
            Self::Occupation => &[BASE + 6, BASE + 7],
            Self::Residence => &[BASE + 8],
            Self::Age => &[BASE + 9],
        }
    }

    pub fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Created, Language::En(_)) => "Created",
            (Self::Created, Language::Ja) => "作成日",
            (Self::Modified, Language::En(_)) => "Modified",
            (Self::Modified, Language::Ja) => "更新日",
            (Self::Name, Language::En(_)) => "Name",
            (Self::Name, Language::Ja) => "名前",
            (Self::Birthplace, Language::En(_)) => "Birthplace",
            (Self::Birthplace, Language::Ja) => "出身",
            (Self::Pronoun, Language::En(_)) => "Pronoun",
            (Self::Pronoun, Language::Ja) => "性別",
            (Self::Occupation, Language::En(_)) => "Occupation",
            (Self::Occupation, Language::Ja) => "職業",
            (Self::Residence, Language::En(_)) => "Residence",
            (Self::Residence, Language::Ja) => "住所",
            (Self::Age, Language::En(_)) => "Age",
            (Self::Age, Language::Ja) => "年齢",
        }
    }

    pub fn list() -> &'static [Self] {
        &[
            Self::Created,
            Self::Modified,
            Self::Name,
            Self::Birthplace,
            Self::Pronoun,
            Self::Occupation,
            Self::Residence,
            Self::Age,
        ]
    }
}

/// [Rulebook](super#rulebook) p.38
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occupation {
    Activist = 1,
    Antiquarian,
    Artist,
    Athlete,
    Author,
    Clergy,
    Criminal,
    Dilettante,
    Doctor,
    Drifter,
    Engineer,
    Entertainer,
    Farmer,
    Hacker,
    Journalist,
    Lawyer,
    Librarian,
    MilitaryOfficer,
    Missionary,
    Musician,
    Parapsychologist,
    Pilot,
    Police,
    PoliceDetective,
    PrivateInvestigator,
    Professor,
    Soldier,
    TribeMember,
    Custom,
}

impl Occupation {
    pub fn detect(kind_id: u8) -> Self {
        match kind_id {
            1 => Self::Activist,
            2 => Self::Antiquarian,
            3 => Self::Artist,
            4 => Self::Athlete,
            5 => Self::Author,
            6 => Self::Clergy,
            7 => Self::Criminal,
            8 => Self::Dilettante,
            9 => Self::Doctor,
            10 => Self::Drifter,
            11 => Self::Engineer,
            12 => Self::Entertainer,
            13 => Self::Farmer,
            14 => Self::Hacker,
            15 => Self::Journalist,
            16 => Self::Lawyer,
            17 => Self::Librarian,
            18 => Self::MilitaryOfficer,
            19 => Self::Missionary,
            20 => Self::Musician,
            21 => Self::Parapsychologist,
            22 => Self::Pilot,
            23 => Self::Police,
            24 => Self::PoliceDetective,
            25 => Self::PrivateInvestigator,
            26 => Self::Professor,
            27 => Self::Soldier,
            28 => Self::TribeMember,
            _ => Self::Custom,
        }
    }

    pub fn id(&self) -> u8 {
        *self as u8
    }

    fn name(self, custom: &str, language: Language) -> &str {
        match self {
            Self::Custom => custom,
            occupation => occupation.display(language),
        }
    }

    pub fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Activist, Language::En(_)) => "Activist",
            (Self::Activist, Language::Ja) => "活動家",
            (Self::Antiquarian, Language::En(_)) => "Antiquarian",
            (Self::Antiquarian, Language::Ja) => "古物研究家",
            (Self::Artist, Language::En(_)) => "Artist",
            (Self::Artist, Language::Ja) => "芸術家",
            (Self::Athlete, Language::En(_)) => "Athlete",
            (Self::Athlete, Language::Ja) => "スポーツ選手",
            (Self::Author, Language::En(_)) => "Author",
            (Self::Author, Language::Ja) => "作家",
            (Self::Clergy, Language::En(_)) => "Clergy",
            (Self::Clergy, Language::Ja) => "聖職者",
            (Self::Criminal, Language::En(_)) => "Criminal",
            (Self::Criminal, Language::Ja) => "犯罪者",
            (Self::PoliceDetective, Language::En(_)) => "Police Detective",
            (Self::PoliceDetective, Language::Ja) => "刑事",
            (Self::Dilettante, Language::En(_)) => "Dilettante",
            (Self::Dilettante, Language::Ja) => "ディレッタント",
            (Self::Doctor, Language::En(_)) => "Doctor",
            (Self::Doctor, Language::Ja) => "医師",
            (Self::Drifter, Language::En(_)) => "Drifter",
            (Self::Drifter, Language::Ja) => "放浪者",
            (Self::Engineer, Language::En(_)) => "Engineer",
            (Self::Engineer, Language::Ja) => "技術者",
            (Self::Entertainer, Language::En(_)) => "Entertainer",
            (Self::Entertainer, Language::Ja) => "エンターテイナー",
            (Self::Farmer, Language::En(_)) => "Farmer",
            (Self::Farmer, Language::Ja) => "農民",
            (Self::Hacker, Language::En(_)) => "Hacker",
            (Self::Hacker, Language::Ja) => "ハッカー",
            (Self::Journalist, Language::En(_)) => "Journalist",
            (Self::Journalist, Language::Ja) => "ジャーナリスト",
            (Self::Lawyer, Language::En(_)) => "Lawyer",
            (Self::Lawyer, Language::Ja) => "弁護士",
            (Self::Librarian, Language::En(_)) => "Librarian",
            (Self::Librarian, Language::Ja) => "司書",
            (Self::MilitaryOfficer, Language::En(_)) => "Military Officer",
            (Self::MilitaryOfficer, Language::Ja) => "士官",
            (Self::Missionary, Language::En(_)) => "Missionary",
            (Self::Missionary, Language::Ja) => "伝道者",
            (Self::Musician, Language::En(_)) => "Musician",
            (Self::Musician, Language::Ja) => "ミュージシャン",
            (Self::Parapsychologist, Language::En(_)) => "Parapsychologist",
            (Self::Parapsychologist, Language::Ja) => "超心理学者",
            (Self::Pilot, Language::En(_)) => "Pilot",
            (Self::Pilot, Language::Ja) => "パイロット",
            (Self::Police, Language::En(_)) => "Police",
            (Self::Police, Language::Ja) => "警察官",
            (Self::PrivateInvestigator, Language::En(_)) => "Private Investigator",
            (Self::PrivateInvestigator, Language::Ja) => "私立探偵",
            (Self::Professor, Language::En(_)) => "Professor",
            (Self::Professor, Language::Ja) => "教授",
            (Self::Soldier, Language::En(_)) => "Soldier",
            (Self::Soldier, Language::Ja) => "兵士",
            (Self::TribeMember, Language::En(_)) => "Tribe Member",
            (Self::TribeMember, Language::Ja) => "トライブ・メンバー",
            (Self::Custom, _) => "",
        }
    }

    pub fn list() -> &'static [Self] {
        &[
            Self::Activist,
            Self::Antiquarian,
            Self::Artist,
            Self::Athlete,
            Self::Author,
            Self::Clergy,
            Self::Criminal,
            Self::PoliceDetective,
            Self::Dilettante,
            Self::Doctor,
            Self::Drifter,
            Self::Engineer,
            Self::Entertainer,
            Self::Farmer,
            Self::Hacker,
            Self::Journalist,
            Self::Lawyer,
            Self::Librarian,
            Self::MilitaryOfficer,
            Self::Missionary,
            Self::Musician,
            Self::Parapsychologist,
            Self::Pilot,
            Self::Police,
            Self::PrivateInvestigator,
            Self::Professor,
            Self::Soldier,
            Self::TribeMember,
            Self::Custom,
        ]
    }
}

/// [Rulebook](super#rulebook) p.28
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Characteristic {
    // Characteristic {initial: u16, change: i16, modifier: i16}
    Strength = 1,
    Constitution,
    Size,
    Dexterity,
    Appearance,
    Intelligence,
    Power,
    Education,
}

impl Characteristic {
    pub fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Strength, _) => "STR",
            (Self::Constitution, _) => "CON",
            (Self::Size, _) => "SIZ",
            (Self::Dexterity, _) => "DEX",
            (Self::Appearance, _) => "APP",
            (Self::Intelligence, _) => "INT",
            (Self::Power, _) => "POW",
            (Self::Education, _) => "EDU",
        }
    }

    pub const fn number(&self) -> u16 {
        Section::Characteristic.number() + *self as u16
    }

    pub fn from_number(number: u16) -> Option<Self> {
        Self::list().iter().find(|characteristic| characteristic.number() == number).copied()
    }

    pub const fn index(&self) -> usize {
        *self as usize - 1
    }

    pub fn project(&self, investigator: &Investigator) -> [i32; 3] {
        let (initial, change, modifier) = investigator.characteristics[self.index()];
        [initial.into(), change.into(), modifier.into()]
    }

    pub fn sum(&self, investigator: &Investigator) -> i32 {
        self.project(investigator).iter().sum()
    }

    pub fn target(&self, investigator: &Investigator) -> (i32, i32, i32) {
        let sum = self.sum(investigator);
        (sum, (sum as f64 * 0.5) as i32, (sum as f64 * 0.2) as i32)
    }

    pub fn list() -> &'static [Characteristic] {
        &[
            Self::Strength,
            Self::Constitution,
            Self::Size,
            Self::Dexterity,
            Self::Appearance,
            Self::Intelligence,
            Self::Power,
            Self::Education,
        ]
    }

    pub fn roll_initial(&self) -> u16 {
        match self {
            Self::Size | Self::Intelligence | Self::Education => {
                dice::roll(&[(2, 6, 6)]) as u16 * 5
            }
            _ => dice::roll(&[(3, 6, 0)]) as u16 * 5,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SecondaryAttribute {
    HitPoints = 1,         // CON, SIZ -> u8
    MagicPoints,           // POW -> u8
    Luck,                  // u8
    Sanity,                // u8 | POW -> u8
    Build,                 // STR, SIZ -> i8
    DamageBonus,           // Build -> Dice
    MoveRate,              // u8 | STR, DEX, SIZ, Age -> u8
    OccupationSkillPoints, // (Characteristic, Characteristic) | (Characteristic, Characteristic) -> (u16, u16)
    InterestSkillPoints,   // INT -> (u16, u16)
}

impl SecondaryAttribute {
    pub const fn number(&self) -> u16 {
        Section::SecondaryAttribute.number() + *self as u16
    }

    pub fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::HitPoints, _) => "HP",
            (Self::MagicPoints, _) => "MP",
            (Self::Luck, Language::En(_)) => "Luck",
            (Self::Luck, Language::Ja) => "幸運",
            (Self::Sanity, Language::En(_)) => "Sanity",
            (Self::Sanity, Language::Ja) => "正気度",
            (Self::Build, Language::En(_)) => "Build",
            (Self::Build, Language::Ja) => "ビルド",
            (Self::DamageBonus, Language::En(_)) => "Damage Bonus",
            (Self::DamageBonus, Language::Ja) => "ダメージボーナス",
            (Self::MoveRate, Language::En(_)) => "Move Rate",
            (Self::MoveRate, Language::Ja) => "移動率 (MOV)",
            (Self::OccupationSkillPoints, Language::En(_)) => "Occupation Skill Points",
            (Self::OccupationSkillPoints, Language::Ja) => "職業技能ポイント",
            (Self::InterestSkillPoints, Language::En(_)) => "Interest Skill Points",
            (Self::InterestSkillPoints, Language::Ja) => "興味技能ポイント",
        }
    }
}

pub struct HitPoints;

impl HitPoints {
    pub fn derive(investigator: &Investigator) -> u8 {
        let constitution = Characteristic::Constitution.sum(investigator);
        let size = Characteristic::Size.sum(investigator);
        ((constitution + size) / 10).clamp(0, u8::MAX.into()) as u8
    }
}

pub struct MagicPoints;

impl MagicPoints {
    pub fn derive(investigator: &Investigator) -> u8 {
        (Characteristic::Power.sum(investigator) / 5).clamp(0, u8::MAX.into()) as u8
    }
}

pub struct Luck;

impl Luck {
    pub fn roll() -> u8 {
        (dice::roll(&[(3, 6, 0)]) * 5) as u8
    }
}

pub struct Sanity;

impl Sanity {
    pub fn derive(investigator: &Investigator) -> u8 {
        let [initial, ..] = Characteristic::Power.project(investigator);
        initial.clamp(0, u8::MAX.into()) as u8
    }
}

pub struct Build;

impl Build {
    pub fn derive(investigator: &Investigator) -> i8 {
        let strength = Characteristic::Strength.sum(investigator);
        let size = Characteristic::Size.sum(investigator);
        match strength + size {
            ..=64 => -2,
            65..=84 => -1,
            85..=124 => 0,
            125..=164 => 1,
            165..=204 => 2,
            205..=284 => 3,
            285..=364 => 4,
            365..=444 => 5,
            445..=524 => 6,
            n => (7 + (n - 525) / 80) as i8,
        }
    }
}

pub struct DamageBonus;

impl DamageBonus {
    pub fn derive(build: i32) -> Dice {
        match build {
            ..=-2 => (0, 0, -2),
            -1 => (0, 0, -1),
            0 => (0, 0, 0),
            1 => (1, 4, 0),
            2 => (1, 6, 0),
            3 => (2, 6, 0),
            4 => (3, 6, 0),
            5 => (4, 6, 0),
            6 => (5, 6, 0),
            n => ((n - 2) as i8, 6, 0),
        }
    }
}

pub struct MoveRate;

impl MoveRate {
    pub fn derive(investigator: &Investigator) -> u8 {
        let str = Characteristic::Strength.sum(investigator);
        let dex = Characteristic::Dexterity.sum(investigator);
        let siz = Characteristic::Size.sum(investigator);
        let base: i32 = if str > siz && dex > siz {
            9
        } else if str < siz && dex < siz {
            7
        } else {
            8
        };
        let age_penalty: i32 = match investigator.age {
            40..=49 => 1,
            50..=59 => 2,
            60..=69 => 3,
            70..=79 => 4,
            80.. => 5,
            _ => 0,
        };
        (base - age_penalty).max(0) as u8
    }
}

pub struct OccupationSkillPoints;

impl OccupationSkillPoints {
    pub fn display(
        characteristics: Option<(Characteristic, Characteristic)>,
        language: Language,
    ) -> String {
        let Some((c1, c2)) = characteristics else {
            return String::new();
        };
        if c1 == c2 {
            format!("{}×4", c1.display(language))
        } else {
            format!("{}×2+{}×2", c1.display(language), c2.display(language))
        }
    }

    pub fn derive(investigator: &Investigator) -> (i32, i32) {
        let Some((c1, c2)) = investigator.occupation_skill_points else {
            return (0, 0);
        };
        let total = [c1, c2]
            .iter()
            .map(|characteristic| {
                let [initial, _, modifier] = characteristic.project(investigator);
                (initial + modifier) * 2
            })
            .sum();
        (0, total)
    }
}

pub struct InterestSkillPoints;

impl InterestSkillPoints {
    pub fn derive(investigator: &Investigator) -> (i32, i32) {
        let [initial, _, modifier] = Characteristic::Intelligence.project(investigator);
        (0, (initial + modifier) * 2)
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Skill {
    Accounting,
    Anthropology,
    Appraise,
    Archaeology,
    ArtAndCraft,
    Charm,
    Climb,
    ComputerUse,
    CreditRating,
    CthulhuMythos,
    Disguise,
    Dodge,
    DriveAuto,
    ElectricalRepair,
    Electronics,
    FastTalk,
    Fighting,
    Firearms,
    FirstAid,
    History,
    Intimidate,
    Jump,
    LanguageOther,
    LanguageOwn,
    Law,
    LibraryUse,
    Listen,
    Locksmith,
    MechanicalRepair,
    Medicine,
    NaturalWorld,
    Navigate,
    Occult,
    Persuade,
    Pilot,
    Psychoanalysis,
    Psychology,
    Ride,
    Science,
    SleightOfHand,
    SpotHidden,
    Stealth,
    Survival,
    Swim,
    Throw,
    Track,
    Custom,
}

impl Skill {
    pub fn list() -> &'static [Skill] {
        &[
            Self::Accounting,
            Self::Anthropology,
            Self::Appraise,
            Self::Archaeology,
            Self::ArtAndCraft,
            Self::Charm,
            Self::Climb,
            Self::ComputerUse,
            Self::CreditRating,
            Self::CthulhuMythos,
            Self::Disguise,
            Self::Dodge,
            Self::DriveAuto,
            Self::ElectricalRepair,
            Self::Electronics,
            Self::FastTalk,
            Self::Fighting,
            Self::Firearms,
            Self::FirstAid,
            Self::History,
            Self::Intimidate,
            Self::Jump,
            Self::LanguageOther,
            Self::LanguageOwn,
            Self::Law,
            Self::LibraryUse,
            Self::Listen,
            Self::Locksmith,
            Self::MechanicalRepair,
            Self::Medicine,
            Self::NaturalWorld,
            Self::Navigate,
            Self::Occult,
            Self::Persuade,
            Self::Pilot,
            Self::Psychoanalysis,
            Self::Psychology,
            Self::Ride,
            Self::Science,
            Self::SleightOfHand,
            Self::SpotHidden,
            Self::Stealth,
            Self::Survival,
            Self::Swim,
            Self::Throw,
            Self::Track,
            Self::Custom,
        ]
    }

    pub const fn number(&self) -> u16 {
        const BASE: u16 = Section::Skill.number();
        match self {
            Self::Accounting => BASE + 1, // 1 slot (minimum)
            Self::Anthropology => BASE + 2,
            Self::Appraise => BASE + 3,
            Self::Archaeology => BASE + 4,
            Self::ArtAndCraft => BASE + 5, // 12 + 1 slots (defined + custom)
            Self::Charm => BASE + 19,
            Self::Climb => BASE + 20,
            Self::ComputerUse => BASE + 21,
            Self::CreditRating => BASE + 22,
            Self::CthulhuMythos => BASE + 23,
            Self::Disguise => BASE + 24,
            Self::Dodge => BASE + 25,
            Self::DriveAuto => BASE + 26,
            Self::ElectricalRepair => BASE + 27,
            Self::Electronics => BASE + 28,
            Self::FastTalk => BASE + 29,
            Self::Fighting => BASE + 30, // 8 + 1 slots (defined + custom)
            Self::Firearms => BASE + 40, // 7 + 1 slots (defined + custom)
            Self::FirstAid => BASE + 49,
            Self::History => BASE + 50,
            Self::Intimidate => BASE + 51,
            Self::Jump => BASE + 52,
            Self::LanguageOther => BASE + 53, // 1 + 1 slot (+ name)
            Self::LanguageOwn => BASE + 55,   // 1 + 1 slot (+ name)
            Self::Law => BASE + 57,
            Self::LibraryUse => BASE + 58,
            Self::Listen => BASE + 59,
            Self::Locksmith => BASE + 60,
            Self::MechanicalRepair => BASE + 61,
            Self::Medicine => BASE + 62,
            Self::NaturalWorld => BASE + 63,
            Self::Navigate => BASE + 64,
            Self::Occult => BASE + 65,
            Self::Persuade => BASE + 66,
            Self::Pilot => BASE + 67, // 10 + 1 slots (defined + custom)
            Self::Psychoanalysis => BASE + 79,
            Self::Psychology => BASE + 80,
            Self::Ride => BASE + 81,
            Self::Science => BASE + 82, // 13 + 1 slots (defined + custom)
            Self::SleightOfHand => BASE + 97,
            Self::SpotHidden => BASE + 98,
            Self::Stealth => BASE + 99,
            Self::Survival => BASE + 100, // 3 + 1 slots (defined + custom)
            Self::Swim => BASE + 105,
            Self::Throw => BASE + 106,
            Self::Track => BASE + 107,
            Self::Custom => BASE + 108,
        }
    }

    pub const fn base_percent(&self) -> u16 {
        match self {
            Self::Accounting => 5,
            Self::Anthropology => 1,
            Self::Appraise => 5,
            Self::Archaeology => 1,
            Self::ArtAndCraft => 5,
            Self::Charm => 15,
            Self::Climb => 20,
            Self::ComputerUse => 5,
            Self::CreditRating => 0,
            Self::CthulhuMythos => 0,
            Self::Disguise => 5,
            Self::DriveAuto => 20,
            Self::ElectricalRepair => 10,
            Self::Electronics => 1,
            Self::FastTalk => 5,
            Self::FirstAid => 30,
            Self::History => 5,
            Self::Intimidate => 15,
            Self::Jump => 20,
            Self::LanguageOther => 1,
            Self::Law => 5,
            Self::LibraryUse => 20,
            Self::Listen => 20,
            Self::Locksmith => 1,
            Self::MechanicalRepair => 10,
            Self::Medicine => 1,
            Self::NaturalWorld => 10,
            Self::Navigate => 10,
            Self::Occult => 5,
            Self::Persuade => 10,
            Self::Psychoanalysis => 1,
            Self::Psychology => 10,
            Self::Ride => 5,
            Self::Science => 1,
            Self::SleightOfHand => 10,
            Self::SpotHidden => 25,
            Self::Stealth => 20,
            Self::Survival => 5,
            Self::Swim => 20,
            Self::Throw => 20,
            Self::Track => 10,
            Self::Custom => 0,
            _ => 0,
        }
    }

    pub fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Accounting, Language::En(_)) => "Accounting",
            (Self::Accounting, Language::Ja) => "経理",
            (Self::Anthropology, Language::En(_)) => "Anthropology",
            (Self::Anthropology, Language::Ja) => "人類学",
            (Self::Appraise, Language::En(_)) => "Appraise",
            (Self::Appraise, Language::Ja) => "鑑定",
            (Self::Archaeology, Language::En(_)) => "Archaeology",
            (Self::Archaeology, Language::Ja) => "考古学",
            (Self::ArtAndCraft, Language::En(_)) => "Art / Craft",
            (Self::ArtAndCraft, Language::Ja) => "芸術/製作",
            (Self::Charm, Language::En(_)) => "Charm",
            (Self::Charm, Language::Ja) => "魅惑",
            (Self::Climb, Language::En(_)) => "Climb",
            (Self::Climb, Language::Ja) => "登攀",
            (Self::ComputerUse, Language::En(_)) => "Computer Use",
            (Self::ComputerUse, Language::Ja) => "コンピューター",
            (Self::CreditRating, Language::En(_)) => "Credit Rating",
            (Self::CreditRating, Language::Ja) => "信用",
            (Self::CthulhuMythos, Language::En(_)) => "Cthulhu Mythos",
            (Self::CthulhuMythos, Language::Ja) => "クトゥルフ神話",
            (Self::Disguise, Language::En(_)) => "Disguise",
            (Self::Disguise, Language::Ja) => "変装",
            (Self::Dodge, Language::En(_)) => "Dodge",
            (Self::Dodge, Language::Ja) => "回避",
            (Self::DriveAuto, Language::En(_)) => "Drive Auto",
            (Self::DriveAuto, Language::Ja) => "運転（自動車）",
            (Self::ElectricalRepair, Language::En(_)) => "Elec. Repair",
            (Self::ElectricalRepair, Language::Ja) => "電気修理",
            (Self::Electronics, Language::En(_)) => "Electronics",
            (Self::Electronics, Language::Ja) => "電子工学",
            (Self::FastTalk, Language::En(_)) => "Fast Talk",
            (Self::FastTalk, Language::Ja) => "言いくるめ",
            (Self::Fighting, Language::En(_)) => "Fighting",
            (Self::Fighting, Language::Ja) => "近接戦闘",
            (Self::Firearms, Language::En(_)) => "Firearms",
            (Self::Firearms, Language::Ja) => "射撃",
            (Self::FirstAid, Language::En(_)) => "First Aid",
            (Self::FirstAid, Language::Ja) => "応急手当",
            (Self::History, Language::En(_)) => "History",
            (Self::History, Language::Ja) => "歴史",
            (Self::Intimidate, Language::En(_)) => "Intimidate",
            (Self::Intimidate, Language::Ja) => "威圧",
            (Self::Jump, Language::En(_)) => "Jump",
            (Self::Jump, Language::Ja) => "跳躍",
            (Self::LanguageOther, Language::En(_)) => "Language (Other)",
            (Self::LanguageOther, Language::Ja) => "ほかの言語",
            (Self::LanguageOwn, Language::En(_)) => "Language (Own)",
            (Self::LanguageOwn, Language::Ja) => "母国語",
            (Self::Law, Language::En(_)) => "Law",
            (Self::Law, Language::Ja) => "法律",
            (Self::LibraryUse, Language::En(_)) => "Library Use",
            (Self::LibraryUse, Language::Ja) => "図書館",
            (Self::Listen, Language::En(_)) => "Listen",
            (Self::Listen, Language::Ja) => "聞き耳",
            (Self::Locksmith, Language::En(_)) => "Locksmith",
            (Self::Locksmith, Language::Ja) => "鍵開け",
            (Self::MechanicalRepair, Language::En(_)) => "Mech. Repair",
            (Self::MechanicalRepair, Language::Ja) => "機械修理",
            (Self::Medicine, Language::En(_)) => "Medicine",
            (Self::Medicine, Language::Ja) => "医学",
            (Self::NaturalWorld, Language::En(_)) => "Natural World",
            (Self::NaturalWorld, Language::Ja) => "自然",
            (Self::Navigate, Language::En(_)) => "Navigate",
            (Self::Navigate, Language::Ja) => "ナビゲート",
            (Self::Occult, Language::En(_)) => "Occult",
            (Self::Occult, Language::Ja) => "オカルト",
            (Self::Persuade, Language::En(_)) => "Persuade",
            (Self::Persuade, Language::Ja) => "説得",
            (Self::Pilot, Language::En(_)) => "Pilot",
            (Self::Pilot, Language::Ja) => "操縦",
            (Self::Psychoanalysis, Language::En(_)) => "Psychoanalysis",
            (Self::Psychoanalysis, Language::Ja) => "精神分析",
            (Self::Psychology, Language::En(_)) => "Psychology",
            (Self::Psychology, Language::Ja) => "心理学",
            (Self::Ride, Language::En(_)) => "Ride",
            (Self::Ride, Language::Ja) => "乗馬",
            (Self::Science, Language::En(_)) => "Science",
            (Self::Science, Language::Ja) => "科学",
            (Self::SleightOfHand, Language::En(_)) => "Sleight of Hand",
            (Self::SleightOfHand, Language::Ja) => "手さばき",
            (Self::SpotHidden, Language::En(_)) => "Spot Hidden",
            (Self::SpotHidden, Language::Ja) => "目星",
            (Self::Stealth, Language::En(_)) => "Stealth",
            (Self::Stealth, Language::Ja) => "隠密",
            (Self::Survival, Language::En(_)) => "Survival",
            (Self::Survival, Language::Ja) => "サバイバル",
            (Self::Swim, Language::En(_)) => "Swim",
            (Self::Swim, Language::Ja) => "水泳",
            (Self::Throw, Language::En(_)) => "Throw",
            (Self::Throw, Language::Ja) => "投擲",
            (Self::Track, Language::En(_)) => "Track",
            (Self::Track, Language::Ja) => "追跡",
            (_, _) => "",
        }
    }
}

bit::field! {
    OccupationPoints(u9),
    InterestPoints(u9),
    Change(i10),
    Modifier(i10),
}

bit::composite! {
    pub struct SkillValue { OccupationPoints, InterestPoints, Change, Modifier }
}

impl Input<'_> for SkillValue {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self::from_le_bytes(take(input, Self::BYTES)?.try_into().ok()?))
    }
}

impl SkillValue {
    fn numbers(&self, base: i32) -> [i32; 5] {
        [
            base,
            self.get::<OccupationPoints>().0.value().into(),
            self.get::<InterestPoints>().0.value().into(),
            self.get::<Change>().0.value().into(),
            self.get::<Modifier>().0.value().into(),
        ]
    }
}

impl Input<'_, serde_json::Value> for SkillValue {
    fn decode(input: &mut &[serde_json::Value]) -> Option<Self> {
        let mut value = Self::ZERO;
        value.set(OccupationPoints(u9::decode(input)?));
        value.set(InterestPoints(u9::decode(input)?));
        value.set(Change(i10::decode(input)?));
        value.set(Modifier(i10::decode(input)?));
        Some(value)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Specialty {
    ArtAndCraft(ArtAndCraft),
    Fighting(Fighting),
    Firearms(Firearms),
    Pilot(Pilot),
    Science(Science),
    Survival(Survival),
    LanguageOwn,
    LanguageOther,
    Custom,
}

impl Specialty {
    pub fn skill(&self) -> Skill {
        match self {
            Self::ArtAndCraft(_) => Skill::ArtAndCraft,
            Self::Fighting(_) => Skill::Fighting,
            Self::Firearms(_) => Skill::Firearms,
            Self::Pilot(_) => Skill::Pilot,
            Self::Science(_) => Skill::Science,
            Self::Survival(_) => Skill::Survival,
            Self::LanguageOwn => Skill::LanguageOwn,
            Self::LanguageOther => Skill::LanguageOther,
            Self::Custom => Skill::Custom,
        }
    }

    pub fn custom(skill: &Skill) -> Option<Self> {
        Some(match skill {
            Skill::ArtAndCraft => Self::ArtAndCraft(ArtAndCraft::Custom),
            Skill::Fighting => Self::Fighting(Fighting::Custom),
            Skill::Firearms => Self::Firearms(Firearms::Custom),
            Skill::Pilot => Self::Pilot(Pilot::Custom),
            Skill::Science => Self::Science(Science::Custom),
            Skill::Survival => Self::Survival(Survival::Custom),
            Skill::LanguageOwn => Self::LanguageOwn,
            Skill::LanguageOther => Self::LanguageOther,
            Skill::Custom => Self::Custom,
            _ => return None,
        })
    }

    pub fn known(&self) -> bool {
        !matches!(
            self,
            Self::ArtAndCraft(ArtAndCraft::Custom)
                | Self::Fighting(Fighting::Custom)
                | Self::Firearms(Firearms::Custom)
                | Self::Pilot(Pilot::Custom)
                | Self::Science(Science::Custom)
                | Self::Survival(Survival::Custom)
                | Self::LanguageOwn
                | Self::LanguageOther
                | Self::Custom
        )
    }

    pub fn display(&self, language: Language) -> &str {
        match self {
            Self::ArtAndCraft(a) if self.known() => a.display(language),
            Self::Fighting(f) if self.known() => f.display(language),
            Self::Firearms(f) if self.known() => f.display(language),
            Self::Pilot(p) if self.known() => p.display(language),
            Self::Science(s) if self.known() => s.display(language).unwrap_or(""),
            Self::Survival(s) if self.known() => s.display(language),
            _ => "",
        }
    }

    pub fn base_percent(&self) -> u16 {
        match self {
            Self::Fighting(f) if self.known() => f.base_percent(),
            Self::Firearms(f) if self.known() => f.base_percent(),
            Self::Survival(s) if self.known() => s.base_percent(),
            other => other.skill().base_percent(),
        }
    }

    fn find(skill: &Skill, name: &str) -> Option<Self> {
        (1..=u8::MAX)
            .filter_map(|number| Self::from_numbers(skill.index() as u8, number))
            .filter(Self::known)
            .find(|specialty| {
                Language::list().iter().any(|&language| specialty.display(language) == name)
            })
    }

    fn number(&self) -> u8 {
        match self {
            Self::ArtAndCraft(a) => a.number() as u8,
            Self::Fighting(f) => f.number() as u8,
            Self::Firearms(f) => f.number() as u8,
            Self::Pilot(p) => p.number() as u8,
            Self::Science(s) => s.number() as u8,
            Self::Survival(s) => s.number() as u8,
            _ => 0,
        }
    }

    fn from_numbers(skill: u8, number: u8) -> Option<Self> {
        let number = u16::from(number);
        Some(match Skill::list().get(usize::from(skill))? {
            Skill::ArtAndCraft => Self::ArtAndCraft(
                *once(&ArtAndCraft::Custom)
                    .chain(ArtAndCraft::list())
                    .find(|a| a.number() == number)?,
            ),
            Skill::Fighting => Self::Fighting(
                *once(&Fighting::Custom).chain(Fighting::list()).find(|f| f.number() == number)?,
            ),
            Skill::Firearms => Self::Firearms(
                *once(&Firearms::Custom).chain(Firearms::list()).find(|f| f.number() == number)?,
            ),
            Skill::Pilot => Self::Pilot(
                *once(&Pilot::Custom).chain(Pilot::list()).find(|p| p.number() == number)?,
            ),
            Skill::Science => Self::Science(
                *once(&Science::Custom).chain(Science::list()).find(|s| s.number() == number)?,
            ),
            Skill::Survival => Self::Survival(
                *once(&Survival::Custom).chain(Survival::list()).find(|s| s.number() == number)?,
            ),
            Skill::LanguageOwn => Self::LanguageOwn,
            Skill::LanguageOther => Self::LanguageOther,
            Skill::Custom => Self::Custom,
            _ => return None,
        })
    }
}

impl Input<'_> for Specialty {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        let skill = u8::decode(input)?;
        let number = u8::decode(input)?;
        Self::from_numbers(skill, number)
    }
}

impl Output for Specialty {
    fn encode(&self, output: &mut Vec<u8>) {
        (self.skill().index() as u8).encode(output);
        self.number().encode(output);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Specialization {
    pub specialty: Specialty,
    pub name:      String,
    pub base:      u8,
    pub points:    SkillValue,
}

impl Specialization {
    fn new(specialty: Specialty, base: i32) -> Self {
        Self {
            specialty,
            name: String::new(),
            base: base.clamp(0, u8::MAX.into()) as u8,
            points: SkillValue::ZERO,
        }
    }

    pub fn display(&self, language: Language) -> &str {
        if self.specialty.known() { self.specialty.display(language) } else { &self.name }
    }
}

impl Input<'_> for Specialization {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self {
            specialty: Specialty::decode(input)?,
            name:      String::decode(input)?,
            base:      u8::decode(input)?,
            points:    SkillValue::decode(input)?,
        })
    }
}

impl Output for Specialization {
    fn encode(&self, output: &mut Vec<u8>) {
        self.specialty.encode(output);
        self.name.encode(output);
        self.base.encode(output);
        self.points.encode(output);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Memo {
    pub title: String,
    pub body:  String,
}

impl Zero for Memo {
    const ZERO: Self = Self { title: String::new(), body: String::new() };
}

impl Input<'_> for Memo {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        Some(Self { title: String::decode(input)?, body: String::decode(input)? })
    }
}

impl Output for Memo {
    fn encode(&self, output: &mut Vec<u8>) {
        self.title.encode(output);
        self.body.encode(output);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row<const COLUMNS: usize>(pub [String; COLUMNS]);

impl<const COLUMNS: usize> Zero for Row<COLUMNS> {
    const ZERO: Self = Self([const { String::new() }; COLUMNS]);
}

impl<const COLUMNS: usize> Input<'_> for Row<COLUMNS> {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        let mut row = Self::ZERO;
        for cell in &mut row.0 {
            *cell = String::decode(input)?;
        }
        Some(row)
    }
}

impl<const COLUMNS: usize> Output for Row<COLUMNS> {
    fn encode(&self, output: &mut Vec<u8>) {
        for cell in &self.0 {
            cell.encode(output);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Investigator {
    pub name:                    String,
    pub pronunciation:           String,
    pub occupation:              Occupation,
    pub occupation_name:         String,
    pub title:                   String,
    pub birthplace:              String,
    pub pronoun:                 String,
    pub residence:               String,
    pub age:                     u16,
    pub characteristics:         [(u16, i16, i16); 8],
    pub hit_points:              u8,
    pub magic_points:            u8,
    pub luck:                    u8,
    pub sanity:                  u8,
    pub build:                   i8,
    pub move_rate:               u8,
    pub occupation_skill_points: Option<(Characteristic, Characteristic)>,
    pub skills:                  [SkillValue; SKILL_COUNT],
    pub specializations:         Vec<Specialization>,
    pub weapons:                 Vec<Row<{ WEAPON_COLUMNS as usize }>>,
    pub armors:                  Vec<Row<{ ARMOR_COLUMNS as usize }>>,
    pub equipment:               Vec<Row<{ EQUIPMENT_DETAILS as usize + 1 }>>,
    pub wealth:                  [String; 3],
    pub key_connection:          Option<Backstory>,
    pub backstory:               [String; BACKSTORY_COUNT],
    pub memos:                   Vec<Memo>,
}

impl Zero for Investigator {
    const ZERO: Self = Self {
        name:                    String::new(),
        pronunciation:           String::new(),
        occupation:              Occupation::Custom,
        occupation_name:         String::new(),
        title:                   String::new(),
        birthplace:              String::new(),
        pronoun:                 String::new(),
        residence:               String::new(),
        age:                     0,
        characteristics:         [(0, 0, 0); 8],
        hit_points:              0,
        magic_points:            0,
        luck:                    0,
        sanity:                  0,
        build:                   0,
        move_rate:               0,
        occupation_skill_points: None,
        skills:                  [SkillValue::ZERO; SKILL_COUNT],
        specializations:         Vec::new(),
        weapons:                 Vec::new(),
        armors:                  Vec::new(),
        equipment:               Vec::new(),
        wealth:                  [const { String::new() }; 3],
        key_connection:          None,
        backstory:               [const { String::new() }; BACKSTORY_COUNT],
        memos:                   Vec::new(),
    };
}

impl Body for Investigator {
    type Kind = Kind;
    const KIND: Kind = Kind::Investigator;
}

impl Input<'_> for Investigator {
    fn decode(input: &mut &[u8]) -> Option<Self> {
        let mut investigator = Self {
            name: String::decode(input)?,
            pronunciation: String::decode(input)?,
            occupation: Occupation::detect(u8::decode(input)?),
            occupation_name: String::decode(input)?,
            title: String::decode(input)?,
            birthplace: String::decode(input)?,
            pronoun: String::decode(input)?,
            residence: String::decode(input)?,
            age: u16::decode(input)?,
            ..Self::ZERO
        };
        for characteristic in &mut investigator.characteristics {
            *characteristic = Input::decode(input)?;
        }
        investigator.hit_points = u8::decode(input)?;
        investigator.magic_points = u8::decode(input)?;
        investigator.luck = u8::decode(input)?;
        investigator.sanity = u8::decode(input)?;
        investigator.build = i8::decode(input)?;
        investigator.move_rate = u8::decode(input)?;
        let (c1, c2) = (u8::decode(input)?, u8::decode(input)?);
        investigator.occupation_skill_points = match (c1, c2) {
            (0, 0) => None,
            (c1, c2) => Some((
                Characteristic::from_number(u16::from(c1))?,
                Characteristic::from_number(u16::from(c2))?,
            )),
        };
        for points in &mut investigator.skills {
            *points = SkillValue::decode(input)?;
        }
        investigator.specializations = Vec::decode(input)?;
        investigator.weapons = Vec::decode(input)?;
        investigator.armors = Vec::decode(input)?;
        investigator.equipment = Vec::decode(input)?;
        for text in &mut investigator.wealth {
            *text = String::decode(input)?;
        }
        investigator.key_connection = match u8::decode(input)? {
            0 => None,
            n => Some(Backstory::list().get(usize::from(n) - 1)?.clone()),
        };
        for text in &mut investigator.backstory {
            *text = String::decode(input)?;
        }
        investigator.memos = Vec::decode(input)?;
        Some(investigator)
    }
}

impl Output for Investigator {
    fn encode(&self, output: &mut Vec<u8>) {
        self.name.encode(output);
        self.pronunciation.encode(output);
        self.occupation.id().encode(output);
        self.occupation_name.encode(output);
        self.title.encode(output);
        self.birthplace.encode(output);
        self.pronoun.encode(output);
        self.residence.encode(output);
        self.age.encode(output);
        for characteristic in &self.characteristics {
            characteristic.encode(output);
        }
        self.hit_points.encode(output);
        self.magic_points.encode(output);
        self.luck.encode(output);
        self.sanity.encode(output);
        self.build.encode(output);
        self.move_rate.encode(output);
        let (c1, c2) = self
            .occupation_skill_points
            .map_or((0, 0), |(c1, c2)| (c1.number() as u8, c2.number() as u8));
        c1.encode(output);
        c2.encode(output);
        for points in &self.skills {
            points.encode(output);
        }
        self.specializations.encode(output);
        self.weapons.encode(output);
        self.armors.encode(output);
        self.equipment.encode(output);
        for text in &self.wealth {
            text.encode(output);
        }
        (self.key_connection.as_ref().and_then(Backstory::index).map_or(0, |i| i + 1) as u8)
            .encode(output);
        for text in &self.backstory {
            text.encode(output);
        }
        self.memos.encode(output);
    }
}

crate::enumerate! {
    pub InvestigatorItem(u8) {
        Other,
        Name,
        Pronunciation,
        Occupation,
        Title,
        Birthplace,
        Pronoun,
        Residence,
        Age,
        Strength,
        Constitution,
        Size,
        Dexterity,
        Appearance,
        Intelligence,
        Power,
        Education,
        HitPoints,
        MagicPoints,
        Luck,
        Sanity,
        Build,
        MoveRate,
        Accounting,
        Anthropology,
        Appraise,
        Archaeology,
        ArtAndCraft,
        Charm,
        Climb,
        ComputerUse,
        CreditRating,
        CthulhuMythos,
        Disguise,
        Dodge,
        DriveAuto,
        ElectricalRepair,
        Electronics,
        FastTalk,
        Fighting,
        Firearms,
        FirstAid,
        History,
        Intimidate,
        Jump,
        LanguageOther,
        LanguageOwn,
        Law,
        LibraryUse,
        Listen,
        Locksmith,
        MechanicalRepair,
        Medicine,
        NaturalWorld,
        Navigate,
        Occult,
        Persuade,
        Pilot,
        Psychoanalysis,
        Psychology,
        Ride,
        Science,
        SleightOfHand,
        SpotHidden,
        Stealth,
        Survival,
        Swim,
        Throw,
        Track,
        Custom,
        Weapon,
        Armor,
        Equipment,
        SpendingLevel,
        Cash,
        Assets,
        KeyConnection,
        PersonalDescription,
        IdeologyAndBeliefs,
        SignificantPeople,
        MeaningfulLocation,
        TreasuredPossession,
        Trait,
        InjuriesAndScars,
        PhobiasAndManias,
        ArcaneTomesAndSpells,
        EncountersWithStrangeEntities,
        Memos,
    }
}

impl InvestigatorItem {
    fn offset(self, index: usize) -> Self {
        Self::LIST[self as usize + index]
    }

    fn find<T: Clone>(self, first: Self, list: &[T]) -> Option<T> {
        list.get((self as usize).checked_sub(first as usize)?).cloned()
    }

    fn characteristic(self) -> Option<Characteristic> {
        self.find(Self::Strength, Characteristic::list())
    }

    fn secondary_attribute(self) -> Option<SecondaryAttribute> {
        Some(match self {
            Self::HitPoints => SecondaryAttribute::HitPoints,
            Self::MagicPoints => SecondaryAttribute::MagicPoints,
            Self::Luck => SecondaryAttribute::Luck,
            Self::Sanity => SecondaryAttribute::Sanity,
            Self::Build => SecondaryAttribute::Build,
            Self::MoveRate => SecondaryAttribute::MoveRate,
            _ => return None,
        })
    }

    fn skill(self) -> Option<Skill> {
        self.find(Self::Accounting, Skill::list())
    }

    fn wealth(self) -> Option<WealthField> {
        self.find(Self::SpendingLevel, WealthField::list())
    }

    fn backstory(self) -> Option<Backstory> {
        self.find(Self::PersonalDescription, &Backstory::list())
    }

    /// ```
    /// # use app::{Language, coc7th::investigator::InvestigatorItem};
    /// assert_eq!(InvestigatorItem::Sanity.display(Language::Ja), "正気度");
    /// assert_eq!(InvestigatorItem::Custom.display(Language::Ja), "技能");
    /// ```
    pub fn display(self, language: Language) -> &'static str {
        if let Some(characteristic) = self.characteristic() {
            return characteristic.display(language);
        }
        if let Some(attribute) = self.secondary_attribute() {
            return attribute.display(language);
        }
        if let Some(field) = self.wealth() {
            return field.display(language);
        }
        if let Some(entry) = self.backstory() {
            return entry.display(language);
        }
        match (self.skill(), self) {
            (Some(Skill::Custom), _) => Section::Skill.display(language),
            (Some(skill), _) => skill.display(language),
            (_, Self::Name) => Profile::Name.display(language),
            (_, Self::Pronunciation) => Label::Pronunciation.display(language),
            (_, Self::Occupation) => Profile::Occupation.display(language),
            (_, Self::Title) => Label::Title.display(language),
            (_, Self::Birthplace) => Profile::Birthplace.display(language),
            (_, Self::Pronoun) => Profile::Pronoun.display(language),
            (_, Self::Residence) => Profile::Residence.display(language),
            (_, Self::Age) => Profile::Age.display(language),
            (_, Self::Weapon) => Possession::Weapon.display(language),
            (_, Self::Armor) => Possession::Armor.display(language),
            (_, Self::Equipment) => Possession::Equipment.display(language),
            (_, Self::KeyConnection) => {
                Backstory::KeyConnection(Box::new(Backstory::Trait)).display(language)
            }
            (_, Self::Memos) => Section::Memo.display(language),
            _ => "",
        }
    }
}

impl Merge for Investigator {
    type Item = InvestigatorItem;
    const CONFLICT: Kind = Kind::InvestigatorConflict;

    fn merge(
        ancestor: Option<&Self>,
        local: &Self,
        remote: &Self,
        mut choose: impl FnMut(Self::Item) -> Side,
    ) -> Self {
        macro_rules! pick {
            ($item:expr, $investigator:ident => $value:expr) => {
                select(
                    ancestor.map(|$investigator| $value),
                    {
                        let $investigator = local;
                        $value
                    },
                    {
                        let $investigator = remote;
                        $value
                    },
                    || choose($item),
                )
            };
        }
        let mut specializations = Vec::new();
        let ordered = |investigator: &Self| {
            let mut ordered = investigator.specializations.clone();
            ordered.sort_by_key(|specialization| specialization.specialty.skill().index());
            ordered
        };
        let (occupation, occupation_name, occupation_skill_points);
        Self {
            name: pick!(InvestigatorItem::Name, i => &i.name).clone(),
            pronunciation: pick!(InvestigatorItem::Pronunciation, i => &i.pronunciation).clone(),
            occupation: {
                (occupation, occupation_name, occupation_skill_points) = pick!(
                    InvestigatorItem::Occupation,
                    i => (i.occupation, &i.occupation_name, i.occupation_skill_points)
                );
                occupation
            },
            occupation_name: occupation_name.clone(),
            title: pick!(InvestigatorItem::Title, i => &i.title).clone(),
            birthplace: pick!(InvestigatorItem::Birthplace, i => &i.birthplace).clone(),
            pronoun: pick!(InvestigatorItem::Pronoun, i => &i.pronoun).clone(),
            residence: pick!(InvestigatorItem::Residence, i => &i.residence).clone(),
            age: pick!(InvestigatorItem::Age, i => i.age),
            characteristics: from_fn(
                |index| pick!(InvestigatorItem::Strength.offset(index), i => i.characteristics[index]),
            ),
            hit_points: pick!(InvestigatorItem::HitPoints, i => i.hit_points),
            magic_points: pick!(InvestigatorItem::MagicPoints, i => i.magic_points),
            luck: pick!(InvestigatorItem::Luck, i => i.luck),
            sanity: pick!(InvestigatorItem::Sanity, i => i.sanity),
            build: pick!(InvestigatorItem::Build, i => i.build),
            move_rate: pick!(InvestigatorItem::MoveRate, i => i.move_rate),
            occupation_skill_points,
            skills: from_fn(|index| {
                let row = |investigator: &Self| {
                    let specializations = investigator.specializations.iter();
                    let specializations: Vec<Specialization> = specializations
                        .filter(|specialization| specialization.specialty.skill().index() == index)
                        .cloned()
                        .collect();
                    (investigator.skills[index], specializations)
                };
                let rows = (ancestor.map(row), row(local), row(remote));
                let (points, row) = select(rows.0.as_ref(), &rows.1, &rows.2, || {
                    choose(InvestigatorItem::Accounting.offset(index))
                });
                specializations.extend_from_slice(row);
                *points
            }),
            specializations: [remote, local]
                .into_iter()
                .find(|investigator| ordered(investigator) == specializations)
                .map_or(specializations, |investigator| investigator.specializations.clone()),
            weapons: pick!(InvestigatorItem::Weapon, i => &i.weapons).clone(),
            armors: pick!(InvestigatorItem::Armor, i => &i.armors).clone(),
            equipment: pick!(InvestigatorItem::Equipment, i => &i.equipment).clone(),
            wealth: from_fn(|index| {
                pick!(InvestigatorItem::SpendingLevel.offset(index), i => &i.wealth[index]).clone()
            }),
            key_connection: pick!(
                InvestigatorItem::KeyConnection,
                i => i.key_connection.as_ref()
            )
            .cloned(),
            backstory: from_fn(|index| {
                pick!(
                    InvestigatorItem::PersonalDescription.offset(index),
                    i => &i.backstory[index]
                )
                .clone()
            }),
            memos: pick!(InvestigatorItem::Memos, i => &i.memos).clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtAndCraft {
    Acting = 1,
    Barber,
    Calligraphy,
    Carpentry,
    Cook,
    Dancing,
    FineArt,
    Forgery,
    Photography,
    Pottery,
    Sculpting,
    Writing,
    Custom,
}

impl ArtAndCraft {
    pub const fn number(&self) -> u16 {
        *self as u16
    }

    pub fn display(&self, language: Language) -> &str {
        match (self, language) {
            (Self::Acting, Language::En(_)) => "Acting",
            (Self::Acting, Language::Ja) => "演劇",
            (Self::Barber, Language::En(_)) => "Barber",
            (Self::Barber, Language::Ja) => "理容",
            (Self::Calligraphy, Language::En(_)) => "Calligraphy",
            (Self::Calligraphy, Language::Ja) => "書道",
            (Self::Carpentry, Language::En(_)) => "Carpentry",
            (Self::Carpentry, Language::Ja) => "大工仕事",
            (Self::Cook, Language::En(_)) => "Cook",
            (Self::Cook, Language::Ja) => "料理",
            (Self::Dancing, Language::En(_)) => "Dancing",
            (Self::Dancing, Language::Ja) => "ダンス",
            (Self::FineArt, Language::En(_)) => "Fine Art",
            (Self::FineArt, Language::Ja) => "絵画",
            (Self::Forgery, Language::En(_)) => "Forgery",
            (Self::Forgery, Language::Ja) => "文書偽造",
            (Self::Photography, Language::En(_)) => "Photography",
            (Self::Photography, Language::Ja) => "写真術",
            (Self::Pottery, Language::En(_)) => "Pottery",
            (Self::Pottery, Language::Ja) => "陶芸",
            (Self::Sculpting, Language::En(_)) => "Sculpting",
            (Self::Sculpting, Language::Ja) => "彫刻",
            (Self::Writing, Language::En(_)) => "Writing",
            (Self::Writing, Language::Ja) => "執筆",
            (Self::Custom, _) => {
                unreachable!("ArtAndCraft::Customはリスト格納スロットでありname() 不可")
            }
        }
    }

    pub fn list() -> &'static [Self] {
        &[
            Self::Acting,
            Self::Barber,
            Self::Calligraphy,
            Self::Carpentry,
            Self::Cook,
            Self::Dancing,
            Self::FineArt,
            Self::Forgery,
            Self::Photography,
            Self::Pottery,
            Self::Sculpting,
            Self::Writing,
            Self::Custom,
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fighting {
    Axe = 1,
    Brawl,
    Chainsaw,
    Flail,
    Garrote,
    Spear,
    Sword,
    Whip,
    Custom,
}

impl Fighting {
    pub fn list() -> &'static [Self] {
        &[
            Self::Axe,
            Self::Brawl,
            Self::Chainsaw,
            Self::Flail,
            Self::Garrote,
            Self::Spear,
            Self::Sword,
            Self::Whip,
        ]
    }

    pub const fn number(&self) -> u16 {
        *self as u16
    }

    pub const fn base_percent(&self) -> u16 {
        match self {
            Self::Axe => 15,
            Self::Brawl => 25,
            Self::Chainsaw => 10,
            Self::Flail => 10,
            Self::Garrote => 15,
            Self::Spear => 20,
            Self::Sword => 20,
            Self::Whip => 5,
            Self::Custom => unreachable!(),
        }
    }

    pub fn display(&self, language: Language) -> &str {
        match (self, language) {
            (Self::Axe, Language::En(_)) => "Axe",
            (Self::Axe, Language::Ja) => "斧",
            (Self::Brawl, Language::En(_)) => "Brawl",
            (Self::Brawl, Language::Ja) => "格闘",
            (Self::Chainsaw, Language::En(_)) => "Chainsaw",
            (Self::Chainsaw, Language::Ja) => "チェーンソー",
            (Self::Flail, Language::En(_)) => "Flail",
            (Self::Flail, Language::Ja) => "フレイル",
            (Self::Garrote, Language::En(_)) => "Garrote",
            (Self::Garrote, Language::Ja) => "絞殺ひも",
            (Self::Spear, Language::En(_)) => "Spear",
            (Self::Spear, Language::Ja) => "槍",
            (Self::Sword, Language::En(_)) => "Sword",
            (Self::Sword, Language::Ja) => "刀剣",
            (Self::Whip, Language::En(_)) => "Whip",
            (Self::Whip, Language::Ja) => "鞭",
            (Self::Custom, _) => {
                unreachable!("Fighting::Customはリスト格納スロットでありname() 不可")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Firearms {
    Bow = 1,
    FlameThrower,
    Handgun,
    HeavyWeapons,
    MachineGun,
    RifleShotgun,
    SubmachineGun,
    Custom,
}

impl Firearms {
    pub fn list() -> &'static [Self] {
        &[
            Self::Bow,
            Self::FlameThrower,
            Self::Handgun,
            Self::HeavyWeapons,
            Self::MachineGun,
            Self::RifleShotgun,
            Self::SubmachineGun,
        ]
    }

    pub const fn number(&self) -> u16 {
        *self as u16
    }

    pub const fn base_percent(&self) -> u16 {
        match self {
            Self::Bow => 15,
            Self::FlameThrower => 10,
            Self::Handgun => 20,
            Self::HeavyWeapons => 10,
            Self::MachineGun => 10,
            Self::RifleShotgun => 25,
            Self::SubmachineGun => 15,
            Self::Custom => unreachable!(),
        }
    }

    pub fn display(&self, language: Language) -> &str {
        match (self, language) {
            (Self::Bow, Language::En(_)) => "Bow",
            (Self::Bow, Language::Ja) => "弓",
            (Self::FlameThrower, Language::En(_)) => "Flamethrower",
            (Self::FlameThrower, Language::Ja) => "火炎放射器",
            (Self::Handgun, Language::En(_)) => "Handgun",
            (Self::Handgun, Language::Ja) => "拳銃",
            (Self::HeavyWeapons, Language::En(_)) => "Heavy Weapons",
            (Self::HeavyWeapons, Language::Ja) => "重火器",
            (Self::MachineGun, Language::En(_)) => "Machine Gun",
            (Self::MachineGun, Language::Ja) => "マシンガン",
            (Self::RifleShotgun, Language::En(_)) => "Rifle/Shotgun",
            (Self::RifleShotgun, Language::Ja) => "ライフル/ショットガン",
            (Self::SubmachineGun, Language::En(_)) => "Submachine Gun",
            (Self::SubmachineGun, Language::Ja) => "サブマシンガン",
            (Self::Custom, _) => {
                unreachable!("Firearms::Customはリスト格納スロットでありname() 不可")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pilot {
    Boat = 1,
    SteamShip,
    Sailboat,
    CivilProp,
    Balloon,
    Dirigible,
    CivilJet,
    Airliner,
    JetFighter,
    Helicopter,
    Custom,
}

impl Pilot {
    pub fn list() -> &'static [Self] {
        &[
            Self::Boat,
            Self::SteamShip,
            Self::Sailboat,
            Self::CivilProp,
            Self::Balloon,
            Self::Dirigible,
            Self::CivilJet,
            Self::Airliner,
            Self::JetFighter,
            Self::Helicopter,
        ]
    }

    pub const fn number(&self) -> u16 {
        *self as u16
    }

    pub const fn base_percent(&self) -> u16 {
        1
    }

    pub const fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Boat, Language::Ja) => "ボート",
            (Self::Boat, Language::En(_)) => "Boat",
            (Self::SteamShip, Language::Ja) => "汽船",
            (Self::SteamShip, Language::En(_)) => "Steam Ship",
            (Self::Sailboat, Language::Ja) => "帆船",
            (Self::Sailboat, Language::En(_)) => "Sailboat",
            (Self::CivilProp, Language::Ja) => "民間プロペラ機",
            (Self::CivilProp, Language::En(_)) => "Civil Prop",
            (Self::Balloon, Language::Ja) => "気球",
            (Self::Balloon, Language::En(_)) => "Balloon",
            (Self::Dirigible, Language::Ja) => "飛行船",
            (Self::Dirigible, Language::En(_)) => "Dirigible",
            (Self::CivilJet, Language::Ja) => "民間ジェット機",
            (Self::CivilJet, Language::En(_)) => "Civil Jet",
            (Self::Airliner, Language::Ja) => "旅客機",
            (Self::Airliner, Language::En(_)) => "Airliner",
            (Self::JetFighter, Language::Ja) => "ジェット戦闘機",
            (Self::JetFighter, Language::En(_)) => "Jet Fighter",
            (Self::Helicopter, Language::Ja) => "ヘリコプター",
            (Self::Helicopter, Language::En(_)) => "Helicopter",
            (Self::Custom, _) => unreachable!(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Survival {
    Arctic = 1,
    Desert,
    Sea,
    Custom,
}

impl Survival {
    pub fn list() -> &'static [Self] {
        &[Self::Arctic, Self::Desert, Self::Sea]
    }

    pub const fn number(&self) -> u16 {
        *self as u16
    }

    pub const fn base_percent(&self) -> u16 {
        10
    }

    pub fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Arctic, Language::Ja) => "極地",
            (Self::Arctic, Language::En(_)) => "Arctic",
            (Self::Desert, Language::Ja) => "砂漠",
            (Self::Desert, Language::En(_)) => "Desert",
            (Self::Sea, Language::Ja) => "海",
            (Self::Sea, Language::En(_)) => "Sea",
            (Self::Custom, _) => {
                unreachable!("Survival::Customはリスト格納スロットでありname() 不可")
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Science {
    None,
    Astronomy,
    Biology,
    Botany,
    Chemistry,
    Cryptography,
    Engineering,
    Forensics,
    Geology,
    Mathematics,
    Meteorology,
    Pharmacy,
    Physics,
    Zoology,
    Custom,
}

impl Science {
    pub fn list() -> &'static [Self] {
        &[
            Self::Astronomy,
            Self::Biology,
            Self::Botany,
            Self::Chemistry,
            Self::Cryptography,
            Self::Engineering,
            Self::Forensics,
            Self::Geology,
            Self::Mathematics,
            Self::Meteorology,
            Self::Pharmacy,
            Self::Physics,
            Self::Zoology,
        ]
    }

    pub const fn number(&self) -> u16 {
        *self as u16
    }

    pub const fn base_percent(&self) -> u16 {
        match self {
            Self::Mathematics => 10,
            _ => 1,
        }
    }

    pub fn display(&self, language: Language) -> Option<&'static str> {
        match (self, language) {
            (Self::None, _) => None,
            (Self::Astronomy, Language::Ja) => Some("天文学"),
            (Self::Astronomy, Language::En(_)) => Some("Astronomy"),
            (Self::Biology, Language::Ja) => Some("生物学"),
            (Self::Biology, Language::En(_)) => Some("Biology"),
            (Self::Botany, Language::Ja) => Some("植物学"),
            (Self::Botany, Language::En(_)) => Some("Botany"),
            (Self::Chemistry, Language::Ja) => Some("化学"),
            (Self::Chemistry, Language::En(_)) => Some("Chemistry"),
            (Self::Cryptography, Language::Ja) => Some("暗号学"),
            (Self::Cryptography, Language::En(_)) => Some("Cryptography"),
            (Self::Engineering, Language::Ja) => Some("工学"),
            (Self::Engineering, Language::En(_)) => Some("Engineering"),
            (Self::Forensics, Language::Ja) => Some("法医学"),
            (Self::Forensics, Language::En(_)) => Some("Forensics"),
            (Self::Geology, Language::Ja) => Some("地質学"),
            (Self::Geology, Language::En(_)) => Some("Geology"),
            (Self::Mathematics, Language::Ja) => Some("数学"),
            (Self::Mathematics, Language::En(_)) => Some("Mathematics"),
            (Self::Meteorology, Language::Ja) => Some("気象学"),
            (Self::Meteorology, Language::En(_)) => Some("Meteorology"),
            (Self::Pharmacy, Language::Ja) => Some("薬学"),
            (Self::Pharmacy, Language::En(_)) => Some("Pharmacy"),
            (Self::Physics, Language::Ja) => Some("物理学"),
            (Self::Physics, Language::En(_)) => Some("Physics"),
            (Self::Zoology, Language::Ja) => Some("動物学"),
            (Self::Zoology, Language::En(_)) => Some("Zoology"),
            (Self::Custom, _) => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Possession {
    Weapon = 1,
    Armor,
    Equipment,
    Wealth,
}

impl Possession {
    pub fn number(&self) -> u16 {
        Section::Possession.number() + *self as u16
    }

    pub fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Weapon, Language::En(_)) => "Weapon",
            (Self::Weapon, Language::Ja) => "武器",
            (Self::Armor, Language::En(_)) => "Armor",
            (Self::Armor, Language::Ja) => "装甲",
            (Self::Equipment, Language::En(_)) => "Equipment",
            (Self::Equipment, Language::Ja) => "所持品",
            (Self::Wealth, Language::En(_)) => "Wealth",
            (Self::Wealth, Language::Ja) => "収入と財産",
        }
    }
}

pub enum Weapon {
    BowAndArrows,
    BrassKnuckles, // Brass Knuckles      1D3+1+DB
    Bullwhip,      // Bullwhip            1D3+half DB
    BurningTorch,  // Burning Torch       1D6+burn
    Blackjack,     // Blackjack           1D8+DB
    ClubLarge,     // Club, Large         1D8+DB
    ClubSmall,     // Club, Small         1D6+DB
    Crossbow,
    Garrote,
    HatchetSickle,
    KnifeLarge,
    KnifeMedium,
    KnifeSmall,
    Nunchaku,   // Nunchaku            1D8+DB
    RockThrown, // Rock, Thrown        1D4+half DB
    Shuriken,
    Spear,
    SpearThrown,
    Auto22Short,            // .22 Short Automatic 1D6
    Derringer25,            // .25 Derringer       1D6
    Revolver32,             // .32 Revolver        1D8
    Automatic32,            // .32 Automatic       1D8
    LugerP08,               // Model P08 Luger     1D10
    Revolver45,             // .45 Revolver        1D10+2
    Automatic45,            // .45 Automatic       1D10+2
    BoltAction22,           // .22 Bolt-Action     1D6+1
    LeverAction30,          // .30 Lever-Action    2D6
    MartiniHenry45,         // .45 Martini-Henry   1D8+1D6+3
    MoranAirRifle,          // Col. Moran's Air    2D6+1
    LeeEnfield303,          // .303 Lee-Enfield    2D6+4
    BoltAction3006,         // .30-06 Bolt-Action  2D6+4
    ElephantGun,            // Elephant Gun        3D6+4
    Shotgun20Gauge,         // 20-gauge (2B)        2D6/1D6/1D3
    Shotgun16Gauge,         // 16-gauge (2B)        2D6+2/1D6+1/1D4
    Shotgun12Gauge,         // 12-gauge (2B)        4D6/2D6/1D6
    Shotgun12GaugeSemiAuto, // 12-gauge semi-auto   4D6/2D6/1D6
    Shotgun12GaugeSawedOff, // 12-gauge sawed off   4D6/1D6
    BergmannMP18,           // Bergmann MP18        1D10
    Thompson,               // Thompson             1D10+2
    BrowningAutoRifle,      // Browning Auto Rifle  2D6+4
    BrowningM1917,          // .30 Browning M1917   2D6+4
    BrenGun,                // Bren Gun             2D6+4
    LewisGun,               // Mark I Lewis Gun     2D6+4
    Vickers303,             // Vickers .303         2D6+4
    Custom(String),
}

impl Weapon {
    pub fn display(&self, language: Language) -> &str {
        match (self, language) {
            (Self::BowAndArrows, Language::En(_)) => "Bow and Arrows",
            (Self::BowAndArrows, Language::Ja) => "弓と矢",
            (Self::BrassKnuckles, Language::En(_)) => "Brass Knuckles",
            (Self::BrassKnuckles, Language::Ja) => "ブラスナックル",
            (Self::Bullwhip, Language::En(_)) => "Bullwhip",
            (Self::Bullwhip, Language::Ja) => "むち",
            (Self::BurningTorch, Language::En(_)) => "Burning Torch",
            (Self::BurningTorch, Language::Ja) => "燃えているたいまつ",
            (Self::Blackjack, Language::En(_)) => "Blackjack",
            (Self::Blackjack, Language::Ja) => "ブラックジャック",
            (Self::ClubLarge, Language::En(_)) => "Club, Large",
            (Self::ClubLarge, Language::Ja) => "大きい棍棒",
            (Self::ClubSmall, Language::En(_)) => "Club, Small",
            (Self::ClubSmall, Language::Ja) => "小さい棍棒",
            (Self::Crossbow, Language::En(_)) => "Crossbow",
            (Self::Crossbow, Language::Ja) => "クロスボウ",
            (Self::Garrote, Language::En(_)) => "Garrote",
            (Self::Garrote, Language::Ja) => "絞殺ひも",
            (Self::HatchetSickle, Language::En(_)) => "Hatchet/Sickle",
            (Self::HatchetSickle, Language::Ja) => "手斧/小鎌",
            (Self::KnifeLarge, Language::En(_)) => "Knife, Large",
            (Self::KnifeLarge, Language::Ja) => "大型ナイフ",
            (Self::KnifeMedium, Language::En(_)) => "Knife, Medium",
            (Self::KnifeMedium, Language::Ja) => "中型ナイフ",
            (Self::KnifeSmall, Language::En(_)) => "Knife, Small",
            (Self::KnifeSmall, Language::Ja) => "小型ナイフ",
            (Self::Nunchaku, Language::En(_)) => "Nunchaku",
            (Self::Nunchaku, Language::Ja) => "ヌンチャク",
            (Self::RockThrown, Language::En(_)) => "Rock, Thrown",
            (Self::RockThrown, Language::Ja) => "投石",
            (Self::Shuriken, Language::En(_)) => "Shuriken",
            (Self::Shuriken, Language::Ja) => "手裏剣",
            (Self::Spear, Language::En(_)) => "Spear",
            (Self::Spear, Language::Ja) => "騎兵槍",
            (Self::SpearThrown, Language::En(_)) => "Spear, Thrown",
            (Self::SpearThrown, Language::Ja) => "投げ槍",
            (Self::Auto22Short, Language::En(_)) => ".22 Short Automatic",
            (Self::Auto22Short, Language::Ja) => ".22ショートオートマチック",
            (Self::Derringer25, Language::En(_)) => ".25 Derringer",
            (Self::Derringer25, Language::Ja) => ".25デリンジャー",
            (Self::Revolver32, Language::En(_)) => ".32 Revolver",
            (Self::Revolver32, Language::Ja) => ".32リボルバー",
            (Self::Automatic32, Language::En(_)) => ".32 Automatic",
            (Self::Automatic32, Language::Ja) => ".32オートマチック",
            (Self::LugerP08, Language::En(_)) => "Model P08 Luger",
            (Self::LugerP08, Language::Ja) => "P08ルガー",
            (Self::Revolver45, Language::En(_)) => ".45 Revolver",
            (Self::Revolver45, Language::Ja) => ".45リボルバー",
            (Self::Automatic45, Language::En(_)) => ".45 Automatic",
            (Self::Automatic45, Language::Ja) => ".45オートマチック",
            (Self::BoltAction22, Language::En(_)) => ".22 Bolt-Action Rifle",
            (Self::BoltAction22, Language::Ja) => ".22ボルトアクションライフル",
            (Self::LeverAction30, Language::En(_)) => ".30 Lever-Action Carbine",
            (Self::LeverAction30, Language::Ja) => ".30レバーアクションカービン",
            (Self::MartiniHenry45, Language::En(_)) => ".45 Martini-Henry Rifle",
            (Self::MartiniHenry45, Language::Ja) => ".45マルティニ・ヘンリー",
            (Self::MoranAirRifle, Language::En(_)) => "Col. Moran's Air Rifle",
            (Self::MoranAirRifle, Language::Ja) => "モラン大佐の空気銃",
            (Self::LeeEnfield303, Language::En(_)) => ".303 Lee-Enfield",
            (Self::LeeEnfield303, Language::Ja) => ".303リー・エンフィールド",
            (Self::BoltAction3006, Language::En(_)) => ".30-06 Bolt-Action Rifle",
            (Self::BoltAction3006, Language::Ja) => ".30-06ボルトアクションライフル",
            (Self::ElephantGun, Language::En(_)) => "Elephant Gun",
            (Self::ElephantGun, Language::Ja) => "エレファントガン",
            (Self::Shotgun20Gauge, Language::En(_)) => "20-gauge Shotgun",
            (Self::Shotgun20Gauge, Language::Ja) => "20ゲージショットガン",
            (Self::Shotgun16Gauge, Language::En(_)) => "16-gauge Shotgun",
            (Self::Shotgun16Gauge, Language::Ja) => "16ゲージショットガン",
            (Self::Shotgun12Gauge, Language::En(_)) => "12-gauge Shotgun",
            (Self::Shotgun12Gauge, Language::Ja) => "12ゲージショットガン",
            (Self::Shotgun12GaugeSemiAuto, Language::En(_)) => "12-gauge Shotgun (semi-auto)",
            (Self::Shotgun12GaugeSemiAuto, Language::Ja) => "12ゲージショットガン(半自動)",
            (Self::Shotgun12GaugeSawedOff, Language::En(_)) => "12-gauge Shotgun (sawed off)",
            (Self::Shotgun12GaugeSawedOff, Language::Ja) => "12ゲージショットガン(短銃身)",
            (Self::BergmannMP18, Language::En(_)) => "Bergmann MP18",
            (Self::BergmannMP18, Language::Ja) => "ベルグマンMP18",
            (Self::Thompson, Language::En(_)) => "Thompson",
            (Self::Thompson, Language::Ja) => "トンプソン",
            (Self::BrowningAutoRifle, Language::En(_)) => "Browning Automatic Rifle M1918",
            (Self::BrowningAutoRifle, Language::Ja) => "ブローニング自動小銃M1918",
            (Self::BrowningM1917, Language::En(_)) => ".30 Browning M1917A1",
            (Self::BrowningM1917, Language::Ja) => ".30ブローニングM1917A1",
            (Self::BrenGun, Language::En(_)) => "Bren Gun",
            (Self::BrenGun, Language::Ja) => "ブレンガン",
            (Self::LewisGun, Language::En(_)) => "Mark I Lewis Gun",
            (Self::LewisGun, Language::Ja) => "ルイス軽機関銃Mk.I",
            (Self::Vickers303, Language::En(_)) => "Vickers .303 Machine Gun",
            (Self::Vickers303, Language::Ja) => "ヴィッカース.303機関銃",
            (Self::Custom(_), _) => "Custom",
        }
    }

    pub fn skill(&self) -> Skill {
        todo!()
    }

    pub fn range(&self, _lang: Language) -> (u8, &str) {
        // integer, unit
        todo!()
    }

    pub fn damage(&self) -> Option<(&'static [Dice], u8)> {
        match self {
            Self::BowAndArrows => Some((&[(1, 6, 0)], 2)),
            Self::BrassKnuckles => Some((&[(1, 3, 1)], 1)),
            Self::Bullwhip => Some((&[(1, 3, 0)], 2)),
            Self::BurningTorch => Some((&[(1, 6, 0)], 0)),
            Self::Blackjack => Some((&[(1, 8, 0)], 1)),
            Self::ClubLarge => Some((&[(1, 8, 0)], 1)),
            Self::ClubSmall => Some((&[(1, 6, 0)], 1)),
            Self::Crossbow => Some((&[(1, 8, 2)], 0)),
            Self::Garrote => Some((&[(1, 6, 0)], 1)),
            Self::HatchetSickle => Some((&[(1, 6, 1)], 1)),
            Self::KnifeLarge => Some((&[(1, 8, 0)], 1)),
            Self::KnifeMedium => Some((&[(1, 4, 2)], 1)),
            Self::KnifeSmall => Some((&[(1, 4, 0)], 1)),
            Self::Nunchaku => Some((&[(1, 8, 0)], 1)),
            Self::RockThrown => Some((&[(1, 4, 0)], 2)),
            Self::Shuriken => Some((&[(1, 3, 0)], 2)),
            Self::Spear => Some((&[(1, 8, 1)], 0)),
            Self::SpearThrown => Some((&[(1, 8, 0)], 2)),
            Self::Auto22Short => Some((&[(1, 6, 0)], 0)),
            Self::Derringer25 => Some((&[(1, 6, 0)], 0)),
            Self::Revolver32 => Some((&[(1, 8, 0)], 0)),
            Self::Automatic32 => Some((&[(1, 8, 0)], 0)),
            Self::LugerP08 => Some((&[(1, 10, 0)], 0)),
            Self::Revolver45 => Some((&[(1, 10, 2)], 0)),
            Self::Automatic45 => Some((&[(1, 10, 2)], 0)),
            Self::BoltAction22 => Some((&[(1, 6, 1)], 0)),
            Self::LeverAction30 => Some((&[(2, 6, 0)], 0)),
            Self::MartiniHenry45 => Some((&[(1, 8, 0), (1, 6, 3)], 0)),
            Self::MoranAirRifle => Some((&[(2, 6, 1)], 0)),
            Self::LeeEnfield303 => Some((&[(2, 6, 4)], 0)),
            Self::BoltAction3006 => Some((&[(2, 6, 4)], 0)),
            Self::ElephantGun => Some((&[(3, 6, 4)], 0)),
            Self::Shotgun20Gauge => Some((&[(2, 6, 0)], 0)),
            Self::Shotgun16Gauge => Some((&[(2, 6, 2)], 0)),
            Self::Shotgun12Gauge => Some((&[(4, 6, 0)], 0)),
            Self::Shotgun12GaugeSemiAuto => Some((&[(4, 6, 0)], 0)),
            Self::Shotgun12GaugeSawedOff => Some((&[(4, 6, 0)], 0)),
            Self::BergmannMP18 => Some((&[(1, 10, 0)], 0)),
            Self::Thompson => Some((&[(1, 10, 2)], 0)),
            Self::BrowningAutoRifle => Some((&[(2, 6, 4)], 0)),
            Self::BrowningM1917 => Some((&[(2, 6, 4)], 0)),
            Self::BrenGun => Some((&[(2, 6, 4)], 0)),
            Self::LewisGun => Some((&[(2, 6, 4)], 0)),
            Self::Vickers303 => Some((&[(2, 6, 4)], 0)),
            Self::Custom(_) => None,
        }
    }

    pub fn is_impalable(&self) -> bool {
        matches!(
            self,
            Self::BowAndArrows
                | Self::Crossbow
                | Self::Garrote
                | Self::HatchetSickle
                | Self::KnifeLarge
                | Self::KnifeMedium
                | Self::KnifeSmall
                | Self::Shuriken
                | Self::Spear
                | Self::SpearThrown
                | Self::Auto22Short
                | Self::Derringer25
                | Self::Revolver32
                | Self::Automatic32
                | Self::LugerP08
                | Self::Revolver45
                | Self::Automatic45
                | Self::BoltAction22
                | Self::LeverAction30
                | Self::MartiniHenry45
                | Self::MoranAirRifle
                | Self::LeeEnfield303
                | Self::BoltAction3006
                | Self::ElephantGun
                | Self::BergmannMP18
                | Self::Thompson
                | Self::BrowningAutoRifle
                | Self::BrowningM1917
                | Self::BrenGun
                | Self::LewisGun
                | Self::Vickers303
        )
    }

    pub fn attacks_per_round(&self) -> u8 {
        match self {
            Self::BowAndArrows => 1,
            Self::BrassKnuckles => 1,
            Self::Bullwhip => 1,
            Self::BurningTorch => 1,
            Self::Blackjack => 1,
            Self::ClubLarge => 1,
            Self::ClubSmall => 1,
            Self::Crossbow => 1,
            Self::Garrote => 1,
            Self::HatchetSickle => 1,
            Self::KnifeLarge => 1,
            Self::KnifeMedium => 1,
            Self::KnifeSmall => 1,
            Self::Nunchaku => 1,
            Self::RockThrown => 1,
            Self::Shuriken => 2,
            Self::Spear => 1,
            Self::SpearThrown => 1,
            Self::Auto22Short => 1,
            Self::Derringer25 => 1,
            Self::Revolver32 => 1,
            Self::Automatic32 => 1,
            Self::LugerP08 => 1,
            Self::Revolver45 => 1,
            Self::Automatic45 => 1,
            Self::BoltAction22 => 1,
            Self::LeverAction30 => 1,
            Self::MartiniHenry45 => 1,
            Self::MoranAirRifle => 1,
            Self::LeeEnfield303 => 1,
            Self::BoltAction3006 => 1,
            Self::ElephantGun => 1,
            Self::Shotgun20Gauge => 1,
            Self::Shotgun16Gauge => 1,
            Self::Shotgun12Gauge => 1,
            Self::Shotgun12GaugeSemiAuto => 1,
            Self::Shotgun12GaugeSawedOff => 1,
            Self::BergmannMP18 => 1,
            Self::Thompson => 1,
            Self::BrowningAutoRifle => 1,
            Self::BrowningM1917 => 1,
            Self::BrenGun => 1,
            Self::LewisGun => 1,
            Self::Vickers303 => 1,
            Self::Custom(_) => 1,
        }
    }

    pub fn ammunition(&self) -> Option<u8> {
        match self {
            Self::BowAndArrows => Some(1),
            Self::Crossbow => Some(1),
            Self::Shuriken => Some(1), // one use
            Self::Auto22Short => Some(6),
            Self::Derringer25 => Some(1),
            Self::Revolver32 => Some(6),
            Self::Automatic32 => Some(8),
            Self::LugerP08 => Some(8),
            Self::Revolver45 => Some(6),
            Self::Automatic45 => Some(7),
            Self::BoltAction22 => Some(6),
            Self::LeverAction30 => Some(6),
            Self::MartiniHenry45 => Some(1),
            Self::MoranAirRifle => Some(1),
            Self::LeeEnfield303 => Some(10),
            Self::BoltAction3006 => Some(5),
            Self::ElephantGun => Some(2),
            Self::Shotgun20Gauge => Some(2),
            Self::Shotgun16Gauge => Some(2),
            Self::Shotgun12Gauge => Some(2),
            Self::Shotgun12GaugeSemiAuto => Some(5),
            Self::Shotgun12GaugeSawedOff => Some(2),
            Self::BergmannMP18 => Some(32), // 20/30/32
            Self::Thompson => Some(30),     // 20/30/50
            Self::BrowningAutoRifle => Some(20),
            Self::BrowningM1917 => Some(250),
            Self::BrenGun => Some(30),  // 30/100
            Self::LewisGun => Some(47), // 47/97
            Self::Vickers303 => Some(250),
            _ => None,
        }
    }

    pub fn malfunction(&self) -> Option<u8> {
        match self {
            Self::BowAndArrows => Some(97),
            Self::Crossbow => Some(96),
            Self::Shuriken => Some(100),
            Self::Auto22Short => Some(100),
            Self::Derringer25 => Some(100),
            Self::Revolver32 => Some(100),
            Self::Automatic32 => Some(99),
            Self::LugerP08 => Some(99),
            Self::Revolver45 => Some(100),
            Self::Automatic45 => Some(100),
            Self::BoltAction22 => Some(99),
            Self::LeverAction30 => Some(98),
            Self::MartiniHenry45 => Some(100),
            Self::MoranAirRifle => Some(88),
            Self::LeeEnfield303 => Some(100),
            Self::BoltAction3006 => Some(100),
            Self::ElephantGun => Some(100),
            Self::Shotgun20Gauge => Some(100),
            Self::Shotgun16Gauge => Some(100),
            Self::Shotgun12Gauge => Some(100),
            Self::Shotgun12GaugeSemiAuto => Some(100),
            Self::Shotgun12GaugeSawedOff => Some(100),
            Self::BergmannMP18 => Some(96),
            Self::Thompson => Some(96),
            Self::BrowningAutoRifle => Some(100),
            Self::BrowningM1917 => Some(96),
            Self::BrenGun => Some(96),
            Self::LewisGun => Some(96),
            Self::Vickers303 => None, // N/A
            _ => None,
        }
    }
}

/// [Rulebook](super#rulebook) p.108
pub enum Armor {
    ThickLeatherJacket, // Thick Leather Jacket    1pt
    WwiHelmet,          // WWI Helmet              2pt
    Hardwood1In,        // 1" Hardwood             3pt
    PresentUsHelmet,    // Present U.S. Helmet     5pt
    HeavyKevlarVest,    // Heavy Kevlar Vest       8pt
    MilitaryBodyArmor,  // Military Body Armor    12pt
    BulletproofGlass,   // 1.5" Bulletproof Glass 15pt
    SteelPlate1In,      // 1" Steel Plate         19pt
    LargeSandbag,       // Large Sandbag          20pt
    Custom(String),
}

impl Armor {
    pub fn display(&self, language: Language) -> &str {
        match (self, language) {
            (Self::ThickLeatherJacket, Language::En(_)) => "Thick Leather Jacket",
            (Self::ThickLeatherJacket, Language::Ja) => "厚い皮のジャケット",
            (Self::WwiHelmet, Language::En(_)) => "WWI Helmet",
            (Self::WwiHelmet, Language::Ja) => "第一次大戦型のヘルメット",
            (Self::Hardwood1In, Language::En(_)) => "1\" Hardwood",
            (Self::Hardwood1In, Language::Ja) => "3cmの堅い木",
            (Self::PresentUsHelmet, Language::En(_)) => "Present U.S. Helmet",
            (Self::PresentUsHelmet, Language::Ja) => "現代アメリカ軍のヘルメット",
            (Self::HeavyKevlarVest, Language::En(_)) => "Heavy Kevlar Vest",
            (Self::HeavyKevlarVest, Language::Ja) => "厚いケブラー製のベスト",
            (Self::MilitaryBodyArmor, Language::En(_)) => "Military Body Armor",
            (Self::MilitaryBodyArmor, Language::Ja) => "軍用ボディ・アーマー",
            (Self::BulletproofGlass, Language::En(_)) => "1.5\" Bulletproof Glass",
            (Self::BulletproofGlass, Language::Ja) => "4cmの防弾ガラス",
            (Self::SteelPlate1In, Language::En(_)) => "1\" Steel Plate",
            (Self::SteelPlate1In, Language::Ja) => "5cmの鋼鉄板",
            (Self::LargeSandbag, Language::En(_)) => "Large Sandbag",
            (Self::LargeSandbag, Language::Ja) => "大きなサンドバッグ",
            (Self::Custom(s), _) => s.as_str(),
        }
    }

    pub fn points(&self) -> Option<u8> {
        match self {
            Self::ThickLeatherJacket => Some(1),
            Self::WwiHelmet => Some(2),
            Self::Hardwood1In => Some(3),
            Self::PresentUsHelmet => Some(5),
            Self::HeavyKevlarVest => Some(8),
            Self::MilitaryBodyArmor => Some(12),
            Self::BulletproofGlass => Some(15),
            Self::SteelPlate1In => Some(19),
            Self::LargeSandbag => Some(20),
            Self::Custom(_) => None,
        }
    }
}

pub enum StandardOfLiving {
    Pauper,
    Poor,
    Average,
    Wealthy,
    Rich,
}

pub struct Wealth {
    pub spending_level: StandardOfLiving,
    pub cash:           String, // e.g. "$20"
    pub assets:         String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WealthField {
    SpendingLevel,
    Cash,
    Assets,
}

impl WealthField {
    pub fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::SpendingLevel, Language::En(_)) => "Spending Level",
            (Self::SpendingLevel, Language::Ja) => "支出レベル",
            (Self::Cash, Language::En(_)) => "Cash",
            (Self::Cash, Language::Ja) => "現金",
            (Self::Assets, Language::En(_)) => "Assets",
            (Self::Assets, Language::Ja) => "資産",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Backstory {
    KeyConnection(Box<Backstory>),
    PersonalDescription,
    IdeologyAndBeliefs,
    SignificantPeople,
    MeaningfulLocation,
    TreasuredPossession,
    Trait,
    InjuriesAndScars,
    PhobiasAndManias,
    ArcaneTomesAndSpells,
    EncountersWithStrangeEntities,
}

impl Backstory {
    pub fn number(&self) -> u16 {
        Section::Backstory.number()
            + match self {
                Self::KeyConnection(_) => 0,
                Self::PersonalDescription => 1,
                Self::IdeologyAndBeliefs => 2,
                Self::SignificantPeople => 3,
                Self::MeaningfulLocation => 4,
                Self::TreasuredPossession => 5,
                Self::Trait => 6,
                Self::InjuriesAndScars => 7,
                // todo
                Self::PhobiasAndManias => 8,
                Self::ArcaneTomesAndSpells => 9,
                Self::EncountersWithStrangeEntities => 10,
            }
    }

    pub fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::KeyConnection(_), Language::En(_)) => "Key Connection",
            (Self::KeyConnection(_), Language::Ja) => "キーコネクション",
            (Self::PersonalDescription, Language::En(_)) => "Personal Description",
            (Self::PersonalDescription, Language::Ja) => "容姿の描写",
            (Self::IdeologyAndBeliefs, Language::En(_)) => "Ideology & Beliefs",
            (Self::IdeologyAndBeliefs, Language::Ja) => "イデオロギー・信念",
            (Self::SignificantPeople, Language::En(_)) => "Significant People",
            (Self::SignificantPeople, Language::Ja) => "重要な人物",
            (Self::MeaningfulLocation, Language::En(_)) => "Meaningful Location",
            (Self::MeaningfulLocation, Language::Ja) => "意味のある場所",
            (Self::TreasuredPossession, Language::En(_)) => "Treasured Possession",
            (Self::TreasuredPossession, Language::Ja) => "秘蔵の品",
            (Self::Trait, Language::En(_)) => "Trait",
            (Self::Trait, Language::Ja) => "特徴",
            (Self::InjuriesAndScars, Language::En(_)) => "Injuries & Scars",
            (Self::InjuriesAndScars, Language::Ja) => "負傷、傷跡",
            (Self::PhobiasAndManias, Language::En(_)) => "Phobias & Manias",
            (Self::PhobiasAndManias, Language::Ja) => "恐怖症とマニア",
            (Self::ArcaneTomesAndSpells, Language::En(_)) => "Arcane Tomes & Spells",
            (Self::ArcaneTomesAndSpells, Language::Ja) => "魔道書、呪文、アーティファクト",
            (Self::EncountersWithStrangeEntities, Language::En(_)) => {
                "Encounters with Strange Entities"
            }
            (Self::EncountersWithStrangeEntities, Language::Ja) => "遭遇した超自然の存在",
        }
    }
}

pub const WEAPON_ROWS: u16 = 4;
pub const WEAPON_COLUMNS: u16 = 8;
pub const ARMOR_ROWS: u16 = 2;
pub const ARMOR_COLUMNS: u16 = 4;
pub const EQUIPMENT_ROWS: u16 = 12;
pub const EQUIPMENT_DETAILS: u16 = 3;
const EQUIPMENT_LIST: u16 = 1;
const WEALTH_LIST: u16 = 2;

fn sheet<const SECTION_NUMBER: u16>(part: u16) -> Vec<(Tag, u16)> {
    Vec::from([(Tag::Main, 0), (Tag::Section, SECTION_NUMBER), (Tag::Section, part)])
}

fn join(mut path: Vec<(Tag, u16)>, tail: &[(Tag, u16)]) -> Id {
    path.extend_from_slice(tail);
    Id::new(&path)
}

fn entry<const SECTION_NUMBER: u16>(part: u16, tag: Tag, id: u16, tail: &[(Tag, u16)]) -> Id {
    let mut path = sheet::<SECTION_NUMBER>(part);
    path.extend([(Tag::Dl, 0), (tag, id)]);
    join(path, tail)
}

fn read_number<T: for<'a> Input<'a, serde_json::Value>>(text: &str) -> Option<T> {
    let number: i64 = match text.trim() {
        "" => 0,
        text => text.parse().ok()?,
    };
    T::decode(&mut from_ref(&serde_json::Value::from(number)))
}

fn write_slot<T: Zero + Clone + PartialEq>(
    list: &mut Vec<T>,
    index: usize,
    write: impl FnOnce(&mut T) -> Option<()>,
) -> Option<()> {
    if list.len() <= index {
        list.resize(index + 1, T::ZERO);
    }
    write(&mut list[index])?;
    while list.last() == Some(&T::ZERO) {
        list.pop();
    }
    Some(())
}

fn write_cell<const COLUMNS: usize>(
    rows: &mut Vec<Row<COLUMNS>>,
    row: usize,
    column: usize,
    text: &str,
) -> Option<()> {
    write_slot(rows, row, |row| {
        *row.0.get_mut(column)? = String::from(text);
        Some(())
    })
}

fn head<const SECTION_NUMBER: u16>(section: Section, table: u16, column: u16) -> Id {
    join(
        sheet::<SECTION_NUMBER>(section.number()),
        &[(Tag::Table, table), (Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, column)],
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Label {
    InvestigatorSheet,
    Pronunciation,
    Title,
    Initial,
    Change,
    Modifier,
    Sum,
    Specialization,
    BasePercent,
    OccupationPoints,
    InterestPoints,
    Name,
    Damage,
    UsesPerRound,
    Range,
    Ammunition,
    Malfunction,
    ArmorPoints,
    Notes,
}

impl Label {
    pub fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::InvestigatorSheet, Language::En(_)) => "Investigator Sheet",
            (Self::InvestigatorSheet, Language::Ja) => "探索者シート",
            (Self::Pronunciation, Language::En(_)) => "Pronunciation",
            (Self::Pronunciation, Language::Ja) => "読み",
            (Self::Title, Language::En(_)) => "Title",
            (Self::Title, Language::Ja) => "肩書",
            (Self::Initial, Language::En(_)) => "Initial",
            (Self::Initial, Language::Ja) => "初期値",
            (Self::Change, Language::En(_)) => "Change",
            (Self::Change, Language::Ja) => "変動値",
            (Self::Modifier, Language::En(_)) => "Modifier",
            (Self::Modifier, Language::Ja) => "修正値",
            (Self::Sum, Language::En(_)) => "Sum",
            (Self::Sum, Language::Ja) => "合計",
            (Self::Specialization, Language::En(_)) => "Specialization",
            (Self::Specialization, Language::Ja) => "専門分野",
            (Self::BasePercent, Language::En(_)) => "Base",
            (Self::BasePercent, Language::Ja) => "基本値",
            (Self::OccupationPoints, Language::En(_)) => "Occupation",
            (Self::OccupationPoints, Language::Ja) => "職業PT",
            (Self::InterestPoints, Language::En(_)) => "Interest",
            (Self::InterestPoints, Language::Ja) => "興味PT",
            (Self::Name, Language::En(_)) => "Name",
            (Self::Name, Language::Ja) => "名称",
            (Self::Damage, Language::En(_)) => "Damage",
            (Self::Damage, Language::Ja) => "ダメージ",
            (Self::UsesPerRound, Language::En(_)) => "Uses per Round",
            (Self::UsesPerRound, Language::Ja) => "回数",
            (Self::Range, Language::En(_)) => "Range",
            (Self::Range, Language::Ja) => "射程",
            (Self::Ammunition, Language::En(_)) => "Ammo",
            (Self::Ammunition, Language::Ja) => "装弾数",
            (Self::Malfunction, Language::En(_)) => "Malf.",
            (Self::Malfunction, Language::Ja) => "故障",
            (Self::ArmorPoints, Language::En(_)) => "Armor Points",
            (Self::ArmorPoints, Language::Ja) => "装甲値",
            (Self::Notes, Language::En(_)) => "Notes",
            (Self::Notes, Language::Ja) => "備考",
        }
    }

    pub fn dom<const SECTION_NUMBER: u16>(&self) -> Vec<Id> {
        const CHARACTERISTIC: Section = Section::Characteristic;
        const SKILL: Section = Section::Skill;
        const POSSESSION: Section = Section::Possession;
        const PROFILE: u16 = Section::Profile.number();
        let (entry, head) = (entry::<SECTION_NUMBER>, head::<SECTION_NUMBER>);
        match self {
            Self::InvestigatorSheet => {
                vec![Id::new(&[(Tag::Main, 0), (Tag::Section, SECTION_NUMBER), (Tag::H2, 0)])]
            }
            Self::Pronunciation => vec![entry(PROFILE, Tag::Dt, Profile::Name.numbers()[1], &[])],
            Self::Title => vec![entry(PROFILE, Tag::Dt, Profile::Occupation.numbers()[1], &[])],
            Self::Initial => vec![head(CHARACTERISTIC, 0, 2)],
            Self::Change => vec![head(CHARACTERISTIC, 0, 3), head(SKILL, 0, 6)],
            Self::Modifier => vec![head(CHARACTERISTIC, 0, 4), head(SKILL, 0, 7)],
            Self::Sum => vec![head(CHARACTERISTIC, 0, 5), head(SKILL, 0, 8)],
            Self::Specialization => vec![head(SKILL, 0, 2)],
            Self::BasePercent => vec![head(SKILL, 0, 3)],
            Self::OccupationPoints => vec![head(SKILL, 0, 4)],
            Self::InterestPoints => vec![head(SKILL, 0, 5)],
            Self::Name => vec![head(POSSESSION, 1, 1), head(POSSESSION, 2, 1)],
            Self::Damage => vec![head(POSSESSION, 1, 4)],
            Self::UsesPerRound => vec![head(POSSESSION, 1, 5)],
            Self::Range => vec![head(POSSESSION, 1, 6)],
            Self::Ammunition => vec![head(POSSESSION, 1, 7)],
            Self::Malfunction => vec![head(POSSESSION, 1, 8)],
            Self::ArmorPoints => vec![head(POSSESSION, 2, 3)],
            Self::Notes => vec![head(POSSESSION, 2, 4)],
        }
    }

    pub fn list() -> &'static [Label] {
        &[
            Self::InvestigatorSheet,
            Self::Pronunciation,
            Self::Title,
            Self::Initial,
            Self::Change,
            Self::Modifier,
            Self::Sum,
            Self::Specialization,
            Self::BasePercent,
            Self::OccupationPoints,
            Self::InterestPoints,
            Self::Name,
            Self::Damage,
            Self::UsesPerRound,
            Self::Range,
            Self::Ammunition,
            Self::Malfunction,
            Self::ArmorPoints,
            Self::Notes,
        ]
    }
}

impl Investigator {
    pub fn describe(&self, item: InvestigatorItem, language: Language) -> String {
        fn list(numbers: &[i32], labels: &[Label], language: Language) -> String {
            let parts: Vec<String> = numbers
                .iter()
                .zip(labels)
                .filter(|(number, _)| **number != 0)
                .map(|(number, label)| format!("{} {number}", label.display(language)))
                .collect();
            let sum = numbers.iter().sum::<i32>();
            if parts.is_empty() {
                format!("{sum}")
            } else {
                format!("{sum} ({})", parts.join(", "))
            }
        }
        fn table<const COLUMNS: usize>(rows: &[Row<COLUMNS>], labels: [&str; COLUMNS]) -> String {
            let lines = rows.iter().map(|row| {
                let [name, details @ ..] = row.0.as_slice() else {
                    return String::new();
                };
                let details: Vec<String> = details
                    .iter()
                    .zip(&labels[1..])
                    .filter(|(detail, _)| !detail.is_empty())
                    .map(|(detail, label)| String::from(format!("{label} {detail}").trim_start()))
                    .collect();
                if details.is_empty() {
                    name.clone()
                } else {
                    format!("{name} ({})", details.join(", "))
                }
            });
            lines.collect::<Vec<_>>().join("\n")
        }
        const CHARACTERISTIC: [Label; 3] = [Label::Initial, Label::Change, Label::Modifier];
        const SKILL: [Label; 5] = [
            Label::BasePercent,
            Label::OccupationPoints,
            Label::InterestPoints,
            Label::Change,
            Label::Modifier,
        ];
        if let Some(characteristic) = item.characteristic() {
            return list(&characteristic.project(self), &CHARACTERISTIC, language);
        }
        if let Some(attribute) = item.secondary_attribute() {
            return format!("{}", attribute.project(self));
        }
        if let Some(field) = item.wealth() {
            return self.wealth[field.index()].clone();
        }
        if let Some(entry) = item.backstory() {
            return String::from(entry.project(self).0);
        }
        if let Some(skill) = item.skill() {
            let points = self.skills[skill.index()];
            let own = (Specialty::custom(&skill).is_none() || points != SkillValue::ZERO)
                .then(|| list(&points.numbers(skill.derive(self)), &SKILL, language));
            let specializations = self
                .specializations
                .iter()
                .filter(|found| found.specialty.skill() == skill)
                .filter(|found| !found.name.is_empty() || found.points != SkillValue::ZERO)
                .map(|found| {
                    let numbers = list(&found.points.numbers(found.base.into()), &SKILL, language);
                    format!("{} {numbers}", found.display(language))
                });
            return own.into_iter().chain(specializations).collect::<Vec<_>>().join("\n");
        }
        match item {
            InvestigatorItem::Name => self.name.clone(),
            InvestigatorItem::Pronunciation => self.pronunciation.clone(),
            InvestigatorItem::Occupation => {
                let name = self.occupation.name(&self.occupation_name, language);
                let points = OccupationSkillPoints::display(self.occupation_skill_points, language);
                if points.is_empty() {
                    String::from(name)
                } else {
                    let label = SecondaryAttribute::OccupationSkillPoints.display(language);
                    format!("{name}\n{label} {points}")
                }
            }
            InvestigatorItem::Title => self.title.clone(),
            InvestigatorItem::Birthplace => self.birthplace.clone(),
            InvestigatorItem::Pronoun => self.pronoun.clone(),
            InvestigatorItem::Residence => self.residence.clone(),
            InvestigatorItem::Age => format!("{}", self.age),
            InvestigatorItem::Weapon => table(
                &self.weapons,
                [
                    "",
                    Possession::Weapon.display(language),
                    Section::Skill.display(language),
                    Label::Damage.display(language),
                    Label::UsesPerRound.display(language),
                    Label::Range.display(language),
                    Label::Ammunition.display(language),
                    Label::Malfunction.display(language),
                ],
            ),
            InvestigatorItem::Armor => table(
                &self.armors,
                [
                    "",
                    Possession::Armor.display(language),
                    Label::ArmorPoints.display(language),
                    Label::Notes.display(language),
                ],
            ),
            InvestigatorItem::Equipment => table(&self.equipment, [""; 4]),
            InvestigatorItem::KeyConnection => {
                let entry = self.key_connection.as_ref();
                String::from(entry.map_or("", |entry| entry.display(language)))
            }
            InvestigatorItem::Memos => self
                .memos
                .iter()
                .map(|memo| format!("{}\n{}", memo.title, memo.body))
                .collect::<Vec<_>>()
                .join("\n\n"),
            _ => String::new(),
        }
    }

    pub fn draw_option<const DIV_NUMBER: u16>(
        n: u16,
        record: Option<&Record<Self>>,
        conflicted: bool,
        language: Language,
    ) -> Command {
        Command::SetText {
            id:    Id::new(&[(Tag::Header, 0), (Tag::Div, DIV_NUMBER), (Tag::Button, n)]),
            value: record
                .map(|record| conflict::mark(&record.name, conflicted, language))
                .unwrap_or_default(),
        }
    }

    pub fn draw<const BUTTON_NUMBER: u16, const SECTION_NUMBER: u16>(
        record: &Record<Self>,
        specialties: &[Specialty],
        language: Language,
    ) -> Vec<Command> {
        let button = Id::new(&[(Tag::Header, 0), (Tag::Button, BUTTON_NUMBER)]);
        let name = Command::SetText { id: button, value: record.name.clone() };
        let mut commands: Vec<Command> = once(name)
            .chain(
                Profile::list()
                    .iter()
                    .flat_map(|field| field.draw::<SECTION_NUMBER>(record, language)),
            )
            .chain(Characteristic::list().iter().flat_map(|c| c.draw::<SECTION_NUMBER>(record)))
            .chain(SecondaryAttribute::list().iter().map(|a| a.draw::<SECTION_NUMBER>(record)))
            .collect();
        commands.extend(
            Skill::list()
                .iter()
                .flat_map(|skill| skill.draw::<SECTION_NUMBER>(record, specialties, language)),
        );
        commands.extend(
            Possession::list()
                .iter()
                .flat_map(|possession| possession.draw::<SECTION_NUMBER>(record)),
        );
        commands.extend(
            Backstory::list().iter().flat_map(|entry| entry.draw::<SECTION_NUMBER>(record)),
        );
        commands
            .extend((0..MEMO_SLOTS).flat_map(|slot| Memo::draw::<SECTION_NUMBER>(slot, record)));
        commands
    }

    pub fn draw_label<const SECTION_NUMBER: u16>(language: Language) -> Vec<Command> {
        let mut labels: Vec<(Id, &'static str)> = Label::list()
            .iter()
            .flat_map(|label| {
                label.dom::<SECTION_NUMBER>().into_iter().map(|id| (id, label.display(language)))
            })
            .collect();
        labels.extend([
            (head::<SECTION_NUMBER>(Section::Skill, 0, 1), Section::Skill.display(language)),
            (
                head::<SECTION_NUMBER>(Section::Possession, 1, 2),
                Possession::Weapon.display(language),
            ),
            (head::<SECTION_NUMBER>(Section::Possession, 1, 3), Section::Skill.display(language)),
            (
                head::<SECTION_NUMBER>(Section::Possession, 2, 2),
                Possession::Armor.display(language),
            ),
        ]);
        labels.extend(
            Section::list()
                .iter()
                .map(|s| (s.dom::<SECTION_NUMBER>()[0].clone(), s.display(language))),
        );
        labels.extend(
            Profile::list()
                .iter()
                .map(|p| (p.dom::<SECTION_NUMBER>()[0].clone(), p.display(language))),
        );
        labels.extend(
            Characteristic::list()
                .iter()
                .map(|c| (c.dom::<SECTION_NUMBER>()[0].clone(), c.display(language))),
        );
        labels.extend(
            SecondaryAttribute::list()
                .iter()
                .map(|a| (a.dom::<SECTION_NUMBER>()[0].clone(), a.display(language))),
        );
        labels.extend(
            Possession::list()
                .iter()
                .map(|p| (p.dom::<SECTION_NUMBER>()[0].clone(), p.display(language))),
        );
        labels.extend(
            WealthField::list()
                .iter()
                .map(|w| (w.dom::<SECTION_NUMBER>()[0].clone(), w.display(language))),
        );
        labels.extend(
            Backstory::list()
                .iter()
                .map(|b| (b.dom::<SECTION_NUMBER>()[0].clone(), b.display(language))),
        );
        let mut commands: Vec<Command> = labels
            .into_iter()
            .map(|(id, label)| Command::SetText { id, value: String::from(label) })
            .collect();
        commands.extend(
            Skill::list().iter().flat_map(|skill| skill.draw_label::<SECTION_NUMBER>(language)),
        );
        commands
    }
}

impl Investigator {
    pub fn write<const SECTION_NUMBER: u16>(
        &mut self,
        specialties: &mut Vec<Specialty>,
        id: &Id,
        text: &str,
    ) -> Option<()> {
        let path: Vec<_> = id.0.iter().map(|segment| (segment.tag, segment.n)).collect();
        let path = path.strip_prefix(&[(Tag::Main, 0), (Tag::Section, SECTION_NUMBER)][..])?;
        let [(Tag::Section, part), path @ ..] = path else {
            return None;
        };
        match (Section::from_number(*part)?, path) {
            (Section::Profile, [(Tag::Dl, 0), (Tag::Dd, n), cell @ ..]) => {
                let before = self.clone();
                Profile::write(self, *n, cell, text)?;
                self.follow(&before);
            }
            (
                Section::Characteristic,
                [
                    (Tag::Table, 0),
                    (Tag::Tbody, 0),
                    (Tag::Tr, n),
                    (Tag::Td, column),
                    (Tag::Input, 0),
                ],
            ) => {
                let before = self.clone();
                Characteristic::from_number(*n)?.write(self, *column, text)?;
                self.follow(&before);
            }
            (Section::SecondaryAttribute, [(Tag::Dl, 0), (Tag::Dd, n), (Tag::Input, 0)]) => {
                SecondaryAttribute::from_number(*n)?.write(self, text)?;
            }
            (Section::Skill, [(Tag::Table, 0), (Tag::Tbody, 0), (Tag::Tr, row), cell @ ..]) => {
                Skill::write(self, specialties, *row, cell, text)?;
            }
            (Section::Possession, cell) => Possession::write(self, cell, text)?,
            (Section::Backstory, [(Tag::Dl, 0), (_, n), cell]) => {
                Backstory::from_number(*n)?.write(self, cell, text)?;
            }
            (Section::Memo, [(Tag::Dl, 0), (_, n), cell]) => {
                Memo::write(self, usize::from(n.checked_sub(*part)?), cell, text)?;
            }
            _ => return None,
        }
        Some(())
    }

    pub fn keep_possessions(&mut self, present: Self) {
        self.weapons = present.weapons;
        self.armors = present.armors;
        self.equipment = present.equipment;
        self.wealth = present.wealth;
    }

    fn follow(&mut self, before: &Self) {
        let changed = |list: &[Characteristic]| {
            list.iter().any(|characteristic| characteristic.sum(self) != characteristic.sum(before))
        };
        let hit_points = changed(&[Characteristic::Constitution, Characteristic::Size]);
        let magic_points = changed(&[Characteristic::Power]);
        let build = changed(&[Characteristic::Strength, Characteristic::Size]);
        let move_rate = build || changed(&[Characteristic::Dexterity]) || self.age != before.age;
        if hit_points {
            self.hit_points = HitPoints::derive(self);
        }
        if magic_points {
            self.magic_points = MagicPoints::derive(self);
        }
        if build {
            self.build = Build::derive(self);
        }
        if move_rate {
            self.move_rate = MoveRate::derive(self);
        }
        if self.sanity == Sanity::derive(before) {
            self.sanity = Sanity::derive(self);
        }
        let base = |investigator: &Self| {
            let base = Skill::LanguageOwn.derive(investigator);
            Specialization::new(Specialty::LanguageOwn, base).base
        };
        let (from, to) = (base(before), base(self));
        for found in &mut self.specializations {
            if found.specialty == Specialty::LanguageOwn && found.base == from {
                found.base = to;
            }
        }
    }
}

impl Section {
    pub fn from_number(number: u16) -> Option<Self> {
        Self::list().iter().find(|part| part.number() == number).copied()
    }

    pub fn dom<const SECTION_NUMBER: u16>(&self) -> [Id; 2] {
        [
            join(sheet::<SECTION_NUMBER>(self.number()), &[(Tag::H3, 0)]),
            Id::new(&sheet::<SECTION_NUMBER>(self.number())),
        ]
    }
}

impl Profile {
    pub fn number(&self) -> u16 {
        self.numbers()[0]
    }

    pub fn from_number(number: u16) -> Option<Self> {
        Self::list().iter().find(|field| field.numbers().contains(&number)).copied()
    }

    pub fn editable(&self) -> bool {
        !matches!(self, Self::Created | Self::Modified)
    }

    pub fn dom<const SECTION_NUMBER: u16>(&self) -> Vec<Id> {
        const PART: u16 = Section::Profile.number();
        let input = |id| entry::<SECTION_NUMBER>(PART, Tag::Dd, id, &[(Tag::Input, 0)]);
        let ids = self.numbers();
        let mut dom = Vec::from([entry::<SECTION_NUMBER>(PART, Tag::Dt, ids[0], &[])]);
        match self {
            Self::Created | Self::Modified => {
                dom.push(entry::<SECTION_NUMBER>(PART, Tag::Dd, ids[0], &[]))
            }
            Self::Name => dom.extend([input(ids[0]), input(ids[1])]),
            Self::Occupation => dom.extend([input(ids[0]), input(ids[1])]),
            Self::Age => dom.extend([
                entry::<SECTION_NUMBER>(PART, Tag::Dd, ids[0], &[(Tag::Label, 0), (Tag::Input, 0)]),
                entry::<SECTION_NUMBER>(
                    PART,
                    Tag::Dd,
                    ids[0],
                    &[(Tag::Label, 0), (Tag::Button, 1)],
                ),
                entry::<SECTION_NUMBER>(
                    PART,
                    Tag::Dd,
                    ids[0],
                    &[(Tag::Label, 0), (Tag::Button, 2)],
                ),
            ]),
            _ => dom.push(input(ids[0])),
        }
        dom
    }

    fn write(
        investigator: &mut Investigator,
        number: u16,
        cell: &[(Tag, u16)],
        text: &str,
    ) -> Option<()> {
        let field = Self::from_number(number)?;
        let first = field.number() == number;
        let target = match (field, cell) {
            (Self::Age, [(Tag::Label, 0), (Tag::Input, 0)]) => {
                investigator.age = read_number(text)?;
                return Some(());
            }
            (Self::Age, [(Tag::Label, 0), (Tag::Button, 1)]) => {
                investigator.age = investigator.age.saturating_sub(1);
                return Some(());
            }
            (Self::Age, [(Tag::Label, 0), (Tag::Button, 2)]) => {
                investigator.age = investigator.age.saturating_add(1);
                return Some(());
            }
            (Self::Occupation, [(Tag::Input, 0)]) if first => {
                let known = Occupation::list().iter().filter(|known| **known != Occupation::Custom);
                let known = known.copied().find(|known| {
                    Language::list().iter().any(|&language| known.display(language) == text.trim())
                });
                investigator.occupation = known.unwrap_or(Occupation::Custom);
                investigator.occupation_name =
                    if known.is_some() { String::new() } else { String::from(text) };
                return Some(());
            }
            (Self::Occupation, [(Tag::Input, 0)]) => &mut investigator.title,
            (Self::Name, [(Tag::Input, 0)]) if first => &mut investigator.name,
            (Self::Name, [(Tag::Input, 0)]) => &mut investigator.pronunciation,
            (Self::Birthplace, [(Tag::Input, 0)]) => &mut investigator.birthplace,
            (Self::Pronoun, [(Tag::Input, 0)]) => &mut investigator.pronoun,
            (Self::Residence, [(Tag::Input, 0)]) => &mut investigator.residence,
            _ => return None,
        };
        *target = String::from(text);
        Some(())
    }

    pub fn project(record: &Record<Investigator>) -> ([Stamp; 2], Occupation, [&str; 7], u16) {
        (
            [record.head.get::<Created>().0, record.head.get::<Modified>().0],
            record.occupation,
            [
                &record.name,
                &record.pronunciation,
                &record.occupation_name,
                &record.title,
                &record.birthplace,
                &record.pronoun,
                &record.residence,
            ],
            record.age,
        )
    }

    pub fn draw<const SECTION_NUMBER: u16>(
        &self,
        record: &Record<Investigator>,
        language: Language,
    ) -> Vec<Command> {
        let (
            [created, modified],
            occupation,
            [name, pronunciation, occupation_name, title, birthplace, pronoun, residence],
            age,
        ) = Self::project(record);
        let date = |stamp| match stamp {
            Stamp::ZERO => String::new(),
            stamp => time::display(stamp, language, (Unit::Year, Unit::Day), Format::Iso),
        };
        let values = match self {
            Self::Created => vec![date(created)],
            Self::Modified => vec![date(modified)],
            Self::Name => vec![String::from(name), String::from(pronunciation)],
            Self::Birthplace => vec![String::from(birthplace)],
            Self::Pronoun => vec![String::from(pronoun)],
            Self::Occupation => {
                vec![String::from(occupation.name(occupation_name, language)), String::from(title)]
            }
            Self::Residence => vec![String::from(residence)],
            Self::Age => vec![format!("{age}")],
        };
        self.dom::<SECTION_NUMBER>()
            .into_iter()
            .skip(1)
            .zip(values)
            .map(|(id, value)| {
                if self.editable() {
                    Command::SetValue { id, value }
                } else {
                    Command::SetText { id, value }
                }
            })
            .collect()
    }
}

impl Characteristic {
    pub fn dom<const SECTION_NUMBER: u16>(&self) -> [Id; 5] {
        let mut path = sheet::<SECTION_NUMBER>(Section::Characteristic.number());
        path.extend([(Tag::Table, 0), (Tag::Tbody, 0), (Tag::Tr, self.number())]);
        let cell = |column, input: bool| {
            let mut tail = Vec::from([(Tag::Td, column)]);
            if input {
                tail.push((Tag::Input, 0));
            }
            join(path.clone(), &tail)
        };
        [
            join(path.clone(), &[(Tag::Th, 0)]),
            cell(1, true),
            cell(2, true),
            cell(3, true),
            cell(4, false),
        ]
    }

    fn write(&self, investigator: &mut Investigator, column: u16, text: &str) -> Option<()> {
        let (initial, change, modifier) = &mut investigator.characteristics[self.index()];
        match column {
            1 => *initial = read_number(text)?,
            2 => *change = read_number(text)?,
            3 => *modifier = read_number(text)?,
            _ => return None,
        }
        Some(())
    }

    pub fn draw<const SECTION_NUMBER: u16>(&self, investigator: &Investigator) -> [Command; 4] {
        let [_, initial, change, modifier, sum] = self.dom::<SECTION_NUMBER>();
        let numbers = self.project(investigator).map(|number| format!("{number}"));
        let [initial_value, change_value, modifier_value] = numbers;
        [
            Command::SetValue { id: initial, value: initial_value },
            Command::SetValue { id: change, value: change_value },
            Command::SetValue { id: modifier, value: modifier_value },
            Command::SetText { id: sum, value: format!("{}", self.sum(investigator)) },
        ]
    }
}

impl SecondaryAttribute {
    pub fn from_number(number: u16) -> Option<Self> {
        Self::list().iter().find(|attribute| attribute.number() == number).copied()
    }

    pub fn list() -> &'static [Self] {
        &[
            Self::HitPoints,
            Self::MagicPoints,
            Self::Luck,
            Self::Sanity,
            Self::Build,
            Self::DamageBonus,
            Self::MoveRate,
            Self::OccupationSkillPoints,
            Self::InterestSkillPoints,
        ]
    }

    pub fn editable(&self) -> bool {
        matches!(self, Self::Luck | Self::Sanity)
    }

    pub fn dom<const SECTION_NUMBER: u16>(&self) -> [Id; 2] {
        const PART: u16 = Section::SecondaryAttribute.number();
        let tail: &[(Tag, u16)] = if self.editable() { &[(Tag::Input, 0)] } else { &[] };
        [
            entry::<SECTION_NUMBER>(PART, Tag::Dt, self.number(), &[]),
            entry::<SECTION_NUMBER>(PART, Tag::Dd, self.number(), tail),
        ]
    }

    fn write(&self, investigator: &mut Investigator, text: &str) -> Option<()> {
        match self {
            Self::Luck => investigator.luck = read_number(text)?,
            Self::Sanity => investigator.sanity = read_number(text)?,
            _ => return None,
        }
        Some(())
    }

    pub fn project(&self, investigator: &Investigator) -> i32 {
        match self {
            Self::HitPoints => investigator.hit_points.into(),
            Self::MagicPoints => investigator.magic_points.into(),
            Self::Luck => investigator.luck.into(),
            Self::Sanity => investigator.sanity.into(),
            Self::Build | Self::DamageBonus => investigator.build.into(),
            Self::MoveRate => investigator.move_rate.into(),
            Self::OccupationSkillPoints => OccupationSkillPoints::derive(investigator).1,
            Self::InterestSkillPoints => InterestSkillPoints::derive(investigator).1,
        }
    }

    pub fn draw<const SECTION_NUMBER: u16>(&self, investigator: &Investigator) -> Command {
        let [_, id] = self.dom::<SECTION_NUMBER>();
        let number = self.project(investigator);
        let value = match self {
            Self::DamageBonus => dice::display(&[DamageBonus::derive(number)]),
            _ => format!("{number}"),
        };
        if self.editable() {
            Command::SetValue { id, value }
        } else {
            Command::SetText { id, value }
        }
    }
}

enum SpecializationCell {
    Input(Id),
    Hidden(Id),
}

struct SkillCells {
    name:           Id,
    specialization: SpecializationCell,
    base:           Id,
    occupation:     Id,
    interest:       Id,
    change:         Id,
    modifier:       Id,
    sum:            Id,
}

impl Skill {
    pub fn free_row(&self) -> Option<u16> {
        match self {
            Self::ArtAndCraft => Some(self.number() + ArtAndCraft::Custom.number()),
            Self::Fighting => Some(self.number() + Fighting::Custom.number()),
            Self::Firearms => Some(self.number() + Firearms::Custom.number()),
            Self::LanguageOther => Some(self.number() + 1),
            Self::Pilot => Some(self.number() + Pilot::Custom.number()),
            Self::Science => Some(self.number() + Science::Custom.number()),
            Self::Survival => Some(self.number() + Survival::Custom.number()),
            _ => None,
        }
    }

    pub fn rows(&self) -> Vec<u16> {
        let mut rows = Vec::from([self.number()]);
        rows.extend(self.free_row());
        rows
    }

    pub fn from_row(row: u16) -> Option<(Self, bool)> {
        Self::list().iter().find_map(|skill| {
            if skill.number() == row {
                Some((skill.clone(), false))
            } else if skill.free_row() == Some(row) {
                Some((skill.clone(), true))
            } else {
                None
            }
        })
    }

    fn row_path<const SECTION_NUMBER: u16>(row: u16) -> Vec<(Tag, u16)> {
        let mut path = sheet::<SECTION_NUMBER>(Section::Skill.number());
        path.extend([(Tag::Table, 0), (Tag::Tbody, 0), (Tag::Tr, row)]);
        path
    }

    fn cells<const SECTION_NUMBER: u16>(row: u16) -> SkillCells {
        let path = Self::row_path::<SECTION_NUMBER>(row);
        let cell = |column, input: bool| {
            let mut tail = Vec::from([(Tag::Td, column)]);
            if input {
                tail.push((Tag::Input, 0));
            }
            join(path.clone(), &tail)
        };
        let specialization = match Self::from_row(row) {
            Some((Self::LanguageOwn | Self::Custom, _) | (_, true)) => {
                SpecializationCell::Input(cell(1, true))
            }
            Some((skill, false)) if skill.free_row().is_some() => SpecializationCell::Input(join(
                path.clone(),
                &[(Tag::Td, 1), (Tag::Label, 0), (Tag::Input, 0)],
            )),
            _ => SpecializationCell::Hidden(cell(1, false)),
        };
        SkillCells {
            name: join(path.clone(), &[(Tag::Th, 0)]),
            specialization,
            base: cell(2, false),
            occupation: cell(3, true),
            interest: cell(4, true),
            change: cell(5, true),
            modifier: cell(6, true),
            sum: cell(7, false),
        }
    }

    fn derive(&self, investigator: &Investigator) -> i32 {
        match self {
            Self::Dodge => Characteristic::Dexterity.target(investigator).1,
            Self::LanguageOwn => Characteristic::Education.sum(investigator),
            _ => self.base_percent().into(),
        }
    }

    fn is_listed(&self) -> bool {
        self.free_row().is_some() && *self != Self::LanguageOther
    }

    fn find_chosen(&self, specialties: &[Specialty]) -> Option<Specialty> {
        specialties.iter().find(|specialty| specialty.skill() == *self).copied()
    }

    fn position(
        &self,
        investigator: &Investigator,
        specialties: &[Specialty],
        free: bool,
    ) -> Option<usize> {
        let mut found = investigator
            .specializations
            .iter()
            .enumerate()
            .filter(|(_, found)| found.specialty.skill() == *self);
        let position = if self.is_listed() && !free {
            match self.find_chosen(specialties) {
                Some(specialty) => found.find(|(_, found)| found.specialty == specialty),
                None => found
                    .find(|(_, found)| found.specialty.known() && found.points != SkillValue::ZERO),
            }
        } else {
            found
                .filter(|(_, found)| !found.specialty.known())
                .nth(usize::from(free && *self == Self::LanguageOther))
        };
        position.map(|(position, _)| position)
    }

    pub fn project<'a>(
        &self,
        investigator: &'a Investigator,
        specialties: &[Specialty],
    ) -> Vec<(Option<Cow<'a, Specialization>>, [i32; 5])> {
        let base = self.derive(investigator);
        [false, true]
            .into_iter()
            .zip(self.rows())
            .map(|(free, _)| {
                let position = self.position(investigator, specialties, free);
                let found = position.map(|position| &investigator.specializations[position]);
                let chosen = self.find_chosen(specialties).filter(|_| self.is_listed() && !free);
                match (found, chosen) {
                    (Some(found), _) => {
                        (Some(Cow::Borrowed(found)), found.points.numbers(found.base.into()))
                    }
                    (None, Some(specialty)) => {
                        let base = specialty.base_percent().into();
                        let blank = Specialization::new(specialty, base);
                        (Some(Cow::Owned(blank)), SkillValue::ZERO.numbers(base))
                    }
                    (None, None) if free => (None, SkillValue::ZERO.numbers(base)),
                    (None, None) => (None, investigator.skills[self.index()].numbers(base)),
                }
            })
            .collect()
    }

    pub fn sum(&self, investigator: &Investigator, specialties: &[Specialty]) -> Vec<i32> {
        self.project(investigator, specialties)
            .into_iter()
            .map(|(_, numbers)| numbers.iter().sum())
            .collect()
    }

    fn write_free<'a>(
        &self,
        investigator: &'a mut Investigator,
        free: bool,
    ) -> Option<&'a mut Specialization> {
        let specialty = Specialty::custom(self)?;
        loop {
            if let Some(position) = self.position(investigator, &[], free) {
                return investigator.specializations.get_mut(position);
            }
            let mut blank = Specialization::new(specialty, self.derive(investigator));
            if !self.is_listed() {
                blank.points = replace(&mut investigator.skills[self.index()], SkillValue::ZERO);
            }
            investigator.specializations.push(blank);
        }
    }

    fn write_points<'a>(
        &self,
        investigator: &'a mut Investigator,
        specialties: &[Specialty],
        free: bool,
    ) -> Option<&'a mut SkillValue> {
        if let Some(position) = self.position(investigator, specialties, free) {
            return Some(&mut investigator.specializations[position].points);
        }
        if free {
            return self.write_free(investigator, free).map(|found| &mut found.points);
        }
        if let Some(specialty) = self.find_chosen(specialties).filter(|_| self.is_listed()) {
            let blank = Specialization::new(specialty, specialty.base_percent().into());
            investigator.specializations.push(blank);
            return investigator.specializations.last_mut().map(|found| &mut found.points);
        }
        Some(&mut investigator.skills[self.index()])
    }

    fn choose(
        &self,
        investigator: &mut Investigator,
        specialties: &mut Vec<Specialty>,
        specialty: Option<Specialty>,
    ) -> Option<()> {
        specialties.retain(|chosen| chosen.skill() != *self);
        specialties.extend(specialty);
        if specialty.is_some() && investigator.skills[self.index()] != SkillValue::ZERO {
            let points = investigator.skills[self.index()];
            let found = self.write_points(investigator, specialties, false)?;
            if *found == SkillValue::ZERO {
                *found = points;
                investigator.skills[self.index()] = SkillValue::ZERO;
            }
        }
        Some(())
    }

    fn write_name(
        &self,
        investigator: &mut Investigator,
        specialties: &mut Vec<Specialty>,
        free: bool,
        text: &str,
    ) -> Option<()> {
        let listed = self.is_listed() && !free;
        if listed {
            let specialty = Specialty::find(self, text.trim());
            if specialty.is_some() || text.trim().is_empty() {
                return self.choose(investigator, specialties, specialty);
            }
        }
        let found = self.write_free(investigator, free || listed)?;
        if listed && !found.name.is_empty() {
            return None;
        }
        found.name = String::from(text);
        Some(())
    }

    fn write(
        investigator: &mut Investigator,
        specialties: &mut Vec<Specialty>,
        row: u16,
        cell: &[(Tag, u16)],
        text: &str,
    ) -> Option<()> {
        let (skill, free) = Self::from_row(row)?;
        match cell {
            [(Tag::Td, 1), (Tag::Div, 0), (Tag::Button, n)] => {
                let number = u8::try_from(*n).ok()?;
                let specialty = Specialty::from_numbers(skill.index() as u8, number)
                    .filter(Specialty::known)?;
                skill.choose(investigator, specialties, Some(specialty))?;
            }
            [(Tag::Td, 1), (Tag::Label, 0), (Tag::Input, 0)] | [(Tag::Td, 1), (Tag::Input, 0)] => {
                skill.write_name(investigator, specialties, free, text)?;
            }
            [(Tag::Td, column @ 3..=6), (Tag::Input, 0)] => {
                let points = skill.write_points(investigator, specialties, free)?;
                match column {
                    3 => points.set(OccupationPoints(read_number(text)?)),
                    4 => points.set(InterestPoints(read_number(text)?)),
                    5 => points.set(Change(read_number(text)?)),
                    _ => points.set(Modifier(read_number(text)?)),
                }
            }
            _ => return None,
        }
        let base = skill.derive(investigator);
        while let Some(last) =
            investigator.specializations.iter().rposition(|found| found.specialty.skill() == skill)
        {
            let found = &investigator.specializations[last];
            if found.specialty.known() || *found != Specialization::new(found.specialty, base) {
                break;
            }
            investigator.specializations.remove(last);
        }
        Some(())
    }

    pub fn draw<const SECTION_NUMBER: u16>(
        &self,
        investigator: &Investigator,
        specialties: &[Specialty],
        language: Language,
    ) -> Vec<Command> {
        let mut commands = Vec::new();
        for (row, (specialization, numbers)) in
            self.rows().into_iter().zip(self.project(investigator, specialties))
        {
            let sum: i32 = numbers.iter().sum();
            let [base, occupation, interest, change, modifier] =
                numbers.map(|number| format!("{number}"));
            let cells = Self::cells::<SECTION_NUMBER>(row);
            if let SpecializationCell::Input(id) = cells.specialization {
                let value = specialization.as_deref().map_or("", |found| found.display(language));
                commands.push(Command::SetValue { id, value: String::from(value) });
            }
            commands.extend([
                Command::SetText { id: cells.base, value: base },
                Command::SetValue { id: cells.occupation, value: occupation },
                Command::SetValue { id: cells.interest, value: interest },
                Command::SetValue { id: cells.change, value: change },
                Command::SetValue { id: cells.modifier, value: modifier },
                Command::SetText { id: cells.sum, value: format!("{sum}") },
            ]);
        }
        commands
    }

    pub fn draw_label<const SECTION_NUMBER: u16>(&self, language: Language) -> Vec<Command> {
        let mut commands = Vec::new();
        for row in self.rows() {
            let cells = Self::cells::<SECTION_NUMBER>(row);
            commands.push(Command::SetText {
                id:    cells.name.clone(),
                value: String::from(self.display(language)),
            });
            if let SpecializationCell::Hidden(id) = cells.specialization {
                commands.extend([
                    Command::SetAttribute {
                        id:        cells.name,
                        attribute: Attribute::Colspan,
                        value:     String::from("2"),
                    },
                    Command::SetAttribute {
                        id,
                        attribute: Attribute::Hidden,
                        value: String::new(),
                    },
                ]);
            }
        }
        commands.extend(
            self.options::<SECTION_NUMBER>(language)
                .into_iter()
                .map(|(id, value)| Command::SetText { id, value }),
        );
        commands
    }

    fn options<const SECTION_NUMBER: u16>(&self, language: Language) -> Vec<(Id, String)> {
        let named = |n: u16, name: &str| {
            let tail = [(Tag::Td, 1), (Tag::Div, 0), (Tag::Button, n)];
            (join(Self::row_path::<SECTION_NUMBER>(self.number()), &tail), String::from(name))
        };
        match self {
            Self::ArtAndCraft => ArtAndCraft::list()
                .iter()
                .filter(|a| **a != ArtAndCraft::Custom)
                .map(|a| named(a.number(), a.display(language)))
                .collect(),
            Self::Fighting => Fighting::list()
                .iter()
                .filter(|f| **f != Fighting::Custom)
                .map(|f| named(f.number(), f.display(language)))
                .collect(),
            Self::Firearms => Firearms::list()
                .iter()
                .filter(|f| **f != Firearms::Custom)
                .map(|f| named(f.number(), f.display(language)))
                .collect(),
            Self::Pilot => Pilot::list()
                .iter()
                .filter(|p| **p != Pilot::Custom)
                .map(|p| named(p.number(), p.display(language)))
                .collect(),
            Self::Science => Science::list()
                .iter()
                .filter(|s| **s != Science::Custom)
                .map(|s| named(s.number(), s.display(language).unwrap_or("")))
                .collect(),
            Self::Survival => Survival::list()
                .iter()
                .filter(|s| **s != Survival::Custom)
                .map(|s| named(s.number(), s.display(language)))
                .collect(),
            _ => Vec::new(),
        }
    }
}

impl Possession {
    pub fn from_number(number: u16) -> Option<Self> {
        Self::list().iter().find(|possession| possession.number() == number).copied()
    }

    pub fn list() -> &'static [Self] {
        &[Self::Weapon, Self::Armor, Self::Equipment, Self::Wealth]
    }

    pub fn dom<const SECTION_NUMBER: u16>(&self) -> [Id; 2] {
        const PART: u16 = Section::Possession.number();
        let tail: &[(Tag, u16)] = match self {
            Self::Weapon => &[(Tag::Table, 1)],
            Self::Armor => &[(Tag::Table, 2)],
            Self::Equipment => &[(Tag::Dl, EQUIPMENT_LIST)],
            Self::Wealth => &[(Tag::Dl, WEALTH_LIST)],
        };
        [
            join(sheet::<SECTION_NUMBER>(PART), &[(Tag::P, self.number())]),
            join(sheet::<SECTION_NUMBER>(PART), tail),
        ]
    }

    pub fn cells<const SECTION_NUMBER: u16>(&self) -> Vec<Id> {
        let (rows, columns) = match self {
            Self::Weapon => (WEAPON_ROWS, WEAPON_COLUMNS),
            Self::Armor => (ARMOR_ROWS, ARMOR_COLUMNS),
            Self::Equipment => {
                let [_, list] = self.dom::<SECTION_NUMBER>();
                return (1..=EQUIPMENT_ROWS)
                    .flat_map(|row| {
                        let list = list.clone();
                        let mut path: Vec<_> = list.0.iter().map(|s| (s.tag, s.n)).collect();
                        path.push((Tag::Dt, row));
                        let name = join(path, &[(Tag::Input, 0)]);
                        core::iter::once(name).chain((1..=EQUIPMENT_DETAILS).map(move |detail| {
                            let mut path: Vec<_> = list.0.iter().map(|s| (s.tag, s.n)).collect();
                            path.push((Tag::Dd, (row - 1) * EQUIPMENT_DETAILS + detail));
                            join(path, &[(Tag::Input, 0)])
                        }))
                    })
                    .collect();
            }
            Self::Wealth => {
                return WealthField::list()
                    .iter()
                    .flat_map(WealthField::dom::<SECTION_NUMBER>)
                    .collect();
            }
        };
        let [_, table] = self.dom::<SECTION_NUMBER>();
        (0..=rows)
            .flat_map(|row| {
                let table = table.clone();
                (1..=columns).map(move |column| {
                    let path = table.0.iter().map(|s| (s.tag, s.n)).collect();
                    match row {
                        0 => join(path, &[(Tag::Thead, 0), (Tag::Tr, 0), (Tag::Th, column)]),
                        _ => join(
                            path,
                            &[(Tag::Tbody, 0), (Tag::Tr, row), (Tag::Td, column), (Tag::Input, 0)],
                        ),
                    }
                })
            })
            .collect()
    }
}

impl Possession {
    fn write(investigator: &mut Investigator, cell: &[(Tag, u16)], text: &str) -> Option<()> {
        let index = |n: u16| Some(usize::from(n.checked_sub(1)?));
        match cell {
            [
                (Tag::Table, table),
                (Tag::Tbody, 0),
                (Tag::Tr, row),
                (Tag::Td, column),
                (Tag::Input, 0),
            ] => {
                let (row, column) = (index(*row)?, index(*column)?);
                match table {
                    1 if row < WEAPON_ROWS.into() => {
                        write_cell(&mut investigator.weapons, row, column, text)
                    }
                    2 if row < ARMOR_ROWS.into() => {
                        write_cell(&mut investigator.armors, row, column, text)
                    }
                    _ => None,
                }
            }
            [(Tag::Dl, EQUIPMENT_LIST), (Tag::Dt, row @ ..=EQUIPMENT_ROWS), (Tag::Input, 0)] => {
                write_cell(&mut investigator.equipment, index(*row)?, 0, text)
            }
            [(Tag::Dl, EQUIPMENT_LIST), (Tag::Dd, detail), (Tag::Input, 0)] => {
                const DETAILS: usize = EQUIPMENT_DETAILS as usize;
                let detail = index(*detail)?;
                let (row, column) = (detail / DETAILS, detail % DETAILS + 1);
                (row < EQUIPMENT_ROWS.into())
                    .then(|| write_cell(&mut investigator.equipment, row, column, text))?
            }
            [(Tag::Dl, WEALTH_LIST), (Tag::Dd, n), (Tag::Input, 0)] => {
                let field = WealthField::from_number(*n)?;
                investigator.wealth[field.index()] = String::from(text);
                Some(())
            }
            _ => None,
        }
    }

    pub fn project<'a>(&self, investigator: &'a Investigator) -> Vec<&'a str> {
        fn list<const COLUMNS: usize>(rows: &[Row<COLUMNS>], count: u16) -> Vec<&str> {
            (0..usize::from(count))
                .flat_map(|row| {
                    (0..COLUMNS)
                        .map(move |column| rows.get(row).map_or("", |row| row.0[column].as_str()))
                })
                .collect()
        }
        match self {
            Self::Weapon => list(&investigator.weapons, WEAPON_ROWS),
            Self::Armor => list(&investigator.armors, ARMOR_ROWS),
            Self::Equipment => list(&investigator.equipment, EQUIPMENT_ROWS),
            Self::Wealth => investigator.wealth.iter().map(String::as_str).collect(),
        }
    }

    pub fn draw<const SECTION_NUMBER: u16>(&self, investigator: &Investigator) -> Vec<Command> {
        self.cells::<SECTION_NUMBER>()
            .into_iter()
            .filter(|id| id.0.last().is_some_and(|segment| segment.tag == Tag::Input))
            .zip(self.project(investigator))
            .map(|(id, value)| Command::SetValue { id, value: String::from(value) })
            .collect()
    }
}

impl WealthField {
    pub const fn index(&self) -> usize {
        self.number() as usize - 1
    }

    pub const fn number(&self) -> u16 {
        match self {
            Self::SpendingLevel => 1,
            Self::Cash => 2,
            Self::Assets => 3,
        }
    }

    pub fn from_number(number: u16) -> Option<Self> {
        Self::list().iter().find(|field| field.number() == number).copied()
    }

    pub fn list() -> &'static [Self] {
        &[Self::SpendingLevel, Self::Cash, Self::Assets]
    }

    pub fn dom<const SECTION_NUMBER: u16>(&self) -> [Id; 2] {
        let mut path = sheet::<SECTION_NUMBER>(Section::Possession.number());
        path.push((Tag::Dl, WEALTH_LIST));
        [
            join(path.clone(), &[(Tag::Dt, self.number())]),
            join(path, &[(Tag::Dd, self.number()), (Tag::Input, 0)]),
        ]
    }
}

impl Backstory {
    pub fn from_number(number: u16) -> Option<Self> {
        Self::list().into_iter().find(|entry| entry.number() == number)
    }

    pub fn list() -> [Self; 10] {
        [
            Self::PersonalDescription,
            Self::IdeologyAndBeliefs,
            Self::SignificantPeople,
            Self::MeaningfulLocation,
            Self::TreasuredPossession,
            Self::Trait,
            Self::InjuriesAndScars,
            Self::PhobiasAndManias,
            Self::ArcaneTomesAndSpells,
            Self::EncountersWithStrangeEntities,
        ]
    }

    pub fn dom<const SECTION_NUMBER: u16>(&self) -> Vec<Id> {
        const PART: u16 = Section::Backstory.number();
        match self {
            Self::KeyConnection(target) => Vec::from([entry::<SECTION_NUMBER>(
                PART,
                Tag::Dt,
                target.number(),
                &[(Tag::Input, 0)],
            )]),
            entry_ => Vec::from([
                entry::<SECTION_NUMBER>(PART, Tag::Dt, entry_.number(), &[(Tag::Label, 0)]),
                entry::<SECTION_NUMBER>(PART, Tag::Dd, entry_.number(), &[(Tag::Textarea, 0)]),
            ]),
        }
    }

    fn write(&self, investigator: &mut Investigator, cell: &(Tag, u16), text: &str) -> Option<()> {
        match cell {
            (Tag::Input, 0) => {
                let key = investigator.key_connection.take();
                investigator.key_connection = (key.as_ref() != Some(self)).then(|| self.clone());
            }
            (Tag::Textarea, 0) => investigator.backstory[self.index()?] = String::from(text),
            _ => return None,
        }
        Some(())
    }

    pub fn project<'a>(&self, investigator: &'a Investigator) -> (&'a str, bool) {
        (
            self.index().map_or("", |index| investigator.backstory[index].as_str()),
            investigator.key_connection.as_ref() == Some(self),
        )
    }

    pub fn draw<const SECTION_NUMBER: u16>(&self, investigator: &Investigator) -> [Command; 2] {
        let (text, key) = self.project(investigator);
        let checkbox =
            Self::KeyConnection(Box::new(self.clone())).dom::<SECTION_NUMBER>().swap_remove(0);
        [
            Command::SetValue {
                id:    self.dom::<SECTION_NUMBER>().swap_remove(1),
                value: String::from(text),
            },
            if key {
                Command::SetAttribute {
                    id:        checkbox,
                    attribute: Attribute::Checked,
                    value:     String::new(),
                }
            } else {
                Command::RemoveAttribute { id: checkbox, attribute: Attribute::Checked }
            },
        ]
    }
}

impl Memo {
    pub fn dom<const SECTION_NUMBER: u16>(slot: usize) -> [Id; 2] {
        const PART: u16 = Section::Memo.number();
        let number = PART + slot as u16;
        [
            entry::<SECTION_NUMBER>(PART, Tag::Dt, number, &[(Tag::Input, 0)]),
            entry::<SECTION_NUMBER>(PART, Tag::Dd, number, &[(Tag::Textarea, 0)]),
        ]
    }

    fn write(
        investigator: &mut Investigator,
        slot: usize,
        cell: &(Tag, u16),
        text: &str,
    ) -> Option<()> {
        if slot >= MEMO_SLOTS {
            return None;
        }
        write_slot(&mut investigator.memos, slot, |memo| {
            let target = match cell {
                (Tag::Input, 0) => &mut memo.title,
                (Tag::Textarea, 0) => &mut memo.body,
                _ => return None,
            };
            *target = String::from(text);
            Some(())
        })
    }

    pub fn project(slot: usize, investigator: &Investigator) -> Option<&Self> {
        investigator.memos.get(slot)
    }

    pub fn draw<const SECTION_NUMBER: u16>(
        slot: usize,
        investigator: &Investigator,
    ) -> [Command; 2] {
        let (title, body) = Self::project(slot, investigator)
            .map_or(("", ""), |memo| (memo.title.as_str(), memo.body.as_str()));
        let [title_dom, body_dom] = Self::dom::<SECTION_NUMBER>(slot);
        [
            Command::SetValue { id: title_dom, value: String::from(title) },
            Command::SetValue { id: body_dom, value: String::from(body) },
        ]
    }
}

impl Backstory {
    pub fn index(&self) -> Option<usize> {
        Self::list().iter().position(|entry| entry == self)
    }
}

impl Skill {
    pub fn index(&self) -> usize {
        Self::list().iter().position(|skill| skill == self).unwrap_or(0)
    }
}

pub fn every_dom<const SECTION_NUMBER: u16>() -> Vec<Id> {
    let mut ids: Vec<Id> =
        Section::list().iter().flat_map(Section::dom::<SECTION_NUMBER>).collect();
    ids.extend(Profile::list().iter().flat_map(Profile::dom::<SECTION_NUMBER>));
    ids.extend(Characteristic::list().iter().flat_map(Characteristic::dom::<SECTION_NUMBER>));
    ids.extend(
        SecondaryAttribute::list().iter().flat_map(SecondaryAttribute::dom::<SECTION_NUMBER>),
    );
    for skill in Skill::list() {
        for row in skill.rows() {
            let cells = Skill::cells::<SECTION_NUMBER>(row);
            let (SpecializationCell::Input(specialization)
            | SpecializationCell::Hidden(specialization)) = cells.specialization;
            ids.extend([
                cells.name,
                specialization,
                cells.base,
                cells.occupation,
                cells.interest,
                cells.change,
                cells.modifier,
                cells.sum,
            ]);
        }
        ids.extend(skill.options::<SECTION_NUMBER>(Language::Ja).into_iter().map(|(id, _)| id));
    }
    for possession in Possession::list() {
        ids.extend(possession.dom::<SECTION_NUMBER>());
        ids.extend(possession.cells::<SECTION_NUMBER>());
    }
    for entry in Backstory::list() {
        ids.extend(Backstory::KeyConnection(Box::new(entry.clone())).dom::<SECTION_NUMBER>());
        ids.extend(entry.dom::<SECTION_NUMBER>());
    }
    ids.extend((0..MEMO_SLOTS).flat_map(Memo::dom::<SECTION_NUMBER>));
    ids
}

#[cfg(test)]
pub(super) fn points(occupation: i32, interest: i32, change: i32, modifier: i32) -> SkillValue {
    let numbers = [occupation, interest, change, modifier].map(serde_json::Value::from);
    SkillValue::decode(&mut numbers.as_slice()).unwrap()
}

#[cfg(test)]
mod dom_tests {
    use alloc::{format, vec::Vec};
    use std::fs;

    use super::*;
    use crate::host::{
        dom::{html_id, opening_tag},
        states,
    };

    const BUTTON: u16 = 1;
    const SHEET: u16 = 1;

    #[test]
    fn every_item_has_a_home_in_the_html() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/coc7th/index.html"
        ))
        .unwrap();
        for id in every_dom::<SHEET>() {
            let id = html_id(&id);
            assert!(html.contains(&format!("id=\"{id}\"")), "{id}");
        }
    }

    #[test]
    fn every_item_has_a_distinct_home() {
        let ids = every_dom::<SHEET>();
        for (i, a) in ids.iter().enumerate() {
            for b in &ids[i + 1..] {
                assert_ne!(a, b, "{a:?}");
            }
        }
    }

    #[test]
    fn numbers_round_trip_through_from_number() {
        for field in Profile::list() {
            assert_eq!(Profile::from_number(field.number()), Some(*field));
        }
        for attribute in SecondaryAttribute::list() {
            assert_eq!(SecondaryAttribute::from_number(attribute.number()), Some(*attribute));
        }
        for skill in Skill::list() {
            let rows = skill.rows();
            assert_eq!(Skill::from_row(rows[0]), Some((skill.clone(), false)));
            if let Some(free) = rows.get(1) {
                assert_eq!(Skill::from_row(*free), Some((skill.clone(), true)));
            }
        }
        for entry in Backstory::list() {
            assert_eq!(Backstory::from_number(entry.number()), Some(entry));
        }
        assert_eq!(Section::from_number(40), Some(Section::Skill));
        assert_eq!(WealthField::from_number(2), Some(WealthField::Cash));
    }

    #[test]
    fn a_specialization_cell_is_hidden_where_the_html_disables_its_input() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/coc7th/index.html"
        ))
        .unwrap();
        for row in Skill::list().iter().flat_map(Skill::rows) {
            let (input, hidden) = match Skill::cells::<SHEET>(row).specialization {
                SpecializationCell::Input(input) => (input, false),
                SpecializationCell::Hidden(cell) => {
                    let path = cell.0.iter().map(|segment| (segment.tag, segment.n)).collect();
                    (join(path, &[(Tag::Input, 0)]), true)
                }
            };
            assert_eq!(opening_tag(&html, &input).ends_with(" disabled"), hidden, "{row}");
        }
    }

    #[test]
    fn a_skill_name_takes_the_column_of_a_hidden_specialization() {
        for skill in Skill::list() {
            let commands = skill.draw_label::<SHEET>(Language::Ja);
            for row in skill.rows() {
                let cells = Skill::cells::<SHEET>(row);
                let columns: Vec<_> = commands
                    .iter()
                    .filter_map(|command| match command {
                        Command::SetAttribute { id, attribute: Attribute::Colspan, value }
                            if *id == cells.name =>
                        {
                            Some(value.as_str())
                        }
                        _ => None,
                    })
                    .collect();
                let (id, expected): (_, (&[_], &[_])) = match cells.specialization {
                    SpecializationCell::Input(id) => (id, (&[], &[])),
                    SpecializationCell::Hidden(id) => (id, (&["2"], &[true])),
                };
                assert_eq!(columns, expected.0, "{row}");
                assert_eq!(states(&commands, &id, Attribute::Hidden), expected.1, "{row}");
            }
        }
    }

    #[test]
    fn a_skill_draws_the_base_and_the_sum_of_its_projection() {
        let mut investigator = Investigator::ZERO;
        investigator.characteristics[Characteristic::Dexterity.index()] = (45, 0, 0);
        investigator.characteristics[Characteristic::Education.index()] = (75, 5, 0);
        investigator.skills[Skill::Dodge.index()] = points(48, 0, 0, 0);
        investigator.specializations.push(Specialization {
            specialty: Specialty::Fighting(Fighting::Sword),
            name:      String::new(),
            base:      20,
            points:    points(60, 0, 0, 0),
        });
        for (skill, specialization, base, occupation, sum) in [
            (Skill::Dodge, None, "22", "48", "70"),
            (Skill::Fighting, Some(Fighting::Sword.display(Language::Ja)), "20", "60", "80"),
            (Skill::LanguageOwn, Some(""), "80", "0", "80"),
            (Skill::Accounting, None, "5", "0", "5"),
        ] {
            let commands = skill.draw::<SHEET>(&investigator, &[], Language::Ja);
            let shown = |id: &Id| {
                commands.iter().find_map(|command| match command {
                    Command::SetText { id: target, value }
                    | Command::SetValue { id: target, value }
                        if target == id =>
                    {
                        Some(value.as_str())
                    }
                    _ => None,
                })
            };
            let cells = Skill::cells::<SHEET>(skill.number());
            let (SpecializationCell::Input(id) | SpecializationCell::Hidden(id)) =
                &cells.specialization;
            assert_eq!(shown(id), specialization, "{skill:?}");
            assert_eq!(shown(&cells.base), Some(base), "{skill:?}");
            assert_eq!(shown(&cells.occupation), Some(occupation), "{skill:?}");
            assert_eq!(shown(&cells.sum), Some(sum), "{skill:?}");
        }
    }

    #[test]
    fn a_sum_and_what_it_derives_reach_zero_and_below_without_a_floor() {
        let mut investigator = Investigator::ZERO;
        investigator.characteristics = [(50, 0, -60); 8];
        investigator.occupation_skill_points =
            Some((Characteristic::Education, Characteristic::Education));
        investigator.skills[Skill::Accounting.index()] = points(0, 0, -10, 0);
        assert_eq!(Characteristic::Strength.sum(&investigator), -10);
        assert_eq!(OccupationSkillPoints::derive(&investigator), (0, -40));
        assert_eq!(InterestSkillPoints::derive(&investigator), (0, -20));
        assert_eq!(Skill::Accounting.sum(&investigator, &[]), [-5]);
        assert_eq!(Skill::Dodge.sum(&investigator, &[]), [-5]);
        assert_eq!(Skill::LanguageOwn.sum(&investigator, &[]), [-10]);
        let investigator = Investigator::ZERO;
        let [.., Command::SetText { value, .. }] =
            Characteristic::Strength.draw::<SHEET>(&investigator)
        else {
            panic!("the sum is the last");
        };
        assert_eq!(value, "0");
    }

    #[test]
    fn the_derived_attributes_accept_a_sum_of_zero_and_below() {
        let derived = |initial, change| {
            let mut investigator = Investigator::ZERO;
            investigator.characteristics = [(initial, change, 0); 8];
            (
                HitPoints::derive(&investigator),
                MagicPoints::derive(&investigator),
                Build::derive(&investigator),
            )
        };
        assert_eq!(derived(0, 0), (0, 0, -2));
        assert_eq!(derived(10, -40), (0, 0, -2));
        assert_eq!(derived(32, 0), (6, 6, -2));
        assert_eq!(derived(50, 0), (10, 10, 0));
    }

    #[test]
    fn the_profile_shows_the_head_dates_and_nothing_before_a_stamp() {
        let shown = |investigator: &Record<Investigator>, field: Profile| {
            Investigator::draw::<BUTTON, SHEET>(investigator, &[], Language::Ja)
                .into_iter()
                .find_map(|command| match command {
                    Command::SetText { id, value } if id == field.dom::<SHEET>()[1] => Some(value),
                    _ => None,
                })
        };
        let mut investigator = Record::new(Investigator::ZERO);
        assert_eq!(shown(&investigator, Profile::Created), Some(String::new()));
        assert_eq!(shown(&investigator, Profile::Modified), Some(String::new()));
        investigator.head.stamp(946684800000);
        investigator.head.touch(946771200000);
        assert_eq!(shown(&investigator, Profile::Created), Some(String::from("2000-01-01")));
        assert_eq!(shown(&investigator, Profile::Modified), Some(String::from("2000-01-02")));
    }

    #[test]
    fn every_drawn_element_exists_in_the_html() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/coc7th/index.html"
        ))
        .unwrap();
        let mut commands = Investigator::draw_label::<SHEET>(Language::Ja);
        commands.extend(Investigator::draw::<BUTTON, SHEET>(
            &Record::new(Investigator::ZERO),
            &[],
            Language::Ja,
        ));
        for command in commands {
            let (Command::SetText { id, .. }
            | Command::SetValue { id, .. }
            | Command::SetAttribute { id, .. }
            | Command::RemoveAttribute { id, .. }) = &command
            else {
                panic!("{command:?}");
            };
            let id = html_id(id);
            assert!(html.contains(&format!("id=\"{id}\"")), "{id}");
        }
    }

    #[test]
    fn every_drawn_element_is_placed_by_the_given_numbers() {
        let mut commands = Investigator::draw_label::<7>(Language::Ja);
        commands.extend(Investigator::draw::<5, 7>(
            &Record::new(Investigator::ZERO),
            &[],
            Language::Ja,
        ));
        commands.push(Investigator::draw_option::<6>(2, None, false, Language::Ja));
        for command in commands {
            let (Command::SetText { id, .. }
            | Command::SetValue { id, .. }
            | Command::SetAttribute { id, .. }
            | Command::RemoveAttribute { id, .. }) = &command
            else {
                panic!("{command:?}");
            };
            let path: Vec<_> = id.0.iter().map(|segment| (&segment.tag, segment.n)).collect();
            assert!(
                matches!(
                    path.as_slice(),
                    [(Tag::Main, 0), (Tag::Section, 7), ..]
                        | [(Tag::Header, 0), (Tag::Button, 5)]
                        | [(Tag::Header, 0), (Tag::Div, 6), (Tag::Button, 2)]
                ),
                "{path:?}"
            );
        }
    }

    #[test]
    fn skill_rows_do_not_collide() {
        let rows: Vec<u16> = Skill::list().iter().flat_map(Skill::rows).collect();
        for (i, a) in rows.iter().enumerate() {
            assert!(!rows[i + 1..].contains(a), "{a}");
        }
        assert_eq!(rows.len(), 54);
    }
}

#[cfg(test)]
mod record_tests {
    use alloc::{string::ToString, vec};

    use super::*;
    use crate::{
        Rng,
        coc7th::handler::STORE_IDENTIFIER,
        digest,
        object::{Identifier, Record},
        parse,
    };

    fn sample() -> Investigator {
        let mut investigator = Investigator {
            name: "鏖".to_string(),
            pronunciation: "じん".to_string(),
            occupation: Occupation::Soldier,
            title: "Sergeant".to_string(),
            age: 39,
            build: -1,
            occupation_skill_points: Some((Characteristic::Education, Characteristic::Strength)),
            key_connection: Some(Backstory::Trait),
            weapons: vec![Row(["サーベル", "", "1d8", "", "", "", "", "100"].map(String::from))],
            armors: vec![Row(["", "革鎧", "1", ""].map(String::from))],
            equipment: vec![Row::ZERO, Row(["ロープ", "10m", "", "x"].map(String::from))],
            wealth: ["10", "", "£5"].map(String::from),
            memos: vec![Memo { title: "Scenarios".to_string(), body: "A\nB".to_string() }],
            ..Investigator::ZERO
        };
        investigator.characteristics[Characteristic::Strength.index()] = (75, -5, 10);
        investigator.skills[Skill::Dodge.index()] = points(48, 0, 0, 0);
        investigator.specializations.push(Specialization {
            specialty: Specialty::Fighting(Fighting::Sword),
            name:      String::new(),
            base:      20,
            points:    points(60, 0, -512, 511),
        });
        investigator.specializations.push(Specialization {
            specialty: Specialty::ArtAndCraft(ArtAndCraft::Custom),
            name:      "Origami".to_string(),
            base:      5,
            points:    points(0, 10, 0, 0),
        });
        investigator.backstory[Backstory::Trait.index().unwrap()] = "低音声".to_string();
        investigator
    }

    #[test]
    fn the_stored_layout_is_frozen_for_the_store_version() {
        let mut record = Record::new(sample());
        record.head.set(Identifier::from(7u128.to_le_bytes()));
        let [_, minor, major] = STORE_IDENTIFIER.version.0;
        assert_eq!(
            ([major, minor], record.to_bytes().len(), digest(&record.to_bytes())),
            ([0, 1], 530, 2_880_162_626_307_867_845)
        );
    }

    #[test]
    fn an_investigator_survives_the_byte_round_trip() {
        let investigator = sample();
        assert_eq!(parse::<Investigator>(&investigator.to_bytes()), Some(investigator));
        let blank = Investigator::ZERO;
        assert_eq!(parse::<Investigator>(&blank.to_bytes()), Some(blank));
    }

    #[test]
    fn a_truncated_investigator_does_not_decode() {
        let bytes = sample().to_bytes();
        for length in [0, 1, bytes.len() / 2, bytes.len() - 1] {
            assert!(parse::<Investigator>(&bytes[..length]).is_none(), "length {length}");
        }
    }

    #[test]
    fn every_specialty_survives_the_byte_round_trip() {
        let mut specialties =
            vec![Specialty::LanguageOwn, Specialty::LanguageOther, Specialty::Custom];
        specialties.extend(ArtAndCraft::list().iter().map(|a| Specialty::ArtAndCraft(*a)));
        specialties.extend(Fighting::list().iter().map(|f| Specialty::Fighting(*f)));
        specialties.extend(Firearms::list().iter().map(|f| Specialty::Firearms(*f)));
        specialties.extend(Pilot::list().iter().map(|p| Specialty::Pilot(*p)));
        specialties.extend(Science::list().iter().map(|s| Specialty::Science(*s)));
        specialties.extend(Survival::list().iter().map(|s| Specialty::Survival(*s)));
        for skill in Skill::list() {
            specialties.extend(Specialty::custom(skill));
        }
        for specialty in specialties {
            assert_eq!(parse::<Specialty>(&specialty.to_bytes()), Some(specialty), "{specialty:?}");
        }
    }

    #[test]
    fn points_keep_their_bit_layout_at_the_extremes() {
        for seed in 0..500 {
            let mut rng = Rng::new(seed);
            let extreme = |rng: &mut Rng, low: i32, high: i32| match rng.below(4) {
                0 => low,
                1 => high,
                _ => low + rng.below((high - low + 1) as usize) as i32,
            };
            let numbers = [
                extreme(&mut rng, 0, 511),
                extreme(&mut rng, 0, 511),
                extreme(&mut rng, -512, 511),
                extreme(&mut rng, -512, 511),
            ];
            let [occupation, interest, change, modifier] = numbers;
            let points = points(occupation, interest, change, modifier);
            let bytes = points.to_bytes();
            assert_eq!(bytes.len(), SkillValue::BYTES);
            assert_eq!(parse::<SkillValue>(&bytes), Some(points), "seed {seed}");
            let mut investigator = Investigator::ZERO;
            investigator.skills[Skill::Dodge.index()] = points;
            let (_, [_, read @ ..]) = Skill::Dodge.project(&investigator, &[])[0];
            assert_eq!(read, numbers, "seed {seed}");
        }
    }

    #[test]
    fn the_skill_list_matches_the_stored_slot_count() {
        assert_eq!(Skill::list().len(), SKILL_COUNT);
        assert_eq!(Backstory::list().len(), BACKSTORY_COUNT);
        assert_eq!(Characteristic::list().len(), 8);
        for (index, skill) in Skill::list().iter().enumerate() {
            assert_eq!(skill.index(), index);
        }
    }
}
