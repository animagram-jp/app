export const COMMAND_DATA_SIZE_MAX = 4194304;
export const EVENT_DATA_SIZE_MAX = 16777216;
const BUFFERED_AMOUNT_LOW = 262144;
const BUFFERED_AMOUNT_HIGH = 1048576;

const entries = new Map();
let Event = null;
let queue = null;

export function bind(event, queue_event) {
    Event = event;
    queue = queue_event;
}

function is_current(entry) {
    return entries.get(entry.connection) === entry;
}

function emit(entry, identifier, ...fields) {
    return queue(identifier, entry.connection, ...fields).catch((error) => {
        console.warn("[connection] event:", entry.connection, error);
        fail(entry);
    });
}

function fail(entry) {
    if (!is_current(entry)) return;
    discard(entry.connection);
    emit(entry, Event.IDENTIFIER.CONNECTION_STATE, "failed");
}

function run(entry, task) {
    entry.chain = entry.chain
        .then(() => (is_current(entry) ? task() : undefined))
        .catch((error) => {
            console.warn("[connection] failed:", entry.connection, error);
            fail(entry);
        });
}

function flush(entry) {
    if (!is_current(entry)) return;
    try {
        while (entry.command_data.length > 0 && entry.channel.bufferedAmount <= BUFFERED_AMOUNT_HIGH) {
            const data = entry.command_data.shift();
            entry.command_data_size -= data.length;
            entry.channel.send(data);
        }
    } catch (error) {
        console.warn("[connection] data:", entry.connection, error);
        fail(entry);
    }
}

export function create(connection, configuration) {
    discard(connection);
    const entry = {
        connection,
        peer: null,
        channel: null,
        command_data: [],
        command_data_size: 0,
        event_data_size: 0,
        chain: Promise.resolve(),
    };
    entries.set(connection, entry);
    run(entry, () => {
        const peer = new RTCPeerConnection(configuration === "" ? {} : JSON.parse(configuration));
        const channel = peer.createDataChannel("", { negotiated: true, id: 0 });
        channel.binaryType = "arraybuffer";
        channel.bufferedAmountLowThreshold = BUFFERED_AMOUNT_LOW;
        entry.peer = peer;
        entry.channel = channel;

        peer.onicecandidate = ({ candidate }) => {
            if (!candidate || candidate.candidate === "" || !is_current(entry)) return;
            emit(
                entry, Event.IDENTIFIER.CONNECTION_CANDIDATE,
                candidate.sdpMLineIndex ?? 0, candidate.sdpMid ?? "", candidate.candidate,
            );
        };
        peer.onconnectionstatechange = () => {
            if (peer.connectionState === "failed") fail(entry);
        };
        channel.onopen = () => {
            if (is_current(entry)) emit(entry, Event.IDENTIFIER.CONNECTION_STATE, "open");
        };
        channel.onclose = () => {
            if (!is_current(entry)) return;
            discard(connection);
            emit(entry, Event.IDENTIFIER.CONNECTION_STATE, "closed");
        };
        channel.onmessage = ({ data }) => {
            if (!is_current(entry)) return;
            if (!(data instanceof ArrayBuffer)) {
                fail(entry);
                return;
            }
            const bytes = new Uint8Array(data);
            entry.event_data_size += bytes.length;
            if (entry.event_data_size > EVENT_DATA_SIZE_MAX) {
                console.warn("[connection] event data:", connection, entry.event_data_size);
                fail(entry);
                return;
            }
            emit(entry, Event.IDENTIFIER.CONNECTION_DATA, bytes).then(() => {
                entry.event_data_size -= bytes.length;
            });
        };
        channel.onbufferedamountlow = () => flush(entry);
    });
}

export function negotiate(connection) {
    const entry = entries.get(connection);
    if (!entry) return;
    run(entry, async () => {
        await entry.peer.setLocalDescription();
        if (!is_current(entry)) return;
        const { type, sdp } = entry.peer.localDescription;
        emit(entry, Event.IDENTIFIER.CONNECTION_DESCRIPTION, type, sdp);
    });
}

export function description(connection, sdp_type, sdp) {
    const entry = entries.get(connection);
    if (!entry) return;
    run(entry, () => entry.peer.setRemoteDescription({ type: sdp_type, sdp }));
}

export function candidate(connection, media_line, media_id, candidate) {
    const entry = entries.get(connection);
    if (!entry) return;
    run(entry, async () => {
        try {
            await entry.peer.addIceCandidate({ sdpMLineIndex: media_line, sdpMid: media_id, candidate });
        } catch (error) {
            console.warn("[connection] candidate:", connection, error);
        }
    });
}

export function data(connection, data) {
    const entry = entries.get(connection);
    if (!entry || entry.channel?.readyState !== "open") return;
    if (entry.command_data_size + data.length > COMMAND_DATA_SIZE_MAX) {
        console.warn("[connection] command data:", connection, entry.command_data_size + data.length);
        fail(entry);
        return;
    }
    entry.command_data.push(data);
    entry.command_data_size += data.length;
    flush(entry);
}

export function discard(connection) {
    const entry = entries.get(connection);
    if (!entry) return;
    entries.delete(connection);
    entry.peer?.close();
}
