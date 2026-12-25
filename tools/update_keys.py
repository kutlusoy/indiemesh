#!/usr/bin/env python3
"""Reads update-keys.txt, the release keys that every build pins (IM-Releases: update keys).

    update_keys.py check      the file is well formed (no test keys, no repeats, threshold fits)
    update_keys.py env        lines for the build: IM_UPDATE_KEYS=... and IM_UPDATE_THRESHOLD=...
                              (both empty and 2 while no key is listed, so builds take no update)
"""
import sys
from pathlib import Path

FILE = Path(__file__).resolve().parents[1] / "update-keys.txt"
# The public test keys of `sign test-key 1..3` (seeds 0x7F, 0x7C, 0x7D repeated): never a release key.
TEST = {
    "b2a942ff4c98718bed76e255987f6d59b1a72d3b2cd2510003e6170ac63a9ffb",
    "f78b1da9b3dfb3fa3a3e54c43e79389d2f04d6bccb62984f28bd6f91798a750d",
}


def parse(text):
    keys, threshold = [], 2
    for number, line in enumerate(text.splitlines(), 1):
        line = line.split("#", 1)[0].strip()
        if not line:
            continue
        name, _, value = (p.strip() for p in line.partition("="))
        if name == "threshold":
            threshold = int(value)
        elif name == "key":
            if len(value) != 64 or any(c not in "0123456789abcdef" for c in value):
                raise ValueError(f"line {number}: a key is 64 lowercase hexadecimal digits")
            if value in TEST:
                raise ValueError(f"line {number}: a test key is no release key")
            if value in keys:
                raise ValueError(f"line {number}: the key is listed twice")
            keys.append(value)
        else:
            raise ValueError(f"line {number}: unknown setting '{name}'")
    if len(keys) > 8:
        raise ValueError("at most 8 keys")
    if keys and not 1 <= threshold <= min(len(keys), 3):
        raise ValueError("threshold: 1 to the number of keys, at most 3")
    return keys, threshold


def main():
    if len(sys.argv) != 2 or sys.argv[1] not in ("check", "env"):
        sys.exit(__doc__)
    try:
        keys, threshold = parse(FILE.read_text())
    except ValueError as e:
        sys.exit(f"update-keys.txt: {e}")
    if sys.argv[1] == "env":
        print(f"IM_UPDATE_KEYS={','.join(keys)}")
        print(f"IM_UPDATE_THRESHOLD={threshold}")
    else:
        print(f"update keys ok: {len(keys)} keys, threshold {threshold}")


if __name__ == "__main__":
    main()
