use alloc::{format, string::String, vec::Vec};
#[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
use core::arch::wasm32::{memory_atomic_notify, memory_atomic_wait32};
use core::{
    assert,
    cell::UnsafeCell,
    clone::Clone,
    fmt::{self, Debug, Display, Formatter},
    marker::{Copy, Sync},
    mem::size_of,
    option::Option::{self, None, Some},
    primitive::{bool, u8, u32, usize},
    ptr, slice,
    sync::atomic::{AtomicU32, Ordering},
};

#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::wasm_bindgen;

use crate::{Error, Output, WireError, host::Command};

// === ring ===

#[derive(Clone, Copy)]
pub struct Ring {
    start:     usize,
    data_size: usize,
    frame_max: usize,
}

impl Ring {
    pub const COUNTER_WRITE_OFFSET: usize = 0;
    pub const COUNTER_READ_OFFSET: usize = 64;
    pub const DATA_OFFSET: usize = 128;
    pub const LENGTH_PREFIX: usize = 4;
    pub const PADDING_MARK: u32 = u32::MAX;
    pub const EVENT: Ring = Ring { start: 0, data_size: 1024 * 256, frame_max: 1024 * 64 };
    pub const COMMAND: Ring = Ring {
        start:     Ring::EVENT.start + Ring::DATA_OFFSET + Ring::EVENT.data_size,
        data_size: 1024 * 1024,
        frame_max: Ring::EVENT.frame_max,
    };

    /// ```
    /// # use app::arena::Ring;
    /// assert_eq!(Ring::COMMAND.record_size(0), 4);
    /// assert_eq!(Ring::COMMAND.record_size(5), 12);
    /// ```
    pub const fn record_size(&self, length: usize) -> usize {
        Ring::LENGTH_PREFIX + length.next_multiple_of(size_of::<u32>())
    }
}

const _: () = {
    assert!(Ring::COUNTER_WRITE_OFFSET == 0);
    assert!(Ring::COUNTER_READ_OFFSET >= Ring::COUNTER_WRITE_OFFSET + size_of::<u32>());
    assert!(Ring::DATA_OFFSET >= Ring::COUNTER_READ_OFFSET + size_of::<u32>());
    assert!(Ring::COUNTER_WRITE_OFFSET.is_multiple_of(64));
    assert!(Ring::COUNTER_READ_OFFSET.is_multiple_of(64));
    assert!(Ring::DATA_OFFSET.is_multiple_of(64));
    assert!(Ring::EVENT.start.is_multiple_of(64));
    assert!(Ring::COMMAND.start.is_multiple_of(64));
    assert!(Ring::EVENT.data_size.is_power_of_two());
    assert!(Ring::COMMAND.data_size.is_power_of_two());
    assert!(Ring::EVENT.record_size(Ring::EVENT.frame_max) * 2 <= Ring::EVENT.data_size);
    assert!(Ring::COMMAND.record_size(Ring::COMMAND.frame_max) * 2 <= Ring::COMMAND.data_size);
};

// === arena ===

#[repr(C, align(64))]
pub struct Arena {
    bytes: UnsafeCell<[u8; Arena::SIZE]>,
}

// SAFETY: the app runs in exactly one agent (window agent or dedicated worker agent, see
// CONTRIBUTING.md). The only other party is JS, which touches the arena through
// `Atomics` on the counters and the ring protocol below, never concurrently with Rust
// on the same bytes.
unsafe impl Sync for Arena {}

pub static ARENA: Arena = Arena { bytes: UnsafeCell::new([0; Arena::SIZE]) };

impl Arena {
    pub const SIZE: usize = Ring::COMMAND.start + Ring::DATA_OFFSET + Ring::COMMAND.data_size;

    #[inline]
    fn counter_at(&self, start: usize, counter_offset: usize) -> &AtomicU32 {
        // SAFETY: `bytes` is `align(64)` and every `start` / `counter_offset` is a multiple
        // of 64 inside `Arena::SIZE` (const asserts above), so the pointer is in bounds and
        // 4-aligned. Counters are only ever accessed atomically, by Rust here and by JS
        // through `Atomics`, and the reference lives as long as `ARENA`.
        unsafe {
            AtomicU32::from_ptr((self.bytes.get() as usize + start + counter_offset) as *mut u32)
        }
    }

