use alloc::{format, string::String, vec, vec::Vec};
use core::{
    clone::Clone,
    convert::Infallible,
    iter::Iterator,
    mem::replace,
    option::Option::{self, None, Some},
    primitive::{bool, f64, i32, u8, u16, u32, u64, usize},
    result::Result::{Err, Ok},
    slice::from_mut,
};

use crate::{
    ColorScheme, VERSION,
    bit::Zero,
    coc7th::{
        Kind,
        import::{self, ImportError},
        investigator::{Investigator, Profile, Specialty},
        page::{Header, INVESTIGATOR_OPTIONS, MainSection, Page},
    },
    event::{Event, store},
    file_store::{self, FileStore, Mount},
    handler::{self, Notice},
    host::{
        Attribute, Command, ElementEvent, EventType,
        dom::{Id, Tag},
    },
    object::{self, Identifier, List, Record, new_identifier},
};

pub(super) const STORE_IDENTIFIER: file_store::Identifier =
    file_store::Identifier { name: "coc7th", version: VERSION };
const INVESTIGATOR_LIST: List =
    List::new(|n| Page::InvestigatorOption(n).to_dom(), INVESTIGATOR_OPTIONS);

type State<S> = handler::State<S, Kind, Page, Infallible>;

pub struct Handler<S: FileStore> {
    pub(crate) state: State<S>,
    color_scheme:     ColorScheme,
    investigator:     Record<Investigator>,
    specialties:      Vec<Specialty>,
    editing:          bool,
}

impl<S: FileStore> Handler<S> {
    fn new(now_in_ms: u64, color_scheme: ColorScheme) -> Self {
        Self {
            state: State::new(STORE_IDENTIFIER, now_in_ms),
            color_scheme,
            investigator: Record::new(Investigator::ZERO),
            specialties: Vec::new(),
            editing: false,
        }
    }

    fn investigators(&self) -> Vec<(u32, Record<Investigator>)> {
        let Some(store) = &self.state.store else {
            return vec![];
        };
        store::ids::<Investigator>(store)
            .filter_map(|id| Some((id, store.decode::<Record<Investigator>>(id)?)))
            .collect()
    }

    fn option_commands(&self) -> Vec<Command> {
        let (saved, subjects) = (self.investigators(), self.state.subjects());
        let mut commands: Vec<Command> = (1..=INVESTIGATOR_OPTIONS)
            .map(|n| {
                let found = saved.get(usize::from(n) - 1);
                Investigator::draw_option::<{ Header::Investigator.number()[1] }>(
                    n,
                    found.map(|(_, record)| record),
                    found.is_some_and(|(id, _)| subjects.contains(id)),
                    self.state.language,
                )
            })
            .collect();
        commands.extend(INVESTIGATOR_LIST.show(saved.len() as u16));
        let (id, attribute) = (INVESTIGATOR_LIST.to_dom(0), Attribute::Disabled);
        commands.push(if saved.len() < INVESTIGATOR_OPTIONS.into() {
            Command::RemoveAttribute { id, attribute }
        } else {
            Command::SetAttribute { id, attribute, value: String::new() }
        });
        commands
    }

    fn choose(&mut self, n: u16) -> Vec<Command> {
        let Some(index) = n.checked_sub(1) else {
            let mut commands = self.show(Record::new(Investigator::ZERO));
            let id = Profile::Name.dom::<{ MainSection::Sheet.number()[0] }>().swap_remove(1);
            commands.push(Command::Focus { id });
            return commands;
        };
        let Some((_, record)) = self.investigators().into_iter().nth(index.into()) else {
            return vec![];
        };
        self.show(record)
    }

    fn show(&mut self, record: Record<Investigator>) -> Vec<Command> {
        self.investigator = record;
        self.specialties.clear();
        self.sheet_commands()
    }

    fn sheet_commands(&self) -> Vec<Command> {
        Investigator::draw::<{ Header::Investigator.number()[0] }, { MainSection::Sheet.number()[0] }>(
            &self.investigator,
            &self.specialties,
            self.state.language,
        )
    }

    fn label_commands(&self) -> Vec<Command> {
        let language = self.state.language;
        let mut commands = Page::draw_label(language);
        commands.extend(Investigator::draw_label::<{ MainSection::Sheet.number()[0] }>(language));
        commands
    }
}

impl<S: Mount> Handler<S> {
    fn write(&mut self, id: &Id, text: &str) -> Option<Vec<Command>> {
        let before = self.sheet_commands();
        let (mut record, mut specialties) = (self.investigator.clone(), self.specialties.clone());
        record.body.write::<{ MainSection::Sheet.number()[0] }>(&mut specialties, id, text)?;
        let mut commands = vec![];
        if record.body != self.investigator.body {
            let Some(store) = self.state.store.as_mut() else {
                let mut commands = self.state.notify(Notice::Unsaved);
                commands.extend(find_changed(&before, self.sheet_commands(), id, text));
                return Some(commands);
            };
            if record.head.get::<Identifier>() == Identifier::ZERO {
                record.head.stamp(self.state.now_in_ms);
                record.head.set(new_identifier(self.state.now_in_ms));
            } else {
                record.head.touch(self.state.now_in_ms);
            }
            <Self as handler::Handler>::set(store, from_mut(&mut record));
            commands.extend(self.state.mark_unsaved());
        }
        (self.investigator, self.specialties) = (record, specialties);
        commands.extend(find_changed(&before, self.sheet_commands(), id, text));
        Some(commands)
    }

    fn change(&mut self, id: &Id, text: &str) -> Vec<Command> {
        self.write(id, text).unwrap_or_else(|| {
            let shown = self.sheet_commands();
            let mut commands = self.state.notify(Notice::Invalid);
            commands.extend(find_changed(&shown, self.sheet_commands(), id, text));
            commands
        })
    }
}

fn find_changed(before: &[Command], after: Vec<Command>, id: &Id, text: &str) -> Vec<Command> {
    before
        .iter()
        .zip(after)
        .filter(|(before, after)| match after {
            Command::SetValue { id: target, value } if target == id => value != text,
            Command::SetAttribute { id: target, .. }
            | Command::RemoveAttribute { id: target, .. } => target == id || *before != after,
            _ => *before != after,
        })
        .map(|(_, after)| after)
        .collect()
}

impl<S: Mount> handler::Handler for Handler<S> {
    type Entry = Infallible;
    type Kind = Kind;
    type Page = Page;
    type Store = S;

    fn state(&mut self) -> &mut State<S> {
        &mut self.state
    }

    fn editing(&self) -> bool {
        self.editing
    }

    fn redraw(&mut self) -> Vec<Command> {
        let mut commands = self.option_commands();
        let identifier: Identifier = self.investigator.head.get();
        if self.state.store.is_none() || identifier == Identifier::ZERO {
            return commands;
        }
        let stored = self
            .investigators()
            .into_iter()
            .map(|(_, record)| record)
            .find(|record| record.head.get::<Identifier>() == identifier);
        match stored {
            Some(stored) if stored == self.investigator => {}
            Some(stored) => {
                self.investigator = stored;
                commands.extend(self.sheet_commands());
            }
            None => commands.extend(self.show(Record::new(Investigator::ZERO))),
        }
        commands
    }

    fn import(&mut self, body: &[u8]) -> Vec<Command> {
        let Some(store) = self.state.store.as_mut() else {
            return vec![];
        };
        let imported = match import::import(body, self.state.now_in_ms) {
            Ok(imported) => imported,
            Err(ImportError::Json(_) | ImportError::Root) => {
                return self.state.notify(Notice::Unreadable);
            }
        };
        let mut investigator = imported.investigator;
        let identifier: Identifier = investigator.head.get();
        if let Some(present) = store::list::<Investigator>(store)
            .unwrap_or_default()
            .into_iter()
            .find(|record| record.head.get::<Identifier>() == identifier)
        {
            investigator.body.keep_possessions(present.body);
        }
        let changed = Self::set(store, from_mut(&mut investigator));
        self.state.mark_stale();
        let mut commands = self.show(investigator);
        if changed {
            commands.extend(self.state.mark_unsaved());
        }
        if !imported.skipped.is_empty() {
            let message = format!(
                "{}: {}",
                Notice::Skipped.display(self.state.language),
                imported.skipped.join(", ")
            );
            commands.extend(self.state.toast.show(message));
        }
        commands
    }

    async fn ready(
        _viewport_width_in_px: f64,
        _viewport_height_in_px: f64,
        _rem_in_px: f64,
        now_in_ms: u64,
        _timezone_offset_minutes: i32,
        color_scheme: ColorScheme,
        _query: String,
    ) -> Self {
        let mut handler = Self::new(now_in_ms, color_scheme);
        handler.state.open(Self::find(STORE_IDENTIFIER).await).await;
        handler
    }

