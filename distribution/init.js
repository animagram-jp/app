import { bind as bind_style } from "./js/style.js?v={version}";

const COUNTER_WRITE_OFFSET = 0;
const COUNTER_READ_OFFSET = 64;
const DATA_OFFSET = 128;
const LENGTH_PREFIX = 4;
const ALIGNMENT = 4;
const PADDING_MARK = 0xFFFFFFFF;
const API_BASE = document.querySelector("meta[name='api-base']")?.content ?? "./api/{version}";
const SERVICE_WORKER_URL = document.querySelector("meta[name='service-worker']")?.content ?? null;
const APP_DIRECTORY = new URL("./app/", document.baseURI);

class Ring {
    constructor({ start, data_size, frame_max }) {
        this.start = start;
        this.data_size = data_size;
        this.frame_max = frame_max;
    }

    record_size(length) {
        return LENGTH_PREFIX + Math.ceil(length / ALIGNMENT) * ALIGNMENT;
    }
}

const EVENT_RING = new Ring({
    start: 0,
    data_size: 262144,
    frame_max: 65536,
});

const COMMAND_RING = new Ring({
    start: EVENT_RING.start + DATA_OFFSET + EVENT_RING.data_size,
    data_size: 1048576,
    frame_max: EVENT_RING.frame_max,
});

const ARENA_SIZE = COMMAND_RING.start + DATA_OFFSET + COMMAND_RING.data_size;

const COMMAND_IDENTIFIER = Object.freeze({
    SET_TEXT: 1,
    SET_VALUE: 2,
    SET_ATTRIBUTE: 3,
    REMOVE_ATTRIBUTE: 4,
    ADD_CLASS: 5,
    REMOVE_CLASS: 6,
    SET_STYLE: 7,
    REMOVE_STYLE: 8,
    SHOW_MODAL: 9,
    CLOSE: 10,
    FOCUS: 11,
    JS_FN: 12,
    ERROR: 13,
    FETCH: 14,
    RELOAD: 15,
    READ_FILE: 16,
    SET_QUERY_PARAMETER: 17,
    SET_TIMEOUT: 18,
});

const EVENT_IDENTIFIER = Object.freeze({
    CANVAS: 1,
    RESIZE: 2,
    SCROLL: 3,
    VISIBILITY: 4,
    RESPONSE_CHUNK: 5,
    FULLSCREEN: 6,
    PAGE_HIDE: 8,
    TIMEOUT: 9,
});

const RELOAD_LOG_KEY = "app:reload-log";
const RELOAD_WINDOW_IN_MS = 60000;
const RELOAD_LIMIT = 3;

/**
 * 128MiB = 2048 pages
 */
const MEMORY_MAXIMUM_PAGES = 2048;

const POINTER_BUTTON = [
    "main",
    "auxiliary",
    "secondary",
];

const POINTER_BUTTON_RANK = [...POINTER_BUTTON].sort();

const VISIBILITY_STATE = [
    null,
    "hidden",
    "visible",
];

const FULLSCREEN_EVENT = [
    null,
    "fullscreenchange",
    "fullscreenerror",
];

const ROOT = ["header", "main", "dialog", "form", "toast"]
    .map((name) => document.getElementById(name));

/**
 * DOM event type.
 */
const EVENT_TYPE = [
    null,
    "cancel",
    "change",
    "click",
    "close",
    "contextmenu",
    "copy",
    "cut",
    "drop",
    "focusin",
    "focusout",
    "input",
    "keydown",
    "keyup",
    "paste",
    "pointercancel",
    "pointerdown",
    "pointermove",
    "pointerup",
    "scroll",
    "submit",
];

/**
 * Key name.
 */
const KEY_NAME = [
    null,
    "a",
    "Alt",
    "AltGraph",
    "&",
    "'",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
    "ArrowUp",
    "*",
    "b",
    "Backspace",
    "c",
    "CapsLock",
    "^",
    ":",
    ",",
    "@",
    "ContextMenu",
    "Control",
    "d",
    "Delete",
    "8",
    "5",
    "4",
    "9",
    "1",
    "7",
    "6",
    "3",
    "2",
    "0",
    "$",
    "e",
    "End",
    "Enter",
    "=",
    "Escape",
    "!",
    "f",
    "F1",
    "F2",
    "F3",
    "F4",
    "F5",
    "F6",
    "F7",
    "F8",
    "F9",
    "F10",
    "F11",
    "F12",
    ".",
    "g",
    "`",
    ">",
    "h",
    "Home",
    "-",
    "i",
    "Insert",
    "j",
    "k",
    "l",
    "{",
    "(",
    "[",
    "<",
    "_",
    "m",
    "Meta",
    "n",
    "#",
    "o",
    "p",
    "PageDown",
    "PageUp",
    "%",
    "+",
    "q",
    "?",
    "\"",
    "r",
    "\\",
    "}",
    ")",
    "]",
    "s",
    ";",
    "Shift",
    "/",
    " ",
    "t",
    "Tab",
    "~",
    "u",
    "v",
    "|",
    "w",
    "x",
    "y",
    "z",
];