    fn get(&self, start: usize, end: usize) -> Option<&[u8]> {
        if start > end || end > Arena::SIZE {
            return None;
        }
        let pointer = (self.bytes.get() as *const u8).wrapping_add(start);
        // SAFETY: `start <= end <= Arena::SIZE` was checked, the static is zero-initialized,
        // and the ring protocol keeps the writer past the write counter while the reader
        // holds `[read, write)`, so the slice is not mutated during its lifetime.
        Some(unsafe { slice::from_raw_parts(pointer, end - start) })
    }

    fn get_u32(&self, start: usize) -> Option<u32> {
        let bytes = self.get(start, start + size_of::<u32>())?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn set(&self, start: usize, bytes: &[u8]) -> bool {
        let Some(end) = start.checked_add(bytes.len()) else {
            return false;
        };
        if end > Arena::SIZE {
            return false;
        }
        let pointer = (self.bytes.get() as *mut u8).wrapping_add(start);
        // SAFETY: `start + bytes.len() <= Arena::SIZE` was checked, `bytes` is a Rust slice
        // outside the arena, and the ring protocol gives the writer exclusive use of
        // `[write, read)` until the write counter is published.
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len()) };
        true
    }

    pub fn initialize(&self) {
        self.counter_at(Ring::EVENT.start, Ring::COUNTER_WRITE_OFFSET).store(0, Ordering::Relaxed);
        self.counter_at(Ring::EVENT.start, Ring::COUNTER_READ_OFFSET).store(0, Ordering::Relaxed);
        self.counter_at(Ring::COMMAND.start, Ring::COUNTER_WRITE_OFFSET)
            .store(0, Ordering::Relaxed);
        self.counter_at(Ring::COMMAND.start, Ring::COUNTER_READ_OFFSET).store(0, Ordering::Relaxed);
    }

    fn frame_length(&self, ring: Ring, position: usize) -> usize {
        let length = self.get_u32(ring.start + Ring::DATA_OFFSET + position).unwrap_or(0) as usize;
        length.min(ring.frame_max).min(ring.data_size - position - Ring::LENGTH_PREFIX)
    }

    pub(crate) fn write_ring(&self, ring: Ring, source: &[u8]) -> bool {
        if source.len() > ring.frame_max {
            return false;
        }
        let write_counter = self.counter_at(ring.start, Ring::COUNTER_WRITE_OFFSET);
        let read_counter = self.counter_at(ring.start, Ring::COUNTER_READ_OFFSET);

        let size = ring.record_size(source.len());
        let mut write = write_counter.load(Ordering::Relaxed);
        let read = read_counter.load(Ordering::Acquire);
        let mut used = write.wrapping_sub(read) as usize;
        let mut position = write as usize & (ring.data_size - 1);

        let tail = ring.data_size - position;
        if size > tail {
            if used + tail > ring.data_size {
                return false;
            }
            if !self
                .set(ring.start + Ring::DATA_OFFSET + position, &Ring::PADDING_MARK.to_le_bytes())
            {
                return false;
            }
            write = write.wrapping_add(tail as u32);
            write_counter.store(write, Ordering::Release);
            used += tail;
            position = 0;
        }
        if used + size > ring.data_size {
            return false;
        }

        let record = ring.start + Ring::DATA_OFFSET + position;
        if !self.set(record, &(source.len() as u32).to_le_bytes())
            || !self.set(record + Ring::LENGTH_PREFIX, source)
        {
            return false;
        }

        write_counter.store(write.wrapping_add(size as u32), Ordering::Release);
        true
    }

    pub(crate) fn read_ring<R>(&self, ring: Ring, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        let write_counter = self.counter_at(ring.start, Ring::COUNTER_WRITE_OFFSET);
        let read_counter = self.counter_at(ring.start, Ring::COUNTER_READ_OFFSET);

        let mut read = read_counter.load(Ordering::Relaxed);
        loop {
            let write = write_counter.load(Ordering::Acquire);
            if read == write {
                return None;
            }
            let position = read as usize & (ring.data_size - 1);
            let record = ring.start + Ring::DATA_OFFSET + position;
            if self.get_u32(record) == Some(Ring::PADDING_MARK) {
                read = read.wrapping_add((ring.data_size - position) as u32);
                read_counter.store(read, Ordering::Release);
                continue;
            }
            let length = self.frame_length(ring, position);
            let result =
                f(self.get(record + Ring::LENGTH_PREFIX, record + Ring::LENGTH_PREFIX + length)?);
            read_counter
                .store(read.wrapping_add(ring.record_size(length) as u32), Ordering::Release);
            return Some(result);
        }
    }

    pub fn get_write_count(&self, ring: Ring) -> u32 {
        self.counter_at(ring.start, Ring::COUNTER_WRITE_OFFSET).load(Ordering::Acquire)
    }

    pub fn get_read_count(&self, ring: Ring) -> u32 {
        self.counter_at(ring.start, Ring::COUNTER_READ_OFFSET).load(Ordering::Relaxed)
    }

    /// Wakes one waiter on the write counter of `ring`.
    #[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
    pub(crate) fn notify(&self, ring: Ring) {
        let pointer = self.counter_at(ring.start, Ring::COUNTER_WRITE_OFFSET).as_ptr() as *mut i32;
        // SAFETY: the counter pointer is 4-aligned shared memory (see `counter_at`);
        // `memory.atomic.notify` has no thread restriction.
        unsafe { memory_atomic_notify(pointer, 1) };
    }

    /// Blocks while the write counter of `ring` equals `write`, for at most `timeout_in_ns`
    /// (negative waits without limit).
    ///
    /// # Safety
    ///
    /// Only a dedicated worker agent may call this: `memory.atomic.wait32` traps in the window agent.
    #[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
    pub(crate) unsafe fn wait(&self, ring: Ring, write: u32, timeout_in_ns: i64) {
        let pointer = self.counter_at(ring.start, Ring::COUNTER_WRITE_OFFSET).as_ptr() as *mut i32;
        // SAFETY: the counter pointer is 4-aligned shared memory (see `counter_at`), and the
        // caller runs in a dedicated worker agent.
        unsafe { memory_atomic_wait32(pointer, write as i32, timeout_in_ns) };
    }
}

