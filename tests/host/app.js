import { ARENA_SIZE, Arena, OFFSET, Ring } from "../js/arena.js";

const arena = new Arena();
const event_frame = new Uint8Array(Ring.EVENT.frame_max);

function unread_size() {
    const write = arena.get_write_count(Ring.COMMAND);
    const read = Atomics.load(arena.uint32, arena.counter_at(Ring.COMMAND, OFFSET.COUNTER_READ));
    return (write - read) >>> 0;
}

function exchange(path, body) {
    const request = new XMLHttpRequest();
    request.open("POST", new URL(`${path}?unread=${unread_size()}`, import.meta.url), false);
    request.send(body);
    for (const command of JSON.parse(request.responseText)) {
        if (!arena.write_ring(Ring.COMMAND, Uint8Array.from(command))) throw new RangeError("command ring is full");
    }
}

export default async function instantiate() {
    arena.memory = new WebAssembly.Memory({ initial: Math.ceil(ARENA_SIZE / 65536) });
    return { memory: arena.memory };
}

export function initialize() {}

export function arena_offset() {
    return arena.offset;
}

export function process_event() {
    const length = arena.read_ring(Ring.EVENT, event_frame);
    if (length === 0) return;
    exchange("./event", event_frame.slice(0, length));
}

export const App = {
    async start() {
        exchange("./start", null);
    },
};