/**
 * Tag name.
 */
const TAG = [
    "",
    "a",
    "article",
    "body",
    "button",
    "code",
    "dd",
    "dialog",
    "div",
    "dl",
    "dt",
    "em",
    "fieldset",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "header",
    "hgroup",
    "html",
    "input",
    "kbd",
    "label",
    "li",
    "main",
    "meta",
    "nav",
    "ol",
    "option",
    "output",
    "p",
    "section",
    "select",
    "small",
    "span",
    "strong",
    "table",
    "tbody",
    "td",
    "textarea",
    "th",
    "thead",
    "title",
    "toast",
    "tr",
    "ul",
];

/**
 * HTML attribute name.
 */
const ATTRIBUTE = [
    null,
    "aria-current",
    "checked",
    "content",
    "data-color-scheme",
    "data-inline-align",
    "data-surround",
    "disabled",
    "hidden",
    "href",
    "lang",
    "max",
    "src",
    "type",
];

/**
 * CSS class name.
 */
const CLASS_NAME = [
    null,
    "hide",
    "show",
];

const METHOD = [
    null,
    "DELETE",
    "GET",
    "POST",
    "PUT",
];

const KEYWORD = [
    null,
    "default",
    "ew-resize",
    "grab",
    "nesw-resize",
    "ns-resize",
    "nwse-resize",
];

const STYLE_PROPERTY = [
    null,
    "background",
    "color",
    "cursor",
    "grid-template-columns",
    "grid-template-rows",
    "height",
    "translate",
    "width",
    "z-index",
];

const UNIT = [
    null,
    "em",
    "%",
    "px",
    "rem",
    "vh",
    "vmax",
    "vmin",
    "vw",
];

const TEXT_ENCODER = new TextEncoder();
const TEXT_DECODER = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

class Frame {
    constructor(bytes) {
        this.bytes = bytes;
        this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.length);
        this.offset = 0;
    }

    take(count) {
        const start = this.offset;
        if (start + count > this.bytes.length) {
            throw new RangeError(`frame: ${start + count} > ${this.bytes.length}`);
        }
        this.offset = start + count;
        return start;
    }

    head() {
        return this.bytes.subarray(0, this.offset);
    }
}

const u8 = {
    size: 1,
    decode(frame) {
        return frame.view.getUint8(frame.take(u8.size));
    },
    encode(frame, value) {
        frame.view.setUint8(frame.take(u8.size), value);
    },
};

const u16 = {
    size: 2,
    decode(frame) {
        return frame.view.getUint16(frame.take(u16.size), true);
    },
    encode(frame, value) {
        frame.view.setUint16(frame.take(u16.size), value, true);
    },
};

const u32 = {
    size: 4,
    decode(frame) {
        return frame.view.getUint32(frame.take(u32.size), true);
    },
    encode(frame, value) {
        frame.view.setUint32(frame.take(u32.size), value, true);
    },
};

const i32 = {
    size: 4,
    decode(frame) {
        return frame.view.getInt32(frame.take(i32.size), true);
    },
};

const f32 = {
    size: 4,
    decode(frame) {
        return frame.view.getFloat32(frame.take(f32.size), true);
    },
    encode(frame, value) {
        frame.view.setFloat32(frame.take(f32.size), value, true);
    },
};

const f64 = {
    size: 8,
    encode(frame, value) {
        frame.view.setFloat64(frame.take(f64.size), value, true);
    },
};

const bytes = {
    decode(frame) {
        const length = u16.decode(frame);
        const start = frame.take(length);
        return frame.bytes.subarray(start, start + length);
    },
    encode(frame, value) {
        u16.encode(frame, value.length);
        frame.bytes.set(value, frame.take(value.length));
    },
};

