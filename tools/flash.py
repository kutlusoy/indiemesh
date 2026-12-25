#!/usr/bin/env python3
"""Flashes an IndieMesh board over USB, as a standalone node or as an antenna.

Plug the board in and run this file. It finds the board, asks it which chip
it is and writes the matching image from the folder of this file (or from
--dir). It needs `espflash` on the PATH (or beside this file).

  standalone  the board is a node on its own (relay-<chip>.bin): it relays for others and
              needs no PC or phone. --config relay.conf writes the settings of that file
              too (a template is relay.conf.example). See README.txt.
  antenna     the board is a radio for another system (dongle-<chip>.bin): a PC or phone
              talks to it over USB.

Without --mode the mode is asked, or taken from the line `mode = ...` of --config.
"""
import argparse
import re
import tempfile
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

# The settings record sits in the third sector of the NVS partition of the default layout.
CONFIG_OFFSET = "0xB000"
SECTOR = 4096


def espflash():
    for candidate in (HERE / "espflash" / "linux-x86_64" / "espflash", HERE / "espflash" / "windows-x86_64" / "espflash.exe",
                      HERE / "espflash", HERE / "espflash.exe"):
        if candidate.exists():
            return str(candidate)
    found = shutil.which("espflash")
    if found:
        return found
    sys.exit("espflash is missing. Install it with `cargo install espflash --locked` "
             "or download it from https://github.com/esp-rs/espflash/releases and put it beside this file.")


def choose_mode(args, values):
    mode = args.mode or values.get("mode")
    while mode not in ("standalone", "antenna"):
        print("\nWhat should the board be?")
        print("  1  standalone: a node on its own, relays for others, needs no PC or phone")
        print("  2  antenna: a radio for another system (PC or phone over USB)")
        mode = {"1": "standalone", "2": "antenna"}.get(input("Your choice (1 or 2): ").strip())
    return mode


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--dir", type=Path, default=HERE / "images" if (HERE / "images").is_dir() else HERE,
                    help="folder with the relay-<chip>.bin and dongle-<chip>.bin images (default: images/ beside this file)")
    ap.add_argument("--port", help="serial port; by default the board is found by itself")
    ap.add_argument("--mode", choices=["standalone", "antenna"], help="what the board becomes")
    ap.add_argument("--config", type=Path, help="settings file for a standalone board (relay.conf.example)")
    args = ap.parse_args()
    tool = espflash()
    port = ["--port", args.port] if args.port else []

    values, record = {}, None
    if args.config:
        import relay_config
        try:
            values = relay_config.parse(args.config.read_text())
            record = relay_config.record(values)
        except (OSError, ValueError) as e:
            sys.exit(f"{args.config}: {e}")
    mode = choose_mode(args, values)
    if mode == "antenna" and args.config:
        print("Note: an antenna has no settings, the settings file is not used.")
        record = None
    kind = "relay" if mode == "standalone" else "dongle"

    print("Looking for a board on the USB ports ...")
    info = subprocess.run([tool, "board-info", *port], capture_output=True, text=True)
    text = info.stdout + info.stderr
    match = re.search(r"Chip type:\s*(esp32[a-z0-9]*)", text, re.I)
    if info.returncode != 0 or not match:
        sys.exit("No board found. Plug it in with a data cable (hold BOOT while plugging in if it is not seen)."
                 "\n" + text.strip())
    chip = match.group(1).lower()
    size = re.search(r"Flash size:\s*(\d+)\s*MB", text, re.I)
    if mode == "standalone" and size and int(size.group(1)) < 4:
        sys.exit(f"This board has {size.group(1)} MB of flash. A standalone node needs 4 MB (two app "
                 "slots for updates). Use it as an antenna, or take a board with 4 MB.")
    port_found = re.search(r"Serial port:\s*(\S+)", text)
    port_name = args.port or (port_found.group(1) if port_found else "")
    print(f"Found: {chip} on {port_name or 'a serial port'}")
    what = "a standalone IndieMesh node" if mode == "standalone" else "an IndieMesh antenna (radio dongle)"
    print(f"\nThis ERASES everything on this board and installs {what}.")
    print("Only go on if this is the board you want to use for that.")
    if input("Type YES to continue, anything else stops: ").strip().upper() != "YES":
        sys.exit("Stopped. Nothing was changed.")

    image = args.dir / f"{kind}-{chip}.bin"
    if not image.exists():
        have = ", ".join(sorted(p.name[len(kind) + 1:-4] for p in args.dir.glob(f"{kind}-*.bin") if not p.name.endswith(".app.bin"))) or "none"
        sys.exit(f"There is no {mode} firmware for {chip} yet. Available: {have}.")
    print("Writing", image.name, "...")
    port = ["--port", port_name] if port_name else port
    if subprocess.run([tool, "write-bin", *port, "0x0", str(image)]).returncode != 0:
        sys.exit("Writing failed. Unplug the board, plug it in again and retry.")
    if mode == "standalone" and record:
        print("Writing the settings ...")
        with tempfile.TemporaryDirectory() as folder:
            blob = Path(folder) / "relay-config.bin"
            blob.write_bytes(record + b"\xff" * (SECTOR - len(record)))
            if subprocess.run([tool, "write-bin", *port, CONFIG_OFFSET, str(blob)]).returncode != 0:
                sys.exit("The firmware is on the board, but the settings could not be written. Run it again.")
    print("Done. The board restarts as", what + ".")


if __name__ == "__main__":
    main()
