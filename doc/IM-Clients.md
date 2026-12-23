# Apps for people

Simple and expert mode, the desktop apps, the local control channel and the Android app.

Contents: [Simple Mode and Expert Mode](#simple-mode-and-expert-mode); [Desktop Apps for Windows and Linux](#desktop-apps-for-windows-and-linux); [Local Control Channel](#local-control-channel); [Android Simple Mode App](#android-simple-mode-app)


## Simple Mode and Expert Mode




### 1. Decision

The apps are made for ordinary people, not for network specialists. The default is the **simple mode**: nothing to configure, no technical terms, every common task in one or two steps. An **expert mode** gives full control over everything and is reachable from the settings, never required, never in the way. Both modes use the same node, the same protocol and the same keys. The mode is a view and a set of defaults, not a different program.

Simple does not mean weaker. The network stays open and trustless ([Open Network Principles](IM-Architecture.md#open-network-principles)), and the simple mode must not hide a risk that the user would want to know about. It decides for the user what the user cannot reasonably judge, and asks only what the user can answer.

### 2. Principles

1. **It works on first start.** No account, no server address, no key handling, no port. The app creates the identity, starts discovery and joins the mesh it finds.
2. **Few words, no jargon.** The terms of this repository (peer, channel, suite, announcement, gateway) do not appear. Section 4 gives the words.
3. **Ask only what the user can answer.** "Allow this person to connect?" is a question for a user. "Accept session with suite v1?" is not. Everything else has a safe default.
4. **Every error says what happened and what to do.** No codes. One next step offered as a button.
5. **Safe by default, reversible by design.** A wrong tap never loses the identity or leaks data. Dangerous actions (delete identity, share the backup, become a gateway) ask for a confirmation that says in plain words what happens.
6. **Expert mode is an addition.** It exposes the same state with names, numbers and switches. Nothing in the simple mode is removed by turning it on.
7. **Works without the internet, says so.** The app shows whether it is connected to nearby people, to a faraway part of the mesh, or to the internet through someone, in one status line.

### 3. What the simple mode does by itself

| Task | Automatic behaviour |
| --- | --- |
| Identity | Created at first start, stored in the platform keystore ([Identity Backup and Recovery](IM-Identity.md#identity-backup-and-recovery) section on storage). |
| Backup | After the first use the app offers a backup once ("Save your account so you can restore it"), with the recovery code and the file as two plain choices. It reminds again after a set number of days until a backup was made, then never again. |
| Finding people | Beacons ([Scope Review and Refocus](IM-Architecture.md#scope-review-and-refocus) section 5) on every link, always on while the app is open; nothing to switch and no identity is shown to bystanders. |
| Connecting | A person is added by scanning a code, tapping a nearby entry or typing the address, which is a single line ([Address Format](IM-Identity.md#address-format)). The app resolves the route itself ([Routing Design](IM-Routing.md#routing-design)). |
| Internet access | If a gateway is reachable the app may use it for apps that ask for the internet. It prefers gateways the user trusts, then the best measured one. The user sees "Internet via the mesh: on or off". |
| Battery and data | A fixed, conservative policy (IM-0027 style policy values); nothing to tune. |
| Routing, relaying | On by default ([Open Network Principles](IM-Architecture.md#open-network-principles) section 4), within the node's own limits. A phone relays for others only when it is charging or on a power-saving-free setting, and the user can turn relaying off with one switch ("Help others reach each other"). |
| Updates of settings | None needed. |

### 4. Words

| Technical term | Simple mode shows |
| --- | --- |
| Identity, key | Your account |
| Peer ID, address | Your address, a person's address |
| Trust ([Open Network Principles](IM-Architecture.md#open-network-principles) capability) | "Known contact", "Blocked" |
| Gateway | "Internet bridge" |
| Backup code, file, shares | "Recovery code", "Backup file", "Split among friends" |
| Session, handshake | not shown |
| Route, hop | "Reached through 2 others" (only when relevant) |
| Service, channel, topic | the name of the app or feature using it |

### 5. Screens of the simple mode

1. **Welcome** (first start only): one sentence on what the app is, one button "Start". No sign-up.
2. **Home**: the status line, your address as a QR code and a copy button, the list of contacts with a small status dot each, and a plus button.
3. **Add contact**: scan a QR code, choose among nearby people, or paste an address. Each ends in the same confirmation ("Add Anna?"); the label is the one the user types, and the address stays visible beneath it.
4. **Contact**: open the conversation or app, rename, block. Blocking says what it does ("They can no longer reach you. Others can.").
5. **Backup and restore**: reachable from the home screen, not from a settings tree. Restore is also offered on the welcome screen ("I already have an account").
6. **Settings**: three things only: relaying on or off, internet bridge on or off, and the entry "Expert mode".

The simple mode MUST NOT need more than two taps for: adding a contact, making a backup, restoring an account, and turning the internet bridge on or off.

### 6. Expert mode

Switched on in the settings with an explicit confirmation ("You get full control. Wrong settings can make the app work worse."). It adds, without changing the simple screens:

- All of the node's state: neighbours, routes, destinations, quotas, gateway list, link quality per path.
- All limits and policies as editable fields with their defaults shown and a "restore defaults" action: node limits ([Application Interface](IM-Applications.md#application-interface) `Config`), routing limits and work bits ([Routing Design](IM-Routing.md#routing-design) section 8), reconnect and path policy, gateway policy ([Application gateway](IM-Applications.md#application-gateway)).
- Manual links: add a TCP or UDP address, listen on a port, attach a radio.
- Trust store editor with capabilities ([Open Network Principles](IM-Architecture.md#open-network-principles)), local block and preference lists.
- Export and import of the full state, the raw backup formats, shares with custom thresholds.
- A log with levels and a copy button.
- The SOCKS5 proxy and the gateway server, with their policies ([Application gateway](IM-Applications.md#application-gateway)).

Settings made in expert mode persist when the mode is switched off; the simple screens then show the effect only where it matters (for example "Relaying: custom"). Turning expert mode off does not reset anything.

### 7. Common behaviour of both modes

- **Confirmation wording** is written once per risky action and used by both modes. The expert mode MAY add a "do not ask again" for itself.
- **Language.** All text lives in translation files from the start; English and German at least. No sentence is assembled from fragments.
- **Accessibility.** Screen reader labels for every control, touch targets large enough, no information conveyed by colour alone, text scales.
- **No tracking.** The apps send nothing to any server of the project. There is none.
- **Screenshots** are allowed (a user request on 2026-12-22). A screen that shows a recovery code or share MAY block them, with an explanation.

### 8. Interface implications

The simple mode needs a handful of operations that today are spread over several calls. A single facade in `im-app` (and in the C ABI, [Application Interface](IM-Applications.md#application-interface) section 7) provides them, and expert mode uses the existing fine-grained calls:

- `start()`: create or load the identity, bring up discovery, routing and (optionally) relaying with the default policy; idempotent.
- `status()`: one value: not connected, nearby only, mesh, mesh with internet bridge; plus counts for display.
- `add_contact(address, label)`, `contacts()`, `block(address)`.
- `backup_offer()`: whether and how to remind, from state kept locally.
- `settings()` and `set_expert(bool)`; the expert settings are a typed set with defaults and validation, used by both the facade and the expert screens.

The facade does not add protocol. It composes what exists: `Node`, the trust store, discovery, routing, backup.

### 9. Testing

- A usability checklist per release: five people who did not take part in the development, no instructions, complete: first start, add a contact, send a message, make a backup, restore on a second device. Task failure and hesitations are recorded and fixed before release. This needs real people and devices.
- A test that the simple facade reaches "nearby only" and "mesh" states in the simulator without any configuration call.
- `tools/strings.py check` (in CI): every user-visible string of `i18n/*.json` exists in all shipped languages with the same placeholders, and keys `simple.*` contain none of the terms in section 4's left column. Keys of the expert screens use the prefix `expert.` and are not restricted.

### 10. Plan

See todo section G: the facade (G1), the settings model (G2), the strings and the term check (G3), the Android simple screens (G4), expert screens (G5), backup reminder logic (G6), the usability test (G7).


## Desktop Apps for Windows and Linux



IndieMesh is not an Android app. It is a network with apps on every operating system, all made for ordinary users ([Simple Mode and Expert Mode](#simple-mode-and-expert-mode)). This document plans the desktop apps for **Windows and Linux**: a simple window, a command line next to it, and an always-on background service that can be installed and removed.

### 1. Goals

1. A normal user downloads one thing, starts it and uses it: a window with the simple mode of [Simple Mode and Expert Mode](#simple-mode-and-expert-mode), no command line needed.
2. The same program is also a **command line tool** for people who want it, with every simple and expert function.
3. The node can run as a **service** (Windows service, Linux systemd unit), installed and removed by one command or one button, so a PC relays and bridges without anyone logged in.
4. Same protocol, same keys, same texts as Android. A recovery code restores the same account on every system.

### 2. Architecture

```
  Qt window ──┐                         ┌── node (im-app::easy), contacts, state
  command line ┼── control channel ──── daemon  ── network links ([Routing Design](IM-Routing.md#routing-design)..[Application gateway](IM-Applications.md#application-gateway))
  other tools ─┘   ([Local Control Channel](#local-control-channel), local)      └── runs in a window session, or as a service
```

- **One program `indiemesh`** (Rust, crate `im-desktop`) is the daemon, the command line and the service in one executable. `indiemesh run` is the daemon; any other subcommand is a client of a running daemon.
- **The window is a client** of the daemon over the local control channel ([Local Control Channel](#local-control-channel)). It contains no node and no protocol code, only the screens of [Simple Mode and Expert Mode](#simple-mode-and-expert-mode). If no daemon runs when the window starts, the window starts one for the user's session and stops it again on exit; if a service runs, the window just connects.
- This avoids two nodes with the same identity (they would fight over ports and state) and keeps all logic in one place, in Rust, tested without a display.

### 3. Window: Qt

| Choice | Reason |
| --- | --- |
| Qt 6 Widgets, C++17 | Native look and accessibility on Windows and Linux (X11 and Wayland), one code base, mature, the user asked for it. |
| Qt as a client of the control channel only | The window needs no Rust toolchain and no C interface; a Qt-only build is simple. |
| Strings from `i18n/*.json` | One catalogue for all platforms ([Simple Mode and Expert Mode](#simple-mode-and-expert-mode) section 7); read with `QJsonDocument`. |
| License | Qt is used under the LGPL-3.0 by dynamic linking. IndieMesh stays MIT. The Qt libraries are shipped as shared libraries next to the program, with the LGPL text and the offer of the Qt source. A static Qt build would need the commercial license. |

Packaging: Windows `windeployqt` output next to `indiemesh.exe` and `indiemesh-gui.exe` in a zip (an installer later); Linux an AppImage or a tar.gz with the Qt libraries beside the program, and distribution packages that depend on the distribution's Qt.

### 4. Command line

`indiemesh` with subcommands, each printing a short plain result and a non-zero exit code on failure:

| Command | Does |
| --- | --- |
| `run` | Runs the daemon in the foreground (`--service` is used by the service managers). |
| `status` | The status line, the address, the number of contacts. |
| `address` | Prints the own address (`<address>.indie`). |
| `contacts` | Lists contacts; `add <address> <name>`, `block`, `unblock`, `remove <address>`. |
| `connect <host:port>` | Connects to a node by address (expert). |
| `backup` | Prints the recovery code; `backup done` marks it made. |
| `service install` / `uninstall` / `start` / `stop` / `status` | Manages the service of this OS. |
| `--version`, `--help` | |

The command line is plain: English or the system language from the catalogue, no ANSI colour unless the output is a terminal.

### 5. Service

- **Linux:** `indiemesh service install` writes a systemd unit and enables it. Default is a **user service** (`~/.config/systemd/user/indiemesh.service`, started at login, `loginctl enable-linger` offered for start at boot) because the data and the identity belong to a user. `--system` installs `/etc/systemd/system/indiemesh.service` with `DynamicUser=yes` (an unprivileged user that systemd creates, so no `useradd`) and `StateDirectory=indiemesh`, data in `/var/lib/indiemesh`; it needs root and says so. The command line of such a node is used with `sudo indiemesh --data-dir /var/lib/indiemesh status`, because the control token is private to that user. The user unit only sets `NoNewPrivileges` and the address family limit, because sandbox options in user units fail on systems without unprivileged namespaces. The unit is hardened (`NoNewPrivileges`, `ProtectSystem=strict`, `PrivateTmp`, only its data folder writable). `uninstall` stops, disables and removes the unit, and never deletes the data or the identity.
- **Windows:** `indiemesh service install` registers a Windows service (Service Control Manager) that runs `indiemesh run --service`, start type automatic, account `LocalService`, with its data in `%ProgramData%\IndieMesh`. It needs administrator rights and says so. The program implements the service entry point and the stop control. `uninstall` stops and removes it; data and identity stay.
- A service never opens a window and never needs a login. The control channel is the same; the token file ([Local Control Channel](#local-control-channel)) is readable by the user who administers it.
- The window offers "Run in the background" as one switch in the settings ([Simple Mode and Expert Mode](#simple-mode-and-expert-mode)) that calls the same install and uninstall.

### 6. Where data lives

| Mode | Linux | Windows |
| --- | --- | --- |
| User session | `$XDG_DATA_HOME/indiemesh`, else `~/.local/share/indiemesh` | `%APPDATA%\IndieMesh` |
| System service | `/var/lib/indiemesh` | `%ProgramData%\IndieMesh` |

Files: `identity.key` (the recovery code in text form, [Identity Backup and Recovery](IM-Identity.md#identity-backup-and-recovery)), `state.bin` ([Simple Mode and Expert Mode](#simple-mode-and-expert-mode) saved state), `control.token` and `control.port` ([Local Control Channel](#local-control-channel)). On Linux the folder is mode 0700 and the files 0600. **Identity protection.** In the person's own data folder the identity is kept in the secret store of the system and not in `identity.key`: on Windows as `identity.dpapi`, sealed with DPAPI for the Windows account (useless to another account or computer); on Linux in the Secret Service (GNOME Keyring, KWallet) through `secret-tool`, the secret passed on standard input and never in an argument. An existing `identity.key` moves in on the next start and is removed only after it was read back. The marker file `identity.vault` records that the identity lives there: a store that does not answer then stops the start with an error and never leads to a new identity. If there is no secret store (no `secret-tool`, a service without a session, macOS in version 1) the file `identity.key` is used as before. A folder chosen with `--data-dir` or `INDIEMESH_DIR`, a system service, and `INDIEMESH_IDENTITY=file` always use the file. The recovery code ([Identity Backup and Recovery](IM-Identity.md#identity-backup-and-recovery)) stays the way to restore after the store is lost. Not verified on real systems: the DPAPI path (cross-checked only) and `secret-tool` (tested against a fake).

### 7. Network

The daemon listens on a TCP and a UDP port on all interfaces (default 47474, otherwise a free port, saved in `net.conf`), accepts every node that connects (the network is open, [Open Network Principles](IM-Architecture.md#open-network-principles)) and dials addresses the user gives (`indiemesh connect host:port`, `udp:host:port`). Addresses that worked are remembered (`known.txt`, at most 16) and tried again every 30 seconds while the node has no peer. Neighbours are found by beacons ([Scope Review and Refocus](IM-Architecture.md#scope-review-and-refocus) section 5, `im-discovery::beacon`): every 5 seconds (every 60 once four neighbours are known) the node sends twelve octets to the broadcast address of every IPv4 interface on UDP port 47475, and reads those of others. A beacon carries no identity, only capability bits and the ports; the node connects over UDP to one heard endpoint every 2 seconds while it has fewer than 8 neighbours, and the handshake tells who is there. There is nothing to switch on or off, and nothing that shows the identity to bystanders. `indiemesh nearby` lists direct neighbours that are not contacts yet. The first start may trigger the system firewall prompt on Windows; the window explains it in one sentence beforehand. Relaying is on by default; the internet bridge server ([Application gateway](IM-Applications.md#application-gateway)) is an expert setting. The commands `expose NAME HOST:PORT` and `dial ADDRESS NAME PORT` ([Programs on the Mesh (an offline internet)](IM-Applications.md#programs-on-the-mesh-an-offline-internet) section 7) offer a local service on the mesh and make a remote one appear on a local port.

### 8. Release (Versions and Releases)

Archives per platform: `indiemesh` (and `indiemesh-gui` once it exists), `VERSION`, `LICENSE`, the Qt license texts. Later: Windows installer (MSI, with the service and the firewall rule), `.deb`, AppImage. Signing certificates are held by the maintainer, never by CI.

### 9. Testing

- The control protocol and the commands are tested without a display, on all three CI hosts.
- Service files and unit text are generated by functions with tests; the real install is tested in a container on Linux (systemd user unit written, enabled, removed) and by hand on Windows.
- The Qt window is built on Linux and Windows hosts in CI and run offscreen (`QT_QPA_PLATFORM=offscreen`) with screenshots of every screen in both languages.
- The usability test of [Simple Mode and Expert Mode](#simple-mode-and-expert-mode) is repeated on Windows and on Linux.

### 10. Plan

See todo section J.


## Local Control Channel



How the window, the command line and other local programs talk to the daemon. It is not a network protocol: it never leaves the machine.

### 1. Transport and access

- The daemon listens on `127.0.0.1` on a port it chooses and writes to `control.port` (decimal, one line). It never binds another address.
- It writes a random 32 octet token as 64 hexadecimal characters to `control.token` (mode 0600 on Linux, inside the user's or the service's data folder on Windows). Every request starts with the token; a request with a wrong token is closed without an answer.
- One request per connection: the client connects, sends one line, reads the answer until the daemon closes the connection. The daemon answers within one second or closes. Lines are at most 4096 octets.

### 2. Requests

A request is a line of fields separated by TAB (`0x09`), ending in LF: the token, the command, the arguments. Arguments contain no TAB, LF or CR; names with control characters are refused (`simple.error.name`).

| Command | Arguments | Answer |
| --- | --- | --- |
| `version` | | `ok` TAB core version |
| `home` | | `ok`, then lines, see below |
| `add` | address, name | note |
| `block`, `unblock`, `remove` | address | note |
| `connect` | `host:port` (TCP) or `udp:host:port` | note |
| `expose` | service name, loopback `host:port` | note ([Programs on the Mesh (an offline internet)](IM-Applications.md#programs-on-the-mesh-an-offline-internet) section 7) |
| `dial` | address, service name, local port | note ([Programs on the Mesh (an offline internet)](IM-Applications.md#programs-on-the-mesh-an-offline-internet) section 7) |
| `relay` | `0` or `1` | `ok` |
| `nearby` | | `ok`, then `nearby<TAB>address` lines (direct neighbours that are not contacts) |
| `connect` | host:port | note |
| `recovery-code` | | `ok` TAB code |
| `backup-later` | | `ok` |
| `backup-done` | | note |
| `settings` | bridge `0` or `1`, expert `0` or `1` | `ok` |
| `quit` | | `ok`, then the daemon stops (refused when run as a service) |

### 3. Answers

The first line starts with `ok` or `err`. A **note** is `ok` or `err`, then TAB, a text key from `i18n/*.json` and, for each placeholder, TAB `name=value`. The client turns the key into text, so the daemon sends no language.

`home` answers:

```
ok
status<TAB>simple.status.nearby
address<TAB><address>.indie
backup<TAB>1
bridge<TAB>0
expert<TAB>0
contact<TAB><name><TAB><address>.indie<TAB><flags>
...
```

`flags` is a number: 1 blocked, 2 online. The answer ends when the connection closes.

### 4. Errors

An unknown command is `err` TAB `simple.error.retry`. A request that is too long, not UTF-8 or without a valid token is closed without an answer.


## Android Simple Mode App



How the Android app gets the simple screens of [Simple Mode and Expert Mode](#simple-mode-and-expert-mode) (todo G4 to G6) without a second implementation of the logic.

### 1. Principle

The simple mode has one implementation, the Rust facade `im-app::easy` with its model (`im-desktop::model`, `control`). The Android app is a thin renderer, like the Qt window: it holds no protocol or state logic, only screens. All texts come from `i18n/*.json` through the generated `res/values*/strings.xml` (`tools/strings.py android`); no sentence is written in Java.

### 2. Steps

1. **Core split (done).** The parts of `im-desktop` that do not touch the operating system (`model`, `text`, `store` without the vault, the command handler of `control`) are in the crate `im-simple` (`text`, `store`, `vault`, `model` and `command`, the one line commands with the `Dialer` trait for the network side) that desktop and Android both use. `im-desktop` keeps the control socket, the network glue, the service and the command line; its behaviour and tests are unchanged.
2. **Bridge (done).** `im-mobile` (feature `ffi`) gets `im_simple_open(dir, lang)`, `im_simple_request(line, out, len)` and `im_simple_tick(ms)`, the same one line commands and answers as [Local Control Channel](#local-control-channel) (`ok` or `err` plus catalogue keys). The C bridge and `NativeBridge.java` pass them through. Added `im_simple_close`; the answer buffer is `IM_SIMPLE_ANSWER_MAX` (16384). The node is one per process and holds the network glue of `im-desktop` (`Net`, listening on the default port), so the Android build links `im-desktop` as a library; on Android the secret-tool vault is off, the Keystore step comes with step 6. Tests: the C ABI in Rust, as for the other `im_mobile_*` functions, and the Android target compiles (`cargo check --target aarch64-linux-android`).
3. **Links (done differently).** The existing Android pieces keep their job: `NearbyDiscovery` finds people and hands their address to the bridge, `NodeService` keeps the node alive in the background. The simple node finds neighbours itself with beacons ([Scope Review and Refocus](IM-Architecture.md#scope-review-and-refocus) section 5), so `SimpleHost` holds a Wi-Fi multicast lock while it ticks, and the switch "keep running in the background" starts `SimpleService`, a foreground service with a notification that keeps the process (and so the node) alive. `NearbyDiscovery` and `NodeService` stay with the expert screen.
4. **Screens (first version written, built only by CI)** as plain `Activity` views (no new libraries): welcome, home (status line, own address as text and QR code, contacts), add contact (paste, scan, people nearby), contact, backup (recovery code, share to a password manager or a note, "later"), restore, settings with the three switches. The current test form stays as the expert screen (G5), opened from settings after a confirmation.
5. **Backup reminder** (G6): the facade already decides when to offer it; the app only shows the answer of the `home` request.
6. **Key storage.** The recovery code is kept in the app's private storage, protected by the Android Keystore (an AES key that never leaves the device). Android backups of the app are switched off, so the identity is never uploaded by the system; the recovery code is the way back.

### 3. Checks

Every step ends with a green `CI` (the Android job builds the APKs and runs the emulator smoke test). Screens are not verified by people until the usability test (G7).

### 4. Limits

`SimpleActivity` is the launcher and draws welcome, restore (`im_simple_restore`, before the node opens), home, add, contact, backup and settings from the answers of the node and the catalogue; `MainActivity` is the expert screen, opened after the confirmation. Not yet: the QR code, scanning, the Keystore wrapping of the recovery code, screenshots in CI.

Written without an Android toolchain at hand: the first real feedback is the CI run, then a device. QR scanning needs the camera permission and a decoder; if no small enough library is acceptable, the first version only shows the QR code and takes pasted text.
