# SPDX-License-Identifier: LGPL-3.0-or-later
"""Read-only capture on the Pi: PTP packets arriving on UDP 319/320 (raw socket, CLOCK_MONOTONIC_RAW at
receipt, as nqptp stamps them) and, once a second, what nqptp has written to its shared memory.
Writes JSON lines to stdout. Needs root for the raw socket; changes nothing."""
import json, os, select, socket, struct, sys, time
seconds = float(sys.argv[1])
shm_files = [os.path.join("/dev/shm", f) for f in os.listdir("/dev/shm") if f.startswith("nqptp-")]
raw = socket.socket(socket.AF_PACKET, socket.SOCK_RAW, socket.ntohs(0x0003))
raw.bind(("wlan0", 0))
mono = lambda: time.clock_gettime_ns(time.CLOCK_MONOTONIC_RAW)
end, next_shm = time.time() + seconds, 0.0
out = sys.stdout
while time.time() < end:
    ready, _, _ = select.select([raw], [], [], 0.01)
    if ready:
        frame, meta = raw.recvfrom(4096)
        at = mono()
        if meta[2] == socket.PACKET_OUTGOING or len(frame) < 42 or frame[12:14] != b"\x08\x00":
            continue
        ihl = (frame[14] & 0x0F) * 4
        if frame[23] != 17:
            continue
        src = socket.inet_ntoa(frame[26:30]); dst = socket.inet_ntoa(frame[30:34])
        udp = 14 + ihl
        sport, dport, ulen = struct.unpack("!HHH", frame[udp:udp + 6])
        if dport not in (319, 320):
            continue
        out.write(json.dumps({"kind": "packet", "mono_ns": at, "src": src, "dst": dst, "port": dport,
                              "hex": frame[udp + 8:udp + ulen].hex()}) + "\n")
    if time.time() >= next_shm:
        next_shm = time.time() + 1.0
        now = mono()
        for path in shm_files:
            data = open(path, "rb").read(88)
            version = struct.unpack_from("<H", data, 0)[0]
            # struct shm_structure { uint16 version; set main; set secondary }, sets of 5 uint64, 8-aligned
            main = struct.unpack_from("<5Q", data, 8)
            second = struct.unpack_from("<5Q", data, 48)
            out.write(json.dumps({"kind": "nqptp", "mono_ns": now, "file": os.path.basename(path), "version": version,
                                  "master_clock_id": main[0], "local_time": main[1], "offset": main[2],
                                  "clock_change_offset": main[3], "master_start": main[4], "consistent": main == second}) + "\n")
    out.flush()
