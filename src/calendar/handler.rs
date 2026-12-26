use alloc::{collections::BTreeMap, format, string::String, vec, vec::Vec};
use core::{
    cell::RefCell,
    option::Option::{self, None, Some},
    primitive::{f64, i32, i64, u32, u64, usize},
    result::Result::Ok,
};

use rectgrid::{
    BBox, IncrementFunction, Px, RectGrid, Unit as GridUnit, corner_test, drag_resize,
    drag_translate,
};

use crate::{
    ColorScheme, Decimal, Error, Language, VERSION,
    bit::Zero,
    calendar::{
        self, Appointment, CalendarError, Cell, Entry, HOUR_MINUTE, MONTH_DAY, Parent, Spatial,
        Tag, YEAR_DAY,
        grid::{self, AXES, Axis, CLOCK, Clock, Day, Grid, Month, lane_box, lanes, span},
        parse_date, parse_time,
        target::{CardPart, Dialog, Field, Header, StepButton, Target},
    },
    event::{
        self, Event, FileEvent, Handler as _, Keyring, Opened, file,
        gesture::{Gesture, Pointer},
        store::{self, Persistence},
    },
    file_store::{FileStore, Mount, StoreId},
    host::{
        Attribute, Command, ElementEvent, EventType, Keyword, StyleProperty, StyleValue, Unit,
        dom::Id, parse_url_search_params,
    },
    object::{
        self, Authentication, Form, Identifier, List, Preservation, Record, Toast, ToastPart,
    },
    parse, stringify,
    time::{
        self, Format, Length, Stamp, Unit as TimeUnit, Zone, add, diff, display,
        from_unix_timestamp_in_ms, shift, sub, youbi,
    },
};

const AXIS_ELEMENT_MAX_COUNTS: [u16; 2] = [7, 4];
const DAY_LIST: List = List::new(|n| Target::Day(n).to_dom(), AXIS_ELEMENT_MAX_COUNTS[0]);
const LOCATION_LIST: List = List::new(
    |n| Target::Location(n).to_dom(),
    AXIS_ELEMENT_MAX_COUNTS[0] * AXIS_ELEMENT_MAX_COUNTS[1],
);
const CARD_POOL: usize = 380;
const DRAG_Z_INDEX: i32 = 1000;
const HANDLE_IN_REM: f64 = 0.5;
const HANDLE_MAX: f64 = 0.35;
pub(super) const STORE: StoreId = StoreId { name: "calendar", version: VERSION };
const NEW_UNITS: f64 = 4.0;
const ROW_IN_REM: f64 = 1.75;
const ZOOM_MIN: f64 = 1.0;
const ZOOM_MAX: f64 = 3.0;
const COLUMN_MIN_IN_REM: f64 = 5.0;
const AXIS_IN_REM: f64 = 4.0;
const HEAD_IN_REM: f64 = 5.0;
const UNREADABLE: &str = "データを読み込めませんでした";

struct RowInRem(f64);

impl Decimal for RowInRem {
    fn from_f64(value: f64) -> Self {
        Self(value)
    }

    fn to_f64(&self) -> f64 {
        self.0
    }
}

type Corner = [Option<bool>; 2];

enum DragKind {
    Move,
    Resize { corner: Corner, bx: BBox<2>, edge_offset: [f64; 2] },
}

struct Drag {
    n:      u16,
    id:     u32,
    cell:   usize,
    offset: [f64; 2],
    moved:  bool,
    kind:   DragKind,
}

