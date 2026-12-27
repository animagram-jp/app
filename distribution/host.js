import { bind as bind_style } from "./js/style.js?v={version}";
import {
    Arena, Frame, Ring, TEXT_ENCODER,
    bytes, f32, f64, i32, str, u16, u32, u8,
} from "./js/arena.js?v={version}";

const API_BASE = document.querySelector("meta[name='api-base']")?.content ?? "./api/{version}";
const SERVICE_WORKER_URL = document.querySelector("meta[name='service-worker']")?.content ?? null;
const APP_DIRECTORY = new URL("./app/", document.baseURI);
const BODY_SIZE_MAX = Ring.EVENT.frame_max - (u8.size + u32.size + u16.size + u16.size);
const FILE_PART_SIZE_MAX = Ring.EVENT.frame_max - (u8.size + u32.size + u32.size + u16.size);

/**
 * Command from app. Mirrors `host::Command`.
 * `Command` and `Event` in this file are the app's frames; the DOM's `Event` is `globalThis.Event`.
 */
class Command {
    static IDENTIFIER = Object.freeze({
        ERROR: 1,
        RELOAD: 2,
        SET_TEXT: 3,
        SET_VALUE: 4,
        SET_ATTRIBUTE: 5,
        REMOVE_ATTRIBUTE: 6,
        ADD_CLASS: 7,
        REMOVE_CLASS: 8,
        SET_STYLE: 9,
        REMOVE_STYLE: 10,
        SHOW_MODAL: 11,
        CLOSE: 12,
        FOCUS: 13,
        JS_FN: 14,
        READ_FILE: 15,
        SET_QUERY_PARAMETER: 16,
        SET_TIMEOUT: 17,
        FETCH: 18,
        PERSIST: 19,
        OCCUPANCY: 20,
        VACANCY: 21,
        CREATE_CREDENTIAL: 22,
        GET_CREDENTIAL: 23,
        CONNECTION_CREATE: 24,
        CONNECTION_NEGOTIATE: 25,
        CONNECTION_DESCRIPTION: 26,
        CONNECTION_CANDIDATE: 27,
        CONNECTION_DATA: 28,
        CONNECTION_DISCARD: 29,
    });

