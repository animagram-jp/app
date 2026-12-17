export const OFFSET = Object.freeze({
    COUNTER_WRITE: 0,
    COUNTER_READ: 64,
    DATA: 128,
});

export const LENGTH_PREFIX = 4;
export const ALIGNMENT = 4;
export const PADDING_MARK = 0xFFFFFFFF;

export class Ring {
    static EVENT = new Ring({
        start: 0,
        data_size: 262144,
        frame_max: 65536,
    });
    static COMMAND = new Ring({
        start: Ring.EVENT.start + OFFSET.DATA + Ring.EVENT.data_size,
        data_size: 1048576,
        frame_max: Ring.EVENT.frame_max,
    });

    constructor({ start, data_size, frame_max }) {
        this.start = start;
        this.data_size = data_size;
        this.frame_max = frame_max;
    }

    record_size(length) {
        return LENGTH_PREFIX + Math.ceil(length / ALIGNMENT) * ALIGNMENT;
    }
}

export const ARENA_SIZE = Ring.COMMAND.start + OFFSET.DATA + Ring.COMMAND.data_size;

export const TEXT_ENCODER = new TextEncoder();
const TEXT_DECODER = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

export class Frame {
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

export const u8 = {
    size: 1,
    decode(frame) {
        return frame.view.getUint8(frame.take(u8.size));
    },
    encode(frame, value) {
        frame.view.setUint8(frame.take(u8.size), value);
    },
};

export const u16 = {
    size: 2,
    decode(frame) {
        return frame.view.getUint16(frame.take(u16.size), true);
    },
    encode(frame, value) {
        frame.view.setUint16(frame.take(u16.size), value, true);
    },
};

export const u32 = {
    size: 4,
    decode(frame) {
        return frame.view.getUint32(frame.take(u32.size), true);
    },
    encode(frame, value) {
        frame.view.setUint32(frame.take(u32.size), value, true);
    },
};

export const i32 = {
    size: 4,
    decode(frame) {
        return frame.view.getInt32(frame.take(i32.size), true);
    },
};

export const f32 = {
    size: 4,
    decode(frame) {
        return frame.view.getFloat32(frame.take(f32.size), true);
    },
    encode(frame, value) {
        frame.view.setFloat32(frame.take(f32.size), value, true);
    },
};

export const f64 = {
    size: 8,
    encode(frame, value) {
        frame.view.setFloat64(frame.take(f64.size), value, true);
    },
};

export const bytes = {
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

export const str = {
    decode(frame) {
        return TEXT_DECODER.decode(bytes.decode(frame));
    },
    encode(frame, value) {
        bytes.encode(frame, TEXT_ENCODER.encode(value));
    },
};

/**
 * typed array view must be regenerated when memory.buffer changes.
 */
export class Arena {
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
        return Atomics.load(this.uint32, this.counter_at(ring, OFFSET.COUNTER_WRITE));
    }

    notify(ring) {
        this.refresh();
        Atomics.notify(this.int32, this.counter_at(ring, OFFSET.COUNTER_WRITE));
    }

    wait(ring, write) {
        this.refresh();
        const result = Atomics.waitAsync(this.int32, this.counter_at(ring, OFFSET.COUNTER_WRITE), write | 0);
        return result.async ? result.value : undefined;
    }

    frame_length(ring, position) {
        const length = this.data_view.getUint32(this.offset + ring.start + OFFSET.DATA + position, true);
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
        const write_counter = this.counter_at(ring, OFFSET.COUNTER_WRITE);
        const read_counter = this.counter_at(ring, OFFSET.COUNTER_READ);

        const size = ring.record_size(source.length);
        let write = Atomics.load(this.uint32, write_counter);
        const read = Atomics.load(this.uint32, read_counter);
        let used = (write - read) >>> 0;
        let position = write & (ring.data_size - 1);

        const tail = ring.data_size - position;
        if (size > tail) {
            if (used + tail > ring.data_size) return false;
            this.data_view.setUint32(this.offset + ring.start + OFFSET.DATA + position, PADDING_MARK, true);
            write = (write + tail) >>> 0;
            Atomics.store(this.uint32, write_counter, write);
            used += tail;
            position = 0;
        }
        if (used + size > ring.data_size) return false;

        const record = this.offset + ring.start + OFFSET.DATA + position;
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
        const write_counter = this.counter_at(ring, OFFSET.COUNTER_WRITE);
        const read_counter = this.counter_at(ring, OFFSET.COUNTER_READ);

        let read = Atomics.load(this.uint32, read_counter);
        for (;;) {
            const write = Atomics.load(this.uint32, write_counter);
            if (read === write) return 0;

            const position = read & (ring.data_size - 1);
            const record = this.offset + ring.start + OFFSET.DATA + position;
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
