use alloc::{collections::BTreeSet, format, string::String, vec, vec::Vec};
use std::sync::LazyLock;

use super::*;
use crate::{
    En,
    calendar::appointment::Field,
    desk::simulation::{
        self, Device, Html, LIST, Stage, choice, content, disputed_pair, edit, pair, synchronize,
    },
    file_store::MemoryStore,
    host::dom::html_id,
    object::{Side, dispute::Choice},
    time::pack,
};

struct Calendar;

impl Stage for Calendar {
    type Body = Appointment;
    type Handler = Handler<MemoryStore>;
    type Page = Page;

    const COUNT: u8 = 3;
    const FIELDS: [&'static str; 2] = ["タイトル", "メモ"];
    const FORM: bool = true;
    const NAME: &'static str = "calendar";

    fn html() -> &'static Html {
        static HTML: LazyLock<Html> = LazyLock::new(|| Html::read(Calendar::NAME));
        &HTML
    }

    fn file() -> Vec<u8> {
        Vec::from(
            r#"{ "locations": [], "types": [], "appointments": [], "statuses":
                [{ "identifier": "01a05a43fc04791a96d4aeb8b9026324", "position": 2, "title": "a" }] }"#,
        )
    }

    fn start(now_in_ms: u64) -> Self::Handler {
        let mut handler = Handler::new(1500.0, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), 16.0);
        handler.desk.now_in_ms = now_in_ms;
        handler
    }

    fn desk(handler: &Self::Handler) -> &Desk<MemoryStore> {
        &handler.desk
    }

    fn seed(store: &mut MemoryStore) {
        let tag = |parent, number: u8, title: &str| {
            let mut tag = Record::new(Tag::new(parent, 1, title));
            tag.head.set(Identifier([number; 16]));
            tag
        };
        let tags = [
            (Parent::Location, 101, "Studio"),
            (Parent::Status, 102, "s"),
            (Parent::Type, 103, "t"),
        ]
        .map(|(parent, number, title)| tag(parent, number, title));
        let day = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let cell = Cell { day, spatial: calendar::appointment::Spatial(Identifier([101; 16])) };
        for tag in &tags {
            let id = store.issue_id();
            store.encode(id, tag);
        }
        for number in 1..=Self::COUNT {
            let hour = |hour: u8| Length::new(TimeUnit::Hour, u64::from(9 + hour));
            let mut record = Record::new(Appointment::new(
                &[cell],
                hour(number),
                hour(number + 1),
                &format!("title{number}"),
                &[Identifier([103; 16])],
                Identifier([102; 16]),
                &format!("note{number}"),
            ));
            record.head.set(Identifier([number; 16]));
            let id = store.issue_id();
            store.encode(id, &record);
        }
        store.save().unwrap();
    }

    fn values(body: &Appointment) -> [String; 2] {
        [body.title.clone(), body.note.clone()]
    }

    fn set(body: &mut Appointment, field: usize, value: &str) {
        *[&mut body.title, &mut body.note][field] = String::from(value);
    }

    fn open(device: &mut Device<Self>, id: u32) {
        device.act(|handler| (vec![], handler.edit_commands(id, 0)));
    }

    fn write(device: &mut Device<Self>, id: u32, field: usize, value: &str) -> bool {
        if !device.dom.open {
            Self::open(device, id);
        }
        let control = html_id(&[Field::Title, Field::Note][field].to_dom::<LIST>()[0]);
        let shown = Self::values(&device.store().decode::<Record<Appointment>>(id).unwrap());
        assert_eq!(device.dom.values[&control], shown[field]);
        device.dom.values.insert(control, String::from(value));
        device.submit();
        let rejected = device.dom.open;
        if rejected {
            assert!(store::list::<Tag>(device.store()).unwrap().len() < 3);
            device.close();
        }
        !rejected
    }

    fn delete(device: &mut Device<Self>) {
        device.click(Page::Delete.to_dom());
        device.send(EventType::Close, Page::Dialog.to_dom(), "");
    }

    fn shown(device: &Device<Self>) -> BTreeSet<String> {
        (1..=Self::COUNT)
            .map(u16::from)
            .filter(|&n| {
                !device
                    .dom
                    .flags
                    .get(&(html_id(&Page::Card(n).to_dom()), "hidden"))
                    .copied()
                    .unwrap_or(true)
            })
            .map(|n| {
                let part = |part: calendar::appointment::CardPart| {
                    device
                        .dom
                        .text(&part.to_dom::<{ SurfaceList::Card.number()[0] }>(n))
                        .to_string()
                };
                format!(
                    "{}|{}|{}",
                    part(calendar::appointment::CardPart::Title),
                    part(calendar::appointment::CardPart::Note),
                    part(calendar::appointment::CardPart::Status).starts_with("競合"),
                )
            })
            .collect()
    }

    fn expected(device: &Device<Self>) -> BTreeSet<String> {
        let subjects = device.handler.desk.subjects();
        device
            .bodies()
            .values()
            .filter(|_| device.handler.count_locations() > 0)
            .map(|(id, record)| {
                format!("{}|{}|{}", record.title, record.note, subjects.contains(id))
            })
            .collect()
    }
}