    /**
     * Decode and execute 1 command.
     *
     * @param {Frame} frame
     */
    static execute(frame) {
        const identifier = u8.decode(frame);
        if (identifier === Command.IDENTIFIER.ERROR) {
            const depth = u8.decode(frame);
            const identifiers = [];
            for (let index = 0; index < depth; index++) identifiers.push(u16.decode(frame));
            console.error(`[wasm] error ${identifiers.join(".")}:`, str.decode(frame));
            return;
        }

        if (identifier === Command.IDENTIFIER.RELOAD) {
            reload();
            return;
        }

        if (identifier === Command.IDENTIFIER.SET_QUERY_PARAMETER) {
            const url = new URL(location.href);
            url.search = str.decode(frame);
            history.replaceState(history.state, "", url);
            return;
        }

        if (identifier === Command.IDENTIFIER.SET_TIMEOUT) {
            const request = u32.decode(frame);
            const delay_in_ms = u32.decode(frame);
            setTimeout(() => host.emit(Event.IDENTIFIER.TIMEOUT, request), delay_in_ms);
            return;
        }

        if (identifier === Command.IDENTIFIER.FETCH) {
            const request = u32.decode(frame);
            const method = find_name(METHOD, u8.decode(frame));
            const path = str.decode(frame);
            fetch_request(request, method, path, bytes.decode(frame).slice());
            return;
        }

        if (identifier === Command.IDENTIFIER.PERSIST) {
            persist();
            return;
        }

        if (identifier === Command.IDENTIFIER.OCCUPANCY) {
            occupancy(str.decode(frame));
            return;
        }

        if (identifier === Command.IDENTIFIER.VACANCY) {
            vacancy(str.decode(frame));
            return;
        }

        if (identifier === Command.IDENTIFIER.CREATE_CREDENTIAL) {
            const request = u32.decode(frame);
            const user = bytes.decode(frame).slice();
            const name = str.decode(frame);
            Credential.create(request, user, name, bytes.decode(frame).slice());
            return;
        }

        if (identifier === Command.IDENTIFIER.GET_CREDENTIAL) {
            const request = u32.decode(frame);
            const allow = Array.from({ length: u16.decode(frame) }, () => bytes.decode(frame).slice());
            Credential.get(request, allow, bytes.decode(frame).slice());
            return;
        }

        if (identifier === Command.IDENTIFIER.CONNECTION_CREATE) {
            const connection = u32.decode(frame);
            Connection.create(connection, str.decode(frame));
            return;
        }

        if (identifier === Command.IDENTIFIER.CONNECTION_NEGOTIATE) {
            Connection.negotiate(u32.decode(frame));
            return;
        }

        if (identifier === Command.IDENTIFIER.CONNECTION_DESCRIPTION) {
            const connection = u32.decode(frame);
            const sdp_type = find_name(SDP_TYPE, u8.decode(frame));
            Connection.description(connection, sdp_type, str.decode(frame));
            return;
        }

        if (identifier === Command.IDENTIFIER.CONNECTION_CANDIDATE) {
            const connection = u32.decode(frame);
            const media_line = u16.decode(frame);
            const media_id = str.decode(frame);
            Connection.candidate(connection, media_line, media_id, str.decode(frame));
            return;
        }

        if (identifier === Command.IDENTIFIER.CONNECTION_DATA) {
            const connection = u32.decode(frame);
            Connection.data(connection, bytes.decode(frame).slice());
            return;
        }

        if (identifier === Command.IDENTIFIER.CONNECTION_DISCARD) {
            Connection.discard(u32.decode(frame));
            return;
        }

        const element = document.getElementById(id.decode(frame));
        if (!element) return;
        switch (identifier) {
            case Command.IDENTIFIER.SET_TEXT: element.textContent = str.decode(frame); break;
            case Command.IDENTIFIER.SET_VALUE: {
                const value = str.decode(frame);
                if (element !== composing_element) element.value = value;
                break;
            }
            case Command.IDENTIFIER.SET_ATTRIBUTE: {
                const attribute = find_name(ATTRIBUTE, u16.decode(frame));
                set_attribute(element, attribute, str.decode(frame));
                break;
            }
            case Command.IDENTIFIER.REMOVE_ATTRIBUTE: remove_attribute(element, find_name(ATTRIBUTE, u16.decode(frame))); break;
            case Command.IDENTIFIER.ADD_CLASS: element.classList.add(find_name(CLASS_NAME, u16.decode(frame))); break;
            case Command.IDENTIFIER.REMOVE_CLASS: element.classList.remove(find_name(CLASS_NAME, u16.decode(frame))); break;
            case Command.IDENTIFIER.SET_STYLE: {
                const property = find_name(STYLE_PROPERTY, u16.decode(frame));
                element.style.setProperty(property, style_value.decode(frame));
                break;
            }
            case Command.IDENTIFIER.REMOVE_STYLE: element.style.removeProperty(find_name(STYLE_PROPERTY, u16.decode(frame))); break;
            case Command.IDENTIFIER.SHOW_MODAL: element.showModal(); break;
            case Command.IDENTIFIER.CLOSE: element.close(); break;
            case Command.IDENTIFIER.FOCUS: element.focus(); break;
            case Command.IDENTIFIER.JS_FN: JS_FN[find_name(JS_FN.NAME, u16.decode(frame))](element); break;
            case Command.IDENTIFIER.READ_FILE: {
                const request = u32.decode(frame);
                read_file(request, u32.decode(frame), element);
                break;
            }
        }
    }
}

/**
 * Event to app. Mirrors `Input for Event`.
 */
