use alloc::{collections::BTreeSet, format, string::String, vec::Vec};
use std::sync::LazyLock;

use super::*;
use crate::{
    coc7th::investigator::{InvestigatorItem, Profile},
    event::FileEvent,
    file_store::MemoryStore,
    handler::{
        Handler as _,
        simulation::{self, Device, Html, Stage, choices, content, edit, pair, synchronize},
    },
    host::dom::html_id,
    object::{
        Side,
        conflict::{self, Choice},
    },
};

struct Coc7th;

impl Coc7th {
    fn input(field: Profile) -> Id {
        field.dom::<{ MainSection::Sheet.number()[0] }>().remove(1)
    }

    fn read(device: &mut Device<Self>, bytes: Vec<u8>) {
        device.send(EventType::Change, Page::Import.to_dom(), "");
        let read = device.sent.iter().rposition(|c| matches!(c, Command::ReadFile { .. }));
        let Command::ReadFile { request, .. } = device.sent.remove(read.unwrap()) else {
            unreachable!()
        };
        let size = bytes.len() as u32;
        device.act(|handler| handler.process_file(request, FileEvent::Part { size, bytes }));
    }

    fn import(device: &mut Device<Self>, number: u8, profile: &str) {
        let identifier = Identifier([number; 16]);
        let sheet = format!(r#"{{ "identifier": "{identifier}", "Profile": {profile} }}"#);
        Self::read(device, sheet.into_bytes());
    }
}

impl Stage for Coc7th {
    type Body = Investigator;
    type Handler = Handler<MemoryStore>;
    type Page = Page;

    const COUNT: u8 = 3;
    const FIELDS: [&'static str; 2] = ["名前", "住所"];
    const FORM: bool = false;
    const NAME: &'static str = "coc7th";

    fn html() -> &'static Html {
        static HTML: LazyLock<Html> = LazyLock::new(|| Html::read(Coc7th::NAME));
        &HTML
    }

