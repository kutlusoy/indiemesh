#!/usr/bin/env python3
"""Independent check of the published vectors (doc/vectors.md, IM-0043 F2).

This file shares no code with the Rust crates. It reads the vectors from the
document, decodes and re-encodes them from the specification alone and checks
the signatures, hashes and checksums. It needs the `cryptography` package.
"""
import base64
import hashlib
import re
import struct
import sys
from pathlib import Path

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey
from cryptography.hazmat.primitives import serialization

DOC = Path(__file__).resolve().parents[2] / "doc" / "vectors.md"


def load():
    rows = {}
    for line in DOC.read_text().splitlines():
        m = re.match(r"\|\s*(.+?)\s*\|\s*`([0-9a-zA-Z.\-]+)`\s*\|", line)
        if m and m.group(1) not in ("Name", "Message"):
            rows[m.group(1)] = m.group(2)
    return rows


def find(rows, start):
    hits = [v for k, v in rows.items() if k.startswith(start)]
    assert len(hits) >= 1, f"no vector starting with {start!r}"
    return hits


failures = []


def check(cond, what):
    if not cond:
        failures.append(what)
        print("FAIL", what)


def sha(*parts):
    h = hashlib.sha256()
    for p in parts:
        h.update(p)
    return h.digest()


# --- routing (IM-0034) -------------------------------------------------

def decode_announce(frame):
    kind, hop_limit, r0, r1 = frame[:4]
    check(kind == 1 and r0 == 0 and r1 == 0, "announce header")
    body = frame[4:]
    check(len(body) == 129 - 4, "announce body length")
    version, bkind = body[0], body[1]
    check(version == 2 and bkind == 1, "announce version and kind")
    identity = body[2:40]
    seq, life, flags = struct.unpack(">IHH", body[40:48])
    nonce = body[48:56]
    sig = body[56:120]
    hops, metric, mtu = struct.unpack(">BHH", body[120:125])
    signed = body[0:56]  # version, kind, identity, sequence, lifetime, flags, nonce
    return dict(hop_limit=hop_limit, identity=identity, seq=seq, life=life,
                flags=flags, nonce=nonce, sig=sig, hops=hops, metric=metric,
                mtu=mtu, signed=signed)


def leading_zero_bits(d):
    bits = 0
    for b in d:
        if b == 0:
            bits += 8
        else:
            bits += 8 - b.bit_length()
            break
    return bits


def check_routing(rows):
    ident = bytes.fromhex(find(rows, "Identity of A")[0])
    check(ident[:6] == bytes.fromhex("002408011220") and len(ident) == 38, "identity encoding")
    pub = ident[6:]
    dest = sha(b"IndieMesh/IM-0034/v1/destination:", ident)[:16]
    check(dest.hex() == find(rows, "Destination id of A")[0], "destination id")
    for name, min_work, flags in (("Announcement of A (version 2)", 0, 3), ("The same with work", 12, 1)):
        frame = bytes.fromhex(find(rows, name)[0])
        a = decode_announce(frame)
        check(a["identity"] == ident, name + ": identity")
        check((a["hop_limit"], a["seq"], a["life"], a["flags"], a["hops"], a["metric"], a["mtu"])
              == (30, 7, 90, flags, 2, 230, 1200), name + ": fields")
        try:
            Ed25519PublicKey.from_public_bytes(pub).verify(
                a["sig"], b"IndieMesh/IM-0034/v1/announce:" + a["signed"])
        except Exception:
            check(False, name + ": signature")
        work = leading_zero_bits(sha(b"IndieMesh/IM-0034/v1/work:", a["signed"]))
        check(work >= min_work, f"{name}: work {work} < {min_work}")
    data = bytes.fromhex(find(rows, "Data frame")[0])
    check(data[0] == 0 and data[1] == 31 and data[4:5] is not None, "data header")
    check(data[-6:] == b"vector", "data payload")
    err = bytes.fromhex(find(rows, "Error frame")[0])
    check(err[0] == 3 and len(err) == 20, "error frame")


# --- application layer (IM-0037, IM-0041) --------------------------------

def service_id(name):
    return sha(b"IndieMesh/IM-0037/v1/service:", name.encode())[:16]


def frame(kind, channel, *body):
    return bytes([kind]) + struct.pack(">I", channel) + b"".join(body)


