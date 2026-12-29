use alloc::{format, string::String, vec, vec::Vec};
use core::{
    clone::Clone,
    cmp::PartialEq,
    fmt::Debug,
    iter::Iterator,
    option::Option::{self, Some},
    primitive::{str, u16, u32, u64, usize},
};

use crate::{
    Language,
    event::store,
    file_store::FileStore,
    host::{
        Attribute, Command,
        dom::{Id, Tag},
        parse_url_search_params,
    },
    object::{Conflict, Merge, Record, Side, identify},
};

/// ```
/// # use app::{Language, object::dispute};
/// assert_eq!(dispute::display(Language::Ja), "競合");
/// ```
pub fn display(language: Language) -> &'static str {
    match language {
        Language::En(_) => "Conflict",
        Language::Ja => "競合",
    }
}

/// ```
/// # use app::{Language, object::dispute};
/// assert!(dispute::explain(Language::Ja).ends_with("残す値を選んでください"));
/// ```
pub fn explain(language: Language) -> &'static str {
    match language {
        Language::En(_) => "Another device also changed this. Choose the value to keep",
        Language::Ja => "別の端末でも変更されました。残す値を選んでください",
    }
}

/// ```
/// # use app::host::dom::{Id, Tag};
/// # use app::object::{Side, dispute::Choice};
/// let row = [(Tag::Dialog, 0), (Tag::Dl, 5), (Tag::Dd, 2), (Tag::Fieldset, 0)];
/// assert_eq!(Choice::to_dom::<5>(2), Id::new(&row));
/// let name = [(Tag::Dialog, 0), (Tag::Dl, 5), (Tag::Dt, 2)];
/// assert_eq!(Choice::to_name::<5>(2), Id::new(&name));
/// let other = [row.as_slice(), &[(Tag::Label, 2), (Tag::Input, 0)]].concat();
/// assert_eq!(Choice::to_input::<5>(2, Side::Remote), Id::new(&other));
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub name:   String,
    pub values: [String; 2],
}

impl Choice {
    const SIDES: [Side; 2] = [Side::Local, Side::Remote];

    fn path<const DL_NUMBER: u16>(tail: &[(Tag, u16)]) -> Id {
        let mut path = vec![(Tag::Dialog, 0), (Tag::Dl, DL_NUMBER)];
        path.extend_from_slice(tail);
        Id::new(&path)
    }

    const fn number(side: Side) -> u16 {
        match side {
            Side::Local => 1,
            Side::Remote => 2,
        }
    }

    pub fn to_name<const DL_NUMBER: u16>(n: u16) -> Id {
        Self::path::<DL_NUMBER>(&[(Tag::Dt, n)])
    }

    pub fn to_row<const DL_NUMBER: u16>(n: u16) -> Id {
        Self::path::<DL_NUMBER>(&[(Tag::Dd, n)])
    }

    pub fn to_dom<const DL_NUMBER: u16>(n: u16) -> Id {
        Self::path::<DL_NUMBER>(&[(Tag::Dd, n), (Tag::Fieldset, 0)])
    }

    pub fn to_input<const DL_NUMBER: u16>(n: u16, side: Side) -> Id {
        let label = (Tag::Label, Self::number(side));
        Self::path::<DL_NUMBER>(&[(Tag::Dd, n), (Tag::Fieldset, 0), label, (Tag::Input, 0)])
    }

    pub fn to_value<const DL_NUMBER: u16>(n: u16, side: Side) -> Id {
        let label = (Tag::Label, Self::number(side));
        Self::path::<DL_NUMBER>(&[(Tag::Dd, n), (Tag::Fieldset, 0), label, (Tag::Span, 0)])
    }

