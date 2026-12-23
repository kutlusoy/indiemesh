#!/usr/bin/env python3
"""The "IM" mark of the app (IM-Clients: desktop). One drawing, written as

    Android   adaptive launcher icon and notification icon (vector files)
    Windows   platform/desktop/qt/icon/indiemesh.ico (bitmaps, the 256 size as PNG)
    Linux     platform/desktop/qt/icon/indiemesh.png

    tools/icon.py          write the files
    tools/icon.py --check  fail if the files are out of date
"""
import struct
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RES = ROOT / "platform/android/app/src/main/res"
QT = ROOT / "platform/desktop/qt/icon"
BACK = (0x44, 0x44, 0x44)
FRONT = (0xFF, 0xFF, 0xFF)

# The letters on a 108 unit grid (the Android adaptive icon), light on dark.
LETTERS = [
    [(26, 34), (37, 34), (37, 74), (26, 74)],
    [(46, 74), (46, 34), (55, 34), (64, 50), (73, 34), (82, 34), (82, 74),
     (73, 74), (73, 50), (64, 66), (55, 50), (55, 74)],
]


def path(shift=0):
    parts = []
    for letter in LETTERS:
        pts = [f"{x - shift},{y - shift}" for x, y in letter]
        parts.append("M" + " L".join(pts) + " Z")
    return " ".join(parts)


def inside(poly, x, y):
    hit = False
    for (x1, y1), (x2, y2) in zip(poly, poly[1:] + poly[:1]):
        if (y1 > y) != (y2 > y) and x < (x2 - x1) * (y - y1) / (y2 - y1) + x1:
            hit = not hit
    return hit


def raster(size):
    """RGBA rows of a rounded square with the letters, 4x4 supersampling."""
    radius = size * 0.22
    scale = 108 / size
    rows = []
    for py in range(size):
        row = bytearray()
        for px in range(size):
            cover = 0
            letters = 0
            for sy in range(4):
                for sx in range(4):
                    x, y = px + (sx + 0.5) / 4, py + (sy + 0.5) / 4
                    dx = max(radius - x, x - (size - radius), 0)
                    dy = max(radius - y, y - (size - radius), 0)
                    if dx * dx + dy * dy <= radius * radius:
                        cover += 1
                        if any(inside(p, x * scale, y * scale) for p in LETTERS):
                            letters += 1
            if cover == 0:
                row += bytes((0, 0, 0, 0))
            else:
                mix = letters / cover
                color = [round(b + (f - b) * mix) for b, f in zip(BACK, FRONT)]
                row += bytes(color + [round(255 * cover / 16)])
        rows.append(bytes(row))
    return rows


def png(size):
    raw = b"".join(b"\x00" + row for row in raster(size))

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def dib(size):
    """The old bitmap form of an icon image: the resource compilers all take it."""
    rows = raster(size)
    pixels = b"".join(
        b"".join(bytes((row[i + 2], row[i + 1], row[i], row[i + 3])) for i in range(0, len(row), 4))
        for row in reversed(rows))
    mask = bytes(((size + 31) // 32 * 4) * size)
    return struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, 0, 0, 0, 0, 0) + pixels + mask


def ico(sizes):
    images = [png(s) if s >= 256 else dib(s) for s in sizes]
    out = struct.pack("<HHH", 0, 1, len(sizes))
    offset = 6 + 16 * len(sizes)
    for size, image in zip(sizes, images):
        out += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(image), offset)
        offset += len(image)
    return out + b"".join(images)


def vector(name, size, viewport, shift, color):
    return (f'<?xml version="1.0" encoding="utf-8"?>\n'
            f'<vector xmlns:android="http://schemas.android.com/apk/res/android"\n'
            f'    android:width="{size}dp" android:height="{size}dp"\n'
            f'    android:viewportWidth="{viewport}" android:viewportHeight="{viewport}">\n'
            f'    <path android:fillColor="{color}" android:pathData="{path(shift)}" />\n'
            f'</vector>\n')


def adaptive():
    return ('<?xml version="1.0" encoding="utf-8"?>\n'
            '<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n'
            '    <background android:drawable="@drawable/ic_launcher_background" />\n'
            '    <foreground android:drawable="@drawable/ic_launcher_foreground" />\n'
            '    <monochrome android:drawable="@drawable/ic_launcher_foreground" />\n'
            '</adaptive-icon>\n')


def background():
    return ('<?xml version="1.0" encoding="utf-8"?>\n'
            '<shape xmlns:android="http://schemas.android.com/apk/res/android">\n'
            '    <solid android:color="#FF444444" />\n'
            '</shape>\n')


def files():
    return {
        RES / "drawable/ic_launcher_foreground.xml": vector("fg", 108, 108, 0, "#FFFFFFFF").encode(),
        RES / "drawable/ic_launcher_background.xml": background().encode(),
        # The notification icon: only the letters, 24 units, white.
        RES / "drawable/ic_stat.xml": vector("stat", 24, 60, 24, "#FFFFFFFF").encode(),
        RES / "mipmap-anydpi-v26/ic_launcher.xml": adaptive().encode(),
        RES / "mipmap-anydpi-v26/ic_launcher_round.xml": adaptive().encode(),
        QT / "indiemesh.ico": ico([16, 24, 32, 48, 64, 128, 256]),
        QT / "indiemesh.png": png(256),
    }


def main():
    check = "--check" in sys.argv
    stale = []
    for target, data in files().items():
        if check:
            if not target.exists() or target.read_bytes() != data:
                stale.append(str(target.relative_to(ROOT)))
        else:
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
    if stale:
        print("out of date:", ", ".join(stale))
        sys.exit(1)
    print("icons ok" if check else "wrote icons")


if __name__ == "__main__":
    main()