simulation::tests!(Calendar);

fn open(device: &mut Device<Calendar>, number: u8) {
    let (id, _) = device.bodies()[&Identifier([number; 16])];
    Calendar::open(device, id);
}

#[test]
fn an_entry_form_after_a_dispute_has_its_own_controls_again() {
    let (_, [mut device, _]) = disputed_pair::<Calendar>();
    open(&mut device, 2);
    let expected = device.dom.submission();
    device.close();
    device.click(Page::Conflict.to_dom());
    device.close();
    open(&mut device, 2);
    assert_eq!(device.dom.submission(), expected);
    for n in 1..=Choice::COUNT {
        assert!(!device.dom.hidden(&Choice::to_row::<LIST>(n)));
        assert!(device.dom.hidden(&Choice::to_dom::<LIST>(n)));
    }
}

#[test]
fn a_deletion_that_met_an_edit_is_offered_again() {
    for delete in [false, true] {
        let (mut peer, mut devices) = pair::<Calendar>();
        open(&mut devices[0], 1);
        devices[0].click(Page::Delete.to_dom());
        devices[0].send(EventType::Close, Page::Dialog.to_dom(), "");
        edit(&mut devices[1], 1, 0, "b");
        for index in [0, 1, 0] {
            devices[index].save();
            synchronize(&mut peer, &mut devices[index]);
        }
        let device = &mut devices[0];
        assert_eq!(content(device, 1), ["b", "note1"]);
        device.click(Page::Conflict.to_dom());
        assert_eq!(choice(device, 1), ["削除", "残す", "削除する"]);
        if delete {
            device.dom.check(&html_id(&Choice::to_input::<LIST>(1, Side::Remote)));
        }
        device.submit();
        assert_eq!(device.bodies().contains_key(&Identifier([1; 16])), !delete);
        assert!(device.dom.hidden(&Page::Conflict.to_dom()));
    }
}

#[test]
fn a_pull_waits_for_the_open_form_and_nothing_is_overwritten() {
    let (mut peer, mut devices) = pair::<Calendar>();
    let [first, second] = &mut devices;
    edit(second, 1, 1, "far");
    second.save();
    peer.settle(second);
    open(first, 1);
    synchronize(&mut peer, first);
    assert_eq!(content(first, 1), ["title1", "note1"]);
    first.dom.values.insert(html_id(&Field::Title.to_dom::<LIST>()[0]), String::from("near"));
    first.submit();
    first.save();
    peer.settle(first);
    synchronize(&mut peer, first);
    assert_eq!(content(first, 1), ["near", "far"]);
    assert!(first.dom.hidden(&Page::Conflict.to_dom()));
}

#[test]
fn the_entry_form_names_its_rows_in_the_chosen_language() {
    let (_, [mut device, _]) = pair::<Calendar>();
    device.click(Page::LanguageOption(Language::En(En::Gb)).to_dom());
    open(&mut device, 1);
    assert_eq!(device.dom.text(&Choice::to_name::<LIST>(1)), "Title");
}
