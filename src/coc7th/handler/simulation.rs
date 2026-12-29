use alloc::{collections::BTreeSet, format, string::String, vec::Vec};
use std::sync::LazyLock;

use super::*;
use crate::{
    coc7th::investigator::{InvestigatorItem, Profile},
    desk::simulation::{
        self, Device, Html, LIST, Stage, choices, content, edit, pair, synchronize,
    },
    event::{FileEvent, Handler as _},
    file_store::MemoryStore,
    host::dom::html_id,
    object::{
        Side,
        dispute::{self, Choice},
    },
};

struct Coc7th;

impl Coc7th {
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

    fn desk(handler: &Self::Handler) -> &Desk<MemoryStore> {
        &handler.desk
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
        let record = device.store().decode::<Record<Investigator>>(id).unwrap();
        let mut body = record.body;
        Self::set(&mut body, field, value);
        let profile =
            format!(r#"{{ "Name": "{}", "Residence": "{}" }}"#, body.name, body.residence);
        let Identifier([number, ..]) = record.head.get();
        Self::import(device, number, &profile);
        true
    }

    fn delete(_: &mut Device<Self>) {
        unreachable!()
    }

    fn shown(device: &Device<Self>) -> BTreeSet<String> {
        let residence = Profile::Residence.dom::<{ MainSection::Sheet.number()[0] }>().remove(1);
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
        let subjects = device.handler.desk.subjects();
        let bodies = device.bodies();
        let chosen: Identifier = device.handler.investigator.head.get();
        let chosen = bodies.get(&chosen).map(|(_, record)| Self::values(record));
        bodies
            .values()
            .map(|(id, record)| {
                dispute::mark(&record.name, subjects.contains(id), device.handler.desk.language)
            })
            .chain([chosen.unwrap_or_default().join("|")])
            .collect()
    }
}

simulation::tests!(Coc7th);

#[test]
fn a_dispute_longer_than_the_rows_goes_on_until_every_item_is_decided() {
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
    let mut disputes = device.disputes();
    let dispute = disputes.remove(0);
    let expected: Vec<InvestigatorItem> =
        dispute.items.iter().chain(&dispute.rest).copied().collect();
    assert!(expected.len() > usize::from(Choice::COUNT));
    device.click(Page::Conflict.to_dom());
    let mut decided = Vec::new();
    while device.dom.open {
        let rows: Vec<String> =
            choices(device).iter().map(|[name, ..]| String::from(*name)).collect();
        assert_eq!(device.dom.submission().split('&').count(), rows.len());
        for n in (1..).take(rows.len()) {
            device.dom.check(&html_id(&Choice::to_input::<LIST>(n, Side::Remote)));
        }
        decided.extend(rows);
        device.submit();
    }
    let expected: Vec<&str> =
        expected.iter().map(|item| item.display(device.handler.desk.language)).collect();
    assert_eq!(decided, expected);
    let (_, record) = &device.bodies()[&Identifier([1; 16])];
    assert_eq!(record.body, dispute.conflict.alternative.unwrap().body);
    assert!(device.disputes().is_empty());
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