    fn initial_draw(&mut self) -> (Vec<Event>, Vec<Command>) {
        let mut commands = self.label_commands();
        commands.extend(self.sheet_commands());
        commands.extend(object::Appearance::<
            { Header::Appearance.number()[0] },
            { Header::Appearance.number()[1] },
        >::draw(self.color_scheme));
        commands.push(
            object::Language::<
                { Header::Language.number()[0] },
                { Header::Language.number()[1] },
            >::draw(self.state.language),
        );
        commands.extend(object::Language::<
            { Header::Language.number()[0] },
            { Header::Language.number()[1] },
        >::draw_options());
        let (events, started) = self.state.initial_draw();
        commands.extend(started);
        commands.push(Command::RemoveAttribute {
            id:        Page::Body.to_dom(),
            attribute: Attribute::Hidden,
        });
        (events, commands)
    }

    fn process_element(&mut self, event: &ElementEvent) -> (Vec<Event>, Vec<Command>) {
        let editing = self.editing();
        if let Some(output) = self.state.process_element(event, editing) {
            return output;
        }
        let commands = match (event.event_type, Page::from_dom(&event.id)) {
            (EventType::Click, Some(Page::LanguageOption(l))) => {
                self.state.language = l;
                self.state.mark_stale();
                let mut commands = vec![object::Language::<
                    { Header::Language.number()[0] },
                    { Header::Language.number()[1] },
                >::draw(l)];
                commands.extend(self.label_commands());
                commands.extend(self.sheet_commands());
                commands
            }
            (EventType::Click, Some(Page::InvestigatorOption(n))) => self.choose(n),
            (EventType::Click, Some(Page::Sheet))
                if event.id.0.last().is_some_and(|segment| segment.tag == Tag::Button) =>
            {
                self.write(&event.id, "").unwrap_or_default()
            }
            (EventType::Input, Some(Page::Sheet))
                if !replace(&mut self.editing, true) && self.state.store.is_some() =>
            {
                let id = Page::Preservation.to_dom();
                vec![Command::RemoveAttribute { id, attribute: Attribute::Disabled }]
            }
            (EventType::FocusOut, Some(Page::Sheet)) if !self.editing => vec![],
            (EventType::Change | EventType::FocusOut, Some(Page::Sheet)) => {
                let mut commands = self.change(&event.id, &event.value);
                if replace(&mut self.editing, false) {
                    commands.extend(self.state.draw_attachment());
                }
                commands
            }
            (EventType::Change, Some(Page::AppearanceOption(c))) => {
                self.color_scheme = c;
                object::Appearance::<
                    { Header::Appearance.number()[0] },
                    { Header::Appearance.number()[1] },
                >::draw(c)
            }
            _ => vec![],
        };
        (vec![], commands)
    }
}

#[cfg(all(test, target_arch = "wasm32"))]
mod tests {
    use alloc::{string::String, vec::Vec};

    use wasm_bindgen_test::*;

    #[cfg(feature = "file_store")]
    use super::handler_tests::find_version;
    #[cfg(feature = "file_store")]
    use crate::file_store::OpfsStore;
    use crate::{
        Output,
        arena::{ARENA, Ring, initialize},
        coc7th::page::Page,
        host::{EventType, js, process_event},
        object::ToastPart,
        queue::Queue,
    };

    const CLICK: u8 = 3;

    #[wasm_bindgen_test]
    async fn process_event_emits_one_frame_per_command() {
        assert_eq!(EventType::from(CLICK), EventType::Click);
        initialize();
        Queue::start(false, 0.0, 0.0, 16.0, 0, 0, String::new(), String::new(), 2).await;
        process_event();
        while ARENA.read_ring(Ring::COMMAND, |_| ()).is_some() {}

        let mut frame = Vec::new();
        frame.push(js::event("ELEMENT"));
        frame.push(CLICK);
        Page::Toast(ToastPart::Slot(1)).to_dom().encode(&mut frame);
        frame.push(0);
        frame.push(0);
        str::encode("", &mut frame);
        0.0f32.encode(&mut frame);
        0.0f32.encode(&mut frame);
        0.0f32.encode(&mut frame);
        0.0f32.encode(&mut frame);
        frame.extend_from_slice(&0f64.to_le_bytes());
        frame.extend_from_slice(&0u32.to_le_bytes());
        assert!(ARENA.write_ring(Ring::EVENT, &frame));

        process_event();

        let mut command_identifiers = Vec::new();
        while let Some(command_identifier) = ARENA.read_ring(Ring::COMMAND, |command| command[0]) {
            command_identifiers.push(command_identifier);
        }
        assert_eq!(command_identifiers, [js::command("JS_FN")]);
    }

    #[cfg(feature = "file_store")]
    #[wasm_bindgen_test]
    async fn a_store_is_found_by_the_major_and_minor_of_its_version() {
        find_version::<OpfsStore>("opfs_found").await;
    }
}

#[cfg(test)]
mod handler_tests {
    use alloc::{collections::BTreeMap, format, string::String, vec::Vec};
    use std::{fs, thread};

    use super::*;
    use crate::{
        En, Error, Input, Language, Output, Rng, Version, block_on,
        coc7th::investigator::{
            Backstory, Characteristic, Fighting, Occupation, SecondaryAttribute, Section, Skill,
            SkillValue, WealthField, every_dom, points,
        },
        credential,
        event::{
            CREATE_CREDENTIAL_REQUEST, FileEvent, LOGIN_REQUEST, LOGOUT_REQUEST, REGISTER_REQUEST,
            Response, store::Persistence,
        },
        file_store::{FileStoreError, MemoryStore, Mount},
        handler::Handler as _,
        host::{Flags, FnName, KeyName, Method, dom, states},
        object::{Authentication, Created, Modified, Preservation, Toast, ToastPart},
        time::{Zone, from_unix_timestamp_in_ms},
        vault,
    };

    fn written(command: &Command) -> (dom::Id, Option<Attribute>, String) {
        match command {
            Command::SetText { id, value } => (id.clone(), None, value.clone()),
            Command::SetAttribute { id, attribute, value } => {
                (id.clone(), Some(*attribute), value.clone())
            }
            _ => panic!("unexpected command"),
        }
    }

    fn tagged(root: Page, language: Language) -> Vec<(dom::Id, Option<Attribute>, String)> {
        let (tag, _) = language.display();
        Vec::from([(root.to_dom(), Some(Attribute::Lang), String::from(tag))])
    }

    fn labelled(target: Page, language: Language) -> Vec<(dom::Id, Option<Attribute>, String)> {
        let (_, label) = language.display();
        let mut written = tagged(target, language);
        written.push((target.to_dom(), None, String::from(label)));
        written
    }

    pub(super) async fn find_version<S: Mount>(name: &'static str) {
        let identifiers = [[3, 1, 0], [5, 1, 0], [4, 2, 0]]
            .map(|version| file_store::Identifier { name, version: Version(version) });
        for identifier in identifiers {
            store::open::<S>(identifier).await.unwrap().close();
        }
        let find = async |name, version| {
            <Handler<S> as handler::Handler>::find(file_store::Identifier { name, version })
                .await
                .unwrap()
                .version
        };

        assert_eq!(find(name, Version([9, 1, 0])).await, identifiers[1].version);
        assert_eq!(find(name, Version([0, 1, 0])).await, identifiers[1].version);
        assert_eq!(find(name, Version([4, 2, 0])).await, identifiers[2].version);
        assert_eq!(find(name, Version([4, 3, 0])).await, Version([4, 3, 0]));
        assert_eq!(find(name, Version([5, 1, 1])).await, Version([5, 1, 1]));
        assert_eq!(find(&name[1..], identifiers[0].version).await, identifiers[0].version);
    }

    #[test]
    fn a_store_is_found_by_the_major_and_minor_of_its_version() {
        block_on(find_version::<MemoryStore>("found"));
    }

    #[test]
    fn a_store_of_another_patch_version_is_opened_and_occupied() {
        let [patch, minor, major] = STORE_IDENTIFIER.version.0;
        let version = Version([patch.wrapping_add(1), minor, major]);
        let found = file_store::Identifier { version, ..STORE_IDENTIFIER };
        let apart = file_store::Identifier {
            version: Version([patch, minor.wrapping_add(1), major]),
            ..found
        };
        for identifier in [found, apart] {
            block_on(MemoryStore::open(identifier, true)).unwrap();
        }
        let mut handler = ready();
        let (_, commands) = handler.initial_draw();
        assert!(commands.contains(&store::occupancy(found)));
    }

