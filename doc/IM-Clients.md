# Apps for people

Simple and expert mode, the desktop apps, the local control channel and the Android app.

Reference implementation: `crates/im-simple` (model, texts, store, commands), `crates/im-desktop` (daemon, control socket, network glue, command line, service), `crates/im-mobile` (FFI for Android), `platform/desktop/qt` (window), `platform/android` (app).

Contents: [1 Simple and expert mode](#1-simple-and-expert-mode); [2 Desktop](#2-desktop); [3 Control channel](#3-control-channel); [4 Android](#4-android); [5 Testing and plan](#5-testing-and-plan).

## 1. Simple and expert mode

The apps are made for ordinary people. The default is the **simple mode**: nothing to configure, no technical terms, every common task in one or two steps. The **expert mode** gives full control, is reachable from the settings and never required. Both use the same node, protocol and keys; the mode is a view and a set of defaults. Simple does not mean weaker: the network stays open ([IM-Architecture](IM-Architecture.md#2-principles)), and the simple mode never hides a risk the user would want to know about; it decides what the user cannot judge and asks only what they can answer.

**Principles.** It works on first start (no account, server address, key handling or port). Few words, no jargon (the terms of this repository do not appear). Ask only what the user can answer ("Add Anna?", not "accept suite v1?"). Every error says what happened and offers one next step as a button, with no codes. Safe by default and reversible: dangerous actions (delete identity, share the backup, become a gateway) confirm in plain words. Expert mode only adds. The app says whether it is connected to nearby people, to a faraway part of the mesh, or to the internet through someone, in one status line.

**What the simple mode does by itself.**

| Task | Behaviour |
| --- | --- |
| Identity | Created at first start, kept in the platform's protected store ([IM-Identity](IM-Identity.md#4-backup-and-recovery)). |
| Backup | Offered once after first use (recovery code or file, two plain choices), reminded after a set number of days until made, then never again. |
| Finding people | Beacons and the address book ([IM-Architecture](IM-Architecture.md#8-bootstrap-by-beacons), [IM-Routing](IM-Routing.md#9-address-book-and-peer-exchange)) while the app is open; nothing to switch, and no identity is shown to bystanders. |
| Connecting | Add a person by scanning a code, tapping a nearby entry or typing the one-line address; the app finds the route itself. |
| Internet | If a gateway is reachable, apps that ask may use it, preferring trusted gateways then the best measured. The user sees "Internet via the mesh: on or off". |
| Battery and data | A fixed conservative policy; nothing to tune. |
| Relaying | On by default within the node's limits; a phone relays only while charging or without power saving; one switch ("Help others reach each other") turns it off. |

**Words.**

| Technical term | Simple mode shows |
| --- | --- |
| Identity, key | Your account |
| Address | Your address, a person's address |
| Trust | "Known contact", "Blocked" |
| Gateway | "Internet bridge" |
| Backup code, file, shares | "Recovery code", "Backup file", "Split among friends" (shares are not offered in the simple mode) |
| Session, handshake | not shown |
| Route, hop | "Reached through 2 others" only when relevant |
| Service, channel, topic | the name of the app or feature using it |

**Screens.** Welcome (first start only: one sentence, "Start", no sign-up; restore is offered here too); Home (status line, own address as QR code (the contact link `indiemesh:<address>`, drawn by `im-simple::qr`, no library) and copy button, contacts with a status dot, a plus button); Add contact (scan, nearby people or paste; all end in "Add Anna?" with the typed label and the address beneath); Contact (rename, block; blocking says "They can no longer reach you. Others can."); Backup and restore (offered on Home until made; always reachable as the first button of Settings); Settings (own nickname, relaying, internet bridge, "Expert mode"). The contact list holds only people the user added. People in reach appear under "People nearby" in the Add screen, by the nick they chose (or a short address), trusted with nothing; a tap fills in the address and the nick as the name. The Add screen also takes a public IP address with an optional port (`1.2.3.4` or `1.2.3.4:47474`, default port 47474): the app then makes one connection attempt (the command `add` sees an IP address and runs `connect`; nothing is saved as a contact), answers "Connected. More people will be found." or "Could not reach that address", and the address book spreads further endpoints once connected; a hint on the screen explains it. The Add screen also takes the short form `nick@abc12345.indie` of somebody met nearby ([IM-Identity](IM-Identity.md#2-address)). Adding a contact, making a backup, restoring and switching the bridge need at most two taps.

**Expert mode** is a button on the settings page (not a checkbox: it opens a place, it is not a setting like the others); it asks for a confirmation the first time ("You get full control. Wrong settings can make the app work worse."), then opens the expert page (Qt: the expert part of the settings page), where "Leave expert mode" turns it off again. It adds, without changing the simple screens: node state (neighbours, routes, quotas, gateway list, link quality), limits and policies as editable fields with defaults and a "restore defaults" action, manual links (TCP or UDP address, listen port, radio), the trust store editor, export and import of full state and raw backup formats, a log, and the SOCKS5 proxy and gateway server. Its settings persist when the mode is switched off; turning it off resets nothing. Expert text keys use the prefix `expert.`.

**Common behaviour.**

- **Backup file.** The backup screen can write the account into a file locked with a password (Argon2id with 64 MiB and three passes, ChaCha20-Poly1305: `im-backup`). The file is text, `indiemesh-backup:` and 182 hex digits, so it travels through every channel like the recovery code. Command `backup-file PASSWORD` (answer `file=TEXT`), `indiemesh backup file PASSWORD`. Restore takes the file text with the password after a space (`restore` in the app and `indiemesh restore FILE PASSWORD`); Android and Qt have Open backup file and a password field on the restore screen and write the file through the system file dialog. - **Split among friends.** Backup screen: needed and total (2 to 9) and a button; every share is shown as text (groups of four characters) with a Share button per share (Android) or in a window with Copy (Qt). Command `backup-shares NEEDED TOTAL` (lines `share`, number, text), `indiemesh backup shares NEEDED TOTAL`. Restore: paste the shares one after the other into the code field (`indiemesh restore SHARE SHARE`); fewer than needed, a wrong or a damaged share is refused. Showing the shares counts as the backup.
- **Expert: neighbours and routes.** Command `network` (answer `routes N` and lines `neighbour`, name, address of the link), `indiemesh network`. The Android Expert screen and the Qt settings (expert on) list the neighbours and the number of known routes. - **Expert: limits and links.** `limits` shows the four limits (neighbours, channels per neighbour, window, work bits) and their defaults; `set-limits PEERS CHANNELS WINDOW WORK` saves them (checked, taking effect at the next start). `links` lists the remembered addresses of manual connections (`known.txt`), `unlink HOST:PORT` forgets one. Android Expert screen and Qt settings (expert on) have one field with the four numbers and one for forgetting a link. Trust editor, state export, log and the SOCKS and gateway server are still open.
- **Language.** All text lives in `i18n/*.json`, one catalogue for all platforms: English, German, Spanish, French, Italian, Turkish, Russian, Portuguese, Polish, Dutch, Chinese and Japanese. Right-to-left scripts such as Arabic need layout work and are not shipped yet. A new language is one file plus one line in each platform list; no sentence is assembled from fragments. `tools/strings.py check` (in CI) requires every key in every language with the same placeholders and rejects the technical terms of the table (English and German only) in `simple.*` keys.
- **Accessibility:** screen reader labels, large touch targets, no information by colour alone, scalable text.
- **No tracking:** the apps send nothing to any server of the project; there is none.
- **Screenshots** are allowed; a screen showing a recovery code may block them with an explanation.

**Facade.** One facade in `im-app::easy` (and the C ABI) gives the simple mode its operations: `start()` (identity, discovery, routing, optional relaying, idempotent), `status()` (not connected, nearby only, mesh, mesh with internet bridge, plus counts), `add_contact`, `contacts`, `block`, `backup_offer`, `settings` and `set_expert`. It composes `Node`, the trust store, discovery, routing and backup and adds no protocol.

**Look and feel.** (Colours: those of the logo, graphite `#444444` and white; the light theme has a white ground with graphite buttons, the dark theme a graphite ground with white buttons, status green is the only other colour. Android Home has a status card in the manner of a node app, a dot, the state and "Directly connected: N · Reachable: M", and on the Me tab four tiles: Contacts, Unread, Directly connected, Reachable; Qt has the colours but not yet the tiles.) The simple mode is light and modern, in the manner of current messaging apps: one clear task per screen, a bottom or side bar with few places (Chats, People, Me), large touch targets, plenty of white space, round avatars with initials, one accent colour, dark and light themes that follow the system, no dialog where a sheet or inline hint will do, and no technical word ("node", "TCP" and "UDP" are allowed: the network is made of nodes, which may be people or automatic relays, so the status says "Connected to nodes nearby"). One main action per page is drawn in the accent colour, Back and Later as quiet text buttons, hints in a muted colour. The same layout and strings serve phone and desktop; only the arrangement adapts to the width. Nothing is added that costs battery or size without a use (no animation for its own sake, no web view).

**System bars (Android).** The app targets Android 15 and later, which draws apps edge to edge. Every screen therefore sits between the status bar, the navigation bar, a display cutout and the keyboard (`Edge.java`: the content gets the insets as padding, the bars take the page colour and dark or light icons follow the theme), so no control hides under a system element. The camera screen does the same.

**Pairing in person.** "Pair in person" on Home shows a code with a one-time shared secret ([IM-PostQuantum](IM-PostQuantum.md)); the person next to you scans it with the normal Add screen. After a restore from a backup the secrets are gone, so contacts are paired again the same way. When a contact still holds a secret and meets you without it (you restored, or it lost its own), its row and page read "Not protected. Pair again in person." until a session under a new secret is made; the connection itself still works, as plain.

## 2. Desktop

One program **`indiemesh`** (Rust, `im-desktop`) is the daemon, the command line and the service. `indiemesh run` is the daemon; every other subcommand is a client of a running daemon over the control channel (section 3). The Qt window is a client too: it holds no node and no protocol code. If no daemon runs when the window starts it starts one for the session and stops it on exit; if a service runs it just connects. This avoids two nodes with one identity and keeps all logic in Rust, testable without a display.

**Background and tray.** The window's switch "Keep running in the background" needs no administrator rights: it writes a login entry for this user (Windows: `HKCU\...\Run`, Linux: `~/.config/autostart/indiemesh.desktop`, macOS: a LaunchAgent) that starts `indiemesh-gui --background`, and shows a tray icon with "Open IndieMesh" and "Quit". While it is on, closing and minimising hide the window into the tray (without a tray the window behaves as usual); "Quit" ends the node this window started. Started with `--background` only the tray icon shows. The "IM" mark is white letters on dark grey; the window and the tray draw it in code, light on dark or dark on light by colour scheme, and `indiemesh-gui.exe` carries it as its icon (`icon/indiemesh.ico` through `app.rc`). `tools/icon.py` writes every icon file from one drawing (Android vectors, the `.ico`, a 256 pixel PNG) and CI checks that they are current. Not built: Pause for the desktop node, an icon for `indiemesh.exe`, the icon in the Linux archive and the installer.

**Window.** Qt 6 Widgets, C++17: native look and accessibility on Windows and Linux (X11, Wayland), a Qt-only build without Rust, texts from `i18n/*.json` through `QJsonDocument`. Qt is used under the LGPL-3.0 by dynamic linking; the libraries ship beside the program with the license texts and the offer of the source, and IndieMesh stays MIT. A static Qt would need the commercial license. No new screens are planned.

**Command line.**

| Command | Does |
| --- | --- |
| `run` | The daemon in the foreground (`--service` for service managers) |
| `status`, `address` | Status line, own `<address>.indie` |
| `contacts` | List; `add <address> <name>`, `block`, `unblock`, `remove <address>` |
| `nearby` | Direct neighbours that are not contacts yet |
| `qr` | Your contact link as a QR code in the terminal |
| `connect <host:port>`, `connect udp:<host:port>` | Connect to a node (expert) |
| `expose NAME HOST:PORT`, `dial ADDRESS NAME PORT` | Offer a local program on the mesh; show a remote one on a local port ([IM-Applications](IM-Applications.md#3-programs-on-the-mesh)) |
| `backup` | Print the recovery code; `backup done` marks it made |
| `service install`, `uninstall`, `start`, `stop`, `status` | Manage the service of this OS |

Output is plain, with a non-zero exit code on failure and no colour unless the output is a terminal.

**Service.**

- **Linux:** `service install` writes a systemd unit and enables it. Default is a user service (`~/.config/systemd/user/indiemesh.service`, started at login; `loginctl enable-linger` is offered for start at boot) because the identity belongs to a user; it sets only `NoNewPrivileges` and the address family limit, since sandbox options fail in user units without unprivileged namespaces. `--system` installs `/etc/systemd/system/indiemesh.service` with `DynamicUser=yes`, `StateDirectory=indiemesh`, data in `/var/lib/indiemesh`, hardening (`NoNewPrivileges`, `ProtectSystem=strict`, `PrivateTmp`, only its folder writable); it needs root and says so, and the command line then needs `sudo indiemesh --data-dir /var/lib/indiemesh status`.
- **Windows:** registers a service that runs `indiemesh run --service`, automatic start, account `LocalService`, data in `%ProgramData%\IndieMesh`; it needs administrator rights and says so.
- `uninstall` stops and removes the service and never deletes data or identity. A service never opens a window. The service is for servers and needs administrator rights; the window's switch does not use it.

**Data.**

| Mode | Linux | Windows |
| --- | --- | --- |
| User session | `$XDG_DATA_HOME/indiemesh`, else `~/.local/share/indiemesh` | `%APPDATA%\IndieMesh` |
| System service | `/var/lib/indiemesh` | `%ProgramData%\IndieMesh` |

Files: `identity.key` (the recovery code as text), `state.bin`, `control.token`, `control.port`, `net.conf`, `known.txt`. On Linux the folder is 0700 and the files 0600. **Identity protection:** in the person's own data folder the identity lives in the system secret store, not in `identity.key`: on Windows as `identity.dpapi` (sealed with DPAPI for the account), on Linux in the Secret Service (GNOME Keyring, KWallet) through `secret-tool`, the secret on standard input and never in an argument. An existing `identity.key` moves in on the next start and is removed only after it was read back. The marker `identity.vault` records that the identity lives there; a store that does not answer then stops the start with an error and never leads to a new identity. Without a secret store (no `secret-tool`, a service without a session, macOS in version 1), or with `--data-dir`, `INDIEMESH_DIR`, a system service or `INDIEMESH_IDENTITY=file`, the file is used. The recovery code stays the way back. Not verified on real systems: DPAPI (cross-checked only) and `secret-tool` (tested against a fake).

**Network.** The daemon listens on a TCP and a UDP port on all interfaces (default 47474, otherwise a free port, saved in `net.conf`), accepts every node that connects and dials addresses the user gives. Addresses that worked are remembered (`known.txt`, at most 16) and retried every 30 seconds while the node has no peer. Neighbours come from beacons (12 octets to the broadcast address of every IPv4 interface on UDP port 47475, every 5 s, every 60 s once four neighbours are known; one dial per 8 s of at most 1 s, and of two nodes that hear each other the one with the lower random number dials first) and from the address book ([IM-Routing](IM-Routing.md#9-address-book-and-peer-exchange)): with fewer than four neighbours one entry is dialed every 10 to 20 s. A beacon carries no identity; the handshake tells who is there. The first start may trigger the Windows firewall prompt; the window explains it beforehand. Relaying is on by default; the internet bridge server is an expert setting.

**Release.** Archives per platform with `indiemesh`, `indiemesh-gui`, `VERSION`, `LICENSE` and the Qt license texts ([IM-Releases](IM-Releases.md#2-release)). Later: Windows installer (MSI, with service and firewall rule), `.deb`, AppImage. Signing certificates are held by the maintainer, never by CI.

## 3. Control channel

How the window, the command line and other local programs talk to the daemon. It never leaves the machine.

**Transport.** The daemon listens on `127.0.0.1` on a port it chooses and writes it to `control.port`. It writes a random 32 octet token (64 hex characters) to `control.token` (0600 on Linux). Every request starts with the token; a wrong token is closed without an answer. One request per connection: the client sends one line (at most 4096 octets), reads the answer until the daemon closes it; the daemon answers within a second or closes.

**Requests.** A line of TAB separated fields ending in LF: token, command, arguments (no TAB, LF or CR; names with control characters are refused with `simple.error.name`).

| Command | Arguments | Answer |
| --- | --- | --- |
| `version` | | `ok` TAB core version |
| `home` | | `ok`, then lines (below) |
| `add` | address, name | note |
| `block`, `unblock`, `remove` | address | note |
| `connect` | `host:port` or `udp:host:port` | note |
| `expose` | service name, loopback `host:port` | note (saved in the service list) |
| `socks`, `socks-set` | none; port (0 = off) | `socks`, port; note |
| `services` | none | lines `service`, mesh name, name (escaped), host, port, `1` for everybody, `1` when on |
| `service-save` | old mesh name (empty for a new entry), name (escaped), host, port, mesh name, `contacts` or `everyone` | note; saved but down gives `simple.service.down` |
| `service-enable` | mesh name, `1` or `0` | note |
| `service-remove` | mesh name | note |
| `dial` | address, service name, local port | note |
| `relay` | `0` or `1` | `ok` |
| `nick` | nickname (empty clears) | note |
| `nearby` | | `ok`, then `nearby<TAB>address<TAB>name` lines |
| `qr` | | `ok`, then one line `qr` TAB row of `0` and `1` per row of the code |
| `recovery-code` | | `ok` TAB code |
| `backup-later` | | `ok` |
| `backup-done` | | note |
| `settings` | bridge `0` or `1`, expert `0` or `1` | `ok` |
| `quit` | | `ok`, then the daemon stops (refused as a service) |

**Answers.** The first line starts with `ok` or `err`. A **note** is `ok` or `err`, then TAB, a text key from `i18n/*.json` and, per placeholder, TAB `name=value`; the client turns the key into text, so the daemon sends no language. `home` answers:

```
ok
status<TAB>simple.status.nearby
address<TAB><address>.indie
nick<TAB><own nick>
short<TAB><own short form>
backup<TAB>1
bridge<TAB>0
expert<TAB>0
contact<TAB><name><TAB><address>.indie<TAB><flags>
```

`flags`: 1 blocked, 2 online. An unknown command is `err` TAB `simple.error.retry`; a request that is too long, not UTF-8 or without a valid token is closed without an answer.

## 4. Android

The simple mode has one implementation, the Rust facade `im-app::easy` with its model; the Android app is a thin renderer like the Qt window and holds no protocol or state logic. All texts come from `i18n/*.json` through the generated `res/values*/strings.xml` (`tools/strings.py android`); no sentence is written in Java.

- **Shared core.** `im-simple` holds what does not touch the operating system (`text`, `store`, `vault`, `model`, `command` with the `Dialer` trait for the network side); desktop and Android both use it.
- **Bridge.** `im-mobile` (feature `ffi`) offers `im_simple_open(dir, lang)`, `im_simple_request(line, out, len)`, `im_simple_restore`, `im_simple_tick(ms)` and `im_simple_close`, with the same one-line commands and answers as the control channel; the answer buffer is `IM_SIMPLE_ANSWER_MAX` (16384). The node is one per process and links `im-desktop` as a library for its network glue (`Net`, default port). `NativeBridge` has only `peerId` and the `simple*` calls.
- **Screens.** `SimpleActivity` (the launcher) draws Welcome, Restore, Home, Add, Contact, Backup, Settings and Expert as plain views (no new libraries) from the node's answers and the catalogue. The Expert screen has fields for `connect`, `expose` and `dial`. `SimpleHost` holds a Wi-Fi multicast lock while it ticks; the switch "keep running in the background" starts `SimpleService`, a foreground service.
- **Icon.** Adaptive launcher icon (dark grey background, white "IM", with the monochrome layer for themed icons) and a white "IM" for the notification, vector files under `res/`, written by `tools/icon.py`. The icon is the same on every screen mode, as launchers decide the shape.
- **Language.** Settings has a language choice: the system language or one of the 12 written in its own name. Android keeps it in the preferences (`lang`) and applies it to the screens and the notification, Qt keeps it in its settings and applies it at once. The command line follows the system language.
- **Rename.** `rename ADDRESS NAME` changes the name of a contact (Android and Qt: Rename on the contact). Home shows the own short form ("Others see you as"), the Add screen says when nobody is near, Settings explains the background and expert switches, the backup screen warns to keep the code private and its button reads "I have saved it".
- **Room files.** `room-file-send ROOM PATH` (to the members heard lately, at most 8, files up to 4 MiB; answer `ok`, `simple.done`, `id`, `members`) and `room-files ROOM` (lines `file`, id, mine, size, done, state, name, time_ms, author, recipients, delivered; a sent file is one line with the count of members it went to and that have it). Accept, refuse, remove, save and path work by id as for contacts.
- **File commands.** `file-send ADDRESS PATH` (the node copies the file; the name shown is the last part of the path; answer `ok`, `simple.done`, `id=` with 16 hex digits), `file-accept ID`, `file-refuse ID`, `file-remove ID`, `file-save ID PATH` (copies a received file to a new file, never over an existing one), `file-path ID` (answer value `path=`: where a finished file lies, for a client that runs in the same process) and `files ADDRESS` (lines `file`, id, 1 if sent by me, size, octets done, state `waiting`, `offered`, `active`, `done`, `refused` or `failed`, name). Files are kept in `files/` next to the state; the transfer itself is described in [IM-Applications](IM-Applications.md#37-files-and-pictures-in-chat). Command line: `indiemesh send ADDRESS PATH`, `files ADDRESS`, `accept ID`, `refuse ID`, `save ID PATH`.
- **Files on Android.** The conversation has a "+" next to the input (system file picker, several files at once). Picked files do not go out at once: they wait as small tiles above the input (a preview for pictures, the name for other files, a cross to take one out, "+" again to add more, at most 8) and go out with Send, one after the other, followed by the text of the input if there is one, so a picture can come with a message. Each file is copied to the cache, a picture is shrunk first (long side 1280 pixels, JPEG, rotated upright, metadata dropped) and the copy is deleted when the node has taken it. Files appear as cards among the messages, ordered by the time they were sent or offered (name, size, state; a progress bar while moving; Accept and Decline for an offer; a preview of a finished picture; tap on a finished file for Open (a read only copy for the viewer, served by `OpenProvider`) or Save to device (document picker); tap on a refused or failed one removes it). Not yet: a notification for an offered file, sending from the share sheet.
- **Files on Qt.** The conversation window has a "+" button (file dialog) and accepts files dropped on it. Every file appears as a line among the messages by its time (name, size, state with percent); a small list above the input holds only the received files that can be answered or saved: Accept and Decline act on the selected offer, Save to device on a finished file (the file dialog asks before it overwrites). Sending goes through `file-send`, so a pasted path works for any file the daemon can read. Not yet: previews of pictures.
- **Service list (expert).** The expert page (Android) and the expert part of the settings page (Qt) show "Services you offer": a row per entry (name, address and port, mesh name, contacts or everybody, on or off) with On or Off and Remove, a form (name, address with 127.0.0.1 as the default, port, name on the mesh, who may use it) that a tap on a row fills for editing, and "Add service" for a new entry. Errors come back as notes (name or port wrong, name taken, list full, a service for everybody on a non-local address, saved but the program does not answer). Android checked by syntax only.
- **Connections page (Android).** A tap on the status card opens the list of nodes this phone has a session with: name, what carries the link (TCP, UDP, Radio, or Via other nodes) and the network address where there is one; it refreshes every two seconds in place. The `network` command lines are `neighbour`, name, address, kind (`tcp`, `udp`, `radio`, `routed`); "Directly connected" counts the kinds other than `routed`. Expert mode lists the same with the kind. Not yet: Qt has no such page (the expert page lists them), Bluetooth and Wi-Fi are not told apart from other IP links (the node has no Bluetooth link yet).
- **Message list (Android).** Home has three tabs: Chats, Contacts and Me. Chats is the message list in the manner of a messenger: one row per conversation, newest first, with the avatar, the name (bold when something is unread), the newest message on one line (a bell and "Ping" for a ping, a check for a delivered message of mine), the time (clock today, date otherwise) and a round badge with the number of unread messages; a tap opens the conversation, a tap on the name in the conversation opens the contact page. The Chats tab of the bar shows the total as "Chats ● N". Contacts holds the contact list, Add contact and Rooms. The command `chats` answers with lines `chat`, address, newest counter, time in ms, flags (1 sent by me, 2 delivered, 4 ping), unread count and the first 60 characters of the text (escaped). Qt has the same three tabs and the same list: avatar, name, time, a dot with the unread count (bold when unread), the newest message below; a click opens the conversation window; the Chats tab shows the total.
- **Mute.** `mute ADDRESS` and `unmute ADDRESS` silence the alert sound of one contact; messages still arrive and count as unread, nobody is told (a local choice, kept in the saved state as a last section `M`). `home` marks a muted contact with flag 8 and adds a fourth value to its `unread` line (1 when muted); the Android service plays the alert only for unread messages of contacts that are not muted and the contact page has a Mute alerts or Turn alerts on button; a muted contact shows a muted bell in the list. `indiemesh mute ADDRESS`, `unmute ADDRESS`. Qt has no alert sound yet, so it has no mute button. Rooms have no alert yet, so no mute.
- **Ping.** `chat-ping ADDRESS` (`indiemesh ping ADDRESS`; error `simple.error.ping` when the last ping was under 10 seconds ago). A ping shows in `chat-log` with flag 4 and an empty text; clients show a bell and "Ping" (`simple.chat.ping`). Android has a bell button in the conversation header and the alert sound of the service (a notification of the channel `alerts`; it needs the notification permission, which the app now asks for on Android 13 and later, and the service, so "Keep running in the background" on). With the app open and the service off, the app itself plays the default notification sound when unread messages of a contact that is not muted rise (on Home) or a ping arrives in the open conversation; the phone must not be on silent. Qt has a bell button next to the input.
- **Chat commands.** `chat-send ADDRESS TEXT`, `chat-log ADDRESS SINCE` (answer lines `msg`, counter, flags 1 sent by me and 2 delivered, time in ms, text), `chats` (lines `chat`, address, newest counter) `chat-read ADDRESS` (everything of that conversation counts as read) and `chat-clear ADDRESS`. `home` adds a line `unread`, address, count for every person with unread messages. A text is one line: backslash, line break and tab are written `\\`, `\n`, `\t`. Only contacts can be written to (`simple.error.not_contact`). The chats are part of the saved state and written when they change. The answer of `chat-log` holds the newest messages that fit 12000 octets. Android: a "Message" button on the contact opens the conversation (log, input, Send, Delete chat; refreshed every two seconds while open). Qt: the same button opens a window of its own per contact. Command line: `indiemesh chat ADDRESS TEXT` and `indiemesh chat ADDRESS`. Unread: Home shows "N new" on the contact (Android list, Qt list, `indiemesh contacts`); the Android notification and the Qt tray tooltip show the total, and the tray shows a message when it grows; a conversation counts as read when it is shown (Android screen, active Qt window, `indiemesh chat ADDRESS`). Not built: a separate notification per message on Android (needs the notification permission of Android 13), rooms.
- **Room commands.** `room-new NAME HOURS` (answer carries `invite=LINK`), `room-join LINK`, `room-leave ID`, `room-invite ID`, `room-send ID TEXT`, `room-read ID`, `room-log ID SINCE` (lines `msg`, counter, flags 1 mine, time, author, text; the author is a contact's name, else the short form), `rooms` (lines `room`, id, name, end in ms, people heard, unread). Command line: `indiemesh room`, `room new NAME HOURS`, `room join INVITE`, `room invite ID`, `room send ID TEXT`, `room log ID`, `room leave ID`. A room lasts 1 hour to 7 days, at most 8 rooms. Android: Home has a Rooms button (list, new room with name and hours, join by pasting an invite; the invite goes to the share sheet when a room is made); a room opens in the conversation screen with Share invite and Leave. Qt: a Rooms page (the invite of a new room is copied to the clipboard and shown), double click or Open gives a window per room with Share invite (copies) and Leave. Not built: scanning or showing an invite as a QR code.
- **QR codes for rooms and from pictures.** A room's menu has "Show as QR code" (command `qr room ID`, the invitation as a code; an invitation too long for the small encoder is shared as text instead). The Rooms page and the Add page have one Scan button. The camera screen has two buttons of its own: "QR code from a picture" (system file picker; the first QR code in the picture is read on the phone with `qr::decode`, nothing is stored or sent, so a code that someone sent as a JPG or PNG works too) and "Paste from clipboard" (the text is taken as if it was scanned). A scanned `indiemesh-room:` text goes to Rooms, anything else to Add. Qt has none of this yet (no camera; opening a picture is open).
- **Status in the notification.** With "Keep running in the background" on, the ongoing notification shows the state line (for example "Connected to nodes nearby", with the unread count in front) and, in its header and expanded, "Directly connected: N · Reachable: M" (neighbours and known destinations, from the `network` command), updated at every change and every 15 seconds. It offers Pause and Stop.
- **Pause, stop and battery.** The node ticks only while somebody holds it (the visible app, the service) and nobody paused it. Home has a Pause and Resume button and says "Paused". The service's notification always shows the state (the status line, "Paused" or "Paused to save battery") with the actions Pause or Resume and Stop. Stop ends the node and the app completely and switches the background setting off. The battery guard (Settings, on by default) pauses the node below 15 percent while not charging and in power saving mode, and resumes when charging or from 25 percent; a pause by the person is never undone by the guard. A watch every 15 seconds refreshes the notification and starts a node that is not running although it should; a killed service is restarted by the system (`START_STICKY`). Not built: start after reboot.
- **Key storage.** The identity is sealed in `identity.sealed` (ChaCha20-Poly1305, `im-simple` `vault::Sealed`) under a 32 octet key that `DataKey` keeps in `datakey.bin`, wrapped by an AES-GCM key of the Android Keystore that never leaves the device; `NativeBridge.simpleKey` hands it to the node before `simpleOpen` and `simpleRestore`. A copy of the app folder alone therefore does not open the identity. An identity file from an earlier version moves under the key at the first start, after it was read back. A key that cannot be opened is never replaced and a sealed identity is never opened without its key (otherwise a new identity would be made); without a working Keystore a new identity stays in a plain file. Android backups of the app are off; the recovery code is the way back.
- **QR code.** Home shows the own contact link as a QR code (rows from the `qr` command painted into a bitmap). "Scan a code" in the Add screen opens `ScanActivity`: the back camera (Camera2, a preview and an `ImageReader` of up to 1280x960), the camera permission asked on first use, a frame every 150 ms to `NativeBridge.qrDecode`, which calls `im-simple` `qr::decode` (the crate `rqrr`, pure Rust, exact version pinned, no image library); the first readable text (or a picture or the clipboard, see above) goes back to the Add screen, which fills in the address (the `indiemesh:` prefix is accepted). Nothing is stored or sent; without the camera the address is pasted. The activity opens `indiemesh:` links too, but a system scanner shows them as plain text. The encoder stays our own code; a test reads its pictures back with the decoder. Held upright only (portrait lock); not checked on tablets or on a device. The desktop has no scanner: it shows its code for the phone to scan, and the address is pasted.
- **Screenshots in CI.** After the smoke test the emulator run clears the app data, starts `SimpleActivity`, photographs the Welcome screen, presses Start (Tab, Enter), photographs Home and checks on the device that the identity is in `identity.sealed` and `datakey.bin` and not in `identity.key`. The images are the artifact `android-screens` of the run (14 days). Only these two screens so far.
- **Not yet:** a run on a real device (the emulator run passes). Written without an Android toolchain at hand: the CI run (APKs and emulator smoke test) is the first feedback, then a device. Then no more screens.

## 5. Testing and plan

- The control protocol and commands are tested without a display on all three CI hosts; service files and unit text come from tested functions; the real install is tried in a container on Linux (systemd user unit written, enabled, removed) and by hand on Windows.
- The Qt window is built on Linux and Windows in CI and run offscreen (`QT_QPA_PLATFORM=offscreen`) with screenshots of every screen.
- A test that the facade reaches "nearby only" and "mesh" in the simulator without a configuration call.
- Usability checklist per release: five people who did not take part, no instructions: first start, add a contact, send a message, make a backup, restore on a second device. Failures and hesitations are fixed before release. This needs real people and devices and is not done.
- Open work is in [todo](todo.md).
