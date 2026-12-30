IndieMesh ESP32 boards: flashing
================================

This folder turns an ESP32 board into part of an IndieMesh network. One board becomes one of two things:

  STANDALONE  A node on its own. It needs no PC or phone: it finds neighbours by radio (ESP-NOW),
              relays for them and keeps its own identity. Put it anywhere with power.
              Needs a board with 4 MB of flash.
  ANTENNA     A radio for another system. You plug it into a PC or phone over USB and the
              IndieMesh program uses it as its radio. Works with 2 MB boards too.

Supported chips: ESP32-C2, C3, C5, C6, C61 and, as a standalone node, ESP32-S3 (the flasher finds out which one is plugged in; for an S3 it also asks which board it is, because the chip alone does not tell).


What is in this folder
----------------------

  README.txt                      this file
  indiemesh-flasher.exe           the flasher for Windows
  indiemesh-flasher-linux         the flasher for Linux
  indiemesh-flasher-macos         the flasher for macOS (Apple silicon)
  images/                         the firmware, one file per chip and kind
      relay-<chip>.bin            STANDALONE firmware (4 MB, complete)
      dongle-<chip>.bin           ANTENNA firmware (2 MB, complete)
  update/                         the plain program files that updates are signed over
      relay-<chip>.app.bin        (not for flashing; you can ignore this folder)
  relay.conf.example              every setting of a standalone board, with its default
  LICENSE

Nothing else is needed: no Python, no extra tool. Keep the folders as they are: the flasher
looks for images/ (and for relay.conf) beside itself.


Flashing, step by step
----------------------

1. Plug the board in with a USB cable that carries data (some cables only charge).
   If the board is not found, hold its BOOT button while plugging it in.

2. Start the flasher of your system (double click it; on Linux and macOS you may have to make it
   runnable first: chmod +x indiemesh-flasher-linux). On Windows, if Windows asks, choose
   "More info" and "Run anyway": the program is not signed by a publisher.

3. Choose what the board should become: Standalone node or Antenna. The window shows the board
   it found (chip, flash size, port). If it does not, plug it in again and press "Search again".

4. Tick the box (flashing ERASES everything on the board) and press "Flash the board".

5. Wait until it says Done. The board restarts as a standalone node or as an antenna.
   Several boards: unplug the finished one, plug in the next, press "Search again".


Settings of a standalone board (optional)
-----------------------------------------

A standalone board works with its defaults. The flasher window has a box "Settings of the board"
(relay on or off, radio neighbours, beacon interval, signature checks per second) and a switch for
autonomous updates; after a successful flash it writes what you chose to relay.conf beside the
flasher, so the next board starts from the same values. The window also has a part "Start from nothing": it erases the whole board (program, address,
settings, version floor) after you switch on the confirmation; flash the board again afterwards.
"Read from the board" in the settings box reads the settings of a board that was flashed
before into the fields (the update secret and the identity are never shown or copied).
The window shows "Done ... You can unplug
it now" when the board is written; if the board does not answer the restart, it says that it is
written and safe to unplug. For everything else (status light pin, a fixed identity, LoRa ...):

1. Copy relay.conf.example to relay.conf in the same folder as the flasher.
2. Open relay.conf in a text editor, remove the # in front of a line to set it, save.
3. Start the flasher. It says "relay.conf is written to the board", or names the mistake.

The settings are written to the board after the firmware. Flash again with another relay.conf to
change them. Every setting is explained in relay.conf.example. A line "mode = antenna" makes the
flasher start with the Antenna choice.


The status light of a standalone board
--------------------------------------

  short flash every 2 seconds   no neighbour heard
  slow blink                    a neighbour is linked
  fast blink                    the board is relaying for others

(Boards whose light sits on another pin: set led_pin and led_active_low in relay.conf.)


Updates over the air
--------------------

Standalone boards can update themselves from images that neighbours carry (auto_update = yes in
relay.conf; off by default). A new image is tried first: if it does not run well for two
minutes, the board goes back to the old one.

A board takes an image only if its owner authorized it. The owner has one secret, kept in the
file update.secret beside the flasher (the flasher makes it for you the first time: press
"Generate", then make a safe copy of it). The flasher writes it into every board it flashes, and
your IndieMesh program holds the same secret (Reveal it in the flasher and import it there). A
board flashed without the secret installs nothing by itself.

The files in update/ are what the images are made from. Give the file for your chip to the
program that holds your secret (command owner-authorize FILE TARGET BOARD VERSION). It then
offers it to the boards nearby at once; they check it and install it, and pass it on.

If you change or lose the secret, the boards that are already flashed keep the old one: every
one of them must be flashed again to accept updates under a new secret. Keep a safe copy.


If something goes wrong
-----------------------

  "No board found"          Use another cable or USB port; hold BOOT while plugging in.
  "needs 4 MB"              This board has 2 MB of flash: choose Antenna.
  "no firmware for <chip>"  The chip is not supported yet.
  Writing failed            Unplug, plug in again, retry. On Linux you may need to be in the
                            group that owns the serial port (dialout or uucp).
  Windows: no COM port      Install the USB driver of the board (CP210x or CH340) if the board
                            does not show up as a COM port in the device manager.

Check the download: SHA256SUMS in the release lists the hash of this file.
More: https://github.com/kutlusoy/indiemesh (doc/IM-Radio.md, firmware/relay/README.md)