    #[test]
    fn the_initial_draw_tags_the_language_and_reveals_the_body() {
        let mut handler = ready();
        let (events, commands) = handler.initial_draw();
        assert!(
            matches!(events.as_slice(), [Event::StoreAttached(identifier)] if identifier.name == STORE_IDENTIFIER.name)
        );
        let mut drawn = Page::draw_label(Language::Ja);
        drawn.extend(Investigator::draw_label::<{ MainSection::Sheet.number()[0] }>(Language::Ja));
        drawn.extend(handler.sheet_commands());
        let (labels, rest) = commands.split_at(drawn.len());
        assert_eq!(labels, drawn);
        assert!(labels.iter().any(|command| matches!(
            command,
            Command::SetText { value, .. } if value == Section::Skill.display(Language::Ja)
        )));
        let (appearance, rest) = rest.split_at(2);
        assert_eq!(
            appearance.iter().map(written).collect::<Vec<_>>(),
            [
                (
                    Page::AppearanceOption(ColorScheme::Light).to_dom(),
                    Some(Attribute::Checked),
                    String::new()
                ),
                (Page::Html.to_dom(), Some(Attribute::DataColorScheme), String::from("light")),
            ]
        );
        let expected: Vec<_> = tagged(Page::Html, Language::Ja)
            .into_iter()
            .chain(Language::list().iter().flat_map(|&l| labelled(Page::LanguageOption(l), l)))
            .collect();
        let (languages, rest) = rest.split_at(expected.len());
        assert_eq!(languages.iter().map(written).collect::<Vec<_>>(), expected);
        assert_eq!(
            rest,
            [
                store::occupancy(STORE_IDENTIFIER),
                Command::RemoveAttribute {
                    id:        Page::Unlock.to_dom(),
                    attribute: Attribute::Checked,
                },
                Command::RemoveAttribute {
                    id:        Page::Body.to_dom(),
                    attribute: Attribute::Hidden,
                },
            ]
        );
        let store = settle(&mut handler, handler::Handler::process_attached).1;
        let mut attachment =
            Preservation::new(Page::Preservation.to_dom(), Persistence::Stored).draw();
        attachment.extend([Page::Import, Page::Reload].map(|page| Command::RemoveAttribute {
            id:        page.to_dom(),
            attribute: Attribute::Disabled,
        }));
        let (attached, store) = store.split_at(attachment.len());
        assert_eq!(attached, attachment);
        let empty: Vec<_> = (1..=INVESTIGATOR_OPTIONS)
            .map(|n| (Page::InvestigatorOption(n).to_dom(), None, String::new()))
            .chain((1..=INVESTIGATOR_OPTIONS).map(|n| {
                (Page::InvestigatorOption(n).to_dom(), Some(Attribute::Hidden), String::new())
            }))
            .chain([
                (Page::Conflict.to_dom(), None, String::from("競合 0")),
                (Page::Conflict.to_dom(), Some(Attribute::Hidden), String::new()),
            ])
            .collect();
        let new = Command::RemoveAttribute {
            id:        Page::InvestigatorOption(0).to_dom(),
            attribute: Attribute::Disabled,
        };
        assert!(store.contains(&new));
        let store = store.iter().filter(|command| **command != new);
        assert_eq!(store.map(written).collect::<Vec<_>>(), empty);
    }

