"""Validate packaged IndieMesh native libraries and ordinary-build asset policy."""

import struct
import sys
import zipfile

PAGE = 16384
LIBRARIES = {
    "lib/arm64-v8a/libindiemesh.so": 183,
    "lib/x86_64/libindiemesh.so": 62,
}


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def verify_elf(data, machine):
    require(len(data) >= 64 and data[:6] == b"\x7fELF\x02\x01", "expected little-endian ELF64")
    require(struct.unpack_from("<H", data, 18)[0] == machine, "wrong ELF machine")
    require(struct.unpack_from("<H", data, 16)[0] == 3, "expected shared object")
    offset = struct.unpack_from("<Q", data, 32)[0]
    size, count = struct.unpack_from("<HH", data, 54)
    require(size == 56 and count > 0 and offset + size * count <= len(data), "invalid program header table")
    loads = 0
    for i in range(count):
        kind, _, pos, address, _, filesz, memsz, align = struct.unpack_from(
            "<IIQQQQQQ", data, offset + i * size
        )
        if kind != 1:
            continue
        loads += 1
        require(align >= PAGE and align & (align - 1) == 0, "invalid LOAD alignment")
        require(pos % align == address % align, "LOAD file/virtual alignment mismatch")
        require(filesz <= memsz and pos + filesz <= len(data), "invalid LOAD size")
    require(loads > 0, "ELF has no LOAD segments")


def verify_apk(path):
    with zipfile.ZipFile(path) as apk:
        names = apk.namelist()
        require(len(names) == len(set(names)), "duplicate ZIP members")
        require("assets/adi-registration.properties" not in names, "registration challenge in ordinary APK")
        actual = {name for name in names if name.startswith("lib/") and name.endswith(".so")}
        require(actual == set(LIBRARIES), "unexpected or missing native libraries")
        for name, machine in LIBRARIES.items():
            entry = apk.getinfo(name)
            require(entry.compress_type == zipfile.ZIP_STORED, "native library is compressed")
            verify_elf(apk.read(entry), machine)
            print(f"{path}: {name} has aligned ELF LOAD segments")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: verify_apk.py APK [APK ...]")
    for filename in sys.argv[1:]:
        verify_apk(filename)