#[derive(Clone, Copy)]
struct Placed {
    id:    u32,
    cell:  usize,
    base:  [f64; 2],
    bx:    BBox<2>,
    lane:  u16,
    lanes: u16,
    outer: [bool; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandKind {
    Date(Stamp),
}

#[derive(Clone, Copy)]
pub struct Band {
    pub kind: BandKind,
    pub bx:   BBox<2>,
}

struct CreateDrag {
    anchor:  [i32; 2],
    current: [i32; 2],
    moved:   bool,
}

struct Card {
    id:    u32,
    cell:  usize,
    bx:    BBox<2>,
    lane:  u16,
    lanes: u16,
    outer: [bool; 2],
}

pub struct Handler<S: FileStore> {
    axis:                 Axis,
    clock:                Clock,
    locations:            u16,
    pub now_in_ms:        u64,
    today:                Stamp,
    base:                 Stamp,
    placed:               RefCell<Vec<Placed>>,
    bands:                RefCell<Vec<Band>>,
    dialog: Option<
        object::Dialog<
            Entry,
            { Dialog::Authentication.number()[0] },
            { Dialog::Submit.number()[0] },
            { Dialog::Cancel.number()[0] },
        >,
    >,
    keyring:              Keyring,
    create:               Option<CreateDrag>,
    row_in_rem:           f64,
    drag:                 Option<Drag>,
    preservation:         Preservation<{ Header::Preservation.number()[0] }>,
    store:                Option<S>,
    attached:             bool,
    lost:                 Vec<(u32, Option<Vec<u8>>)>,
    startup:              Vec<Error>,
    id:                   StoreId,
    damaged:              Option<CalendarError>,
    read:                 file::Read,
    toast:                Toast,
    viewport_width_in_px: f64,
    rem_in_px:            f64,
    scroll_x_in_px:       f64,
    language:             Language,
    color_scheme:         ColorScheme,
    rectgrid:             RectGrid<2>,
}

impl<S: FileStore> Handler<S> {
    pub fn attach(&mut self, store: S) {
        if let Err(error) = calendar::check(&store) {
            self.damaged = Some(error);
        }
        self.store = Some(store);
        self.attached = true;
        self.locations = self.count_locations();
        self.fit_rectgrid();
    }

    fn load_commands(&self) -> Vec<Command> {
        if self.loaded() { self.loaded_commands() } else { vec![] }
    }

    pub(crate) fn appointment_ids(&self) -> Vec<u32> {
        self.store
            .as_ref()
            .map(|store| store::ids::<Appointment>(store).collect())
            .unwrap_or_default()
    }

    fn appointment(&self, id: u32) -> Option<Record<Appointment>> {
        self.store.as_ref()?.decode(id)
    }

    fn tags(&self, parent: Parent) -> Vec<Record<Tag>> {
        self.store.as_ref().map(|store| calendar::tags(store, parent)).unwrap_or_default()
    }

    pub(crate) fn loaded(&self) -> bool {
        self.store.as_ref().is_some_and(|store| store.range(0, u32::MAX).next().is_some())
    }

    pub fn new(viewport_width_in_px: f64, today: Stamp, rem_in_px: f64) -> Self {
        let axis = Axis::Day(Day::Week);
        let column_in_px = column_in_px(viewport_width_in_px, 0, rem_in_px);
        Self {
            axis,
            clock: CLOCK,
            locations: 0,
            now_in_ms: 0,
            today,
            base: today,
            placed: RefCell::new(Vec::new()),
            bands: RefCell::new(Vec::new()),
            dialog: None,
            keyring: Keyring::LOCKED,
            create: None,
            row_in_rem: ROW_IN_REM,
            drag: None,
            preservation: Preservation::new(Persistence::Stored),
            store: None,
            attached: false,
            lost: Vec::new(),
            startup: Vec::new(),
            id: STORE,
            damaged: None,
            read: file::Read::NONE,
            toast: Toast::ZERO,
            viewport_width_in_px,
            rem_in_px,
            scroll_x_in_px: 0.0,
            language: Language::Ja,
            color_scheme: ColorScheme::Light,
            rectgrid: RectGrid::new(
                [Px::new(0.0), Px::new(0.0)],
                [
                    IncrementFunction::Scale(column_in_px),
                    IncrementFunction::Scale(ROW_IN_REM * rem_in_px),
                ],
            )
            .unwrap(),
        }
    }

    pub fn axis(&self) -> Axis {
        self.axis
    }

    fn set_origin(&mut self, root_origin: (f64, f64)) {
        self.rectgrid.origin = [
            Px::new(root_origin.0 + AXIS_IN_REM * self.rem_in_px - self.scroll_x_in_px),
            Px::new(root_origin.1 + HEAD_IN_REM * self.rem_in_px),
        ];
    }

    fn press(&mut self, event: &ElementEvent) {
        self.drag = None;
        self.create = None;
        let target = Target::from_dom(&event.id);
        let Some(Target::Card(n) | Target::CardPart(n, _)) = target else {
            if target == Some(Target::Surface) {
                self.set_origin(event.root_origin());
                self.create = self
                    .unit_at([event.client_x, event.client_y])
                    .filter(|_| !self.month())
                    .filter(|[column, row]| {
                        (0..self.columns() as i32).contains(column)
                            && (0..self.clock.count() as i32).contains(row)
                    })
                    .map(|anchor| CreateDrag { anchor, current: anchor, moved: false });
            }
            return;
        };
        let Some(placed) = self.placed.borrow().get(n as usize - 1).copied() else {
            return;
        };
        self.set_origin(event.root_origin());
        let pointer = [Px::new(event.client_x), Px::new(event.client_y)];
        let offset =
            self.rectgrid.offset(pointer, [Px::new(placed.base[0]), Px::new(placed.base[1])]);
        let corner = if self.month() { None } else { self.handle_at(&placed, pointer) };
        let kind = match corner.and_then(|corner| self.resize_kind(&placed, pointer, corner)) {
            Some(kind) => kind,
            None => DragKind::Move,
        };
        self.drag = Some(Drag {
            n,
            id: placed.id,
            cell: placed.cell,
            offset: [offset[0].get(), offset[1].get()],
            moved: false,
            kind,
        });
    }

    fn handle_at(&self, placed: &Placed, pointer: [Px; 2]) -> Option<Corner> {
        let resolved = self.rectgrid.box_as_px(&[placed.bx]);
        let [Ok((_, width)), Ok((_, height))] = resolved.first()? else {
            return None;
        };
        let smallest = width.get().min(height.get());
        if smallest <= 0.0 {
            return None;
        }
        let threshold = (HANDLE_IN_REM * self.rem_in_px / smallest).min(HANDLE_MAX);
        let (_, corner) = corner_test(&self.rectgrid, pointer, &placed.bx, threshold, None);
        let mut corner = corner?;
        let allowed = [
            placed.outer[0] && placed.lane == 0,
            placed.outer[1] && placed.lane + 1 == placed.lanes,
        ];
        corner[0] = match corner[0] {
            Some(true) if allowed[0] => Some(true),
            Some(false) if allowed[1] => Some(false),
            _ => None,
        };
        corner.iter().any(Option::is_some).then_some(corner)
    }

    fn resize_kind(&self, placed: &Placed, pointer: [Px; 2], corner: Corner) -> Option<DragKind> {
        let bx = self.appointment_box(placed.id)?;
        let resolved = self.rectgrid.box_as_px(&[bx]);
        let [Ok((base_x, size_x)), Ok((base_y, size_y))] = resolved.first()? else {
            return None;
        };
        let (base, size) = ([base_x.get(), base_y.get()], [size_x.get(), size_y.get()]);
        let mut edge_offset = [0.0; 2];
        for d in 0..2 {
            let Some(base_side) = corner[d] else { continue };
            let edge = if base_side { base[d] } else { base[d] + size[d] };
            edge_offset[d] = pointer[d].get() - self.rectgrid.origin[d].get() - edge;
        }
        Some(DragKind::Resize { corner, bx, edge_offset })
    }

    fn appointment_box(&self, id: u32) -> Option<BBox<2>> {
        let entry = self.appointment(id)?;
        let locations = self.tags(Parent::Location);
        let grid = self.grid();
        let (start, end) = (entry.start, entry.end);
        let flats = entry.cells.iter().filter_map(|cell| {
            let location = column_of(&locations, cell.spatial)?;
            Some(grid.flat(self.day_offset(cell.day), location as u16))
        });
        let (first, last) = flats.fold(None, |range: Option<(i32, i32)>, flat| match range {
            Some((low, high)) => Some((low.min(flat), high.max(flat))),
            None => Some((flat, flat)),
        })?;
        grid.bbox_flat(first, last, start, end)
    }

    fn drag(&mut self, x: f64, y: f64) -> Vec<Command> {
        let Some(drag) = self.drag.as_mut() else {
            return self.create_drag(x, y);
        };
        let first = !drag.moved;
        drag.moved = true;
        let n = drag.n;
        let mut commands = vec![];
        if first {
            commands.push(style(
                Target::Card(n).to_dom(),
                StyleProperty::ZIndex,
                StyleValue::Integer(DRAG_Z_INDEX),
            ));
            if let DragKind::Resize { corner, .. } = &drag.kind
                && let Some(cursor) = corner_cursor(*corner)
            {
                commands.push(style(
                    Target::Card(n).to_dom(),
                    StyleProperty::Cursor,
                    StyleValue::Keyword(cursor),
                ));
            }
        }
        let Some(drag) = self.drag.as_ref() else {
            return commands;
        };
        match &drag.kind {
            DragKind::Move => {
                let px = drag_translate(
                    &self.rectgrid,
                    [Px::new(x), Px::new(y)],
                    [Px::new(drag.offset[0]), Px::new(drag.offset[1])],
                );
                commands.push(style(
                    Target::Card(n).to_dom(),
                    StyleProperty::Translate,
                    StyleValue::List(vec![
                        rem(px[0].get(), self.rem_in_px),
                        rem(px[1].get(), self.rem_in_px),
                    ]),
                ));
            }
            DragKind::Resize { .. } => {
                if let Some(resized) = self.resized_box(drag, [x, y]) {
                    commands.extend(self.preview_commands(n, &resized));
                }
            }
        }
        commands
    }

    fn preview_commands(&self, n: u16, bx: &BBox<2>) -> Vec<Command> {
        let resolved = self.rectgrid.box_as_px(&[*bx]);
        let Some([Ok((x, width)), Ok((y, height))]) = resolved.first() else {
            return vec![];
        };
        vec![
            style(
                Target::Card(n).to_dom(),
                StyleProperty::Translate,
                StyleValue::List(vec![rem(x.get(), self.rem_in_px), rem(y.get(), self.rem_in_px)]),
            ),
            style(Target::Card(n).to_dom(), StyleProperty::Width, rem(width.get(), self.rem_in_px)),
            style(
                Target::Card(n).to_dom(),
                StyleProperty::Height,
                rem(height.get(), self.rem_in_px),
            ),
        ]
    }

    fn resized_box(&self, drag: &Drag, pointer: [f64; 2]) -> Option<BBox<2>> {
        let DragKind::Resize { corner, bx, edge_offset } = &drag.kind else {
            return None;
        };
        let unit_in_px = [
            column_in_px(self.viewport_width_in_px, self.columns(), self.rem_in_px),
            self.row_in_rem * self.rem_in_px,
        ];
        let extent =
            [self.columns() as f64 * unit_in_px[0], self.clock.count() as f64 * unit_in_px[1]];
        let mut clamped = [Px::new(0.0); 2];
        for d in 0..2 {
            let origin = self.rectgrid.origin[d].get();
            let local = pointer[d] - origin - edge_offset[d] + unit_in_px[d] / 2.0;
            clamped[d] = Px::new(origin + local.max(0.0).min(extent[d]));
        }
        drag_resize(&self.rectgrid, clamped, bx, *corner).ok()
    }

    fn drag_end(&mut self, pointer: [f64; 2], origin: Option<&ElementEvent>) -> Vec<Command> {
        let Some(drag) = self.drag.take() else {
            return self.finish_create(origin);
        };
        let mut commands = self.release_commands(&drag);
        let changed = match &drag.kind {
            DragKind::Move if self.month() => self.move_in_month(&drag, pointer),
            DragKind::Move => self
                .drop_target(&drag, pointer)
                .and_then(|(cell, start)| self.move_appointment(drag.id, drag.cell, cell, start)),
            DragKind::Resize { corner, .. } => self
                .resized_box(&drag, pointer)
                .and_then(|resized| self.resize_appointment(drag.id, *corner, &resized)),
        };
        if let Some(appointment) = changed {
            self.persist(drag.id, appointment);
            commands.extend(self.mark_dirty());
        }
        commands.extend(self.card_commands());
        commands
    }

    fn tap(&mut self, origin: &ElementEvent) -> Vec<Command> {
        self.press(origin);
        self.create = None;
        let Some(drag) = self.drag.take() else {
            return self.create_commands(origin);
        };
        if drag.moved || !matches!(drag.kind, DragKind::Move) {
            return vec![];
        }
        let mut commands = self.release_commands(&drag);
        commands.extend(self.edit_commands(drag.id, drag.cell));
        commands
    }

    fn form_commands(
        &mut self,
        entry: Entry,
        heading: String,
        draft: &Appointment,
        cell: Cell,
    ) -> Vec<Command> {
        if !self.loaded() {
            return vec![];
        }
        let (start, end) = (draft.start, draft.end);
        let values = [
            (Field::Title, draft.title.clone()),
            (
                Field::Type,
                option_value(&self.tags(Parent::Type), |t| {
                    draft.types.first() == Some(&t.head.get::<Identifier>())
                }),
            ),
            (
                Field::Status,
                option_value(&self.tags(Parent::Status), |s| {
                    s.head.get::<Identifier>() == draft.status
                }),
            ),
            (Field::Date, display(cell.day, self.language, YEAR_DAY, Format::Iso)),
            (
                Field::Spatial,
                option_value(&self.tags(Parent::Location), |r| {
                    Spatial(r.head.get()) == cell.spatial
                }),
            ),
            (
                Field::Start,
                add(cell.day, start).map_or_else(String::new, |stamp| {
                    display(stamp, self.language, HOUR_MINUTE, Format::Iso)
                }),
            ),
            (
                Field::End,
                add(cell.day, end).map_or_else(String::new, |stamp| {
                    display(stamp, self.language, HOUR_MINUTE, Format::Iso)
                }),
            ),
            (Field::Note, draft.note.clone()),
        ];
        let mut commands = vec![
            Command::SetText { id: Target::Heading.to_dom(), value: heading },
            Command::SetText { id: Target::Message.to_dom(), value: String::new() },
        ];
        commands
            .extend(values.into_iter().flat_map(|(field, value)| value_commands(field, &value)));
        let dialog = object::Dialog::Entry(entry);
        commands.extend(dialog.show(self.language));
        self.dialog = Some(dialog);
        commands
    }

    fn zoom(&mut self, value: &str) -> Vec<Command> {
        let Some(RowInRem(row_in_rem)) = parse(value.as_bytes()) else {
            return vec![];
        };
        let row_in_rem = row_in_rem.clamp(ZOOM_MIN, ZOOM_MAX);
        if row_in_rem == self.row_in_rem {
            return vec![];
        }
        self.row_in_rem = row_in_rem;
        self.fit_rectgrid();
        let mut commands = self.row_commands();
        commands.extend(self.band_commands());
        commands.extend(self.card_commands());
        commands
    }

    fn unit_at(&self, pointer: [f64; 2]) -> Option<[i32; 2]> {
        let [Ok(column), Ok(row)] =
            self.rectgrid.point_to_unit([Px::new(pointer[0]), Px::new(pointer[1])])
        else {
            return None;
        };
        Some([libm::floor(column.get()) as i32, libm::floor(row.get()) as i32])
    }

    fn create_box(create: &CreateDrag) -> BBox<2> {
        let low =
            [create.anchor[0].min(create.current[0]), create.anchor[1].min(create.current[1])];
        let high =
            [create.anchor[0].max(create.current[0]), create.anchor[1].max(create.current[1])];
        BBox::new(
            [GridUnit::new(low[0] as f64), GridUnit::new(low[1] as f64)],
            [
                GridUnit::new((high[0] - low[0] + 1) as f64),
                GridUnit::new((high[1] - low[1] + 1) as f64),
            ],
        )
    }

    fn create_drag(&mut self, x: f64, y: f64) -> Vec<Command> {
        let Some([column, row]) = self.unit_at([x, y]) else {
            return vec![];
        };
        let current = [
            column.clamp(0, self.columns().saturating_sub(1) as i32),
            row.clamp(0, self.clock.count() as i32 - 1),
        ];
        let Some(create) = self.create.as_mut() else {
            return vec![];
        };
        create.current = current;
        create.moved = true;
        let bx = Self::create_box(create);
        let [Ok((px, width)), Ok((py, height))] = self.rectgrid.box_as_px(&[bx])[0] else {
            return vec![];
        };
        vec![
            Command::RemoveAttribute {
                id:        Target::Preview.to_dom(),
                attribute: Attribute::Hidden,
            },
            style(
                Target::Preview.to_dom(),
                StyleProperty::Translate,
                StyleValue::List(vec![
                    rem(px.get(), self.rem_in_px),
                    rem(py.get(), self.rem_in_px),
                ]),
            ),
            style(Target::Preview.to_dom(), StyleProperty::Width, rem(width.get(), self.rem_in_px)),
            style(
                Target::Preview.to_dom(),
                StyleProperty::Height,
                rem(height.get(), self.rem_in_px),
            ),
        ]
    }

    fn finish_create(&mut self, origin: Option<&ElementEvent>) -> Vec<Command> {
        let Some(create) = self.create.take() else {
            return vec![];
        };
        let mut commands = vec![Command::SetAttribute {
            id:        Target::Preview.to_dom(),
            attribute: Attribute::Hidden,
            value:     String::new(),
        }];
        if !create.moved || create.anchor == create.current {
            if let Some(origin) = origin {
                commands.extend(self.create_commands(origin));
            }
            return commands;
        }
        let Some(resolved) = self.grid().resolve(&Self::create_box(&create)) else {
            return commands;
        };
        let locations = self.tags(Parent::Location);
        let cells: Option<Vec<Cell>> = resolved
            .cells
            .iter()
            .map(|cell| {
                let location = locations.get(cell.spatial as usize)?;
                Some(Cell {
                    day:     add(self.base, Length::new(TimeUnit::Day, u64::from(cell.day)))?,
                    spatial: Spatial(location.head.get()),
                })
            })
            .collect();
        if let Some(cells) = cells {
            commands.extend(self.new_form(cells, resolved.start, resolved.end));
        }
        commands
    }

    fn new_form(&mut self, cells: Vec<Cell>, start: Length, end: Length) -> Vec<Command> {
        let Some(first) = cells.first() else {
            return vec![];
        };
        let cell = *first;
        let (types, statuses) = (self.tags(Parent::Type), self.tags(Parent::Status));
        let types: Vec<Identifier> = types.first().map(|t| t.head.get()).into_iter().collect();
        let status = statuses.first().map_or(Identifier::ZERO, |t| t.head.get());
        let draft = Appointment::new(&[cell], start, end, "", &types, status, "");
        self.form_commands(Entry::New(cells), String::from("新規"), &draft, cell)
    }

    fn create_commands(&mut self, origin: &ElementEvent) -> Vec<Command> {
        if Target::from_dom(&origin.id) != Some(Target::Surface) {
            return vec![];
        }
        let pointer = [origin.client_x, origin.client_y];
        if !self.loaded() {
            return vec![];
        }
        let locations = self.tags(Parent::Location);
        if self.month() {
            if let Some(BandKind::Date(day)) =
                self.band_hit([Px::new(pointer[0]), Px::new(pointer[1])])
            {
                self.base = day;
                return self.change_axis(Axis::Day(Day::Day));
            }
            let Some((day, _)) = self.unit_at(pointer).and_then(Month::locate) else {
                return vec![];
            };
            let Some(location) = locations.first() else {
                return vec![];
            };
            let start = self.clock.clamp_start(Length::ZERO, NEW_UNITS);
            let end =
                self.clock.time(self.clock.unit(start) + NEW_UNITS).unwrap_or(self.clock.end());
            let Some(day) = self
                .first_day()
                .and_then(|first| add(first, Length::new(TimeUnit::Day, u64::from(day))))
            else {
                return vec![];
            };
            let cell = Cell { day, spatial: Spatial(location.head.get()) };
            return self.new_form(vec![cell], start, end);
        }
        let [Ok(column), Ok(row)] =
            self.rectgrid.point_to_unit([Px::new(pointer[0]), Px::new(pointer[1])])
        else {
            return vec![];
        };
        let grid = self.grid();
        if column.get() < 0.0 || !grid.clock.contains(row.get()) {
            return vec![];
        }
        let Some(cell) = grid.cell(libm::floor(column.get()) as u16) else {
            return vec![];
        };
        let Some(time) = grid.clock.time(libm::floor(row.get())) else {
            return vec![];
        };
        let Some(location) = locations.get(cell.spatial as usize) else {
            return vec![];
        };
        let start = grid.clock.clamp_start(time, NEW_UNITS);
        let end = grid.clock.time(grid.clock.unit(start) + NEW_UNITS).unwrap_or(grid.clock.end());
        let Some(day) = add(self.base, Length::new(TimeUnit::Day, u64::from(cell.day))) else {
            return vec![];
        };
        let cell = Cell { day, spatial: Spatial(location.head.get()) };
        self.new_form(vec![cell], start, end)
    }

    fn edit_commands(&mut self, id: u32, cell: usize) -> Vec<Command> {
        let Some(entry) = self.appointment(id) else {
            return vec![];
        };
        let Some(cell) = entry.cells.get(cell).or_else(|| entry.cells.first()) else {
            return vec![];
        };
        let cell = *cell;
        self.form_commands(Entry::Existing(id), String::new(), &entry, cell)
    }

    fn delete_commands(&mut self) -> Vec<Command> {
        let Some(object::Dialog::Entry(Entry::Existing(id))) = self.dialog else {
            return vec![];
        };
        if self.appointment(id).is_none() {
            return vec![];
        }
        let Some(store) = self.store.as_mut() else {
            return vec![];
        };
        store.delete(id);
        let mut commands = Vec::new();
        commands.extend(self.mark_dirty());
        commands.extend(self.close_dialog());
        commands.extend(self.card_commands());
        commands
    }

    fn unlock_commands(&mut self) -> Vec<Command> {
        let dialog = object::Dialog::Authentication;
        let commands = dialog.show(self.language);
        self.dialog = Some(dialog);
        commands
    }

    fn close_dialog(&mut self) -> Vec<Command> {
        self.dialog.take().map(|dialog| dialog.hide()).unwrap_or_default()
    }

    fn reset_dialog(&mut self) -> Vec<Command> {
        self.dialog.take().map(|dialog| dialog.reset()).unwrap_or_default()
    }

    fn reject(message: &str) -> Vec<Command> {
        vec![Command::SetText { id: Target::Message.to_dom(), value: String::from(message) }]
    }

    fn submit(&mut self, value: &str) -> Vec<Command> {
        let Some(object::Dialog::Entry(entry)) = self.dialog.clone() else {
            return vec![];
        };
        if !self.loaded() {
            return Self::reject("データがありません");
        }
        let draft = match decode_form(
            value,
            &self.clock,
            &self.tags(Parent::Location),
            &self.tags(Parent::Status),
            &self.tags(Parent::Type),
        ) {
            Ok(draft) => draft,
            Err(message) => return Self::reject(message),
        };
        match self.apply_form(entry, draft) {
            Ok((id, appointment)) => {
                self.persist(id, appointment);
                let mut commands = Vec::new();
                commands.extend(self.mark_dirty());
                commands.extend(self.close_dialog());
                commands.extend(self.loaded_commands());
                commands
            }
            Err(message) => Self::reject(message),
        }
    }

    fn apply_form(
        &mut self,
        entry: Entry,
        draft: Appointment,
    ) -> Result<(u32, Record<Appointment>), &'static str> {
        let locations = self.tags(Parent::Location);
        let cell = *draft.cells.first().ok_or("入力を読み取れません")?;
        let location = column_of(&locations, cell.spatial).ok_or("場所が不正です")?;
        let range = (draft.start, draft.end);
        match entry {
            Entry::New(pending) => {
                let cells = shift_cells(&locations, &pending, cell.day, location)?;
                let store = self.store.as_mut().ok_or("データがありません")?;
                let id = store.issue_id();
                let mut entry = Record::new(Appointment::new(
                    &cells,
                    range.0,
                    range.1,
                    &draft.title,
                    &draft.types,
                    draft.status,
                    &draft.note,
                ));
                entry.head.stamp(self.now_in_ms);
                Ok((id, entry))
            }
            Entry::Existing(id) => {
                let mut entry = self.appointment(id).ok_or("予約がありません")?;
                let cells = shift_cells(&locations, &entry.cells, cell.day, location)?;
                entry.cells = cells;
                (entry.start, entry.end) = range;
                entry.title = draft.title;
                if let Some(&first) = draft.types.first() {
                    match entry.types.first_mut() {
                        Some(head) => *head = first,
                        None => entry.types.push(first),
                    }
                }
                entry.status = draft.status;
                entry.note = draft.note;
                Ok((id, entry))
            }
        }
    }

    fn drag_cancel(&mut self) -> Vec<Command> {
        let Some(drag) = self.drag.take() else {
            self.create = None;
            return vec![Command::SetAttribute {
                id:        Target::Preview.to_dom(),
                attribute: Attribute::Hidden,
                value:     String::new(),
            }];
        };
        let mut commands = self.release_commands(&drag);
        commands.extend(self.card_commands());
        commands
    }

    fn release_commands(&self, drag: &Drag) -> Vec<Command> {
        let mut commands = vec![Command::RemoveStyle {
            id:       Target::Card(drag.n).to_dom(),
            property: StyleProperty::ZIndex,
        }];
        if matches!(drag.kind, DragKind::Resize { .. }) {
            commands.push(Command::RemoveStyle {
                id:       Target::Card(drag.n).to_dom(),
                property: StyleProperty::Cursor,
            });
        }
        commands
    }

    fn resize_appointment(
        &self,
        id: u32,
        corner: Corner,
        bx: &BBox<2>,
    ) -> Option<Record<Appointment>> {
        let base = self.base;
        let grid = self.grid();
        let locations = self.tags(Parent::Location);
        let cells = (corner[0].is_some()).then(|| {
            let (first, last) = span(bx.base()[0].get(), bx.offset()[0].get());
            (first..last)
                .map(|flat| {
                    let (day, location) = grid.locate(flat);
                    let location = locations.get(location as usize)?.head.get();
                    Some(Cell {
                        day:     shift(base, TimeUnit::Day, i64::from(day))?,
                        spatial: Spatial(location),
                    })
                })
                .collect::<Option<Vec<Cell>>>()
        });
        let time = (corner[1].is_some()).then(|| {
            let (first, last) = span(bx.base()[1].get(), bx.offset()[1].get());
            Some((
                grid.clock.time(f64::from(first.max(0)))?,
                grid.clock.time(f64::from(last.max(0)))?,
            ))
        });
        let mut entry = self.appointment(id)?;
        let new_cells = match cells {
            Some(Some(cells)) => cells,
            _ => entry.cells.clone(),
        };
        let new_range = match time {
            Some(Some((start, end))) if end > start => (start, end),
            _ => (entry.start, entry.end),
        };
        let changed = new_cells != entry.cells || new_range != (entry.start, entry.end);
        if !changed {
            return None;
        }
        entry.cells = new_cells;
        (entry.start, entry.end) = new_range;
        Some(entry)
    }

    fn drop_target(&self, drag: &Drag, pointer: [f64; 2]) -> Option<(grid::Cell, Length)> {
        let entry = self.appointment(drag.id)?;
        let grid = self.grid();
        let pointer = [Px::new(pointer[0]), Px::new(pointer[1])];
        let [Ok(column), Ok(row)] = self.rectgrid.point_to_unit(pointer) else {
            return None;
        };
        if column.get() < 0.0 || !grid.clock.contains(row.get()) {
            return None;
        }
        let top = [pointer[0], pointer[1] - Px::new(drag.offset[1])];
        let [_, Ok(top)] = self.rectgrid.point_to_unit(top) else {
            return None;
        };
        let slot = (libm::floor(top.get() + 0.5).max(0.0) as u16).min(grid.clock.count() - 1);
        let (start, end) = (entry.start, entry.end);
        let units = grid.clock.unit(end) - grid.clock.unit(start);
        let logical = BBox::new(
            [GridUnit::new(libm::floor(column.get())), GridUnit::new(slot as f64)],
            [GridUnit::new(1.0), GridUnit::new(units)],
        );
        let resolved = grid.resolve(&logical)?;
        let cell = *resolved.cells.first()?;
        Some((cell, grid.clock.clamp_start(resolved.start, units)))
    }

    fn move_in_month(&self, drag: &Drag, pointer: [f64; 2]) -> Option<Record<Appointment>> {
        let first = self.first_day()?;
        let (target, _) = self.unit_at(pointer).and_then(Month::locate)?;
        let mut entry = self.appointment(drag.id)?;
        let pressed = entry.cells.get(drag.cell)?;
        let delta = i64::from(target) - diff(first, pressed.day, TimeUnit::Day);
        if delta == 0 {
            return None;
        }
        let moved: Vec<Cell> = entry
            .cells
            .iter()
            .map(|cell| {
                Some(Cell {
                    day:     shift(cell.day, TimeUnit::Day, delta)?,
                    spatial: cell.spatial,
                })
            })
            .collect::<Option<_>>()?;
        entry.cells = moved;
        Some(entry)
    }

    fn move_appointment(
        &self,
        id: u32,
        pressed: usize,
        target: grid::Cell,
        start: Length,
    ) -> Option<Record<Appointment>> {
        let base = self.base;
        let axis = self.grid();
        let locations = self.tags(Parent::Location);
        let mut entry = self.appointment(id)?;
        let flat = |cell: &Cell| {
            column_of(&locations, cell.spatial).map(|position| {
                axis.flat(diff(base, cell.day, TimeUnit::Day) as i32, position as u16)
            })
        };
        let from = entry.cells.get(pressed).and_then(flat)?;
        let delta = axis.flat(target.day as i32, target.spatial) - from;
        let moved: Vec<Cell> = entry
            .cells
            .iter()
            .map(|cell| {
                let (day, location) = axis.locate(flat(cell)? + delta);
                let location = locations.get(location as usize)?.head.get();
                Some(Cell {
                    day:     shift(base, TimeUnit::Day, i64::from(day))?,
                    spatial: Spatial(location),
                })
            })
            .collect::<Option<_>>()?;
        let current = (entry.start, entry.end);
        let units = axis.clock.unit(current.1) - axis.clock.unit(current.0);
        let range = (start, axis.clock.time(axis.clock.unit(start) + units)?);
        let changed = entry.cells != moved || current.0 != start;
        if !changed {
            return None;
        }
        entry.cells = moved;
        (entry.start, entry.end) = range;
        Some(entry)
    }

    pub fn cell_at(&mut self, root_origin: (f64, f64), x: f64, y: f64) -> Option<(u16, u16, u16)> {
        self.set_origin(root_origin);
        let grid = self.grid();
        let [Ok(column), Ok(slot)] = self.rectgrid.point_to_unit([Px::new(x), Px::new(y)]) else {
            return None;
        };
        let (column, slot) = (libm::floor(column.get()), libm::floor(slot.get()));
        if column < 0.0 || !grid.clock.contains(slot) {
            return None;
        }
        let cell = grid.cell(column as u16)?;
        Some((cell.day, cell.spatial, slot as u16))
    }

    pub fn base(&self) -> Stamp {
        self.base
    }

    fn click_control(&mut self, target: Target) -> (Vec<Event>, Vec<Command>) {
        match target {
            Target::Step(button) => {
                self.base = match button {
                    StepButton::Today => self.today,
                    _ => {
                        shift(self.base, TimeUnit::Day, self.step_days(button)).unwrap_or(self.base)
                    }
                };
                (vec![], self.date_commands())
            }
            Target::Toast(ToastPart::Slot(n)) => (vec![], vec![Toast::hide(n)]),
            Target::LanguageOption(l) => {
                self.language = l;
                let mut commands = self.date_commands();
                commands.extend(self.header_commands());
                commands.push(object::Language::<
                    { Header::Language.number()[0] },
                    { Header::Language.number()[1] },
                >::draw(l));
                (vec![], commands)
            }
            Target::Delete => (vec![], self.delete_commands()),
            Target::Reload => self.discard_commands(),
            _ => (vec![], vec![]),
        }
    }

    fn step_days(&self, button: StepButton) -> i64 {
        let (unit, page) = if self.month() {
            (i64::from(Day::Week.days()), i64::from(Month::days()))
        } else {
            (1, i64::from(self.axis.days()))
        };
        match button {
            StepButton::PreviousPage => -page,
            StepButton::Previous => -unit,
            StepButton::Next => unit,
            StepButton::NextPage => page,
            StepButton::Today | StepButton::Other => 0,
        }
    }

    fn location_text(&self, locations: &[Record<Tag>], n: u16) -> Command {
        let value = self
            .heading()
            .cell(n - 1)
            .and_then(|cell| locations.get(cell.spatial as usize))
            .map(|t| t.title.clone())
            .unwrap_or_default();
        Command::SetText { id: Target::LocationName(n).to_dom(), value }
    }

    fn loaded_commands(&self) -> Vec<Command> {
        let mut commands = self.option_commands();
        commands.extend(self.band_commands());
        commands.extend(self.card_commands());
        commands
    }

    fn option_commands(&self) -> Vec<Command> {
        if !self.loaded() {
            return vec![];
        }
        let (statuses, types, locations) =
            (self.tags(Parent::Status), self.tags(Parent::Type), self.tags(Parent::Location));
        let mut commands = Vec::new();
        let number = |index: usize| index as u16 + 1;
        let options = statuses
            .iter()
            .enumerate()
            .map(|(index, tag)| (Target::StatusOption(number(index)), tag))
            .chain(
                types
                    .iter()
                    .enumerate()
                    .map(|(index, tag)| (Target::TypeOption(number(index)), tag)),
            )
            .chain(
                locations
                    .iter()
                    .take(AXIS_ELEMENT_MAX_COUNTS[1] as usize)
                    .enumerate()
                    .map(|(index, tag)| (Target::SpatialOption(number(index)), tag)),
            );
        for (target, tag) in options {
            commands.push(Command::SetText { id: target.to_dom(), value: tag.title.clone() });
            commands.push(Command::RemoveAttribute {
                id:        target.to_dom(),
                attribute: Attribute::Hidden,
            });
        }
        commands
    }

    fn visible_cards(&self, ids: &[u32], locations: &[Record<Tag>]) -> Vec<Card> {
        let grid = self.grid();
        let mut columns: BTreeMap<u16, Vec<(u32, usize, Length, Length)>> = BTreeMap::new();
        let mut extent: BTreeMap<u32, (i32, i32)> = BTreeMap::new();
        for &id in ids {
            let Some(entry) = self.appointment(id) else {
                continue;
            };
            let (start, end) = (entry.start, entry.end);
            let Some((start, end)) = grid.clock.clip(start, end) else {
                continue;
            };
            for (cell_index, cell) in entry.cells.iter().enumerate() {
                let Some(location) = column_of(locations, cell.spatial) else {
                    continue;
                };
                let offset = self.day_offset(cell.day);
                let flat = grid.flat(offset, location as u16);
                let range = extent.entry(id).or_insert((flat, flat));
                *range = (range.0.min(flat), range.1.max(flat));
                let Ok(day) = u16::try_from(offset) else {
                    continue;
                };
                let Some(unit) = grid.unit(grid::Cell { day, spatial: location as u16 }) else {
                    continue;
                };
                columns.entry(unit).or_default().push((id, cell_index, start, end));
            }
        }
        let mut cards = Vec::new();
        for (unit, items) in columns {
            let Some(cell) = grid.cell(unit) else {
                continue;
            };
            let spans: Vec<(Length, Length)> =
                items.iter().map(|(_, _, start, end)| (*start, *end)).collect();
            for ((id, cell_index, start, end), (lane, lanes)) in
                items.into_iter().zip(lanes(&spans))
            {
                let Some(logical) = grid.bbox(cell, start, end) else {
                    continue;
                };
                let (first, last) = extent[&id];
                cards.push(Card {
                    id,
                    cell: cell_index,
                    bx: lane_box(&logical, lane, lanes),
                    lane,
                    lanes,
                    outer: [unit as i32 == first, unit as i32 == last],
                });
            }
        }
        cards.truncate(CARD_POOL);
        cards
    }

    fn month_cards(&self, ids: &[u32]) -> Vec<Card> {
        let Some(first) = self.first_day() else {
            return Vec::new();
        };
        let mut days: BTreeMap<u16, Vec<(u32, usize)>> = BTreeMap::new();
        for &id in ids {
            let Some(entry) = self.appointment(id) else {
                continue;
            };
            for (cell_index, cell) in entry.cells.iter().enumerate() {
                let Ok(day) = u16::try_from(diff(first, cell.day, TimeUnit::Day)) else {
                    continue;
                };
                if day >= Month::days() {
                    continue;
                }
                let items = days.entry(day).or_default();
                if !items.iter().any(|(other, _)| *other == id) {
                    items.push((id, cell_index));
                }
            }
        }
        let mut cards = Vec::new();
        for (day, mut items) in days {
            items.sort_unstable_by_key(|(id, _)| *id);
            for (row, (id, cell)) in (0..Month::ROWS).zip(items) {
                let Some(bx) = Month::bbox(day, Some(row)) else {
                    continue;
                };
                cards.push(Card { id, cell, bx, lane: 0, lanes: 1, outer: [false; 2] });
            }
        }
        cards.truncate(CARD_POOL);
        cards
    }

    fn band_list(&self) -> Vec<Band> {
        if !self.month() {
            return Vec::new();
        }
        let Some(first) = self.first_day() else {
            return Vec::new();
        };
        (0..Month::days())
            .filter_map(|day| {
                let bx = Month::bbox(day, None)?;
                Some(Band {
                    kind: BandKind::Date(add(first, Length::new(TimeUnit::Day, u64::from(day)))?),
                    bx,
                })
            })
            .collect()
    }

    fn band_commands(&self) -> Vec<Command> {
        let bands = if self.loaded() { self.band_list() } else { Vec::new() };
        let boxes: Vec<BBox<2>> = bands.iter().map(|band| band.bx).collect();
        let resolved = self.rectgrid.box_as_px(&boxes);
        let mut commands = Vec::new();
        let mut placed = Vec::new();
        for ((band, px), n) in bands.iter().zip(resolved).zip(1u16..) {
            let [Ok((x, width)), Ok((y, height))] = px else {
                continue;
            };
            placed.push(*band);
            commands.push(Command::RemoveAttribute {
                id:        Target::Band(n).to_dom(),
                attribute: Attribute::Hidden,
            });
            commands.push(style(
                Target::Band(n).to_dom(),
                StyleProperty::Translate,
                StyleValue::List(vec![rem(x.get(), self.rem_in_px), rem(y.get(), self.rem_in_px)]),
            ));
            commands.push(style(
                Target::Band(n).to_dom(),
                StyleProperty::Width,
                rem(width.get(), self.rem_in_px),
            ));
            commands.push(style(
                Target::Band(n).to_dom(),
                StyleProperty::Height,
                rem(height.get(), self.rem_in_px),
            ));
            let BandKind::Date(day) = band.kind;
            let scope = if day.get::<time::Day>().0.value() == 1 {
                MONTH_DAY
            } else {
                (TimeUnit::Day, TimeUnit::Day)
            };
            let label = display(day, self.language, scope, Format::WithoutYoubi);
            let current = day == self.today;
            commands.push(Command::SetText { id: Target::BandLabel(n).to_dom(), value: label });
            commands.push(if current {
                Command::SetAttribute {
                    id:        Target::Band(n).to_dom(),
                    attribute: Attribute::AriaCurrent,
                    value:     String::from("date"),
                }
            } else {
                Command::RemoveAttribute {
                    id:        Target::Band(n).to_dom(),
                    attribute: Attribute::AriaCurrent,
                }
            });
        }
        let shown = self.bands.borrow().len() as u16;
        for n in placed.len() as u16 + 1..=shown {
            commands.push(Command::SetAttribute {
                id:        Target::Band(n).to_dom(),
                attribute: Attribute::Hidden,
                value:     String::new(),
            });
        }
        *self.bands.borrow_mut() = placed;
        commands
    }

    pub fn band_hit(&self, point: [Px; 2]) -> Option<BandKind> {
        let bands = self.bands.borrow();
        let boxes: Vec<BBox<2>> = bands.iter().map(|band| band.bx).collect();
        let index = self.rectgrid.hit_test(point, &boxes, None)?;
        bands.get(index).map(|band| band.kind)
    }

    fn card_commands(&self) -> Vec<Command> {
        let ids = self.appointment_ids();
        let (statuses, types) = (self.tags(Parent::Status), self.tags(Parent::Type));
        let cards = if self.month() {
            self.month_cards(&ids)
        } else {
            self.visible_cards(&ids, &self.tags(Parent::Location))
        };
        let boxes: Vec<BBox<2>> = cards.iter().map(|card| card.bx).collect();
        let resolved = self.rectgrid.box_as_px(&boxes);
        let mut commands = Vec::new();
        let mut placed: Vec<Placed> = Vec::new();
        for ((card, px), n) in cards.iter().zip(resolved).zip(1u16..) {
            let [Ok((x, width)), Ok((y, height))] = px else {
                continue;
            };
            placed.push(Placed {
                id:    card.id,
                cell:  card.cell,
                base:  [x.get(), y.get()],
                bx:    card.bx,
                lane:  card.lane,
                lanes: card.lanes,
                outer: card.outer,
            });
            let Some(entry) = self.appointment(card.id) else {
                continue;
            };
            let (start, end) = (entry.start, entry.end);
            let status = statuses
                .iter()
                .find(|s| s.head.get::<Identifier>() == entry.status)
                .map(|t| t.title.clone())
                .unwrap_or_default();
            let r#type = types
                .iter()
                .find(|t| entry.types.first() == Some(&t.head.get::<Identifier>()))
                .map(|t| t.title.clone())
                .unwrap_or_default();
            commands.push(Command::RemoveAttribute {
                id:        Target::Card(n).to_dom(),
                attribute: Attribute::Hidden,
            });
            commands.push(style(
                Target::Card(n).to_dom(),
                StyleProperty::Translate,
                StyleValue::List(vec![rem(x.get(), self.rem_in_px), rem(y.get(), self.rem_in_px)]),
            ));
            commands.push(style(
                Target::Card(n).to_dom(),
                StyleProperty::Width,
                rem(width.get(), self.rem_in_px),
            ));
            commands.push(style(
                Target::Card(n).to_dom(),
                StyleProperty::Height,
                rem(height.get(), self.rem_in_px),
            ));
            for (id, value) in [
                (Target::CardPart(n, CardPart::Status).to_dom(), status),
                (
                    Target::CardPart(n, CardPart::Time).to_dom(),
                    format!(
                        "{}–{}",
                        add(self.base, start).map_or_else(String::new, |stamp| display(
                            stamp,
                            self.language,
                            HOUR_MINUTE,
                            Format::Iso
                        )),
                        add(self.base, end).map_or_else(String::new, |stamp| display(
                            stamp,
                            self.language,
                            HOUR_MINUTE,
                            Format::Iso
                        ))
                    ),
                ),
                (Target::CardPart(n, CardPart::Title).to_dom(), entry.title.clone()),
                (Target::CardPart(n, CardPart::Type).to_dom(), r#type),
                (Target::CardPart(n, CardPart::Note).to_dom(), entry.note.clone()),
            ] {
                commands.push(Command::SetText { id, value });
            }
        }
        let shown = self.placed.borrow().len() as u16;
        for n in placed.len() as u16 + 1..=shown {
            commands.push(Command::SetAttribute {
                id:        Target::Card(n).to_dom(),
                attribute: Attribute::Hidden,
                value:     String::new(),
            });
        }
        *self.placed.borrow_mut() = placed;
        commands
    }

    fn mark_dirty(&mut self) -> Vec<Command> {
        if self.preservation.saved() {
            self.preservation.mark(Persistence::Unsaved)
        } else {
            vec![]
        }
    }

    fn import_commands(&mut self, body: &[u8]) -> Result<Vec<Command>, CalendarError> {
        let Some(store) = self.store.as_mut() else {
            return Ok(vec![]);
        };
        let replaced: Vec<u32> = store.range(0, u32::MAX).map(|(id, _)| id).collect();
        calendar::import(store, body)?;
        for id in replaced {
            store.delete(id);
        }
        Ok(self.preservation.mark(Persistence::Unsaved))
    }

    fn persist(&mut self, id: u32, mut entry: Record<Appointment>) {
        if let Some(store) = self.store.as_mut() {
            entry.head.touch(self.now_in_ms);
            store.encode(id, &entry);
        }
    }

    fn save_commands(&mut self) -> (Vec<Event>, Vec<Command>) {
        let Some(store) = self.store.as_mut() else {
            return (vec![], vec![]);
        };
        if let Err(error) = store.save() {
            let (events, mut commands) = store::failed(self.id, error);
            commands.extend(self.preservation.mark(Persistence::Unsaved));
            return (events, commands);
        }
        (vec![], self.preservation.mark(Persistence::Stored))
    }

    pub fn discard_commands(&mut self) -> (Vec<Event>, Vec<Command>) {
        let Some(store) = self.store.as_mut() else {
            return (vec![], vec![]);
        };
        if let Err(error) = store.discard() {
            return store::failed(self.id, error);
        }
        let locations = self.count_locations();
        let mut commands = Vec::new();
        if locations != self.locations {
            self.locations = locations;
            self.fit_rectgrid();
            commands.extend(self.view_commands());
        }
        commands.extend(self.band_commands());
        commands.extend(self.card_commands());
        commands.extend(self.preservation.mark(Persistence::Stored));
        (vec![], commands)
    }

    pub fn dirty(&self) -> bool {
        !self.preservation.saved()
    }

    fn header_commands(&self) -> Vec<Command> {
        let mut commands: Vec<Command> = AXES
            .iter()
            .map(|&axis| Command::SetText {
                id:    Target::AxisName(axis).to_dom(),
                value: axis.display(self.language).into(),
            })
            .collect();
        let today = Target::Step(StepButton::Today);
        commands.extend(
            today
                .display(self.language)
                .map(|value| Command::SetText { id: today.to_dom(), value: value.into() }),
        );
        commands.extend(Authentication::list().iter().map(|&authentication| Command::SetText {
            id:    authentication.to_name::<{ Dialog::Authentication.number()[0] }>(),
            value: authentication.display(self.language).into(),
        }));
        commands
    }

    fn date_commands(&self) -> Vec<Command> {
        let Some(first) = self.first_day() else {
            return Vec::new();
        };
        let days = self.axis.days();
        let mut commands: Vec<Command> = (1..=days)
            .map(|n| Command::SetText {
                id:    Target::DayTitle(n).to_dom(),
                value: add(first, Length::new(TimeUnit::Day, u64::from(n - 1))).map_or_else(
                    String::new,
                    |day| {
                        if self.month() {
                            String::from(youbi(day).display(self.language))
                        } else {
                            display(day, self.language, MONTH_DAY, Format::WithYoubi)
                        }
                    },
                ),
            })
            .collect();
        let value =
            display(first, self.language, (TimeUnit::Day, TimeUnit::Day), Format::WithoutYoubi);
        commands.push(Command::SetText { id: Target::Title.to_dom(), value });
        if self.month() {
            commands.extend(self.axis_commands());
        }
        commands.extend(self.band_commands());
        commands.extend(self.card_commands());
        commands
    }

    fn grid(&self) -> Grid {
        Grid::new(self.axis.days(), self.locations, self.clock)
    }

    fn heading(&self) -> Grid {
        Grid::new(Day::Week.days(), self.locations, self.clock)
    }

    fn count_locations(&self) -> u16 {
        (self.tags(Parent::Location).len() as u16).min(AXIS_ELEMENT_MAX_COUNTS[1])
    }

    fn day_offset(&self, day: Stamp) -> i32 {
        diff(self.base, day, TimeUnit::Day) as i32
    }

    fn columns(&self) -> u16 {
        if self.month() { Day::Week.days() } else { self.grid().columns() }
    }

    fn month(&self) -> bool {
        self.axis == Axis::Month
    }

    fn first_day(&self) -> Option<Stamp> {
        if self.month() {
            sub(self.base, Length::new(TimeUnit::Day, youbi(self.base) as u64 - 1))
        } else {
            Some(self.base)
        }
    }

    fn fit_rectgrid(&mut self) {
        let _ = self.rectgrid.set_definition(
            IncrementFunction::Scale(column_in_px(
                self.viewport_width_in_px,
                self.columns(),
                self.rem_in_px,
            )),
            0,
        );
        let _ = self
            .rectgrid
            .set_definition(IncrementFunction::Scale(self.row_in_rem * self.rem_in_px), 1);
    }

    fn change_axis(&mut self, axis: Axis) -> Vec<Command> {
        if axis == self.axis {
            return vec![];
        }
        self.axis = axis;
        self.fit_rectgrid();
        self.view_commands()
    }

    fn row_commands(&self) -> Vec<Command> {
        let rem = stringify(&RowInRem(self.row_in_rem));
        let count = if self.month() { Month::count() } else { self.clock.count() };
        let rows_per_rule = if self.month() { 1 } else { self.clock.units_per_hour() };
        let rule = stringify(&RowInRem(self.row_in_rem * rows_per_rule as f64));
        let axis = format!("var(--head-height) repeat({count}, {rem}rem)");
        vec![
            style(
                Target::BandList.to_dom(),
                StyleProperty::Background,
                StyleValue::Text(format!(
                    "repeating-linear-gradient(to bottom, rgb(from var(--color-paper-mix) r g b) 0, rgb(from var(--color-paper-mix) r g b) 1px, transparent 1px, transparent {rule}rem)"
                )),
            ),
            style(
                Target::TimeAxis.to_dom(),
                StyleProperty::GridTemplateRows,
                StyleValue::Text(axis),
            ),
            style(
                Target::Surface.to_dom(),
                StyleProperty::GridTemplateRows,
                StyleValue::Text(format!(
                    "var(--head-title) var(--head-location) calc({rem}rem * {count})"
                )),
            ),
        ]
    }

    fn axis_commands(&self) -> Vec<Command> {
        let Some(first) = self.first_day() else {
            return Vec::new();
        };
        let mut commands = Vec::new();
        for row in 0..self.clock.count() {
            let value = if self.month() {
                match Month::locate([0, row as i32]) {
                    Some((day, None)) => add(first, Length::new(TimeUnit::Day, u64::from(day)))
                        .map_or_else(String::new, |day| {
                            display(day, self.language, MONTH_DAY, Format::WithoutYoubi)
                        }),
                    _ => String::new(),
                }
            } else {
                self.clock
                    .time(f64::from(row))
                    .and_then(|time| add(first, time))
                    .map_or_else(String::new, |stamp| {
                        display(stamp, self.language, HOUR_MINUTE, Format::Iso)
                    })
            };
            for side in 1..=2 {
                commands.push(Command::SetText {
                    id:    Target::AxisLabel(side, row + 2).to_dom(),
                    value: value.clone(),
                });
            }
        }
        commands
    }

    fn view_commands(&self) -> Vec<Command> {
        let days = self.axis.days();
        let columns = self.columns();
        let mut commands = vec![
            style(
                Target::Surface.to_dom(),
                StyleProperty::GridTemplateColumns,
                StyleValue::Text(format!("repeat({columns}, minmax(var(--column-width), 1fr))")),
            ),
            style(
                Target::DayList.to_dom(),
                StyleProperty::GridTemplateColumns,
                StyleValue::Text(format!("repeat({days}, 1fr)")),
            ),
        ];
        commands.extend(DAY_LIST.show(days));
        commands.extend(self.date_commands());
        let locations = self.tags(Parent::Location);
        commands.extend(LOCATION_LIST.show(if self.month() { 0 } else { columns }));
        for n in 1..=AXIS_ELEMENT_MAX_COUNTS[0] * AXIS_ELEMENT_MAX_COUNTS[1] {
            commands.push(self.location_text(&locations, n));
        }
        for axis in AXES {
            commands.push(if axis == self.axis {
                Command::SetAttribute {
                    id:        Target::Axis(axis).to_dom(),
                    attribute: Attribute::Checked,
                    value:     String::new(),
                }
            } else {
                Command::RemoveAttribute {
                    id:        Target::Axis(axis).to_dom(),
                    attribute: Attribute::Checked,
                }
            });
        }
        if !self.month() {
            commands.extend(self.axis_commands());
        }
        commands.extend(self.row_commands());
        commands
    }
}

impl<S: Mount> Handler<S> {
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
        let id = Target::Unlock.to_dom();
        if self.keyring.is_unlocked() {
            Command::SetAttribute { id, attribute: Attribute::Checked, value: String::new() }
        } else {
            Command::RemoveAttribute { id, attribute: Attribute::Checked }
        }
    }

    fn submit_unlock(&mut self, value: &str) -> Vec<Command> {
        let unlocked = match self.unlock(&Form::from(value)) {
            Ok(unlocked) => unlocked,
            Err(error) => return vec![Command::Error { error }],
        };
        let mut commands = self.close_dialog();
        commands.push(self.draw_lock());
        commands.extend(unlocked);
        commands
    }
}

impl<S: Mount> event::Handler for Handler<S> {
    type Store = S;