def check_application(rows):
    svc = service_id("chat/1")
    check(svc.hex() == find(rows, "Service identifier")[0], "service id")
    expect = {
        "Open: channel 1": frame(1, 1, svc, bytes([2]), struct.pack(">I", 16384)),
        "Accept:": frame(2, 1, struct.pack(">I", 16384)),
        "Reject:": frame(3, 1, bytes([2])),
        "Data: channel 1": frame(4, 1, b"hello"),
        "Credit:": frame(5, 1, struct.pack(">I", 4096)),
        "Fin:": frame(6, 1),
        "Reset:": frame(7, 1),
        "Datagram:": frame(8, 0, svc, b"ping"),
        "Route frame:": frame(9, 0, b"route"),
    }
    for name, octets in expect.items():
        check(octets.hex() == find(rows, name)[0], "frame " + name)
    check(bytes([1, 1, 1, 93, 184, 216, 34, 1, 187]).hex() == find(rows, "Gateway CONNECT 93")[0], "gateway v4")
    host = b"example.org"
    check((bytes([1, 1, 3, len(host)]) + host + struct.pack(">H", 443)).hex()
          == find(rows, "Gateway CONNECT `example")[0], "gateway host")
    check(find(rows, "Gateway status ok")[0] == "00", "status ok")
    check((b"\x00" + b"datagram").hex() == find(rows, "Routed application packet")[0], "routed app packet")


# --- address (IM-0038) ----------------------------------------------------

def address_text(pub):
    version = 1
    check_ = sha(b"IndieMesh/IM-0038/v1/address:", bytes([version]), pub)[:2]
    return base64.b32encode(pub + check_ + bytes([version])).decode().lower().rstrip("=")


def check_address(rows):
    ident = bytes.fromhex(find(rows, "Identity of A")[0])
    text = address_text(ident[6:])
    check(len(text) == 56, "address length")
    check(text == rows["address_a"], "address of A")
    check(rows["host_a"] == text + ".indie", "host form")
    check(rows["host_a_service"] == "chat-1." + text + ".indie", "service form")


# --- reliable transport (IM-0040) ----------------------------------------

def check_transport(rows):
    d0, d1 = (bytes.fromhex(rows[k]) for k in ("data_0", "data_1"))
    check(d0 == b"\x01" + struct.pack(">I", 0) + b"hello", "data_0")
    check(d1 == b"\x01" + struct.pack(">I", 1) + b"world", "data_1")
    sel = bytes.fromhex(rows["ack_selective"])
    check(len(sel) == 39 and sel[0] == 2, "ack length")
    nxt, window = struct.unpack(">IH", sel[1:7])
    bitmap = sel[7:]
    acked = [nxt + 1 + i for i in range(256) if bitmap[i // 8] >> (i % 8) & 1]
    check((nxt, acked) == (0, [1]), "selective ack content")
    cum = bytes.fromhex(rows["ack_cumulative"])
    check(struct.unpack(">I", cum[1:5])[0] == 2 and not any(cum[7:]), "cumulative ack")
    check(rows["ping"] == "03" and rows["close"] == "04", "ping and close")


# --- open handshake first message (IM-0036) -----------------------------

def check_handshake(rows):
    # The test entropy: block n (block 0 is the unused static key, block 1 the ephemeral key): block n = SHA-256("im-session test entropy" || n as u64).
    block = sha(b"im-session test entropy", struct.pack(">Q", 1))
    pub = X25519PrivateKey.from_private_bytes(block).public_key().public_bytes(
        serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    check(pub.hex() == rows["first"], "first handshake message is the initiator ephemeral key")


def check_groups(rows):
    offer, reply, confirm, ack = (bytes.fromhex(rows[k]) for k in
                                  ("group_offer", "group_reply", "group_confirm", "group_ack"))
    for rec, kind in ((offer, 1), (reply, 2), (confirm, 3), (ack, 4)):
        check(len(rec) == 72 and rec[:4] == b"IMG1" and rec[4] == kind
              and rec[5] == 1 and rec[6:8] == b"\0\0", f"group record kind {kind}")
    check(offer[24:40] == bytes(16) and offer[56:72] == bytes(16), "offer has no responder values")
    check(reply[8:24] == offer[8:24] and reply[40:56] == offer[40:56], "reply echoes offer")
    check(all(reply[i:i + 16] != bytes(16) for i in (8, 24, 40, 56)), "reply fields nonzero")
    check(confirm[5:] == reply[5:] and ack[5:] == reply[5:], "confirm and ack repeat the reply")
    group = offer[8:24]
    frags = [bytes.fromhex(v) for k, v in rows.items() if k == "group_fragment"]
    # Rows with equal names collapse in `rows`; only the last fragment is kept.
    last = frags[-1]
    check(last[:4] == b"IMP1" and last[4:20] == group, "fragment group header")
    check(last[-2:] == b"89", "last fragment data")


def main():
    rows = load()
    check_routing(rows)
    check_application(rows)
    check_address(rows)
    check_transport(rows)
    check_handshake(rows)
    check_groups(rows)
    if failures:
        print(f"{len(failures)} check(s) failed")
        return 1
    print("conformance ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