// === public api ===

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub fn arena_offset() -> u32 {
    ARENA.bytes.get() as u32
}

#[cfg_attr(target_arch = "wasm32", wasm_bindgen)]
pub fn initialize() {
    ARENA.initialize();
}

pub(crate) fn flush(commands: &[Command]) {
    let mut frame = Vec::new();
    let emitted = commands.iter().all(|command| {
        frame.clear();
        command.encode(&mut frame);
        emit(&frame)
    });
    if !emitted {
        report_error(Error::Arena(ArenaError::CommandOverflow));
    }
}

pub fn emit(frame: &[u8]) -> bool {
    assert!(
        frame.len() <= Ring::COMMAND.frame_max,
        "command frame too large: {} > {}",
        frame.len(),
        Ring::COMMAND.frame_max,
    );
    let written = ARENA.write_ring(Ring::COMMAND, frame);
    #[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
    ARENA.notify(Ring::COMMAND);
    written
}

// === error ===

#[derive(Debug, PartialEq)]
pub enum ArenaError {
    CommandOverflow,
}

impl Display for ArenaError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl WireError for ArenaError {
    fn identifiers(&self, path: &mut Vec<u16>) {
        match self {
            ArenaError::CommandOverflow => path.push(1),
        }
    }

    fn detail(&self) -> String {
        String::new()
    }
}

#[derive(Debug, PartialEq)]
pub struct PanicError {
    pub location: String,
    pub message:  String,
}

impl Display for PanicError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl WireError for PanicError {
    fn identifiers(&self, path: &mut Vec<u16>) {
        path.push(1);
    }

    fn detail(&self) -> String {
        format!("{}: {}", self.location, self.message)
    }
}

// === error report ===

pub fn report_error(error: Error) {
    let mut frame = Vec::new();
    Command::Error { error }.encode(&mut frame);
    let _ = emit(&frame);
}

#[cfg(test)]
mod ring_tests {
    use alloc::{collections::VecDeque, vec, vec::Vec};
    use core::cell::UnsafeCell;
    use std::{
        format,
        sync::{Mutex, MutexGuard},
    };

