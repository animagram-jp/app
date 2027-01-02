use alloc::{format, string::String, vec, vec::Vec};
use core::{
    clone::Clone,
    cmp::PartialEq,
    fmt::Debug,
    iter::Iterator,
    option::Option::{self, Some},
    primitive::{bool, str, u16, u32, u64, usize},
};

use crate::{
    Language,
    file_store::FileStore,
    host::{
        Attribute, Command,
        dom::{Id, Tag},
        parse_url_search_params,
    },
    object::{Conflict, Merge, Record, Side, identify},
};

/// ```
/// # use app::{Language, object::conflict};
/// assert_eq!(conflict::display(Language::Ja), "競合");
/// ```
pub fn display(language: Language) -> &'static str {
    match language {
        Language::En(_) => "Conflict",
        Language::Ja => "競合",
    }
}

/// ```
/// # use app::{Language, object::conflict};
/// assert_eq!(conflict::mark("a", true, Language::Ja), "競合 a");
/// assert_eq!(conflict::mark("a", false, Language::Ja), "a");
/// ```
pub fn mark(value: &str, conflicted: bool, language: Language) -> String {
    if conflicted { format!("{} {value}", display(language)) } else { String::from(value) }
}

/// ```
/// # use app::{Language, object::conflict};
/// assert!(conflict::explain(Language::Ja).ends_with("残す値を選んでください"));
/// ```
pub fn explain(language: Language) -> &'static str {
    match language {
        Language::En(_) => "Another device also changed this. Choose the value to keep",
        Language::Ja => "別の端末でも変更されました。残す値を選んでください",
    }
}

/// ```
/// # use app::host::dom::{Id, Tag};
/// # use app::object::{Side, conflict::Choice};
/// let row = [(Tag::Dialog, 0), (Tag::Dl, 0), (Tag::Dd, 2), (Tag::Fieldset, 0)];
/// assert_eq!(Choice::to_dom(2), Id::new(&row));
/// let name = [(Tag::Dialog, 0), (Tag::Dl, 0), (Tag::Dt, 2)];
/// assert_eq!(Choice::to_name(2), Id::new(&name));
/// let other = [row.as_slice(), &[(Tag::Label, 2), (Tag::Input, 0)]].concat();
/// assert_eq!(Choice::to_input(2, Side::Remote), Id::new(&other));
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub name:   String,
    pub values: [String; 2],
}

impl Choice {
    pub const COUNT: u16 = 8;
    const SIDES: [Side; 2] = [Side::Local, Side::Remote];

    fn path(tail: &[(Tag, u16)]) -> Id {
        let mut path = vec![(Tag::Dialog, 0), (Tag::Dl, 0)];
        path.extend_from_slice(tail);
        Id::new(&path)
    }

    const fn number(side: Side) -> u16 {
        match side {
            Side::Local => 1,
            Side::Remote => 2,
        }
    }

    pub fn to_name(n: u16) -> Id {
        Self::path(&[(Tag::Dt, n)])
    }

    pub fn to_row(n: u16) -> Id {
        Self::path(&[(Tag::Dd, n)])
    }

    pub fn to_dom(n: u16) -> Id {
        Self::path(&[(Tag::Dd, n), (Tag::Fieldset, 0)])
    }

    pub fn to_input(n: u16, side: Side) -> Id {
        let label = (Tag::Label, Self::number(side));
        Self::path(&[(Tag::Dd, n), (Tag::Fieldset, 0), label, (Tag::Input, 0)])
    }

    pub fn to_value(n: u16, side: Side) -> Id {
        let label = (Tag::Label, Self::number(side));
        Self::path(&[(Tag::Dd, n), (Tag::Fieldset, 0), label, (Tag::Span, 0)])
    }

    pub fn reveal(choices: &[Self], language: Language) -> Vec<Command> {
        let set = |id: Id, attribute| Command::SetAttribute { id, attribute, value: String::new() };
        let mut commands = vec![Command::RemoveAttribute {
            id:        Self::path(&[]),
            attribute: Attribute::Hidden,
        }];
        for (n, choice) in (1..=Self::COUNT).zip(choices) {
            commands.push(Command::SetText { id: Self::to_name(n), value: choice.name.clone() });
            for (side, value) in Self::SIDES.into_iter().zip(&choice.values) {
                let value = if value.is_empty() { Self::blank(language) } else { value };
                commands.push(Command::SetText {
                    id:    Self::to_value(n, side),
                    value: String::from(value),
                });
            }
            commands.push(set(Self::to_input(n, Side::Local), Attribute::Checked));
            commands.extend(
                [
                    (Self::to_name(n), Attribute::Hidden),
                    (Self::to_row(n), Attribute::Hidden),
                    (Self::to_dom(n), Attribute::Hidden),
                    (Self::to_dom(n), Attribute::Disabled),
                ]
                .map(|(id, attribute)| Command::RemoveAttribute { id, attribute }),
            );
        }
        for n in (1..=Self::COUNT).skip(choices.len()) {
            commands.extend([
                set(Self::to_name(n), Attribute::Hidden),
                set(Self::to_row(n), Attribute::Hidden),
            ]);
        }
        commands
    }

