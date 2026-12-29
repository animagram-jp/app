use alloc::{format, string::String, vec, vec::Vec};
use core::{
    option::Option::{None, Some},
    primitive::{f64, i32, u8, u32, u64},
    slice::from_mut,
};

use crate::{
    ColorScheme, Error, Language, VERSION,
    bit::Zero,
    coc7th::{
        Entry,
        import::{self, ImportError},
        investigator::Investigator,
        page::{Dialog, Header, INVESTIGATOR_OPTIONS, MainSection, Page},
    },
    event::{
        self, Event, FileEvent, Handler as _, Keyring, Opened, file,
        store::{self, Persistence},
    },
    file_store::{self, FileStore, Mount},
    host::{Attribute, Command, ElementEvent, EventType},
    object::{self, Form, Identifier, List, Preservation, Record, Toast, ToastPart},
};

pub(super) const CHARACTER_STORE_IDENTIFIER: file_store::Identifier =
    file_store::Identifier { name: "investigators", version: VERSION };
const INVESTIGATOR_LIST: List =
    List::new(|n| Page::InvestigatorOption(n).to_dom(), INVESTIGATOR_OPTIONS);

pub struct Handler<S: FileStore> {
    color_scheme:     ColorScheme,
    dialog: Option<
        object::Dialog<
            Entry,
            { Dialog::Authentication.number()[0] },
            { Dialog::Submit.number()[0] },
            { Dialog::Cancel.number()[0] },
        >,
    >,
    keyring:          Keyring,
    language:         Language,
    read:             file::Read,
    toast:            Toast,
    investigator:     Record<Investigator>,
    pub now_in_ms:    u64,
    investigators:    Option<S>,
    preservation:     Preservation<{ Header::Preservation.number()[0] }>,
    lost:             Vec<(u32, Option<Vec<u8>>)>,
    startup:          Vec<Error>,
    store_identifier: file_store::Identifier,
}

impl<S: FileStore> Handler<S> {
    pub fn save(&mut self) -> (Vec<Event>, Vec<Command>) {
        let Some(investigators) = self.investigators.as_mut() else {
            let mut commands =
                self.toast.show(String::from(Notice::Unsaved.display(self.language)));
            commands.extend(self.attachment_commands());
            return (vec![], commands);
        };
        match investigators.save() {
            Ok(()) => {
                let mut commands = self.preservation.mark(Persistence::Stored);
                commands.extend(self.option_commands());
                (vec![], commands)
            }
            Err(error) => {
                let (events, mut commands) = store::failed(self.store_identifier, error);
                commands.extend(self.preservation.mark(Persistence::Unsaved));
                (events, commands)
            }
        }
    }

    fn saved_investigators(&self) -> Vec<Record<Investigator>> {
        self.investigators.as_ref().and_then(|store| store::list(store).ok()).unwrap_or_default()
    }

    fn attachment_commands(&self) -> Vec<Command> {
        let mut commands = self.preservation.draw();
        if self.investigators.is_some() {
            commands.push(Command::RemoveAttribute {
                id:        Page::Import.to_dom(),
                attribute: Attribute::Disabled,
            });
        } else {
            let preservation = Preservation::<{ Header::Preservation.number()[0] }>::to_dom();
            commands.extend([preservation, Page::Import.to_dom()].map(|id| {
                Command::SetAttribute { id, attribute: Attribute::Disabled, value: String::new() }
            }));
        }
        commands
    }

    fn option_commands(&self) -> Vec<Command> {
        let saved = self.saved_investigators();
        let mut commands: Vec<Command> = (1..=INVESTIGATOR_OPTIONS)
            .map(|n| {
                Investigator::draw_option::<{ Header::Investigator.number()[1] }>(
                    n,
                    saved.get(n as usize - 1),
                )
            })
            .collect();
        commands.extend(INVESTIGATOR_LIST.show(saved.len() as u16));
        commands
    }

    fn choose(&mut self, n: u16) -> Vec<Command> {
        let Some(record) = self.saved_investigators().into_iter().nth(n as usize - 1) else {
            return vec![];
        };
        self.investigator = record;
        Investigator::draw::<{ Header::Investigator.number()[0] }, { MainSection::Sheet.number()[0] }>(
            &self.investigator,
            self.language,
        )
    }

