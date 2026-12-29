use alloc::{format, string::String, vec, vec::Vec};
use core::{
    option::Option::Some,
    primitive::{f64, i32, u8, u16, u32, u64, usize},
    result::Result::{Err, Ok},
    slice::from_mut,
};

use crate::{
    ColorScheme, VERSION,
    bit::Zero,
    coc7th::{
        Entry, Kind,
        import::{self, ImportError},
        investigator::Investigator,
        page::{Dialog, Header, INVESTIGATOR_OPTIONS, MainSection, Page},
    },
    desk::{self, Notice},
    event::{self, Event, store},
    file_store::{self, FileStore, Mount},
    host::{Attribute, Command, ElementEvent, EventType},
    object::{self, Identifier, List, Record},
};

pub(super) const STORE_IDENTIFIER: file_store::Identifier =
    file_store::Identifier { name: "coc7th", version: VERSION };
const INVESTIGATOR_LIST: List =
    List::new(|n| Page::InvestigatorOption(n).to_dom(), INVESTIGATOR_OPTIONS);

type Desk<S> = desk::Desk<
    S,
    Kind,
    Page,
    Entry,
    { Dialog::Authentication.number()[0] },
    { Dialog::List.number()[0] },
    { Dialog::Submit.number()[0] },
    { Dialog::Cancel.number()[0] },
    { Header::Preservation.number()[0] },
>;

pub struct Handler<S: FileStore> {
    pub(crate) desk: Desk<S>,
    color_scheme:    ColorScheme,
    investigator:    Record<Investigator>,
}

impl<S: FileStore> Handler<S> {
    fn new(now_in_ms: u64, color_scheme: ColorScheme) -> Self {
        Self {
            desk: Desk::new(STORE_IDENTIFIER, now_in_ms),
            color_scheme,
            investigator: Record::new(Investigator::ZERO),
        }
    }

    fn investigators(&self) -> Vec<(u32, Record<Investigator>)> {
        let Some(store) = &self.desk.store else {
            return vec![];
        };
        store::ids::<Investigator>(store)
            .filter_map(|id| Some((id, store.decode::<Record<Investigator>>(id)?)))
            .collect()
    }

    fn option_commands(&self) -> Vec<Command> {
        let (saved, disputed) = (self.investigators(), self.desk.subjects());
        let mut commands: Vec<Command> = (1..=INVESTIGATOR_OPTIONS)
            .map(|n| {
                let found = saved.get(usize::from(n) - 1);
                Investigator::draw_option::<{ Header::Investigator.number()[1] }>(
                    n,
                    found.map(|(_, record)| record),
                    found.is_some_and(|(id, _)| disputed.contains(id)),
                    self.desk.language,
                )
            })
            .collect();
        commands.extend(INVESTIGATOR_LIST.show(saved.len() as u16));
        commands
    }

    fn choose(&mut self, n: u16) -> Vec<Command> {
        let Some((_, record)) = self.investigators().into_iter().nth(usize::from(n) - 1) else {
            return vec![];
        };
        self.investigator = record;
        self.sheet_commands()
    }

    fn sheet_commands(&self) -> Vec<Command> {
        Investigator::draw::<{ Header::Investigator.number()[0] }, { MainSection::Sheet.number()[0] }>(
            &self.investigator,
            self.desk.language,
        )
    }

    fn label_commands(&self) -> Vec<Command> {
        let language = self.desk.language;
        let mut commands = Page::draw_label(language);
        commands.extend(Investigator::draw_label::<{ MainSection::Sheet.number()[0] }>(language));
        commands
    }
}

impl<S: Mount> event::Handler for Handler<S> {
    type Store = S;
    type Desk = Desk<S>;

    fn desk(&mut self) -> &mut Desk<S> {
        &mut self.desk
    }

    fn redraw(&mut self) -> Vec<Command> {
        let mut commands = self.option_commands();
        let identifier: Identifier = self.investigator.head.get();
        if self.desk.store.is_none() || identifier == Identifier::ZERO {
            return commands;
        }
        let stored = self
            .investigators()
            .into_iter()
            .map(|(_, record)| record)
            .find(|record| record.head.get::<Identifier>() == identifier)
            .unwrap_or(Record::new(Investigator::ZERO));
        if stored != self.investigator {
            self.investigator = stored;
            commands.extend(self.sheet_commands());
        }
        commands
    }

