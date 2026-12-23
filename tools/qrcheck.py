#!/usr/bin/env python3
"""Decodes the sample codes of `im-simple` with a real scanner library.
Needs `pip install zxing-cpp pillow`. Usage: tools/qrcheck.py"""
import os, subprocess, sys, tempfile
import zxingcpp
from PIL import Image

out = tempfile.mkdtemp()
env = dict(os.environ, QR_OUT=out)
subprocess.run(["cargo", "test", "-p", "im-simple", "--lib", "write_samples", "--", "--ignored"],
               check=True, env=env, capture_output=True)
bad = 0
for name in sorted(os.listdir(out)):
    text, *rows = open(os.path.join(out, name)).read().split("\n")
    rows = [r for r in rows if r]
    n, scale, quiet = len(rows), 8, 4
    img = Image.new("L", ((n + 2 * quiet) * scale,) * 2, 255)
    for y, row in enumerate(rows):
        for x, c in enumerate(row):
            if c == "1":
                for dy in range(scale):
                    for dx in range(scale):
                        img.putpixel(((x + quiet) * scale + dx, (y + quiet) * scale + dy), 0)
    found = zxingcpp.read_barcodes(img)
    ok = len(found) == 1 and found[0].text == text
    print(name, "ok" if ok else f"FAIL {[f.text for f in found]}")
    bad += not ok
sys.exit(1 if bad else 0)
