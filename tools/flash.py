#!/usr/bin/env python3
"""Flashes an IndieMesh radio dongle over USB.

Plug the board in and run this file. It finds the board, asks it which chip
it is and writes the matching image from the folder of this file (or from
--dir). It needs `espflash` on the PATH (or beside this file).
"""
import argparse
import re
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def espflash():
    for candidate in (HERE / "espflash", HERE / "espflash.exe"):
        if candidate.exists():
            return str(candidate)
    found = shutil.which("espflash")
    if found:
        return found
    sys.exit("espflash is missing. Install it with `cargo install espflash --locked` "
             "or download it from https://github.com/esp-rs/espflash/releases and put it beside this file.")


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dir", type=Path, default=HERE, help="folder with the dongle-<chip>.bin images")
    ap.add_argument("--port", help="serial port; by default the board is found by itself")
    args = ap.parse_args()
    tool = espflash()
    port = ["--port", args.port] if args.port else []

    print("Looking for a board on the USB ports ...")
    info = subprocess.run([tool, "board-info", *port], capture_output=True, text=True)
    text = info.stdout + info.stderr
    match = re.search(r"Chip type:\s*(esp32[a-z0-9]*)", text, re.I)
    if info.returncode != 0 or not match:
        sys.exit("No board found. Plug it in with a data cable (hold BOOT while plugging in if it is not seen)."
                 "\n" + text.strip())
    chip = match.group(1).lower()
    port_found = re.search(r"Serial port:\s*(\S+)", text)
    port_name = args.port or (port_found.group(1) if port_found else "")
    print(f"Found: {chip} on {port_name or 'a serial port'}")
    print("\nThis ERASES everything on this board and installs the IndieMesh radio dongle.")
    print("Only go on if this is the board you want to use as a dongle.")
    if input("Type YES to continue, anything else stops: ").strip().upper() != "YES":
        sys.exit("Stopped. Nothing was changed.")

    image = args.dir / f"dongle-{chip}.bin"
    if not image.exists():
        have = ", ".join(sorted(p.name[7:-4] for p in args.dir.glob("dongle-*.bin"))) or "none"
        sys.exit(f"There is no firmware for {chip} yet. Available: {have}.")
    print("Writing", image.name, "...")
    port = ["--port", port_name] if port_name else port
    if subprocess.run([tool, "write-bin", *port, "0x0", str(image)]).returncode != 0:
        sys.exit("Writing failed. Unplug the board, plug it in again and retry.")
    print("Done. The board restarts as an IndieMesh radio dongle.")


if __name__ == "__main__":
    main()