    fn unlock_commands(&mut self) -> Vec<Command> {
        let dialog = object::Dialog::Authentication;
        let commands = dialog.show(self.language);
        self.dialog = Some(dialog);
        commands
    }
}

impl<S: Mount> Handler<S> {
    fn import(&mut self, body: &[u8]) -> Vec<Command> {
        let imported = match import::import(body, self.now_in_ms) {
            Ok(imported) => imported,
            Err(error) => {
                let notice = match error {
                    ImportError::Json(_) | ImportError::Root => Notice::Unreadable,
                };
                return self.toast.show(String::from(notice.display(self.language)));
            }
        };
        self.investigator = imported.investigator;
        let changed = match self.investigators.as_mut() {
            Some(store) => Self::set(store, from_mut(&mut self.investigator)),
            None => true,
        };
        let mut commands = Investigator::draw::<
            { Header::Investigator.number()[0] },
            { MainSection::Sheet.number()[0] },
        >(&self.investigator, self.language);
        if changed {
            commands.extend(self.preservation.mark(Persistence::Unsaved));
        }
        if self.investigators.is_none() {
            commands.extend(self.attachment_commands());
        }
        if !imported.skipped.is_empty() {
            let message = format!(
                "{}: {}",
                Notice::Skipped.display(self.language),
                imported.skipped.join(", ")
            );
            commands.extend(self.toast.show(message));
        }
        commands
    }

    fn toggle_lock(&mut self) -> Vec<Command> {
        if self.keyring.is_unlocked() {
            let mut commands = self.lock();
            commands.push(self.draw_lock());
            commands
        } else {
            let mut commands = vec![self.draw_lock()];
            commands.extend(self.unlock_commands());
            commands
        }
    }

    fn draw_lock(&self) -> Command {
        let id = Page::Unlock.to_dom();
        if self.keyring.is_unlocked() {
            Command::SetAttribute { id, attribute: Attribute::Checked, value: String::new() }
        } else {
            Command::RemoveAttribute { id, attribute: Attribute::Checked }
        }
    }

    fn submit(&mut self, value: &str) -> Vec<Command> {
        if !matches!(self.dialog, Some(object::Dialog::Authentication)) {
            return vec![];
        }
        let unlocked = match self.unlock(&Form::from(value)) {
            Ok(unlocked) => unlocked,
            Err(error) => return vec![Command::Error { error }],
        };
        let mut commands = self.dialog.take().map(|dialog| dialog.hide()).unwrap_or_default();
        commands.push(self.draw_lock());
        commands.extend(unlocked);
        commands
    }
}

impl<S: Mount> event::Handler for Handler<S> {
    type Store = S;

    async fn ready(
        _viewport_width_in_px: f64,
        _viewport_height_in_px: f64,
        _rem_in_px: f64,
        now_in_ms: u64,
        _timezone_offset_minutes: i32,
        color_scheme: ColorScheme,
        _query: String,
    ) -> Self {
        let mut handler = Self {
            color_scheme,
            dialog: None,
            keyring: Keyring::LOCKED,
            language: Language::Ja,
            read: file::Read::NONE,
            toast: Toast::ZERO,
            investigator: Record::new(Investigator::ZERO),
            now_in_ms,
            investigators: None,
            preservation: Preservation::new(Persistence::Stored),
            lost: Vec::new(),
            startup: Vec::new(),
            store_identifier: CHARACTER_STORE_IDENTIFIER,
        };
        let opened = match Self::find(CHARACTER_STORE_IDENTIFIER).await {
            Ok(identifier) => {
                handler.store_identifier = identifier;
                store::open::<S>(identifier).await
            }
            Err(error) => Err(error),
        };
        match opened {
            Ok(store) => handler.investigators = Some(store),
            Err(error) => handler.startup.push(Error::FileStore(error)),
        }
        handler
    }