const str = {
    decode(frame) {
        return TEXT_DECODER.decode(bytes.decode(frame));
    },
    encode(frame, value) {
        bytes.encode(frame, TEXT_ENCODER.encode(value));
    },
};

const id = {
    decode(frame) {
        const count = u8.decode(frame);
        const segments = [];
        for (let index = 0; index < count; index++) {
            const name = TAG[u8.decode(frame)] ?? "";
            const number = u16.decode(frame);
            segments.push(number === 0 ? name : `${name}-${number}`);
        }
        return segments.join("_");
    },
    encode(frame, value) {
        if (!value) {
            u8.encode(frame, 0);
            return;
        }
        const segments = value.split("_");
        u8.encode(frame, segments.length);
        for (const segment of segments) {
            const dash = segment.lastIndexOf("-");
            const number = dash < 0 ? NaN : Number(segment.slice(dash + 1));
            const tag = Number.isInteger(number) ? segment.slice(0, dash) : segment;
            u8.encode(frame, find_number(TAG, tag));
            u16.encode(frame, Number.isInteger(number) ? number : 0);
        }
    },
};

const style_value = {
    decode(frame) {
        const tag = u8.decode(frame);
        switch (tag) {
            case 1:
                return String(i32.decode(frame));
            case 2:
                return find_name(KEYWORD, u16.decode(frame));
            case 3: {
                const value = f32.decode(frame);
                return `${value}${find_name(UNIT, u8.decode(frame))}`;
            }
            case 4: {
                const count = u8.decode(frame);
                const parts = [];
                for (let index = 0; index < count; index++) parts.push(style_value.decode(frame));
                return parts.join(" ");
            }
            case 5:
                return String(f32.decode(frame));
            case 6:
                return str.decode(frame);
            default:
                throw new RangeError(`style value: ${tag}`);
        }
    },
};

function find_name(table, number) {
    const name = table[number];
    if (!name) throw new RangeError(`name: ${number}`);
    return name;
}

function find_number(table, name) {
    return Math.max(table.indexOf(name), 0);
}

/**
 * typed array view must be regenerated when memory.buffer changes.
 */
class Arena {
    memory = null;
    offset = 0;
    buffer = null;
    int32 = null;
    uint32 = null;
    uint8 = null;
    data_view = null;

    /**
     * Rebuilds the typed array views if the buffer changed.
     *
     * Non-shared memory detaches `buffer` on `memory.grow`, so identity is
     * checked on every reference. The comparison itself is a single check.
     */
    refresh() {
        const buffer = this.memory.buffer;
        if (buffer !== this.buffer) {
            this.buffer = buffer;
            this.int32 = new Int32Array(buffer);
            this.uint32 = new Uint32Array(buffer);
            this.uint8 = new Uint8Array(buffer);
            this.data_view = new DataView(buffer);
        }
    }

    counter_at(ring, counter_offset) {
        return (this.offset + ring.start + counter_offset) >> 2;
    }

    get_write_count(ring) {
        this.refresh();
        return Atomics.load(this.uint32, this.counter_at(ring, COUNTER_WRITE_OFFSET));
    }

    notify(ring) {
        this.refresh();
        Atomics.notify(this.int32, this.counter_at(ring, COUNTER_WRITE_OFFSET));
    }

    wait(ring, write) {
        this.refresh();
        const result = Atomics.waitAsync(this.int32, this.counter_at(ring, COUNTER_WRITE_OFFSET), write | 0);
        return result.async ? result.value : undefined;
    }

    frame_length(ring, position) {
        const length = this.data_view.getUint32(this.offset + ring.start + DATA_OFFSET + position, true);
        // Even if the length prefix is corrupt, this stays inside the region.
        return Math.min(length, ring.frame_max, ring.data_size - position - LENGTH_PREFIX);
    }

    /**
     * @param {Ring} ring
     * @param {Uint8Array} source - frame to write
     * @returns {boolean} whether it was appended
     */
    write_ring(ring, source) {
        if (source.length > ring.frame_max) throw new RangeError("frame too large");
        this.refresh();
        const write_counter = this.counter_at(ring, COUNTER_WRITE_OFFSET);
        const read_counter = this.counter_at(ring, COUNTER_READ_OFFSET);

        const size = ring.record_size(source.length);
        let write = Atomics.load(this.uint32, write_counter);
        const read = Atomics.load(this.uint32, read_counter);
        let used = (write - read) >>> 0;
        let position = write & (ring.data_size - 1);

        const tail = ring.data_size - position;
        if (size > tail) {
            if (used + tail > ring.data_size) return false;
            this.data_view.setUint32(this.offset + ring.start + DATA_OFFSET + position, PADDING_MARK, true);
            write = (write + tail) >>> 0;
            Atomics.store(this.uint32, write_counter, write);
            used += tail;
            position = 0;
        }
        if (used + size > ring.data_size) return false;

        const record = this.offset + ring.start + DATA_OFFSET + position;
        this.data_view.setUint32(record, source.length, true);
        this.uint8.set(source, record + LENGTH_PREFIX);

        Atomics.store(this.uint32, write_counter, (write + size) >>> 0);
        return true;
    }