    pub fn conceal() -> Vec<Command> {
        (1..=Self::COUNT)
            .flat_map(|n| {
                let row = Self::to_dom(n);
                [
                    Command::RemoveAttribute {
                        id:        Self::to_name(n),
                        attribute: Attribute::Hidden,
                    },
                    Command::RemoveAttribute {
                        id:        Self::to_row(n),
                        attribute: Attribute::Hidden,
                    },
                    Command::SetAttribute {
                        id:        row.clone(),
                        attribute: Attribute::Hidden,
                        value:     String::new(),
                    },
                    Command::SetAttribute {
                        id:        row,
                        attribute: Attribute::Disabled,
                        value:     String::new(),
                    },
                ]
            })
            .collect()
    }

    fn blank(language: Language) -> &'static str {
        match language {
            Language::En(_) => "None",
            Language::Ja => "なし",
        }
    }

    /// ```
    /// # use app::object::conflict::Choice;
    /// assert_eq!(Choice::decode("1=1&2=2&3=2"), [1, 2]);
    /// assert!(Choice::decode("1=1&0=2&x=2").is_empty());
    /// ```
    pub fn decode(value: &str) -> Vec<usize> {
        let chosen = format!("{}", Self::number(Side::Remote));
        parse_url_search_params(value)
            .iter()
            .filter(|(_, value)| *value == chosen)
            .filter_map(|(key, _)| key.parse::<usize>().ok()?.checked_sub(1))
            .collect()
    }
}

pub trait Describe: Merge {
    fn name(&self) -> &str;
    fn display(item: Self::Item, language: Language) -> &'static str;
    fn describe(&self, item: Self::Item, store: &impl FileStore, language: Language) -> String;
}

impl<B: Describe> Conflict<B> {
    pub(crate) fn find(store: &impl FileStore, id: u32) -> Option<(Self, u32, Record<B>)> {
        let mut conflict = store.decode::<Record<Self>>(id)?.body;
        let (subject, _) = store.range(0, u32::MAX).find(|(_, bytes)| {
            Record::<B>::matches(bytes) && identify(bytes) == Some(conflict.subject)
        })?;
        let current = store.decode::<Record<B>>(subject)?;
        conflict.items = conflict.differences(&current);
        (conflict.alternative.is_none() || !conflict.items.is_empty())
            .then_some((conflict, subject, current))
    }

    pub(super) fn find_subject(store: &impl FileStore, id: u32) -> Option<u32> {
        Self::find(store, id).map(|(_, subject, _)| subject)
    }

    pub(super) fn find_name(store: &impl FileStore, id: u32) -> Option<String> {
        Self::find(store, id).map(|(.., current)| String::from(current.name()))
    }

    pub(super) fn list_choices(store: &impl FileStore, id: u32, language: Language) -> Vec<Choice> {
        let Some((conflict, _, current)) = Self::find(store, id) else {
            return vec![];
        };
        let Some(alternative) = &conflict.alternative else {
            let (name, values) = match language {
                Language::En(_) => ("Deletion", ["Keep", "Delete"]),
                Language::Ja => ("削除", ["残す", "削除する"]),
            };
            return vec![Choice { name: String::from(name), values: values.map(String::from) }];
        };
        conflict
            .items
            .iter()
            .take(usize::from(Choice::COUNT))
            .map(|&item| Choice {
                name:   String::from(B::display(item, language)),
                values: [&current, alternative]
                    .map(|record| record.describe(item, store, language)),
            })
            .collect()
    }

    pub(super) fn resolve(store: &mut impl FileStore, id: u32, chosen: &[usize], now_in_ms: u64) {
        let Some((mut conflict, subject, mut current)) = Self::find(store, id) else {
            return;
        };
        let rest = conflict.items.split_off(conflict.items.len().min(usize::from(Choice::COUNT)));
        let items: Vec<B::Item> =
            chosen.iter().filter_map(|&row| conflict.items.get(row).copied()).collect();
        if conflict.alternative.is_none() {
            if chosen.contains(&0) {
                store.delete(subject);
            }
        } else if !items.is_empty()
            && let Some(body) = conflict.adopt(&current, &items)
        {
            current.body = body;
            current.head.touch(now_in_ms);
            store.encode(subject, &current);
        }
        match store.decode::<Record<Self>>(id) {
            Some(mut record) if !rest.is_empty() => {
                record.items = rest;
                record.head.touch(now_in_ms);
                store.encode(id, &record);
            }
            _ => store.delete(id),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use alloc::collections::BTreeSet;

    use super::*;
    use crate::En;

    pub(crate) fn every_item_has_its_own_name_and_shows_its_edits<B: Describe + Clone>(
        store: &impl FileStore,
        body: &B,
        items: &[B::Item],
        rewrite: impl Fn(&mut B, B::Item),
    ) {
        for language in [Language::Ja, Language::En(En::Gb)] {
            let names: BTreeSet<&str> =
                items.iter().map(|&item| B::display(item, language)).collect();
            assert_eq!(names.len(), items.len());
            assert!(!names.contains(""));
            for &item in items {
                let mut edited = body.clone();
                rewrite(&mut edited, item);
                let texts = [body, &edited].map(|body| body.describe(item, store, language));
                assert_ne!(texts[0], texts[1], "{}", B::display(item, language));
            }
        }
    }
}