class Event {
    static IDENTIFIER = Object.freeze({
        ELEMENT: 1,
        WINDOW_RESIZE: 2,
        WINDOW_SCROLL: 3,
        WINDOW_PAGE_HIDE: 4,
        WINDOW_VISIBILITY: 5,
        WINDOW_FULLSCREEN: 6,
        VISUAL_VIEWPORT_RESIZE: 7,
        VISUAL_VIEWPORT_SCROLL: 8,
        FILE_PART: 9,
        FILE_UNREADABLE: 10,
        TIMEOUT: 11,
        RESPONSE: 12,
        PERSISTENT: 13,
        BEST_EFFORT: 14,
        VACANCY: 15,
        CONNECTION_DESCRIPTION: 16,
        CONNECTION_CANDIDATE: 17,
        CONNECTION_DATA: 18,
        CONNECTION_STATE: 19,
    });

    /**
     * Encode 1 event.
     *
     * @param {Uint8Array} destination
     * @param {number} identifier - `Event.IDENTIFIER`
     * @param {...*} fields
     * @returns {Uint8Array | undefined} frame, or undefined when the fields do not fit
     */
    static encode(destination, identifier, ...fields) {
        const frame = new Frame(destination);
        u8.encode(frame, identifier);
        switch (identifier) {
            case Event.IDENTIFIER.ELEMENT: {
                const [event, client_x, client_y, local_x, local_y] = fields;
                u8.encode(frame, find_number(EVENT_TYPE, event.type));
                id.encode(frame, event.target.id ?? "");
                u8.encode(frame, key_number(event));
                u8.encode(frame, flags(event));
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
                break;
            }
            case Event.IDENTIFIER.WINDOW_RESIZE: {
                const [width_in_px, height_in_px] = fields;
                f32.encode(frame, width_in_px);
                f32.encode(frame, height_in_px);
                break;
            }
            case Event.IDENTIFIER.WINDOW_SCROLL:
            case Event.IDENTIFIER.VISUAL_VIEWPORT_SCROLL: {
                const [x_in_px, y_in_px] = fields;
                f32.encode(frame, x_in_px);
                f32.encode(frame, y_in_px);
                break;
            }
            case Event.IDENTIFIER.WINDOW_PAGE_HIDE: break;
            case Event.IDENTIFIER.WINDOW_VISIBILITY: u8.encode(frame, find_number(VISIBILITY_STATE, fields[0])); break;
            case Event.IDENTIFIER.WINDOW_FULLSCREEN: u8.encode(frame, find_number(FULLSCREEN_EVENT, fields[0])); break;
            case Event.IDENTIFIER.VISUAL_VIEWPORT_RESIZE: {
                const [width_in_px, height_in_px, scale] = fields;
                f32.encode(frame, width_in_px);
                f32.encode(frame, height_in_px);
                f32.encode(frame, scale);
                break;
            }
            case Event.IDENTIFIER.FILE_PART: {
                const [request, size, file_bytes] = fields;
                u32.encode(frame, request);
                u32.encode(frame, size);
                bytes.encode(frame, file_bytes);
                break;
            }
            case Event.IDENTIFIER.FILE_UNREADABLE: u32.encode(frame, fields[0]); break;
            case Event.IDENTIFIER.TIMEOUT: u32.encode(frame, fields[0]); break;
            case Event.IDENTIFIER.RESPONSE: {
                const [request, status, body] = fields;
                u32.encode(frame, request);
                u16.encode(frame, status);
                bytes.encode(frame, body);
                break;
            }
            case Event.IDENTIFIER.PERSISTENT: break;
            case Event.IDENTIFIER.BEST_EFFORT: break;
            case Event.IDENTIFIER.VACANCY: str.encode(frame, fields[0]); break;
            case Event.IDENTIFIER.CONNECTION_DESCRIPTION: {
                const [connection, sdp_type, sdp] = fields;
                u32.encode(frame, connection);
                u8.encode(frame, find_number(SDP_TYPE, sdp_type));
                str.encode(frame, sdp);
                break;
            }
            case Event.IDENTIFIER.CONNECTION_CANDIDATE: {
                const [connection, media_line, media_id, candidate] = fields;
                u32.encode(frame, connection);
                u16.encode(frame, media_line);
                str.encode(frame, media_id);
                str.encode(frame, candidate);
                break;
            }
            case Event.IDENTIFIER.CONNECTION_DATA: {
                const [connection, data] = fields;
                u32.encode(frame, connection);
                bytes.encode(frame, data);
                break;
            }
            case Event.IDENTIFIER.CONNECTION_STATE: {
                const [connection, state] = fields;
                u32.encode(frame, connection);
                u8.encode(frame, find_number(CONNECTION_STATE, state));
                break;
            }
            default: throw new RangeError(`identifier: ${identifier}`);
        }
        return frame.head();
    }
}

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