    /**
     * @param {Ring} ring
     * @param {Uint8Array} destination - copy destination
     * @returns {number} bytes copied
     */
    read_ring(ring, destination) {
        this.refresh();
        const write_counter = this.counter_at(ring, COUNTER_WRITE_OFFSET);
        const read_counter = this.counter_at(ring, COUNTER_READ_OFFSET);

        let read = Atomics.load(this.uint32, read_counter);
        for (;;) {
            const write = Atomics.load(this.uint32, write_counter);
            if (read === write) return 0;

            const position = read & (ring.data_size - 1);
            const record = this.offset + ring.start + DATA_OFFSET + position;
            if (this.data_view.getUint32(record, true) === PADDING_MARK) {
                read = (read + ring.data_size - position) >>> 0;
                Atomics.store(this.uint32, read_counter, read);
                continue;
            }

            const length = this.frame_length(ring, position);
            destination.set(this.uint8.subarray(record + LENGTH_PREFIX, record + LENGTH_PREFIX + length));

            Atomics.store(this.uint32, read_counter, (read + ring.record_size(length)) >>> 0);
            return length;
        }
    }
}

class Host {
    process_event = null;
    event_frame = new Uint8Array(EVENT_RING.frame_max);
    command_frame = new Uint8Array(COMMAND_RING.frame_max);

    drain() {
        for (;;) {
            const length = arena.read_ring(COMMAND_RING, this.command_frame);
            if (length === 0) return;
            try {
                execute(new Frame(this.command_frame.subarray(0, length)));
            } catch (error) {
                console.error("[host] command:", error);
            }
        }
    }

    async serve() {
        for (;;) {
            const write = arena.get_write_count(COMMAND_RING);
            this.drain();
            await arena.wait(COMMAND_RING, write);
        }
    }

    /**
     * Write 1 event.
     *
     * @param {Uint8Array} frame
     * @returns {boolean} result
     */
    emit(frame) {
        if (!arena.write_ring(EVENT_RING, frame)) return false;

        arena.notify(EVENT_RING);
        if (this.process_event) {
            this.process_event();
            this.drain();
        }
        return true;
    }
}

const arena = new Arena();
const host = new Host();

const PASSWORD_TOGGLE = 'input[type="checkbox"][data-facet="eye"][aria-controls]';

let composing_element = null;

const service_worker_registration = SERVICE_WORKER_URL !== null && "serviceWorker" in navigator
    ? navigator.serviceWorker.register(SERVICE_WORKER_URL).catch((error) => {
        console.warn("SW registration failed:", error);
        return null;
    })
    : Promise.resolve(null);