    pub fn reveal<const DL_NUMBER: u16>(
        choices: &[Self],
        maximum: u16,
        language: Language,
    ) -> Vec<Command> {
        let set = |id: Id, attribute| Command::SetAttribute { id, attribute, value: String::new() };
        let mut commands = vec![Command::RemoveAttribute {
            id:        Self::path::<DL_NUMBER>(&[]),
            attribute: Attribute::Hidden,
        }];
        for (n, choice) in (1..=maximum).zip(choices) {
            commands.push(Command::SetText {
                id:    Self::to_name::<DL_NUMBER>(n),
                value: choice.name.clone(),
            });
            for (side, value) in Self::SIDES.into_iter().zip(&choice.values) {
                let value = if value.is_empty() { Self::blank(language) } else { value };
                commands.push(Command::SetText {
                    id:    Self::to_value::<DL_NUMBER>(n, side),
                    value: String::from(value),
                });
            }
            commands.push(set(Self::to_input::<DL_NUMBER>(n, Side::Local), Attribute::Checked));
            commands.extend(
                [
                    (Self::to_name::<DL_NUMBER>(n), Attribute::Hidden),
                    (Self::to_row::<DL_NUMBER>(n), Attribute::Hidden),
                    (Self::to_dom::<DL_NUMBER>(n), Attribute::Hidden),
                    (Self::to_dom::<DL_NUMBER>(n), Attribute::Disabled),
                ]
                .map(|(id, attribute)| Command::RemoveAttribute { id, attribute }),
            );
        }
        for n in (1..=maximum).skip(choices.len()) {
            commands.extend([
                set(Self::to_name::<DL_NUMBER>(n), Attribute::Hidden),
                set(Self::to_row::<DL_NUMBER>(n), Attribute::Hidden),
            ]);
        }
        commands
    }

    pub fn conceal<const DL_NUMBER: u16>(maximum: u16) -> Vec<Command> {
        (1..=maximum)
            .flat_map(|n| {
                let row = Self::to_dom::<DL_NUMBER>(n);
                [
                    Command::RemoveAttribute {
                        id:        Self::to_name::<DL_NUMBER>(n),
                        attribute: Attribute::Hidden,
                    },
                    Command::RemoveAttribute {
                        id:        Self::to_row::<DL_NUMBER>(n),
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
    /// # use app::object::dispute::Choice;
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

#[derive(Clone, Debug, PartialEq)]
pub struct Dispute<B: Merge> {
    pub id:       u32,
    pub subject:  u32,
    pub conflict: Conflict<B>,
    pub current:  Record<B>,
    pub items:    Vec<B::Item>,
}

impl<B: Merge> Dispute<B> {
    fn find(store: &impl FileStore, id: u32) -> Option<Self> {
        let conflict = store.decode::<Record<Conflict<B>>>(id)?.body;
        let (subject, _) = store.range(0, u32::MAX).find(|(_, bytes)| {
            Record::<B>::matches(bytes) && identify(bytes) == Some(conflict.subject)
        })?;
        let current = store.decode::<Record<B>>(subject)?;
        let items = conflict.differences(&current);
        (conflict.alternative.is_none() || !items.is_empty()).then_some(Self {
            id,
            subject,
            conflict,
            current,
            items,
        })
    }

    pub fn list(store: &impl FileStore) -> Vec<Self> {
        store::ids::<Conflict<B>>(store).filter_map(|id| Self::find(store, id)).collect()
    }

    pub fn settled(store: &impl FileStore) -> Vec<u32> {
        store::ids::<Conflict<B>>(store).filter(|&id| Self::find(store, id).is_none()).collect()
    }

    pub fn choices(
        &self,
        language: Language,
        name: impl Fn(B::Item) -> &'static str,
        describe: impl Fn(&B, B::Item) -> String,
    ) -> Vec<Choice> {
        let Some(alternative) = &self.conflict.alternative else {
            let (name, values) = match language {
                Language::En(_) => ("Deletion", ["Keep", "Delete"]),
                Language::Ja => ("削除", ["残す", "削除する"]),
            };
            return vec![Choice { name: String::from(name), values: values.map(String::from) }];
        };
        self.items
            .iter()
            .map(|&item| Choice {
                name:   String::from(name(item)),
                values: [&self.current, alternative].map(|record| describe(record, item)),
            })
            .collect()
    }

    pub fn resolve(&self, store: &mut impl FileStore, chosen: &[usize], now_in_ms: u64) {
        let items: Vec<B::Item> =
            chosen.iter().filter_map(|&row| self.items.get(row).copied()).collect();
        if self.conflict.alternative.is_none() {
            if chosen.contains(&0) {
                store.delete(self.subject);
            }
        } else if !items.is_empty()
            && let Some(body) = self.conflict.adopt(&self.current, &items)
        {
            let mut record = self.current.clone();
            record.body = body;
            record.head.touch(now_in_ms);
            store.encode(self.subject, &record);
        }
        store.delete(self.id);
    }
}