    async fn ready(
        viewport_width_in_px: f64,
        _viewport_height_in_px: f64,
        rem_in_px: f64,
        now_in_ms: u64,
        timezone_offset_minutes: i32,
        color_scheme: ColorScheme,
        _query: String,
    ) -> Self {
        let utc = from_unix_timestamp_in_ms(now_in_ms as i64, Zone::ZERO);
        let offset =
            Length::new(TimeUnit::Minute, u64::from(timezone_offset_minutes.unsigned_abs()));
        let local = if timezone_offset_minutes < 0 { sub(utc, offset) } else { add(utc, offset) }
            .unwrap_or(utc);
        let mut today = local;
        today.set(time::Hour::ZERO);
        today.set(time::Minute::ZERO);
        today.set(time::Second::ZERO);
        today.set(time::Centisecond::ZERO);
        today.set(time::IsUtc::ZERO);
        let mut handler = Self::new(viewport_width_in_px, today, rem_in_px);
        handler.now_in_ms = now_in_ms;
        handler.color_scheme = color_scheme;
        let opened = match Self::find(STORE).await {
            Ok(id) => {
                handler.id = id;
                store::open::<S>(id).await
            }
            Err(error) => Err(error),
        };
        match opened {
            Ok(opened) => handler.attach(opened),
            Err(error) => handler.startup.push(Error::FileStore(error)),
        }
        handler
    }

    fn close(&self) -> Vec<Command> {
        if let Some(store) = &self.store {
            store.close();
        }
        vec![]
    }

    fn initial_draw(&mut self) -> (Vec<Event>, Vec<Command>) {
        let mut commands = self.view_commands();
        commands.extend(self.header_commands());
        commands.push(self.draw_lock());
        commands.extend(object::Appearance::<
            { Header::Appearance.number()[0] },
            { Header::Appearance.number()[1] },
        >::draw(self.color_scheme));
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
        let (events, occupancy) = store::startup(self.id, &self.startup);
        commands.extend(occupancy);
        let failed = !self.startup.is_empty() || self.damaged.is_some();
        commands.extend(self.startup.drain(..).map(|error| Command::Error { error }));
        commands.extend(self.damaged_commands());
        if !failed {
            commands.extend(self.load_commands());
        }
        commands.push(Command::RemoveAttribute {
            id:        Target::Body.to_dom(),
            attribute: Attribute::Hidden,
        });
        (events, commands)
    }

    fn process_element(&mut self, event: &ElementEvent) -> (Vec<Event>, Vec<Command>) {
        let target = Target::from_dom(&event.id);
        match event.event_type {
            EventType::Click => {
                target.map_or((vec![], vec![]), |target| self.click_control(target))
            }
            EventType::ContextMenu => (vec![], vec![]),
            EventType::Input if target == Some(Target::Zoom) => (vec![], self.zoom(&event.value)),
            EventType::Change
                if event.id == Preservation::<{ Header::Preservation.number()[0] }>::to_dom() =>
            {
                self.save_commands()
            }
            EventType::Change => match target {
                Some(Target::Axis(axis)) => (vec![], self.change_axis(axis)),
                Some(Target::Import) => (vec![], vec![self.read.start(Target::Import.to_dom())]),
                Some(Target::Unlock) => (vec![], self.toggle_lock()),
                Some(Target::AppearanceOption(c)) => {
                    self.color_scheme = c;
                    (
                        vec![],
                        object::Appearance::<
                            { Header::Appearance.number()[0] },
                            { Header::Appearance.number()[1] },
                        >::draw(c),
                    )
                }
                _ => (vec![], vec![]),
            },
            EventType::Close if target == Some(Target::Dialog) => (vec![], self.reset_dialog()),
            EventType::Submit if target == Some(Target::Form) => match self.dialog {
                Some(object::Dialog::Authentication) => (vec![], self.submit_unlock(&event.value)),
                _ => (vec![], self.submit(&event.value)),
            },
            EventType::Scroll => {
                if target == Some(Target::Surface) {
                    self.scroll_x_in_px = event.client_x;
                }
                (vec![], vec![])
            }
            _ => (vec![], vec![]),
        }
    }

    fn process_gesture(
        &mut self,
        gesture: &Gesture,
        pointer: &Pointer,
    ) -> (Vec<Event>, Vec<Command>) {
        let origin = pointer.origin();
        match gesture {
            Gesture::Drag { x, y } => {
                if self.drag.is_none()
                    && self.create.is_none()
                    && let Some(origin) = origin
                {
                    self.press(origin);
                }
                (vec![], self.drag(*x, *y))
            }
            Gesture::Tap => (vec![], origin.map_or_else(Vec::new, |origin| self.tap(origin))),
            Gesture::DragEnd => {
                let (x, y) = pointer.current();
                (vec![], self.drag_end([x, y], origin))
            }
            Gesture::DragCancel => (vec![], self.drag_cancel()),
            _ => (vec![], vec![]),
        }
    }

    fn process_resize(
        &mut self,
        width_in_px: f64,
        _height_in_px: f64,
    ) -> (Vec<Event>, Vec<Command>) {
        self.viewport_width_in_px = width_in_px;
        self.fit_rectgrid();
        let mut commands = self.band_commands();
        commands.extend(self.card_commands());
        (vec![], commands)
    }

    fn process_file(&mut self, request: u32, event: FileEvent) -> (Vec<Event>, Vec<Command>) {
        let bytes = match self.read.process(Target::Import.to_dom(), request, event) {
            file::Progress::Pending(commands) => return (vec![], commands),
            file::Progress::Complete(bytes) => bytes,
            file::Progress::Unreadable => return (vec![], self.toast.show(UNREADABLE)),
        };
        let mut commands = match self.import_commands(&bytes) {
            Ok(commands) => commands,
            Err(error) => return (vec![], self.toast.show(notice(&error))),
        };
        self.locations = self.count_locations();
        self.fit_rectgrid();
        commands.extend(self.view_commands());
        commands.extend(self.option_commands());
        (vec![], commands)
    }

    fn process_lost(&mut self) -> (Vec<Event>, Vec<Command>) {
        self.lost = store::lost(&mut self.store);
        (vec![], vec![])
    }

    fn process_opened(&mut self, opened: Opened<S>) -> (Vec<Event>, Vec<Command>) {
        let (events, mut commands) = store::opened(&mut self.store, &mut self.lost, opened);
        if !self.attached
            && let Some(store) = self.store.take()
        {
            self.attach(store);
            commands.extend(self.startup.drain(..).map(|error| Command::Error { error }));
            commands.extend(self.damaged_commands());
            commands.extend(self.load_commands());
        }
        (events, commands)
    }

    fn keyring(&mut self) -> &mut Keyring {
        &mut self.keyring
    }
}

fn column_of(locations: &[Record<Tag>], spatial: Spatial) -> Option<usize> {
    locations.iter().position(|location| Spatial(location.head.get()) == spatial)
}

fn shift_cells(
    locations: &[Record<Tag>],
    cells: &[Cell],
    day: Stamp,
    location: usize,
) -> Result<Vec<Cell>, &'static str> {
    let first = cells.first().ok_or("予約がありません")?;
    let target = locations.get(location).ok_or("場所が不正です")?.head.get();
    let Some(origin) = column_of(locations, first.spatial) else {
        return Ok(vec![Cell { day, spatial: Spatial(target) }]);
    };
    let day_delta = diff(first.day, day, TimeUnit::Day);
    let location_delta = location as i32 - origin as i32;
    cells
        .iter()
        .map(|cell| {
            let position = column_of(locations, cell.spatial).ok_or("場所が不正です")?;
            let index =
                usize::try_from(position as i32 + location_delta).map_err(|_| "範囲外です")?;
            let moved = locations.get(index).ok_or("範囲外です")?.head.get();
            let day = shift(cell.day, TimeUnit::Day, day_delta).ok_or("範囲外です")?;
            Ok(Cell { day, spatial: Spatial(moved) })
        })
        .collect()
}