async function start() {
    const parameters = new URLSearchParams(location.search);
    if (parameters.has("eruda")) {
        const script = document.createElement("script");
        script.src = "https://cdn.jsdelivr.net/npm/eruda@3.4.3/eruda.js";
        script.integrity = "sha384-weDBY9jeIj4NqaiZF9f6PMAMMY4lIu+0CAI+TjBIE73RctCQOxDoEHltYnstRszI";
        script.crossOrigin = "anonymous";
        script.onload = () => eruda.init();
        document.body.appendChild(script);
    }

    update_device_pixel();
    const module = await WebAssembly.compileStreaming(fetch(new URL("app_bg.wasm?v={version}", APP_DIRECTORY)));

    if (!WebAssembly.Module.imports(module).some((entry) => entry.kind === "memory")) {
        (async () => {
            const { default: instantiate, App, arena_offset, initialize, process_event } =
                await import(new URL("app.js?v={version}", APP_DIRECTORY).href);
            const wasm = await instantiate({ module_or_path: module });

            arena.memory = wasm.memory;
            arena.buffer = null;
            initialize();
            arena.offset = arena_offset();

            host.process_event = process_event;

            await App.start(...read_environment());
            bind();
            process_event();
            host.drain();
        })();
        return;
    }

    if (!crossOriginIsolated) {
        try_recover_to_worker_thread().then((reloading) => {
            if (!reloading) console.error("[init] cross-origin isolation unavailable");
        });
        return;
    }

    arena.memory = new WebAssembly.Memory({
        initial: Math.ceil(ARENA_SIZE / 65536) + 256,
        maximum: MEMORY_MAXIMUM_PAGES,
        shared: true,
    });
    let serving = false;

    const spawn = () => {
        const worker = new Worker(new URL("./worker.js?v={version}", import.meta.url), { type: "module" });

        worker.addEventListener("message", (event) => {
            if (event.data.type === "done") {
                worker.terminate();
                spawn();
                return;
            }
            if (event.data.type !== "ready") return;
            arena.offset = event.data.arena_offset;
            if (serving) return;
            serving = true;
            host.serve();
        });

        worker.addEventListener("error", (event) => {
            console.error("[worker] reload:", event.message);
            reload();
        });

        worker.postMessage({
            type: "start",
            payload: {
                module,
                memory: arena.memory,
                environment: read_environment(),
                app_url: new URL("app.js?v={version}", APP_DIRECTORY).href,
            },
        });
    };

    spawn();
    bind();
}

function read_environment() {
    return [
        window.matchMedia("(pointer: coarse)").matches,
        document.documentElement.clientWidth,
        window.innerHeight,
        parseFloat(getComputedStyle(document.documentElement).fontSize),
        BigInt(Date.now()),
        -new Date().getTimezoneOffset(),
        preferred_color_scheme(),
        location.search.slice(1),
    ];
}

async function try_recover_to_worker_thread() {
    if (!(await service_worker_registration)) return false;

    await navigator.serviceWorker.ready.catch(() => {});
    return reload();
}

function update_device_pixel() {
    document.documentElement.style.setProperty("--device-pixel", `${1 / devicePixelRatio}px`);
    matchMedia(`(resolution: ${devicePixelRatio}dppx)`).addEventListener("change", update_device_pixel, { once: true });
}

/**
 * Execute command received from app.
 */
function execute(frame) {
    const identifier = u8.decode(frame);
    if (identifier === COMMAND_IDENTIFIER.ERROR) {
        const depth = u8.decode(frame);
        const identifiers = [];
        for (let index = 0; index < depth; index++) identifiers.push(u16.decode(frame));
        console.error(`[wasm] error ${identifiers.join(".")}:`, str.decode(frame));
        return;
    }
    if (identifier === COMMAND_IDENTIFIER.FETCH) {
        const request = u32.decode(frame);
        const method = find_name(METHOD, u8.decode(frame));
        const path = str.decode(frame);
        fetch_request(request, method, path, bytes.decode(frame).slice());
        return;
    }

    if (identifier === COMMAND_IDENTIFIER.RELOAD) {
        reload();
        return;
    }

    if (identifier === COMMAND_IDENTIFIER.SET_QUERY_PARAMETER) {
        const url = new URL(location.href);
        url.search = str.decode(frame);
        history.replaceState(history.state, "", url);
        return;
    }

    if (identifier === COMMAND_IDENTIFIER.SET_TIMEOUT) {
        const request = u32.decode(frame);
        const delay_in_ms = u32.decode(frame);
        setTimeout(() => host.emit(encode_timeout_event(host.event_frame, request)), delay_in_ms);
        return;
    }

    const element = document.getElementById(id.decode(frame));
    if (!element) return;
    switch (identifier) {
        case COMMAND_IDENTIFIER.SET_TEXT: element.textContent = str.decode(frame); break;
        case COMMAND_IDENTIFIER.SET_VALUE: {
            const value = str.decode(frame);
            if (element !== composing_element) element.value = value;
            break;
        }
        case COMMAND_IDENTIFIER.SET_ATTRIBUTE: {
            const name = find_name(ATTRIBUTE, u16.decode(frame));
            set_attribute(element, name, str.decode(frame));
            break;
        }
        case COMMAND_IDENTIFIER.REMOVE_ATTRIBUTE: remove_attribute(element, find_name(ATTRIBUTE, u16.decode(frame))); break;
        case COMMAND_IDENTIFIER.ADD_CLASS: element.classList.add(find_name(CLASS_NAME, u16.decode(frame))); break;
        case COMMAND_IDENTIFIER.REMOVE_CLASS: element.classList.remove(find_name(CLASS_NAME, u16.decode(frame))); break;
        case COMMAND_IDENTIFIER.SET_STYLE: {
            const name = find_name(STYLE_PROPERTY, u16.decode(frame));
            element.style.setProperty(name, style_value.decode(frame));
            break;
        }
        case COMMAND_IDENTIFIER.REMOVE_STYLE: element.style.removeProperty(find_name(STYLE_PROPERTY, u16.decode(frame))); break;
        case COMMAND_IDENTIFIER.SHOW_MODAL: element.showModal(); break;
        case COMMAND_IDENTIFIER.CLOSE: element.close(); break;
        case COMMAND_IDENTIFIER.FOCUS: element.focus(); break;
        case COMMAND_IDENTIFIER.JS_FN: JS_FN[find_name(JS_FN.NAME, u16.decode(frame))](element); break;
        case COMMAND_IDENTIFIER.READ_FILE: read_file(u32.decode(frame), element); break;
    }
}