    fn file() -> Vec<u8> {
        Vec::from(r#"{ "Profile": { "Name": "a", "Residence": "b" } }"#)
    }

    fn start(now_in_ms: u64) -> Self::Handler {
        Handler::new(now_in_ms, ColorScheme::Light)
    }

    fn state(handler: &Self::Handler) -> &State<MemoryStore> {
        &handler.state
    }

    fn seed(store: &mut MemoryStore) {
        for number in 1..=Self::COUNT {
            let mut record = Record::new(Investigator {
                name: format!("name{number}"),
                residence: format!("residence{number}"),
                ..Investigator::ZERO
            });
            record.head.set(Identifier([number; 16]));
            let id = store.issue_id();
            store.encode(id, &record);
        }
        store.save().unwrap();
    }

    fn values(body: &Investigator) -> [String; 2] {
        [body.name.clone(), body.residence.clone()]
    }

    fn set(body: &mut Investigator, field: usize, value: &str) {
        *[&mut body.name, &mut body.residence][field] = String::from(value);
    }

    fn open(_: &mut Device<Self>, _: u32) {
        unreachable!()
    }

    fn write(device: &mut Device<Self>, id: u32, field: usize, value: &str) -> bool {
        let n = store::ids::<Investigator>(device.store()).position(|found| found == id).unwrap();
        device.click(Page::InvestigatorOption(n as u16 + 1).to_dom());
        let input = Self::input([Profile::Name, Profile::Residence][field]);
        device.send(EventType::Input, input.clone(), value);
        device.dom.values.insert(html_id(&input), String::from(value));
        device.send(EventType::Change, input.clone(), value);
        device.send(EventType::FocusOut, input, value);
        true
    }

    fn delete(_: &mut Device<Self>) {
        unreachable!()
    }

    fn shown(device: &Device<Self>) -> BTreeSet<String> {
        let residence = Self::input(Profile::Residence);
        let mut shown: BTreeSet<String> = (1..=INVESTIGATOR_OPTIONS)
            .map(|n| Page::InvestigatorOption(n).to_dom())
            .filter(|id| !device.dom.hidden(id))
            .map(|id| String::from(device.dom.text(&id)))
            .collect();
        shown.insert(format!(
            "{}|{}",
            device.dom.text(&Page::Investigator.to_dom()),
            device.dom.values.get(&html_id(&residence)).map_or("", String::as_str)
        ));
        shown
    }

    fn expected(device: &Device<Self>) -> BTreeSet<String> {
        let subjects = device.handler.state.subjects();
        let bodies = device.bodies();
        let chosen: Identifier = device.handler.investigator.head.get();
        let chosen = bodies.get(&chosen).map(|(_, record)| Self::values(record));
        bodies
            .values()
            .map(|(id, record)| {
                conflict::mark(&record.name, subjects.contains(id), device.handler.state.language)
            })
            .chain([chosen.unwrap_or_default().join("|")])
            .collect()
    }
}

simulation::tests!(Coc7th);

#[test]
fn a_conflict_longer_than_the_rows_goes_on_until_every_item_is_decided() {
    const KEYS: [&str; 6] =
        ["Pronunciation", "Occupation", "Title", "Birthplace", "Pronoun", "Residence"];
    let (mut peer, mut devices) = pair::<Coc7th>();
    for (index, device) in devices.iter_mut().enumerate() {
        simulation::advance(device, 1_000 * (index as u64 + 1));
        let value = ["near", "far"][index];
        let mut keys: Vec<String> =
            KEYS.iter().map(|key| format!(r#""{key}": "{key} {value}""#)).collect();
        keys.push(format!(r#""Name": "{value}", "Age": {}"#, 20 + index));
        let sheet = format!(
            r#"{{ "identifier": "{}", "Profile": {{ {} }}, "Backstory": {{ "Trait": "{value}" }},
                "Characteristics": {{ "STR": [{}, 0, 0] }}, "Skills": {{ "Law": [5, {index}, 0, 0, 1] }} }}"#,
            Identifier([1; 16]),
            keys.join(", "),
            50 + index,
        );
        Coc7th::read(device, sheet.into_bytes());
        device.save();
        peer.settle(device);
    }
    let device = &mut devices[0];
    synchronize(&mut peer, device);
    let conflict = device.conflicts().remove(0);
    let expected: Vec<InvestigatorItem> = conflict.items;
    assert!(expected.len() > usize::from(Choice::COUNT));
    device.click(Page::Conflict.to_dom());
    let mut decided = Vec::new();
    while device.dom.open {
        let rows: Vec<String> =
            choices(device).iter().map(|[name, ..]| String::from(*name)).collect();
        assert_eq!(device.dom.submission().split('&').count(), rows.len());
        for n in (1..).take(rows.len()) {
            device.dom.check(&html_id(&Choice::to_input(n, Side::Remote)));
        }
        decided.extend(rows);
        device.submit();
    }
    let expected: Vec<&str> =
        expected.iter().map(|item| item.display(device.handler.state.language)).collect();
    assert_eq!(decided, expected);
    let (_, record) = &device.bodies()[&Identifier([1; 16])];
    assert_eq!(record.body, conflict.alternative.unwrap().body);
    assert!(device.conflicts().is_empty());
}

#[test]
fn a_sheet_on_display_follows_the_other_device() {
    let (mut peer, [mut first, mut second]) = pair::<Coc7th>();
    first.click(Page::InvestigatorOption(1).to_dom());
    let shown = first.dom.text(&Page::Investigator.to_dom());
    assert_eq!(shown, content(&first, 1)[0]);
    edit(&mut second, 1, 0, "far");
    second.save();
    peer.settle(&mut second);
    synchronize(&mut peer, &mut first);
    assert_eq!(first.dom.text(&Page::Investigator.to_dom()), "far");
    assert_eq!(first.persistence(), (true, true));
}

#[test]
fn a_sheet_that_was_never_saved_leaves_the_display_when_it_is_discarded() {
    let (_, [mut device, _]) = pair::<Coc7th>();
    Coc7th::import(&mut device, 9, r#"{ "Name": "a", "Residence": "b" }"#);
    assert_eq!(device.dom.text(&Page::Investigator.to_dom()), "a");
    device.click(Page::Reload.to_dom());
    assert_eq!(device.dom.text(&Page::Investigator.to_dom()), "");
    assert_eq!(Coc7th::shown(&device), Coc7th::expected(&device));
    assert_eq!(device.bodies().len(), usize::from(Coc7th::COUNT));
}

#[test]
fn a_change_from_the_other_device_waits_until_the_field_being_typed_is_left() {
    for (typed, shown) in [("name1", "far"), ("near", "near")] {
        let (mut peer, [mut first, mut second]) = pair::<Coc7th>();
        first.click(Page::InvestigatorOption(1).to_dom());
        let name = Coc7th::input(Profile::Name);
        first.send(EventType::Input, name.clone(), "nea");
        simulation::advance(&mut second, 1_000);
        edit(&mut second, 1, 0, "far");
        simulation::advance(&mut first, 2_000);
        second.save();
        peer.settle(&mut second);
        synchronize(&mut peer, &mut first);
        assert_eq!(content(&first, 1)[0], "name1");
        assert_eq!(first.dom.text(&Page::Investigator.to_dom()), "name1");
        first.send(EventType::FocusOut, name, typed);
        first.save();
        peer.settle(&mut first);
        assert_eq!(first.dom.text(&Page::Investigator.to_dom()), shown);
        assert_eq!(first.conflicts().len(), usize::from(typed == shown));
    }
}

#[test]
fn a_sheet_begun_on_each_device_becomes_its_own_investigator() {
    let (mut peer, mut devices) = pair::<Coc7th>();
    let count = devices[0].bodies().len();
    let name = Coc7th::input(Profile::Name);
    for (device, value) in devices.iter_mut().zip(["a", "b"]) {
        edit(device, 1, 1, value);
        device.click(Page::InvestigatorOption(0).to_dom());
        device.send(EventType::Input, name.clone(), value);
        device.send(EventType::Change, name.clone(), value);
        device.save();
        peer.settle(device);
    }
    let [first, second] = &mut devices;
    synchronize(&mut peer, first);
    synchronize(&mut peer, second);
    for device in &devices {
        let names: BTreeSet<String> =
            device.bodies().values().map(|(_, record)| record.name.clone()).collect();
        assert_eq!(device.bodies().len(), count + 2);
        assert!(["a", "b"].iter().all(|&name| names.contains(name)));
    }
    assert_eq!(devices[0].dom.text(&Page::Investigator.to_dom()), "a");
    assert_eq!(devices[1].dom.text(&Page::Investigator.to_dom()), "b");
}
