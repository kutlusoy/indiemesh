#!/usr/bin/env python3
"""Versions of IndieMesh (IM-Releases: versions).

VERSION is the version of the libraries and the desktop programs: every
crate carries it. platform/android/VERSION is the version of the Android app.
The two move independently.

    tools/version.py check        verify that everything agrees
    tools/version.py show
    tools/version.py set core 0.2.0
    tools/version.py set android 0.1.1
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CORE = ROOT / "VERSION"
ANDROID = ROOT / "platform" / "android" / "VERSION"
SEMVER = re.compile(r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$")


def read(path):
    text = path.read_text().strip()
    if not SEMVER.match(text):
        sys.exit(f"{path.relative_to(ROOT)}: '{text}' is not MAJOR.MINOR.PATCH")
    return text


def code(version):
    major, minor, patch = (int(p) for p in version.split("."))
    if minor > 999 or patch > 999 or major > 2000:
        sys.exit("version part out of range for an Android version code")
    return major * 1_000_000 + minor * 1_000 + patch


def crates():
    return sorted((ROOT / "crates").glob("*/Cargo.toml"))


def crate_version(path):
    m = re.search(r'^version\s*=\s*"([^"]+)"', path.read_text(), re.M)
    return m.group(1) if m else None


def check():
    core, android = read(CORE), read(ANDROID)
    bad = [f"{p.relative_to(ROOT)} has {crate_version(p)}, expected {core}"
           for p in crates() if crate_version(p) != core]
    lock = (ROOT / "Cargo.lock").read_text()
    for p in crates():
        name = re.search(r'^name\s*=\s*"([^"]+)"', p.read_text(), re.M).group(1)
        m = re.search(rf'name = "{re.escape(name)}"\nversion = "([^"]+)"', lock)
        if not m or m.group(1) != core:
            bad.append(f"Cargo.lock has {m.group(1) if m else 'nothing'} for {name}, expected {core}")
    gradle = (ROOT / "platform/android/app/build.gradle").read_text()
    if 'rootProject.file("VERSION")' not in gradle:
        bad.append("platform/android/app/build.gradle does not read platform/android/VERSION")
    for line in bad:
        print("FAIL", line)
    if bad:
        return 1
    print(f"versions ok: core {core}, android {android} (code {code(android)})")
    return 0


def set_core(version):
    CORE.write_text(version + "\n")
    for p in crates():
        text = p.read_text()
        text = re.sub(r'^(version\s*=\s*)"[^"]+"', rf'\g<1>"{version}"', text, count=1, flags=re.M)
        p.write_text(text)
    lock_path = ROOT / "Cargo.lock"
    lock = lock_path.read_text()
    for p in crates():
        name = re.search(r'^name\s*=\s*"([^"]+)"', p.read_text(), re.M).group(1)
        lock = re.sub(rf'(name = "{re.escape(name)}"\nversion = )"[^"]+"', rf'\g<1>"{version}"', lock)
    lock_path.write_text(lock)


def main(argv):
    if argv[1:2] == ["check"]:
        return check()
    if argv[1:2] == ["show"]:
        print("core", read(CORE))
        print("android", read(ANDROID), code(read(ANDROID)))
        return 0
    if len(argv) == 4 and argv[1] == "set" and SEMVER.match(argv[3]):
        if argv[2] == "core":
            set_core(argv[3])
        elif argv[2] == "android":
            ANDROID.write_text(argv[3] + "\n")
        else:
            sys.exit(__doc__)
        return check()
    sys.exit(__doc__)


if __name__ == "__main__":
    sys.exit(main(sys.argv))