    fn import(&mut self, body: &[u8]) -> Vec<Command> {
        let Some(store) = self.desk.store.as_mut() else {
            return vec![];
        };
        let imported = match import::import(body, self.desk.now_in_ms) {
            Ok(imported) => imported,
            Err(ImportError::Json(_) | ImportError::Root) => {
                return self.desk.notify(Notice::Unreadable);
            }
        };
        self.investigator = imported.investigator;
        let changed = Self::set(store, from_mut(&mut self.investigator));
        self.desk.mark_stale();
        let mut commands = self.sheet_commands();
        if changed {
            commands.extend(self.desk.mark_unsaved());
        }
        if !imported.skipped.is_empty() {
            let message = format!(
                "{}: {}",
                Notice::Skipped.display(self.desk.language),
                imported.skipped.join(", ")
            );
            commands.extend(self.desk.toast.show(message));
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
        handler.desk.open(Self::find(STORE_IDENTIFIER).await).await;
        handler
    }

    fn initial_draw(&mut self) -> (Vec<Event>, Vec<Command>) {
        let mut commands = self.label_commands();
        commands.extend(object::Appearance::<
            { Header::Appearance.number()[0] },
            { Header::Appearance.number()[1] },
        >::draw(self.color_scheme));
        commands.push(
            object::Language::<
                { Header::Language.number()[0] },
                { Header::Language.number()[1] },
            >::draw(self.desk.language),
        );
        commands.extend(object::Language::<
            { Header::Language.number()[0] },
            { Header::Language.number()[1] },
        >::draw_options());
        let (events, started) = self.desk.initial_draw();
        commands.extend(started);
        commands.push(Command::RemoveAttribute {
            id:        Page::Body.to_dom(),
            attribute: Attribute::Hidden,
        });
        (events, commands)
    }

    fn process_element(&mut self, event: &ElementEvent) -> (Vec<Event>, Vec<Command>) {
        let editing = self.editing();
        if let Some(output) = self.desk.process_element(event, editing) {
            return output;
        }
        let commands = match (event.event_type, Page::from_dom(&event.id)) {
            (EventType::Click, Some(Page::LanguageOption(l))) => {
                self.desk.language = l;
                self.desk.mark_stale();
                let mut commands = vec![object::Language::<
                    { Header::Language.number()[0] },
                    { Header::Language.number()[1] },
                >::draw(l)];
                commands.extend(self.label_commands());
                commands.extend(self.sheet_commands());
                commands
            }
            (EventType::Click, Some(Page::InvestigatorOption(n))) => self.choose(n),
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
    use alloc::{format, string::String, vec::Vec};
    use std::{fs, thread};

    use super::*;
    use crate::{
        En, Error, Input, Language, Output, Rng, Version, block_on,
        coc7th::investigator::{Profile, Section},
        credential,
        event::{
            CREATE_CREDENTIAL_REQUEST, FileEvent, Handler as _, LOGIN_REQUEST, LOGOUT_REQUEST,
            REGISTER_REQUEST, Response, store::Persistence,
        },
        file_store::{FileStoreError, MemoryStore, Mount},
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
            <Handler<S> as event::Handler>::find(file_store::Identifier { name, version })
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
        let store = settle(&mut handler, event::Handler::process_attached).1;
        let mut attachment =
            Preservation::<{ Header::Preservation.number()[0] }>::new(Persistence::Stored).draw();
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
        assert_eq!(store.iter().map(written).collect::<Vec<_>>(), empty);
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
        assert_eq!(handler.desk.language, english);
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
        assert_eq!(handler.desk.language, Language::Ja);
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
        let name = Preservation::<{ Header::Preservation.number()[0] }>::to_dom()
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
        assert!(
            states(
                &commands,
                &Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
                Attribute::Disabled
            )
            .is_empty()
        );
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
            handler.desk.now_in_ms = now_in_ms;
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
            handler.desk.now_in_ms = now_in_ms;
            let request = start(handler);
            let bytes = SHEET.as_bytes().to_vec();
            handler.process_file(request, FileEvent::Part { size: bytes.len() as u32, bytes }).1
        };
        let mut handler = ready();
        read(&mut handler, 946684800000);
        handler.desk.save(false);
        assert!(handler.desk.saved());
        let commands = read(&mut handler, 946771200000);
        for field in [Profile::Created, Profile::Modified] {
            let id = field.dom::<{ MainSection::Sheet.number()[0] }>()[1].clone();
            assert!(commands.contains(&Command::SetText { id, value: String::from("2000-01-01") }));
        }
        assert!(handler.desk.saved());
        assert!(handler.desk.store.as_ref().unwrap().pending().is_empty());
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
            states(
                &commands,
                &Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
                Attribute::Disabled
            )
            .last()
            .copied(),
            Some(false)
        );
        assert!(options(&commands).is_empty());
        assert_eq!(handler.desk.store.as_ref().unwrap().pending().len(), 1);
        let written: Vec<_> = commands
            .iter()
            .filter_map(|command| match command {
                Command::SetValue { id, value } => Some((id.clone(), value.clone())),
                _ => None,
            })
            .collect();
        let name_input = Profile::Name.dom::<{ MainSection::Sheet.number()[0] }>()[1].clone();
        assert!(written.contains(&(name_input, String::from("鏖"))));

        let (events, commands) = process_element(
            &mut handler,
            EventType::Change,
            Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
            "",
        );
        assert!(events.is_empty());
        assert_eq!(
            states(
                &commands,
                &Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
                Attribute::Disabled
            )
            .last()
            .copied(),
            Some(true)
        );
        assert_eq!(
            states(
                &commands,
                &Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
                Attribute::Checked
            ),
            [false]
        );
        assert_eq!(
            options(&commands),
            [(1, String::from("鏖")), (2, String::new()), (3, String::new()), (4, String::new())]
        );
        let store = handler.desk.store.as_ref().unwrap();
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
        process_element(
            &mut handler,
            EventType::Change,
            Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
            "",
        );
        handler.investigator = Record::new(Investigator::ZERO);
        let (events, _) = handler.initial_draw();
        assert!(matches!(events.as_slice(), [Event::StoreAttached(_)]));
        let (_, commands) = settle(&mut handler, event::Handler::process_attached);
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

    #[test]
    fn an_unreadable_file_is_reported_and_a_read_started_earlier_is_ignored() {
        let mut handler = ready();
        let earlier = start(&mut handler);
        let request = start(&mut handler);
        assert!(handler.process_file(earlier, FileEvent::Unreadable).1.is_empty());
        let commands = handler.process_file(request, FileEvent::Unreadable).1;
        assert!(commands.iter().any(|command| matches!(command,
            Command::SetText { value, .. } if value == "データを読み込めませんでした")));
        assert_eq!(handler.desk.store.as_ref().unwrap().pending().len(), 0);
        assert!(handler.process_file(request, FileEvent::Unreadable).1.is_empty());
    }

    #[test]
    fn closing_the_handler_releases_the_store() {
        let mut handler = ready();
        assert!(handler.desk.save(false).0.is_empty());
        assert!(handler.close().is_empty());
        let (events, commands) = handler.desk.save(false);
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
        process_element(
            &mut handler,
            EventType::Change,
            Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
            "",
        );
        let disk = block_on(MemoryStore::open(STORE_IDENTIFIER, true)).unwrap();

        handler.close();
        handler.process_lost();
        let (events, commands) = handler.process_opened(Ok(disk));
        assert!(matches!(events.as_slice(), [Event::StoreAttached(_)]) && commands.is_empty());
        let (_, commands) = settle(&mut handler, event::Handler::process_attached);
        assert_eq!(options(&commands)[0], (1, String::from("鏖")));
    }

    #[test]
    fn a_lost_store_is_replaced_and_the_pending_change_survives() {
        let mut handler = ready();
        handler.desk.store.as_mut().unwrap().set(1, b"kept".to_vec());
        let disk = block_on(MemoryStore::open(STORE_IDENTIFIER, true)).unwrap();

        handler.close();
        let (events, _) = handler.desk.save(false);
        assert!(matches!(events.as_slice(), [Event::StoreLost(_)]));
        handler.process_lost();
        handler.process_opened(Ok(disk.clone()));
        assert_eq!(handler.desk.store.as_ref().unwrap().get(1), Some(&b"kept"[..]));
        let (events, commands) = handler.desk.save(false);
        assert!(events.is_empty());
        assert_eq!(
            states(
                &commands,
                &Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
                Attribute::Disabled
            )
            .last()
            .copied(),
            Some(true)
        );
        assert_eq!(MemoryStore::new(disk).unwrap().get(1), Some(&b"kept"[..]));
    }

    fn walk(seed: u64) {
        let preservation = Preservation::<{ Header::Preservation.number()[0] }>::to_dom();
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
            let attached = handler.desk.store.is_some();
            assert_eq!(disabled[0], !attached || handler.desk.saved(), "{context}");
            assert_eq!(disabled[1], !attached, "{context}");
            if handler.desk.saved() {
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
                dom.push((
                    authentication.to_dom::<{ Dialog::Authentication.number()[0] }>(),
                    Attribute::Hidden,
                    true,
                ));
                dom.push((
                    authentication.to_input::<{ Dialog::Authentication.number()[0] }>(),
                    Attribute::Disabled,
                    true,
                ));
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
                    matches!(handler.desk.dialog, Some(object::Dialog::Authentication)),
                    open,
                    "{seed} {step}"
                );
                assert_eq!(handler.desk.is_unlocked(), unlocked, "{seed} {step}");
                assert_eq!(checked, unlocked, "{seed} {step}");
                if !open {
                    continue;
                }
                for &authentication in Authentication::list() {
                    let label = authentication.to_dom::<{ Dialog::Authentication.number()[0] }>();
                    let input = authentication.to_input::<{ Dialog::Authentication.number()[0] }>();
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
