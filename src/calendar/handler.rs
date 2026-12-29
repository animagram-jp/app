use alloc::{
    boxed::Box,
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::{
    cell::RefCell,
    mem::replace,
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
        self, CalendarError, Disputed, Entry, HOUR_MINUTE, Kind, MONTH_DAY,
        appointment::{Appointment, Cell, Field, Parent, Tag},
        grid::{self, AXES, Axis, CLOCK, Clock, Day, Grid, Month, draw_box, lane_box, lanes, span},
        import::{self, ImportError, Imported},
        page::{Dialog, Header, Page, StepButton, SurfaceList},
    },
    event::{
        self, Event, FileEvent, Handler as _, Keyring, Login, Opened, Response, file,
        gesture::{Gesture, Pointer},
        store::{self, Persistence},
    },
    file_store::{self, FileStore, Mount},
    host::{
        Attribute, Command, ElementEvent, EventType, Keyword, StyleProperty, StyleValue, Unit,
        VisibilityState,
    },
    object::{
        self, Authentication, Content, Form, Identifier, List, Preservation, Record, Toast,
        ToastPart,
        dispute::{self, Choice},
        identify, new_identifier,
    },
    parse, stringify,
    sync::{
        Cipher, Standing,
        link::{Context, Link, Notice},
    },
    time::{
        self, Format, Length, Stamp, Unit as TimeUnit, Zone, add, diff, display,
        from_unix_timestamp_in_ms, shift, sub, youbi,
    },
};

const AXIS_ELEMENT_MAX_COUNTS: [u16; 2] = [7, 4];
const OPTION_MAX_COUNT: u16 = 4;
const CHOICE_MAX_COUNT: u16 = Field::LIST.len() as u16 - 1;
const DAY_LIST: List = List::new(|n| Page::Day(n).to_dom(), AXIS_ELEMENT_MAX_COUNTS[0]);
const LOCATION_LIST: List = List::new(
    |n| Page::Location(n).to_dom(),
    AXIS_ELEMENT_MAX_COUNTS[0] * AXIS_ELEMENT_MAX_COUNTS[1],
);
const CARD_POOL: usize = 380;
const DRAG_Z_INDEX: i32 = 1000;
const HANDLE_IN_REM: f64 = 0.5;
const HANDLE_MAX: f64 = 0.35;
pub(super) const STORE_IDENTIFIER: file_store::Identifier =
    file_store::Identifier { name: "calendar", version: VERSION };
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