function set_attribute(element, name, value) {
    // checked: the attribute is only the default. Once the user has toggled, only the property counts.
    if (name === "checked") element.checked = true;
    else element.setAttribute(name, value);
}

function remove_attribute(element, name) {
    if (name === "checked") element.checked = false;
    else if (name === "hidden" && element === document.body) document.fonts.ready.then(() => element.removeAttribute(name));
    else element.removeAttribute(name);
}

function reload() {
    try {
        const now_in_ms = Date.now();
        const log = JSON.parse(sessionStorage.getItem(RELOAD_LOG_KEY) ?? "[]")
            .filter((time_in_ms) => now_in_ms - time_in_ms < RELOAD_WINDOW_IN_MS);
        if (log.length >= RELOAD_LIMIT) {
            console.error("[reload] suppressed:", log.length);
            return false;
        }
        log.push(now_in_ms);
        sessionStorage.setItem(RELOAD_LOG_KEY, JSON.stringify(log));
    } catch (error) {
        console.error("[reload] suppressed:", error);
        return false;
    }
    location.reload();
    return true;
}

function toggle_password(checkbox) {
    const element = document.getElementById(checkbox.getAttribute("aria-controls"));
    if (element) set_attribute(element, "type", checkbox.checked ? "text" : "password");
}

async function fetch_request(request, method, path, body) {
    let status;
    let response_body;
    try {
        const response = await fetch(`${API_BASE}${path}`, {
            method,
            credentials: "same-origin",
            ...(body.length > 0
                ? { headers: { "Content-Type": "application/octet-stream" }, body }
                : {}),
        });
        status = response.status;
        response_body = new Uint8Array(await response.arrayBuffer());
    } catch (error) {
        status = 0;
        response_body = TEXT_ENCODER.encode(String(error?.message ?? error));
    }
    await emit_response(request, status, response_body);
}

async function read_file(request, element) {
    const file = element.files?.[0];
    if (!file) return;
    let status;
    let body;
    try {
        body = new Uint8Array(await file.arrayBuffer());
        status = 200;
    } catch (error) {
        status = 0;
        body = TEXT_ENCODER.encode(String(error?.message ?? error));
    }
    element.value = "";
    await emit_response(request, status, body);
}

async function emit_response(request, status, body) {
    const chunk_size = host.event_frame.length - (u8.size + u32.size + u16.size + u8.size + u16.size);
    let offset = 0;
    do {
        const chunk = body.subarray(offset, offset + chunk_size);
        offset += chunk.length;
        const last = offset >= body.length;
        while (!host.emit(encode_response_chunk_event(host.event_frame, request, status, last, chunk))) {
            await new Promise((resolve) => setTimeout(resolve, 0));
        }
    } while (offset < body.length);
}

const toast_cycle = new WeakMap();

function cancel_toast_cycle(element) {
    const cycle = toast_cycle.get(element);
    if (!cycle) return;
    clearTimeout(cycle.timer);
    cycle.controller.abort();
}