    use super::*;
    use crate::{
        Input, Rng,
        event::Event,
        host::{EventType, dom, init_js},
    };

    const TEST_RING: Ring = Ring { start: 0, data_size: 256, frame_max: 100 };

    static TEST_ARENA: Arena = Arena { bytes: UnsafeCell::new([0; Arena::SIZE]) };
    static GUARD: Mutex<()> = Mutex::new(());

    fn fresh() -> MutexGuard<'static, ()> {
        let guard = GUARD.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        TEST_ARENA
            .counter_at(TEST_RING.start, Ring::COUNTER_WRITE_OFFSET)
            .store(0, Ordering::Relaxed);
        TEST_ARENA
            .counter_at(TEST_RING.start, Ring::COUNTER_READ_OFFSET)
            .store(0, Ordering::Relaxed);
        guard
    }

    fn frame_of(seed: u32, length: usize) -> Vec<u8> {
        (0..length).map(|index| (seed as usize * 31 + index) as u8).collect()
    }

    fn js_number(object: &str, field: &str) -> usize {
        let (_, value) = init_js::object(object)
            .into_iter()
            .find(|(key, _)| *key == field)
            .unwrap_or_else(|| panic!("{object}.{field} not found"));
        value.parse().unwrap()
    }

    #[test]
    fn layout_constants_match_init_js() {
        assert!(
            init_js::SOURCE.contains(&format!(
                "static COUNTER_WRITE_OFFSET = {};",
                Ring::COUNTER_WRITE_OFFSET
            ))
        );
        assert!(
            init_js::SOURCE
                .contains(&format!("static COUNTER_READ_OFFSET = {};", Ring::COUNTER_READ_OFFSET))
        );
        assert!(init_js::SOURCE.contains(&format!("static DATA_OFFSET = {};", Ring::DATA_OFFSET)));
        assert!(
            init_js::SOURCE.contains(&format!("static LENGTH_PREFIX = {};", Ring::LENGTH_PREFIX))
        );
        assert!(init_js::SOURCE.contains(&format!("static ALIGNMENT = {};", size_of::<u32>())));
        assert_eq!(js_number("static EVENT", "start"), Ring::EVENT.start);
        assert_eq!(js_number("static EVENT", "data_size"), Ring::EVENT.data_size);
        assert_eq!(js_number("static EVENT", "frame_max"), Ring::EVENT.frame_max);
        assert_eq!(js_number("static COMMAND", "data_size"), Ring::COMMAND.data_size);
        assert!(init_js::object("static COMMAND").contains(&("frame_max", "Ring.EVENT.frame_max")));
        assert_eq!(Ring::COMMAND.frame_max, Ring::EVENT.frame_max);
        assert!(
            init_js::SOURCE.contains(&format!("static PADDING_MARK = {:#X};", Ring::PADDING_MARK))
        );
        assert!(
            init_js::object("static COMMAND")
                .contains(&("start", "Ring.EVENT.start + Ring.DATA_OFFSET + Ring.EVENT.data_size"))
        );
        assert_eq!(
            Ring::COMMAND.start,
            Ring::EVENT.start + Ring::DATA_OFFSET + Ring::EVENT.data_size
        );
    }

    fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
        let head = format!(" {name}=\"");
        let rest = &tag[tag.find(&head)? + head.len()..];
        Some(&rest[..rest.find('"')?])
    }

    fn submitted_length_max(html: &str) -> usize {
        let mut length = 0;
        let mut widest: Option<usize> = None;
        for piece in html.split('<').skip(1) {
            let tag = &piece[..piece.find('>').unwrap()];
            let named = attribute(tag, "name").filter(|_| attribute(tag, "form") == Some("form"));
            match tag.split_whitespace().next().unwrap() {
                kind @ ("input" | "textarea") => {
                    let text = kind == "textarea"
                        || matches!(
                            attribute(tag, "type"),
                            None | Some("text" | "email" | "password")
                        );
                    let value = if text {
                        let maxlength = attribute(tag, "maxlength")
                            .unwrap_or_else(|| panic!("no maxlength: {tag}"));
                        maxlength.parse::<usize>().unwrap() * 9
                    } else {
                        attribute(tag, "value").map_or("on".len(), str::len) * 3
                    };
                    if let Some(name) = named {
                        length += name.len() + "=".len() + value + "&".len();
                    }
                }
                "select" => {
                    if let Some(name) = named {
                        length += name.len() + "=".len() + "&".len();
                        widest = Some(0);
                    }
                }
                "option" => {
                    if let Some(widest) = widest.as_mut() {
                        *widest = (*widest).max(attribute(tag, "value").unwrap().len() * 3);
                    }
                }
                "/select" => length += widest.take().unwrap_or(0),
                _ => {}
            }
        }
        length
    }

    #[test]
    fn every_form_filled_to_its_maxlength_fits_in_one_element_frame() {
        for html in [
            include_str!("../distribution/calendar/index.html"),
            include_str!("../distribution/coc7th/index.html"),
        ] {
            let id = dom::Id::new(&[(dom::Tag::Form, 0)]);
            let value = "x".repeat(submitted_length_max(html));
            let mut frame = vec![init_js::event("ELEMENT"), EventType::Submit as u8];
            id.encode(&mut frame);
            frame.extend([0, 0]);
            str::encode(&value, &mut frame);
            [0f32; 4].iter().for_each(|coordinate| coordinate.encode(&mut frame));
            0f64.encode(&mut frame);
            0u32.encode(&mut frame);
            assert!(value.len() > 1000 * 3);
            assert!(
                frame.len() <= Ring::EVENT.frame_max,
                "{} > {}",
                frame.len(),
                Ring::EVENT.frame_max
            );
            assert!(Event::decode(&mut &frame[..]).is_some());
        }
    }

    #[test]
    fn the_largest_frame_fits_at_every_position_of_an_empty_ring() {
        for step in 0..(TEST_RING.data_size / size_of::<u32>()) {
            let _guard = fresh();
            for _ in 0..step {
                assert!(TEST_ARENA.write_ring(TEST_RING, &[]));
                assert!(TEST_ARENA.read_ring(TEST_RING, <[u8]>::to_vec).is_some());
            }
            let largest = frame_of(5, TEST_RING.frame_max);
            let mut attempts = 0;
            while !TEST_ARENA.write_ring(TEST_RING, &largest) {
                attempts += 1;
                assert!(attempts <= 2, "stuck at step {step}");
                assert!(TEST_ARENA.read_ring(TEST_RING, <[u8]>::to_vec).is_none());
            }
            assert_eq!(TEST_ARENA.read_ring(TEST_RING, <[u8]>::to_vec).unwrap(), largest);
        }
    }

    #[test]
    fn a_random_interleaving_of_writes_and_reads_matches_a_fifo_model() {
        for seed in 0..40 {
            let _guard = fresh();
            let mut rng = Rng::new(seed);
            let mut model: VecDeque<Vec<u8>> = VecDeque::new();
            for step in 0..3000 {
                if rng.chance(55) {
                    let length = rng.below(TEST_RING.frame_max + 20);
                    let frame = rng.bytes(length);
                    let accepted = TEST_ARENA.write_ring(TEST_RING, &frame);
                    if length > TEST_RING.frame_max {
                        assert!(!accepted, "seed {seed} step {step}: oversized frame accepted");
                    } else if accepted {
                        model.push_back(frame);
                    } else {
                        assert!(!model.is_empty(), "seed {seed} step {step}: empty ring refused");
                    }
                } else {
                    assert_eq!(
                        TEST_ARENA.read_ring(TEST_RING, <[u8]>::to_vec),
                        model.pop_front(),
                        "seed {seed} step {step}"
                    );
                }
            }
            while let Some(expected) = model.pop_front() {
                assert_eq!(
                    TEST_ARENA.read_ring(TEST_RING, <[u8]>::to_vec),
                    Some(expected),
                    "seed {seed} drain"
                );
            }
            assert!(TEST_ARENA.read_ring(TEST_RING, <[u8]>::to_vec).is_none());
        }
    }

    #[test]
    #[should_panic(expected = "command frame too large")]
    fn emit_panics_over_the_frame_limit() {
        emit(&vec![0; Ring::COMMAND.frame_max + 1]);
    }
}