    #[test]
    fn choosing_a_language_tags_the_document() {
        let mut handler = ready();
        let english = Language::En(En::Gb);
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Page::LanguageOption(english).to_dom(),
            "",
        )
        .1;
        assert_eq!(
            commands.iter().take(1).map(written).collect::<Vec<_>>(),
            tagged(Page::Html, english)
        );
        assert_eq!(handler.state.language, english);
        let redrawn = commands.len();
        assert!(redrawn > 1);
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Page::LanguageOption(Language::Ja).to_dom(),
            "",
        )
        .1;
        assert_eq!(
            commands.iter().take(1).map(written).collect::<Vec<_>>(),
            tagged(Page::Html, Language::Ja)
        );
        assert_eq!(commands.len(), redrawn);
        assert_eq!(handler.state.language, Language::Ja);
    }

    #[test]
    fn other_targets_and_events_change_nothing() {
        let mut handler = ready();
        assert!(
            process_element(&mut handler, EventType::Click, Page::Sheet.to_dom(), "").1.is_empty()
        );
        assert!(
            process_element(&mut handler, EventType::Click, Page::Dice.to_dom(), "").1.is_empty()
        );
    }
    const SAMPLE: &str = r#"{ "Profile": { "Name": "鏖" }, "Wealth": {} }"#;

    fn start(handler: &mut Handler<MemoryStore>) -> u32 {
        let id = Page::Import.to_dom();
        match process_element(handler, EventType::Change, id, "").1.as_slice() {
            [Command::ReadFile { request, offset: 0, .. }, ..] => *request,
            commands => panic!("{commands:?}"),
        }
    }

    fn read(handler: &mut Handler<MemoryStore>, text: &str) -> (Vec<Event>, Vec<Command>) {
        let request = start(handler);
        let bytes = text.as_bytes().to_vec();
        handler.process_file(request, FileEvent::Part { size: bytes.len() as u32, bytes })
    }

    fn read_sample(handler: &mut Handler<MemoryStore>) -> (Vec<Event>, Vec<Command>) {
        read(handler, SAMPLE)
    }

    fn ready() -> Handler<MemoryStore> {
        block_on(Handler::ready(0.0, 0.0, 16.0, 0, 0, ColorScheme::Light, String::new()))
    }

    #[test]
    fn the_preservation_checkbox_is_a_disabled_sync_facet_in_the_html() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/coc7th/index.html"
        ))
        .unwrap();
        let name = Page::Preservation
            .to_dom()
            .0
            .iter()
            .map(|segment| {
                let tag = format!("{:?}", segment.tag).to_lowercase();
                if segment.n == 0 { tag } else { format!("{tag}-{}", segment.n) }
            })
            .collect::<Vec<String>>()
            .join("_");
        let at = html.find(&format!("id=\"{name}\"")).expect(&name);
        let start = html[..at].rfind('<').unwrap();
        let tag = &html[start..at + html[at..].find('>').unwrap()];
        assert!(tag.contains("data-facet=\"sync\""), "{tag}");
        assert!(tag.contains(" disabled "), "{tag}");
    }

    fn saved(handler: &Handler<MemoryStore>) -> Vec<Record<Investigator>> {
        handler.investigators().into_iter().map(|(_, record)| record).collect()
    }

    fn options(commands: &[Command]) -> Vec<(u16, String)> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::SetText { id, value } => (1..=INVESTIGATOR_OPTIONS)
                    .find(|&n| *id == Page::InvestigatorOption(n).to_dom())
                    .map(|n| (n, value.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn choosing_a_file_requests_its_contents_and_nothing_is_fetched_on_the_initial_draw() {
        let mut handler = ready();
        let (_, commands) = handler.initial_draw();
        assert!(!commands.iter().any(|command| matches!(command, Command::Fetch { .. })));
        assert!(states(&commands, &Page::Preservation.to_dom(), Attribute::Disabled).is_empty());
        assert!(matches!(
            process_element(&mut handler, EventType::Change, Page::Import.to_dom(), "").1.as_slice(),
            [Command::ReadFile { id, offset: 0, .. }] if *id == Page::Import.to_dom()
        ));
    }

    #[test]
    fn a_file_read_part_by_part_is_imported_once_its_size_is_reached() {
        let mut handler = ready();
        let (head, tail) = SAMPLE.as_bytes().split_at(20);
        let part =
            |bytes: &[u8]| FileEvent::Part { size: SAMPLE.len() as u32, bytes: bytes.to_vec() };
        let request = start(&mut handler);
        let (events, commands) = handler.process_file(request, part(head));
        assert!(events.is_empty());
        assert!(matches!(
            commands.as_slice(),
            [Command::ReadFile { id, request: next, offset: 20 }]
                if *id == Page::Import.to_dom() && *next == request
        ));
        assert_eq!(handler.investigator.name, "");

        handler.process_file(request, part(tail));
        assert_eq!(handler.investigator.name, "鏖");
    }

    #[test]
    fn a_sheet_imported_again_overwrites_its_record_and_keeps_the_creation_time() {
        let read = |handler: &mut Handler<MemoryStore>, now_in_ms: u64, text: &str| {
            handler.state.now_in_ms = now_in_ms;
            let request = start(handler);
            let bytes = text.as_bytes().to_vec();
            handler.process_file(request, FileEvent::Part { size: bytes.len() as u32, bytes }).1
        };
        let sheet = |name: &str| {
            format!(
                r#"{{ "identifier": "01a225ea48597af5aa3b601e309f1071", "Profile": {{ "Name": "{name}" }} }}"#
            )
        };
        let at = |now_in_ms: i64| from_unix_timestamp_in_ms(now_in_ms, Zone::ZERO);
        let mut handler = ready();
        read(&mut handler, 946684800000, &sheet("a"));
        let commands = read(&mut handler, 946771200000, &sheet("b"));
        for (field, date) in [(Profile::Created, "2000-01-01"), (Profile::Modified, "2000-01-02")] {
            let id = field.dom::<{ MainSection::Sheet.number()[0] }>()[1].clone();
            assert!(commands.contains(&Command::SetText { id, value: String::from(date) }));
        }
        let records = saved(&handler);
        assert_eq!(records.iter().map(|record| record.name.as_str()).collect::<Vec<_>>(), ["b"]);
        assert_eq!(
            (records[0].head.get::<Created>().0, records[0].head.get::<Modified>().0),
            (at(946684800000), at(946771200000))
        );
        assert_eq!(handler.investigator, records[0]);
        read(&mut handler, 946771200000, SAMPLE);
        assert_eq!(saved(&handler).len(), 2);
    }

    #[test]
    fn a_sheet_already_held_is_shown_as_stored_and_writes_nothing() {
        const SHEET: &str =
            r#"{ "identifier": "01a225ea48597af5aa3b601e309f1071", "Profile": { "Name": "a" } }"#;
        let read = |handler: &mut Handler<MemoryStore>, now_in_ms: u64| {
            handler.state.now_in_ms = now_in_ms;
            let request = start(handler);
            let bytes = SHEET.as_bytes().to_vec();
            handler.process_file(request, FileEvent::Part { size: bytes.len() as u32, bytes }).1
        };
        let mut handler = ready();
        read(&mut handler, 946684800000);
        handler.state.save(false);
        assert!(handler.state.saved());
        let commands = read(&mut handler, 946771200000);
        for field in [Profile::Created, Profile::Modified] {
            let id = field.dom::<{ MainSection::Sheet.number()[0] }>()[1].clone();
            assert!(commands.contains(&Command::SetText { id, value: String::from("2000-01-01") }));
        }
        assert!(handler.state.saved());
        assert!(handler.state.store.as_ref().unwrap().pending().is_empty());
        assert_eq!(saved(&handler), [handler.investigator.clone()]);
    }

    #[test]
    fn an_imported_sheet_stays_unsaved_until_the_sync_checkbox_saves_it() {
        let mut handler = ready();
        let (events, commands) = read_sample(&mut handler);
        assert!(events.is_empty());
        let [
            Command::SetText { id, value },
            ..,
            Command::SetText { id: toast, value: message },
            Command::JsFn { id: slot, name: FnName::ShowToast },
        ] = commands.as_slice()
        else {
            panic!("unexpected commands");
        };
        assert_eq!(*id, Page::Investigator.to_dom());
        assert_eq!(value, "鏖");
        assert_eq!(*toast, Toast::to_dom(ToastPart::Text(1)));
        assert_eq!(*slot, Toast::to_dom(ToastPart::Slot(1)));
        assert_eq!(message, "取り込めなかった項目: Wealth");
        assert_eq!(handler.investigator.name, "鏖");
        assert_eq!(
            states(&commands, &Page::Preservation.to_dom(), Attribute::Disabled).last().copied(),
            Some(false)
        );
        assert!(options(&commands).is_empty());
        assert_eq!(handler.state.store.as_ref().unwrap().pending().len(), 1);
        let written: Vec<_> = commands
            .iter()
            .filter_map(|command| match command {
                Command::SetValue { id, value } => Some((id.clone(), value.clone())),
                _ => None,
            })
            .collect();
        let name_input = Profile::Name.dom::<{ MainSection::Sheet.number()[0] }>()[1].clone();
        assert!(written.contains(&(name_input, String::from("鏖"))));

        let (events, commands) =
            process_element(&mut handler, EventType::Change, Page::Preservation.to_dom(), "");
        assert!(events.is_empty());
        assert_eq!(
            states(&commands, &Page::Preservation.to_dom(), Attribute::Disabled).last().copied(),
            Some(true)
        );
        assert_eq!(states(&commands, &Page::Preservation.to_dom(), Attribute::Checked), [false]);
        assert_eq!(
            options(&commands),
            [(1, String::from("鏖")), (2, String::new()), (3, String::new()), (4, String::new())]
        );
        let store = handler.state.store.as_ref().unwrap();
        assert_eq!(store.pending().len(), 0);
        assert_eq!(
            store.decode::<Record<Investigator>>(1).map(|s| s.name.clone()),
            Some(String::from("鏖"))
        );
    }

    #[test]
    fn a_saved_investigator_is_listed_on_startup_and_drawn_when_chosen() {
        let mut handler = ready();
        read_sample(&mut handler);
        process_element(&mut handler, EventType::Change, Page::Preservation.to_dom(), "");
        handler.investigator = Record::new(Investigator::ZERO);
        let (events, _) = handler.initial_draw();
        assert!(matches!(events.as_slice(), [Event::StoreAttached(_)]));
        let (_, commands) = settle(&mut handler, handler::Handler::process_attached);
        assert_eq!(options(&commands)[0], (1, String::from("鏖")));
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Page::InvestigatorOption(1).to_dom(),
            "",
        )
        .1;
        assert!(matches!(commands.first(),
            Some(Command::SetText { id, value }) if *id == Page::Investigator.to_dom() && value == "鏖"));
        assert_eq!(handler.investigator.name, "鏖");
        assert!(
            process_element(
                &mut handler,
                EventType::Click,
                Page::InvestigatorOption(2).to_dom(),
                ""
            )
            .1
            .is_empty()
        );
    }

    fn sheet_id(path: &[(Tag, u16)]) -> Id {
        let mut root = vec![(Tag::Main, 0), (Tag::Section, MainSection::Sheet.number()[0])];
        root.extend(path);
        Id::new(&root)
    }

    fn skill_id(row: u16, cell: &[(Tag, u16)]) -> Id {
        let path = [(Tag::Section, 40), (Tag::Table, 0), (Tag::Tbody, 0), (Tag::Tr, row)];
        sheet_id(&[&path, cell].concat())
    }

    fn name_id(row: u16) -> Id {
        skill_id(row, &[(Tag::Td, 1), (Tag::Label, 0), (Tag::Input, 0)])
    }

    fn points_id(row: u16, column: u16) -> Id {
        skill_id(row, &[(Tag::Td, column), (Tag::Input, 0)])
    }

    fn option_id(row: u16, n: u16) -> Id {
        skill_id(row, &[(Tag::Td, 1), (Tag::Div, 0), (Tag::Button, n)])
    }

    fn characteristic_id(characteristic: Characteristic, column: u16) -> Id {
        sheet_id(&[
            (Tag::Section, 20),
            (Tag::Table, 0),
            (Tag::Tbody, 0),
            (Tag::Tr, characteristic.number()),
            (Tag::Td, column),
            (Tag::Input, 0),
        ])
    }

    fn change(handler: &mut Handler<MemoryStore>, id: Id, value: &str) -> Vec<Command> {
        process_element(handler, EventType::Change, id, value).1
    }

    fn fields() -> Vec<(Id, String)> {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/coc7th/index.html"
        ))
        .unwrap();
        let mut tags = BTreeMap::new();
        for id in every_dom::<{ MainSection::Sheet.number()[0] }>() {
            for segment in id.0 {
                tags.insert(format!("{:?}", segment.tag).to_lowercase(), segment.tag);
            }
        }
        tags.insert(String::from("label"), Tag::Label);
        let start = html.find("id=\"main_section-1\"").unwrap();
        let end = html.find("id=\"main_section-2\"").unwrap_or(html.len());
        html[start..end]
            .split('<')
            .filter(|tag| tag.starts_with("input ") || tag.starts_with("textarea "))
            .filter(|tag| !tag[..tag.find('>').unwrap()].ends_with(" disabled"))
            .filter_map(|tag| {
                let name = tag.split("id=\"").nth(1).expect(tag).split('"').next().unwrap();
                let path = name.strip_prefix("main_section-1_")?;
                let path: Vec<(Tag, u16)> = path
                    .split('_')
                    .map(|part| {
                        let (name, n) = part.split_once('-').unwrap_or((part, "0"));
                        (tags[name], n.parse().unwrap())
                    })
                    .collect();
                Some((sheet_id(&path), String::from(tag)))
            })
            .collect()
    }

    #[test]
    fn every_field_of_the_sheet_is_stored_and_shown_again() {
        let fields = fields();
        assert_eq!(fields.len(), 393);
        let mut handler = ready();
        let mut values = Vec::new();
        for (index, (id, tag)) in fields.iter().enumerate() {
            if tag.contains("type=\"checkbox\"") {
                continue;
            }
            let value = if tag.contains("inputmode=\"numeric\"") {
                format!("{}", index % 90 + 1)
            } else {
                format!("v{index}")
            };
            let listed = skill_row(id).is_some_and(|row| {
                Skill::from_row(row).is_some_and(|(skill, free)| {
                    !free && skill != Skill::LanguageOther && skill.free_row().is_some()
                })
            });
            if listed && !tag.contains("inputmode") {
                continue;
            }
            let commands = change(&mut handler, id.clone(), &value);
            assert!(!noticed(&commands), "{tag}");
            assert!(!commands.iter().any(|c| c == &shown(id, &value)), "{tag}");
            assert_ne!(saved(&handler)[0].body, Investigator::ZERO, "{tag}");
            values.push((id, value, tag));
        }
        let [stored] = saved(&handler).try_into().unwrap();
        let commands = handler.show(Record::new(Investigator::ZERO));
        for (id, value, tag) in &values {
            assert!(!commands.contains(&shown(id, value)), "{tag}");
        }
        let commands = handler.show(stored);
        for (id, value, tag) in &values {
            assert!(commands.contains(&shown(id, value)), "{tag} {value}");
        }
    }

    fn skill_row(id: &Id) -> Option<u16> {
        let [_, _, section, _, _, row, ..] = id.0.as_slice() else {
            return None;
        };
        (section.n == 40).then_some(row.n)
    }

    fn shown(id: &Id, value: &str) -> Command {
        Command::SetValue { id: id.clone(), value: String::from(value) }
    }

    fn noticed(commands: &[Command]) -> bool {
        commands.iter().any(|c| matches!(c, Command::JsFn { name: FnName::ShowToast, .. }))
    }

    #[test]
    fn a_blank_sheet_becomes_a_new_investigator_with_its_first_change() {
        let mut handler = ready();
        handler.state.now_in_ms = 946684800000;
        let name = Profile::Name.dom::<{ MainSection::Sheet.number()[0] }>()[1].clone();
        assert!(!noticed(&change(&mut handler, name.clone(), "")));
        assert!(saved(&handler).is_empty());
        let commands = change(&mut handler, name.clone(), "鏖");
        assert_eq!(options(&commands)[0], (1, String::from("鏖")));
        let [first] = saved(&handler).try_into().unwrap();
        assert_ne!(first.head.get::<Identifier>(), Identifier::ZERO);
        handler.state.save(false);
        handler.state.now_in_ms = 946771200000;
        change(&mut handler, name.clone(), "鏖");
        assert_eq!(saved(&handler).first(), Some(&first));
        assert!(handler.state.saved());
        change(&mut handler, name, "b");
        assert!(!handler.state.saved());
        let [second] = saved(&handler).try_into().unwrap();
        assert_eq!(second.head.get::<Identifier>(), first.head.get::<Identifier>());
        assert_eq!(second.head.get::<Created>(), first.head.get::<Created>());
        assert_ne!(second.head.get::<Modified>(), first.head.get::<Modified>());
    }

    #[test]
    fn a_new_sheet_leaves_every_unsaved_change_to_the_next_save() {
        let mut handler = ready();
        let name = Profile::Name.dom::<{ MainSection::Sheet.number()[0] }>()[1].clone();
        let new = Page::InvestigatorOption(0).to_dom();
        let names = |handler: &Handler<MemoryStore>| {
            saved(handler).iter().map(|record| record.name.clone()).collect::<Vec<_>>()
        };
        change(&mut handler, name.clone(), "a");
        let commands = process_element(&mut handler, EventType::Click, new.clone(), "").1;
        assert!(commands.contains(&shown(&name, "")));
        assert_eq!(commands.last(), Some(&Command::Focus { id: name.clone() }));
        assert!(!handler.state.saved());
        assert_eq!(names(&handler), ["a"]);
        change(&mut handler, name.clone(), "b");
        assert_eq!(names(&handler), ["a", "b"]);
        process_element(&mut handler, EventType::Click, Page::InvestigatorOption(1).to_dom(), "");
        assert_eq!(handler.investigator.name, "a");
        process_element(&mut handler, EventType::Input, name.clone(), "c");
        process_element(&mut handler, EventType::FocusOut, name, "c");
        process_element(&mut handler, EventType::Click, new, "");
        assert_eq!(names(&handler), ["c", "b"]);
        handler.state.save(false);
        assert!(handler.state.saved());
        assert_eq!(names(&handler), ["c", "b"]);
        process_element(&mut handler, EventType::Click, Page::Reload.to_dom(), "");
        assert_eq!(names(&handler), ["c", "b"]);
    }

    #[test]
    fn a_new_sheet_is_offered_while_the_list_can_show_it() {
        let mut handler = ready();
        let name = Profile::Name.dom::<{ MainSection::Sheet.number()[0] }>()[1].clone();
        let new = Page::InvestigatorOption(0).to_dom();
        for n in 1..=INVESTIGATOR_OPTIONS {
            process_element(&mut handler, EventType::Click, new.clone(), "");
            let commands = change(&mut handler, name.clone(), "a");
            let full = n == INVESTIGATOR_OPTIONS;
            assert_eq!(states(&commands, &new, Attribute::Disabled), [full]);
        }
    }

    #[test]
    fn a_field_left_without_a_change_event_is_stored_once() {
        let mut handler = ready();
        let name = Profile::Name.dom::<{ MainSection::Sheet.number()[0] }>()[1].clone();
        process_element(&mut handler, EventType::FocusOut, name.clone(), "a");
        assert!(saved(&handler).is_empty());
        let saving = |commands: &[Command]| {
            states(commands, &Page::Preservation.to_dom(), Attribute::Disabled)
        };
        let typed = process_element(&mut handler, EventType::Input, name.clone(), "").1;
        assert_eq!(saving(&typed), [false]);
        let left = process_element(&mut handler, EventType::FocusOut, name.clone(), "").1;
        assert_eq!(saving(&left), [true]);
        process_element(&mut handler, EventType::Input, name.clone(), "a");
        let left = process_element(&mut handler, EventType::FocusOut, name.clone(), "a").1;
        assert_eq!(saving(&left).last(), Some(&false));
        let stored = saved(&handler);
        assert_eq!(stored[0].name, "a");
        handler.state.now_in_ms += 60_000;
        process_element(&mut handler, EventType::Change, name, "a");
        assert_eq!(saved(&handler), stored);
    }

    #[test]
    fn the_blank_sheet_is_drawn_from_the_start() {
        let (_, commands) = ready().initial_draw();
        let dodge = skill_id(Skill::Dodge.number(), &[(Tag::Td, 2)]);
        let accounting = skill_id(Skill::Accounting.number(), &[(Tag::Td, 7)]);
        for (id, value) in [(dodge, "0"), (accounting, "5")] {
            assert!(commands.contains(&Command::SetText { id, value: String::from(value) }));
        }
    }

    #[test]
    fn a_value_the_sheet_cannot_hold_is_reported_and_replaced_by_the_stored_one() {
        let mut handler = ready();
        let strength = characteristic_id(Characteristic::Strength, 1);
        change(&mut handler, strength.clone(), "50");
        let stored = saved(&handler);
        for value in ["a", "1.5", "99999", "-1"] {
            let commands = change(&mut handler, strength.clone(), value);
            assert!(noticed(&commands), "{value}");
            assert!(commands.contains(&shown(&strength, "50")), "{value}");
            assert_eq!(saved(&handler), stored);
        }
        let commands = change(&mut handler, strength.clone(), " 060 ");
        assert!(commands.contains(&shown(&strength, "60")));
        let commands = change(&mut handler, strength.clone(), "");
        assert!(commands.contains(&shown(&strength, "0")));
    }

    #[test]
    fn a_change_without_a_store_is_reported_and_taken_back() {
        let mut handler = ready();
        let name = Profile::Name.dom::<{ MainSection::Sheet.number()[0] }>()[1].clone();
        change(&mut handler, name.clone(), "a");
        let held = handler.investigator.clone();
        handler.state.store = None;
        let commands = change(&mut handler, name.clone(), "b");
        assert!(noticed(&commands));
        assert!(commands.contains(&shown(&name, "a")));
        assert_eq!(handler.investigator, held);
    }

    #[test]
    fn a_change_redraws_only_what_follows_from_it() {
        let mut handler = ready();
        let sheet = |handler: &mut Handler<MemoryStore>, id: Id, value: &str| {
            let commands = change(handler, id, value);
            commands
                .into_iter()
                .filter_map(|command| match command {
                    Command::SetText { id, value } | Command::SetValue { id, value }
                        if id.0[0].tag == Tag::Main =>
                    {
                        Some((id, value))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        for characteristic in Characteristic::list() {
            sheet(&mut handler, characteristic_id(*characteristic, 1), "50");
        }
        sheet(&mut handler, points_id(Skill::Dodge.number(), 3), "10");
        let body = &handler.investigator.body;
        let derived = |body: &Investigator| {
            [body.hit_points, body.magic_points, body.sanity, body.build as u8, body.move_rate]
        };
        assert_eq!(derived(body), [10, 10, 50, 0, 8]);
        let power = sheet(&mut handler, characteristic_id(Characteristic::Power, 1), "80");
        assert_eq!(derived(&handler.investigator.body), [10, 16, 80, 0, 8]);
        assert_eq!(power.len(), 3, "{power:?}");
        let sanity = SecondaryAttribute::Sanity.number();
        let sanity =
            sheet_id(&[(Tag::Section, 30), (Tag::Dl, 0), (Tag::Dd, sanity), (Tag::Input, 0)]);
        assert_eq!(sheet(&mut handler, sanity, "70"), []);
        sheet(&mut handler, characteristic_id(Characteristic::Power, 1), "60");
        assert_eq!(derived(&handler.investigator.body), [10, 12, 70, 0, 8]);
        sheet(&mut handler, characteristic_id(Characteristic::Size, 1), "90");
        assert_eq!(derived(&handler.investigator.body), [14, 12, 70, 1, 7]);
        sheet(&mut handler, characteristic_id(Characteristic::Constitution, 1), "999");
        assert_eq!(handler.investigator.hit_points, 108);
        sheet(&mut handler, characteristic_id(Characteristic::Constitution, 1), "9999");
        assert_eq!(handler.investigator.hit_points, u8::MAX);
        let age = Profile::Age.number();
        let age = sheet_id(&[
            (Tag::Section, 10),
            (Tag::Dl, 0),
            (Tag::Dd, age),
            (Tag::Label, 0),
            (Tag::Input, 0),
        ]);
        sheet(&mut handler, age, "45");
        assert_eq!(handler.investigator.move_rate, 6);
    }

    #[test]
    fn the_age_buttons_step_the_age_and_stop_at_zero() {
        let mut handler = ready();
        let button = |n: u16| {
            let age = Profile::Age.number();
            sheet_id(&[
                (Tag::Section, 10),
                (Tag::Dl, 0),
                (Tag::Dd, age),
                (Tag::Label, 0),
                (Tag::Button, n),
            ])
        };
        for (n, age) in [(1, 0), (2, 1), (2, 2), (1, 1)] {
            process_element(&mut handler, EventType::Click, button(n), "");
            assert_eq!(handler.investigator.age, age);
        }
        assert_eq!(saved(&handler)[0].body.age, 1);
    }

    #[test]
    fn a_known_occupation_is_held_by_kind_and_any_other_by_name() {
        let mut handler = ready();
        let occupation = Profile::Occupation.dom::<{ MainSection::Sheet.number()[0] }>()[1].clone();
        for (text, held) in [
            ("Soldier", (Occupation::Soldier, "")),
            ("占星術師", (Occupation::Custom, "占星術師")),
            (Occupation::Soldier.display(Language::Ja), (Occupation::Soldier, "")),
            ("", (Occupation::Custom, "")),
        ] {
            assert!(!noticed(&change(&mut handler, occupation.clone(), text)));
            let body = &handler.investigator.body;
            assert_eq!((body.occupation, body.occupation_name.as_str()), held);
        }
    }

    #[test]
    fn a_chosen_specialization_is_held_once_it_has_points() {
        let mut handler = ready();
        let row = Skill::Fighting.number();
        let sword = Specialty::Fighting(Fighting::Sword);
        let brawl = Specialty::Fighting(Fighting::Brawl);
        let [forty, thirty] = [40, 30].map(|number| points(number, 0, 0, 0));
        let choose = |handler: &mut Handler<MemoryStore>, fighting: Fighting| {
            process_element(handler, EventType::Click, option_id(row, fighting.number()), "").1
        };
        let held = |handler: &Handler<MemoryStore>| {
            let list = &handler.investigator.specializations;
            list.iter().map(|s| (s.specialty, s.points)).collect::<Vec<_>>()
        };
        let commands = choose(&mut handler, Fighting::Sword);
        assert!(commands.contains(&shown(&name_id(row), sword.display(Language::Ja))));
        assert!(saved(&handler).is_empty());
        change(&mut handler, points_id(row, 3), "40");
        assert_eq!(held(&handler), [(sword, forty)]);
        let commands = choose(&mut handler, Fighting::Brawl);
        assert!(commands.contains(&shown(&points_id(row, 3), "0")));
        assert_eq!(held(&handler), [(sword, forty)]);
        change(&mut handler, points_id(row, 3), "30");
        assert_eq!(held(&handler), [(sword, forty), (brawl, thirty)]);
        let commands = change(&mut handler, name_id(row), sword.display(Language::Ja));
        assert!(commands.contains(&shown(&points_id(row, 3), "40")));
        change(&mut handler, points_id(row, 3), "45");
        assert_eq!(held(&handler), [(sword, points(45, 0, 0, 0)), (brawl, thirty)]);
        assert_eq!(saved(&handler), [handler.investigator.clone()]);
    }

    #[test]
    fn a_choice_without_points_ends_with_the_sheet_it_was_made_on() {
        let mut handler = ready();
        let row = Skill::Fighting.number();
        process_element(&mut handler, EventType::Click, option_id(row, 1), "");
        let sheet = r#"{ "identifier": "01a225ea48597af5aa3b601e309f1071" }"#;
        let (_, commands) = read(&mut handler, sheet);
        assert!(commands.contains(&shown(&name_id(row), "")));
        assert!(handler.specialties.is_empty());
    }

    #[test]
    fn the_own_language_follows_the_education_wherever_its_points_are_held() {
        let mut handler = ready();
        change(&mut handler, characteristic_id(Characteristic::Education, 1), "50");
        let row = Skill::LanguageOwn.number();
        let name = every_dom::<{ MainSection::Sheet.number()[0] }>()
            .into_iter()
            .find(|id| skill_row(id) == Some(row) && id.0.iter().any(|s| s.tag == Tag::Input))
            .unwrap();
        change(&mut handler, name, "日本語");
        let base = |handler: &Handler<MemoryStore>| {
            let list = Skill::LanguageOwn.project(&handler.investigator, &[]);
            (list[0].0.as_deref().map(|found| found.name.clone()), list[0].1[0])
        };
        assert_eq!(base(&handler), (Some(String::from("日本語")), 50));
        change(&mut handler, characteristic_id(Characteristic::Education, 1), "70");
        assert_eq!(base(&handler), (Some(String::from("日本語")), 70));
    }

    #[test]
    fn a_memo_emptied_again_leaves_no_blank_behind() {
        let mut handler = ready();
        let memo = |n: u16| {
            sheet_id(&[(Tag::Section, 170), (Tag::Dl, 0), (Tag::Dd, 170 + n), (Tag::Textarea, 0)])
        };
        change(&mut handler, memo(0), "a");
        change(&mut handler, memo(3), "b");
        assert_eq!(handler.investigator.memos.len(), 4);
        change(&mut handler, memo(3), "");
        assert_eq!(handler.investigator.memos.len(), 1);
    }

    #[test]
    fn points_entered_before_the_specialization_move_to_the_one_chosen() {
        let mut handler = ready();
        let row = Skill::Science.number();
        change(&mut handler, points_id(row, 4), "25");
        assert_eq!(handler.investigator.skills[Skill::Science.index()], points(0, 25, 0, 0));
        process_element(&mut handler, EventType::Click, option_id(row, 1), "");
        assert_eq!(handler.investigator.skills[Skill::Science.index()], SkillValue::ZERO);
        let [found] = handler.investigator.specializations.as_slice() else { panic!() };
        assert_eq!((found.specialty.known(), found.points), (true, points(0, 25, 0, 0)));
    }

    #[test]
    fn an_unlisted_specialization_goes_to_the_free_row_and_is_refused_while_it_is_taken() {
        let mut handler = ready();
        let (row, free) = (Skill::ArtAndCraft.number(), Skill::ArtAndCraft.free_row().unwrap());
        let commands = change(&mut handler, name_id(row), "Origami");
        assert!(!noticed(&commands));
        assert!(commands.contains(&shown(&name_id(row), "")));
        assert_eq!(handler.investigator.specializations[0].name, "Origami");
        assert!(noticed(&change(&mut handler, name_id(row), "Ikebana")));
        assert_eq!(handler.investigator.specializations.len(), 1);
        change(&mut handler, points_id(free, 4), "10");
        assert_eq!(handler.investigator.specializations[0].points, points(0, 10, 0, 0));
        change(&mut handler, points_id(free, 4), "0");
        let free_name = every_dom::<{ MainSection::Sheet.number()[0] }>()
            .into_iter()
            .find(|id| skill_row(id) == Some(free) && id.0.iter().any(|s| s.tag == Tag::Input))
            .unwrap();
        change(&mut handler, free_name, "");
        assert!(handler.investigator.specializations.is_empty());
    }

    #[test]
    fn one_backstory_entry_at_most_is_the_key_connection() {
        let mut handler = ready();
        let checkbox = |entry: &Backstory| {
            sheet_id(&[
                (Tag::Section, 160),
                (Tag::Dl, 0),
                (Tag::Dt, entry.number()),
                (Tag::Input, 0),
            ])
        };
        for (entry, held) in [
            (Backstory::Trait, true),
            (Backstory::PersonalDescription, true),
            (Backstory::PersonalDescription, false),
        ] {
            change(&mut handler, checkbox(&entry), "on");
            assert_eq!(handler.investigator.key_connection, held.then_some(entry));
        }
    }

    #[test]
    fn an_import_keeps_the_possessions_it_cannot_read() {
        let mut handler = ready();
        const SHEET: &str =
            r#"{ "identifier": "01a225ea48597af5aa3b601e309f1071", "Profile": { "Name": "a" } }"#;
        read(&mut handler, SHEET);
        let cash = WealthField::Cash.number();
        change(
            &mut handler,
            sheet_id(&[(Tag::Section, 150), (Tag::Dl, 2), (Tag::Dd, cash), (Tag::Input, 0)]),
            "£5",
        );
        read(&mut handler, SHEET);
        assert_eq!(saved(&handler)[0].body.wealth, ["", "£5", ""]);
    }

    #[test]
    fn an_unreadable_file_is_reported_and_a_read_started_earlier_is_ignored() {
        let mut handler = ready();
        let earlier = start(&mut handler);
        let request = start(&mut handler);
        assert!(handler.process_file(earlier, FileEvent::Unreadable).1.is_empty());
        let commands = handler.process_file(request, FileEvent::Unreadable).1;
        assert!(commands.iter().any(|command| matches!(command,
            Command::SetText { value, .. } if value == "データを読み込めませんでした")));
        assert_eq!(handler.state.store.as_ref().unwrap().pending().len(), 0);
        assert!(handler.process_file(request, FileEvent::Unreadable).1.is_empty());
    }

    #[test]
    fn closing_the_handler_releases_the_store() {
        let mut handler = ready();
        assert!(handler.state.save(false).0.is_empty());
        assert!(handler.close().is_empty());
        let (events, commands) = handler.state.save(false);
        assert!(matches!(events.as_slice(), [Event::StoreLost(_)]));
        assert!(matches!(
            commands.as_slice(),
            [
                Command::Error { error: Error::FileStore(FileStoreError::InvalidState(_)) },
                Command::RemoveAttribute { attribute: Attribute::Checked, .. },
                Command::RemoveAttribute { attribute: Attribute::Disabled, .. },
            ]
        ));
    }
    #[test]
    fn a_store_attached_again_lists_its_saved_investigators() {
        let mut handler = ready();
        read_sample(&mut handler);
        process_element(&mut handler, EventType::Change, Page::Preservation.to_dom(), "");
        let disk = block_on(MemoryStore::open(STORE_IDENTIFIER, true)).unwrap();

        handler.close();
        handler.process_lost();
        let (events, commands) = handler.process_opened(Ok(disk));
        assert!(matches!(events.as_slice(), [Event::StoreAttached(_)]) && commands.is_empty());
        let (_, commands) = settle(&mut handler, handler::Handler::process_attached);
        assert_eq!(options(&commands)[0], (1, String::from("鏖")));
    }

    #[test]
    fn a_lost_store_is_replaced_and_the_pending_change_survives() {
        let mut handler = ready();
        handler.state.store.as_mut().unwrap().set(1, b"kept".to_vec());
        let disk = block_on(MemoryStore::open(STORE_IDENTIFIER, true)).unwrap();

        handler.close();
        let (events, _) = handler.state.save(false);
        assert!(matches!(events.as_slice(), [Event::StoreLost(_)]));
        handler.process_lost();
        handler.process_opened(Ok(disk.clone()));
        assert_eq!(handler.state.store.as_ref().unwrap().get(1), Some(&b"kept"[..]));
        let (events, commands) = handler.state.save(false);
        assert!(events.is_empty());
        assert_eq!(
            states(&commands, &Page::Preservation.to_dom(), Attribute::Disabled).last().copied(),
            Some(true)
        );
        assert_eq!(MemoryStore::new(disk).unwrap().get(1), Some(&b"kept"[..]));
    }

    fn walk(seed: u64) {
        let preservation = Page::Preservation.to_dom();
        let mut rng = Rng::new(seed);
        let mut handler = ready();
        let disk = block_on(MemoryStore::open(STORE_IDENTIFIER, true)).unwrap();
        let mut disabled = [true, true];
        let mut imported: Vec<Identifier> = Vec::new();
        let mut held: Option<Identifier> = None;
        let mut commands = handler.initial_draw().1;
        commands.extend(handler.process_attached().1);
        for step in 0..80 {
            let context = format!("seed {seed} step {step}");
            for (disabled, id) in disabled.iter_mut().zip([&preservation, &Page::Import.to_dom()]) {
                if let Some(&state) = states(&commands, id, Attribute::Disabled).last() {
                    *disabled = state;
                }
            }
            let attached = handler.state.store.is_some();
            assert_eq!(disabled[0], !attached || handler.state.saved(), "{context}");
            assert_eq!(disabled[1], !attached, "{context}");
            if handler.state.saved() {
                let committed =
                    store::list::<Investigator>(&MemoryStore::new(disk.clone()).unwrap());
                let committed: Vec<Identifier> =
                    committed.unwrap().iter().map(|record| record.head.get()).collect();
                assert!(imported.iter().all(|i| committed.contains(i)), "{context}");
            }
            commands = match rng.below(5) {
                0 if attached || held.is_none() => {
                    let identifier = Identifier([step + 1; 16]);
                    let text = format!(
                        r#"{{ "identifier": "{identifier}", "Profile": {{ "Name": "{step}" }} }}"#
                    );
                    if attached {
                        imported.push(identifier);
                    } else {
                        held = Some(identifier);
                    }
                    read(&mut handler, &text).1
                }
                1 => process_element(&mut handler, EventType::Change, preservation.clone(), "").1,
                2 if attached => handler.process_lost().1,
                3 if !attached => {
                    imported.extend(held.take());
                    let mut commands = handler.process_opened(Ok(disk.clone())).1;
                    commands.extend(handler.process_attached().1);
                    commands
                }
                4 => {
                    let option = Page::InvestigatorOption(1 + rng.below(3) as u16).to_dom();
                    process_element(&mut handler, EventType::Click, option, "").1
                }
                _ => Vec::new(),
            };
        }
    }

    #[test]
    fn a_random_walk_keeps_the_controls_and_the_disk_in_step_with_the_store() {
        for seed in 0..60 {
            thread::spawn(move || walk(seed)).join().unwrap();
        }
    }

    fn settle(
        handler: &mut Handler<MemoryStore>,
        process: impl FnOnce(&mut Handler<MemoryStore>) -> (Vec<Event>, Vec<Command>),
    ) -> (Vec<Event>, Vec<Command>) {
        let (mut events, mut commands) = process(handler);
        let (resumed, redrawn) = handler.resume();
        events.extend(resumed);
        commands.extend(redrawn);
        (events, commands)
    }

    fn process_element(
        handler: &mut Handler<MemoryStore>,
        event_type: EventType,
        id: dom::Id,
        value: &str,
    ) -> (Vec<Event>, Vec<Command>) {
        let event = ElementEvent { value: String::from(value), ..element_event(event_type, id) };
        settle(handler, |handler| handler.process_element(&event))
    }

    fn element_event(event_type: EventType, id: dom::Id) -> ElementEvent {
        ElementEvent {
            event_type,
            id,
            key: KeyName::Other,
            flags: Flags::ZERO,
            value: String::new(),
            client_x: 0.0,
            client_y: 0.0,
            local_x: 0.0,
            local_y: 0.0,
            time_stamp: 0.0,
            pointer_id: 0,
        }
    }

    #[test]
    fn the_keyring_follows_the_dialog_the_form_and_the_session_responses() {
        let (email, password) = ("a@example.jp", "passphrase");
        let stretch = credential::stretch(email, password).unwrap();
        let wrap_key = credential::wrap_key(&stretch);
        let root = vault::Root {
            generation: vault::FIRST_GENERATION,
            key:        [7u8; credential::KEY_LENGTH],
        };
        let mut accepted = Vec::new();
        Identifier([3; 16]).encode(&mut accepted);
        1u16.encode(&mut accepted);
        9u64.encode(&mut accepted);
        vault::wrap_root(&wrap_key, &root).unwrap().encode(&mut accepted);
        let mut login = Vec::new();
        credential::PROTOCOL.encode(&mut login);
        email.encode(&mut login);
        credential::authentication_key(&stretch).encode(&mut login);
        let queries = [
            ("email=a%40example.jp&password=passphrase", true, false),
            ("x=1&password=passphrase&email=A%40Example.jp&email=b", true, false),
            ("create=on&email=a%40example.jp&password=passphrase", true, true),
            ("email=a%40example.jp&password=short&create=on", false, true),
            ("email=nope&password=passphrase", false, false),
            ("create=on&email=a%40example.jp", false, true),
            ("create=on", false, true),
        ];
        let responses = [(200, accepted, true), (200, vec![1, 2, 3], false), (401, vec![], false)];
        for seed in 0..8 {
            let mut rng = Rng::new(seed);
            let mut handler = ready();
            let mut dom: Vec<(dom::Id, Attribute, bool)> = Vec::new();
            for &authentication in Authentication::list() {
                dom.push((authentication.to_dom(), Attribute::Hidden, true));
                dom.push((authentication.to_input(), Attribute::Disabled, true));
            }
            dom.push((Page::Options.to_dom(), Attribute::Hidden, true));
            dom.push((Page::Number.to_dom(), Attribute::Hidden, true));
            dom.push((Page::NumberInput.to_dom(), Attribute::Disabled, true));
            let lookup = |dom: &[(dom::Id, Attribute, bool)], id: dom::Id, attribute: Attribute| {
                dom.iter().rev().find(|(i, a, _)| *i == id && *a == attribute).is_some_and(|e| e.2)
            };
            let (mut checked, mut open, mut unlocked, mut session) = (false, false, false, false);
            for step in 0..30 {
                let fetches = |commands: &[Command]| -> Vec<(u32, Method, Vec<u8>)> {
                    commands
                        .iter()
                        .filter_map(|c| match c {
                            Command::Fetch { request, method, path, body } => {
                                let expected = match *request {
                                    REGISTER_REQUEST => "/api/v1/account",
                                    _ => "/api/v1/session",
                                };
                                assert_eq!(path, expected);
                                Some((*request, *method, body.clone()))
                            }
                            _ => None,
                        })
                        .collect()
                };
                let commands = match rng.below(7) {
                    0 if !open => {
                        let commands = process_element(
                            &mut handler,
                            EventType::Change,
                            Page::Unlock.to_dom(),
                            "on",
                        )
                        .1;
                        if unlocked {
                            let expected = if session {
                                vec![(LOGOUT_REQUEST, Method::Delete, Vec::new())]
                            } else {
                                vec![]
                            };
                            assert_eq!(fetches(&commands), expected, "{seed} {step}");
                            (unlocked, session) = (false, false);
                        } else {
                            assert!(matches!(commands.last(), Some(Command::ShowModal { .. })));
                            open = true;
                        }
                        commands
                    }
                    1 => {
                        open = false;
                        process_element(&mut handler, EventType::Close, Page::Dialog.to_dom(), "").1
                    }
                    2 | 3 => {
                        let (query, valid, create) = queries[rng.below(queries.len())];
                        let commands = process_element(
                            &mut handler,
                            EventType::Submit,
                            Page::Form.to_dom(),
                            query,
                        )
                        .1;
                        match (open, valid) {
                            (true, true) => {
                                assert!(
                                    commands.iter().any(|c| matches!(c, Command::Close { .. }))
                                );
                                let sent = fetches(&commands);
                                if create {
                                    let [(REGISTER_REQUEST, Method::Put, body)] = sent.as_slice()
                                    else {
                                        panic!("{seed} {step} {sent:?}");
                                    };
                                    let mut rest = body.strip_prefix(login.as_slice()).unwrap();
                                    let wrapped = <&[u8]>::decode(&mut rest).unwrap();
                                    assert!(rest.is_empty());
                                    assert!(vault::unwrap_root(&wrap_key, wrapped).is_ok());
                                } else {
                                    assert_eq!(
                                        sent,
                                        vec![(LOGIN_REQUEST, Method::Put, login.clone())],
                                        "{seed} {step}"
                                    );
                                }
                                (open, unlocked, session) = (false, true, false);
                            }
                            (true, false) => {
                                assert!(
                                    matches!(commands.as_slice(), [Command::Error { .. }]),
                                    "{seed} {step} {query}"
                                );
                            }
                            _ => assert!(commands.is_empty(), "{seed} {step}"),
                        }
                        commands
                    }
                    4 => {
                        let (status, body, valid) = responses[rng.below(responses.len())].clone();
                        let response = Response { request: LOGIN_REQUEST, status, body };
                        let commands = handler.process_session(&response).1;
                        match (unlocked, status) {
                            (false, 200) => assert_eq!(
                                fetches(&commands),
                                vec![(LOGOUT_REQUEST, Method::Delete, Vec::new())]
                            ),
                            (false, _) => assert!(commands.is_empty()),
                            (true, 200) if valid => {
                                assert!(matches!(
                                    commands.first(),
                                    Some(Command::CreateCredential {
                                        request: CREATE_CREDENTIAL_REQUEST,
                                        ..
                                    })
                                ));
                                session = true;
                            }
                            (true, 200) if session => {
                                assert_eq!(
                                    fetches(&commands),
                                    vec![(LOGOUT_REQUEST, Method::Delete, Vec::new())]
                                );
                                (unlocked, session) = (false, false);
                            }
                            (true, _) => {
                                assert!(commands.contains(&Command::RemoveAttribute {
                                    id:        Page::Unlock.to_dom(),
                                    attribute: Attribute::Checked,
                                }));
                                (unlocked, session) = (false, false);
                            }
                        }
                        commands
                    }
                    5 => {
                        let status = [201, 403, 409][rng.below(3)];
                        let response = Response { request: REGISTER_REQUEST, status, body: vec![] };
                        let commands = handler.process_session(&response).1;
                        match (status, unlocked) {
                            (201 | 409, true) => assert_eq!(
                                fetches(&commands),
                                vec![(LOGIN_REQUEST, Method::Put, login.clone())]
                            ),
                            (_, true) => {
                                assert!(commands.contains(&Command::RemoveAttribute {
                                    id:        Page::Unlock.to_dom(),
                                    attribute: Attribute::Checked,
                                }));
                                (unlocked, session) = (false, false);
                            }
                            _ => assert!(commands.is_empty()),
                        }
                        commands
                    }
                    _ => {
                        let response =
                            Response { request: LOGOUT_REQUEST, status: 204, body: Vec::new() };
                        let commands = handler.process_session(&response).1;
                        assert!(commands.is_empty());
                        commands
                    }
                };
                for command in &commands {
                    match command {
                        Command::SetAttribute { id, attribute: Attribute::Checked, .. }
                            if *id == Page::Unlock.to_dom() =>
                        {
                            checked = true;
                        }
                        Command::RemoveAttribute { id, attribute: Attribute::Checked }
                            if *id == Page::Unlock.to_dom() =>
                        {
                            checked = false;
                        }
                        Command::SetAttribute { id, attribute, .. } => {
                            dom.push((id.clone(), *attribute, true))
                        }
                        Command::RemoveAttribute { id, attribute } => {
                            dom.push((id.clone(), *attribute, false))
                        }
                        _ => {}
                    }
                }
                assert_eq!(
                    matches!(handler.state.dialog, Some(object::Dialog::Authentication)),
                    open,
                    "{seed} {step}"
                );
                assert_eq!(handler.state.is_unlocked(), unlocked, "{seed} {step}");
                assert_eq!(checked, unlocked, "{seed} {step}");
                if !open {
                    continue;
                }
                for &authentication in Authentication::list() {
                    let label = authentication.to_dom();
                    let input = authentication.to_input();
                    assert!(!lookup(&dom, label, Attribute::Hidden), "{seed} {step}");
                    assert!(!lookup(&dom, input, Attribute::Disabled), "{seed} {step}");
                }
                assert!(lookup(&dom, Page::Options.to_dom(), Attribute::Hidden), "{seed} {step}");
                assert!(lookup(&dom, Page::Number.to_dom(), Attribute::Hidden), "{seed} {step}");
                assert!(
                    lookup(&dom, Page::NumberInput.to_dom(), Attribute::Disabled),
                    "{seed} {step}"
                );
            }
        }
    }
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
mod simulation;