const JS_FN = {
    NAME: [
        null,
        "copy_text",
        "exit_fullscreen",
        "hide_toast",
        "request_fullscreen",
        "show_toast",
    ],
    copy_text(element) {
        navigator.clipboard.writeText(element.value ?? element.textContent).catch((error) => {
            console.warn("clipboard write failed:", error);
        });
    },
    exit_fullscreen() {
        if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
    },
    hide_toast(element) {
        cancel_toast_cycle(element);
        const controller = new AbortController();
        const finish = () => {
            clearTimeout(fallback);
            element.classList.remove("hide");
            element.hidden = true;
        };
        element.classList.replace("show", "hide");
        element.addEventListener("transitionend", finish, { once: true, signal: controller.signal });
        const fallback = setTimeout(finish, 250);
        toast_cycle.set(element, { timer: fallback, controller });
    },
    request_fullscreen(element) {
        element.requestFullscreen?.()?.catch(() => {});
    },
    show_toast(element) {
        cancel_toast_cycle(element);
        element.classList.remove("hide");
        element.hidden = false;
        requestAnimationFrame(() => requestAnimationFrame(() => {
            element.classList.add("show");
            const timer = setTimeout(() => JS_FN.hide_toast(element), 3000);
            toast_cycle.set(element, { timer, controller: new AbortController() });
        }));
    },
};

/**
 * Send Event to app
 *
 * @param {*} event - Web APIs Event
 */
function emit_canvas(event) {
    const root = root_of(event.target);
    if (!root && !(event.type.startsWith("key") && [document.body, document.documentElement].includes(event.target))) return;
    if (event.type === "submit") event.preventDefault();

    const client_x = event.clientX ?? 0;
    const client_y = event.clientY ?? 0;
    const rectangle = event.clientX === undefined ? null : root.getBoundingClientRect();
    const frame = encode_canvas_event(host.event_frame, event, client_x, client_y, rectangle ? client_x - rectangle.left : 0, rectangle ? client_y - rectangle.top : 0);
    if (frame) host.emit(frame);
}

function emit_key(event) {
    const target = event.target;
    if (event.isComposing || event.keyCode === 229 || target === composing_element) return;
    if (event.type === "keydown" && event.key === "Enter" && !event.repeat && (event.ctrlKey || event.metaKey)
        && target instanceof HTMLTextAreaElement && target.form && !target.disabled && !target.readOnly) {
        event.preventDefault();
        target.form.requestSubmit();
        return;
    }
    emit_canvas(event);
}

function emit_scroll(event) {
    if (event.target === document) {
        host.emit(encode_scroll_event(host.event_frame, window.scrollX, window.scrollY));
        return;
    }
    if (!root_of(event.target)) return;

    const frame = encode_canvas_event(host.event_frame, event, event.target.scrollLeft, event.target.scrollTop, 0, 0);
    if (frame) host.emit(frame);
}

function key_number(event) {
    const key = event.key?.length === 1 ? event.key.toLowerCase() : event.key;
    return find_number(KEY_NAME, key);
}

function button_number(event) {
    if (!(event instanceof PointerEvent)) return 0;
    return POINTER_BUTTON_RANK.indexOf(POINTER_BUTTON[event.button]) + 1;
}

function key_flags(event) {
    return button_number(event)
        | (event.altKey ? 1 << 2 : 0)
        | (event.ctrlKey ? 1 << 3 : 0)
        | (event.metaKey ? 1 << 4 : 0)
        | (event.repeat ? 1 << 5 : 0)
        | (event.shiftKey ? 1 << 6 : 0);
}

function root_of(target) {
    return ROOT.find((root) => root && root.contains(target));
}

function event_value(event) {
    if (event.type === "paste") return event.clipboardData?.getData("text/plain") ?? "";
    if (event.target instanceof HTMLFormElement) {
        return new URLSearchParams(new FormData(event.target)).toString();
    }
    return event.target.value ?? "";
}

function encode_canvas_event(destination, event, client_x, client_y, local_x, local_y) {
    const frame = new Frame(destination);
    u8.encode(frame, EVENT_IDENTIFIER.CANVAS);
    u8.encode(frame, find_number(EVENT_TYPE, event.type));
    id.encode(frame, event.target.id ?? "");
    u8.encode(frame, key_number(event));
    u8.encode(frame, key_flags(event));
    const value = TEXT_ENCODER.encode(event_value(event));
    const value_max = frame.bytes.length - frame.offset - u16.size - 4 * f32.size - f64.size - u32.size;
    if (value.length > value_max) {
        console.error(`[host] ${event.type} value: ${value.length} > ${value_max}`);
        return undefined;
    }
    bytes.encode(frame, value);
    f32.encode(frame, client_x);
    f32.encode(frame, client_y);
    f32.encode(frame, local_x);
    f32.encode(frame, local_y);
    f64.encode(frame, event.timeStamp ?? 0);
    u32.encode(frame, event.pointerId ?? 0);
    return frame.head();
}