    fn close(&self) -> Vec<Command> {
        if let Some(store) = &self.investigators {
            store.close();
        }
        vec![]
    }
    fn process_element(&mut self, event: &ElementEvent) -> (Vec<Event>, Vec<Command>) {
        let page = Page::from_dom(&event.id);
        match (event.event_type, page) {
            (EventType::Change, _)
                if event.id == Preservation::<{ Header::Preservation.number()[0] }>::to_dom() =>
            {
                self.save()
            }
            (EventType::Click, Some(Page::LanguageOption(l))) => {
                self.language = l;
                let mut commands = vec![object::Language::<
                    { Header::Language.number()[0] },
                    { Header::Language.number()[1] },
                >::draw(l)];
                commands.extend(Page::draw_label(l));
                commands.extend(Investigator::draw_label::<{ MainSection::Sheet.number()[0] }>(l));
                commands.extend(Investigator::draw::<
                    { Header::Investigator.number()[0] },
                    { MainSection::Sheet.number()[0] },
                >(&self.investigator, self.language));
                (vec![], commands)
            }
            (EventType::Click, Some(Page::InvestigatorOption(n))) => (vec![], self.choose(n)),
            (EventType::Change, Some(Page::Import)) => {
                (vec![], vec![self.read.start(Page::Import.to_dom())])
            }
            (EventType::Click, Some(Page::Toast(ToastPart::Slot(n)))) => {
                (vec![], vec![Toast::hide(n)])
            }
            (EventType::Change, Some(Page::Unlock)) => (vec![], self.toggle_lock()),
            (EventType::Change, Some(Page::AppearanceOption(c))) => {
                self.color_scheme = c;
                (
                    vec![],
                    object::Appearance::<
                        { Header::Appearance.number()[0] },
                        { Header::Appearance.number()[1] },
                    >::draw(c),
                )
            }
            (EventType::Close, Some(Page::Dialog)) => {
                (vec![], self.dialog.take().map(|dialog| dialog.reset()).unwrap_or_default())
            }
            (EventType::Submit, Some(Page::Form)) => (vec![], self.submit(&event.value)),
            _ => (vec![], vec![]),
        }
    }

    fn process_file(&mut self, request: u32, event: FileEvent) -> (Vec<Event>, Vec<Command>) {
        match self.read.process(Page::Import.to_dom(), request, event) {
            file::Progress::Pending(commands) => (vec![], commands),
            file::Progress::Complete(bytes) => (vec![], self.import(&bytes)),
            file::Progress::Unreadable => {
                (vec![], self.toast.show(String::from(Notice::Unreadable.display(self.language))))
            }
        }
    }

    fn process_lost(&mut self) -> (Vec<Event>, Vec<Command>) {
        self.lost = store::lost(&mut self.investigators);
        (vec![], self.attachment_commands())
    }
    fn process_opened(&mut self, opened: Opened<S>) -> (Vec<Event>, Vec<Command>) {
        store::opened(self.store_identifier, &mut self.investigators, &mut self.lost, opened)
    }

    fn process_attached(&mut self) -> (Vec<Event>, Vec<Command>) {
        if !self.preservation.saved()
            && self.investigator.head.get::<Identifier>() != Identifier::ZERO
            && let Some(store) = self.investigators.as_mut()
        {
            Self::set(store, from_mut(&mut self.investigator));
        }
        let mut commands = self.attachment_commands();
        commands.extend(self.option_commands());
        (vec![], commands)
    }

    fn initial_draw(&mut self) -> (Vec<Event>, Vec<Command>) {
        let (events, mut commands) = store::startup(self.store_identifier, &self.startup);
        commands.extend(self.startup.drain(..).map(|error| Command::Error { error }));
        commands.push(
            object::Language::<
                { Header::Language.number()[0] },
                { Header::Language.number()[1] },
            >::draw(self.language),
        );
        commands.extend(object::Language::<
            { Header::Language.number()[0] },
            { Header::Language.number()[1] },
        >::draw_options());
        commands.extend(Page::draw_label(self.language));
        commands
            .extend(Investigator::draw_label::<{ MainSection::Sheet.number()[0] }>(self.language));
        commands.extend(object::Appearance::<
            { Header::Appearance.number()[0] },
            { Header::Appearance.number()[1] },
        >::draw(self.color_scheme));
        commands.push(self.draw_lock());
        commands.push(Command::RemoveAttribute {
            id:        Page::Body.to_dom(),
            attribute: Attribute::Hidden,
        });
        (events, commands)
    }

    fn keyring(&mut self) -> &mut Keyring {
        &mut self.keyring
    }
}

