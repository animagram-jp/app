export const BUFFERED_AMOUNT_LOW = 262144;
export const BUFFERED_AMOUNT_HIGH = 1048576;
export const SEND_QUEUE_SIZE_MAX = 4194304;

export class Connections {
    constructor(emit, load_ice_servers) {
        this.emit = emit;
        this.load_ice_servers = load_ice_servers;
        this.entries = new Map();
    }

    is_current(entry) {
        return this.entries.get(entry.connection) === entry;
    }

    run(entry, task) {
        entry.chain = entry.chain
            .then(() => (this.is_current(entry) ? task() : undefined))
            .catch((error) => {
                console.warn("[meet] failed:", entry.connection, error);
                this.fail(entry.connection);
            });
    }

    open(connection, role) {
        this.close(connection);
        const entry = {
            connection, role, peer: null, channel: null, queue: [], queue_size: 0, chain: Promise.resolve(),
        };
        this.entries.set(connection, entry);
        this.run(entry, async () => {
            const iceServers = await this.load_ice_servers();
            if (!this.is_current(entry)) return;

            const peer = new RTCPeerConnection({ iceServers });
            const channel = peer.createDataChannel("meet", { negotiated: true, id: 0 });
            channel.binaryType = "arraybuffer";
            channel.bufferedAmountLowThreshold = BUFFERED_AMOUNT_LOW;
            entry.peer = peer;
            entry.channel = channel;

            peer.onicecandidate = ({ candidate }) => {
                if (!candidate || candidate.candidate === "" || !this.is_current(entry)) return;
                this.emit("candidate", connection, candidate.sdpMLineIndex ?? 0, candidate.sdpMid ?? "", candidate.candidate);
            };
            peer.onconnectionstatechange = () => {
                if (!this.is_current(entry)) return;
                if (peer.connectionState === "failed") this.fail(connection);
                else if (peer.connectionState === "connecting") this.emit("connection_state", connection, "connecting");
            };
            channel.onopen = () => {
                if (this.is_current(entry)) this.emit("connection_state", connection, "open");
            };
            channel.onclose = () => {
                if (!this.is_current(entry)) return;
                this.close(connection);
                this.emit("connection_state", connection, "closed");
            };
            channel.onmessage = ({ data }) => {
                if (!this.is_current(entry)) return;
                if (data instanceof ArrayBuffer) this.emit("data", connection, new Uint8Array(data));
                else this.fail(connection);
            };
            channel.onbufferedamountlow = () => this.flush(entry);

            if (role !== "offerer") return;
            await peer.setLocalDescription(await peer.createOffer());
            if (this.is_current(entry)) this.emit("description", connection, "offer", peer.localDescription.sdp);
        });
    }

    set_remote_description(connection, type, sdp) {
        const entry = this.entries.get(connection);
        if (!entry) return;
        this.run(entry, async () => {
            if ((type === "offer") !== (entry.role === "answerer")) throw new RangeError(`${type} to ${entry.role}`);
            await entry.peer.setRemoteDescription({ type, sdp });
            if (type !== "offer") return;
            await entry.peer.setLocalDescription(await entry.peer.createAnswer());
            if (this.is_current(entry)) this.emit("description", connection, "answer", entry.peer.localDescription.sdp);
        });
    }

    add_candidate(connection, media_line, media_id, candidate) {
        const entry = this.entries.get(connection);
        if (!entry) return;
        this.run(entry, async () => {
            try {
                await entry.peer.addIceCandidate({ sdpMLineIndex: media_line, sdpMid: media_id, candidate });
            } catch (error) {
                console.warn("[meet] candidate:", connection, error);
            }
        });
    }

    send(connection, data) {
        const entry = this.entries.get(connection);
        if (!entry || entry.channel?.readyState !== "open") return;
        if (entry.queue_size + data.length > SEND_QUEUE_SIZE_MAX) {
            console.warn("[meet] send queue:", connection, entry.queue_size + data.length);
            this.fail(connection);
            return;
        }
        entry.queue.push(data);
        entry.queue_size += data.length;
        this.flush(entry);
    }

    flush(entry) {
        if (!this.is_current(entry)) return;
        try {
            while (entry.queue.length > 0 && entry.channel.bufferedAmount <= BUFFERED_AMOUNT_HIGH) {
                const data = entry.queue.shift();
                entry.queue_size -= data.length;
                entry.channel.send(data);
            }
        } catch (error) {
            console.warn("[meet] send:", entry.connection, error);
            this.fail(entry.connection);
        }
    }

    close(connection) {
        const entry = this.entries.get(connection);
        if (!entry) return;
        this.entries.delete(connection);
        entry.peer?.close();
    }

    fail(connection) {
        if (!this.entries.has(connection)) return;
        this.close(connection);
        this.emit("connection_state", connection, "failed");
    }
}
