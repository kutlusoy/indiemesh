# IndieMesh: Device test

A checklist for trying the apps on real devices before a release. The automated tests run on a PC and an emulator; nothing here has been seen on phones, a tray or a camera yet. One tester, two phones and one PC are enough. Mark each line and note what differed.

Contents: [1 Set-up](#1-set-up); [2 First start](#2-first-start); [3 Meeting](#3-meeting); [4 Chat and rooms](#4-chat-and-rooms); [5 Background](#5-background); [6 Backup and restore](#6-backup-and-restore); [7 Desktop](#7-desktop); [8 Expert](#8-expert); [9 Report](#9-report).

## 1. Set-up

- Phone A and phone B (Android 8 or newer, one with the camera working), one PC (Windows or Linux) with the desktop app.
- All three on the same Wi-Fi, no VPN. Install the release candidate on each.
- Optional later run: phones on mobile data only, the PC on cable behind a router (they should not find each other; see 3.4).

## 2. First start

- [ ] Phone A: open, press *Start*. Home shows a status line, your address as QR code, the short form ("Others see you as") and a hint that nobody is near.
- [ ] Rotate the phone and come back from another app: nothing is lost, no crash.
- [ ] Change the language in Settings: all texts change, the app does not restart by itself.
- [ ] The app icon and name are readable in the launcher and in the notification.

## 3. Meeting

- [ ] 3.1 Phone B starts. Within a minute A lists B under *People nearby* (Add screen) and B lists A.
- [ ] 3.2 Add B from the list: a question "Add ...?" with the address appears; confirm. B is now a contact with a green status dot.
- [ ] 3.3 On B, scan the QR code of A with the camera button. The address is filled in, confirm. A shows as online on both sides.
- [ ] 3.4 Phone on mobile data, PC on cable: they do not find each other (expected). Enter the address by hand and connect with *Expert*: they connect only if one of them can be reached (note whether it worked).
- [ ] 3.5b Two PCs on one network with IPv6 (a router with IPv6 off or a cable between them): they find each other even if the IPv4 broadcast is blocked (for example `ip addr` shows only `fe80::` addresses on the link).
- [ ] 3.5 The PC window lists both phones as people nearby; add one, confirm.
- [ ] 3.6 Empty lists: a new account shows a glyph, a hint and an "Add contact" button on Home and in Chats (Android).
- [ ] 3.7 Last seen: close the link to a contact; the row changes from "Online" to "Last seen just now", later "5 min ago"; after a restart of the app the time is still there; a contact never connected says "Offline".

## 4. Chat and rooms

- [ ] Send a text A to B and back. The text arrives within seconds, the sender sees it as delivered.
- [ ] Switch B off (airplane mode), send two texts from A, switch B on: they arrive.
- [ ] Ping: the bell makes the other phone sound, with the chat open, with the app in the background and with the screen off; with the notification volume at zero it stays silent (expected). A file offer from a contact makes a notification "Wants to send you a file".
- [ ] Unread count shows on Home, on the contact and in the notification text; opening the chat clears it.
- [ ] A stranger (not in the contact list) cannot write: a text from an unknown node is refused, no request appears.
- [ ] Create a room on A for one hour, share the invite as text (copy and paste on B), join on B and on the PC. All three see each other's lines; leaving works.
- [ ] A room ends at its time and disappears from the list.
- [ ] Open one chat window per contact on the PC at the same time.

## 5. Background

- [ ] Android: with the app closed, the notification stays and the status still updates. *Pause* stops the traffic and says *Paused*; *Resume* starts it again. *Stop* removes the notification.
- [ ] Android: low battery (below 20 percent) pauses by itself and says so.
- [ ] Android: after a reboot nothing starts by itself unless you open the app.
- [ ] PC: closing the window leaves the tray icon; its menu has *Open* and *Quit*. *Quit* really ends the node (`indiemesh status` fails afterwards).
- [ ] PC: with autostart on, the node runs after a log-in.

## 6. Backup and restore

- [ ] Home shows the backup reminder; open the backup screen, copy the code, press *I have saved it*; the reminder disappears.
- [ ] Make a backup file with a password; the file opens in a text editor and starts with `indiemesh-backup:`.
- [ ] Split among friends with 2 of 3: restore on a spare phone with two shares in any order, then with one share (refused) and with a wrong share (refused).
- [ ] Restore on a spare phone with the code, the file with the right password and with a wrong password (refused). The address after the restore is the old one, the app says the account is back.
- [ ] After a restore, the old phone must not run at the same time; check that the text says so.
- [ ] Address preview: pressing *Restore* once shows "This code opens the account ..." with the address and changes nothing; pressing it again with the same code restores. Compare the address with the old phone. Try shares from two different splits: the shown address is not yours, so you stop. Change one character of the code after the preview: the preview is shown again. Command line: `indiemesh restore-address CODE` prints the address.
- [ ] Contact secrets in the secret store: pair two phones (QR code), chat, restart both apps and the phones; they still connect under the pairing without "pair again". Check on a PC that `state.bin` contains no pairing secret (it is in the keychain, Secret Service or DPAPI file); after a restore the contacts are gone together with their secrets.

## 7. Desktop

- [ ] Shortcuts: Ctrl+N opens *Add*, Ctrl+, the settings, Esc goes back.
- [ ] `indiemesh status`, `indiemesh network`, `indiemesh contacts`, `indiemesh chat ADDRESS TEXT` work from a terminal while the window is open.
- [ ] Windows: the installer or the zip starts without a warning that blocks it (note the warning; a signed build is a separate step). Linux: the AppImage or package starts on a clean user.

- [ ] Appearance: Settings, Appearance, choose Dark, then Light, then System default; every screen (Home, chat, Settings, dialogs) changes at once and stays readable; with System default the app follows the system setting (Android: also after changing it in the system; Windows, macOS and Linux: also while the program runs).
- [ ] Chat style: Settings, Chat style, Lines: a conversation shows the name in colour over each text with the time small behind it, no bubbles, "You" over the own texts; Bubbles brings the old look back; open conversation windows on a PC change at once.
- [ ] Room head: with a second device in the room the head shows "2 online" (people heard in the last minutes, not counting the own device), and the number drops again when that device is switched off.
- [ ] Wi-Fi after mobile data: two phones linked over mobile data come home to the same Wi-Fi; within about two minutes the Connections page shows the link as local (UDP, 192.168...) instead of the public address, chats go on without a restart.
- [ ] Back and chat: Back on every inner page (Connections, Settings, Expert, Add, Rooms) returns one step, never closes the app except on Home; in a chat the newest message stays above the input field when the keyboard opens and when a message is sent or received; no flicker on the message list, the links page or the chat.
- [ ] Files in the list: send a picture to a contact; the Chats list shows a paperclip and the file name as the newest entry, for both sides, and the order follows the time of the file.
- [ ] Message list: make a room and write in it; the room shows in Chats with "#", its newest text and the author; a long press (right click on a PC) on a chat offers to delete it, on a room to leave it. In a room with two other people each has their own colour over the text.

## 8. Expert

- [ ] Expert mode asks for a confirmation. It lists neighbours and routes; with the third device in reach, the routes number goes up.
- [ ] Limits show the defaults; saving a bad value (zero neighbours) is refused with a hint; "Restore defaults" puts the defaults back, also after a restart.
- [ ] A remembered link can be forgotten.
- [ ] Contact permissions: choose a contact, switch "May forward traffic for me" on, close the app and open it again: the switch is still on. Off again: the contact is not used as a relay.
- [ ] Recent events: connect to a node, then see "connected to ..." at the top of the list; close the link on the other side and see "link closed".
- [ ] Updates (PC with an owner secret): the state shows `idle` with the version; with automatic updates off and an announcement in reach it shows the newer version and a button to fetch; Windows, macOS and Android show only the reminder, without the switch.
- [ ] Owner secret: on Android and a PC, choose an image with "Choose file" and authorize it; restart the program and the secret is still there (Android: sealed under the device key, Windows: DPAPI, Linux: Secret Service, macOS: Keychain; the file `update.secret` of the flasher: on Windows only your account in its security tab).
- [ ] Owner secret replace: with a secret stored, paste another into *Import secret* and press *Import*: a warning appears and nothing changes (the fingerprint stays); press *Import* again with the same text: the fingerprint changes. Change the text between the presses: the warning appears again.
- [ ] Pairing is stable: pair two devices (PC and phone, and two phones over mobile data), then break the link at random moments (airplane mode during connecting, kill the app during a chat, power off one device, restart both). The next connection works at the first try and the pairing never asks to pair again; a backup of one side restored from before the last sessions still pairs (the secret never changes). A device that really lost the secret is shown as "pair again" and must pair in person.
- [ ] Lost secret stays a neighbour: restore a backup on one phone (it loses its pairings) and bring it next to the other. The other phone shows the contact as "pair again", the two still see each other as neighbours and a third device can use either as a relay, but no chat text, file or room is sent between them (waiting texts stay waiting). Pair again in person: the waiting texts arrive.
- [ ] Contact request: phone A picks the nearby phone B in Add, writes a personal message and adds. B shows a card with the name and the message above the contact list (also with no contact yet, exactly one Add contact button), the tab reads "Contacts (1)" and one notification arrives; Accept makes A a contact and the message the first line; the contact is shown as paired (no "pair again") after the two phones reconnect, and chat works both ways. Repeat with B choosing Ignore (the same sender is not shown again within 24 hours, also after a restart), once with Block, and once with B declining (A shows the message as not delivered or delivered but gets no chat), and once with B only reachable over the air or through a relay (the request waits and arrives).
- [ ] Phone book (Android): search finds by name and by short address; online contacts are listed first, favourites next, then A to Z; two contacts with the same name show different short addresses; a tap on a connection opens the contact page (a stranger opens Add with the address); Rename, Mute, Block and Remove sit under "More".
- [ ] Contact request with power loss: switch B off right after Accept, before the app saved (or kill the app). After the restart A is not confirmed and sends the secret again; B ends as a protected contact with A. Pair A and B in person while a request is still pending: afterwards the personal secret stays and no old secret arrives.
- [ ] Remembered addresses (Expert, Connect by address): each address has a switch and a Remove button; an address switched off stays on the list after a restart and is not dialled until it is switched on or typed in again.
- [ ] Contact page, More: opens inside the same tile; "Services for me" has two switches that are kept per contact; a contact stands once in the list, an online one with a green dot.
- [ ] Failed update offers: a device announcing an update that never delivers (a board with a bad image) is tried a few times, then ignored for an hour; the PC does not stay busy asking.
- [ ] Versions: the connection list shows the version behind each neighbour (`v0.1.0`), also for a standalone board once it has linked.

## 8b. ESP32 boards and the flasher

- [ ] The flasher (`indiemesh-flasher.exe`, `-linux`, `-macos`) opens, finds a plugged-in board (chip, flash size and port shown) and refuses a standalone node on a 2 MB board with a message.
- [ ] Flash a board as standalone node, then as antenna; after it a PC with the desktop program finds the antenna. With a `relay.conf` beside the flasher (for example `neighbours = 6`) the window says the settings are written; a mistake in the file is named and nothing is written.
- [ ] Two standalone boards 1 to 10 m apart: the status light changes from "no neighbour" to "neighbour"; a third board between them lights "relaying".
- [ ] Updates over the air: flash a board with the update secret (the flasher made `update.secret`; auto update on), import the same secret into a PC program, give it the image of the board kind (`owner-authorize`); the board takes the update at once, restarts on the new image and the light shows it is running; its version in the connection list goes up; pulling the power during the transfer does not break the board (it starts the old image). A second board flashed with another secret does not take it. The same steps through the tile "Relay updates (owner)" on the Expert page of the phone and of the Qt program: make or import the secret, compare the fingerprint with the flasher, authorize (chip, board and version are drop-downs; Make secret over a stored secret asks for a second press; a tap on the shown secret copies it).
- [ ] Failure gate (every chip, production bootloader and partition table; the host model is `crates/im-relay/tests/failure.rs`): an image that hangs at start and one that crashes at start are replaced by the old image within a few restarts and not taken again; power cut during the write of the slot, and between the end of the write and the first start, leaves a board that starts on a good image; identity and settings are unchanged after each; with auto update off nothing is written and the board never restarts by itself.
- [ ] Resume: pull the power of a board in the middle of an update transfer and power it again; at the next announcement the transfer does not start from the first chunk (it is clearly shorter) and ends on the new image.
- [ ] Spreading: with two boards, only the first one in reach of the PC, the second one gets the update from the first one a few minutes after the first one restarted on the new image (it announces every 5 minutes and when a neighbour appears).
- [ ] Measure and write down: free heap with 4 and with 8 neighbours, the time of one update tag check, the current of a board that only listens (the numbers decide the default neighbour limit).

## 8c. First flash of the ESP32-S3 board (Heltec V3 class, SX1262)

The board of the seller "Ulegqin" (ESP32 V3 LoRa, OLED, battery connector, CP2102 USB) copies the Heltec WiFi LoRa 32 V3. This first test uses ESP-NOW only: LoRa is dormant and sends nothing.

**Before.** Use the USB-C port with a data cable. Windows may need the CP210x driver (Silicon Labs "CP210x VCP"); Linux and macOS have it. Put the antenna on the LoRa connector before any later radio test; for ESP-NOW it is not needed. A C3 or C6 board with the standalone firmware serves as the partner.

**Images.** Until a release has them: `firmware/relay/build.sh` (C chips, normal toolchain) and `firmware/relay/build-s3.sh` (Espressif toolchain from `espup`), each with `ESPFLASH=<espflash 4.7.0> OUT=<folder>`, put `relay-<chip>.bin` in `<folder>`. Build the flasher with `cargo build --release --manifest-path tools/flasher/Cargo.toml` and start it from the folder that holds `<folder>` as `images/` beside it (or copy the program into `<folder>`).

**Steps.**
1. Plug the board in. If the flasher does not see it: hold PRG, tap RST, release PRG (boot mode), then "Search again".
2. The flasher shows `esp32s3`, the flash size (8 MB expected) and the port. Write down chip, flash size and the text on the board (V3.2?). If it shows something else, stop: it is not this board.
3. Choose "Heltec WiFi LoRa 32 V3 or compatible". It is the board only if you know it is; otherwise choose "Another ESP32-S3" (no status light).
4. Standalone node, keep the address (first flash: nothing to keep), tick "It is the board I want to use", "Flash the board". Do not unplug while it writes. Press RST afterwards if it does not restart by itself.
5. The white LED (GPIO 35) should blink briefly every 2 s alone. No blink does not mean broken: the pin is from the seller's chart, so note it.
6. Switch on a C3 or C6 standalone board nearby: both LEDs change to a steady 1 Hz blink within a few seconds (neighbour linked). With the desktop program and an antenna dongle the S3 appears in the connection list with version `v0.1.1`.
7. Pull the power and plug it in again: it comes back with the same address.

**Report.** Chip and flash size shown, the text on the board, the CP2102 driver needed or not, LED blinking or not, linked with the partner or not, boot problems. Do not try LoRa: the firmware does not send on it, and nothing here lets it.

## 8d. Direct links without a router

Needs two Android phones (Wi-Fi Aware needs a phone that has it), a third device that is in a network, and a place where no direct A to C link exists (distance or walls). Switch off Wi-Fi association and mobile data for the off-grid parts, and switch the Wi-Fi and Bluetooth modules on on purpose. An emulator proves nothing.

1. A and B in the same Wi-Fi: the neighbour list shows `tcp` or `udp`, one contact only, never a second one over `ble` or `direct`.
2. A and B without router and internet, "Connect to people nearby" on both: within a minute a `direct` link (Aware) or a `ble` link appears; send a contact request and a chat message. Note which carrier and the phones.
3. The same with Wi-Fi Aware not available (or an older phone): BLE only, including a phone with the default 20 octet payload. Send a short and a long message and a small file.
4. A and B in the Wi-Fi, C only next to B (no Wi-Fi): A and C reach each other through B both ways, with no setting on B.
5. A far group behind B, C near B: routes both ways, contact request and chat; files as far as speed allows.
6. Switch the Wi-Fi off on A and B: the link falls back to `direct` or `ble`, comes back, no new rights appear.
7. B has BLE to one phone and Aware to another: multi hop works, no phone shows twice, no loop.
8. Refuse the permission, switch Bluetooth off, pause the app: only that carrier stops, the others and the Wi-Fi links stay; resume starts it again.
9. Windows and Linux with a BLE adapter: not yet implemented (P1).

**Report.** Phones and Android versions, which carrier came up, the status line text, time to the first link, what failed.

## 9. Report

For every failed line write: device and Android version, app version (Settings), what you did, what you saw, and whether it repeats. Screenshots help. Crashes: note the time, so the log can be found. Open the results in [todo](todo.md).