fn decode_form(
    value: &str,
    clock: &Clock,
    locations: &[Record<Tag>],
    statuses: &[Record<Tag>],
    types: &[Record<Tag>],
) -> Result<Appointment, &'static str> {
    let pairs = parse_url_search_params(value);
    let read = |name: String| {
        pairs
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.clone())
            .ok_or("入力を読み取れません")
    };
    let field = |field: Field| match field.separator() {
        None => read(format!("{}", field.number())),
        Some(separator) => field
            .parts()
            .iter()
            .map(|part| read(part.name(field)))
            .collect::<Result<Vec<_>, _>>()
            .map(|texts| texts.join(&String::from(separator))),
    };
    let [title, r#type, status, date, location, start, end, note] = [
        Field::Title,
        Field::Type,
        Field::Status,
        Field::Date,
        Field::Spatial,
        Field::Start,
        Field::End,
        Field::Note,
    ]
    .map(field);
    let (title, r#type, status, date) = (title?, r#type?, status?, date?);
    let (location, start, end, note) = (location?, start?, end?, note?);
    let day = parse_date(&date).map_err(|_| "日付が不正です")?;
    let start = parse_time(&start).map_err(|_| "開始時刻が不正です")?;
    let end = parse_time(&end).map_err(|_| "終了時刻が不正です")?;
    if start >= end || start < clock.start() || end > clock.end() {
        return Err("時間帯が不正です");
    }
    let location = option_position(locations, &location).ok_or("場所が不正です")?;
    let status = option_position(statuses, &status).ok_or("状態が不正です")?;
    let r#type = option_position(types, &r#type).ok_or("種別が不正です")?;
    let cell = Cell { day, spatial: Spatial(locations[location].head.get()) };
    let (r#type, status) = (types[r#type].head.get(), statuses[status].head.get());
    Ok(Appointment::new(&[cell], start, end, &title, &[r#type], status, &note))
}

fn value_commands(field: Field, value: &str) -> Vec<Command> {
    let texts: Vec<&str> = match field.separator() {
        None => Vec::from([value]),
        Some(separator) => value.split(separator).collect(),
    };
    field
        .controls()
        .into_iter()
        .zip(texts)
        .map(|(target, text)| Command::SetValue {
            id:    target.to_dom(),
            value: String::from(text),
        })
        .collect()
}

fn option_value<T>(items: &[T], selected: impl Fn(&T) -> bool) -> String {
    items.iter().position(selected).map_or_else(String::new, |index| format!("{}", index + 1))
}

fn option_position<T>(items: &[T], value: &str) -> Option<usize> {
    let index = value.parse::<usize>().ok()?.checked_sub(1)?;
    (index < items.len()).then_some(index)
}

fn column_in_px(viewport_width_in_px: f64, columns: u16, rem_in_px: f64) -> f64 {
    let visible = viewport_width_in_px - 2.0 * AXIS_IN_REM * rem_in_px;
    (visible / f64::from(columns.max(1))).max(COLUMN_MIN_IN_REM * rem_in_px)
}

fn rem(length_in_px: f64, rem_in_px: f64) -> StyleValue {
    StyleValue::Length((length_in_px / rem_in_px) as f32, Unit::Rem)
}

fn style(id: Id, property: StyleProperty, value: StyleValue) -> Command {
    Command::SetStyle { id, property, value }
}

fn corner_cursor(corner: Corner) -> Option<Keyword> {
    match corner {
        [Some(x), Some(y)] => Some(if x == y { Keyword::NwseResize } else { Keyword::NeswResize }),
        [Some(_), None] => Some(Keyword::EwResize),
        [None, Some(_)] => Some(Keyword::NsResize),
        [None, None] => None,
    }
}

impl<S: FileStore> Handler<S> {
    fn damaged_commands(&mut self) -> Vec<Command> {
        match self.damaged.take() {
            Some(error) => self.toast.show(notice(&error)),
            None => vec![],
        }
    }
}

fn notice(error: &CalendarError) -> &'static str {
    match error {
        CalendarError::Json(_) | CalendarError::Missing(_) | CalendarError::Shape(_) => UNREADABLE,
        CalendarError::Value { .. } => "データに不正な値があります",
        CalendarError::Kind(_) | CalendarError::Object(_) => "保存データが壊れています",
    }
}

#[cfg(test)]
mod tests {
    use alloc::{format, vec::Vec};
    use std::{fs, thread_local};

    use super::*;
    use crate::{
        En, Rng, block_on,
        event::gesture::Thresholds,
        file_store::{FileStoreError, MemoryHandles, MemoryStore, cases::FaultInjector},
        host::{Flags, FnName, KeyName, states},
        time::pack,
    };

    const VIEWPORT: f64 = 1500.0;
    const REM: f64 = 16.0;
    const AXIS_PX: f64 = AXIS_IN_REM * REM;
    const HEAD_PX: f64 = HEAD_IN_REM * REM;
    const COLUMN_MIN_PX: f64 = COLUMN_MIN_IN_REM * REM;
    const ROW_PX: f64 = ROW_IN_REM * REM;
    const GRAB_X: f64 = 40.0;
    const GRAB_Y: f64 = 40.0;

    fn after(day: Stamp, n: i64) -> Stamp {
        shift(day, TimeUnit::Day, n).unwrap()
    }

    fn today() -> Stamp {
        pack(0, 0, 0, 0, 2, 10, 2026, 0, 0)
    }

    fn at(minutes: u32) -> Length {
        Length::new(TimeUnit::Minute, u64::from(minutes))
    }

    #[test]
    fn ready_follows_the_local_date() {
        let new_millennium = 946_684_800_000;
        for (now, offset, expected) in [
            (new_millennium, 0, (2000, 1, 1)),
            (new_millennium, 540, (2000, 1, 1)),
            (new_millennium, -1, (1999, 12, 31)),
            (new_millennium + 899 * 60_000, 540, (2000, 1, 1)),
            (new_millennium + 900 * 60_000, 540, (2000, 1, 2)),
        ] {
            let handler = block_on(Handler::<MemoryStore>::ready(
                VIEWPORT,
                0.0,
                REM,
                now,
                offset,
                ColorScheme::Light,
                String::new(),
            ));
            let (year, month, day) = expected;
            assert_eq!(handler.base(), pack(0, 0, 0, 0, day, month, year, 0, 0), "{now} {offset}");
        }
    }
    const ROOT: (f64, f64) = (0.0, 40.0);

    fn element_event(event_type: EventType, id: Id, x: f64, y: f64) -> ElementEvent {
        ElementEvent {
            event_type,
            id,
            key: KeyName::Other,
            flags: Flags::ZERO,
            value: String::new(),
            client_x: x,
            client_y: y,
            local_x: x - ROOT.0,
            local_y: y - ROOT.1,
            time_stamp: 0.0,
            pointer_id: 0,
        }
    }

    fn grid_template(commands: &[Command], property: StyleProperty) -> Vec<(Id, String)> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::SetStyle { id, property: p, value: StyleValue::Text(text) }
                    if *p == property =>
                {
                    Some((id.clone(), text.clone()))
                }
                _ => None,
            })
            .collect()
    }

    fn week_grid(columns: u32, days: u32) -> Vec<(Id, String)> {
        vec![
            (
                Target::Surface.to_dom(),
                format!("repeat({columns}, minmax(var(--column-width), 1fr))"),
            ),
            (Target::DayList.to_dom(), format!("repeat({days}, 1fr)")),
        ]
    }

    fn target_states(commands: &[Command], attribute: Attribute) -> Vec<(Target, bool)> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::SetAttribute { id, attribute: a, .. } if *a == attribute => {
                    Some((Target::from_dom(id).unwrap(), true))
                }
                Command::RemoveAttribute { id, attribute: a } if *a == attribute => {
                    Some((Target::from_dom(id).unwrap(), false))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn initial_draw_sets_week_geometry() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        load(&mut handler, vec![]);
        let (_, commands) = handler.initial_draw();
        assert_eq!(grid_template(&commands, StyleProperty::GridTemplateColumns), week_grid(28, 7));
        assert_eq!(
            target_states(&commands, Attribute::Hidden)
                .into_iter()
                .filter_map(|(target, hidden)| hidden.then_some(target))
                .collect::<Vec<_>>(),
            Vec::<Target>::new()
        );
        assert!(matches!(commands.last(),
            Some(Command::RemoveAttribute { id, attribute: Attribute::Hidden })
                if *id == Target::Body.to_dom()));
    }

    #[test]
    fn view_radio_switches_days_columns_and_hides_the_rest() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        load(&mut handler, vec![]);
        let commands = process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Day(Day::ThreeDays)).to_dom(),
            "",
        )
        .1;
        assert_eq!(handler.axis(), Axis::Day(Day::ThreeDays));
        assert_eq!(grid_template(&commands, StyleProperty::GridTemplateColumns), week_grid(12, 3));
        assert_eq!(
            target_states(&commands, Attribute::Hidden)
                .into_iter()
                .filter_map(|(target, hidden)| hidden.then_some(target))
                .collect::<Vec<_>>(),
            (4..=7).map(Target::Day).chain((13..=28).map(Target::Location)).collect::<Vec<_>>()
        );
        let checked: Vec<Id> = commands
            .iter()
            .filter_map(|command| match command {
                Command::SetAttribute { id, attribute: Attribute::Checked, .. } => Some(id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(checked, [Target::Axis(Axis::Day(Day::ThreeDays)).to_dom()]);

        let commands = process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        )
        .1;
        assert_eq!(handler.axis(), Axis::Day(Day::Day));
        assert_eq!(grid_template(&commands, StyleProperty::GridTemplateColumns), week_grid(4, 1));
        assert_eq!(
            target_states(&commands, Attribute::Hidden)
                .into_iter()
                .filter_map(|(target, hidden)| hidden.then_some(target))
                .collect::<Vec<_>>(),
            (2..=7).map(Target::Day).chain((5..=28).map(Target::Location)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn view_radio_for_the_current_view_or_a_click_emits_nothing() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        assert!(
            process_element(
                &mut handler,
                EventType::Change,
                Target::Axis(Axis::Day(Day::Week)).to_dom(),
                ""
            )
            .1
            .is_empty()
        );
        assert!(
            process_element(
                &mut handler,
                EventType::Click,
                Target::Axis(Axis::Day(Day::Day)).to_dom(),
                ""
            )
            .1
            .is_empty()
        );
        assert_eq!(handler.axis(), Axis::Day(Day::Week));
    }

    #[test]
    fn cell_follows_column_width_of_the_view() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        load(&mut handler, vec![]);
        let x = AXIS_PX + COLUMN_MIN_PX * 5.0 + 1.0;
        let y = ROOT.1 + HEAD_PX + ROW_PX * 3.0 + 1.0;
        assert_eq!(handler.cell_at(ROOT, x, y), Some((1, 1, 3)));

        handler.change_axis(Axis::Day(Day::Day));
        let column_in_px = (VIEWPORT - 2.0 * AXIS_PX) / 4.0;
        let x = AXIS_PX + column_in_px * 3.0 + 1.0;
        assert_eq!(handler.cell_at(ROOT, x, y), Some((0, 3, 3)));
    }

    #[test]
    fn cell_outside_the_grid_is_none() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        assert_eq!(handler.cell_at(ROOT, AXIS_PX - 1.0, ROOT.1 + HEAD_PX + 1.0), None);
        assert_eq!(handler.cell_at(ROOT, AXIS_PX + 1.0, ROOT.1 + HEAD_PX - 1.0), None);
        let below = ROOT.1 + HEAD_PX + ROW_PX * CLOCK.count() as f64 + 1.0;
        assert_eq!(handler.cell_at(ROOT, AXIS_PX + 1.0, below), None);
    }

    #[test]
    fn cell_accounts_for_horizontal_scroll() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        load(&mut handler, vec![]);
        handler.scroll_x_in_px = COLUMN_MIN_PX * 4.0;
        let x = AXIS_PX + 1.0;
        let y = ROOT.1 + HEAD_PX + 1.0;
        assert_eq!(handler.cell_at(ROOT, x, y), Some((1, 0, 0)));
    }

    fn texts(commands: &[Command]) -> Vec<(Id, String)> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::SetText { id, value } => Some((id.clone(), value.clone())),
                _ => None,
            })
            .collect()
    }

    fn text_of(commands: &[Command], id: &Id) -> Option<String> {
        texts(commands).into_iter().rev().find(|(target, _)| target == id).map(|(_, value)| value)
    }

    fn attribute_of(commands: &[Command], id: &Id, attribute: Attribute) -> Option<String> {
        commands.iter().rev().find_map(|command| match command {
            Command::SetAttribute { id: target, attribute: a, value }
                if target == id && *a == attribute =>
            {
                Some(value.clone())
            }
            _ => None,
        })
    }

    fn process_element<S: Mount>(
        handler: &mut Handler<S>,
        event_type: EventType,
        id: Id,
        value: &str,
    ) -> (Vec<Event>, Vec<Command>) {
        let event = ElementEvent {
            value: String::from(value),
            ..element_event(event_type, id, 10.0, 10.0)
        };
        handler.process_element(&event)
    }

    thread_local! {
        static POINTER: RefCell<Pointer> = const { RefCell::new(Pointer::NONE) };
    }

    fn press_on(event: ElementEvent) {
        POINTER.with_borrow_mut(|pointer| {
            *pointer = Pointer::NONE;
            assert_eq!(pointer.track(&event, &Thresholds::MOUSE), None);
        });
    }

    fn process_gesture<S: Mount>(
        handler: &mut Handler<S>,
        gesture: Gesture,
    ) -> (Vec<Event>, Vec<Command>) {
        POINTER.with_borrow(|pointer| handler.process_gesture(&gesture, pointer))
    }

    #[test]
    fn initial_draw_titles_the_week_from_today() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        let (_, commands) = handler.initial_draw();
        assert_eq!(text_of(&commands, &Target::DayTitle(1).to_dom()).unwrap(), "10/2(金)");
        assert_eq!(text_of(&commands, &Target::DayTitle(7).to_dom()).unwrap(), "10/8(木)");
        assert_eq!(text_of(&commands, &Target::Title.to_dom()).unwrap(), "2");
    }

    #[test]
    fn initial_draw_tags_the_language() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        let (_, commands) = handler.initial_draw();
        assert!(text_of(&commands, &Target::LanguageOption(Language::Ja).to_dom()).is_some());
        assert_eq!(attribute_of(&commands, &Target::Html.to_dom(), Attribute::Lang).unwrap(), "ja");
        assert_eq!(
            attribute_of(
                &commands,
                &Target::LanguageOption(Language::list()[0]).to_dom(),
                Attribute::Lang
            )
            .unwrap(),
            "en-GB"
        );
        assert_eq!(
            text_of(&commands, &Target::LanguageOption(Language::list()[0]).to_dom()).unwrap(),
            "English"
        );
        assert_eq!(
            text_of(&commands, &Target::LanguageOption(Language::Ja).to_dom()).unwrap(),
            "日本語"
        );
    }

    #[test]
    fn the_header_texts_follow_the_language() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        let (_, commands) = handler.initial_draw();
        let text =
            |commands: &[Command], target: Target| text_of(commands, &target.to_dom()).unwrap();
        assert_eq!(text(&commands, Target::AxisName(Axis::Month)), "1ヶ月");
        assert_eq!(text(&commands, Target::AxisName(Axis::Day(Day::Day))), "1日");
        assert_eq!(text(&commands, Target::Step(StepButton::Today)), "本日");
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Target::LanguageOption(Language::En(En::Gb)).to_dom(),
            "",
        )
        .1;
        assert_eq!(text(&commands, Target::AxisName(Axis::Month)), "1 month");
        assert_eq!(text(&commands, Target::AxisName(Axis::Day(Day::Week))), "1 week");
        assert_eq!(text(&commands, Target::Step(StepButton::Today)), "Today");
    }

    #[test]
    fn choosing_a_language_tags_the_document_and_redraws_the_dates() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        let english = Language::En(En::Gb);
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Target::LanguageOption(english).to_dom(),
            "",
        )
        .1;
        assert!(text_of(&commands, &Target::LanguageOption(english).to_dom()).is_none());
        assert_eq!(
            attribute_of(&commands, &Target::Html.to_dom(), Attribute::Lang).unwrap(),
            "en-GB"
        );
        assert_eq!(text_of(&commands, &Target::DayTitle(1).to_dom()).unwrap(), "Fri 2 Oct");
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Target::LanguageOption(Language::Ja).to_dom(),
            "",
        )
        .1;
        assert_eq!(text_of(&commands, &Target::DayTitle(1).to_dom()).unwrap(), "10/2(金)");
    }

    #[test]
    fn step_buttons_move_the_base_and_today_returns() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        for (button, expected) in [
            (StepButton::NextPage, 7),
            (StepButton::PreviousPage, 0),
            (StepButton::Previous, -1),
            (StepButton::Next, 0),
            (StepButton::Next, 1),
        ] {
            process_element(&mut handler, EventType::Click, Target::Step(button).to_dom(), "");
            assert_eq!(diff(today(), handler.base(), TimeUnit::Day), expected);
        }
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Target::Step(StepButton::Today).to_dom(),
            "",
        )
        .1;
        assert_eq!(handler.base(), today());
        assert_eq!(text_of(&commands, &Target::DayTitle(1).to_dom()).unwrap(), "10/2(金)");
    }

    #[test]
    fn single_day_view_titles_one_date() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        );
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Target::Step(StepButton::Next).to_dom(),
            "",
        )
        .1;
        assert_eq!(text_of(&commands, &Target::Title.to_dom()).unwrap(), "3");
        assert_eq!(texts(&commands).len(), 2);
    }

    fn start<S: Mount>(handler: &mut Handler<S>) -> u32 {
        match handler.read.start(Target::Import.to_dom()) {
            Command::ReadFile { request, offset: 0, .. } => request,
            command => panic!("{command:?}"),
        }
    }

    fn read<S: Mount>(handler: &mut Handler<S>, bytes: &[u8]) -> (Vec<Event>, Vec<Command>) {
        let request = start(handler);
        let part = FileEvent::Part { size: bytes.len() as u32, bytes: bytes.to_vec() };
        handler.process_file(request, part)
    }

    fn read_sample<S: Mount>(handler: &mut Handler<S>) -> (Vec<Event>, Vec<Command>) {
        let sample =
            fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/reference/calendar.json")).unwrap();
        read(handler, &sample)
    }

    #[test]
    fn nothing_is_fetched_and_a_chosen_file_is_read() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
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
        let event = element_event(EventType::Change, Target::Import.to_dom(), 10.0, 10.0);
        let commands = handler.process_element(&event).1;
        assert!(matches!(
            commands.as_slice(),
            [Command::ReadFile { id, offset: 0, .. }] if *id == Target::Import.to_dom()
        ));
    }

    #[test]
    fn an_imported_calendar_replaces_the_store_unsaved_until_synced() {
        let (mut handler, disk) = with_store();
        let (_, commands) = read_sample(&mut handler);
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
        assert!(handler.dirty());
        assert!(MemoryStore::new(disk.clone()).unwrap().range(0, u32::MAX).next().is_none());
        read_sample(&mut handler);
        assert_eq!(appointments(&handler).len(), 1116);
        let (events, commands) = save_pressed(&mut handler);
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
        assert!(!handler.dirty());
        assert_eq!(
            store::list::<Appointment>(&MemoryStore::new(disk).unwrap()).unwrap().len(),
            1116
        );
    }

    #[test]
    fn an_imported_calendar_names_the_locations() {
        let (mut handler, _) = with_store();
        assert!(!handler.loaded());
        let (_, commands) = read_sample(&mut handler);
        assert_eq!(appointments(&handler).len(), 1116);
        assert_eq!(text_of(&commands, &Target::LocationName(1).to_dom()).unwrap(), "Studio 1");
        assert_eq!(text_of(&commands, &Target::LocationName(6).to_dom()).unwrap(), "Studio 2");
        assert_eq!(text_of(&commands, &Target::LocationName(28).to_dom()).unwrap(), "Studio 4");
    }

    #[test]
    fn view_change_keeps_loaded_location_names() {
        let (mut handler, _) = with_store();
        import_saved(&mut handler);
        let commands = process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        )
        .1;
        assert_eq!(text_of(&commands, &Target::LocationName(2).to_dom()).unwrap(), "Studio 2");
    }

    #[test]
    fn an_unreadable_file_keeps_nothing() {
        let (mut handler, _) = with_store();
        let request = start(&mut handler);
        let (_, commands) = handler.process_file(request, FileEvent::Unreadable);
        assert!(matches!(commands.as_slice(),
            [Command::SetText { value, .. }, Command::JsFn { name: FnName::ShowToast, .. }]
                if value == UNREADABLE));
        let (_, commands) = read(&mut handler, b"{");
        assert!(matches!(
            commands.as_slice(),
            [Command::SetText { .. }, Command::JsFn { name: FnName::ShowToast, .. }]
        ));
        assert!(!handler.loaded());
    }

    #[test]
    fn a_part_of_a_read_started_earlier_is_ignored() {
        let (mut handler, _) = with_store();
        let earlier = start(&mut handler);
        let request = start(&mut handler);
        let part = || FileEvent::Part { size: 1, bytes: b"{".to_vec() };
        assert!(handler.process_file(earlier, part()).1.is_empty());
        assert!(!handler.process_file(request, part()).1.is_empty());
        assert!(handler.process_file(request, part()).1.is_empty());
    }

    fn appointment(
        id: u32,
        cells: &[(Stamp, u128)],
        start: u32,
        end: u32,
    ) -> (u32, Record<Appointment>) {
        let cells: Vec<Cell> = cells
            .iter()
            .map(|(day, spatial)| Cell { day: *day, spatial: Spatial(identifier(*spatial)) })
            .collect();
        let appointment = Appointment::new(
            &cells,
            at(start),
            at(end),
            &format!("t{id}"),
            &[identifier(TYPE_IDENTIFIER)],
            identifier(STATUS_IDENTIFIER),
            "",
        );
        (id, Record::new(appointment))
    }
    const STATUS_KEY: u32 = 900;
    const TYPE_KEY: u32 = 901;
    const STATUS_IDENTIFIER: u128 = 900;
    const TYPE_IDENTIFIER: u128 = 901;

    fn appointments<S: Mount>(handler: &Handler<S>) -> Vec<Record<Appointment>> {
        handler.store.as_ref().and_then(|store| store::list(store).ok()).unwrap_or_default()
    }

    fn identifier(value: u128) -> Identifier {
        Identifier::from(value.to_le_bytes())
    }

    fn tag(parent: Parent, value: u128, title: &str) -> Record<Tag> {
        let mut record = Record::new(Tag::new(parent, 0, title));
        record.head.set(identifier(value));
        record
    }

    fn location(id: u32, title: &str) -> Record<Tag> {
        tag(Parent::Location, u128::from(id), title)
    }

    fn load(handler: &mut Handler<MemoryStore>, appointments: Vec<(u32, Record<Appointment>)>) {
        let mut backend =
            handler.store.take().unwrap_or_else(|| MemoryStore::new(MemoryHandles::new()).unwrap());
        let store = &mut backend;
        for id in 101..105u32 {
            store.encode(id, &location(id, &format!("Studio {}", id - 100)));
        }
        store.encode(STATUS_KEY, &tag(Parent::Status, STATUS_IDENTIFIER, "Completed"));
        store.encode(TYPE_KEY, &tag(Parent::Type, TYPE_IDENTIFIER, "Consultation"));
        for (id, entry) in &appointments {
            store.encode(*id, entry);
        }
        store.save().unwrap();
        handler.attach(backend);
    }

    fn card_box(commands: &[Command], n: u16) -> Option<(f32, f32, f32, f32)> {
        let length = |property: StyleProperty| {
            commands.iter().find_map(|command| match command {
                Command::SetStyle { id, property: p, value }
                    if *id == Target::Card(n).to_dom() && *p == property =>
                {
                    Some(value.clone())
                }
                _ => None,
            })
        };
        let px = |value: &StyleValue| match value {
            StyleValue::Length(value, Unit::Rem) => Some(*value * REM as f32),
            _ => None,
        };
        let StyleValue::List(translate) = length(StyleProperty::Translate)? else { return None };
        let [x, y] = translate.as_slice() else { return None };
        Some((
            px(x)?,
            px(y)?,
            px(&length(StyleProperty::Width)?)?,
            px(&length(StyleProperty::Height)?)?,
        ))
    }

    #[test]
    fn cards_are_placed_in_one_batch_inside_the_range() {
        let base = today();
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        load(
            &mut handler,
            vec![
                appointment(1, &[(base, 101)], 600, 660),
                appointment(2, &[(base, 101)], 630, 690),
                appointment(3, &[(after(base, 10), 101)], 600, 660),
                appointment(4, &[(after(base, 1), 102)], 480, 570),
                appointment(5, &[(after(base, -1), 101)], 600, 660),
                appointment(6, &[(base, 999)], 600, 660),
            ],
        );
        let commands = handler.card_commands();
        assert_eq!(
            target_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(target, hidden)| !hidden && matches!(target, Target::Card(_)))
                .count(),
            3
        );
        assert_eq!(card_box(&commands, 1), Some((0.0, 112.0, 40.0, 112.0)));
        assert_eq!(card_box(&commands, 2), Some((40.0, 168.0, 40.0, 112.0)));
        let (x, y, width, height) = card_box(&commands, 3).unwrap();
        assert_eq!((x, y, width, height), (400.0, 0.0, 80.0, 56.0));
        assert_eq!(
            text_of(&commands, &Target::CardPart(3, CardPart::Status).to_dom()).unwrap(),
            "Completed"
        );
        assert_eq!(
            text_of(&commands, &Target::CardPart(1, CardPart::Time).to_dom()).unwrap(),
            "10:00–11:00"
        );
        assert_eq!(
            text_of(&commands, &Target::CardPart(2, CardPart::Title).to_dom()).unwrap(),
            "t2"
        );
    }

    #[test]
    fn narrowing_the_range_hides_the_surplus_cards_once() {
        let base = today();
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        load(
            &mut handler,
            vec![
                appointment(1, &[(base, 101)], 600, 660),
                appointment(2, &[(after(base, 1), 101)], 600, 660),
                appointment(3, &[(after(base, 2), 101)], 600, 660),
            ],
        );
        assert_eq!(
            target_states(&handler.card_commands(), Attribute::Hidden)
                .iter()
                .filter(|(target, hidden)| !hidden && matches!(target, Target::Card(_)))
                .count(),
            3
        );
        let commands = process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        )
        .1;
        assert_eq!(
            target_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(target, hidden)| !hidden && matches!(target, Target::Card(_)))
                .count(),
            1
        );
        let hidden_cards: Vec<u16> = commands
            .iter()
            .filter_map(|command| match command {
                Command::SetAttribute { id, attribute: Attribute::Hidden, .. }
                    if id.0.len() == 4 && id.0[2].n == 4 =>
                {
                    Some(id.0[3].n)
                }
                _ => None,
            })
            .collect();
        assert_eq!(hidden_cards, [2, 3]);
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Target::Step(StepButton::Next).to_dom(),
            "",
        )
        .1;
        assert_eq!(
            target_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(target, hidden)| !hidden && matches!(target, Target::Card(_)))
                .count(),
            1
        );
        assert_eq!(
            text_of(&commands, &Target::CardPart(1, CardPart::Title).to_dom()).unwrap(),
            "t2"
        );
    }

    #[test]
    fn cards_follow_the_column_width_of_the_view() {
        let base = today();
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        load(&mut handler, vec![appointment(1, &[(base, 103)], 540, 600)]);
        let commands = process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        )
        .1;
        let column_in_px = (VIEWPORT - 2.0 * AXIS_PX) / 4.0;
        let (x, y, width, height) = card_box(&commands, 1).unwrap();
        assert_eq!(x, (column_in_px * 2.0) as f32);
        assert_eq!((y, height), (0.0, 112.0));
        assert_eq!(width, column_in_px as f32);
    }

    #[test]
    fn sample_week_places_every_visible_appointment() {
        let (mut handler, _) = with_store();
        let (_, commands) = read_sample(&mut handler);
        let expected = appointments(&handler)
            .iter()
            .flat_map(|a| a.cells.iter())
            .filter(|cell| (0..7).contains(&diff(today(), cell.day, TimeUnit::Day)))
            .count();
        assert!(expected > 0);
        assert_eq!(
            target_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(target, hidden)| !hidden && matches!(target, Target::Card(_)))
                .count(),
            expected
        );
    }

    #[test]
    fn resize_replaces_the_cards() {
        let base = today();
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        load(&mut handler, vec![appointment(1, &[(base, 101)], 600, 660)]);
        handler.card_commands();
        process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        );
        let (_, commands) = handler.process_resize(1000.0, 800.0);
        let column_in_px = (1000.0 - 2.0 * AXIS_PX) / 4.0;
        assert_eq!(card_box(&commands, 1).unwrap().2, column_in_px as f32);
    }

    #[test]
    fn the_column_axis_follows_the_locations_in_the_store() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        assert_eq!(handler.columns(), 0);
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        for id in 1..=2u32 {
            store.encode(id, &location(id, "r"));
        }
        store.save().unwrap();
        handler.attach(store);
        assert_eq!(handler.columns(), 14);
        let commands = handler.view_commands();
        assert!(commands.iter().any(|command| matches!(command,
            Command::SetStyle { value: StyleValue::Text(text), .. }
                if text == "repeat(14, minmax(var(--column-width), 1fr))")));
        let shown = |n| {
            commands.iter().any(|command| {
                matches!(command,
                Command::RemoveAttribute { id, attribute: Attribute::Hidden }
                    if *id == Target::Location(n).to_dom())
            })
        };
        assert!(shown(14) && !shown(15));
        process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        );
        assert_eq!(handler.columns(), 2);

        let store = handler.store.as_mut().unwrap();
        for id in 3..=9u32 {
            store.encode(id, &location(id, "r"));
        }
        let store = handler.store.take().unwrap();
        handler.attach(store);
        assert_eq!(handler.columns(), AXIS_ELEMENT_MAX_COUNTS[1]);
    }

    #[test]
    fn rem_constants_match_the_markup() {
        let html = include_str!("../../distribution/calendar/index.html");
        let css = include_str!("../../distribution/calendar/calendar.css");
        assert!(
            html.contains(&format!(
                "var(--head-height) repeat({}, {ROW_IN_REM}rem)",
                CLOCK.count()
            ))
        );
        assert!(html.contains(&format!(
            "var(--head-title) var(--head-location) calc({ROW_IN_REM}rem * {})",
            CLOCK.count()
        )));
        assert!(css.contains(&format!("--column-width:  {COLUMN_MIN_IN_REM}rem")));
        assert!(css.contains(&format!("--axis-width:    {AXIS_IN_REM}rem")));
        assert!(css.contains("--head-title:    2rem"));
        assert!(css.contains("--head-location: 3rem"));
        assert_eq!(HEAD_IN_REM, 2.0 + 3.0);
    }

    #[test]
    fn cards_scale_with_the_root_font_size() {
        let base = today();
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, 20.0);
        load(&mut handler, vec![appointment(1, &[(base, 101)], 600, 660)]);
        let commands = handler.card_commands();
        let height = commands.iter().find_map(|command| match command {
            Command::SetStyle { property: StyleProperty::Height, value, .. } => Some(value.clone()),
            _ => None,
        });
        assert_eq!(height, Some(StyleValue::Length(4.0 * ROW_IN_REM as f32, Unit::Rem)));
    }

    fn grid_origin() -> (f64, f64) {
        (ROOT.0 + AXIS_PX, ROOT.1 + HEAD_PX)
    }

    fn drag_fixture() -> (Handler<MemoryStore>, Stamp) {
        let base = today();
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        load(
            &mut handler,
            vec![
                appointment(1, &[(base, 101)], 600, 660),
                appointment(2, &[(base, 102)], 540, 600),
            ],
        );
        handler.card_commands();
        (handler, base)
    }

    fn press(n: u16) -> (f64, f64) {
        let (ox, oy) = grid_origin();
        let (x, y) = (ox + GRAB_X, oy + 4.0 * ROW_PX + GRAB_Y);
        press_on(element_event(
            EventType::PointerDown,
            Target::CardPart(n, CardPart::Title).to_dom(),
            x,
            y,
        ));
        (x, y)
    }

    fn drag<S: Mount>(handler: &mut Handler<S>, x: f64, y: f64) -> Vec<Command> {
        POINTER.with_borrow_mut(|pointer| {
            let moved = element_event(EventType::PointerMove, Id(Vec::new()), x, y);
            let _ = pointer.track(&moved, &Thresholds::MOUSE);
        });
        process_gesture(handler, Gesture::Drag { x, y }).1
    }

    fn drag_end<S: Mount>(handler: &mut Handler<S>) -> Vec<Command> {
        process_gesture(handler, Gesture::DragEnd).1
    }

    fn translate_of(commands: &[Command], n: u16) -> Option<(f32, f32)> {
        commands.iter().find_map(|command| match command {
            Command::SetStyle { id, property: StyleProperty::Translate, value }
                if *id == Target::Card(n).to_dom() =>
            {
                let StyleValue::List(list) = value else { return None };
                let [StyleValue::Length(x, _), StyleValue::Length(y, _)] = list.as_slice() else {
                    return None;
                };
                Some((*x * REM as f32, *y * REM as f32))
            }
            _ => None,
        })
    }

    #[test]
    fn a_drag_starts_on_the_card_part_of_its_origin() {
        let (mut handler, _) = drag_fixture();
        let (x, y) = press(1);
        assert!(handler.drag.is_none());
        drag(&mut handler, x, y);
        assert!(handler.drag.as_ref().is_some_and(|drag| drag.n == 1 && drag.moved));
        process_gesture(&mut handler, Gesture::DragCancel);
        press_on(element_event(
            EventType::PointerDown,
            Target::Axis(Axis::Day(Day::Day)).to_dom(),
            10.0,
            10.0,
        ));
        drag(&mut handler, 20.0, 20.0);
        assert!(handler.drag.is_none());
    }

    #[test]
    fn a_drag_without_an_origin_does_not_start() {
        let (mut handler, _) = drag_fixture();
        let (ox, oy) = grid_origin();
        assert!(drag(&mut handler, ox + GRAB_X, oy + 4.0 * ROW_PX + GRAB_Y).is_empty());
        assert!(handler.drag.is_none());
    }

    #[test]
    fn dragging_moves_the_card_with_the_pointer_and_raises_it_once() {
        let (mut handler, _) = drag_fixture();
        let (x, y) = press(1);
        let first = drag(&mut handler, x + 100.0, y + 56.0);
        assert!(matches!(
            first.first(),
            Some(Command::SetStyle { property: StyleProperty::ZIndex, .. })
        ));
        assert_eq!(translate_of(&first, 1), Some((100.0, 112.0 + 56.0)));
        let second = drag(&mut handler, x + 120.0, y + 28.0);
        assert_eq!(second.len(), 1);
        assert_eq!(translate_of(&second, 1), Some((120.0, 112.0 + 28.0)));
    }

    #[test]
    fn drop_moves_to_the_snapped_column_and_slot_keeping_the_duration() {
        let (mut handler, base) = drag_fixture();
        let (_, oy) = grid_origin();
        press(1);
        let column = 4 * 2 + 2;
        let pointer_x = grid_origin().0 + column as f64 * COLUMN_MIN_PX + 10.0;
        let pointer_y = oy + 10.0 * ROW_PX + GRAB_Y + 5.0;
        drag(&mut handler, pointer_x, pointer_y);
        let commands = drag_end(&mut handler);
        let moved = &appointments(&handler)[0];
        assert_eq!(moved.cells[0].day, after(base, 2));
        assert_eq!(moved.cells[0].spatial, Spatial(identifier(103)));
        assert_eq!((moved.start, moved.end), (at(540 + 150), at(540 + 210)));
        assert_eq!(
            target_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(target, hidden)| !hidden && matches!(target, Target::Card(_)))
                .count(),
            2
        );
        assert!(matches!(
            commands.first(),
            Some(Command::RemoveStyle { property: StyleProperty::ZIndex, .. })
        ));
    }

    #[test]
    fn drop_rounds_the_card_top_to_the_nearest_slot() {
        for (extra, expected_slot) in [(0.4, 10), (0.6, 11)] {
            let (mut handler, _) = drag_fixture();
            let (_, oy) = grid_origin();
            press(1);
            let pointer_y = oy + (10.0 + extra) * ROW_PX + GRAB_Y;
            drag(&mut handler, grid_origin().0 + 5.0, pointer_y);
            drag_end(&mut handler);
            let moved = &appointments(&handler)[0];
            assert_eq!(moved.start, at(540 + expected_slot * 15), "extra {extra}");
        }
    }

    #[test]
    fn drop_near_the_end_of_the_day_keeps_the_card_inside() {
        let (mut handler, _) = drag_fixture();
        let (ox, oy) = grid_origin();
        let grab_y = 14.0;
        press_on(element_event(
            EventType::PointerDown,
            Target::CardPart(1, CardPart::Title).to_dom(),
            ox + GRAB_X,
            oy + 4.0 * ROW_PX + grab_y,
        ));
        drag(&mut handler, ox + 5.0, oy + 43.2 * ROW_PX + grab_y);
        drag_end(&mut handler);
        let moved = &appointments(&handler)[0];
        assert_eq!((moved.start, moved.end), (at(20 * 60 - 60), at(20 * 60)));
    }

    #[test]
    fn drop_outside_the_grid_leaves_the_data_and_restores_the_card() {
        let (mut handler, base) = drag_fixture();
        let (ox, oy) = grid_origin();
        press(1);
        for (x, y) in
            [(ox - 30.0, oy + 100.0), (ox + 30.0, oy - 20.0), (ox + 30.0, oy + 45.0 * ROW_PX)]
        {
            drag(&mut handler, x, y);
            let commands = drag_end(&mut handler);
            let unchanged = &appointments(&handler)[0];
            assert_eq!(
                (unchanged.cells[0].day, unchanged.cells[0].spatial, unchanged.start),
                (base, Spatial(identifier(101)), at(600))
            );
            assert_eq!(translate_of(&commands, 1), Some((0.0, 112.0)));
            press(1);
        }
    }

    #[test]
    fn cancel_restores_the_card_and_keeps_the_data() {
        let (mut handler, base) = drag_fixture();
        let (x, y) = press(1);
        drag(&mut handler, x + 200.0, y + 200.0);
        let commands = process_gesture(&mut handler, Gesture::DragCancel).1;
        assert!(handler.drag.is_none());
        assert_eq!(translate_of(&commands, 1), Some((0.0, 112.0)));
        let unchanged = &appointments(&handler)[0];
        assert_eq!((unchanged.cells[0].day, unchanged.start), (base, at(600)));
    }

    #[test]
    fn drag_gestures_without_a_pressed_card_do_nothing() {
        let (mut handler, _) = drag_fixture();
        assert!(drag(&mut handler, 100.0, 100.0).is_empty());
        assert!(drag_end(&mut handler).is_empty());
    }

    #[test]
    fn drag_in_the_day_view_uses_the_wider_columns() {
        let (mut handler, base) = drag_fixture();
        process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        );
        handler.card_commands();
        let column_in_px = (VIEWPORT - 2.0 * AXIS_PX) / 4.0;
        let (ox, oy) = grid_origin();
        press_on(element_event(
            EventType::PointerDown,
            Target::CardPart(1, CardPart::Title).to_dom(),
            ox + GRAB_X,
            oy + 4.0 * ROW_PX + GRAB_Y,
        ));
        drag(&mut handler, ox + column_in_px * 3.0 + 5.0, oy + 4.0 * ROW_PX + GRAB_Y);
        drag_end(&mut handler);
        let moved = &appointments(&handler)[0];
        assert_eq!((moved.cells[0].day, moved.cells[0].spatial), (base, Spatial(identifier(104))));
    }

    #[test]
    fn dropping_on_every_unit_of_every_view_resolves_like_the_column_axis() {
        for (view, days) in
            [(Axis::Day(Day::Day), 1u16), (Axis::Day(Day::ThreeDays), 3), (Axis::Day(Day::Week), 7)]
        {
            let base = today();
            let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
            load(&mut handler, vec![appointment(1, &[(base, 101)], 600, 660)]);
            process_element(&mut handler, EventType::Change, Target::Axis(view).to_dom(), "");
            let axis = Grid::new(days, handler.locations, handler.clock);
            let column_in_px = column_in_px(VIEWPORT, handler.columns(), REM);
            let (ox, oy) = grid_origin();
            for unit in 0..axis.columns() {
                handler.card_commands();
                let (grab_x, grab_y) = (ox + GRAB_X, oy + 4.0 * ROW_PX + GRAB_Y);
                press_on(element_event(
                    EventType::PointerDown,
                    Target::CardPart(1, CardPart::Title).to_dom(),
                    grab_x,
                    grab_y,
                ));
                drag(&mut handler, ox + unit as f64 * column_in_px + 3.0, grab_y);
                drag_end(&mut handler);
                let moved = &appointments(&handler)[0];
                let cell = axis.cell(unit).unwrap();
                assert_eq!(
                    moved.cells[0].day,
                    after(base, i64::from(cell.day)),
                    "view {days} unit {unit}"
                );
                assert_eq!(
                    moved.cells[0].spatial,
                    Spatial(identifier(101 + u128::from(cell.spatial))),
                    "view {days} unit {unit}"
                );
                assert_eq!(moved.start, at(600));
            }
        }
    }

    #[test]
    fn the_same_card_box_resolves_to_different_data_after_a_view_switch() {
        let base = today();
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        load(&mut handler, vec![]);
        let week = handler.grid();
        let bx = week.bbox(grid::Cell { day: 1, spatial: 1 }, at(600), at(660)).unwrap();
        assert_eq!(week.resolve(&bx).unwrap().cells, [grid::Cell { day: 1, spatial: 1 }]);
        process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        );
        assert!(handler.grid().resolve(&bx).is_none());
        process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Day(Day::Week)).to_dom(),
            "",
        );
        assert_eq!(handler.grid().resolve(&bx).unwrap().cells, [grid::Cell { day: 1, spatial: 1 }]);
    }

    fn cells_fixture(axis: Axis) -> (Handler<MemoryStore>, Stamp) {
        let base = today();
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        load(&mut handler, vec![appointment(1, &[(base, 102), (base, 103)], 600, 660)]);
        process_element(&mut handler, EventType::Change, Target::Axis(axis).to_dom(), "");
        handler.card_commands();
        (handler, base)
    }

    fn drag_card<S: Mount>(handler: &mut Handler<S>, n: u16, from_unit: u16, to_unit: u16) {
        let column_in_px = column_in_px(VIEWPORT, handler.columns(), REM);
        let (ox, oy) = grid_origin();
        let y = oy + 4.0 * ROW_PX + GRAB_Y;
        press_on(element_event(
            EventType::PointerDown,
            Target::CardPart(n, CardPart::Title).to_dom(),
            ox + from_unit as f64 * column_in_px + GRAB_X,
            y,
        ));
        drag(handler, ox + to_unit as f64 * column_in_px + 5.0, y);
        drag_end(handler);
    }

    fn cells_of<S: Mount>(handler: &Handler<S>) -> Vec<(Stamp, u128)> {
        appointments(handler)[0]
            .cells
            .clone()
            .iter()
            .map(|cell| (cell.day, u128::from_le_bytes(cell.spatial.0.into())))
            .collect()
    }

    #[test]
    fn a_multi_cell_appointment_renders_one_card_per_visible_cell() {
        let (handler, _) = cells_fixture(Axis::Day(Day::Week));
        let commands = handler.card_commands();
        assert_eq!(
            target_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(target, hidden)| !hidden && matches!(target, Target::Card(_)))
                .count(),
            2
        );
        let (x1, y1, w1, h1) = card_box(&commands, 1).unwrap();
        let (x2, y2, w2, h2) = card_box(&commands, 2).unwrap();
        assert_eq!((x2 - x1, y1, w1, h1), (80.0, y2, w2, h2));
        assert_eq!(
            text_of(&commands, &Target::CardPart(1, CardPart::Title).to_dom()),
            text_of(&commands, &Target::CardPart(2, CardPart::Title).to_dom())
        );
    }

    #[test]
    fn dragging_any_cell_moves_every_cell_by_the_same_unit_difference() {
        let base = today();
        let (mut handler, _) = cells_fixture(Axis::Day(Day::Week));
        drag_card(&mut handler, 2, 2, 3);
        assert_eq!(cells_of(&handler), [(base, 103), (base, 104)]);

        let (mut handler, _) = cells_fixture(Axis::Day(Day::Week));
        drag_card(&mut handler, 1, 1, 0);
        assert_eq!(cells_of(&handler), [(base, 101), (base, 102)]);
    }

    #[test]
    fn a_shift_past_the_last_location_continues_into_the_next_day() {
        let base = today();
        let (mut handler, _) = cells_fixture(Axis::Day(Day::Week));
        drag_card(&mut handler, 1, 1, 3);
        assert_eq!(cells_of(&handler), [(base, 104), (after(base, 1), 101)]);
        let commands = handler.card_commands();
        assert_eq!(
            target_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(target, hidden)| !hidden && matches!(target, Target::Card(_)))
                .count(),
            2
        );
    }

    #[test]
    fn a_cell_outside_the_view_still_moves_with_the_others() {
        let base = today();
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        let (id, mut crossing) = appointment(1, &[(base, 104)], 600, 660);
        let mut cells = crossing.cells.clone();
        cells.push(Cell { day: after(base, 1), spatial: Spatial(identifier(101)) });
        crossing.cells = cells;
        load(&mut handler, vec![(id, crossing)]);
        process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        );
        let commands = handler.card_commands();
        assert_eq!(
            target_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(target, hidden)| !hidden && matches!(target, Target::Card(_)))
                .count(),
            1
        );
        drag_card(&mut handler, 1, 3, 0);
        assert_eq!(cells_of(&handler), [(base, 101), (base, 102)]);
    }

    #[test]
    fn dragging_a_multi_cell_card_back_to_its_own_cell_changes_nothing() {
        let (mut handler, _) = cells_fixture(Axis::Day(Day::Week));
        let before = cells_of(&handler);
        drag_card(&mut handler, 2, 2, 2);
        assert_eq!(cells_of(&handler), before);
    }

    fn resize_fixture(spatial: u32) -> Handler<MemoryStore> {
        let base = today();
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        load(&mut handler, vec![appointment(1, &[(base, u128::from(spatial))], 600, 660)]);
        handler.card_commands();
        handler
    }

    fn press_at(n: u16, x: f64, y: f64) {
        let (ox, oy) = grid_origin();
        press_on(element_event(
            EventType::PointerDown,
            Target::CardPart(n, CardPart::Title).to_dom(),
            ox + x,
            oy + y,
        ));
    }

    fn resize_corner<S: Mount>(handler: &Handler<S>) -> Option<Corner> {
        match &handler.drag.as_ref()?.kind {
            DragKind::Resize { corner, .. } => Some(*corner),
            DragKind::Move => None,
        }
    }

    fn corner_at<S: Mount>(handler: &mut Handler<S>, n: u16, x: f64, y: f64) -> Option<Corner> {
        press_at(n, x, y);
        drag_by(handler, 0.0, 0.0);
        let corner = resize_corner(handler);
        process_gesture(handler, Gesture::DragCancel);
        corner
    }

    fn drag_by<S: Mount>(handler: &mut Handler<S>, dx: f64, dy: f64) -> Vec<Command> {
        let (x, y) = POINTER.with_borrow(Pointer::current);
        drag(handler, x + dx, y + dy)
    }

    fn cursor_of(commands: &[Command]) -> Option<Keyword> {
        commands.iter().find_map(|command| match command {
            Command::SetStyle {
                property: StyleProperty::Cursor,
                value: StyleValue::Keyword(k),
                ..
            } => Some(*k),
            _ => None,
        })
    }

    fn minutes(time: Length) -> u32 {
        u32::try_from(time.total(TimeUnit::Minute).unwrap()).unwrap()
    }

    fn times<S: Mount>(handler: &Handler<S>) -> (u32, u32) {
        let first = &appointments(handler)[0];
        let (start, end) = (first.start, first.end);
        (minutes(start), minutes(end))
    }

    #[test]
    fn dragging_from_an_edge_or_corner_starts_a_resize_with_a_matching_cursor() {
        let cases: [(f64, f64, Option<Corner>, Option<Keyword>); 8] = [
            (120.0, 221.0, Some([None, Some(false)]), Some(Keyword::NsResize)),
            (120.0, 115.0, Some([None, Some(true)]), Some(Keyword::NsResize)),
            (83.0, 168.0, Some([Some(true), None]), Some(Keyword::EwResize)),
            (157.0, 168.0, Some([Some(false), None]), Some(Keyword::EwResize)),
            (157.0, 221.0, Some([Some(false), Some(false)]), Some(Keyword::NwseResize)),
            (83.0, 221.0, Some([Some(true), Some(false)]), Some(Keyword::NeswResize)),
            (83.0, 115.0, Some([Some(true), Some(true)]), Some(Keyword::NwseResize)),
            (120.0, 168.0, None, None),
        ];
        for (x, y, corner, cursor) in cases {
            let mut handler = resize_fixture(102);
            press_at(1, x, y);
            let commands = drag_by(&mut handler, 0.0, 0.0);
            assert_eq!(resize_corner(&handler), corner, "({x},{y})");
            assert_eq!(cursor_of(&commands), cursor, "({x},{y})");
        }
    }

    #[test]
    fn dragging_the_bottom_edge_moves_the_end_in_whole_slots() {
        let mut handler = resize_fixture(102);
        press_at(1, 120.0, 221.0);
        drag_by(&mut handler, 0.0, 2.0 * ROW_PX);
        drag_end(&mut handler);
        assert_eq!(times(&handler), (600, 690));
        assert_eq!(cells_of(&handler), [(today(), 102)]);
    }

    #[test]
    fn a_small_movement_does_not_jump_a_slot() {
        let mut handler = resize_fixture(102);
        press_at(1, 120.0, 221.0);
        drag_by(&mut handler, 0.0, 5.0);
        drag_end(&mut handler);
        assert_eq!(times(&handler), (600, 660));
        let mut handler = resize_fixture(102);
        press_at(1, 120.0, 115.0);
        drag_by(&mut handler, 0.0, -5.0);
        drag_end(&mut handler);
        assert_eq!(times(&handler), (600, 660));
    }

    #[test]
    fn half_a_slot_rounds_to_the_nearest_boundary() {
        for (dy, end_minutes) in [(0.4 * ROW_PX, 660), (0.6 * ROW_PX, 675), (-0.6 * ROW_PX, 645)] {
            let mut handler = resize_fixture(102);
            press_at(1, 120.0, 221.0);
            drag_by(&mut handler, 0.0, dy);
            drag_end(&mut handler);
            assert_eq!(times(&handler), (600, end_minutes), "dy {dy}");
        }
    }

    #[test]
    fn dragging_the_top_edge_moves_the_start() {
        let mut handler = resize_fixture(102);
        press_at(1, 120.0, 115.0);
        drag_by(&mut handler, 0.0, -2.0 * ROW_PX);
        drag_end(&mut handler);
        assert_eq!(times(&handler), (570, 660));
    }

    #[test]
    fn the_size_never_drops_below_one_slot() {
        let mut handler = resize_fixture(102);
        press_at(1, 120.0, 221.0);
        drag_by(&mut handler, 0.0, -20.0 * ROW_PX);
        drag_end(&mut handler);
        assert_eq!(times(&handler), (600, 615));
        let mut handler = resize_fixture(102);
        press_at(1, 120.0, 115.0);
        drag_by(&mut handler, 0.0, 20.0 * ROW_PX);
        drag_end(&mut handler);
        assert_eq!(times(&handler), (645, 660));
    }

    #[test]
    fn the_edges_stop_at_the_ends_of_the_day() {
        let mut handler = resize_fixture(102);
        press_at(1, 120.0, 221.0);
        drag_by(&mut handler, 0.0, 100.0 * ROW_PX);
        drag_end(&mut handler);
        assert_eq!(times(&handler), (600, 1200));
        let mut handler = resize_fixture(102);
        press_at(1, 120.0, 115.0);
        drag_by(&mut handler, 0.0, -100.0 * ROW_PX);
        drag_end(&mut handler);
        assert_eq!(times(&handler), (540, 660));
    }

    #[test]
    fn dragging_the_right_edge_adds_cells_to_the_right() {
        let base = today();
        let mut handler = resize_fixture(102);
        press_at(1, 157.0, 168.0);
        drag_by(&mut handler, 2.0 * COLUMN_MIN_PX, 0.0);
        drag_end(&mut handler);
        assert_eq!(cells_of(&handler), [(base, 102), (base, 103), (base, 104)]);
        assert_eq!(times(&handler), (600, 660));
    }

    #[test]
    fn the_right_edge_continues_into_the_next_day() {
        let base = today();
        let mut handler = resize_fixture(102);
        press_at(1, 157.0, 168.0);
        drag_by(&mut handler, 4.0 * COLUMN_MIN_PX, 0.0);
        drag_end(&mut handler);
        assert_eq!(
            cells_of(&handler),
            [(base, 102), (base, 103), (base, 104), (after(base, 1), 101), (after(base, 1), 102)]
        );
    }

    #[test]
    fn dragging_the_left_edge_adds_cells_to_the_left() {
        let base = today();
        let mut handler = resize_fixture(102);
        press_at(1, 83.0, 168.0);
        drag_by(&mut handler, -COLUMN_MIN_PX, 0.0);
        drag_end(&mut handler);
        assert_eq!(cells_of(&handler), [(base, 101), (base, 102)]);
    }

    #[test]
    fn dragging_the_right_edge_back_removes_cells() {
        let base = today();
        let (mut handler, _) = cells_fixture(Axis::Day(Day::Week));
        press_at(2, 3.0 * COLUMN_MIN_PX - 3.0, 168.0);
        drag_by(&mut handler, -COLUMN_MIN_PX, 0.0);
        assert_eq!(resize_corner(&handler), Some([Some(false), None]));
        drag_end(&mut handler);
        assert_eq!(cells_of(&handler), [(base, 102)]);
    }

    #[test]
    fn a_corner_resizes_both_axes_at_once() {
        let base = today();
        let mut handler = resize_fixture(102);
        press_at(1, 157.0, 221.0);
        drag_by(&mut handler, COLUMN_MIN_PX, 2.0 * ROW_PX);
        drag_end(&mut handler);
        assert_eq!(cells_of(&handler), [(base, 102), (base, 103)]);
        assert_eq!(times(&handler), (600, 690));
    }

    #[test]
    fn horizontal_handles_exist_only_on_the_outer_cells() {
        let (mut handler, _) = cells_fixture(Axis::Day(Day::Week));
        assert_eq!(corner_at(&mut handler, 1, 2.0 * COLUMN_MIN_PX - 3.0, 168.0), None);
        assert_eq!(corner_at(&mut handler, 2, 2.0 * COLUMN_MIN_PX + 3.0, 168.0), None);
        assert_eq!(
            corner_at(&mut handler, 1, COLUMN_MIN_PX + 3.0, 168.0),
            Some([Some(true), None])
        );
        assert_eq!(
            corner_at(&mut handler, 2, 3.0 * COLUMN_MIN_PX - 3.0, 168.0),
            Some([Some(false), None])
        );
    }

    #[test]
    fn horizontal_handles_exist_only_on_the_outer_lanes() {
        let base = today();
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        load(
            &mut handler,
            vec![
                appointment(1, &[(base, 101)], 600, 660),
                appointment(2, &[(base, 101)], 630, 690),
            ],
        );
        handler.card_commands();
        assert_eq!(corner_at(&mut handler, 1, 40.0 - 3.0, 168.0), None);
        assert_eq!(corner_at(&mut handler, 1, 3.0, 168.0), Some([Some(true), None]));
        assert_eq!(corner_at(&mut handler, 2, 40.0 + 3.0, 196.0 + 56.0), None);
        assert_eq!(corner_at(&mut handler, 2, 77.0, 196.0 + 28.0), Some([Some(false), None]));
    }

    #[test]
    fn a_cell_outside_the_view_is_kept_by_a_vertical_resize_and_joined_by_a_horizontal_one() {
        let base = today();
        let make = || {
            let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
            let (id, mut crossing) = appointment(1, &[(base, 104)], 600, 660);
            let mut cells = crossing.cells.clone();
            cells.push(Cell { day: after(base, 1), spatial: Spatial(identifier(101)) });
            crossing.cells = cells;
            load(&mut handler, vec![(id, crossing)]);
            process_element(
                &mut handler,
                EventType::Change,
                Target::Axis(Axis::Day(Day::Day)).to_dom(),
                "",
            );
            handler.card_commands();
            handler
        };
        let column_in_px = (VIEWPORT - 2.0 * AXIS_PX) / 4.0;
        let mut handler = make();
        press_at(1, 3.0 * column_in_px + 100.0, 221.0);
        drag_by(&mut handler, 0.0, ROW_PX);
        drag_end(&mut handler);
        assert_eq!(cells_of(&handler), [(base, 104), (after(base, 1), 101)]);
        assert_eq!(times(&handler), (600, 675));

        let mut handler = make();
        press_at(1, 3.0 * column_in_px + 3.0, 168.0);
        drag_by(&mut handler, -2.0 * column_in_px, 0.0);
        assert_eq!(resize_corner(&handler), Some([Some(true), None]));
        drag_end(&mut handler);
        assert_eq!(
            cells_of(&handler),
            [(base, 102), (base, 103), (base, 104), (after(base, 1), 101)]
        );
    }

    #[test]
    fn the_resize_preview_spans_the_whole_box_and_the_end_clears_the_handle_styles() {
        let mut handler = resize_fixture(102);
        press_at(1, 157.0, 221.0);
        let commands = drag_by(&mut handler, 2.0 * COLUMN_MIN_PX, ROW_PX);
        let width = commands.iter().find_map(|command| match command {
            Command::SetStyle { property: StyleProperty::Width, value, .. } => Some(value.clone()),
            _ => None,
        });
        let height = commands.iter().find_map(|command| match command {
            Command::SetStyle { property: StyleProperty::Height, value, .. } => Some(value.clone()),
            _ => None,
        });
        assert_eq!(width, Some(StyleValue::Length(3.0 * COLUMN_MIN_IN_REM as f32, Unit::Rem)));
        assert_eq!(height, Some(StyleValue::Length(5.0 * ROW_IN_REM as f32, Unit::Rem)));
        assert!(matches!(
            commands.first(),
            Some(Command::SetStyle { property: StyleProperty::ZIndex, .. })
        ));
        let released = drag_end(&mut handler);
        let cleared: Vec<StyleProperty> = released
            .iter()
            .filter_map(|command| match command {
                Command::RemoveStyle { property, .. } => Some(*property),
                _ => None,
            })
            .collect();
        assert_eq!(cleared, [StyleProperty::ZIndex, StyleProperty::Cursor]);
    }

    #[test]
    fn cancelling_a_resize_keeps_the_data() {
        let mut handler = resize_fixture(102);
        press_at(1, 157.0, 221.0);
        drag_by(&mut handler, COLUMN_MIN_PX, 3.0 * ROW_PX);
        let commands = process_gesture(&mut handler, Gesture::DragCancel).1;
        assert_eq!(times(&handler), (600, 660));
        assert_eq!(cells_of(&handler), [(today(), 102)]);
        assert_eq!(translate_of(&commands, 1), Some((COLUMN_MIN_PX as f32, 112.0)));
        assert!(commands.iter().any(|command| matches!(
            command,
            Command::RemoveStyle { property: StyleProperty::Cursor, .. }
        )));
    }

    #[test]
    fn a_move_drag_does_not_set_a_resize_cursor() {
        let mut handler = resize_fixture(102);
        press_at(1, 120.0, 168.0);
        let commands = drag_by(&mut handler, 10.0, 0.0);
        assert_eq!(cursor_of(&commands), None);
        let released = drag_end(&mut handler);
        assert!(!released.iter().any(|command| matches!(
            command,
            Command::RemoveStyle { property: StyleProperty::Cursor, .. }
        )));
    }

    #[test]
    fn the_preservation_checkbox_is_a_disabled_sync_facet_in_the_html() {
        let html = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/distribution/calendar/index.html"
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

    #[test]
    fn edits_enable_the_sync_checkbox_once() {
        let mut handler = resize_fixture(102);
        assert!(!handler.dirty());
        press_at(1, 120.0, 221.0);
        drag_by(&mut handler, 0.0, 2.0 * ROW_PX);
        let commands = drag_end(&mut handler);
        assert!(handler.dirty());
        assert_eq!(
            states(
                &commands,
                &Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
                Attribute::Disabled
            ),
            [false]
        );
        press_at(1, 120.0, 168.0);
        drag_by(&mut handler, COLUMN_MIN_PX, 0.0);
        let commands = drag_end(&mut handler);
        assert!(
            states(
                &commands,
                &Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
                Attribute::Disabled
            )
            .is_empty()
        );
    }

    #[test]
    fn a_drop_that_changes_nothing_keeps_the_sync_checkbox_disabled() {
        let mut handler = resize_fixture(102);
        press_at(1, 120.0, 168.0);
        drag_by(&mut handler, 10.0, 3.0);
        let commands = drag_end(&mut handler);
        assert!(!handler.dirty());
        assert!(
            states(
                &commands,
                &Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
                Attribute::Disabled
            )
            .is_empty()
        );
        press_at(1, 120.0, 221.0);
        drag_by(&mut handler, 0.0, 5.0);
        drag_end(&mut handler);
        assert!(!handler.dirty());
    }

    #[test]
    fn a_cancelled_or_out_of_grid_drag_does_not_make_the_data_dirty() {
        let mut handler = resize_fixture(102);
        press_at(1, 120.0, 168.0);
        drag_by(&mut handler, -500.0, 0.0);
        drag_end(&mut handler);
        press_at(1, 120.0, 168.0);
        drag_by(&mut handler, 100.0, 100.0);
        process_gesture(&mut handler, Gesture::DragCancel);
        assert!(!handler.dirty());
    }

    fn with_store() -> (Handler<MemoryStore>, MemoryHandles) {
        let disk = MemoryHandles::new();
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        handler.attach(MemoryStore::new(disk.clone()).unwrap());
        (handler, disk)
    }

    fn with_faulty_store() -> Handler<FaultInjector<MemoryStore>> {
        let mut handler = Handler::<FaultInjector<MemoryStore>>::new(VIEWPORT, today(), REM);
        handler.attach(FaultInjector::<MemoryStore>::new(MemoryHandles::new()).unwrap());
        handler
    }

    fn pending<S: Mount>(handler: &Handler<S>) -> usize {
        handler.store.as_ref().unwrap().index().count_pending()
    }

    fn drag_first_card_by<S: Mount>(handler: &mut Handler<S>, dy: f64) -> (u32, Length) {
        handler.card_commands();
        let (id, base) = {
            let placed = handler.placed.borrow();
            (placed[0].id, placed[0].base)
        };
        let before = handler.appointment(id).unwrap().start;
        let (ox, oy) = grid_origin();
        press_on(element_event(
            EventType::PointerDown,
            Target::CardPart(1, CardPart::Title).to_dom(),
            ox + base[0] + 40.0,
            oy + base[1] + 20.0,
        ));
        drag_by(handler, 0.0, dy);
        drag_end(handler);
        (id, before)
    }

    fn committed_appointments(disk: &MemoryHandles) -> Vec<Record<Appointment>> {
        store::list::<Appointment>(&MemoryStore::new(disk.clone()).unwrap()).unwrap()
    }

    fn committed(disk: &MemoryHandles, id: u32) -> Record<Appointment> {
        MemoryStore::new(disk.clone()).unwrap().decode(id).unwrap()
    }

    #[test]
    fn a_first_run_fetches_nothing_and_an_import_is_kept_once_synced() {
        let (mut handler, disk) = with_store();
        assert!(!handler.loaded());
        let (_, commands) = handler.initial_draw();
        assert!(!commands.iter().any(|command| matches!(command, Command::Fetch { .. })));
        assert_eq!(disk.count_committed(), 0);
        import_saved(&mut handler);
        assert_eq!(disk.count_committed(), 1128);
        assert_eq!(pending(&handler), 0);
        assert!(!handler.dirty());
    }

    #[test]
    fn a_later_run_loads_from_the_store_without_fetching() {
        let (mut first, disk) = with_store();
        import_saved(&mut first);
        let mut second = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        second.attach(MemoryStore::new(disk).unwrap());
        assert_eq!(appointments(&second).len(), 1116);
        let (_, commands) = second.initial_draw();
        assert!(!commands.iter().any(|command| matches!(command, Command::Fetch { .. })));
        assert_eq!(text_of(&commands, &Target::LocationName(1).to_dom()).unwrap(), "Studio 1");
        assert!(
            target_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(target, hidden)| !hidden && matches!(target, Target::Card(_)))
                .count()
                > 0
        );
    }

    #[test]
    fn an_edit_is_pending_until_save_and_survives_a_reload_only_after_it() {
        let (mut handler, disk) = with_store();
        import_saved(&mut handler);
        let (id, before) = drag_first_card_by(&mut handler, 2.0 * ROW_PX);
        let after = handler.appointment(id).unwrap().start;
        assert_eq!(minutes(after), minutes(before) + 30);
        assert!(handler.dirty());
        assert_eq!(pending(&handler), 1);
        assert_eq!(committed(&disk, id).start, before);

        save_pressed(&mut handler);
        assert!(!handler.dirty());
        assert_eq!(pending(&handler), 0);
        assert_eq!(committed(&disk, id).start, after);

        let mut reloaded = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        reloaded.attach(MemoryStore::new(disk).unwrap());
        assert_eq!(reloaded.appointment(id).unwrap().start, after);
    }

    #[test]
    fn an_unsaved_edit_is_gone_after_a_reload() {
        let (mut handler, disk) = with_store();
        import_saved(&mut handler);
        let (id, before) = drag_first_card_by(&mut handler, 2.0 * ROW_PX);
        let mut reloaded = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        reloaded.attach(MemoryStore::new(disk).unwrap());
        assert_eq!(reloaded.appointment(id).unwrap().start, before);
    }

    #[test]
    fn discard_restores_the_saved_state_and_redraws() {
        let (mut handler, _) = with_store();
        import_saved(&mut handler);
        let (id, before) = drag_first_card_by(&mut handler, 2.0 * ROW_PX);
        let commands = handler.discard_commands().1;
        assert_eq!(handler.appointment(id).unwrap().start, before);
        assert!(!handler.dirty());
        assert_eq!(pending(&handler), 0);
        assert_eq!(
            states(
                &commands,
                &Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
                Attribute::Disabled
            ),
            [true]
        );
        assert!(
            target_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(target, hidden)| !hidden && matches!(target, Target::Card(_)))
                .count()
                > 0
        );
    }

    #[test]
    fn a_discard_to_an_empty_store_hides_every_drawn_card() {
        let (mut handler, _) = with_store();
        read_sample(&mut handler);
        let drawn = handler.placed.borrow().len() as u16;
        assert!(drawn > 0);
        let commands = handler.discard_commands().1;
        let cards: Vec<_> = target_states(&commands, Attribute::Hidden)
            .into_iter()
            .filter(|(target, _)| matches!(target, Target::Card(_)))
            .collect();
        assert_eq!(cards, (1..=drawn).map(|n| (Target::Card(n), true)).collect::<Vec<_>>());
    }

    #[test]
    fn a_discard_to_an_empty_store_hides_every_drawn_band() {
        let (mut handler, _) = with_store();
        read_sample(&mut handler);
        handler.change_axis(Axis::Month);
        let drawn = handler.bands.borrow().len() as u16;
        assert!(drawn > 0);
        let commands = handler.discard_commands().1;
        let bands: Vec<_> = target_states(&commands, Attribute::Hidden)
            .into_iter()
            .filter(|(target, _)| matches!(target, Target::Band(_)))
            .collect();
        assert_eq!(bands, (1..=drawn).map(|n| (Target::Band(n), true)).collect::<Vec<_>>());
    }

    fn value_of(commands: &[Command], id: &Id) -> Option<String> {
        commands.iter().rev().find_map(|command| match command {
            Command::SetValue { id: i, value } if i == id => Some(value.clone()),
            _ => None,
        })
    }

    fn field_value(commands: &[Command], field: Field) -> String {
        let texts: Vec<String> = field
            .controls()
            .into_iter()
            .map(|target| value_of(commands, &target.to_dom()).unwrap())
            .collect();
        texts.join(&field.separator().map(String::from).unwrap_or_default())
    }

    #[test]
    fn clicking_a_card_without_moving_opens_the_edit_form() {
        let (mut handler, base) = drag_fixture();
        press(1);
        let (_, commands) = process_gesture(&mut handler, Gesture::Tap);
        let first = appointments(&handler)[0].clone();
        assert_eq!(field_value(&commands, Field::Title), first.title.clone());
        assert_eq!(
            field_value(&commands, Field::Date),
            display(base, Language::Ja, YEAR_DAY, Format::Iso)
        );
        assert_eq!(field_value(&commands, Field::Spatial), "1");
        assert_eq!(field_value(&commands, Field::Start), "10:00");
        assert!(
            matches!(commands.last(), Some(Command::ShowModal { id }) if *id == Target::Dialog.to_dom())
        );
        assert!(!handler.dirty());
    }

    fn tap_empty<S: Mount>(handler: &mut Handler<S>, column: f64, slot: f64) -> Vec<Command> {
        let (ox, oy) = grid_origin();
        let (x, y) = (
            ox + (column + 0.5) * column_in_px(VIEWPORT, handler.columns(), REM),
            oy + (slot + 0.5) * ROW_PX,
        );
        press_on(element_event(EventType::PointerDown, Target::Surface.to_dom(), x, y));
        process_gesture(handler, Gesture::Tap).1
    }

    fn form_query(title: &str, date: &str, location: u32, start: &str, end: &str) -> String {
        let parted = |field: Field, value: &str| {
            let separator = field.separator().unwrap();
            let pairs: Vec<String> = field
                .parts()
                .iter()
                .zip(value.split(separator))
                .map(|(part, text)| format!("{}={text}", part.name(field)))
                .collect();
            pairs.join("&")
        };
        let single = |field: Field, value: &str| format!("{}={value}", field.number());
        [
            single(Field::Title, title),
            single(Field::Type, "1"),
            single(Field::Status, "1"),
            parted(Field::Date, date),
            single(Field::Spatial, &format!("{location}")),
            parted(Field::Start, start),
            parted(Field::End, end),
            single(Field::Note, "n"),
        ]
        .join("&")
    }

    #[test]
    fn tapping_an_empty_cell_opens_a_new_form_at_that_slot() {
        let (mut handler, base) = drag_fixture();
        let commands = tap_empty(&mut handler, 2.0, 4.0);
        assert_eq!(field_value(&commands, Field::Title), "");
        assert_eq!(
            field_value(&commands, Field::Date),
            display(base, Language::Ja, YEAR_DAY, Format::Iso)
        );
        assert_eq!(field_value(&commands, Field::Spatial), "3");
        assert_eq!(field_value(&commands, Field::Start), "10:00");
        assert_eq!(field_value(&commands, Field::End), "11:00");
        assert!(
            matches!(commands.last(), Some(Command::ShowModal { id }) if *id == Target::Dialog.to_dom())
        );
        assert!(matches!(handler.dialog, Some(object::Dialog::Entry(Entry::New(_)))));
    }

    fn create_drag(
        handler: &mut Handler<MemoryStore>,
        from: (f64, f64),
        to: (f64, f64),
    ) -> Vec<Command> {
        let (ox, oy) = grid_origin();
        let column = column_in_px(VIEWPORT, handler.columns(), REM);
        let at = |(c, s): (f64, f64)| (ox + (c + 0.5) * column, oy + (s + 0.5) * ROW_PX);
        let (x, y) = at(from);
        press_on(element_event(EventType::PointerDown, Target::Surface.to_dom(), x, y));
        let (x, y) = at(to);
        let mid = drag(handler, x, y);
        assert!(
            mid.iter().any(
                |c| matches!(c, Command::SetStyle { id, .. } if *id == Target::Preview.to_dom())
            )
        );
        drag_end(handler)
    }

    #[test]
    fn a_drag_over_empty_cells_after_a_tap_starts_from_its_own_origin() {
        let (mut handler, _) = drag_fixture();
        tap_empty(&mut handler, 5.0, 20.0);
        process_element(&mut handler, EventType::Close, Target::Dialog.to_dom(), "");
        let commands = create_drag(&mut handler, (2.0, 8.0), (2.0, 11.0));
        assert_eq!(field_value(&commands, Field::Start), "11:00");
        assert_eq!(field_value(&commands, Field::End), "12:00");
        assert_eq!(field_value(&commands, Field::Spatial), "3");
    }

    #[test]
    fn dragging_over_empty_cells_opens_a_form_for_the_range() {
        let (mut handler, base) = drag_fixture();
        let commands = create_drag(&mut handler, (2.0, 8.0), (2.0, 11.0));
        assert_eq!(field_value(&commands, Field::Start), "11:00");
        assert_eq!(field_value(&commands, Field::End), "12:00");
        assert_eq!(field_value(&commands, Field::Spatial), "3");
        assert_eq!(
            field_value(&commands, Field::Date),
            display(base, Language::Ja, YEAR_DAY, Format::Iso)
        );
        assert!(commands.iter().any(|c| matches!(c,
            Command::SetAttribute { id, attribute: Attribute::Hidden, .. } if *id == Target::Preview.to_dom())));
        assert!(matches!(commands.last(), Some(Command::ShowModal { .. })));
    }

    #[test]
    fn dragging_upward_and_across_columns_makes_a_multi_cell_appointment() {
        let (mut handler, base) = drag_fixture();
        create_drag(&mut handler, (5.0, 14.0), (2.0, 10.0));
        let Some(object::Dialog::Entry(Entry::New(cells))) = handler.dialog.clone() else {
            panic!("no new form");
        };
        assert_eq!(cells.len(), 4);
        assert_eq!(cells[0], Cell { day: base, spatial: Spatial(identifier(103)) });
        assert_eq!(cells[3], Cell { day: after(base, 1), spatial: Spatial(identifier(102)) });
        let query = form_query(
            "Span",
            &display(base, Language::Ja, YEAR_DAY, Format::Iso),
            3,
            "12:30",
            "14:30",
        );
        process_element(&mut handler, EventType::Submit, Target::Form.to_dom(), &query);
        let all = appointments(&handler);
        let added = all.last().unwrap();
        assert_eq!(added.cells.len(), 4);
        assert_eq!((added.start, added.end), (at(750), at(870)));
    }

    #[test]
    fn a_small_drag_in_one_slot_behaves_like_a_tap() {
        let (mut handler, _) = drag_fixture();
        let commands = create_drag(&mut handler, (2.0, 8.0), (2.0, 8.0));
        assert_eq!(field_value(&commands, Field::End), "12:00");
    }

    #[test]
    fn cancelling_a_create_drag_hides_the_preview() {
        let (mut handler, _) = drag_fixture();
        let (ox, oy) = grid_origin();
        press_on(element_event(
            EventType::PointerDown,
            Target::Surface.to_dom(),
            ox + 10.0,
            oy + 10.0,
        ));
        drag(&mut handler, ox + 10.0, oy + 3.0 * ROW_PX);
        let (_, commands) = process_gesture(&mut handler, Gesture::DragCancel);
        assert!(commands.iter().any(|c| matches!(c,
            Command::SetAttribute { id, attribute: Attribute::Hidden, .. } if *id == Target::Preview.to_dom())));
        assert!(handler.create.is_none());
    }

    #[test]
    fn the_zoom_slider_rescales_the_rows_and_redraws() {
        let (mut handler, _) = drag_fixture();
        let before = handler.placed.borrow()[0].base[1];
        let (_, commands) =
            process_element(&mut handler, EventType::Input, Target::Zoom.to_dom(), "3");
        assert_eq!(
            grid_template(&commands, StyleProperty::GridTemplateRows),
            [
                (Target::TimeAxis.to_dom(), String::from("var(--head-height) repeat(44, 3rem)")),
                (
                    Target::Surface.to_dom(),
                    String::from("var(--head-title) var(--head-location) calc(3rem * 44)")
                ),
            ]
        );
        let after = handler.placed.borrow()[0].base[1];
        assert_eq!(after, before / ROW_IN_REM * 3.0);
        assert!(
            process_element(&mut handler, EventType::Input, Target::Zoom.to_dom(), "3")
                .1
                .is_empty()
        );
        process_element(&mut handler, EventType::Input, Target::Zoom.to_dom(), "9");
        assert_eq!(handler.row_in_rem, ZOOM_MAX);
    }

    #[test]
    fn a_drag_after_zooming_still_snaps_to_slots() {
        let (mut handler, _) = drag_fixture();
        process_element(&mut handler, EventType::Input, Target::Zoom.to_dom(), "2.5");
        let (ox, oy) = grid_origin();
        let slot = 2.5 * REM;
        press_on(element_event(
            EventType::PointerDown,
            Target::Surface.to_dom(),
            ox + 10.0,
            oy + 5.0 * slot + 3.0,
        ));
        drag(&mut handler, ox + 10.0, oy + 7.0 * slot + 3.0);
        let commands = drag_end(&mut handler);
        assert_eq!(field_value(&commands, Field::Start), "10:15");
        assert_eq!(field_value(&commands, Field::End), "11:00");
    }

    #[test]
    fn tapping_the_header_does_not_open_a_form() {
        let (mut handler, _) = drag_fixture();
        let (ox, oy) = grid_origin();
        press_on(element_event(
            EventType::PointerDown,
            Target::Surface.to_dom(),
            ox + 10.0,
            oy - 5.0,
        ));
        let (_, commands) = process_gesture(&mut handler, Gesture::Tap);
        assert!(commands.is_empty());
    }

    #[test]
    fn submitting_a_new_form_adds_a_persisted_appointment() {
        let (mut handler, _) = with_store();
        handler.now_in_ms = 1_790_942_400_000;
        import_saved(&mut handler);
        let before = appointments(&handler).len();
        tap_empty(&mut handler, 0.0, 0.0);
        let date = display(today(), Language::Ja, YEAR_DAY, Format::Iso);
        let (open, close) = (at(600), at(660));
        let (start, end) = (
            display(add(today(), open).unwrap(), Language::Ja, HOUR_MINUTE, Format::Iso),
            display(add(today(), close).unwrap(), Language::Ja, HOUR_MINUTE, Format::Iso),
        );
        let query = form_query("Neo", &date, 1, &start, &end);
        let commands =
            process_element(&mut handler, EventType::Submit, Target::Form.to_dom(), &query).1;
        let all = appointments(&handler);
        assert_eq!(all.len(), before + 1);
        let added = all.last().unwrap();
        let id = *handler.appointment_ids().last().unwrap();
        assert_eq!((added.title.as_str(), added.start, added.end), ("Neo", open, close));
        assert_eq!(
            (added.types.clone(), added.status),
            (
                vec![handler.tags(Parent::Type)[0].head.get::<Identifier>()],
                handler.tags(Parent::Status)[0].head.get::<Identifier>()
            )
        );
        assert_ne!(added.head.get::<Identifier>(), Identifier::ZERO);
        assert_eq!(
            added.head.get::<object::Created>().0,
            from_unix_timestamp_in_ms(handler.now_in_ms as i64, Zone::ZERO),
            "a new record is created now"
        );
        assert!(handler.dirty());
        assert!(commands.iter().any(|c| matches!(c, Command::Close { .. })));
        assert!(pending(&handler) == 1);
        assert!(handler.dialog.is_none());
        let saved: Record<Appointment> = handler.store.as_ref().unwrap().decode(id).unwrap();
        assert_eq!(
            saved.head.get::<object::Modified>().0,
            from_unix_timestamp_in_ms(handler.now_in_ms as i64, Zone::ZERO)
        );
    }

    #[test]
    fn a_form_missing_a_field_is_rejected() {
        let (mut handler, base) = drag_fixture();
        tap_empty(&mut handler, 0.0, 0.0);
        let query = form_query(
            "x",
            &display(base, Language::Ja, YEAR_DAY, Format::Iso),
            1,
            "09:30",
            "10:30",
        );
        let missing = query.replace("&8=n", "");
        let commands =
            process_element(&mut handler, EventType::Submit, Target::Form.to_dom(), &missing).1;
        assert_eq!(text_of(&commands, &Target::Message.to_dom()).unwrap(), "入力を読み取れません");
        assert_eq!(appointments(&handler).len(), 2);
        assert!(matches!(handler.dialog, Some(object::Dialog::Entry(_))));
    }

    #[test]
    fn pressing_the_dialog_itself_keeps_the_modal_open() {
        let (mut handler, _) = drag_fixture();
        tap_empty(&mut handler, 0.0, 0.0);
        assert!(
            process_element(&mut handler, EventType::Click, Target::Dialog.to_dom(), "")
                .1
                .is_empty()
        );
        assert!(matches!(handler.dialog, Some(object::Dialog::Entry(_))));
    }

    fn modal_closed<S: Mount>(handler: &mut Handler<S>) -> Vec<Command> {
        let event = element_event(EventType::Close, Target::Dialog.to_dom(), 0.0, 0.0);
        handler.process_element(&event).1
    }

    #[test]
    fn closing_the_dialog_natively_clears_the_editing_state() {
        let (mut handler, _) = drag_fixture();
        tap_empty(&mut handler, 0.0, 0.0);
        assert!(matches!(handler.dialog, Some(object::Dialog::Entry(_))));
        assert!(modal_closed(&mut handler).is_empty());
        assert!(handler.dialog.is_none());
    }

    #[test]
    fn the_close_echo_of_an_app_closed_dialog_changes_nothing() {
        let (mut handler, _) = with_store();
        import_saved(&mut handler);
        tap_empty(&mut handler, 0.0, 0.0);
        let date = display(today(), Language::Ja, YEAR_DAY, Format::Iso);
        let (start, end) = (
            display(add(today(), at(600)).unwrap(), Language::Ja, HOUR_MINUTE, Format::Iso),
            display(add(today(), at(660)).unwrap(), Language::Ja, HOUR_MINUTE, Format::Iso),
        );
        let commands = process_element(
            &mut handler,
            EventType::Submit,
            Target::Form.to_dom(),
            &form_query("Neo", &date, 1, &start, &end),
        )
        .1;
        assert!(commands.iter().any(|c| matches!(c, Command::Close { .. })));
        assert!(handler.dialog.is_none());
        assert!(modal_closed(&mut handler).is_empty());
        assert!(handler.dialog.is_none());
    }

    #[test]
    fn the_dialog_follows_its_opener_and_each_form_reads_only_its_own_fields() {
        let credentials: Vec<(Id, Id)> = Authentication::list()
            .iter()
            .map(|&authentication| {
                (
                    authentication.to_dom::<{ Dialog::Authentication.number()[0] }>(),
                    authentication.to_input::<{ Dialog::Authentication.number()[0] }>(),
                )
            })
            .collect();
        let edits: Vec<Id> = Field::list()
            .iter()
            .flat_map(|&field| field.controls())
            .map(|target| target.to_dom())
            .collect();
        let unlock_query = "email=a%40example.jp&password=passphrase&1=x&8=n";
        for seed in 0..10 {
            let mut rng = Rng::new(seed);
            let (mut handler, _) = drag_fixture();
            let mut dom: Vec<(Id, Attribute, bool)> = Vec::new();
            for (label, input) in &credentials {
                dom.push((label.clone(), Attribute::Hidden, true));
                dom.push((input.clone(), Attribute::Disabled, true));
            }
            for id in &edits {
                dom.push((id.clone(), Attribute::Disabled, true));
            }
            dom.push((Target::List.to_dom(), Attribute::Hidden, true));
            dom.push((Target::Delete.to_dom(), Attribute::Hidden, true));
            dom.push((Target::Delete.to_dom(), Attribute::Disabled, true));
            let lookup = |dom: &[(Id, Attribute, bool)], id: &Id, attribute: Attribute| {
                dom.iter().rev().find(|(i, a, _)| i == id && *a == attribute).is_some_and(|e| e.2)
            };
            let mut checked = false;
            let mut submit_text = String::new();
            let mut unlocked = false;
            let mut model = 0u8;
            for step in 0..40 {
                let before = pending(&handler);
                let action = rng.below(6);
                let commands = match (action, model) {
                    (0, 0) => {
                        let event =
                            element_event(EventType::Change, Target::Unlock.to_dom(), 0.0, 0.0);
                        let commands = handler.process_element(&event).1;
                        let shown = matches!(commands.last(), Some(Command::ShowModal { .. }));
                        assert_eq!(shown, !unlocked, "{seed} {step}");
                        if unlocked {
                            unlocked = false;
                        } else {
                            model = 2;
                        }
                        commands
                    }
                    (1, 0) => {
                        model = 1;
                        tap_empty(&mut handler, rng.below(3) as f64, rng.below(4) as f64)
                    }
                    (2, _) => {
                        let commands = process_element(
                            &mut handler,
                            EventType::Click,
                            Target::Dialog.to_dom(),
                            "",
                        )
                        .1;
                        assert!(commands.is_empty(), "{seed} {step}");
                        commands
                    }
                    (3, _) => {
                        model = 0;
                        modal_closed(&mut handler)
                    }
                    (4, _) => {
                        let commands = process_element(
                            &mut handler,
                            EventType::Submit,
                            Target::Form.to_dom(),
                            unlock_query,
                        )
                        .1;
                        match model {
                            2 => {
                                assert!(
                                    commands.iter().any(|c| matches!(c, Command::Close { .. }))
                                );
                                model = 0;
                                unlocked = true;
                            }
                            1 => {
                                assert!(text_of(&commands, &Target::Message.to_dom()).is_some())
                            }
                            _ => assert!(commands.is_empty()),
                        }
                        commands
                    }
                    (5, _) => {
                        let commands = process_element(
                            &mut handler,
                            EventType::Submit,
                            Target::Form.to_dom(),
                            "1=x&8=n&email=a%40example.jp&create=on",
                        )
                        .1;
                        match model {
                            2 => assert!(
                                matches!(commands.as_slice(), [Command::Error { .. }]),
                                "{seed} {step}"
                            ),
                            0 => assert!(commands.is_empty(), "{seed} {step}"),
                            _ => {}
                        }
                        commands
                    }
                    _ => vec![],
                };
                assert_eq!(pending(&handler), before, "{seed} {step}");
                for command in &commands {
                    match command {
                        Command::SetAttribute { id, attribute: Attribute::Checked, .. }
                            if *id == Target::Unlock.to_dom() =>
                        {
                            checked = true;
                        }
                        Command::RemoveAttribute { id, attribute: Attribute::Checked }
                            if *id == Target::Unlock.to_dom() =>
                        {
                            checked = false;
                        }
                        Command::SetText { id, value } if *id == Target::Submit.to_dom() => {
                            submit_text = value.clone();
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
                let state = match handler.dialog {
                    None => 0,
                    Some(object::Dialog::Entry(_)) => 1,
                    Some(object::Dialog::Authentication) => 2,
                };
                assert_eq!(state, model, "{seed} {step}");
                assert_eq!(handler.keyring.is_unlocked(), unlocked, "{seed} {step}");
                assert_eq!(checked, unlocked, "{seed} {step}");
                if model == 0 {
                    continue;
                }
                let unlock = model == 2;
                assert_eq!(submit_text, if unlock { "ログイン" } else { "保存" }, "{seed} {step}");
                for (label, input) in &credentials {
                    assert_eq!(lookup(&dom, label, Attribute::Hidden), !unlock, "{seed} {step}");
                    assert_eq!(lookup(&dom, input, Attribute::Disabled), !unlock, "{seed} {step}");
                }
                for id in &edits {
                    assert_eq!(lookup(&dom, id, Attribute::Disabled), unlock, "{seed} {step}");
                }
                let list = Target::List.to_dom();
                assert_eq!(lookup(&dom, &list, Attribute::Hidden), unlock, "{seed} {step}");
                let delete = Target::Delete.to_dom();
                assert_eq!(lookup(&dom, &delete, Attribute::Disabled), unlock, "{seed} {step}");
                if unlock {
                    assert!(lookup(&dom, &delete, Attribute::Hidden), "{seed} {step}");
                }
            }
        }
    }

    #[test]
    fn reload_button_discards_pending_edits() {
        let (mut handler, _) = with_store();
        import_saved(&mut handler);
        let (id, before) = drag_first_card_by(&mut handler, 2.0 * ROW_PX);
        let commands =
            process_element(&mut handler, EventType::Click, Target::Reload.to_dom(), "").1;
        assert_eq!(handler.appointment(id).unwrap().start, before);
        assert_eq!(pending(&handler), 0);
        assert_eq!(
            states(
                &commands,
                &Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
                Attribute::Disabled
            ),
            [true]
        );
    }

    #[test]
    fn a_failed_save_reports_the_error_and_stays_dirty() {
        let mut handler = with_faulty_store();
        import_saved(&mut handler);
        drag_first_card_by(&mut handler, 2.0 * ROW_PX);
        handler.store.as_ref().unwrap().fail_writes_to.set(Some("log"));
        let commands = save_pressed(&mut handler).1;
        assert!(matches!(
            commands.as_slice(),
            [
                Command::Error { error: Error::FileStore(FileStoreError::InvalidState(_)) },
                Command::RemoveAttribute { attribute: Attribute::Checked, .. },
                Command::RemoveAttribute { attribute: Attribute::Disabled, .. },
            ]
        ));
        assert!(handler.dirty());
        handler.store.as_ref().unwrap().fail_writes_to.set(None);
        assert_eq!(
            states(
                &save_pressed(&mut handler).1,
                &Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
                Attribute::Disabled
            ),
            [true]
        );
        assert!(!handler.dirty());
    }

    #[test]
    fn closing_the_handler_releases_the_store() {
        let (mut handler, _) = with_store();
        import_saved(&mut handler);
        drag_first_card_by(&mut handler, 2.0 * ROW_PX);
        assert!(handler.close().is_empty());
        let (events, commands) = save_pressed(&mut handler);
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
    fn an_invalid_or_locked_handle_asks_for_a_new_one() {
        let (events, commands) = store::failed(STORE, FileStoreError::InvalidState(String::new()));
        assert!(
            matches!(events.as_slice(), [Event::StoreLost(id)] if id.name == "calendar" && id.version == STORE.version)
        );
        assert!(matches!(
            commands.as_slice(),
            [Command::Error { error: Error::FileStore(FileStoreError::InvalidState(_)) }]
        ));
        let (events, commands) =
            store::failed(STORE, FileStoreError::NoModificationAllowed(String::new()));
        assert!(matches!(events.as_slice(), [Event::StoreLost(_)]));
        assert!(matches!(
            commands.as_slice(),
            [Command::Error { error: Error::FileStore(FileStoreError::NoModificationAllowed(_)) }]
        ));
        let (events, commands) = store::failed(STORE, FileStoreError::QuotaExceeded(String::new()));
        assert!(events.is_empty());
        assert!(matches!(
            commands.as_slice(),
            [Command::Error { error: Error::FileStore(FileStoreError::QuotaExceeded(_)) }]
        ));
    }

    #[test]
    fn a_locked_store_at_startup_is_opened_again_without_fetching() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        handler
            .startup
            .push(Error::FileStore(FileStoreError::NoModificationAllowed(String::new())));
        let (events, commands) = handler.initial_draw();
        assert!(matches!(events.as_slice(), [Event::StoreLost(id)] if id.name == STORE.name));
        assert!(!commands.iter().any(|command| matches!(command, Command::Fetch { .. })));
        assert!(!handler.attached);

        let opened = block_on(MemoryStore::open(STORE, true));
        let (events, commands) = handler.process_opened(opened);
        assert!(events.is_empty());
        assert!(handler.attached);
        assert!(!commands.iter().any(|command| matches!(command, Command::Fetch { .. })));
    }

    fn import_saved<S: Mount>(handler: &mut Handler<S>) {
        read_sample(handler);
        save_pressed(handler);
    }

    fn save_pressed<S: Mount>(handler: &mut Handler<S>) -> (Vec<Event>, Vec<Command>) {
        let event = element_event(
            EventType::Change,
            Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
            10.0,
            10.0,
        );
        handler.process_element(&event)
    }

    #[test]
    fn a_lost_store_is_replaced_and_the_pending_edit_survives() {
        let (mut handler, disk) = with_store();
        import_saved(&mut handler);
        let (id, _) = drag_first_card_by(&mut handler, 2.0 * ROW_PX);
        let after = handler.appointment(id).unwrap().start;

        handler.close();
        let (events, _) = save_pressed(&mut handler);
        assert!(matches!(events.as_slice(), [Event::StoreLost(_)]));
        assert!(handler.process_lost().1.is_empty());
        assert!(save_pressed(&mut handler).1.is_empty());

        let reopened = handler.process_opened(Ok(disk.clone()));
        assert!(reopened.0.is_empty() && reopened.1.is_empty());
        assert!(handler.dirty());
        save_pressed(&mut handler);
        assert!(!handler.dirty());
        assert_eq!(committed(&disk, id).start, after);
    }

    #[test]
    fn a_store_that_cannot_be_reopened_asks_for_a_reload() {
        let (mut handler, _) = with_store();
        let failed = Err(FileStoreError::InvalidState(String::new()));
        let (_, commands) = handler.process_opened(failed);
        assert!(matches!(
            commands.as_slice(),
            [
                Command::Error { error: Error::FileStore(FileStoreError::InvalidState(_)) },
                Command::Reload
            ]
        ));
    }

    #[test]
    fn a_corrupt_store_is_reported_and_nothing_is_fetched_over_it() {
        let (mut seeding, disk) = with_store();
        import_saved(&mut seeding);
        let mut corrupting = MemoryStore::new(disk.clone()).unwrap();
        corrupting.set(seeding.appointment_ids()[0], b"{".to_vec());
        corrupting.save().unwrap();
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        handler.attach(MemoryStore::new(disk).unwrap());
        let (_, commands) = handler.initial_draw();
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::JsFn { name: FnName::ShowToast, .. }))
        );
        assert!(!commands.iter().any(|command| matches!(command, Command::Fetch { .. })));
    }

    #[test]
    fn save_and_discard_without_a_store_do_nothing() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        assert!(save_pressed(&mut handler).1.is_empty());
        assert!(handler.discard_commands().1.is_empty());
    }

    fn month_fixture(appointments: Vec<(u32, Record<Appointment>)>) -> Handler<MemoryStore> {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        load(&mut handler, appointments);
        process_element(&mut handler, EventType::Change, Target::Axis(Axis::Month).to_dom(), "");
        handler
    }

    fn month_first() -> Stamp {
        pack(0, 0, 0, 0, 28, 9, 2026, 0, 0)
    }

    fn month_point(day: u16, row: Option<u16>) -> (f64, f64) {
        let bx = Month::bbox(day, row).unwrap();
        let (ox, oy) = grid_origin();
        (
            ox + (bx.base()[0].get() + 0.5) * column_in_px(VIEWPORT, Day::Week.days(), REM),
            oy + (bx.base()[1].get() + 0.5) * ROW_IN_REM * REM,
        )
    }

    fn placed_ids<S: Mount>(handler: &Handler<S>) -> Vec<(u32, [f64; 2])> {
        handler
            .placed
            .borrow()
            .iter()
            .map(|placed| {
                let base = [placed.bx.base()[0].get(), placed.bx.base()[1].get()];
                (placed.id, base)
            })
            .collect()
    }

    fn rule_of(commands: &[Command]) -> Option<String> {
        commands.iter().find_map(|command| match command {
            Command::SetStyle {
                id,
                property: StyleProperty::Background,
                value: StyleValue::Text(text),
            } if *id == Target::BandList.to_dom() => Some(text.clone()),
            _ => None,
        })
    }

    #[test]
    fn row_rules_follow_the_hour_in_day_views_and_the_day_in_the_month_view() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        load(&mut handler, vec![]);
        let (_, commands) = handler.initial_draw();
        let hour = ROW_IN_REM * CLOCK.units_per_hour() as f64;
        assert!(rule_of(&commands).unwrap().ends_with(&format!("transparent {hour}rem)")));
        let commands = process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Month).to_dom(),
            "",
        )
        .1;
        assert!(rule_of(&commands).unwrap().ends_with(&format!("transparent {ROW_IN_REM}rem)")));
        let commands = handler.zoom("3");
        assert!(rule_of(&commands).unwrap().ends_with("transparent 3rem)"));
    }

    #[test]
    fn month_button_lays_out_weeks_inside_the_shared_frame() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        load(&mut handler, vec![]);
        let commands = process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Month).to_dom(),
            "",
        )
        .1;
        assert_eq!(handler.axis(), Axis::Month);
        assert_eq!(grid_template(&commands, StyleProperty::GridTemplateColumns), week_grid(7, 7));
        let count = Month::count();
        let axis = format!("var(--head-height) repeat({count}, {ROW_IN_REM}rem)");
        assert_eq!(
            grid_template(&commands, StyleProperty::GridTemplateRows),
            [
                (Target::TimeAxis.to_dom(), axis),
                (
                    Target::Surface.to_dom(),
                    format!(
                        "var(--head-title) var(--head-location) calc({ROW_IN_REM}rem * {count})"
                    )
                ),
            ]
        );
        assert_eq!(
            target_states(&commands, Attribute::Hidden)
                .into_iter()
                .filter_map(|(target, hidden)| hidden.then_some(target))
                .collect::<Vec<_>>(),
            (1..=28).map(Target::Location).collect::<Vec<_>>()
        );
        let text = |target: Target| text_of(&commands, &target.to_dom()).unwrap();
        assert_eq!(text(Target::DayTitle(1)), "月");
        assert_eq!(text(Target::DayTitle(7)), "日");
        assert_eq!(text(Target::Title), "28");
        assert_eq!(text(Target::BandLabel(1)), "28");
        assert_eq!(text(Target::BandLabel(4)), "10/1");
        assert_eq!(text(Target::BandLabel(35)), "11/1");
        assert_eq!(text(Target::AxisLabel(1, 2)), "9/28");
        assert_eq!(text(Target::AxisLabel(2, 2 + Month::ROWS + 1)), "10/5");
        assert_eq!(text(Target::AxisLabel(1, 3)), "");
        assert!(commands.iter().any(|command| matches!(command,
            Command::SetAttribute { id, attribute: Attribute::AriaCurrent, .. }
                if *id == Target::Band(5).to_dom())));
    }

    #[test]
    fn month_cards_stack_up_to_the_row_count_per_day_in_id_order() {
        let base = today();
        let handler = month_fixture(vec![
            appointment(5, &[(base, 101)], 540, 600),
            appointment(2, &[(base, 102)], 900, 960),
            appointment(9, &[(base, 103)], 600, 660),
            appointment(7, &[(base, 104)], 1100, 1160),
            appointment(3, &[(after(base, 1), 101), (after(base, 1), 102)], 600, 660),
            appointment(4, &[(after(base, -10), 101)], 600, 660),
            appointment(8, &[(after(base, 35), 101)], 600, 660),
        ]);
        assert_eq!(
            placed_ids(&handler),
            [(2, [4.0, 1.0]), (5, [4.0, 2.0]), (7, [4.0, 3.0]), (3, [5.0, 1.0])]
        );
        assert!(
            handler
                .placed
                .borrow()
                .iter()
                .all(|placed| placed.bx.offset()[0].get() == 1.0
                    && placed.bx.offset()[1].get() == 1.0)
        );
    }

    #[test]
    fn dragging_a_month_card_shifts_its_days_and_keeps_the_time_and_locations() {
        let base = today();
        let mut handler =
            month_fixture(vec![appointment(1, &[(base, 101), (after(base, 1), 102)], 600, 660)]);
        let (x, y) = month_point(4, Some(0));
        press_on(element_event(
            EventType::PointerDown,
            Target::CardPart(1, CardPart::Title).to_dom(),
            x,
            y,
        ));
        let (x, y) = month_point(13, Some(2));
        drag(&mut handler, x, y);
        drag_end(&mut handler);
        let moved = &appointments(&handler)[0];
        assert_eq!(
            moved.cells.clone(),
            [
                Cell { day: after(base, 9), spatial: Spatial(identifier(101)) },
                Cell { day: after(base, 10), spatial: Spatial(identifier(102)) },
            ]
        );
        assert_eq!((moved.start, moved.end), (at(600), at(660)));
        assert!(handler.dirty());
        assert_eq!(placed_ids(&handler), [(1, [6.0, 5.0]), (1, [0.0, 9.0])]);
    }

    #[test]
    fn tapping_an_empty_month_cell_opens_a_new_form_on_that_day() {
        let mut handler = month_fixture(vec![]);
        let (x, y) = month_point(10, Some(2));
        press_on(element_event(EventType::PointerDown, Target::Surface.to_dom(), x, y));
        let commands = process_gesture(&mut handler, Gesture::Tap).1;
        let value = |field| field_value(&commands, field);
        assert_eq!(value(Field::Date), "2026-10-08");
        assert_eq!(value(Field::Spatial), "1");
        assert_eq!(value(Field::Start), "09:00");
        assert_eq!(value(Field::End), "10:00");
    }

    #[test]
    fn tapping_a_month_date_opens_its_day_and_restores_the_time_axis() {
        let mut handler = month_fixture(vec![]);
        let (x, y) = month_point(9, None);
        press_on(element_event(EventType::PointerDown, Target::Surface.to_dom(), x, y));
        let commands = process_gesture(&mut handler, Gesture::Tap).1;
        assert_eq!(handler.axis(), Axis::Day(Day::Day));
        assert_eq!(handler.base(), after(month_first(), 9));
        assert_eq!(text_of(&commands, &Target::AxisLabel(1, 2).to_dom()).unwrap(), "09:00");
        assert_eq!(text_of(&commands, &Target::AxisLabel(2, 45).to_dom()).unwrap(), "19:45");
        assert!(commands.iter().any(|command| matches!(command,
            Command::SetAttribute { id, attribute: Attribute::Hidden, .. }
                if *id == Target::Band(4).to_dom())));
        assert!(handler.dialog.is_none());
    }

    #[test]
    fn the_zoom_slider_rescales_the_month_like_the_time_views() {
        let mut handler = month_fixture(vec![appointment(1, &[(today(), 101)], 600, 660)]);
        let before = card_box(&handler.card_commands(), 1).unwrap();
        let (_, commands) =
            process_element(&mut handler, EventType::Input, Target::Zoom.to_dom(), "3");
        let count = Month::count();
        assert_eq!(
            grid_template(&commands, StyleProperty::GridTemplateRows),
            [
                (Target::TimeAxis.to_dom(), format!("var(--head-height) repeat({count}, 3rem)")),
                (
                    Target::Surface.to_dom(),
                    format!("var(--head-title) var(--head-location) calc(3rem * {count})")
                ),
            ]
        );
        let after = card_box(&commands, 1).unwrap();
        assert_eq!((after.0, after.2), (before.0, before.2));
        assert_eq!((after.1, after.3), (before.1 / ROW_IN_REM as f32 * 3.0, 3.0 * REM as f32));
        let bx = Month::bbox(10, Some(2)).unwrap();
        let (ox, oy) = grid_origin();
        let x = ox + (bx.base()[0].get() + 0.5) * column_in_px(VIEWPORT, Day::Week.days(), REM);
        let y = oy + (bx.base()[1].get() + 0.5) * 3.0 * REM;
        press_on(element_event(EventType::PointerDown, Target::Surface.to_dom(), x, y));
        let commands = process_gesture(&mut handler, Gesture::Tap).1;
        assert_eq!(field_value(&commands, Field::Date), "2026-10-08");
    }

    #[test]
    fn page_steps_skip_the_span_of_each_view() {
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        for (view, page) in
            [(Axis::Day(Day::Day), 1), (Axis::Day(Day::ThreeDays), 3), (Axis::Day(Day::Week), 7)]
        {
            process_element(&mut handler, EventType::Change, Target::Axis(view).to_dom(), "");
            process_element(
                &mut handler,
                EventType::Click,
                Target::Step(StepButton::NextPage).to_dom(),
                "",
            );
            assert_eq!(diff(today(), handler.base(), TimeUnit::Day), page, "{view:?}");
            process_element(
                &mut handler,
                EventType::Click,
                Target::Step(StepButton::PreviousPage).to_dom(),
                "",
            );
            assert_eq!(handler.base(), today(), "{view:?}");
        }
    }

    #[test]
    fn month_steps_scroll_a_week_or_a_page() {
        let mut handler = month_fixture(vec![]);
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Target::Step(StepButton::Next).to_dom(),
            "",
        )
        .1;
        assert_eq!(text_of(&commands, &Target::BandLabel(1).to_dom()).unwrap(), "5");
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Target::Step(StepButton::NextPage).to_dom(),
            "",
        )
        .1;
        assert_eq!(text_of(&commands, &Target::BandLabel(1).to_dom()).unwrap(), "9");
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Target::Step(StepButton::PreviousPage).to_dom(),
            "",
        )
        .1;
        assert_eq!(text_of(&commands, &Target::BandLabel(1).to_dom()).unwrap(), "5");
        process_element(
            &mut handler,
            EventType::Change,
            Target::Axis(Axis::Day(Day::Week)).to_dom(),
            "",
        );
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Target::Step(StepButton::NextPage).to_dom(),
            "",
        )
        .1;
        assert_eq!(text_of(&commands, &Target::DayTitle(1).to_dom()).unwrap(), "10/16(金)");
    }

    #[test]
    fn options_follow_the_loaded_statuses_and_locations() {
        let (mut handler, _) = with_store();
        let commands = read_sample(&mut handler).1;
        assert_eq!(text_of(&commands, &Target::StatusOption(2).to_dom()).unwrap(), "Checked in");
        assert_eq!(text_of(&commands, &Target::SpatialOption(4).to_dom()).unwrap(), "Studio 4");
        assert_eq!(text_of(&commands, &Target::TypeOption(2).to_dom()).unwrap(), "Follow-up");

        let (handler, _) = drag_fixture();
        let commands = handler.option_commands();
        assert!(!commands.iter().any(|command| matches!(
            command,
            Command::SetAttribute { attribute: Attribute::Hidden, .. }
        )));
        let shown: Vec<Id> = commands
            .into_iter()
            .filter_map(|command| match command {
                Command::RemoveAttribute { id, attribute: Attribute::Hidden } => Some(id),
                _ => None,
            })
            .collect();
        let present = [Target::StatusOption(1), Target::TypeOption(1)]
            .into_iter()
            .chain((1..=4).map(Target::SpatialOption));
        assert_eq!(shown, present.map(Target::to_dom).collect::<Vec<_>>());
    }

    #[test]
    fn a_form_with_an_option_outside_the_data_is_rejected() {
        let (mut handler, base) = drag_fixture();
        let date = display(base, Language::Ja, YEAR_DAY, Format::Iso);
        for (query, message) in [
            (form_query("x", &date, 1, "10:00", "11:00").replace("&3=1", "&3=2"), "状態が不正です"),
            (form_query("x", &date, 5, "10:00", "11:00"), "場所が不正です"),
            (form_query("x", &date, 0, "10:00", "11:00"), "場所が不正です"),
        ] {
            tap_empty(&mut handler, 0.0, 6.0);
            let commands =
                process_element(&mut handler, EventType::Submit, Target::Form.to_dom(), &query).1;
            assert_eq!(text_of(&commands, &Target::Message.to_dom()).unwrap(), message);
        }
        assert_eq!(appointments(&handler).len(), 2);
    }

    #[test]
    fn random_interaction_keeps_the_store_the_dirty_flag_and_the_data_consistent() {
        let views =
            [Axis::Day(Day::Day), Axis::Day(Day::ThreeDays), Axis::Day(Day::Week), Axis::Month];
        for seed in 0..30 {
            let mut rng = Rng::new(seed);
            let (mut handler, disk) = with_store();
            import_saved(&mut handler);
            handler.card_commands();
            let mut saved = committed_appointments(&disk);
            for step in 0..60 {
                let context = format!("seed {seed} step {step}");
                match rng.below(14) {
                    0 => {
                        process_element(
                            &mut handler,
                            EventType::Change,
                            Target::Axis(views[rng.below(views.len())]).to_dom(),
                            "",
                        );
                    }
                    1 => {
                        process_element(
                            &mut handler,
                            EventType::Click,
                            Target::Step(StepButton::LIST[1 + rng.below(5)]).to_dom(),
                            "",
                        );
                    }
                    2..5 => {
                        let count = handler.placed.borrow().len();
                        if count > 0 {
                            let (x, y) = press(1 + rng.below(count) as u16);
                            let dx = rng.below(801) as f64 - 400.0;
                            let dy = rng.below(801) as f64 - 400.0;
                            drag(&mut handler, x + dx, y + dy);
                            if rng.chance(70) {
                                drag_end(&mut handler);
                            } else {
                                process_gesture(&mut handler, Gesture::DragCancel);
                            }
                        }
                    }
                    5 => {
                        tap_empty(&mut handler, rng.below(7) as f64, rng.below(40) as f64);
                    }
                    6 => {
                        let (ox, oy) = grid_origin();
                        let column = column_in_px(VIEWPORT, handler.columns(), REM);
                        let at = |rng: &mut Rng| {
                            (
                                ox + (rng.below(7) as f64 + 0.5) * column,
                                oy + (rng.below(40) as f64 + 0.5) * ROW_PX,
                            )
                        };
                        let (x, y) = at(&mut rng);
                        press_on(element_event(
                            EventType::PointerDown,
                            Target::Surface.to_dom(),
                            x,
                            y,
                        ));
                        let (x, y) = at(&mut rng);
                        drag(&mut handler, x, y);
                        drag_end(&mut handler);
                    }
                    7 => {
                        let day = after(today(), rng.below(21) as i64 - 10);
                        let titles = ["", "Neo", "x"];
                        let query = form_query(
                            titles[rng.below(titles.len())],
                            &display(day, Language::Ja, YEAR_DAY, Format::Iso),
                            1 + rng.below(5) as u32,
                            &format!("{:02}:{:02}", rng.below(24), rng.below(60)),
                            &format!("{:02}:{:02}", rng.below(24), rng.below(60)),
                        );
                        process_element(
                            &mut handler,
                            EventType::Submit,
                            Target::Form.to_dom(),
                            &query,
                        );
                    }
                    8 => {
                        save_pressed(&mut handler);
                        assert!(!handler.dirty(), "{context}: still dirty after save");
                        saved = appointments(&handler);
                        assert!(
                            committed_appointments(&disk) == saved,
                            "{context}: the store differs from what was saved"
                        );
                    }
                    9 => {
                        process_element(
                            &mut handler,
                            EventType::Click,
                            Target::Reload.to_dom(),
                            "",
                        );
                        assert!(!handler.dirty(), "{context}: still dirty after reload");
                    }
                    10 => {
                        let value = format!("{}", 1.0 + rng.below(9) as f64 / 4.0);
                        process_element(
                            &mut handler,
                            EventType::Input,
                            Target::Zoom.to_dom(),
                            &value,
                        );
                    }
                    _ => {
                        let count = handler.placed.borrow().len();
                        if count > 0 {
                            press_at(
                                1 + rng.below(count) as u16,
                                rng.below(160) as f64,
                                rng.below(120) as f64,
                            );
                            drag_by(
                                &mut handler,
                                rng.below(201) as f64 - 100.0,
                                rng.below(201) as f64 - 100.0,
                            );
                            drag_end(&mut handler);
                        }
                    }
                }
                if !handler.dirty() {
                    assert!(
                        appointments(&handler) == saved,
                        "{context}: clean but different from the last save"
                    );
                }
            }
            assert!(
                committed_appointments(&disk) == saved,
                "seed {seed}: the store changed without a save"
            );
        }
    }

    fn open_first_card<S: Mount>(handler: &mut Handler<S>) -> (u32, Vec<Command>) {
        handler.card_commands();
        let (id, base) = {
            let placed = handler.placed.borrow();
            (placed[0].id, placed[0].base)
        };
        let (ox, oy) = grid_origin();
        press_on(element_event(
            EventType::PointerDown,
            Target::CardPart(1, CardPart::Title).to_dom(),
            ox + base[0] + 40.0,
            oy + base[1] + 20.0,
        ));
        let commands = process_gesture(handler, Gesture::Tap).1;
        (id, commands)
    }

    #[test]
    fn the_delete_button_belongs_to_the_form_of_an_existing_appointment() {
        let (mut handler, _) = with_store();
        import_saved(&mut handler);
        let (_, commands) = open_first_card(&mut handler);
        assert_eq!(
            states(&commands, &Target::Delete.to_dom(), Attribute::Hidden).first().copied(),
            Some(false)
        );
        handler.process_element(&element_event(
            EventType::Close,
            Target::Dialog.to_dom(),
            0.0,
            0.0,
        ));
        let commands = tap_empty(&mut handler, 0.0, 0.0);
        assert_eq!(
            states(&commands, &Target::Delete.to_dom(), Attribute::Hidden).first().copied(),
            Some(true)
        );
        assert!(
            process_element(&mut handler, EventType::Click, Target::Delete.to_dom(), "")
                .1
                .is_empty()
        );
        assert!(
            matches!(handler.dialog, Some(object::Dialog::Entry(_))),
            "a new form has nothing to delete"
        );
        assert!(!handler.dirty());
    }

    #[test]
    fn a_deletion_waits_in_memory_for_the_sync_checkbox_like_an_edit() {
        let (mut handler, disk) = with_store();
        import_saved(&mut handler);
        let before = appointments(&handler).len();
        let (id, _) = open_first_card(&mut handler);
        let commands =
            process_element(&mut handler, EventType::Click, Target::Delete.to_dom(), "").1;
        assert!(commands.iter().any(|c| matches!(c, Command::Close { .. })));
        assert_eq!(
            states(
                &commands,
                &Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
                Attribute::Disabled
            ),
            [false]
        );
        assert!(handler.dialog.is_none());
        assert!(handler.dirty());
        assert_eq!(appointments(&handler).len(), before - 1);
        assert!(handler.appointment(id).is_none());
        assert_eq!(pending(&handler), 1);
        assert!(
            MemoryStore::new(disk.clone()).unwrap().decode::<Record<Appointment>>(id).is_some()
        );

        save_pressed(&mut handler);
        assert!(!handler.dirty());
        assert_eq!(pending(&handler), 0);
        assert!(
            MemoryStore::new(disk.clone()).unwrap().decode::<Record<Appointment>>(id).is_none()
        );
        let mut reloaded = Handler::<MemoryStore>::new(VIEWPORT, today(), REM);
        reloaded.attach(MemoryStore::new(disk).unwrap());
        assert_eq!(appointments(&reloaded).len(), before - 1);
    }

    #[test]
    fn reload_brings_a_deleted_appointment_back() {
        let (mut handler, disk) = with_store();
        import_saved(&mut handler);
        let before = appointments(&handler).len();
        let (id, _) = open_first_card(&mut handler);
        process_element(&mut handler, EventType::Click, Target::Delete.to_dom(), "");
        let commands =
            process_element(&mut handler, EventType::Click, Target::Reload.to_dom(), "").1;
        assert!(handler.appointment(id).is_some());
        assert_eq!(appointments(&handler).len(), before);
        assert!(!handler.dirty());
        assert_eq!(
            states(
                &commands,
                &Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
                Attribute::Disabled
            ),
            [true]
        );
        assert!(MemoryStore::new(disk).unwrap().decode::<Record<Appointment>>(id).is_some());
    }

    #[test]
    fn a_deleted_card_leaves_the_surface_and_the_others_stay() {
        let (mut handler, _) = drag_fixture();
        let shown = handler.placed.borrow().len();
        assert_eq!(shown, 2);
        press(1);
        process_gesture(&mut handler, Gesture::Tap);
        let commands =
            process_element(&mut handler, EventType::Click, Target::Delete.to_dom(), "").1;
        assert_eq!(
            target_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(target, hidden)| !hidden && matches!(target, Target::Card(_)))
                .count(),
            1
        );
        assert_eq!(
            text_of(&commands, &Target::CardPart(1, CardPart::Title).to_dom()).unwrap(),
            "t2"
        );
        assert_eq!(handler.placed.borrow().len(), 1);
    }

    #[test]
    fn deleting_a_location_leaves_its_appointments_as_they_were_and_they_read_as_unassigned() {
        let (mut handler, _) = drag_fixture();
        let stored = |handler: &Handler<MemoryStore>, id| {
            handler.store.as_ref().unwrap().get(id).map(<[u8]>::to_vec)
        };
        let appointment_1 = stored(&handler, 1);
        handler.store.as_mut().unwrap().delete(101);

        assert_eq!(stored(&handler, 1), appointment_1, "the referrer is not rewritten");
        assert_eq!(appointments(&handler).len(), 2);
        assert_eq!(
            target_states(&handler.card_commands(), Attribute::Hidden)
                .iter()
                .filter(|(target, hidden)| !hidden && matches!(target, Target::Card(_)))
                .count(),
            1
        );

        process_element(&mut handler, EventType::Change, Target::Axis(Axis::Month).to_dom(), "");
        assert_eq!(
            target_states(&handler.card_commands(), Attribute::Hidden)
                .iter()
                .filter(|(target, hidden)| !hidden && matches!(target, Target::Card(_)))
                .count(),
            2,
            "the month view shows the days only"
        );

        handler.edit_commands(1, 0);
        let commands = handler.edit_commands(1, 0);
        assert_eq!(
            value_of(&commands, &Target::Field(Field::Spatial).to_dom()),
            Some(String::new())
        );
        let query = form_query(
            "t1",
            &display(today(), Language::Ja, YEAR_DAY, Format::Iso),
            2,
            "10:00",
            "11:00",
        );
        let commands =
            process_element(&mut handler, EventType::Submit, Target::Form.to_dom(), &query).1;
        assert!(commands.iter().any(|c| matches!(c, Command::Close { .. })));
        let cells = handler.appointment(1).unwrap().body.cells;
        assert_eq!(cells, [Cell { day: today(), spatial: Spatial(identifier(103)) }]);
    }

    #[test]
    fn a_deleted_status_or_type_reads_as_none() {
        let (mut handler, _) = drag_fixture();
        let stored = handler.store.as_ref().unwrap().get(1).map(<[u8]>::to_vec);
        handler.store.as_mut().unwrap().delete(STATUS_KEY);
        handler.store.as_mut().unwrap().delete(TYPE_KEY);
        let commands = handler.card_commands();
        assert_eq!(
            text_of(&commands, &Target::CardPart(1, CardPart::Status).to_dom()).unwrap(),
            ""
        );
        assert_eq!(text_of(&commands, &Target::CardPart(1, CardPart::Type).to_dom()).unwrap(), "");
        assert_eq!(handler.store.as_ref().unwrap().get(1).map(<[u8]>::to_vec), stored);
        let commands = handler.edit_commands(1, 0);
        assert_eq!(
            value_of(&commands, &Target::Field(Field::Status).to_dom()),
            Some(String::new())
        );
        assert_eq!(value_of(&commands, &Target::Field(Field::Type).to_dom()), Some(String::new()));
    }
}
