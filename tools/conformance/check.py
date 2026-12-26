#!/usr/bin/env python3
"""Independent check of the published vectors (doc/IM-Vectors.md, IM-Releases: freeze F2).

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

DOC = Path(__file__).resolve().parents[2] / "doc" / "IM-Vectors.md"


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


# --- routing (IM-Routing: routing) -------------------------------------------------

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


# --- application layer (IM-Applications: interface, IM-Applications: gateway) --------------------------------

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


def check_chat(rows):
    import hmac

    def pub(seed):
        return raw_public(Ed25519PrivateKey.from_private_bytes(seed))

    a = bytes.fromhex("002408011220") + pub(bytes([1]) * 32)
    b = bytes.fromhex("002408011220") + pub(bytes([2]) * 32)
    for name, text in (("Service identifier of `indiemesh/chat/1`", "indiemesh/chat/1"),
                       ("Service identifier of `indiemesh/room/1`", "indiemesh/room/1")):
        check(service_id(text).hex() == find(rows, name)[0], "service " + text)
    rid, key = bytes([3]) * 16, bytes([4]) * 32
    when = (1800000000000).to_bytes(8, "big")
    check((bytes([1, 1]) + bytes([7]) * 8 + when + struct.pack(">H", 5) + b"hello").hex()
          == find(rows, "Chat text")[0], "chat text")
    check((bytes([1, 2]) + bytes([7]) * 8).hex() == find(rows, "Chat ack")[0], "chat ack")
    check((bytes([1, 3]) + bytes([7]) * 8 + when).hex() == find(rows, "Chat ping")[0], "chat ping")
    check(service_id("indiemesh/file/1").hex() == find(rows, "Service identifier of `indiemesh/file/1`")[0], "file service")
    offer = bytes([1, 1]) + bytes([5]) * 8 + struct.pack(">I", 1000) + bytes([6]) * 32 + bytes([5]) + b"a.jpg"
    check(offer.hex() == find(rows, "File OFFER")[0], "file offer")
    check((bytes([1, 2]) + bytes([5]) * 8 + struct.pack(">I", 300)).hex() == find(rows, "File ACCEPT")[0], "file accept")
    check((bytes([1, 4]) + bytes([5]) * 8 + struct.pack(">I", 0)).hex() == find(rows, "File DONE")[0], "file done")
    proof = hmac.new(key, b"IndieMesh/IM-0052/v1/room-file:" + rid + a + bytes([5]) * 8 + bytes([6]) * 32, "sha256").digest()[:16]
    room_offer = bytes([1, 5]) + offer[2:] + rid + proof
    check(room_offer.hex() == find(rows, "Room file OFFER")[0], "room file offer")
    data = bytes([1]) + rid + key + struct.pack(">I", 60) + bytes([4]) + b"Hike"
    check(base64.b32encode(data).decode().lower().rstrip("=") == find(rows, "Room invite")[0], "room invite")

    def tag(label, *parts):
        return hmac.new(key, label + b"".join(parts), "sha256").digest()[:16]

    prefix = b"IndieMesh/IM-0052/v1/"
    check(tag(prefix + b"room-presence:", rid, a).hex() == find(rows, "Room presence tag")[0], "presence tag")
    check((bytes([1, 1]) + rid + tag(prefix + b"room-join:", rid, a, b)).hex() == find(rows, "Room JOIN")[0], "room join")
    check((bytes([1, 3]) + rid + tag(prefix + b"room-joined:", rid, a, b)).hex() == find(rows, "Room JOINED")[0], "room joined")
    check((bytes([1, 2]) + rid + bytes([9]) * 8 + when + struct.pack(">H", 2) + b"hi").hex()
          == find(rows, "Room MSG")[0], "room message")


# --- address (IM-Identity: address) ----------------------------------------------------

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


# --- reliable transport (IM-Links: reliable stream) ----------------------------------------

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


# --- open handshake (IM-Links: open handshake) -------------------------------------------
# A from-scratch Noise_XX_25519_ChaChaPoly_SHA256 (Noise revision 34), so the
# vectors are checked without the snow library used by the Rust crates.

from cryptography.hazmat.primitives import hmac, hashes
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305


def hmac_sha256(key, data):
    h = hmac.HMAC(key, hashes.SHA256())
    h.update(data)
    return h.finalize()


def hkdf2(ck, ikm):
    temp = hmac_sha256(ck, ikm)
    o1 = hmac_sha256(temp, b"\x01")
    o2 = hmac_sha256(temp, o1 + b"\x02")
    return o1, o2


def raw_public(priv):
    return priv.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)


def dh(priv, pub):
    return priv.exchange(X25519PublicKey.from_public_bytes(pub))


def hkdf3(ck, ikm):
    temp = hmac_sha256(ck, ikm)
    o1 = hmac_sha256(temp, b"\x01")
    o2 = hmac_sha256(temp, o1 + b"\x02")
    o3 = hmac_sha256(temp, o2 + b"\x03")
    return o1, o2, o3


class Symmetric:
    NAME = b"Noise_XX_25519_ChaChaPoly_SHA256"

    def __init__(self, prologue, name=None):
        self.NAME = name or self.NAME
        self.h = sha(self.NAME) if len(self.NAME) > 32 else self.NAME.ljust(32, b"\0")
        self.ck = self.h
        self.k = None
        self.n = 0
        self.mix_hash(prologue)

    def mix_hash(self, data):
        self.h = sha(self.h, data)

    def mix_key_and_hash(self, ikm):
        self.ck, temp_h, temp_k = hkdf3(self.ck, ikm)
        self.mix_hash(temp_h)
        self.k = temp_k
        self.n = 0

    def mix_key(self, ikm):
        self.ck, self.k = hkdf2(self.ck, ikm)
        self.n = 0

    def nonce(self):
        return b"\0\0\0\0" + struct.pack("<Q", self.n)

    def encrypt_and_hash(self, plain):
        if self.k is None:
            out = plain
        else:
            out = ChaCha20Poly1305(self.k).encrypt(self.nonce(), plain, self.h)
            self.n += 1
        self.mix_hash(out)
        return out

    def split(self):
        return hkdf2(self.ck, b"")


class Cipher:
    def __init__(self, key):
        self.key, self.n = key, 0

    def seal(self, plain):
        out = ChaCha20Poly1305(self.key).encrypt(b"\0\0\0\0" + struct.pack("<Q", self.n), plain, b"")
        self.n += 1
        return out


def entropy_block(n):
    return sha(b"im-session test entropy", struct.pack(">Q", n))


def proof_record(cipher, seed, ident, role, h, label=b"IndieMesh/IM-0036/v1/channel-binding:"):
    sig = Ed25519PrivateKey.from_private_bytes(seed).sign(label + bytes([role]) + h)
    return cipher.seal(ident + sig)


def check_handshake(rows):
    seed_a, seed_b = bytes([1]) * 32, bytes([2]) * 32
    ident = {}
    for name, seed in (("a", seed_a), ("b", seed_b)):
        pub = raw_public(Ed25519PrivateKey.from_private_bytes(seed))
        ident[name] = bytes.fromhex("002408011220") + pub
    check(ident["a"].hex() == find(rows, "Identity of A")[0], "identity of A from the seed")
    # Entropy blocks, in the order the Noise implementation asks for them:
    # initiator static (0), initiator ephemeral (1), responder static (2),
    # responder ephemeral (3).
    keys = [X25519PrivateKey.from_private_bytes(entropy_block(i)) for i in range(4)]
    s_i, e_i, s_r, e_r = keys
    # Both sides hold the same chaining key, key and hash after every message,
    # so one symmetric state follows the transcript.
    sym = Symmetric(b"IndieMesh/IM-0036/v1")
    e_i_pub, e_r_pub, s_i_pub, s_r_pub = (raw_public(k) for k in (e_i, e_r, s_i, s_r))
    # message 1: e
    sym.mix_hash(e_i_pub)
    m1 = e_i_pub + sym.encrypt_and_hash(b"")
    # message 2: e, ee, s, es
    sym.mix_hash(e_r_pub)
    sym.mix_key(dh(e_r, e_i_pub))
    enc_s_r = sym.encrypt_and_hash(s_r_pub)
    sym.mix_key(dh(s_r, e_i_pub))
    m2 = e_r_pub + enc_s_r + sym.encrypt_and_hash(b"")
    # message 3: s, se
    enc_s_i = sym.encrypt_and_hash(s_i_pub)
    sym.mix_key(dh(s_i, e_r_pub))
    m3 = enc_s_i + sym.encrypt_and_hash(b"")
    check(m1.hex() == rows["first"], "handshake message 1")
    check(m2.hex() == rows["second"], "handshake message 2")
    check(m3.hex() == rows["third"], "handshake message 3")
    h = sym.h
    c1, c2 = sym.split()
    check(proof_record(Cipher(c1), seed_a, ident["a"], 1, h).hex() == rows["initiator_proof"],
          "initiator proof record")
    check(proof_record(Cipher(c2), seed_b, ident["b"], 2, h).hex() == rows["responder_proof"],
          "responder proof record")
    sender = Cipher(c1)
    sender.n = 1
    check(sender.seal(b"vector").hex() == rows["record"], "first application record")


def xx_psk(rows, prefix, prologue, label, first_of):
    """Noise_XXpsk2 with the hint payload (IM-Links: shared secret), stream or datagram."""
    psk = bytes([7]) * 32
    seed_a, seed_b = bytes([1]) * 32, bytes([2]) * 32
    ident = {}
    for name, seed in (("a", seed_a), ("b", seed_b)):
        ident[name] = bytes.fromhex("002408011220") + raw_public(Ed25519PrivateKey.from_private_bytes(seed))
    key = lambda i: X25519PrivateKey.from_private_bytes(entropy_block(i))
    s_i, e_i, s_r, e_r = key(0), key(2), key(4), key(5)
    nonce = entropy_block(1)[:4]
    hint = nonce + sha(b"IndieMesh/IM-0053/v1/psk-hint:", psk, nonce)[:4]
    sym = Symmetric(prologue, b"Noise_XXpsk2_25519_ChaChaPoly_SHA256")
    e_i_pub, e_r_pub, s_i_pub, s_r_pub = (raw_public(k) for k in (e_i, e_r, s_i, s_r))
    sym.mix_hash(e_i_pub)
    sym.mix_key(e_i_pub)
    m1 = e_i_pub + sym.encrypt_and_hash(hint)
    sym.mix_hash(e_r_pub)
    sym.mix_key(e_r_pub)
    sym.mix_key(dh(e_r, e_i_pub))
    enc_s_r = sym.encrypt_and_hash(s_r_pub)
    sym.mix_key(dh(s_r, e_i_pub))
    sym.mix_key_and_hash(psk)
    m2 = e_r_pub + enc_s_r + sym.encrypt_and_hash(b"")
    enc_s_i = sym.encrypt_and_hash(s_i_pub)
    sym.mix_key(dh(s_i, e_r_pub))
    m3 = enc_s_i + sym.encrypt_and_hash(b"")
    check(m1.hex() == first_of(rows[prefix + "first" + ("_with_cookie" if prefix == "datagram_psk_" else "")]),
          prefix + "message 1")
    check(m2.hex() == rows[prefix + "second"], prefix + "message 2")
    check(m3.hex() == rows[prefix + "third"], prefix + "message 3")
    h = sym.h
    c1, c2 = sym.split()
    check(proof_record(Cipher(c1), seed_a, ident["a"], 1, h, label).hex() == rows[prefix + "initiator_proof"],
          prefix + "initiator proof record")
    check(proof_record(Cipher(c2), seed_b, ident["b"], 2, h, label).hex() == rows[prefix + "responder_proof"],
          prefix + "responder proof record")
    check(sha(b"IndieMesh/IM-0053/v1/psk-next:", psk, h).hex() == rows[prefix + "next"], prefix + "next secret")
    return c1


def check_psk_handshake(rows):
    c1 = xx_psk(rows, "psk_", b"IndieMesh/IM-0036/v1", b"IndieMesh/IM-0036/v1/channel-binding:", lambda x: x)
    sender = Cipher(c1)
    sender.n = 1
    check(sender.seal(b"vector").hex() == rows["psk_record"], "psk first application record")
    # The Retry is the one of the plain datagram vectors; the first message follows its 20 octet prefix.
    xx_psk(rows, "datagram_psk_", b"IndieMesh/IM-0036/v1/datagram",
           b"IndieMesh/IM-0036/v1/datagram/channel-binding:",
           lambda x: x[40:])
    for mode in ("fragmented", "reliable"):
        xx_psk(rows, mode + "_psk_", b"IndieMesh/IM-0036/v1/" + mode.encode(),
               b"IndieMesh/IM-0036/v1/" + mode.encode() + b"/channel-binding:", lambda x: x)
    check(rows["datagram_psk_first_with_cookie"][:40] == rows["datagram_first_with_cookie"][:40], "cookie prefix")
    check_compact_psk(rows)


def clamp(k):
    k = bytearray(k)
    k[0] &= 248
    k[31] &= 127
    k[31] |= 64
    return bytes(k)


def check_compact_psk(rows):
    """Noise_IKpsk2 with X25519 forms of the identity keys (IM-Radio: compact profile)."""
    psk = bytes([7]) * 32
    s_i = X25519PrivateKey.from_private_bytes(clamp(hashlib.sha512(bytes([1]) * 32).digest()[:32]))
    s_r = X25519PrivateKey.from_private_bytes(clamp(hashlib.sha512(bytes([2]) * 32).digest()[:32]))
    e_i = X25519PrivateKey.from_private_bytes(entropy_block(0))
    e_r = X25519PrivateKey.from_private_bytes(entropy_block(1))
    s_i_pub, s_r_pub, e_i_pub, e_r_pub = (raw_public(k) for k in (s_i, s_r, e_i, e_r))
    sym = Symmetric(b"IndieMesh/IM-0036/v1/compact", b"Noise_IKpsk2_25519_ChaChaPoly_SHA256")
    sym.mix_hash(s_r_pub)
    sym.mix_hash(e_i_pub)
    sym.mix_key(e_i_pub)
    sym.mix_key(dh(e_i, s_r_pub))
    enc_s = sym.encrypt_and_hash(s_i_pub)
    sym.mix_key(dh(s_i, s_r_pub))
    m1 = e_i_pub + enc_s + sym.encrypt_and_hash(b"")
    sym.mix_hash(e_r_pub)
    sym.mix_key(e_r_pub)
    sym.mix_key(dh(e_r, e_i_pub))
    sym.mix_key(dh(e_r, s_i_pub))
    sym.mix_key_and_hash(psk)
    m2 = e_r_pub + sym.encrypt_and_hash(b"")
    check((b"\x01" + m1).hex() == rows["compact_psk_first"], "compact psk message 1")
    check(m2.hex() == rows["compact_psk_second"], "compact psk message 2")
    check(sha(b"IndieMesh/IM-0053/v1/psk-next:", psk, sym.h).hex() == rows["compact_psk_next"], "compact psk next")


def check_update(rows):
    secret = bytes(range(32))
    img = b"IndieMesh test image (not firmware)\n"
    version, target, board = 2000, 4, 0
    chunk_hash = hashlib.sha256(img).digest()
    list_ = chunk_hash
    header = (
        b"IMUP" + bytes([2]) + struct.pack(">I", version) + bytes([target])
        + struct.pack(">H", board) + struct.pack(">I", len(img)) + bytes([12])
        + hashlib.sha256(list_).digest() + hashlib.sha256(img).digest()
    )
    tag = hmac.HMAC(secret, hashes.SHA256())
    tag.update(b"IndieMesh/IM-0060/v2/update:" + header)
    manifest = header + tag.finalize()
    check(len(manifest) == 113, "update manifest length")
    check(manifest.hex() == rows["update_manifest"], "update manifest")
    check(hashlib.sha256(manifest).hexdigest().startswith("398c637f"), "update manifest id")
    check(list_.hex() == rows["update_list"], "update hash list")
    announcement = struct.pack(">IBH", version, target, board) + hashlib.sha256(img).digest()
    check(announcement.hex() == rows["update_announcement"], "update announcement")
    topic = hashlib.sha256(b"IndieMesh/IM-0051/v1/topic-id:indiemesh/update/4").digest()[:16]
    check(topic.hex() == rows["update_topic_esp32c6"], "update topic")
    check(bytes([4]) + struct.pack(">I", version) + bytes([target]) == bytes.fromhex(rows["update_hello"]), "update hello")

    def get(tag_byte, kind, image, index, part=0):
        return bytes([tag_byte, kind]) + image + struct.pack(">HH", index, part)

    want = bytes([target]) + bytes(31)
    image_id = hashlib.sha256(img).digest()
    check(get(1, 1, want, 0).hex() == rows["update_get_manifest"], "update get manifest")
    check(get(1, 2, image_id, 0).hex() == rows["update_get_list"], "update get list")
    check(get(1, 3, image_id, 0).hex() == rows["update_get_chunk"], "update get chunk")

    def data(kind, image, total, body):
        return bytes([2, kind]) + image + struct.pack(">HHI", 0, 0, total) + bytes([len(body)]) + body

    check(data(1, want, 113, manifest).hex() == rows["update_reply_manifest"], "update reply manifest")
    check(data(3, image_id, len(img), img).hex() == rows["update_reply_chunk"], "update reply chunk")
    check(get(3, 3, image_id, 1).hex() == rows["update_missing"], "update missing")


def main():
    rows = load()
    check_routing(rows)
    check_application(rows)
    check_chat(rows)
    check_address(rows)
    check_transport(rows)
    check_handshake(rows)
    check_psk_handshake(rows)
    check_update(rows)
    if failures:
        print(f"{len(failures)} check(s) failed")
        return 1
    print("conformance ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