#[cfg(all(test, target_arch = "wasm32"))]
mod host_tests {
    use alloc::{collections::VecDeque, vec::Vec};

    use js_sys::Uint8Array;
    use wasm_bindgen::{JsValue, memory};
    use wasm_bindgen_test::wasm_bindgen_test;

    use super::*;
    use crate::Rng;

    #[wasm_bindgen(module = "/distribution/js/arena.js")]
    extern "C" {
        #[wasm_bindgen(js_name = Ring)]
        type HostRing;
        #[wasm_bindgen(thread_local_v2, js_namespace = Ring, js_name = EVENT)]
        static HOST_EVENT_RING: HostRing;
        #[wasm_bindgen(thread_local_v2, js_namespace = Ring, js_name = COMMAND)]
        static HOST_COMMAND_RING: HostRing;

        #[wasm_bindgen(js_name = Arena)]
        type HostArena;
        #[wasm_bindgen(constructor, js_class = "Arena")]
        fn new() -> HostArena;
        #[wasm_bindgen(method, setter, js_class = "Arena")]
        fn set_memory(this: &HostArena, memory: &JsValue);
        #[wasm_bindgen(method, setter, js_class = "Arena")]
        fn set_offset(this: &HostArena, offset: u32);
        #[wasm_bindgen(method, catch, js_class = "Arena")]
        fn write_ring(
            this: &HostArena,
            ring: &HostRing,
            source: &Uint8Array,
        ) -> Result<bool, JsValue>;
        #[wasm_bindgen(method, js_class = "Arena")]
        fn read_ring(this: &HostArena, ring: &HostRing, destination: &Uint8Array) -> u32;
    }