#[derive(Clone, Copy)]
enum Notice {
    Unreadable,
    Skipped,
    Unsaved,
}

impl Notice {
    fn display(self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Unreadable, Language::En(_)) => "The data could not be read",
            (Self::Unreadable, Language::Ja) => "データを読み込めませんでした",
            (Self::Skipped, Language::En(_)) => "Skipped",
            (Self::Skipped, Language::Ja) => "取り込めなかった項目",
            (Self::Unsaved, Language::En(_)) => "The data could not be saved",
            (Self::Unsaved, Language::Ja) => "データを保存できませんでした",
        }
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
        En, Input, Output, Rng, Version,
        bit::Zero,
        block_on,
        coc7th::investigator::{Profile, Section},
        credential,
        event::{
            CREATE_CREDENTIAL_REQUEST, GET_CREDENTIAL_REQUEST, LOGIN_REQUEST, LOGOUT_REQUEST,
            REGISTER_REQUEST, Response, WRAPPER_REQUEST,
        },
        file_store::{FileStoreError, MemoryStore, Mount},
        host::{Flags, FnName, KeyName, Method, dom, states},
        object::{Authentication, Created, Identifier, Modified},
        time::{Zone, from_unix_timestamp_in_ms},
        vault,
    };

    fn hidden_change(command: &Command) -> (bool, dom::Id) {
        match command {
            Command::SetAttribute { id, attribute: Attribute::Hidden, .. } => (true, id.clone()),
            Command::RemoveAttribute { id, attribute: Attribute::Hidden } => (false, id.clone()),
            _ => panic!("unexpected command"),
        }
    }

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
        let [patch, minor, major] = CHARACTER_STORE_IDENTIFIER.version.0;
        let version = Version([patch.wrapping_add(1), minor, major]);
        let found = file_store::Identifier { version, ..CHARACTER_STORE_IDENTIFIER };
        let apart = file_store::Identifier {
            version: Version([patch, minor.wrapping_add(1), major]),
            ..found
        };
        for identifier in [found, apart] {
            block_on(MemoryStore::open(identifier, true)).unwrap();
        }
        let mut handler = block_on(Handler::<MemoryStore>::ready(
            0.0,
            0.0,
            16.0,
            0,
            0,
            ColorScheme::Light,
            String::new(),
        ));
        let (_, commands) = handler.initial_draw();
        assert_eq!(commands[0], store::occupancy(found));
    }

    #[test]
    fn the_initial_draw_tags_the_language_and_reveals_the_body() {
        let mut handler = block_on(Handler::<MemoryStore>::ready(
            0.0,
            0.0,
            16.0,
            0,
            0,
            ColorScheme::Light,
            String::new(),
        ));
        let (events, commands) = handler.initial_draw();
        assert!(
            matches!(events.as_slice(), [Event::StoreAttached(identifier)] if identifier.name == CHARACTER_STORE_IDENTIFIER.name)
        );
        let (occupancy, commands) = commands.split_first().unwrap();
        assert_eq!(*occupancy, store::occupancy(CHARACTER_STORE_IDENTIFIER));
        let (texts, tail) = commands.split_at(commands.len() - 2);
        let (lock, reveal) = tail.split_at(1);
        let expected: Vec<_> = tagged(Page::Html, Language::Ja)
            .into_iter()
            .chain(Language::list().iter().flat_map(|&l| labelled(Page::LanguageOption(l), l)))
            .collect();
        assert_eq!(texts[..expected.len()].iter().map(written).collect::<Vec<_>>(), expected);
        let mut drawn = Page::draw_label(Language::Ja);
        drawn.extend(Investigator::draw_label::<{ MainSection::Sheet.number()[0] }>(Language::Ja));
        let (labels, appearance) = texts[expected.len()..].split_at(drawn.len());
        assert_eq!(labels, drawn);
        assert!(labels.iter().any(|command| matches!(
            command,
            Command::SetText { value, .. } if value == Section::Skill.display(Language::Ja)
        )));
        let store = handler.process_attached().1;
        let mut attachment =
            Preservation::<{ Header::Preservation.number()[0] }>::new(Persistence::Stored).draw();
        attachment.push(Command::RemoveAttribute {
            id:        Page::Import.to_dom(),
            attribute: Attribute::Disabled,
        });
        let (attached, store) = store.split_at(attachment.len());
        assert_eq!(attached, attachment);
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
        let empty: Vec<_> = (1..=INVESTIGATOR_OPTIONS)
            .map(|n| (Page::InvestigatorOption(n).to_dom(), None, String::new()))
            .chain((1..=INVESTIGATOR_OPTIONS).map(|n| {
                (Page::InvestigatorOption(n).to_dom(), Some(Attribute::Hidden), String::new())
            }))
            .collect();
        assert_eq!(store.iter().map(written).collect::<Vec<_>>(), empty);
        assert_eq!(
            lock,
            [Command::RemoveAttribute {
                id:        Page::Unlock.to_dom(),
                attribute: Attribute::Checked,
            }]
        );
        assert_eq!(
            reveal.iter().map(hidden_change).collect::<Vec<_>>(),
            [(false, Page::Body.to_dom())]
        );
    }

    #[test]
    fn choosing_a_language_tags_the_document() {
        let mut handler = block_on(Handler::<MemoryStore>::ready(
            0.0,
            0.0,
            16.0,
            0,
            0,
            ColorScheme::Light,
            String::new(),
        ));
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
        assert_eq!(handler.language, english);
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
        assert_eq!(handler.language, Language::Ja);
    }

    #[test]
    fn other_targets_and_events_change_nothing() {
        let mut handler = block_on(Handler::<MemoryStore>::ready(
            0.0,
            0.0,
            16.0,
            0,
            0,
            ColorScheme::Light,
            String::new(),
        ));
        assert!(
            process_element(&mut handler, EventType::Click, Page::Sheet.to_dom(), "").1.is_empty()
        );
        assert!(
            process_element(&mut handler, EventType::Click, Page::Dice.to_dom(), "").1.is_empty()
        );
    }
    const SAMPLE: &str = r#"{ "Profile": { "Name": "鏖" }, "Wealth": {} }"#;

    fn start(handler: &mut Handler<MemoryStore>) -> u32 {
        match handler.read.start(Page::Import.to_dom()) {
            Command::ReadFile { request, offset: 0, .. } => request,
            command => panic!("{command:?}"),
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
        block_on(Handler::<MemoryStore>::ready(
            0.0,
            0.0,
            16.0,
            0,
            0,
            ColorScheme::Light,
            String::new(),
        ))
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
            handler.now_in_ms = now_in_ms;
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
        let saved = handler.saved_investigators();
        assert_eq!(saved.iter().map(|record| record.name.as_str()).collect::<Vec<_>>(), ["b"]);
        assert_eq!(
            (saved[0].head.get::<Created>().0, saved[0].head.get::<Modified>().0),
            (at(946684800000), at(946771200000))
        );
        assert_eq!(handler.investigator, saved[0]);
        read(&mut handler, 946771200000, SAMPLE);
        assert_eq!(handler.saved_investigators().len(), 2);
    }

    #[test]
    fn a_sheet_already_held_is_shown_as_stored_and_writes_nothing() {
        const SHEET: &str =
            r#"{ "identifier": "01a225ea48597af5aa3b601e309f1071", "Profile": { "Name": "a" } }"#;
        let read = |handler: &mut Handler<MemoryStore>, now_in_ms: u64| {
            handler.now_in_ms = now_in_ms;
            let request = start(handler);
            let bytes = SHEET.as_bytes().to_vec();
            handler.process_file(request, FileEvent::Part { size: bytes.len() as u32, bytes }).1
        };
        let mut handler = ready();
        read(&mut handler, 946684800000);
        handler.save();
        assert!(handler.preservation.saved());
        let commands = read(&mut handler, 946771200000);
        for field in [Profile::Created, Profile::Modified] {
            let id = field.dom::<{ MainSection::Sheet.number()[0] }>()[1].clone();
            assert!(commands.contains(&Command::SetText { id, value: String::from("2000-01-01") }));
        }
        assert!(handler.preservation.saved());
        assert!(handler.investigators.as_ref().unwrap().pending().is_empty());
        assert_eq!(handler.saved_investigators(), [handler.investigator.clone()]);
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
        assert_eq!(handler.investigators.as_ref().unwrap().pending().len(), 1);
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
        let store = handler.investigators.as_ref().unwrap();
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
        let (_, commands) = handler.process_attached();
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
        assert_eq!(handler.investigators.as_ref().unwrap().pending().len(), 0);
        assert!(handler.process_file(request, FileEvent::Unreadable).1.is_empty());
    }

    #[test]
    fn closing_the_handler_releases_the_store() {
        let mut handler = block_on(Handler::<MemoryStore>::ready(
            0.0,
            0.0,
            16.0,
            0,
            0,
            ColorScheme::Light,
            String::new(),
        ));
        assert!(handler.save().0.is_empty());
        assert!(handler.close().is_empty());
        let (events, commands) = handler.save();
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
        let disk = block_on(MemoryStore::open(CHARACTER_STORE_IDENTIFIER, true)).unwrap();

        handler.close();
        handler.process_lost();
        let (events, commands) = handler.process_opened(Ok(disk));
        assert!(matches!(events.as_slice(), [Event::StoreAttached(_)]) && commands.is_empty());
        assert_eq!(options(&handler.process_attached().1)[0], (1, String::from("鏖")));
    }

    #[test]
    fn a_lost_store_is_replaced_and_the_pending_change_survives() {
        let mut handler = block_on(Handler::<MemoryStore>::ready(
            0.0,
            0.0,
            16.0,
            0,
            0,
            ColorScheme::Light,
            String::new(),
        ));
        handler.investigators.as_mut().unwrap().set(1, b"kept".to_vec());
        let disk = block_on(MemoryStore::open(CHARACTER_STORE_IDENTIFIER, true)).unwrap();

        handler.close();
        let (events, _) = handler.save();
        assert!(matches!(events.as_slice(), [Event::StoreLost(_)]));
        handler.process_lost();
        handler.process_opened(Ok(disk.clone()));
        assert_eq!(handler.investigators.as_ref().unwrap().get(1), Some(&b"kept"[..]));
        let (events, commands) = handler.save();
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
        let disk = block_on(MemoryStore::open(CHARACTER_STORE_IDENTIFIER, true)).unwrap();
        let mut disabled = [true, true];
        let mut imported: Vec<Identifier> = Vec::new();
        let mut read_while_lost = false;
        let mut commands = handler.initial_draw().1;
        commands.extend(handler.process_attached().1);
        for step in 0..80 {
            let context = format!("seed {seed} step {step}");
            for (disabled, id) in disabled.iter_mut().zip([&preservation, &Page::Import.to_dom()]) {
                if let Some(&state) = states(&commands, id, Attribute::Disabled).last() {
                    *disabled = state;
                }
            }
            let attached = handler.investigators.is_some();
            assert_eq!(disabled[0], !attached || handler.preservation.saved(), "{context}");
            assert_eq!(disabled[1], !attached, "{context}");
            if handler.preservation.saved() {
                let committed =
                    store::list::<Investigator>(&MemoryStore::new(disk.clone()).unwrap());
                let committed: Vec<Identifier> =
                    committed.unwrap().iter().map(|record| record.head.get()).collect();
                assert!(imported.iter().all(|i| committed.contains(i)), "{context}");
            }
            commands = match rng.below(5) {
                0 if attached || !read_while_lost => {
                    read_while_lost = !attached;
                    let text = format!(r#"{{ "Profile": {{ "Name": "{seed}-{step}" }} }}"#);
                    let commands = read(&mut handler, &text).1;
                    imported.push(handler.investigator.head.get());
                    commands
                }
                1 => process_element(&mut handler, EventType::Change, preservation.clone(), "").1,
                2 if attached => handler.process_lost().1,
                3 if !attached => {
                    read_while_lost = false;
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

    fn process_element(
        handler: &mut Handler<MemoryStore>,
        event_type: EventType,
        id: dom::Id,
        value: &str,
    ) -> (Vec<Event>, Vec<Command>) {
        let event = ElementEvent { value: String::from(value), ..element_event(event_type, id) };
        handler.process_element(&event)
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
        let responses =
            [(200, accepted.clone(), true), (200, vec![1, 2, 3], false), (401, vec![], false)];
        for seed in 0..8 {
            let mut rng = Rng::new(seed);
            let mut handler = block_on(Handler::<MemoryStore>::ready(
                0.0,
                0.0,
                16.0,
                0,
                0,
                ColorScheme::Light,
                String::new(),
            ));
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
                                    commands.as_slice(),
                                    [Command::CreateCredential {
                                        request: CREATE_CREDENTIAL_REQUEST,
                                        ..
                                    }]
                                ));
                                session = true;
                            }
                            (true, 200) => {
                                assert!(matches!(commands.as_slice(), [Command::Error { .. }]))
                            }
                            (true, _) => assert!(commands.is_empty()),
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
                    matches!(handler.dialog, Some(object::Dialog::Authentication)),
                    open,
                    "{seed} {step}"
                );
                assert_eq!(handler.keyring.is_unlocked(), unlocked, "{seed} {step}");
                assert_eq!(checked, unlocked, "{seed} {step}");
                assert_eq!(
                    handler.keyring.session().map(|s| (s.user, s.device, s.peer, *s.root())),
                    session.then_some((Identifier([3; 16]), 1, 9, root)),
                    "{seed} {step}"
                );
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

    #[test]
    fn a_password_activates_and_a_passkey_wraps_its_root_for_a_later_login() {
        let identity = vec![5u8; 16];
        let output = [6u8; credential::KEY_LENGTH];
        let stretch = credential::extract(&output);
        let authentication_key = credential::authentication_key(&stretch);
        let wrap_key = credential::wrap_key(&stretch);
        let credential_body = |output: &[u8]| {
            let mut body = Vec::new();
            identity.as_slice().encode(&mut body);
            output.encode(&mut body);
            body
        };
        let respond =
            |handler: &mut Handler<MemoryStore>, request: u32, status: u16, body: Vec<u8>| {
                handler.process_session(&Response { request, status, body }).1
            };
        let submit = |handler: &mut Handler<MemoryStore>, query: &str| {
            process_element(handler, EventType::Change, Page::Unlock.to_dom(), "on");
            process_element(handler, EventType::Submit, Page::Form.to_dom(), query).1
        };
        let session_body = |wrap_key: &credential::Key, root: &vault::Root| {
            let mut body = Vec::new();
            Identifier([3; 16]).encode(&mut body);
            1u16.encode(&mut body);
            9u64.encode(&mut body);
            vault::wrap_root(wrap_key, root).unwrap().encode(&mut body);
            body
        };
        let new_handler = || {
            block_on(Handler::<MemoryStore>::ready(
                0.0,
                0.0,
                16.0,
                0,
                0,
                ColorScheme::Light,
                String::new(),
            ))
        };

        let mut handler = new_handler();
        let commands = submit(&mut handler, "create=on&email=a%40example.jp");
        assert!(
            commands.iter().all(|command| !matches!(command, Command::CreateCredential { .. })),
            "{commands:?}"
        );
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::Error { error: Error::Credential(credential::CredentialError::Password) }
        )));
        assert!(!handler.keyring.is_unlocked());

        let password = credential::stretch("a@example.jp", "passphrase").unwrap();
        for status in [201, 409] {
            let mut handler = new_handler();
            let commands =
                submit(&mut handler, "create=on&email=a%40example.jp&password=passphrase");
            let Some(Command::Fetch { request: REGISTER_REQUEST, body, .. }) = commands.last()
            else {
                panic!("{commands:?}");
            };
            let mut rest = body.as_slice();
            assert_eq!(u8::decode(&mut rest), Some(credential::PROTOCOL));
            assert_eq!(<&str>::decode(&mut rest), Some("a@example.jp"));
            assert_eq!(
                <credential::Key>::decode(&mut rest),
                Some(credential::authentication_key(&password))
            );
            assert!(
                vault::unwrap_root(
                    &credential::wrap_key(&password),
                    <&[u8]>::decode(&mut rest).unwrap()
                )
                .is_ok()
            );
            assert!(rest.is_empty());
            assert!(matches!(
                respond(&mut handler, REGISTER_REQUEST, status, Vec::new()).as_slice(),
                [Command::Fetch { request: LOGIN_REQUEST, .. }]
            ));
        }
        let mut handler = new_handler();
        submit(&mut handler, "create=on&email=a%40example.jp&password=passphrase");
        assert!(respond(&mut handler, REGISTER_REQUEST, 403, Vec::new()).is_empty());

        let mut login = Vec::new();
        credential::PASSKEY_PROTOCOL.encode(&mut login);
        identity.as_slice().encode(&mut login);
        authentication_key.encode(&mut login);
        let root = vault::Root {
            generation: vault::FIRST_GENERATION,
            key:        [8u8; credential::KEY_LENGTH],
        };
        let mut handler = new_handler();
        let commands = submit(&mut handler, "email=");
        assert_eq!(
            commands.last(),
            Some(&Command::GetCredential {
                request: GET_CREDENTIAL_REQUEST,
                allow:   Vec::new(),
                salt:    credential::PRF_SALT.to_vec(),
            })
        );
        assert!(handler.keyring.is_unlocked());
        assert_eq!(
            respond(&mut handler, GET_CREDENTIAL_REQUEST, 200, credential_body(&output)),
            [Command::Fetch {
                request: LOGIN_REQUEST,
                method:  Method::Put,
                path:    String::from("/api/v1/session"),
                body:    login,
            }]
        );
        assert!(
            respond(&mut handler, LOGIN_REQUEST, 200, session_body(&wrap_key, &root)).is_empty()
        );
        assert_eq!(handler.keyring.session().map(|s| *s.root()), Some(root));
        let mut handler = new_handler();
        submit(&mut handler, "email=");
        assert!(matches!(
            respond(&mut handler, GET_CREDENTIAL_REQUEST, 0, b"NotAllowedError".to_vec()).as_slice(),
            [Command::Error { error: Error::Credential(credential::CredentialError::Ceremony(name)) }]
                if name == "NotAllowedError"
        ));
        assert!(!handler.keyring.is_unlocked());
        submit(&mut handler, "email=");
        assert!(matches!(
            respond(&mut handler, GET_CREDENTIAL_REQUEST, 200, credential_body(&[])).as_slice(),
            [Command::Error { error: Error::Credential(credential::CredentialError::Output(0)) }]
        ));
        assert!(!handler.keyring.is_unlocked());

        let mut handler = new_handler();
        let commands = submit(&mut handler, "email=a%40example.jp&password=passphrase");
        assert!(matches!(commands.last(), Some(Command::Fetch { request: LOGIN_REQUEST, .. })));
        let root = vault::Root {
            generation: vault::FIRST_GENERATION,
            key:        [7u8; credential::KEY_LENGTH],
        };
        let commands = respond(
            &mut handler,
            LOGIN_REQUEST,
            200,
            session_body(&credential::wrap_key(&password), &root),
        );
        let [Command::CreateCredential { request: CREATE_CREDENTIAL_REQUEST, user, name, salt }] =
            commands.as_slice()
        else {
            panic!("{commands:?}");
        };
        assert_eq!((user.len(), name.as_str()), (16, "a@example.jp"));
        assert_eq!(salt, credential::PRF_SALT);
        assert_eq!(
            respond(&mut handler, CREATE_CREDENTIAL_REQUEST, 200, credential_body(&[])),
            [Command::GetCredential {
                request: GET_CREDENTIAL_REQUEST,
                allow:   vec![identity.clone()],
                salt:    credential::PRF_SALT.to_vec(),
            }]
        );
        let commands = respond(&mut handler, GET_CREDENTIAL_REQUEST, 200, credential_body(&output));
        let [Command::Fetch { request: WRAPPER_REQUEST, method: Method::Put, path, body }] =
            commands.as_slice()
        else {
            panic!("{commands:?}");
        };
        assert_eq!(path, "/api/v1/account/wrapper");
        let mut rest = body.as_slice();
        assert_eq!(u8::decode(&mut rest), Some(credential::PASSKEY_PROTOCOL));
        assert_eq!(<&[u8]>::decode(&mut rest), Some(identity.as_slice()));
        assert_eq!(<credential::Key>::decode(&mut rest), Some(authentication_key));
        assert_eq!(vault::unwrap_root(&wrap_key, <&[u8]>::decode(&mut rest).unwrap()), Ok(root));
        assert!(rest.is_empty());
        assert_eq!(handler.keyring.session().map(|s| *s.root()), Some(root));
    }
}
