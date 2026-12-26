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

/// (count, sides, modifier)
pub type Dice = (i8, u8, i8);

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Drawer,
    Select { step: u8, index: u32 },
    Input { step: u8, value: u32 },
}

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
    }
}

crate::enumerate! {
    pub MainSection(u8) {
        Other,
        Sheet,
        ChatLog,
        ChatBox,
    }
}

impl MainSection {
    pub const fn number(self) -> u8 {
        self as u8
    }
}