function encode_resize_event(destination, width, height) {
    const frame = new Frame(destination);
    u8.encode(frame, EVENT_IDENTIFIER.RESIZE);
    f32.encode(frame, width);
    f32.encode(frame, height);
    return frame.head();
}

function encode_scroll_event(destination, x, y) {
    const frame = new Frame(destination);
    u8.encode(frame, EVENT_IDENTIFIER.SCROLL);
    f32.encode(frame, x);
    f32.encode(frame, y);
    return frame.head();
}

function encode_visibility_event(destination, state) {
    const frame = new Frame(destination);
    u8.encode(frame, EVENT_IDENTIFIER.VISIBILITY);
    u8.encode(frame, find_number(VISIBILITY_STATE, state));
    return frame.head();
}

function encode_fullscreen_event(destination, type) {
    const frame = new Frame(destination);
    u8.encode(frame, EVENT_IDENTIFIER.FULLSCREEN);
    u8.encode(frame, find_number(FULLSCREEN_EVENT, type));
    return frame.head();
}

function encode_response_chunk_event(destination, request, status, last, chunk) {
    const frame = new Frame(destination);
    u8.encode(frame, EVENT_IDENTIFIER.RESPONSE_CHUNK);
    u32.encode(frame, request);
    u16.encode(frame, status);
    u8.encode(frame, last ? 1 : 0);
    bytes.encode(frame, chunk);
    return frame.head();
}

function encode_page_hide_event(destination) {
    const frame = new Frame(destination);
    u8.encode(frame, EVENT_IDENTIFIER.PAGE_HIDE);
    return frame.head();
}

function encode_timeout_event(destination, request) {
    const frame = new Frame(destination);
    u8.encode(frame, EVENT_IDENTIFIER.TIMEOUT);
    u32.encode(frame, request);
    return frame.head();
}

function bind() {
    bind_style();
    for (const type of [
        "change", "click", "contextmenu", "copy", "cut", "focusin", "focusout", "input",
        "paste", "pointercancel", "pointerdown", "pointerup", "submit"
    ]) {
        document.addEventListener(type, emit_canvas);
    }
    for (const type of ["cancel", "close"]) {
        document.addEventListener(type, emit_canvas, true);
    }
    document.addEventListener("pointermove", emit_canvas, { passive: true });

    document.addEventListener("focusin", (event) => {
        if (event.target.matches('input[inputmode="numeric"][maxlength]')) event.target.select();
    });

    document.addEventListener("change", (event) => {
        if (event.target.matches(PASSWORD_TOGGLE)) toggle_password(event.target);
    });
    document.addEventListener("close", (event) => {
        for (const checkbox of event.target.querySelectorAll(PASSWORD_TOGGLE)) {
            if (!checkbox.checked) continue;
            remove_attribute(checkbox, "checked");
            toggle_password(checkbox);
        }
    }, true);

    document.addEventListener("compositionstart", (event) => { composing_element = event.target; });
    document.addEventListener("compositionend", () => { composing_element = null; });
    document.addEventListener("focusout", () => { composing_element = null; });
    for (const type of ["keydown", "keyup"]) {
        document.addEventListener(type, emit_key);
    }

    let resize_timer;
    window.addEventListener("resize", () => {
        clearTimeout(resize_timer);
        resize_timer = setTimeout(() => {
            host.emit(encode_resize_event(host.event_frame, document.documentElement.clientWidth, window.innerHeight));
        }, 100);
    });

    document.addEventListener("scroll", emit_scroll, { capture: true, passive: true });

    window.addEventListener("pagehide", (event) => {
        if (event.persisted) return;
        host.emit(encode_page_hide_event(host.event_frame));
    });

    for (const type of FULLSCREEN_EVENT.slice(1)) {
        document.addEventListener(type, (event) => {
            host.emit(encode_fullscreen_event(host.event_frame, event.type));
        });
    }

    document.addEventListener("visibilitychange", () => {
        host.emit(encode_visibility_event(host.event_frame, document.visibilityState));
    });
}

function preferred_color_scheme() {
    const scheme = window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
    const contrast = window.matchMedia("(prefers-contrast: more)").matches ? "-more-contrast"
        : window.matchMedia("(prefers-contrast: less)").matches ? "-less-contrast"
        : "";
    return `${scheme}${contrast}`;
}

start();
