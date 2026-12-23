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
- [ ] 3.5 The PC window lists both phones as people nearby; add one, confirm.

## 4. Chat and rooms

- [ ] Send a text A to B and back. The text arrives within seconds, the sender sees it as delivered.
- [ ] Switch B off (airplane mode), send two texts from A, switch B on: they arrive.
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

## 7. Desktop

- [ ] Shortcuts: Ctrl+N opens *Add*, Ctrl+, the settings, Esc goes back.
- [ ] `indiemesh status`, `indiemesh network`, `indiemesh contacts`, `indiemesh chat ADDRESS TEXT` work from a terminal while the window is open.
- [ ] Windows: the installer or the zip starts without a warning that blocks it (note the warning; a signed build is a separate step). Linux: the AppImage or package starts on a clean user.

## 8. Expert

- [ ] Expert mode asks for a confirmation. It lists neighbours and routes; with the third device in reach, the routes number goes up.
- [ ] Limits show the defaults; saving a bad value (zero neighbours) is refused with a hint.
- [ ] A remembered link can be forgotten.

## 9. Report

For every failed line write: device and Android version, app version (Settings), what you did, what you saw, and whether it repeats. Screenshots help. Crashes: note the time, so the log can be found. Open the results in [todo](todo.md).
