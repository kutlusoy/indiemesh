IndieMesh ESP32 boards: flashing
================================

This folder turns an ESP32 board into part of an IndieMesh network. One board becomes one of two things:

  STANDALONE  A node on its own. It needs no PC or phone: it finds neighbours by radio (ESP-NOW),
              relays for them and keeps its own identity. Put it anywhere with power.
              Needs a board with 4 MB of flash.
  ANTENNA     A radio for another system. You plug it into a PC or phone over USB and the
              IndieMesh program uses it as its radio. Works with 2 MB boards too.

Supported chips: ESP32-C2, C3, C5, C6, C61 (the flasher finds out which one is plugged in).


What is in this folder
----------------------

  README.txt                 this file
  flash.cmd                  the flasher for Windows (double click)
  flash.py                   the flasher for Linux and macOS (python3 flash.py)
  espflash/                  the program that talks to the board
      windows-x86_64/espflash.exe
      linux-x86_64/espflash
  images/                    the firmware, one file per chip and kind
      relay-<chip>.bin       STANDALONE firmware (4 MB, complete)
      dongle-<chip>.bin      ANTENNA firmware (2 MB, complete)
  update/                    the plain program files that updates are signed over
      relay-<chip>.app.bin   (not for flashing; you can ignore this folder)
  relay.conf.example         every setting of a standalone board, with its default
  relay_config.py            turns relay.conf into the settings record (needs Python 3)
  LICENSE

Keep the folders as they are: the flasher looks for espflash/ and images/ beside itself.


Flashing, step by step
----------------------

1. Plug the board in with a USB cable that carries data (some cables only charge).
   If the board is not found, hold its BOOT button while plugging it in.

2. Windows:  double click flash.cmd, choose 1, then A (standalone) or B (antenna).
   Linux:    python3 flash.py
   macOS:    install espflash first (cargo install espflash --locked, or download it from
             https://github.com/esp-rs/espflash/releases), then python3 flash.py

3. The flasher shows the chip it found and asks for confirmation. Type YES (Windows: press Y).
   This ERASES everything on the board. Nothing is written before you confirm.

4. Wait until it says Done. The board restarts as a standalone node or as an antenna.

Options for flash.py: --mode standalone|antenna, --port <serial port>, --config relay.conf,
--dir <folder with the images>.


Settings of a standalone board (optional)
-----------------------------------------

A standalone board works with its defaults. To change something (neighbours, beacon interval,
status light pin, automatic updates, update keys, a fixed identity ...):

1. Copy relay.conf.example to relay.conf (same folder as the flasher).
2. Open relay.conf in a text editor, remove the # in front of a line to set it, save.
3. Flash as above. Linux and macOS: python3 flash.py --config relay.conf
   Windows: flash.cmd uses relay.conf by itself when it lies beside it (Python 3 must be installed).

The settings are written to the board after the firmware. Flash again with another relay.conf to
change them. Every setting is explained in relay.conf.example.


The status light of a standalone board
--------------------------------------

  short flash every 2 seconds   no neighbour heard
  slow blink                    a neighbour is linked
  fast blink                    the board is relaying for others

(Boards whose light sits on another pin: set led_pin and led_active_low in relay.conf.)


Updates over the air
--------------------

Standalone boards can update themselves from signed images that neighbours carry
(auto_update = yes in relay.conf; off by default). A new image is tried first: if it does not
run well for two minutes, the board goes back to the old one. Only images signed by the release
keys that are built in are accepted. The files in update/ are what such images are made from.


If something goes wrong
-----------------------

  "No board found"          Use another cable or USB port; hold BOOT while plugging in.
  "needs 4 MB"              This board has 2 MB of flash: use it as an antenna.
  "no firmware for <chip>"  The chip is not supported yet.
  Writing failed            Unplug, plug in again, retry. On Linux you may need to be in the
                            group that owns the serial port (dialout or uucp).
  Anything else             Run the flasher from a terminal to see the full messages.

Check the download: SHA256SUMS in the release lists the hash of this file.
More: https://github.com/kutlusoy/indiemesh (doc/IM-Radio.md, firmware/relay/README.md)