const ROOTLESS = ["pointercancel", "pointermove", "pointerup"];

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
    "colspan",
    "content",
    "data-color-scheme",
    "data-inline-align",
    "data-surround",
    "disabled",
    "hidden",
    "href",
    "lang",
    "max",
    "required",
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

const SDP_TYPE = [
    null,
    "offer",
    "answer",
];

const CONNECTION_STATE = [
    null,
    "open",
    "closed",
    "failed",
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
    IDENTIFIER: Object.freeze({
        INTEGER: 1,
        KEYWORD: 2,
        LENGTH: 3,
        LIST: 4,
        NUMBER: 5,
        TEXT: 6,
    }),
    decode(frame) {
        const identifier = u8.decode(frame);
        switch (identifier) {
            case style_value.IDENTIFIER.INTEGER:
                return String(i32.decode(frame));
            case style_value.IDENTIFIER.KEYWORD:
                return find_name(KEYWORD, u16.decode(frame));
            case style_value.IDENTIFIER.LENGTH: {
                const value = f32.decode(frame);
                return `${value}${find_name(UNIT, u8.decode(frame))}`;
            }
            case style_value.IDENTIFIER.LIST: {
                const count = u8.decode(frame);
                const items = [];
                for (let index = 0; index < count; index++) items.push(style_value.decode(frame));
                return items.join(" ");
            }
            case style_value.IDENTIFIER.NUMBER:
                return String(f32.decode(frame));
            case style_value.IDENTIFIER.TEXT:
                return str.decode(frame);
            default:
                throw new RangeError(`style value: ${identifier}`);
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

class Host {
    process_event = null;
    event_frame = new Uint8Array(Ring.EVENT.frame_max);
    command_frame = new Uint8Array(Ring.COMMAND.frame_max);
    draining = false;
    queued = [];
    queue_serving = false;

    drain() {
        if (this.draining) return;
        this.draining = true;
        try {
            for (;;) {
                const length = arena.read_ring(Ring.COMMAND, this.command_frame);
                if (length === 0) return;
                try {
                    Command.execute(new Frame(this.command_frame.subarray(0, length)));
                } catch (error) {
                    console.error("[host] command:", error);
                }
            }
        } finally {
            this.draining = false;
        }
    }

    async serve() {
        for (;;) {
            const write = arena.get_write_count(Ring.COMMAND);
            this.drain();
            await arena.wait(Ring.COMMAND, write);
        }
    }

    /**
     * Encode and write 1 event.
     *
     * @param {number} identifier - `Event.IDENTIFIER`
     * @param {...*} fields - see `Event.encode`
     * @returns {boolean} false when the ring is full. An event whose fields do not fit is dropped and counts as written.
     */
    emit(identifier, ...fields) {
        const frame = Event.encode(this.event_frame, identifier, ...fields);
        if (frame === undefined) return true;
        if (!arena.write_ring(Ring.EVENT, frame)) return false;

        arena.notify(Ring.EVENT);
        if (this.process_event) {
            this.process_event();
            this.drain();
        }
        return true;
    }

    queue(identifier, ...fields) {
        return new Promise((resolve, reject) => {
            this.queued.push([identifier, fields, resolve, reject]);
            this.serve_queue();
        });
    }

    async serve_queue() {
        if (this.queue_serving) return;
        this.queue_serving = true;
        while (this.queued.length > 0) {
            const [identifier, fields, resolve, reject] = this.queued[0];
            let written;
            try {
                written = this.emit(identifier, ...fields);
            } catch (error) {
                this.queued.shift();
                reject(error);
                continue;
            }
            if (written) {
                this.queued.shift();
                resolve();
            } else {
                await new Promise((resolve) => setTimeout(resolve, 0));
            }
        }
        this.queue_serving = false;
    }
}

class Connection {
    static BACKLOG_COMMAND_SIZE_MAX = 4194304;
    static BACKLOG_EVENT_SIZE_MAX = 16777216;
    static BUFFERED_AMOUNT = Object.freeze({
        LOW: 262144,
        HIGH: 1048576,
    });
    static entries = new Map();

    static is_current(entry) {
        return this.entries.get(entry.connection) === entry;
    }

    static emit(entry, identifier, ...fields) {
        return host.queue(identifier, entry.connection, ...fields).catch((error) => {
            console.warn("[connection] event:", entry.connection, error);
            this.fail(entry);
        });
    }

    static fail(entry) {
        if (!this.is_current(entry)) return;
        this.discard(entry.connection);
        this.emit(entry, Event.IDENTIFIER.CONNECTION_STATE, "failed");
    }

    static run(entry, task) {
        entry.chain = entry.chain
            .then(() => (this.is_current(entry) ? task() : undefined))
            .catch((error) => {
                console.warn("[connection] failed:", entry.connection, error);
                this.fail(entry);
            });
    }

    static flush(entry) {
        if (!this.is_current(entry)) return;
        try {
            while (entry.backlog_command.length > 0 && entry.channel.bufferedAmount <= this.BUFFERED_AMOUNT.HIGH) {
                const data = entry.backlog_command.shift();
                entry.backlog_command_size -= data.length;
                entry.channel.send(data);
            }
        } catch (error) {
            console.warn("[connection] data:", entry.connection, error);
            this.fail(entry);
        }
    }

    static create(connection, configuration) {
        this.discard(connection);
        const entry = {
            connection,
            peer: null,
            channel: null,
            backlog_command: [],
            backlog_command_size: 0,
            backlog_event_size: 0,
            chain: Promise.resolve(),
        };
        this.entries.set(connection, entry);
        this.run(entry, () => {
            const peer = new RTCPeerConnection(configuration === "" ? {} : JSON.parse(configuration));
            const channel = peer.createDataChannel("", { negotiated: true, id: 0 });
            channel.binaryType = "arraybuffer";
            channel.bufferedAmountLowThreshold = this.BUFFERED_AMOUNT.LOW;
            entry.peer = peer;
            entry.channel = channel;

            peer.onicecandidate = ({ candidate }) => {
                if (!candidate || candidate.candidate === "" || !this.is_current(entry)) return;
                this.emit(
                    entry, Event.IDENTIFIER.CONNECTION_CANDIDATE,
                    candidate.sdpMLineIndex ?? 0, candidate.sdpMid ?? "", candidate.candidate,
                );
            };
            peer.onconnectionstatechange = () => {
                if (peer.connectionState === "failed") this.fail(entry);
            };
            channel.onopen = () => {
                if (this.is_current(entry)) this.emit(entry, Event.IDENTIFIER.CONNECTION_STATE, "open");
            };
            channel.onclose = () => {
                if (!this.is_current(entry)) return;
                this.discard(connection);
                this.emit(entry, Event.IDENTIFIER.CONNECTION_STATE, "closed");
            };
            channel.onmessage = ({ data }) => {
                if (!this.is_current(entry)) return;
                if (!(data instanceof ArrayBuffer)) {
                    this.fail(entry);
                    return;
                }
                const bytes = new Uint8Array(data);
                entry.backlog_event_size += bytes.length;
                if (entry.backlog_event_size > this.BACKLOG_EVENT_SIZE_MAX) {
                    console.warn("[connection] event backlog:", connection, entry.backlog_event_size);
                    this.fail(entry);
                    return;
                }
                this.emit(entry, Event.IDENTIFIER.CONNECTION_DATA, bytes).then(() => {
                    entry.backlog_event_size -= bytes.length;
                });
            };
            channel.onbufferedamountlow = () => this.flush(entry);
        });
    }

    static negotiate(connection) {
        const entry = this.entries.get(connection);
        if (!entry) return;
        this.run(entry, async () => {
            await entry.peer.setLocalDescription();
            if (!this.is_current(entry)) return;
            const { type, sdp } = entry.peer.localDescription;
            this.emit(entry, Event.IDENTIFIER.CONNECTION_DESCRIPTION, type, sdp);
        });
    }

    static description(connection, sdp_type, sdp) {
        const entry = this.entries.get(connection);
        if (!entry) return;
        this.run(entry, () => entry.peer.setRemoteDescription({ type: sdp_type, sdp }));
    }

    static candidate(connection, media_line, media_id, candidate) {
        const entry = this.entries.get(connection);
        if (!entry) return;
        this.run(entry, async () => {
            try {
                await entry.peer.addIceCandidate({ sdpMLineIndex: media_line, sdpMid: media_id, candidate });
            } catch (error) {
                console.warn("[connection] candidate:", connection, error);
            }
        });
    }

    static data(connection, data) {
        const entry = this.entries.get(connection);
        if (!entry || entry.channel?.readyState !== "open") return;
        if (entry.backlog_command_size + data.length > this.BACKLOG_COMMAND_SIZE_MAX) {
            console.warn("[connection] command backlog:", connection, entry.backlog_command_size + data.length);
            this.fail(entry);
            return;
        }
        entry.backlog_command.push(data);
        entry.backlog_command_size += data.length;
        this.flush(entry);
    }

    static discard(connection) {
        const entry = this.entries.get(connection);
        if (!entry) return;
        this.entries.delete(connection);
        entry.peer?.close();
    }
}

const arena = new Arena();
const host = new Host();

let composing_element = null;

const service_worker_registration = SERVICE_WORKER_URL !== null && "serviceWorker" in navigator
    ? navigator.serviceWorker.register(SERVICE_WORKER_URL).catch((error) => {
        console.warn("SW registration failed:", error);
        return null;
    })
    : Promise.resolve(null);

async function main() {
    const parameters = new URLSearchParams(location.search);
    if (parameters.has("eruda")) {
        const script = document.createElement("script");
        script.src = new URL("./js/eruda.js?v={version}", import.meta.url).href;
        script.onload = () => eruda.init();
        document.body.appendChild(script);
    }

    update_device_pixel();
    const module = await WebAssembly.compileStreaming(fetch(new URL("app_bg.wasm?v={version}", APP_DIRECTORY)));

    if (!WebAssembly.Module.imports(module).some((entry) => entry.kind === "memory")) {
        (async () => {
            const { default: instantiate, Queue, arena_offset, initialize, process_event } =
                await import(new URL("app.js?v={version}", APP_DIRECTORY).href);
            const wasm = await instantiate({ module_or_path: module });

            arena.memory = wasm.memory;
            arena.buffer = null;
            initialize();
            arena.offset = arena_offset();

            host.process_event = process_event;

            await Queue.start(...read_environment());
            bind();
            process_event();
            host.drain();
        })();
        return;
    }

    if (typeof SharedArrayBuffer === "undefined") {
        try_recover_to_worker_thread().then((reloading) => {
            if (!reloading) console.error("[host] cross-origin isolation unavailable");
        });
        return;
    }

    arena.memory = new WebAssembly.Memory({
        initial: Math.ceil(Arena.SIZE / 65536) + 256,
        maximum: Arena.MEMORY_MAXIMUM,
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
        find_number(VISIBILITY_STATE, document.visibilityState),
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
    const log_key = "app:reload-log";
    const window_in_ms = 60000;
    const limit = 3;
    try {
        const now_in_ms = Date.now();
        const log = JSON.parse(sessionStorage.getItem(log_key) ?? "[]")
            .filter((time_in_ms) => now_in_ms - time_in_ms < window_in_ms);
        if (log.length >= limit) {
            console.error("[reload] suppressed:", log.length);
            return false;
        }
        log.push(now_in_ms);
        sessionStorage.setItem(log_key, JSON.stringify(log));
    } catch (error) {
        console.error("[reload] suppressed:", error);
        return false;
    }
    location.reload();
    return true;
}

async function persist() {
    let persistent;
    try {
        persistent = await navigator.storage.persist();
    } catch (error) {
        console.warn("[persist] failed:", error);
        return;
    }
    await host.queue(persistent ? Event.IDENTIFIER.PERSISTENT : Event.IDENTIFIER.BEST_EFFORT);
}

const occupancies = new Map();

function occupancy(name) {
    if (occupancies.has(name)) return;
    const vacated = new Promise((resolve) => occupancies.set(name, resolve));
    navigator.locks?.request(name, { mode: "shared" }, () => vacated)
        .catch((error) => console.warn("[occupancy] failed:", error));
}

function vacancy(name) {
    occupancies.get(name)?.();
    occupancies.delete(name);
    navigator.locks?.request(name, () => host.queue(Event.IDENTIFIER.VACANCY, name))
        .catch((error) => console.warn("[vacancy] failed:", error));
}

const PASSWORD_TOGGLE = 'input[type="checkbox"][data-facet="eye"][aria-controls]';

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
        if (response_body.length > BODY_SIZE_MAX) {
            throw new RangeError(`response body: ${response_body.length} > ${BODY_SIZE_MAX}`);
        }
    } catch (error) {
        status = 0;
        response_body = TEXT_ENCODER.encode(String(error?.message ?? error));
    }
    await host.queue(Event.IDENTIFIER.RESPONSE, request, status, response_body);
}

async function read_file(request, offset, element) {
    const file = element.files?.[0];
    if (!file) return;
    let file_bytes;
    try {
        if (file.size > 0xFFFFFFFF) throw new RangeError(`file size: ${file.size}`);
        file_bytes = new Uint8Array(await file.slice(offset, offset + FILE_PART_SIZE_MAX).arrayBuffer());
    } catch (error) {
        console.warn("[host] read_file:", error);
    }
    const ended = file_bytes === undefined || offset + file_bytes.length >= file.size;
    if (ended && element.files?.[0] === file) element.value = "";
    await (file_bytes === undefined
        ? host.queue(Event.IDENTIFIER.FILE_UNREADABLE, request)
        : host.queue(Event.IDENTIFIER.FILE_PART, request, file.size, file_bytes));
}

class Credential {
    static CHALLENGE_LENGTH = 32;
    static ALGORITHM = [-8, -7, -257];

    static async create(request, user, name, salt) {
        await this.emit(request, () => navigator.credentials.create({
            publicKey: {
                challenge: crypto.getRandomValues(new Uint8Array(this.CHALLENGE_LENGTH)),
                rp: { name: location.hostname },
                user: { id: user, name, displayName: name },
                pubKeyCredParams: this.ALGORITHM.map((alg) => ({ type: "public-key", alg })),
                authenticatorSelection: { residentKey: "required", userVerification: "required" },
                extensions: { prf: { eval: { first: salt } } },
            },
        }));
    }

    static async get(request, allow, salt) {
        await this.emit(request, () => navigator.credentials.get({
            publicKey: {
                challenge: crypto.getRandomValues(new Uint8Array(this.CHALLENGE_LENGTH)),
                allowCredentials: allow.map((identity) => ({ type: "public-key", id: identity })),
                userVerification: "required",
                extensions: { prf: { eval: { first: salt } } },
            },
        }));
    }

    static async emit(request, call) {
        let status;
        let body;
        try {
            const credential = await call();
            const identity = new Uint8Array(credential.rawId);
            const output = credential.getClientExtensionResults().prf?.results?.first;
            const prf = output === undefined ? new Uint8Array(0) : new Uint8Array(output);
            const frame = new Frame(new Uint8Array(2 * u16.size + identity.length + prf.length));
            bytes.encode(frame, identity);
            bytes.encode(frame, prf);
            status = 200;
            body = frame.bytes;
        } catch (error) {
            status = 0;
            body = TEXT_ENCODER.encode(String(error?.name ?? error));
        }
        await host.queue(Event.IDENTIFIER.RESPONSE, request, status, body);
    }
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
        "play",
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
    play(element) {
        element.play().catch(() => {});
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
function emit_element(event) {
    const root = root_of(event.target);
    if (!root && !ROOTLESS.includes(event.type)
        && !(event.type.startsWith("key") && [document.body, document.documentElement].includes(event.target))) return;
    if (event.type === "submit") event.preventDefault();

    const client_x = event.clientX ?? 0;
    const client_y = event.clientY ?? 0;
    const rectangle = root && event.clientX !== undefined ? root.getBoundingClientRect() : null;
    host.emit(Event.IDENTIFIER.ELEMENT, event, client_x, client_y, rectangle ? client_x - rectangle.left : 0, rectangle ? client_y - rectangle.top : 0);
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
    emit_element(event);
}

function emit_scroll(event) {
    if (event.target === document) {
        host.emit(Event.IDENTIFIER.WINDOW_SCROLL, window.scrollX, window.scrollY);
        return;
    }
    if (!root_of(event.target)) return;

    host.emit(Event.IDENTIFIER.ELEMENT, event, event.target.scrollLeft, event.target.scrollTop, 0, 0);
}

function key_number(event) {
    const key = event.key?.length === 1 ? event.key.toLowerCase() : event.key;
    return find_number(KEY_NAME, key);
}

function button_number(event) {
    if (!(event instanceof PointerEvent)) return 0;
    return POINTER_BUTTON_RANK.indexOf(POINTER_BUTTON[event.button]) + 1;
}

function flags(event) {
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

function bind() {
    bind_style();
    for (const type of [
        "change", "click", "contextmenu", "copy", "cut", "focusin", "focusout", "input",
        "paste", "pointercancel", "pointerdown", "pointerup", "submit"
    ]) {
        document.addEventListener(type, emit_element);
    }
    for (const type of ["cancel", "close"]) {
        document.addEventListener(type, emit_element, true);
    }
    document.addEventListener("pointermove", emit_element, { passive: true });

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
            host.emit(Event.IDENTIFIER.WINDOW_RESIZE, document.documentElement.clientWidth, window.innerHeight);
        }, 100);
    });

    let visual_viewport_resize_timer;
    window.visualViewport?.addEventListener("resize", (event) => {
        clearTimeout(visual_viewport_resize_timer);
        visual_viewport_resize_timer = setTimeout(() => {
            const { width, height, scale } = event.target;
            host.emit(Event.IDENTIFIER.VISUAL_VIEWPORT_RESIZE, width, height, scale);
        }, 100);
    });
    window.visualViewport?.addEventListener("scroll", (event) => {
        host.emit(Event.IDENTIFIER.VISUAL_VIEWPORT_SCROLL, event.target.offsetLeft, event.target.offsetTop);
    });

    document.addEventListener("scroll", emit_scroll, { capture: true, passive: true });

    window.addEventListener("pagehide", (event) => {
        if (event.persisted) return;
        host.emit(Event.IDENTIFIER.WINDOW_PAGE_HIDE);
    });

    for (const type of FULLSCREEN_EVENT.slice(1)) {
        document.addEventListener(type, (event) => {
            host.emit(Event.IDENTIFIER.WINDOW_FULLSCREEN, event.type);
        });
    }

    document.addEventListener("visibilitychange", () => {
        host.emit(Event.IDENTIFIER.WINDOW_VISIBILITY, document.visibilityState);
    });
}

function preferred_color_scheme() {
    const scheme = window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
    const contrast = window.matchMedia("(prefers-contrast: more)").matches ? "-more-contrast"
        : window.matchMedia("(prefers-contrast: less)").matches ? "-less-contrast"
        : "";
    return `${scheme}${contrast}`;
}

main();