    const SEEDS: u64 = 3;
    const STEPS: usize = 1500;

    fn host_arena() -> HostArena {
        let arena = HostArena::new();
        arena.set_memory(&memory());
        arena.set_offset(arena_offset());
        arena
    }

    fn assert_fifo(ring: Ring, write: impl Fn(&[u8]) -> bool, read: impl Fn() -> Option<Vec<u8>>) {
        for seed in 0..SEEDS {
            initialize();
            let mut rng = Rng::new(seed);
            let mut model: VecDeque<Vec<u8>> = VecDeque::new();
            for step in 0..STEPS {
                if rng.chance(55) {
                    let bound = if rng.chance(50) { 64 } else { ring.frame_max + 20 };
                    let length = 1 + rng.below(bound);
                    let frame = rng.bytes(length);
                    let accepted = write(&frame);
                    if length > ring.frame_max {
                        assert!(!accepted, "seed {seed} step {step}: oversized frame accepted");
                    } else if accepted {
                        model.push_back(frame);
                    } else {
                        assert!(!model.is_empty(), "seed {seed} step {step}: empty ring refused");
                    }
                } else {
                    assert_eq!(read(), model.pop_front(), "seed {seed} step {step}");
                }
            }
            while let Some(expected) = model.pop_front() {
                assert_eq!(read(), Some(expected), "seed {seed} drain");
            }
            assert!(read().is_none());
        }
    }

    #[wasm_bindgen_test]
    fn frames_written_by_the_host_are_read_by_rust_in_fifo_order() {
        let arena = host_arena();
        HOST_EVENT_RING.with(|ring| {
            assert_fifo(
                Ring::EVENT,
                |frame| arena.write_ring(ring, &Uint8Array::from(frame)).unwrap_or(false),
                || ARENA.read_ring(Ring::EVENT, <[u8]>::to_vec),
            );
        });
    }

    #[wasm_bindgen_test]
    fn frames_written_by_rust_are_read_by_the_host_in_fifo_order() {
        let arena = host_arena();
        let destination = Uint8Array::new_with_length(Ring::COMMAND.frame_max as u32);
        HOST_COMMAND_RING.with(|ring| {
            assert_fifo(
                Ring::COMMAND,
                |frame| ARENA.write_ring(Ring::COMMAND, frame),
                || {
                    let length = arena.read_ring(ring, &destination);
                    (length != 0).then(|| destination.subarray(0, length).to_vec())
                },
            );
        });
    }
}
