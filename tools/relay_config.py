#!/usr/bin/env python3
"""Turns a text file of board settings (tools/relay.conf.example) into the 308 octet record that
the relay firmware reads from the third sector of its NVS partition
(crates/im-relay/src/config.rs). The flasher writes it after the firmware.

    relay_config.py relay.conf [-o relay-config.bin]
    relay_config.py --self-test
"""
import argparse
import hashlib
import struct
import sys
from pathlib import Path

LEN = 308
MAGIC = b"IMC1"
RELAY, LED_LOW, AUTO, HAS_SEED = 1, 2, 4, 8
DEFAULTS = {
    "mode": "standalone", "relay": "yes", "neighbours": "4", "beacon_ms": "3000",
    "verify_per_second": "5", "led_pin": "8", "led_active_low": "yes",
    "auto_update": "no", "update_keys": "", "update_threshold": "2", "seed": "",
}


def parse(text):
    values = dict(DEFAULTS)
    for number, line in enumerate(text.splitlines(), 1):
        line = line.split("#", 1)[0].strip()
        if not line:
            continue
        if "=" not in line:
            raise ValueError(f"line {number}: expected name = value")
        name, value = (part.strip() for part in line.split("=", 1))
        if name not in DEFAULTS:
            raise ValueError(f"line {number}: unknown setting '{name}'")
        values[name] = value
    return values


def boolean(name, value):
    if value.lower() in ("yes", "true", "1", "on"):
        return True
    if value.lower() in ("no", "false", "0", "off"):
        return False
    raise ValueError(f"{name}: yes or no")


def number(name, value, low, high):
    try:
        n = int(value)
    except ValueError:
        raise ValueError(f"{name}: a whole number") from None
    if not low <= n <= high:
        raise ValueError(f"{name}: {low} to {high}")
    return n


def hexed(name, value, length=32):
    try:
        raw = bytes.fromhex(value)
    except ValueError:
        raise ValueError(f"{name}: hexadecimal digits") from None
    if len(raw) != length:
        raise ValueError(f"{name}: {2 * length} hexadecimal digits")
    return raw


def record(values):
    if values["mode"] not in ("standalone", "antenna"):
        raise ValueError("mode: standalone or antenna")
    flags = 0
    flags |= RELAY if boolean("relay", values["relay"]) else 0
    flags |= LED_LOW if boolean("led_active_low", values["led_active_low"]) else 0
    flags |= AUTO if boolean("auto_update", values["auto_update"]) else 0
    neighbours = number("neighbours", values["neighbours"], 1, 8)
    verify = number("verify_per_second", values["verify_per_second"], 1, 100)
    pin = number("led_pin", values["led_pin"], 0, 255)
    beacon = number("beacon_ms", values["beacon_ms"], 500, 600000)
    keys = [hexed("update_keys", k.strip()) for k in values["update_keys"].split(",") if k.strip()]
    if len(keys) > 8:
        raise ValueError("update_keys: at most 8")
    threshold = number("update_threshold", values["update_threshold"], 1, 8)
    if keys and threshold > len(keys):
        raise ValueError("update_threshold: not more than the number of keys")
    seed = b"\0" * 32
    if values["seed"]:
        seed = hexed("seed", values["seed"])
        flags |= HAS_SEED
    out = MAGIC + struct.pack(">BBBBIBBH", flags, neighbours, verify, pin, beacon, threshold, len(keys), 0)
    out += seed + b"".join(keys) + b"\0" * 32 * (8 - len(keys))
    out += hashlib.sha256(out).digest()[:4]
    assert len(out) == LEN
    return out


def self_test():
    values = dict(DEFAULTS, relay="yes", auto_update="yes", led_active_low="no", led_pin="2",
                  neighbours="3", verify_per_second="7", beacon_ms="4000", update_threshold="2",
                  seed="5a" * 32, update_keys=",".join(["11" * 32, "22" * 32, "33" * 32]))
    out = record(values)
    # The same octets as the test in crates/im-relay/src/config.rs.
    assert out[:16] == bytes([0x49, 0x4D, 0x43, 0x31, 0x0D, 3, 7, 2, 0, 0, 0x0F, 0xA0, 2, 3, 0, 0])
    assert out[16] == 0x5A and out[48] == 0x11 and out[80] == 0x22 and out[112] == 0x33 and out[144] == 0
    assert hashlib.sha256(out[:-4]).digest()[:4] == out[-4:]
    default = record(parse(Path(__file__).with_name("relay.conf.example").read_text()))
    assert default[4] == RELAY | LED_LOW and default[5] == 4 and default[13] == 0
    for bad in ("neighbours = 0", "beacon_ms = 10", "relay = maybe", "colour = red", "seed = 12",
                "update_keys = " + "11" * 32 + "\nupdate_threshold = 2", "mode = both"):
        try:
            record(parse(bad))
        except ValueError:
            continue
        raise AssertionError(bad)
    print("relay_config ok")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("conf", nargs="?", type=Path)
    ap.add_argument("-o", "--output", type=Path, default=Path("relay-config.bin"))
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        return self_test()
    if not args.conf:
        ap.error("a settings file is needed")
    try:
        values = parse(args.conf.read_text())
        data = record(values)
    except ValueError as e:
        sys.exit(f"{args.conf}: {e}")
    args.output.write_bytes(data)
    print(f"wrote {args.output} ({values['mode']})")


if __name__ == "__main__":
    main()