impl Content for Entry {
    fn display(&self, language: Language) -> &'static str {
        match (self, language) {
            (Self::Disputed(_), Language::En(_)) => "Apply",
            (Self::Disputed(_), Language::Ja) => "決定",
            (_, Language::En(_)) => "Save",
            (_, Language::Ja) => "保存",
        }
    }

    fn reveal(&self, language: Language) -> Vec<Command> {
        if let Self::Disputed(_) = self {
            return Self::conceal();
        }
        let mut commands = Choice::conceal::<{ Dialog::List.number()[0] }>(CHOICE_MAX_COUNT);
        commands.extend(Appointment::reveal::<{ Dialog::List.number()[0] }>(language));
        commands.push(if matches!(self, Self::New(_)) {
            Command::SetAttribute {
                id:        Page::Delete.to_dom(),
                attribute: Attribute::Hidden,
                value:     String::new(),
            }
        } else {
            Command::RemoveAttribute {
                id:        Page::Delete.to_dom(),
                attribute: Attribute::Hidden,
            }
        });
        commands.push(Command::RemoveAttribute {
            id:        Page::Delete.to_dom(),
            attribute: Attribute::Disabled,
        });
        commands
    }

    fn conceal() -> Vec<Command> {
        let mut commands = Vec::from([
            Command::SetText { id: Page::Heading.to_dom(), value: String::new() },
            Command::SetText { id: Page::Message.to_dom(), value: String::new() },
        ]);
        commands.extend(Choice::conceal::<{ Dialog::List.number()[0] }>(CHOICE_MAX_COUNT));
        commands.extend(Appointment::conceal::<{ Dialog::List.number()[0] }>());
        commands.push(Command::SetAttribute {
            id:        Page::Delete.to_dom(),
            attribute: Attribute::Hidden,
            value:     String::new(),
        });
        commands.push(Command::SetAttribute {
            id:        Page::Delete.to_dom(),
            attribute: Attribute::Disabled,
            value:     String::new(),
        });
        commands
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
    link:                 Link,
    stale:                bool,
    create:               Option<CreateDrag>,
    row_in_rem:           f64,
    drag:                 Option<Drag>,
    preservation:         Preservation<{ Header::Preservation.number()[0] }>,
    store:                Option<S>,
    attached:             bool,
    lost:                 Vec<(u32, Option<Vec<u8>>)>,
    startup:              Vec<Error>,
    store_identifier:     file_store::Identifier,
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
        self.store = Some(store);
        self.locations = self.count_locations();
        self.fit_rectgrid();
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
        self.store.as_ref().is_some_and(|store| {
            store.range(0, u32::MAX).any(|(_, bytes)| {
                Record::<Tag>::matches(bytes) || Record::<Appointment>::matches(bytes)
            })
        })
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
            link: Link::new(STORE_IDENTIFIER.name),
            stale: false,
            create: None,
            row_in_rem: ROW_IN_REM,
            drag: None,
            preservation: Preservation::new(Persistence::Stored),
            store: None,
            attached: false,
            lost: Vec::new(),
            startup: Vec::new(),
            store_identifier: STORE_IDENTIFIER,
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
        let page = Page::from_dom(&event.id);
        let Some(Page::Card(n)) = page else {
            if page == Some(Page::Surface) {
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
        let bx = self.appointment(placed.id)?.bbox(
            self.base,
            &self.grid(),
            &self.tags(Parent::Location),
        )?;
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

    fn drag(&mut self, x: f64, y: f64) -> Vec<Command> {
        let Some(drag) = self.drag.as_mut() else {
            return self.create_drag(x, y);
        };
        let first = !drag.moved;
        drag.moved = true;
        let n = drag.n;
        let mut commands = vec![];
        if first {
            commands.push(Command::SetStyle {
                id:       Page::Card(n).to_dom(),
                property: StyleProperty::ZIndex,
                value:    StyleValue::Integer(DRAG_Z_INDEX),
            });
            if let DragKind::Resize { corner, .. } = &drag.kind
                && let Some(cursor) = corner_cursor(*corner)
            {
                commands.push(Command::SetStyle {
                    id:       Page::Card(n).to_dom(),
                    property: StyleProperty::Cursor,
                    value:    StyleValue::Keyword(cursor),
                });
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
                commands.push(Command::SetStyle {
                    id:       Page::Card(n).to_dom(),
                    property: StyleProperty::Translate,
                    value:    StyleValue::List(vec![
                        rem(px[0].get(), self.rem_in_px),
                        rem(px[1].get(), self.rem_in_px),
                    ]),
                });
            }
            DragKind::Resize { .. } => {
                if let Some(resized) = self.resized_box(drag, [x, y]) {
                    commands.extend(self.draw_box(Page::Card(n), &resized));
                }
            }
        }
        commands
    }

    fn draw_box(&self, page: Page, bx: &BBox<2>) -> Vec<Command> {
        let resolved = self.rectgrid.box_as_px(&[*bx]);
        let Some([Ok((x, width)), Ok((y, height))]) = resolved.first() else {
            return vec![];
        };
        let rem = |length: &Px| length.get() / self.rem_in_px;
        draw_box(&page.to_dom(), [rem(x), rem(y)], [rem(width), rem(height)]).into()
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
                .and_then(|target| self.move_appointment(&drag, target)),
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
        heading: &str,
        draft: &Appointment,
        cell: usize,
    ) -> Vec<Command> {
        if !self.loaded() {
            return vec![];
        }
        let mut commands = vec![
            Command::SetText { id: Page::Heading.to_dom(), value: String::from(heading) },
            Command::SetText { id: Page::Message.to_dom(), value: String::new() },
        ];
        commands.extend(draft.draw_form::<{ Dialog::List.number()[0] }>(
            cell,
            &self.tags(Parent::Location),
            &self.tags(Parent::Status),
            &self.tags(Parent::Type),
            self.language,
        ));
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
        let drawn = self.draw_box(Page::Preview, &bx);
        if drawn.is_empty() {
            return vec![];
        }
        let mut commands = vec![Command::RemoveAttribute {
            id:        Page::Preview.to_dom(),
            attribute: Attribute::Hidden,
        }];
        commands.extend(drawn);
        commands
    }

    fn finish_create(&mut self, origin: Option<&ElementEvent>) -> Vec<Command> {
        let Some(create) = self.create.take() else {
            return vec![];
        };
        let mut commands = vec![Command::SetAttribute {
            id:        Page::Preview.to_dom(),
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
            .map(|cell| Cell::locate(self.base, (i32::from(cell.day), cell.spatial), &locations))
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
        self.form_commands(Entry::New(cells), "新規", &draft, 0)
    }

    fn create_commands(&mut self, origin: &ElementEvent) -> Vec<Command> {
        if Page::from_dom(&origin.id) != Some(Page::Surface) {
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
            let start = self.clock.clamp_start(Length::ZERO, NEW_UNITS);
            let end =
                self.clock.time(self.clock.unit(start) + NEW_UNITS).unwrap_or(self.clock.end());
            let Some(cell) = self
                .first_day()
                .and_then(|first| Cell::locate(first, (i32::from(day), 0), &locations))
            else {
                return vec![];
            };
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
        let start = grid.clock.clamp_start(time, NEW_UNITS);
        let end = grid.clock.time(grid.clock.unit(start) + NEW_UNITS).unwrap_or(grid.clock.end());
        let place = (i32::from(cell.day), cell.spatial);
        let Some(cell) = Cell::locate(self.base, place, &locations) else {
            return vec![];
        };
        self.new_form(vec![cell], start, end)
    }

    fn edit_commands(&mut self, id: u32, cell: usize) -> Vec<Command> {
        let Some(entry) = self.appointment(id) else {
            return vec![];
        };
        if entry.cells.is_empty() {
            return vec![];
        }
        let cell = if cell < entry.cells.len() { cell } else { 0 };
        self.form_commands(Entry::Existing(id), "", &entry, cell)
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
        commands.extend(self.dialog.take().map(|dialog| dialog.hide()).unwrap_or_default());
        commands.extend(self.card_commands());
        commands
    }

    fn unlock_commands(&mut self) -> Vec<Command> {
        let dialog = object::Dialog::Authentication;
        let commands = dialog.show(self.language);
        self.dialog = Some(dialog);
        commands
    }

    fn reject(message: &str) -> Vec<Command> {
        vec![Command::SetText { id: Page::Message.to_dom(), value: String::from(message) }]
    }

    fn submit(&mut self, value: &str) -> Vec<Command> {
        let Some(object::Dialog::Entry(entry)) = self.dialog.clone() else {
            return vec![];
        };
        if let Entry::Disputed(disputed) = &entry {
            return self.resolve(disputed, value);
        }
        if !self.loaded() {
            return Self::reject("データがありません");
        }
        let draft = match Appointment::decode_form(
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
                commands.extend(self.dialog.take().map(|dialog| dialog.hide()).unwrap_or_default());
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
        match entry {
            Entry::New(cells) => {
                let mut appointment = Appointment { cells, ..draft.clone() };
                appointment.edit(draft, &locations)?;
                let store = self.store.as_mut().ok_or("データがありません")?;
                let id = store.issue_id();
                let mut entry = Record::new(appointment);
                entry.head.stamp(self.now_in_ms);
                entry.head.set(new_identifier(self.now_in_ms));
                Ok((id, entry))
            }
            Entry::Existing(id) => {
                let mut entry = self.appointment(id).ok_or("予約がありません")?;
                entry.edit(draft, &locations)?;
                Ok((id, entry))
            }
            Entry::Disputed(_) => Err("入力を読み取れません"),
        }
    }

    fn disputes(&self) -> Vec<Disputed> {
        self.store.as_ref().map(Disputed::list).unwrap_or_default()
    }

    fn draw_dispute(&mut self, disputed: Disputed) -> Vec<Command> {
        let tags =
            self.store.as_ref().and_then(|store| store::list(store).ok()).unwrap_or_default();
        let (heading, choices) =
            (String::from(disputed.title()), disputed.choices(&tags, self.language));
        let dialog = object::Dialog::Entry(Entry::Disputed(Box::new(disputed)));
        let mut commands = dialog.draw(self.language);
        commands.extend(Choice::reveal::<{ Dialog::List.number()[0] }>(
            &choices,
            CHOICE_MAX_COUNT,
            self.language,
        ));
        commands.extend([
            Command::SetText { id: Page::Heading.to_dom(), value: heading },
            Command::SetText {
                id:    Page::Message.to_dom(),
                value: String::from(dispute::explain(self.language)),
            },
        ]);
        self.dialog = Some(dialog);
        commands
    }

    fn show_dispute(&mut self) -> Vec<Command> {
        let Some(disputed) = self.disputes().into_iter().next() else {
            return vec![];
        };
        let mut commands = self.draw_dispute(disputed);
        commands.push(Command::ShowModal { id: Page::Dialog.to_dom() });
        commands
    }

    fn resolve(&mut self, disputed: &Disputed, value: &str) -> Vec<Command> {
        let mut commands = Vec::new();
        if self.disputes().contains(disputed)
            && let Some(store) = self.store.as_mut()
        {
            disputed.resolve(store, &Choice::decode(value), self.now_in_ms);
            commands.extend(self.mark_dirty());
            commands.extend(self.redraw());
        }
        commands.extend(match self.disputes().into_iter().next() {
            Some(next) => self.draw_dispute(next),
            None => self.dialog.take().map(|dialog| dialog.hide()).unwrap_or_default(),
        });
        commands
    }

    fn redraw(&mut self) -> Vec<Command> {
        self.locations = self.count_locations();
        self.fit_rectgrid();
        let mut commands = self.draw_records();
        commands.extend(self.option_commands());
        commands
    }

    fn editing(&self) -> bool {
        self.dialog.is_some() || self.drag.is_some() || self.create.is_some()
    }

    fn drag_cancel(&mut self) -> Vec<Command> {
        let Some(drag) = self.drag.take() else {
            self.create = None;
            return vec![Command::SetAttribute {
                id:        Page::Preview.to_dom(),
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
            id:       Page::Card(drag.n).to_dom(),
            property: StyleProperty::ZIndex,
        }];
        if matches!(drag.kind, DragKind::Resize { .. }) {
            commands.push(Command::RemoveStyle {
                id:       Page::Card(drag.n).to_dom(),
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
        let [columns, rows] = [0, 1]
            .map(|d: usize| corner[d].map(|_| span(bx.base()[d].get(), bx.offset()[d].get())));
        let mut entry = self.appointment(id)?;
        let (grid, locations) = (self.grid(), self.tags(Parent::Location));
        entry.body = entry.resize(columns, rows, self.base, &grid, &locations)?;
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
        entry.body = entry.shift((delta, 0), &self.tags(Parent::Location))?;
        Some(entry)
    }

    fn move_appointment(
        &self,
        drag: &Drag,
        target: (grid::Cell, Length),
    ) -> Option<Record<Appointment>> {
        let mut entry = self.appointment(drag.id)?;
        let (grid, locations) = (self.grid(), self.tags(Parent::Location));
        entry.body = entry.move_to(drag.cell, target, self.base, &grid, &locations)?;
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

    fn draw_location(&self, locations: &[Record<Tag>], n: u16) -> Command {
        let cell = Grid::new(Day::Week.days(), self.locations, self.clock).cell(n - 1);
        Tag::draw_name::<{ SurfaceList::Location.number()[0] }>(
            n,
            cell.and_then(|cell| locations.get(usize::from(cell.spatial))),
        )
    }

    fn loaded_commands(&self) -> Vec<Command> {
        let mut commands = self.option_commands();
        commands.extend(self.band_commands());
        commands.extend(self.card_commands());
        commands
    }

    fn option_commands(&self) -> Vec<Command> {
        let mut commands = Vec::new();
        for parent in [Parent::Status, Parent::Type, Parent::Location] {
            let tags = self.tags(parent);
            for (tag, n) in tags.iter().zip(1..=OPTION_MAX_COUNT) {
                commands.extend(Tag::draw_option::<{ Dialog::List.number()[0] }>(n, tag));
            }
            commands.extend((1..=OPTION_MAX_COUNT).skip(tags.len()).map(|n| {
                Command::SetAttribute {
                    id:        Tag::to_option::<{ Dialog::List.number()[0] }>(parent, n),
                    attribute: Attribute::Hidden,
                    value:     String::new(),
                }
            }));
        }
        commands
    }

    fn visible_cards(&self, entries: &BTreeMap<u32, Record<Appointment>>) -> Vec<Card> {
        let locations = self.tags(Parent::Location);
        let grid = self.grid();
        let mut columns: BTreeMap<u16, Vec<(u32, usize, Length, Length)>> = BTreeMap::new();
        let mut extent: BTreeMap<u32, (i32, i32)> = BTreeMap::new();
        for (&id, entry) in entries {
            let Some((start, end)) = grid.clock.clip(entry.start, entry.end) else {
                continue;
            };
            let cells = entry.locate_cells(self.base, &locations);
            for (cell_index, cell) in cells.into_iter().enumerate() {
                let Some((offset, spatial)) = cell else {
                    continue;
                };
                let flat = grid.flat(offset, spatial);
                let range = extent.entry(id).or_insert((flat, flat));
                *range = (range.0.min(flat), range.1.max(flat));
                let Ok(day) = u16::try_from(offset) else {
                    continue;
                };
                let Some(unit) = grid.unit(grid::Cell { day, spatial }) else {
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

    fn month_cards(&self, entries: &BTreeMap<u32, Record<Appointment>>) -> Vec<Card> {
        let Some(first) = self.first_day() else {
            return Vec::new();
        };
        let mut days: BTreeMap<u16, Vec<(u32, usize)>> = BTreeMap::new();
        for (&id, entry) in entries {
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
        let rem = |length: Px| length.get() / self.rem_in_px;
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
                id:        Page::Band(n).to_dom(),
                attribute: Attribute::Hidden,
            });
            commands.extend(draw_box(
                &Page::Band(n).to_dom(),
                [rem(x), rem(y)],
                [rem(width), rem(height)],
            ));
            let BandKind::Date(day) = band.kind;
            let scope = if day.get::<time::Day>().0.value() == 1 {
                MONTH_DAY
            } else {
                (TimeUnit::Day, TimeUnit::Day)
            };
            let label = display(day, self.language, scope, Format::WithoutYoubi);
            let current = day == self.today;
            commands.push(Command::SetText { id: Page::BandLabel(n).to_dom(), value: label });
            commands.push(if current {
                Command::SetAttribute {
                    id:        Page::Band(n).to_dom(),
                    attribute: Attribute::AriaCurrent,
                    value:     String::from("date"),
                }
            } else {
                Command::RemoveAttribute {
                    id:        Page::Band(n).to_dom(),
                    attribute: Attribute::AriaCurrent,
                }
            });
        }
        let shown = self.bands.borrow().len() as u16;
        for n in placed.len() as u16 + 1..=shown {
            commands.push(Command::SetAttribute {
                id:        Page::Band(n).to_dom(),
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
        let entries: BTreeMap<u32, Record<Appointment>> = self
            .appointment_ids()
            .into_iter()
            .filter_map(|id| Some((id, self.appointment(id)?)))
            .collect();
        let (statuses, types) = (self.tags(Parent::Status), self.tags(Parent::Type));
        let disputes = self.disputes();
        let disputed: Vec<u32> = disputes
            .iter()
            .filter_map(|disputed| match disputed {
                Disputed::Appointment(dispute) => Some(dispute.subject),
                Disputed::Tag(_) => None,
            })
            .collect();
        let cards =
            if self.month() { self.month_cards(&entries) } else { self.visible_cards(&entries) };
        let rem = |length: Px| length.get() / self.rem_in_px;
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
            commands.extend(entries[&card.id].draw_card::<{ SurfaceList::Card.number()[0] }>(
                n,
                ([rem(x), rem(y)], [rem(width), rem(height)]),
                &statuses,
                &types,
                disputed.contains(&card.id),
                self.language,
            ));
        }
        let shown = self.placed.borrow().len() as u16;
        for n in placed.len() as u16 + 1..=shown {
            commands.push(Command::SetAttribute {
                id:        Page::Card(n).to_dom(),
                attribute: Attribute::Hidden,
                value:     String::new(),
            });
        }
        *self.placed.borrow_mut() = placed;
        commands.extend(self.draw_conflict(disputes.len()));
        commands
    }

    fn draw_conflict(&self, count: usize) -> [Command; 2] {
        let id = Page::Conflict.to_dom();
        [
            Command::SetText {
                id:    id.clone(),
                value: format!("{} {count}", dispute::display(self.language)),
            },
            if count == 0 {
                Command::SetAttribute { id, attribute: Attribute::Hidden, value: String::new() }
            } else {
                Command::RemoveAttribute { id, attribute: Attribute::Hidden }
            },
        ]
    }

    fn mark_dirty(&mut self) -> Vec<Command> {
        if self.preservation.saved() {
            self.preservation.mark(Persistence::Unsaved)
        } else {
            vec![]
        }
    }

    fn persist(&mut self, id: u32, mut entry: Record<Appointment>) {
        if let Some(store) = self.store.as_mut() {
            entry.head.touch(self.now_in_ms);
            store.encode(id, &entry);
        }
    }

    pub fn dirty(&self) -> bool {
        !self.preservation.saved()
    }

    fn attachment_commands(&self) -> Vec<Command> {
        let controls = [Page::Import.to_dom(), Page::Reload.to_dom()];
        let mut commands = self.preservation.draw();
        if self.store.is_some() {
            commands.extend(
                controls.map(|id| Command::RemoveAttribute { id, attribute: Attribute::Disabled }),
            );
        } else {
            let preservation = Preservation::<{ Header::Preservation.number()[0] }>::to_dom();
            commands.extend([preservation].into_iter().chain(controls).map(|id| {
                Command::SetAttribute { id, attribute: Attribute::Disabled, value: String::new() }
            }));
        }
        commands
    }

    fn header_commands(&self) -> Vec<Command> {
        let mut commands: Vec<Command> = AXES
            .iter()
            .map(|&axis| Command::SetText {
                id:    Page::AxisName(axis).to_dom(),
                value: axis.display(self.language).into(),
            })
            .collect();
        let today = Page::Step(StepButton::Today);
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
        let mut commands = self.draw_dates();
        commands.extend(self.band_commands());
        commands.extend(self.card_commands());
        commands
    }

    fn draw_dates(&self) -> Vec<Command> {
        let Some(first) = self.first_day() else {
            return Vec::new();
        };
        let days = self.axis.days();
        let mut commands: Vec<Command> = (1..=days)
            .map(|n| Command::SetText {
                id:    Page::DayTitle(n).to_dom(),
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
        commands.push(Command::SetText { id: Page::Title.to_dom(), value });
        if self.month() {
            commands.extend(self.axis_commands());
        }
        commands
    }

    fn grid(&self) -> Grid {
        Grid::new(self.axis.days(), self.locations, self.clock)
    }

    fn count_locations(&self) -> u16 {
        (self.tags(Parent::Location).len() as u16).min(AXIS_ELEMENT_MAX_COUNTS[1])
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
        let mut commands = self.draw_frame();
        commands.extend(self.draw_records());
        commands
    }

    fn row_commands(&self) -> Vec<Command> {
        let rem = stringify(&RowInRem(self.row_in_rem));
        let count = if self.month() { Month::count() } else { self.clock.count() };
        let rows_per_rule = if self.month() { 1 } else { self.clock.units_per_hour() };
        let rule = stringify(&RowInRem(self.row_in_rem * rows_per_rule as f64));
        let axis = format!("var(--head-height) repeat({count}, {rem}rem)");
        vec![
            Command::SetStyle {
                id:       Page::BandList.to_dom(),
                property: StyleProperty::Background,
                value:    StyleValue::Text(format!(
                    "repeating-linear-gradient(to bottom, rgb(from var(--color-paper-mix) r g b) 0, rgb(from var(--color-paper-mix) r g b) 1px, transparent 1px, transparent {rule}rem)"
                )),
            },
            Command::SetStyle {
                id:       Page::TimeAxis.to_dom(),
                property: StyleProperty::GridTemplateRows,
                value:    StyleValue::Text(axis),
            },
            Command::SetStyle {
                id:       Page::Surface.to_dom(),
                property: StyleProperty::GridTemplateRows,
                value:    StyleValue::Text(format!(
                    "var(--head-title) var(--head-location) calc({rem}rem * {count})"
                )),
            },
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
                    id:    Page::AxisLabel(side, row + 2).to_dom(),
                    value: value.clone(),
                });
            }
        }
        commands
    }

    fn draw_frame(&self) -> Vec<Command> {
        let days = self.axis.days();
        let mut commands = vec![Command::SetStyle {
            id:       Page::DayList.to_dom(),
            property: StyleProperty::GridTemplateColumns,
            value:    StyleValue::Text(format!("repeat({days}, 1fr)")),
        }];
        commands.extend(DAY_LIST.show(days));
        commands.extend(self.draw_dates());
        for axis in AXES {
            commands.push(if axis == self.axis {
                Command::SetAttribute {
                    id:        Page::Axis(axis).to_dom(),
                    attribute: Attribute::Checked,
                    value:     String::new(),
                }
            } else {
                Command::RemoveAttribute {
                    id:        Page::Axis(axis).to_dom(),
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

    fn draw_locations(&self) -> Vec<Command> {
        let columns = self.columns();
        let mut commands = vec![Command::SetStyle {
            id:       Page::Surface.to_dom(),
            property: StyleProperty::GridTemplateColumns,
            value:    StyleValue::Text(format!(
                "repeat({columns}, minmax(var(--column-width), 1fr))"
            )),
        }];
        let locations = self.tags(Parent::Location);
        commands.extend(LOCATION_LIST.show(if self.month() { 0 } else { columns }));
        for n in 1..=AXIS_ELEMENT_MAX_COUNTS[0] * AXIS_ELEMENT_MAX_COUNTS[1] {
            commands.push(self.draw_location(&locations, n));
        }
        commands
    }

    fn draw_records(&self) -> Vec<Command> {
        let mut commands = self.draw_locations();
        commands.extend(self.band_commands());
        commands.extend(self.card_commands());
        commands
    }
}

impl<S: Mount> Handler<S> {
    fn click_control(&mut self, page: Page) -> (Vec<Event>, Vec<Command>) {
        match page {
            Page::Step(button) => {
                self.base = match button {
                    StepButton::Today => self.today,
                    _ => {
                        shift(self.base, TimeUnit::Day, self.step_days(button)).unwrap_or(self.base)
                    }
                };
                (vec![], self.date_commands())
            }
            Page::Toast(ToastPart::Slot(n)) => (vec![], vec![Toast::hide(n)]),
            Page::LanguageOption(l) => {
                self.language = l;
                let mut commands = self.date_commands();
                commands.extend(self.header_commands());
                commands.push(object::Language::<
                    { Header::Language.number()[0] },
                    { Header::Language.number()[1] },
                >::draw(l));
                (vec![], commands)
            }
            Page::Delete => (vec![], self.delete_commands()),
            Page::Reload => self.discard_commands(),
            Page::Conflict => (vec![], self.show_dispute()),
            _ => (vec![], vec![]),
        }
    }

    fn save_commands(&mut self) -> (Vec<Event>, Vec<Command>) {
        let Some(store) = self.store.as_mut() else {
            return (vec![], vec![]);
        };
        if self.link.standing() == Some(Standing::Settled) {
            for id in Disputed::settled(store) {
                store.delete(id);
            }
        }
        if let Err(error) = store.save() {
            let (events, mut commands) = store::failed(self.store_identifier, error);
            commands.extend(self.preservation.mark(Persistence::Unsaved));
            return (events, commands);
        }
        let commands = self.preservation.mark(Persistence::Stored);
        self.synchronize_after(commands, Link::start)
    }

    pub fn discard_commands(&mut self) -> (Vec<Event>, Vec<Command>) {
        let Some(store) = self.store.as_mut() else {
            return (vec![], vec![]);
        };
        if let Err(error) = store.discard() {
            return store::failed(self.store_identifier, error);
        }
        let mut commands = self.redraw();
        commands.extend(self.preservation.mark(Persistence::Stored));
        self.synchronize_after(commands, Link::start)
    }

    pub(super) fn set_imported(store: &mut S, mut imported: Imported) -> Result<bool, ImportError> {
        let tags = imported.tags.iter().map(|t| (t.head.get::<Identifier>(), Some(t.parent)));
        let appointments = imported.appointments.iter().map(|a| (a.head.get::<Identifier>(), None));
        let schemas: BTreeMap<Identifier, Option<Parent>> = tags.chain(appointments).collect();
        for (_, bytes) in store.range(0, u32::MAX) {
            let Some((identifier, schema)) =
                identify(bytes).and_then(|i| Some((i, *schemas.get(&i)?)))
            else {
                continue;
            };
            let agrees = match Kind::from(bytes[0]) {
                Kind::Tag => schema.is_some_and(|parent| {
                    parse::<Record<Tag>>(bytes).is_none_or(|present| present.parent == parent)
                }),
                Kind::Appointment => schema.is_none(),
                Kind::Other | Kind::TagConflict | Kind::AppointmentConflict => true,
            };
            if !agrees {
                return Err(ImportError::Value {
                    kind: String::from("identifier"),
                    text: identifier.to_string(),
                });
            }
        }
        let tags = Self::set(store, &mut imported.tags);
        let appointments = Self::set(store, &mut imported.appointments);
        Ok(tags || appointments)
    }

    fn import_commands(&mut self, body: &[u8]) -> Result<Vec<Command>, ImportError> {
        let Some(store) = self.store.as_mut() else {
            return Ok(vec![]);
        };
        if Self::set_imported(store, import::import(body, self.now_in_ms)?)? {
            Ok(self.preservation.mark(Persistence::Unsaved))
        } else {
            Ok(vec![])
        }
    }

    fn log_out(&mut self) -> Vec<Command> {
        let mut commands = self.lock();
        self.link.stop();
        commands.push(self.draw_lock());
        commands.extend(self.mark_saved(Persistence::Stored));
        commands
    }

    fn mark_saved(&mut self, persistence: Persistence) -> Vec<Command> {
        if self.preservation.saved() && self.preservation.persistence() != persistence {
            self.preservation.mark(persistence)
        } else {
            vec![]
        }
    }

    fn synchronize<O>(
        &mut self,
        act: impl FnOnce(&mut Link, Option<Context<'_, S, Cipher<CalendarError>>>) -> O,
    ) -> O {
        let editing = self.editing();
        let Self { link, store, keyring, now_in_ms, .. } = self;
        let context = store.as_mut().zip(keyring.session()).map(|(store, session)| Context {
            store,
            user: session.user,
            codec: Cipher::new(session.root(), STORE_IDENTIFIER.name, calendar::merge, *now_in_ms),
            editing,
            now_in_ms: *now_in_ms,
        });
        act(link, context)
    }

    fn synchronize_after(
        &mut self,
        mut commands: Vec<Command>,
        act: impl FnOnce(
            &mut Link,
            Option<Context<'_, S, Cipher<CalendarError>>>,
        ) -> (Vec<Notice>, Vec<Command>),
    ) -> (Vec<Event>, Vec<Command>) {
        let output = self.synchronize(act);
        let (events, announced) = self.announce(output);
        commands.extend(announced);
        (events, commands)
    }

    fn announce(
        &mut self,
        (notices, mut commands): (Vec<Notice>, Vec<Command>),
    ) -> (Vec<Event>, Vec<Command>) {
        let mut events = Vec::new();
        for notice in notices {
            if let Some(message) = notice.display(self.language) {
                commands.extend(self.toast.show(message));
            }
            commands.extend(match notice {
                Notice::Changed => self.redraw(),
                Notice::Settled => self.mark_saved(Persistence::Synced),
                Notice::Blocked { .. } | Notice::Failed => self.mark_saved(Persistence::Stored),
                Notice::Unauthorized => {
                    let mut commands = self.mark_saved(Persistence::Stored);
                    commands.extend(self.renew());
                    commands
                }
                Notice::Expired => self.log_out(),
                Notice::Stranger(_) => self.show_stranger(),
                Notice::Store(error) => {
                    let (lost, mut commands) = store::failed(self.store_identifier, error);
                    events.extend(lost);
                    commands.extend(self.redraw());
                    if !self.store.as_ref().is_some_and(FileStore::is_saved) {
                        commands.extend(self.preservation.mark(Persistence::Unsaved));
                    }
                    commands
                }
            });
        }
        (events, commands)
    }

    fn show_stranger(&mut self) -> Vec<Command> {
        let dialog = object::Dialog::Stranger;
        let mut commands = dialog.show(self.language);
        self.dialog = Some(dialog);
        let [heading, message] = object::explain_stranger(self.language);
        commands.extend([
            Command::SetText { id: Page::Heading.to_dom(), value: String::from(heading) },
            Command::SetText { id: Page::Message.to_dom(), value: String::from(message) },
        ]);
        commands
    }

    fn move_store(&mut self) -> (Vec<Event>, Vec<Command>) {
        let commands = self.dialog.take().map(|dialog| dialog.hide()).unwrap_or_default();
        self.synchronize_after(commands, |link, context| match context {
            Some(context) => link.reset(context),
            None => (vec![], vec![]),
        })
    }

    fn toggle_lock(&mut self) -> Vec<Command> {
        if self.keyring.is_unlocked() {
            self.log_out()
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

    fn submit_unlock(&mut self, value: &str) -> Vec<Command> {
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
        let opened = match Self::find(STORE_IDENTIFIER).await {
            Ok(identifier) => {
                handler.store_identifier = identifier;
                store::open::<S>(identifier).await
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
        let mut commands = self.draw_frame();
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
        let (events, occupancy) = store::startup(self.store_identifier, &self.startup);
        commands.extend(occupancy);
        commands.extend(self.startup.drain(..).map(|error| Command::Error { error }));
        commands.push(Command::RemoveAttribute {
            id:        Page::Body.to_dom(),
            attribute: Attribute::Hidden,
        });
        (events, commands)
    }

    fn process_element(&mut self, event: &ElementEvent) -> (Vec<Event>, Vec<Command>) {
        let page = Page::from_dom(&event.id);
        match event.event_type {
            EventType::Click => page.map_or((vec![], vec![]), |page| self.click_control(page)),
            EventType::ContextMenu => (vec![], vec![]),
            EventType::Input if page == Some(Page::Zoom) => (vec![], self.zoom(&event.value)),
            EventType::Change
                if event.id == Preservation::<{ Header::Preservation.number()[0] }>::to_dom() =>
            {
                self.save_commands()
            }
            EventType::Change => match page {
                Some(Page::Axis(axis)) => (vec![], self.change_axis(axis)),
                Some(Page::Import) => (vec![], vec![self.read.start(Page::Import.to_dom())]),
                Some(Page::Unlock) => (vec![], self.toggle_lock()),
                Some(Page::AppearanceOption(c)) => {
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
            EventType::Close if page == Some(Page::Dialog) => {
                let Some(dialog) = self.dialog.take() else {
                    return (vec![], vec![]);
                };
                let mut commands = dialog.reset();
                if matches!(dialog, object::Dialog::Stranger) {
                    commands.extend(self.log_out());
                }
                (vec![], commands)
            }
            EventType::Submit if page == Some(Page::Form) => match self.dialog {
                Some(object::Dialog::Authentication) => (vec![], self.submit_unlock(&event.value)),
                Some(object::Dialog::Stranger) => self.move_store(),
                _ => (vec![], self.submit(&event.value)),
            },
            EventType::Scroll => {
                if page == Some(Page::Surface) {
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
        let bytes = match self.read.process(Page::Import.to_dom(), request, event) {
            file::Progress::Pending(commands) => return (vec![], commands),
            file::Progress::Complete(bytes) => bytes,
            file::Progress::Unreadable => return (vec![], self.toast.show(UNREADABLE)),
        };
        let mut commands = match self.import_commands(&bytes) {
            Ok(commands) => commands,
            Err(error) => {
                let notice = match error {
                    ImportError::Json(_)
                    | ImportError::Root
                    | ImportError::Missing(_)
                    | ImportError::Shape(_) => UNREADABLE,
                    ImportError::Value { .. } => "データに不正な値があります",
                };
                return (vec![], self.toast.show(notice));
            }
        };
        commands.extend(self.redraw());
        (vec![], commands)
    }

    fn process_visibility(&mut self, state: VisibilityState) -> (Vec<Event>, Vec<Command>) {
        self.synchronize_after(vec![], |link, context| link.process_visibility(state, context))
    }

    fn process_timeout(&mut self, request: u32) -> (Vec<Event>, Vec<Command>) {
        let output = self.synchronize(|link, context| link.process_timeout(request, context));
        self.announce(output.unwrap_or_default())
    }

    fn process_response(&mut self, response: &Response) -> (Vec<Event>, Vec<Command>) {
        let output = self.synchronize(|link, context| link.process_response(response, context));
        self.announce(output.unwrap_or_default())
    }

    fn process_login(&mut self, login: Login) -> (Vec<Event>, Vec<Command>) {
        let mut commands = Vec::new();
        match login {
            Login::Accepted => return self.synchronize_after(commands, Link::start),
            Login::Unreachable => match self.link.await_login() {
                Some(awaiting) => commands.extend(awaiting),
                None => return (vec![], commands),
            },
            Login::Refused | Login::Unregistered | Login::Abandoned => {
                commands.extend(self.log_out());
            }
        }
        if let Some(message) = login.display(self.language) {
            commands.extend(self.toast.show(message));
        }
        (vec![], commands)
    }

    fn resume(&mut self) -> (Vec<Event>, Vec<Command>) {
        if self.editing() {
            return (vec![], vec![]);
        }
        let commands = if replace(&mut self.stale, false) { self.redraw() } else { vec![] };
        if self.link.deferred() {
            self.synchronize_after(commands, Link::resume)
        } else {
            (vec![], commands)
        }
    }

    fn process_lost(&mut self) -> (Vec<Event>, Vec<Command>) {
        self.lost = store::lost(&mut self.store);
        (vec![], self.attachment_commands())
    }

    fn process_opened(&mut self, opened: Opened<S>) -> (Vec<Event>, Vec<Command>) {
        let opened = store::opened(self.store_identifier, &mut self.store, &mut self.lost, opened);
        if !self.attached
            && let Some(store) = self.store.take()
        {
            self.attach(store);
        }
        opened
    }

    fn process_attached(&mut self) -> (Vec<Event>, Vec<Command>) {
        let mut commands = self.attachment_commands();
        if replace(&mut self.attached, true) {
            self.stale = true;
            return self.synchronize_after(commands, Link::process_attached);
        }
        let Some(checked) = self.store.as_ref().map(calendar::check) else {
            return (vec![], commands);
        };
        if self.loaded() {
            commands.extend(self.draw_records());
        }
        commands.extend(match checked {
            Err(CalendarError::Kind(_) | CalendarError::Object(_)) => {
                self.toast.show("保存データが壊れています")
            }
            Ok(()) => self.option_commands(),
        });
        self.synchronize_after(commands, Link::process_attached)
    }

    fn keyring(&mut self) -> &mut Keyring {
        &mut self.keyring
    }
}

fn column_in_px(viewport_width_in_px: f64, columns: u16, rem_in_px: f64) -> f64 {
    let visible = viewport_width_in_px - 2.0 * AXIS_IN_REM * rem_in_px;
    (visible / f64::from(columns.max(1))).max(COLUMN_MIN_IN_REM * rem_in_px)
}

fn rem(length_in_px: f64, rem_in_px: f64) -> StyleValue {
    StyleValue::Length((length_in_px / rem_in_px) as f32, Unit::Rem)
}

fn corner_cursor(corner: Corner) -> Option<Keyword> {
    match corner {
        [Some(x), Some(y)] => Some(if x == y { Keyword::NwseResize } else { Keyword::NeswResize }),
        [Some(_), None] => Some(Keyword::EwResize),
        [None, Some(_)] => Some(Keyword::NsResize),
        [None, None] => None,
    }
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
mod simulation;

#[cfg(test)]
mod tests {
    use alloc::{format, vec::Vec};
    use std::{fs, thread_local};

    use super::*;
    use crate::{
        En, Rng, block_on,
        calendar::{
            YEAR_DAY,
            appointment::{CardPart, Field, Spatial},
            tests::sample,
        },
        event::gesture::Thresholds,
        file_store::{FileStoreError, MemoryHandles, MemoryStore, cases::FaultInjector},
        host::{Flags, FnName, KeyName, dom::Id, states},
        object::{Created, Modified},
        time::pack,
    };

    const CARD: u16 = SurfaceList::Card.number()[0];
    const LOCATION: u16 = SurfaceList::Location.number()[0];
    const LIST: u16 = Dialog::List.number()[0];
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
            (Page::DayList.to_dom(), format!("repeat({days}, 1fr)")),
            (
                Page::Surface.to_dom(),
                format!("repeat({columns}, minmax(var(--column-width), 1fr))"),
            ),
        ]
    }

    fn page_states(commands: &[Command], attribute: Attribute) -> Vec<(Page, bool)> {
        commands
            .iter()
            .filter_map(|command| match command {
                Command::SetAttribute { id, attribute: a, .. } if *a == attribute => {
                    Some((Page::from_dom(id).unwrap(), true))
                }
                Command::RemoveAttribute { id, attribute: a } if *a == attribute => {
                    Some((Page::from_dom(id).unwrap(), false))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn initial_draw_sets_week_geometry() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        load(&mut handler, vec![]);
        let (_, mut commands) = handler.initial_draw();
        assert!(matches!(commands.last(),
            Some(Command::RemoveAttribute { id, attribute: Attribute::Hidden })
                if *id == Page::Body.to_dom()));
        commands.extend(handler.process_attached().1);
        assert_eq!(grid_template(&commands, StyleProperty::GridTemplateColumns), week_grid(28, 7));
        assert_eq!(
            page_states(&commands, Attribute::Hidden)
                .into_iter()
                .filter_map(|(page, hidden)| hidden.then_some(page))
                .filter(|page| !matches!(page, Page::Conflict | Page::List))
                .collect::<Vec<_>>(),
            Vec::<Page>::new()
        );
    }

    #[test]
    fn view_radio_switches_days_columns_and_hides_the_rest() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        load(&mut handler, vec![]);
        let commands = process_element(
            &mut handler,
            EventType::Change,
            Page::Axis(Axis::Day(Day::ThreeDays)).to_dom(),
            "",
        )
        .1;
        assert_eq!(handler.axis(), Axis::Day(Day::ThreeDays));
        assert_eq!(grid_template(&commands, StyleProperty::GridTemplateColumns), week_grid(12, 3));
        assert_eq!(
            page_states(&commands, Attribute::Hidden)
                .into_iter()
                .filter_map(|(page, hidden)| hidden.then_some(page))
                .filter(|page| !matches!(page, Page::Conflict | Page::List))
                .collect::<Vec<_>>(),
            (4..=7).map(Page::Day).chain((13..=28).map(Page::Location)).collect::<Vec<_>>()
        );
        let checked: Vec<Id> = commands
            .iter()
            .filter_map(|command| match command {
                Command::SetAttribute { id, attribute: Attribute::Checked, .. } => Some(id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(checked, [Page::Axis(Axis::Day(Day::ThreeDays)).to_dom()]);

        let commands = process_element(
            &mut handler,
            EventType::Change,
            Page::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        )
        .1;
        assert_eq!(handler.axis(), Axis::Day(Day::Day));
        assert_eq!(grid_template(&commands, StyleProperty::GridTemplateColumns), week_grid(4, 1));
        assert_eq!(
            page_states(&commands, Attribute::Hidden)
                .into_iter()
                .filter_map(|(page, hidden)| hidden.then_some(page))
                .filter(|page| !matches!(page, Page::Conflict | Page::List))
                .collect::<Vec<_>>(),
            (2..=7).map(Page::Day).chain((5..=28).map(Page::Location)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn view_radio_for_the_current_view_or_a_click_emits_nothing() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        assert!(
            process_element(
                &mut handler,
                EventType::Change,
                Page::Axis(Axis::Day(Day::Week)).to_dom(),
                ""
            )
            .1
            .is_empty()
        );
        assert!(
            process_element(
                &mut handler,
                EventType::Click,
                Page::Axis(Axis::Day(Day::Day)).to_dom(),
                ""
            )
            .1
            .is_empty()
        );
        assert_eq!(handler.axis(), Axis::Day(Day::Week));
    }

    #[test]
    fn cell_follows_column_width_of_the_view() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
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
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        assert_eq!(handler.cell_at(ROOT, AXIS_PX - 1.0, ROOT.1 + HEAD_PX + 1.0), None);
        assert_eq!(handler.cell_at(ROOT, AXIS_PX + 1.0, ROOT.1 + HEAD_PX - 1.0), None);
        let below = ROOT.1 + HEAD_PX + ROW_PX * CLOCK.count() as f64 + 1.0;
        assert_eq!(handler.cell_at(ROOT, AXIS_PX + 1.0, below), None);
    }

    #[test]
    fn cell_accounts_for_horizontal_scroll() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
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
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        let (_, commands) = handler.initial_draw();
        assert_eq!(text_of(&commands, &Page::DayTitle(1).to_dom()).unwrap(), "10/2(金)");
        assert_eq!(text_of(&commands, &Page::DayTitle(7).to_dom()).unwrap(), "10/8(木)");
        assert_eq!(text_of(&commands, &Page::Title.to_dom()).unwrap(), "2");
    }

    #[test]
    fn initial_draw_tags_the_language() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        let (_, commands) = handler.initial_draw();
        assert!(text_of(&commands, &Page::LanguageOption(Language::Ja).to_dom()).is_some());
        assert_eq!(attribute_of(&commands, &Page::Html.to_dom(), Attribute::Lang).unwrap(), "ja");
        assert_eq!(
            attribute_of(
                &commands,
                &Page::LanguageOption(Language::list()[0]).to_dom(),
                Attribute::Lang
            )
            .unwrap(),
            "en-GB"
        );
        assert_eq!(
            text_of(&commands, &Page::LanguageOption(Language::list()[0]).to_dom()).unwrap(),
            "English"
        );
        assert_eq!(
            text_of(&commands, &Page::LanguageOption(Language::Ja).to_dom()).unwrap(),
            "日本語"
        );
    }

    #[test]
    fn the_header_texts_follow_the_language() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        let (_, commands) = handler.initial_draw();
        let text = |commands: &[Command], page: Page| text_of(commands, &page.to_dom()).unwrap();
        assert_eq!(text(&commands, Page::AxisName(Axis::Month)), "1ヶ月");
        assert_eq!(text(&commands, Page::AxisName(Axis::Day(Day::Day))), "1日");
        assert_eq!(text(&commands, Page::Step(StepButton::Today)), "本日");
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Page::LanguageOption(Language::En(En::Gb)).to_dom(),
            "",
        )
        .1;
        assert_eq!(text(&commands, Page::AxisName(Axis::Month)), "1 month");
        assert_eq!(text(&commands, Page::AxisName(Axis::Day(Day::Week))), "1 week");
        assert_eq!(text(&commands, Page::Step(StepButton::Today)), "Today");
    }

    #[test]
    fn choosing_a_language_tags_the_document_and_redraws_the_dates() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        let english = Language::En(En::Gb);
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Page::LanguageOption(english).to_dom(),
            "",
        )
        .1;
        assert!(text_of(&commands, &Page::LanguageOption(english).to_dom()).is_none());
        assert_eq!(
            attribute_of(&commands, &Page::Html.to_dom(), Attribute::Lang).unwrap(),
            "en-GB"
        );
        assert_eq!(text_of(&commands, &Page::DayTitle(1).to_dom()).unwrap(), "Fri 2 Oct");
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Page::LanguageOption(Language::Ja).to_dom(),
            "",
        )
        .1;
        assert_eq!(text_of(&commands, &Page::DayTitle(1).to_dom()).unwrap(), "10/2(金)");
    }

    #[test]
    fn step_buttons_move_the_base_and_today_returns() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        for (button, expected) in [
            (StepButton::NextPage, 7),
            (StepButton::PreviousPage, 0),
            (StepButton::Previous, -1),
            (StepButton::Next, 0),
            (StepButton::Next, 1),
        ] {
            process_element(&mut handler, EventType::Click, Page::Step(button).to_dom(), "");
            assert_eq!(
                diff(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), handler.base(), TimeUnit::Day),
                expected
            );
        }
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Page::Step(StepButton::Today).to_dom(),
            "",
        )
        .1;
        assert_eq!(handler.base(), pack(0, 0, 0, 0, 2, 10, 2026, 0, 0));
        assert_eq!(text_of(&commands, &Page::DayTitle(1).to_dom()).unwrap(), "10/2(金)");
    }

    #[test]
    fn single_day_view_titles_one_date() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        process_element(
            &mut handler,
            EventType::Change,
            Page::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        );
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Page::Step(StepButton::Next).to_dom(),
            "",
        )
        .1;
        assert_eq!(text_of(&commands, &Page::Title.to_dom()).unwrap(), "3");
        assert_eq!(text_of(&commands, &Page::DayTitle(1).to_dom()).unwrap(), "10/3(土)");
        assert_eq!(texts(&commands).len(), 3);
    }

    fn start<S: Mount>(handler: &mut Handler<S>) -> u32 {
        match handler.read.start(Page::Import.to_dom()) {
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
        read(handler, &sample())
    }

    #[test]
    fn nothing_is_fetched_and_a_chosen_file_is_read() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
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
        let event = element_event(EventType::Change, Page::Import.to_dom(), 10.0, 10.0);
        let commands = handler.process_element(&event).1;
        assert!(matches!(
            commands.as_slice(),
            [Command::ReadFile { id, offset: 0, .. }] if *id == Page::Import.to_dom()
        ));
    }

    #[test]
    fn an_imported_calendar_is_unsaved_until_synced_and_adds_nothing_when_read_again() {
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
        read_sample(&mut handler);
        assert_eq!(appointments(&handler).len(), 1116);
        assert!(!handler.dirty());
    }

    #[test]
    fn an_import_keeps_the_records_the_file_does_not_name() {
        let (mut handler, _) = with_store();
        import_saved(&mut handler);
        let store = handler.store.as_mut().unwrap();
        let mut kept = Record::new(Tag::new(Parent::Type, 9, "kept"));
        kept.head.set(new_identifier(1));
        let id = store.issue_id();
        store.encode(id, &kept);
        read_sample(&mut handler);
        assert_eq!(handler.tags(Parent::Type).len(), 5);
        assert_eq!(handler.store.as_ref().unwrap().decode(id), Some(kept));
    }

    #[test]
    fn a_store_that_holds_only_the_state_of_the_sync_is_not_loaded() {
        let (mut handler, _) = with_store();
        let store = handler.store.as_mut().unwrap();
        let id = store.issue_id();
        store.set(id, vec![u8::MAX]);
        assert!(!handler.loaded());
    }

    #[test]
    fn an_imported_calendar_names_the_locations() {
        let (mut handler, _) = with_store();
        assert!(!handler.loaded());
        let (_, commands) = read_sample(&mut handler);
        assert_eq!(appointments(&handler).len(), 1116);
        assert_eq!(text_of(&commands, &Tag::to_name::<LOCATION>(1)).unwrap(), "Studio 1");
        assert_eq!(text_of(&commands, &Tag::to_name::<LOCATION>(6)).unwrap(), "Studio 2");
        assert_eq!(text_of(&commands, &Tag::to_name::<LOCATION>(28)).unwrap(), "Studio 4");
    }

    fn document(replace: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
        let [location, status, r#type, appointment] =
            [1, 2, 3, 4].map(|n| Identifier([n; 16]).to_string());
        let mut document = serde_json::json!({
            "locations": [{ "identifier": location, "position": 1, "title": "a" }],
            "statuses": [{ "identifier": status, "position": 1, "title": "b" }],
            "types": [{ "identifier": r#type, "position": 1, "title": "c" }],
            "appointments": [{
                "identifier": appointment,
                "cells": [{ "day": "2026-10-02", "spatial": location }],
                "start": "09:00",
                "end": "10:00",
                "title": "d",
                "type": [r#type],
                "status": status,
                "note": "",
            }],
        });
        replace(&mut document);
        serde_json::to_vec(&document).unwrap()
    }

    fn pages(bytes: &[u8]) -> [serde_json::Value; 4] {
        let document: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        ["locations", "statuses", "types", "appointments"].map(|page| document[page].clone())
    }

    fn set_document(
        store: &mut MemoryStore,
        body: &[u8],
        now_in_ms: u64,
    ) -> Result<bool, ImportError> {
        Handler::set_imported(store, import::import(body, now_in_ms)?)
    }

    fn contents(store: &MemoryStore) -> Vec<(u32, Vec<u8>)> {
        store.range(0, u32::MAX).map(|(id, bytes)| (id, bytes.to_vec())).collect()
    }

    const EARLIER: u64 = 946684800000;
    const LATER: u64 = 946771200000;

    #[test]
    fn a_record_of_the_same_schema_and_identifier_is_overwritten_in_place() {
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        assert!(set_document(&mut store, &document(|_| {}), EARLIER).unwrap());
        let before = contents(&store);
        let body = document(|document| {
            document["types"][0]["title"] = "renamed".into();
            document["appointments"][0]["note"] = "edited".into();
        });
        assert!(set_document(&mut store, &body, LATER).unwrap());
        let after = contents(&store);
        assert_eq!(after.len(), 4);
        for (index, (before, after)) in before.iter().zip(&after).enumerate() {
            assert_eq!(before.0, after.0);
            assert_eq!(before.1 == after.1, index < 2);
        }
        assert_eq!(pages(&import::export(&store).unwrap()), pages(&body));
        let at = |now_in_ms: u64| from_unix_timestamp_in_ms(now_in_ms as i64, Zone::ZERO);
        let heads = [
            calendar::tags(&store, Parent::Type)[0].head,
            store::list::<Appointment>(&store).unwrap()[0].head,
        ];
        for head in heads {
            assert_eq!(
                (head.get::<Created>().0, head.get::<Modified>().0),
                (at(EARLIER), at(LATER))
            );
        }
    }

    #[test]
    fn a_record_of_a_new_identifier_is_added_and_an_unnamed_one_stays() {
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        set_document(&mut store, &document(|_| {}), EARLIER).unwrap();
        let before = contents(&store);
        let body = document(|document| {
            for page in ["locations", "statuses", "types"] {
                document[page] = serde_json::json!([]);
            }
            document["locations"] = serde_json::json!([{ "identifier": Identifier([5; 16]).to_string(), "position": 2, "title": "e" }]);
            document["appointments"][0]["identifier"] = Identifier([6; 16]).to_string().into();
        });
        assert!(set_document(&mut store, &body, LATER).unwrap());
        let after = contents(&store);
        assert_eq!(after[..before.len()], before);
        assert_eq!(after.len(), before.len() + 2);
        assert_eq!(calendar::tags(&store, Parent::Location).len(), 2);
        assert_eq!(store::list::<Appointment>(&store).unwrap().len(), 2);
    }

    #[test]
    fn a_document_already_held_changes_nothing() {
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        assert!(set_document(&mut store, &sample(), EARLIER).unwrap());
        store.save().unwrap();
        let before = contents(&store);
        assert!(!set_document(&mut store, &sample(), LATER).unwrap());
        assert_eq!(contents(&store), before);
        assert!(store.pending().is_empty());
    }

    #[test]
    fn an_identifier_held_under_another_schema_rejects_the_whole_document() {
        let swapped = [
            document(|document| {
                document["locations"][0]["identifier"] = Identifier([2; 16]).to_string().into();
                document["statuses"][0]["identifier"] = Identifier([5; 16]).to_string().into();
            }),
            document(|document| {
                document["types"][0]["identifier"] = Identifier([4; 16]).to_string().into();
                document["appointments"][0]["identifier"] = Identifier([5; 16]).to_string().into();
            }),
            document(|document| {
                document["types"] = serde_json::json!([]);
                document["appointments"][0]["identifier"] = Identifier([3; 16]).to_string().into();
            }),
        ];
        for body in swapped {
            let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
            set_document(&mut store, &document(|_| {}), EARLIER).unwrap();
            let before = contents(&store);
            assert!(matches!(
                set_document(&mut store, &body, LATER),
                Err(ImportError::Value { kind, .. }) if kind == "identifier"
            ));
            assert_eq!(contents(&store), before);
        }
    }

    #[test]
    fn a_damaged_record_is_overwritten_and_other_records_are_left_alone() {
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        set_document(&mut store, &document(|_| {}), EARLIER).unwrap();
        let ids: Vec<u32> = contents(&store).into_iter().map(|(id, _)| id).collect();
        for id in [ids[0], ids[3]] {
            let bytes = store.get(id).unwrap();
            let cut = bytes[..bytes.len() - 1].to_vec();
            store.set(id, cut);
        }
        let mut state = vec![u8::MAX];
        state.extend([4; 16]);
        let other = store.issue_id();
        store.set(other, state.clone());
        assert!(set_document(&mut store, &document(|_| {}), LATER).unwrap());
        assert_eq!(contents(&store).len(), 5);
        assert_eq!(store.get(other), Some(&state[..]));
        assert_eq!(pages(&import::export(&store).unwrap()), pages(&document(|_| {})));
    }

    #[test]
    fn view_change_keeps_loaded_location_names() {
        let (mut handler, _) = with_store();
        import_saved(&mut handler);
        let commands = process_element(
            &mut handler,
            EventType::Change,
            Page::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        )
        .1;
        assert_eq!(text_of(&commands, &Tag::to_name::<LOCATION>(2)).unwrap(), "Studio 2");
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
            .map(|(day, spatial)| Cell {
                day:     *day,
                spatial: Spatial(Identifier(spatial.to_le_bytes())),
            })
            .collect();
        let appointment = Appointment::new(
            &cells,
            at(start),
            at(end),
            &format!("t{id}"),
            &[TYPE_IDENTIFIER],
            STATUS_IDENTIFIER,
            "",
        );
        (id, Record::new(appointment))
    }
    const STATUS_KEY: u32 = 900;
    const TYPE_KEY: u32 = 901;
    const STATUS_IDENTIFIER: Identifier = Identifier(900u128.to_le_bytes());
    const TYPE_IDENTIFIER: Identifier = Identifier(901u128.to_le_bytes());

    fn appointments<S: Mount>(handler: &Handler<S>) -> Vec<Record<Appointment>> {
        handler.store.as_ref().and_then(|store| store::list(store).ok()).unwrap_or_default()
    }

    fn tag(parent: Parent, identifier: Identifier, title: &str) -> Record<Tag> {
        let mut record = Record::new(Tag::new(parent, 0, title));
        record.head.set(identifier);
        record
    }

    fn location(id: u32, title: &str) -> Record<Tag> {
        tag(Parent::Location, Identifier(u128::from(id).to_le_bytes()), title)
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
                    if *id == Page::Card(n).to_dom() && *p == property =>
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
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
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
            page_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(page, hidden)| !hidden && matches!(page, Page::Card(_)))
                .count(),
            3
        );
        assert_eq!(card_box(&commands, 1), Some((0.0, 112.0, 40.0, 112.0)));
        assert_eq!(card_box(&commands, 2), Some((40.0, 168.0, 40.0, 112.0)));
        let (x, y, width, height) = card_box(&commands, 3).unwrap();
        assert_eq!((x, y, width, height), (400.0, 0.0, 80.0, 56.0));
        assert_eq!(text_of(&commands, &CardPart::Status.to_dom::<CARD>(3)).unwrap(), "Completed");
        assert_eq!(text_of(&commands, &CardPart::Time.to_dom::<CARD>(1)).unwrap(), "10:00–11:00");
        assert_eq!(text_of(&commands, &CardPart::Title.to_dom::<CARD>(2)).unwrap(), "t2");
    }

    #[test]
    fn narrowing_the_range_hides_the_surplus_cards_once() {
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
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
            page_states(&handler.card_commands(), Attribute::Hidden)
                .iter()
                .filter(|(page, hidden)| !hidden && matches!(page, Page::Card(_)))
                .count(),
            3
        );
        let commands = process_element(
            &mut handler,
            EventType::Change,
            Page::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        )
        .1;
        assert_eq!(
            page_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(page, hidden)| !hidden && matches!(page, Page::Card(_)))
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
            Page::Step(StepButton::Next).to_dom(),
            "",
        )
        .1;
        assert_eq!(
            page_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(page, hidden)| !hidden && matches!(page, Page::Card(_)))
                .count(),
            1
        );
        assert_eq!(text_of(&commands, &CardPart::Title.to_dom::<CARD>(1)).unwrap(), "t2");
    }

    #[test]
    fn cards_follow_the_column_width_of_the_view() {
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        load(&mut handler, vec![appointment(1, &[(base, 103)], 540, 600)]);
        let commands = process_element(
            &mut handler,
            EventType::Change,
            Page::Axis(Axis::Day(Day::Day)).to_dom(),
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
            .filter(|cell| {
                (0..7).contains(&diff(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), cell.day, TimeUnit::Day))
            })
            .count();
        assert!(expected > 0);
        assert_eq!(
            page_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(page, hidden)| !hidden && matches!(page, Page::Card(_)))
                .count(),
            expected
        );
    }

    #[test]
    fn resize_replaces_the_cards() {
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        load(&mut handler, vec![appointment(1, &[(base, 101)], 600, 660)]);
        handler.card_commands();
        process_element(
            &mut handler,
            EventType::Change,
            Page::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        );
        let (_, commands) = handler.process_resize(1000.0, 800.0);
        let column_in_px = (1000.0 - 2.0 * AXIS_PX) / 4.0;
        assert_eq!(card_box(&commands, 1).unwrap().2, column_in_px as f32);
    }

    #[test]
    fn the_column_axis_follows_the_locations_in_the_store() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        assert_eq!(handler.columns(), 0);
        let mut store = MemoryStore::new(MemoryHandles::new()).unwrap();
        for id in 1..=2u32 {
            store.encode(id, &location(id, "r"));
        }
        store.save().unwrap();
        handler.attach(store);
        assert_eq!(handler.columns(), 14);
        let commands = handler.draw_locations();
        assert!(commands.iter().any(|command| matches!(command,
            Command::SetStyle { value: StyleValue::Text(text), .. }
                if text == "repeat(14, minmax(var(--column-width), 1fr))")));
        let shown = |n| {
            commands.iter().any(|command| {
                matches!(command,
                Command::RemoveAttribute { id, attribute: Attribute::Hidden }
                    if *id == Page::Location(n).to_dom())
            })
        };
        assert!(shown(14) && !shown(15));
        process_element(
            &mut handler,
            EventType::Change,
            Page::Axis(Axis::Day(Day::Day)).to_dom(),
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
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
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
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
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
        press_on(element_event(EventType::PointerDown, CardPart::Title.to_dom::<CARD>(n), x, y));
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
                if *id == Page::Card(n).to_dom() =>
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
            Page::Axis(Axis::Day(Day::Day)).to_dom(),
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
        assert_eq!(moved.cells[0].spatial, Spatial(Identifier(103u128.to_le_bytes())));
        assert_eq!((moved.start, moved.end), (at(540 + 150), at(540 + 210)));
        assert_eq!(
            page_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(page, hidden)| !hidden && matches!(page, Page::Card(_)))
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
            CardPart::Title.to_dom::<CARD>(1),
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
                (base, Spatial(Identifier(101u128.to_le_bytes())), at(600))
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
            Page::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        );
        handler.card_commands();
        let column_in_px = (VIEWPORT - 2.0 * AXIS_PX) / 4.0;
        let (ox, oy) = grid_origin();
        press_on(element_event(
            EventType::PointerDown,
            CardPart::Title.to_dom::<CARD>(1),
            ox + GRAB_X,
            oy + 4.0 * ROW_PX + GRAB_Y,
        ));
        drag(&mut handler, ox + column_in_px * 3.0 + 5.0, oy + 4.0 * ROW_PX + GRAB_Y);
        drag_end(&mut handler);
        let moved = &appointments(&handler)[0];
        assert_eq!(
            (moved.cells[0].day, moved.cells[0].spatial),
            (base, Spatial(Identifier(104u128.to_le_bytes())))
        );
    }

    #[test]
    fn dropping_on_every_unit_of_every_view_resolves_like_the_column_axis() {
        for (view, days) in
            [(Axis::Day(Day::Day), 1u16), (Axis::Day(Day::ThreeDays), 3), (Axis::Day(Day::Week), 7)]
        {
            let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
            let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
            load(&mut handler, vec![appointment(1, &[(base, 101)], 600, 660)]);
            process_element(&mut handler, EventType::Change, Page::Axis(view).to_dom(), "");
            let axis = Grid::new(days, handler.locations, handler.clock);
            let column_in_px = column_in_px(VIEWPORT, handler.columns(), REM);
            let (ox, oy) = grid_origin();
            for unit in 0..axis.columns() {
                handler.card_commands();
                let (grab_x, grab_y) = (ox + GRAB_X, oy + 4.0 * ROW_PX + GRAB_Y);
                press_on(element_event(
                    EventType::PointerDown,
                    CardPart::Title.to_dom::<CARD>(1),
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
                    Spatial(Identifier((101 + u128::from(cell.spatial)).to_le_bytes())),
                    "view {days} unit {unit}"
                );
                assert_eq!(moved.start, at(600));
            }
        }
    }

    #[test]
    fn the_same_card_box_resolves_to_different_data_after_a_view_switch() {
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        load(&mut handler, vec![]);
        let week = handler.grid();
        let bx = week.bbox(grid::Cell { day: 1, spatial: 1 }, at(600), at(660)).unwrap();
        assert_eq!(week.resolve(&bx).unwrap().cells, [grid::Cell { day: 1, spatial: 1 }]);
        process_element(
            &mut handler,
            EventType::Change,
            Page::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        );
        assert!(handler.grid().resolve(&bx).is_none());
        process_element(
            &mut handler,
            EventType::Change,
            Page::Axis(Axis::Day(Day::Week)).to_dom(),
            "",
        );
        assert_eq!(handler.grid().resolve(&bx).unwrap().cells, [grid::Cell { day: 1, spatial: 1 }]);
    }

    fn cells_fixture(axis: Axis) -> (Handler<MemoryStore>, Stamp) {
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        load(&mut handler, vec![appointment(1, &[(base, 102), (base, 103)], 600, 660)]);
        process_element(&mut handler, EventType::Change, Page::Axis(axis).to_dom(), "");
        handler.card_commands();
        (handler, base)
    }

    fn drag_card<S: Mount>(handler: &mut Handler<S>, n: u16, from_unit: u16, to_unit: u16) {
        let column_in_px = column_in_px(VIEWPORT, handler.columns(), REM);
        let (ox, oy) = grid_origin();
        let y = oy + 4.0 * ROW_PX + GRAB_Y;
        press_on(element_event(
            EventType::PointerDown,
            CardPart::Title.to_dom::<CARD>(n),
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
            page_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(page, hidden)| !hidden && matches!(page, Page::Card(_)))
                .count(),
            2
        );
        let (x1, y1, w1, h1) = card_box(&commands, 1).unwrap();
        let (x2, y2, w2, h2) = card_box(&commands, 2).unwrap();
        assert_eq!((x2 - x1, y1, w1, h1), (80.0, y2, w2, h2));
        assert_eq!(
            text_of(&commands, &CardPart::Title.to_dom::<CARD>(1)),
            text_of(&commands, &CardPart::Title.to_dom::<CARD>(2))
        );
    }

    #[test]
    fn dragging_any_cell_moves_every_cell_by_the_same_unit_difference() {
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let (mut handler, _) = cells_fixture(Axis::Day(Day::Week));
        drag_card(&mut handler, 2, 2, 3);
        assert_eq!(cells_of(&handler), [(base, 103), (base, 104)]);

        let (mut handler, _) = cells_fixture(Axis::Day(Day::Week));
        drag_card(&mut handler, 1, 1, 0);
        assert_eq!(cells_of(&handler), [(base, 101), (base, 102)]);
    }

    #[test]
    fn a_shift_past_the_last_location_continues_into_the_next_day() {
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let (mut handler, _) = cells_fixture(Axis::Day(Day::Week));
        drag_card(&mut handler, 1, 1, 3);
        assert_eq!(cells_of(&handler), [(base, 104), (after(base, 1), 101)]);
        let commands = handler.card_commands();
        assert_eq!(
            page_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(page, hidden)| !hidden && matches!(page, Page::Card(_)))
                .count(),
            2
        );
    }

    #[test]
    fn a_cell_outside_the_view_still_moves_with_the_others() {
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        let (id, mut crossing) = appointment(1, &[(base, 104)], 600, 660);
        let mut cells = crossing.cells.clone();
        cells.push(Cell {
            day:     after(base, 1),
            spatial: Spatial(Identifier(101u128.to_le_bytes())),
        });
        crossing.cells = cells;
        load(&mut handler, vec![(id, crossing)]);
        process_element(
            &mut handler,
            EventType::Change,
            Page::Axis(Axis::Day(Day::Day)).to_dom(),
            "",
        );
        let commands = handler.card_commands();
        assert_eq!(
            page_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(page, hidden)| !hidden && matches!(page, Page::Card(_)))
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
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
        load(&mut handler, vec![appointment(1, &[(base, u128::from(spatial))], 600, 660)]);
        handler.card_commands();
        handler
    }

    fn press_at(n: u16, x: f64, y: f64) {
        let (ox, oy) = grid_origin();
        press_on(element_event(
            EventType::PointerDown,
            CardPart::Title.to_dom::<CARD>(n),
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
        assert_eq!(cells_of(&handler), [(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), 102)]);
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
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let mut handler = resize_fixture(102);
        press_at(1, 157.0, 168.0);
        drag_by(&mut handler, 2.0 * COLUMN_MIN_PX, 0.0);
        drag_end(&mut handler);
        assert_eq!(cells_of(&handler), [(base, 102), (base, 103), (base, 104)]);
        assert_eq!(times(&handler), (600, 660));
    }

    #[test]
    fn the_right_edge_continues_into_the_next_day() {
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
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
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let mut handler = resize_fixture(102);
        press_at(1, 83.0, 168.0);
        drag_by(&mut handler, -COLUMN_MIN_PX, 0.0);
        drag_end(&mut handler);
        assert_eq!(cells_of(&handler), [(base, 101), (base, 102)]);
    }

    #[test]
    fn dragging_the_right_edge_back_removes_cells() {
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let (mut handler, _) = cells_fixture(Axis::Day(Day::Week));
        press_at(2, 3.0 * COLUMN_MIN_PX - 3.0, 168.0);
        drag_by(&mut handler, -COLUMN_MIN_PX, 0.0);
        assert_eq!(resize_corner(&handler), Some([Some(false), None]));
        drag_end(&mut handler);
        assert_eq!(cells_of(&handler), [(base, 102)]);
    }

    #[test]
    fn a_corner_resizes_both_axes_at_once() {
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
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
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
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
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let make = || {
            let mut handler = Handler::<MemoryStore>::new(VIEWPORT, base, REM);
            let (id, mut crossing) = appointment(1, &[(base, 104)], 600, 660);
            let mut cells = crossing.cells.clone();
            cells.push(Cell {
                day:     after(base, 1),
                spatial: Spatial(Identifier(101u128.to_le_bytes())),
            });
            crossing.cells = cells;
            load(&mut handler, vec![(id, crossing)]);
            process_element(
                &mut handler,
                EventType::Change,
                Page::Axis(Axis::Day(Day::Day)).to_dom(),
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
        assert_eq!(cells_of(&handler), [(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), 102)]);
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
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        handler.attach(MemoryStore::new(disk.clone()).unwrap());
        handler.process_attached();
        (handler, disk)
    }

    fn with_faulty_store() -> Handler<FaultInjector<MemoryStore>> {
        let mut handler = Handler::<FaultInjector<MemoryStore>>::new(
            VIEWPORT,
            pack(0, 0, 0, 0, 2, 10, 2026, 0, 0),
            REM,
        );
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
            CardPart::Title.to_dom::<CARD>(1),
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
        let mut second =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        second.attach(MemoryStore::new(disk).unwrap());
        assert_eq!(appointments(&second).len(), 1116);
        let (_, mut commands) = second.initial_draw();
        commands.extend(second.process_attached().1);
        assert!(!commands.iter().any(|command| matches!(command, Command::Fetch { .. })));
        assert_eq!(text_of(&commands, &Tag::to_name::<LOCATION>(1)).unwrap(), "Studio 1");
        assert!(
            page_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(page, hidden)| !hidden && matches!(page, Page::Card(_)))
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

        let mut reloaded =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        reloaded.attach(MemoryStore::new(disk).unwrap());
        assert_eq!(reloaded.appointment(id).unwrap().start, after);
    }

    #[test]
    fn an_unsaved_edit_is_gone_after_a_reload() {
        let (mut handler, disk) = with_store();
        import_saved(&mut handler);
        let (id, before) = drag_first_card_by(&mut handler, 2.0 * ROW_PX);
        let mut reloaded =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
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
            page_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(page, hidden)| !hidden && matches!(page, Page::Card(_)))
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
        let cards: Vec<_> = page_states(&commands, Attribute::Hidden)
            .into_iter()
            .filter(|(page, _)| matches!(page, Page::Card(_)))
            .collect();
        assert_eq!(cards, (1..=drawn).map(|n| (Page::Card(n), true)).collect::<Vec<_>>());
    }

    #[test]
    fn a_discard_to_an_empty_store_hides_every_drawn_band() {
        let (mut handler, _) = with_store();
        read_sample(&mut handler);
        handler.change_axis(Axis::Month);
        let drawn = handler.bands.borrow().len() as u16;
        assert!(drawn > 0);
        let commands = handler.discard_commands().1;
        let bands: Vec<_> = page_states(&commands, Attribute::Hidden)
            .into_iter()
            .filter(|(page, _)| matches!(page, Page::Band(_)))
            .collect();
        assert_eq!(bands, (1..=drawn).map(|n| (Page::Band(n), true)).collect::<Vec<_>>());
    }

    fn value_of(commands: &[Command], id: &Id) -> Option<String> {
        commands.iter().rev().find_map(|command| match command {
            Command::SetValue { id: i, value } if i == id => Some(value.clone()),
            _ => None,
        })
    }

    fn field_value(commands: &[Command], field: Field) -> String {
        let texts: Vec<String> =
            field.to_dom::<LIST>().iter().map(|id| value_of(commands, id).unwrap()).collect();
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
            matches!(commands.last(), Some(Command::ShowModal { id }) if *id == Page::Dialog.to_dom())
        );
        assert!(!handler.dirty());
    }

    fn tap_empty<S: Mount>(handler: &mut Handler<S>, column: f64, slot: f64) -> Vec<Command> {
        let (ox, oy) = grid_origin();
        let (x, y) = (
            ox + (column + 0.5) * column_in_px(VIEWPORT, handler.columns(), REM),
            oy + (slot + 0.5) * ROW_PX,
        );
        press_on(element_event(EventType::PointerDown, Page::Surface.to_dom(), x, y));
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
            matches!(commands.last(), Some(Command::ShowModal { id }) if *id == Page::Dialog.to_dom())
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
        press_on(element_event(EventType::PointerDown, Page::Surface.to_dom(), x, y));
        let (x, y) = at(to);
        let mid = drag(handler, x, y);
        assert!(
            mid.iter().any(
                |c| matches!(c, Command::SetStyle { id, .. } if *id == Page::Preview.to_dom())
            )
        );
        drag_end(handler)
    }

    #[test]
    fn a_drag_over_empty_cells_after_a_tap_starts_from_its_own_origin() {
        let (mut handler, _) = drag_fixture();
        tap_empty(&mut handler, 5.0, 20.0);
        process_element(&mut handler, EventType::Close, Page::Dialog.to_dom(), "");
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
            Command::SetAttribute { id, attribute: Attribute::Hidden, .. } if *id == Page::Preview.to_dom())));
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
        assert_eq!(
            cells[0],
            Cell { day: base, spatial: Spatial(Identifier(103u128.to_le_bytes())) }
        );
        assert_eq!(
            cells[3],
            Cell { day: after(base, 1), spatial: Spatial(Identifier(102u128.to_le_bytes())) }
        );
        let query = form_query(
            "Span",
            &display(base, Language::Ja, YEAR_DAY, Format::Iso),
            3,
            "12:30",
            "14:30",
        );
        process_element(&mut handler, EventType::Submit, Page::Form.to_dom(), &query);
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
            Page::Surface.to_dom(),
            ox + 10.0,
            oy + 10.0,
        ));
        drag(&mut handler, ox + 10.0, oy + 3.0 * ROW_PX);
        let (_, commands) = process_gesture(&mut handler, Gesture::DragCancel);
        assert!(commands.iter().any(|c| matches!(c,
            Command::SetAttribute { id, attribute: Attribute::Hidden, .. } if *id == Page::Preview.to_dom())));
        assert!(handler.create.is_none());
    }

    #[test]
    fn the_zoom_slider_rescales_the_rows_and_redraws() {
        let (mut handler, _) = drag_fixture();
        let before = handler.placed.borrow()[0].base[1];
        let (_, commands) =
            process_element(&mut handler, EventType::Input, Page::Zoom.to_dom(), "3");
        assert_eq!(
            grid_template(&commands, StyleProperty::GridTemplateRows),
            [
                (Page::TimeAxis.to_dom(), String::from("var(--head-height) repeat(44, 3rem)")),
                (
                    Page::Surface.to_dom(),
                    String::from("var(--head-title) var(--head-location) calc(3rem * 44)")
                ),
            ]
        );
        let after = handler.placed.borrow()[0].base[1];
        assert_eq!(after, before / ROW_IN_REM * 3.0);
        assert!(
            process_element(&mut handler, EventType::Input, Page::Zoom.to_dom(), "3").1.is_empty()
        );
        process_element(&mut handler, EventType::Input, Page::Zoom.to_dom(), "9");
        assert_eq!(handler.row_in_rem, ZOOM_MAX);
    }

    #[test]
    fn a_drag_after_zooming_still_snaps_to_slots() {
        let (mut handler, _) = drag_fixture();
        process_element(&mut handler, EventType::Input, Page::Zoom.to_dom(), "2.5");
        let (ox, oy) = grid_origin();
        let slot = 2.5 * REM;
        press_on(element_event(
            EventType::PointerDown,
            Page::Surface.to_dom(),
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
            Page::Surface.to_dom(),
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
        let date =
            display(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), Language::Ja, YEAR_DAY, Format::Iso);
        let (open, close) = (at(600), at(660));
        let (start, end) = (
            display(
                add(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), open).unwrap(),
                Language::Ja,
                HOUR_MINUTE,
                Format::Iso,
            ),
            display(
                add(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), close).unwrap(),
                Language::Ja,
                HOUR_MINUTE,
                Format::Iso,
            ),
        );
        let query = form_query("Neo", &date, 1, &start, &end);
        let commands =
            process_element(&mut handler, EventType::Submit, Page::Form.to_dom(), &query).1;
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
            process_element(&mut handler, EventType::Submit, Page::Form.to_dom(), &missing).1;
        assert_eq!(text_of(&commands, &Page::Message.to_dom()).unwrap(), "入力を読み取れません");
        assert_eq!(appointments(&handler).len(), 2);
        assert!(matches!(handler.dialog, Some(object::Dialog::Entry(_))));
    }

    #[test]
    fn pressing_the_dialog_itself_keeps_the_modal_open() {
        let (mut handler, _) = drag_fixture();
        tap_empty(&mut handler, 0.0, 0.0);
        assert!(
            process_element(&mut handler, EventType::Click, Page::Dialog.to_dom(), "").1.is_empty()
        );
        assert!(matches!(handler.dialog, Some(object::Dialog::Entry(_))));
    }

    fn modal_closed<S: Mount>(handler: &mut Handler<S>) -> Vec<Command> {
        let event = element_event(EventType::Close, Page::Dialog.to_dom(), 0.0, 0.0);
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
        let date =
            display(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), Language::Ja, YEAR_DAY, Format::Iso);
        let (start, end) = (
            display(
                add(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), at(600)).unwrap(),
                Language::Ja,
                HOUR_MINUTE,
                Format::Iso,
            ),
            display(
                add(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), at(660)).unwrap(),
                Language::Ja,
                HOUR_MINUTE,
                Format::Iso,
            ),
        );
        let commands = process_element(
            &mut handler,
            EventType::Submit,
            Page::Form.to_dom(),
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
        let edits: Vec<Id> =
            Field::list().iter().flat_map(|field| field.to_dom::<LIST>()).collect();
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
            dom.push((Page::List.to_dom(), Attribute::Hidden, true));
            dom.push((Page::Delete.to_dom(), Attribute::Hidden, true));
            dom.push((Page::Delete.to_dom(), Attribute::Disabled, true));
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
                            element_event(EventType::Change, Page::Unlock.to_dom(), 0.0, 0.0);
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
                            Page::Dialog.to_dom(),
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
                            Page::Form.to_dom(),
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
                                assert!(text_of(&commands, &Page::Message.to_dom()).is_some())
                            }
                            _ => assert!(commands.is_empty()),
                        }
                        commands
                    }
                    (5, _) => {
                        let commands = process_element(
                            &mut handler,
                            EventType::Submit,
                            Page::Form.to_dom(),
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
                            if *id == Page::Unlock.to_dom() =>
                        {
                            checked = true;
                        }
                        Command::RemoveAttribute { id, attribute: Attribute::Checked }
                            if *id == Page::Unlock.to_dom() =>
                        {
                            checked = false;
                        }
                        Command::SetText { id, value } if *id == Page::Submit.to_dom() => {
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
                    Some(object::Dialog::Stranger) => unreachable!(),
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
                let list = Page::List.to_dom();
                assert_eq!(lookup(&dom, &list, Attribute::Hidden), unlock, "{seed} {step}");
                let delete = Page::Delete.to_dom();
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
        let commands = process_element(&mut handler, EventType::Click, Page::Reload.to_dom(), "").1;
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
        let (events, commands) =
            store::failed(STORE_IDENTIFIER, FileStoreError::InvalidState(String::new()));
        assert!(
            matches!(events.as_slice(), [Event::StoreLost(identifier)] if identifier.name == "calendar" && identifier.version == STORE_IDENTIFIER.version)
        );
        assert!(matches!(
            commands.as_slice(),
            [Command::Error { error: Error::FileStore(FileStoreError::InvalidState(_)) }]
        ));
        let (events, commands) =
            store::failed(STORE_IDENTIFIER, FileStoreError::NoModificationAllowed(String::new()));
        assert!(matches!(events.as_slice(), [Event::StoreLost(_)]));
        assert!(matches!(
            commands.as_slice(),
            [Command::Error { error: Error::FileStore(FileStoreError::NoModificationAllowed(_)) }]
        ));
        let (events, commands) =
            store::failed(STORE_IDENTIFIER, FileStoreError::QuotaExceeded(String::new()));
        assert!(events.is_empty());
        assert!(matches!(
            commands.as_slice(),
            [Command::Error { error: Error::FileStore(FileStoreError::QuotaExceeded(_)) }]
        ));
    }

    #[test]
    fn a_locked_store_at_startup_is_opened_again_without_fetching() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        handler
            .startup
            .push(Error::FileStore(FileStoreError::NoModificationAllowed(String::new())));
        let (events, commands) = handler.initial_draw();
        assert!(
            matches!(events.as_slice(), [Event::StoreLost(identifier)] if identifier.name == STORE_IDENTIFIER.name)
        );
        assert!(!commands.iter().any(|command| matches!(command, Command::Fetch { .. })));
        assert!(!handler.attached);

        let opened = block_on(MemoryStore::open(STORE_IDENTIFIER, true));
        let (events, commands) = handler.process_opened(opened);
        assert!(
            matches!(events.as_slice(), [Event::StoreAttached(identifier)] if identifier.name == STORE_IDENTIFIER.name)
        );
        assert!(!handler.attached);
        assert!(!commands.iter().any(|command| matches!(command, Command::Fetch { .. })));
        let (events, commands) = handler.process_attached();
        assert!(events.is_empty());
        assert!(handler.attached);
        assert!(!commands.iter().any(|command| matches!(command, Command::Fetch { .. })));
    }

    #[test]
    fn the_initial_draw_is_the_same_with_and_without_records() {
        let (mut seeding, disk) = with_store();
        import_saved(&mut seeding);
        let mut stored =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        stored.attach(MemoryStore::new(disk).unwrap());
        let mut bare =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        let drawn = stored.initial_draw().1;
        assert_eq!(drawn, bare.initial_draw().1);
    }

    #[test]
    fn a_store_attached_after_startup_draws_its_columns_and_locations() {
        let (mut seeding, disk) = with_store();
        import_saved(&mut seeding);
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        handler
            .startup
            .push(Error::FileStore(FileStoreError::NoModificationAllowed(String::new())));
        handler.initial_draw();
        handler.process_opened(Ok(disk));
        let (_, commands) = handler.process_attached();
        let columns = handler.columns();
        assert_eq!(columns, Day::Week.days() * seeding.locations);
        assert!(commands.contains(&Command::SetStyle {
            id:       Page::Surface.to_dom(),
            property: StyleProperty::GridTemplateColumns,
            value:    StyleValue::Text(format!(
                "repeat({columns}, minmax(var(--column-width), 1fr))"
            )),
        }));
        for n in 1..=columns {
            assert!(commands.contains(&Command::RemoveAttribute {
                id:        LOCATION_LIST.to_dom(n),
                attribute: Attribute::Hidden,
            }));
        }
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
        let controls = [
            Preservation::<{ Header::Preservation.number()[0] }>::to_dom(),
            Page::Import.to_dom(),
            Page::Reload.to_dom(),
        ];
        let disabled = |commands: &[Command]| {
            controls.clone().map(|id| states(commands, &id, Attribute::Disabled).last().copied())
        };
        assert_eq!(disabled(&handler.process_lost().1), [Some(true); 3]);
        assert!(save_pressed(&mut handler).1.is_empty());

        let reopened = handler.process_opened(Ok(disk.clone()));
        assert!(
            matches!(reopened.0.as_slice(), [Event::StoreAttached(_)]) && reopened.1.is_empty()
        );
        let attached = handler.process_attached();
        assert!(attached.0.is_empty());
        assert_eq!(disabled(&attached.1), [Some(false); 3]);
        assert_eq!(attached.1.len(), 4);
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
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        handler.attach(MemoryStore::new(disk.clone()).unwrap());
        let (events, commands) = handler.initial_draw();
        assert!(matches!(events.as_slice(), [Event::StoreAttached(_)]));
        assert!(!commands.iter().any(|command| matches!(command, Command::Fetch { .. })));
        let reported = handler.process_attached().1;
        assert!(
            reported
                .iter()
                .any(|command| matches!(command, Command::JsFn { name: FnName::ShowToast, .. }))
        );
        assert!(!reported.iter().any(|command| matches!(command, Command::Fetch { .. })));

        let mut late =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        late.startup.push(Error::FileStore(FileStoreError::NoModificationAllowed(String::new())));
        late.initial_draw();
        let (events, commands) = late.process_opened(Ok(disk));
        assert!(matches!(events.as_slice(), [Event::StoreAttached(_)]) && commands.is_empty());
        assert_eq!(late.process_attached().1, reported);
    }

    #[test]
    fn save_and_discard_without_a_store_do_nothing() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        assert!(save_pressed(&mut handler).1.is_empty());
        assert!(handler.discard_commands().1.is_empty());
    }

    fn month_fixture(appointments: Vec<(u32, Record<Appointment>)>) -> Handler<MemoryStore> {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        load(&mut handler, appointments);
        process_element(&mut handler, EventType::Change, Page::Axis(Axis::Month).to_dom(), "");
        handler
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
            } if *id == Page::BandList.to_dom() => Some(text.clone()),
            _ => None,
        })
    }

    #[test]
    fn row_rules_follow_the_hour_in_day_views_and_the_day_in_the_month_view() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        load(&mut handler, vec![]);
        let (_, commands) = handler.initial_draw();
        let hour = ROW_IN_REM * CLOCK.units_per_hour() as f64;
        assert!(rule_of(&commands).unwrap().ends_with(&format!("transparent {hour}rem)")));
        let commands =
            process_element(&mut handler, EventType::Change, Page::Axis(Axis::Month).to_dom(), "")
                .1;
        assert!(rule_of(&commands).unwrap().ends_with(&format!("transparent {ROW_IN_REM}rem)")));
        let commands = handler.zoom("3");
        assert!(rule_of(&commands).unwrap().ends_with("transparent 3rem)"));
    }

    #[test]
    fn month_button_lays_out_weeks_inside_the_shared_frame() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        load(&mut handler, vec![]);
        let commands =
            process_element(&mut handler, EventType::Change, Page::Axis(Axis::Month).to_dom(), "")
                .1;
        assert_eq!(handler.axis(), Axis::Month);
        assert_eq!(grid_template(&commands, StyleProperty::GridTemplateColumns), week_grid(7, 7));
        let count = Month::count();
        let axis = format!("var(--head-height) repeat({count}, {ROW_IN_REM}rem)");
        assert_eq!(
            grid_template(&commands, StyleProperty::GridTemplateRows),
            [
                (Page::TimeAxis.to_dom(), axis),
                (
                    Page::Surface.to_dom(),
                    format!(
                        "var(--head-title) var(--head-location) calc({ROW_IN_REM}rem * {count})"
                    )
                ),
            ]
        );
        assert_eq!(
            page_states(&commands, Attribute::Hidden)
                .into_iter()
                .filter_map(|(page, hidden)| hidden.then_some(page))
                .filter(|page| !matches!(page, Page::Conflict | Page::List))
                .collect::<Vec<_>>(),
            (1..=28).map(Page::Location).collect::<Vec<_>>()
        );
        let text = |page: Page| text_of(&commands, &page.to_dom()).unwrap();
        assert_eq!(text(Page::DayTitle(1)), "月");
        assert_eq!(text(Page::DayTitle(7)), "日");
        assert_eq!(text(Page::Title), "28");
        assert_eq!(text(Page::BandLabel(1)), "28");
        assert_eq!(text(Page::BandLabel(4)), "10/1");
        assert_eq!(text(Page::BandLabel(35)), "11/1");
        assert_eq!(text(Page::AxisLabel(1, 2)), "9/28");
        assert_eq!(text(Page::AxisLabel(2, 2 + Month::ROWS + 1)), "10/5");
        assert_eq!(text(Page::AxisLabel(1, 3)), "");
        assert!(commands.iter().any(|command| matches!(command,
            Command::SetAttribute { id, attribute: Attribute::AriaCurrent, .. }
                if *id == Page::Band(5).to_dom())));
    }

    #[test]
    fn month_cards_stack_up_to_the_row_count_per_day_in_id_order() {
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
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
        let base = pack(0, 0, 0, 0, 2, 10, 2026, 0, 0);
        let mut handler =
            month_fixture(vec![appointment(1, &[(base, 101), (after(base, 1), 102)], 600, 660)]);
        let (x, y) = month_point(4, Some(0));
        press_on(element_event(EventType::PointerDown, CardPart::Title.to_dom::<CARD>(1), x, y));
        let (x, y) = month_point(13, Some(2));
        drag(&mut handler, x, y);
        drag_end(&mut handler);
        let moved = &appointments(&handler)[0];
        assert_eq!(
            moved.cells.clone(),
            [
                Cell {
                    day:     after(base, 9),
                    spatial: Spatial(Identifier(101u128.to_le_bytes())),
                },
                Cell {
                    day:     after(base, 10),
                    spatial: Spatial(Identifier(102u128.to_le_bytes())),
                },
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
        press_on(element_event(EventType::PointerDown, Page::Surface.to_dom(), x, y));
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
        press_on(element_event(EventType::PointerDown, Page::Surface.to_dom(), x, y));
        let commands = process_gesture(&mut handler, Gesture::Tap).1;
        assert_eq!(handler.axis(), Axis::Day(Day::Day));
        assert_eq!(handler.base(), after(pack(0, 0, 0, 0, 28, 9, 2026, 0, 0), 9));
        assert_eq!(text_of(&commands, &Page::AxisLabel(1, 2).to_dom()).unwrap(), "09:00");
        assert_eq!(text_of(&commands, &Page::AxisLabel(2, 45).to_dom()).unwrap(), "19:45");
        assert!(commands.iter().any(|command| matches!(command,
            Command::SetAttribute { id, attribute: Attribute::Hidden, .. }
                if *id == Page::Band(4).to_dom())));
        assert!(handler.dialog.is_none());
    }

    #[test]
    fn the_zoom_slider_rescales_the_month_like_the_time_views() {
        let mut handler = month_fixture(vec![appointment(
            1,
            &[(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), 101)],
            600,
            660,
        )]);
        let before = card_box(&handler.card_commands(), 1).unwrap();
        let (_, commands) =
            process_element(&mut handler, EventType::Input, Page::Zoom.to_dom(), "3");
        let count = Month::count();
        assert_eq!(
            grid_template(&commands, StyleProperty::GridTemplateRows),
            [
                (Page::TimeAxis.to_dom(), format!("var(--head-height) repeat({count}, 3rem)")),
                (
                    Page::Surface.to_dom(),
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
        press_on(element_event(EventType::PointerDown, Page::Surface.to_dom(), x, y));
        let commands = process_gesture(&mut handler, Gesture::Tap).1;
        assert_eq!(field_value(&commands, Field::Date), "2026-10-08");
    }

    #[test]
    fn page_steps_skip_the_span_of_each_view() {
        let mut handler =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        for (view, page) in
            [(Axis::Day(Day::Day), 1), (Axis::Day(Day::ThreeDays), 3), (Axis::Day(Day::Week), 7)]
        {
            process_element(&mut handler, EventType::Change, Page::Axis(view).to_dom(), "");
            process_element(
                &mut handler,
                EventType::Click,
                Page::Step(StepButton::NextPage).to_dom(),
                "",
            );
            assert_eq!(
                diff(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), handler.base(), TimeUnit::Day),
                page,
                "{view:?}"
            );
            process_element(
                &mut handler,
                EventType::Click,
                Page::Step(StepButton::PreviousPage).to_dom(),
                "",
            );
            assert_eq!(handler.base(), pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), "{view:?}");
        }
    }

    #[test]
    fn month_steps_scroll_a_week_or_a_page() {
        let mut handler = month_fixture(vec![]);
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Page::Step(StepButton::Next).to_dom(),
            "",
        )
        .1;
        assert_eq!(text_of(&commands, &Page::BandLabel(1).to_dom()).unwrap(), "5");
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Page::Step(StepButton::NextPage).to_dom(),
            "",
        )
        .1;
        assert_eq!(text_of(&commands, &Page::BandLabel(1).to_dom()).unwrap(), "9");
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Page::Step(StepButton::PreviousPage).to_dom(),
            "",
        )
        .1;
        assert_eq!(text_of(&commands, &Page::BandLabel(1).to_dom()).unwrap(), "5");
        process_element(
            &mut handler,
            EventType::Change,
            Page::Axis(Axis::Day(Day::Week)).to_dom(),
            "",
        );
        let commands = process_element(
            &mut handler,
            EventType::Click,
            Page::Step(StepButton::NextPage).to_dom(),
            "",
        )
        .1;
        assert_eq!(text_of(&commands, &Page::DayTitle(1).to_dom()).unwrap(), "10/16(金)");
    }

    #[test]
    fn options_follow_the_loaded_statuses_and_locations() {
        let (mut handler, _) = with_store();
        let commands = read_sample(&mut handler).1;
        assert_eq!(
            text_of(&commands, &Tag::to_option::<LIST>(Parent::Status, 2)).unwrap(),
            "Checked in"
        );
        assert_eq!(
            text_of(&commands, &Tag::to_option::<LIST>(Parent::Location, 4)).unwrap(),
            "Studio 4"
        );
        assert_eq!(
            text_of(&commands, &Tag::to_option::<LIST>(Parent::Type, 2)).unwrap(),
            "Follow-up"
        );

        let (handler, _) = drag_fixture();
        let commands = handler.option_commands();
        let shown: Vec<Id> = commands
            .iter()
            .filter_map(|command| match command {
                Command::RemoveAttribute { id, attribute: Attribute::Hidden } => Some(id.clone()),
                _ => None,
            })
            .collect();
        let present = [(Parent::Status, 1), (Parent::Type, 1)]
            .into_iter()
            .chain((1..=4).map(|n| (Parent::Location, n)))
            .map(|(parent, n)| Tag::to_option::<LIST>(parent, n));
        assert_eq!(shown, present.collect::<Vec<_>>());
        for (parent, count) in [(Parent::Status, 1), (Parent::Type, 1), (Parent::Location, 4)] {
            for n in 1..=OPTION_MAX_COUNT {
                let id = Tag::to_option::<LIST>(parent, n);
                let hidden = states(&commands, &id, Attribute::Hidden);
                assert_eq!(hidden, [n > count], "{parent:?} {n}");
            }
        }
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
                process_element(&mut handler, EventType::Submit, Page::Form.to_dom(), &query).1;
            assert_eq!(text_of(&commands, &Page::Message.to_dom()).unwrap(), message);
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
                            Page::Axis(views[rng.below(views.len())]).to_dom(),
                            "",
                        );
                    }
                    1 => {
                        process_element(
                            &mut handler,
                            EventType::Click,
                            Page::Step(StepButton::LIST[1 + rng.below(5)]).to_dom(),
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
                            Page::Surface.to_dom(),
                            x,
                            y,
                        ));
                        let (x, y) = at(&mut rng);
                        drag(&mut handler, x, y);
                        drag_end(&mut handler);
                    }
                    7 => {
                        let day =
                            after(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), rng.below(21) as i64 - 10);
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
                            Page::Form.to_dom(),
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
                        process_element(&mut handler, EventType::Click, Page::Reload.to_dom(), "");
                        assert!(!handler.dirty(), "{context}: still dirty after reload");
                    }
                    10 => {
                        let value = format!("{}", 1.0 + rng.below(9) as f64 / 4.0);
                        process_element(
                            &mut handler,
                            EventType::Input,
                            Page::Zoom.to_dom(),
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
            CardPart::Title.to_dom::<CARD>(1),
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
            states(&commands, &Page::Delete.to_dom(), Attribute::Hidden).first().copied(),
            Some(false)
        );
        handler.process_element(&element_event(EventType::Close, Page::Dialog.to_dom(), 0.0, 0.0));
        let commands = tap_empty(&mut handler, 0.0, 0.0);
        assert_eq!(
            states(&commands, &Page::Delete.to_dom(), Attribute::Hidden).first().copied(),
            Some(true)
        );
        assert!(
            process_element(&mut handler, EventType::Click, Page::Delete.to_dom(), "").1.is_empty()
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
        let commands = process_element(&mut handler, EventType::Click, Page::Delete.to_dom(), "").1;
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
        let mut reloaded =
            Handler::<MemoryStore>::new(VIEWPORT, pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), REM);
        reloaded.attach(MemoryStore::new(disk).unwrap());
        assert_eq!(appointments(&reloaded).len(), before - 1);
    }

    #[test]
    fn reload_brings_a_deleted_appointment_back() {
        let (mut handler, disk) = with_store();
        import_saved(&mut handler);
        let before = appointments(&handler).len();
        let (id, _) = open_first_card(&mut handler);
        process_element(&mut handler, EventType::Click, Page::Delete.to_dom(), "");
        let commands = process_element(&mut handler, EventType::Click, Page::Reload.to_dom(), "").1;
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
        let commands = process_element(&mut handler, EventType::Click, Page::Delete.to_dom(), "").1;
        assert_eq!(
            page_states(&commands, Attribute::Hidden)
                .iter()
                .filter(|(page, hidden)| !hidden && matches!(page, Page::Card(_)))
                .count(),
            1
        );
        assert_eq!(text_of(&commands, &CardPart::Title.to_dom::<CARD>(1)).unwrap(), "t2");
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
            page_states(&handler.card_commands(), Attribute::Hidden)
                .iter()
                .filter(|(page, hidden)| !hidden && matches!(page, Page::Card(_)))
                .count(),
            1
        );

        process_element(&mut handler, EventType::Change, Page::Axis(Axis::Month).to_dom(), "");
        assert_eq!(
            page_states(&handler.card_commands(), Attribute::Hidden)
                .iter()
                .filter(|(page, hidden)| !hidden && matches!(page, Page::Card(_)))
                .count(),
            2,
            "the month view shows the days only"
        );

        handler.edit_commands(1, 0);
        let commands = handler.edit_commands(1, 0);
        assert_eq!(value_of(&commands, &Field::Spatial.to_dom::<LIST>()[0]), Some(String::new()));
        let query = form_query(
            "t1",
            &display(pack(0, 0, 0, 0, 2, 10, 2026, 0, 0), Language::Ja, YEAR_DAY, Format::Iso),
            2,
            "10:00",
            "11:00",
        );
        let commands =
            process_element(&mut handler, EventType::Submit, Page::Form.to_dom(), &query).1;
        assert!(commands.iter().any(|c| matches!(c, Command::Close { .. })));
        let cells = handler.appointment(1).unwrap().body.cells;
        assert_eq!(
            cells,
            [Cell {
                day:     pack(0, 0, 0, 0, 2, 10, 2026, 0, 0),
                spatial: Spatial(Identifier(103u128.to_le_bytes())),
            }]
        );
    }

    #[test]
    fn a_deleted_status_or_type_reads_as_none() {
        let (mut handler, _) = drag_fixture();
        let stored = handler.store.as_ref().unwrap().get(1).map(<[u8]>::to_vec);
        handler.store.as_mut().unwrap().delete(STATUS_KEY);
        handler.store.as_mut().unwrap().delete(TYPE_KEY);
        let commands = handler.card_commands();
        assert_eq!(text_of(&commands, &CardPart::Status.to_dom::<CARD>(1)).unwrap(), "");
        assert_eq!(text_of(&commands, &CardPart::Type.to_dom::<CARD>(1)).unwrap(), "");
        assert_eq!(handler.store.as_ref().unwrap().get(1).map(<[u8]>::to_vec), stored);
        let commands = handler.edit_commands(1, 0);
        assert_eq!(value_of(&commands, &Field::Status.to_dom::<LIST>()[0]), Some(String::new()));
        assert_eq!(value_of(&commands, &Field::Type.to_dom::<LIST>()[0]), Some(String::new()));
    }
}
