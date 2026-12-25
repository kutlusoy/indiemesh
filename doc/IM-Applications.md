# Applications, programs and the gateway

How programs use the mesh: the interface, channels, service records, topics, the local bridge, names, deferred delivery and the gateway to the internet. IndieMesh is an **offline internet**: a parallel network that carries any program (chat, files, web pages, databases, mail, shared logs, blockchain nodes, anything that speaks TCP or messages), with the internet as an optional extra when some participant has it. A person installs it, the device joins the mesh and becomes a router and relay by itself; if it has internet it can serve its peers as a gateway; if everybody is offline the mesh is a closed network that keeps working.

Reference implementation: `crates/im-app` (`Node`, `bridge`, `names`, `mail`, `gateway`, `socks`), `crates/im-capi` (C ABI, header `crates/im-capi/include/indiemesh.h`).

Contents: [1 Interface and addresses](#1-interface-and-addresses); [2 Sessions and channels](#2-sessions-and-channels); [3 Programs on the mesh](#3-programs-on-the-mesh); [4 Gateway](#4-gateway); [5 Local access and security](#5-local-access-and-security); [6 Status and open points](#6-status-and-open-points).

## 1. Interface and addresses

An application never touches links, routes or keys. It talks to a local node through a small bounded interface and names peers by identity. The same interface is offered in process (Rust), through a local daemon (many programs, one node) and through a C ABI. Nothing in it needs an authority, server or name registry ([IM-Architecture](IM-Architecture.md#2-principles)).

**Addresses.** An endpoint is an identity plus a service:

| Part | Size | Meaning |
| --- | --- | --- |
| Identity | 38 octets | Who ([IM-Identity](IM-Identity.md#1-identity)); the routing handle is the 16 octet destination identifier derived from it |
| Service | 16 octets | What: the first 16 octets of SHA-256 over `IndieMesh/IM-0037/v1/service:` and the service name, for example `chat/1` |

Identities are free self-certifying keys (the model of Tor onion services and I2P destinations, without their anonymity). A node has one default identity; a program may use its own so that a chat account or a chain node has its own address. Programs never get the private key; the node signs for them. Service names are free text; a collision between unrelated programs only causes a refused open, never a security failure, because the peer authenticates itself and the program decides what it accepts. There are no global readable names (a registry would be an authority); section 3.4 covers local petnames. Text forms (`[service.]<address>.indie`, `indiemesh:<address>`) are in [IM-Identity](IM-Identity.md#2-address).

**Services.** Datagram (unreliable, unordered, at most the path MTU), Message (reliable bounded messages with acknowledgement and duplicate suppression), Stream (reliable ordered bytes with credit flow control, built on Message) and Topic (publish and subscribe, section 3.2). A node may omit services it cannot support (constrained devices may offer only datagram and message); `node_open` reports the capabilities. All sizes, queues, channel counts and timeouts are bounded and visible; nothing blocks without a timeout and a full queue returns an error.

**Operations.** `node_open/close`, `identity_default`, `identity_create(app)`, `listen(service, mode)`, `connect(identity, service, mode)`, `send/receive(channel)`, `datagram_send`, `close/reset`, `subscribe/publish/validate`, `poll(events, timeout)`, `status()`. Events are delivered by polling or one wake-up handle, so microcontrollers and restricted platforms can use it. Errors are small integer codes (bounded queue, rejected, unreachable, permission denied, timeout, closed); no error text carries addresses or key material.

## 2. Sessions and channels

One end to end session exists per pair of identities, whatever the number of channels and paths. It uses the open handshake ([IM-Links](IM-Links.md#2-open-handshake)) carried in routed frames ([IM-Routing](IM-Routing.md#5-forwarding)); relays see ciphertext only. The node learns the remote identity during the handshake and the program decides whether to accept it for its service. Sessions are created on demand by the first channel and closed after an idle timeout; a program may ask for a keep-alive.

Programs talk to services through channels multiplexed inside the session. A channel frame is the plaintext of an end to end record:

| Field | Size | Meaning |
| --- | --- | --- |
| Type | 1 | OPEN 1, ACCEPT 2, REJECT 3, DATA 4, CREDIT 5, FIN 6, RESET 7, DATAGRAM 8, ROUTE 9 (routing frames between neighbours), PEERS 10 (address book between neighbours, channel 0) |
| Channel | 4 | Chosen by the opener: odd for the endpoint with the smaller identifier (byte-wise), even for the other, so both open channels without collisions. Zero is for datagrams, ROUTE and PEERS |
| Body | variable | OPEN: service (16) and mode; REJECT: reason; CREDIT: more bytes the sender may transmit; DATA, DATAGRAM, ROUTE, PEERS: payload |

Rules:

1. A receiver bounds open channels per session and per service; beyond it OPEN gets REJECT.
2. A stream sender never exceeds the granted credit; credit is the only flow control, so a slow program stalls only its channel.
3. DATA and FIN are ordered within a channel; loss recovery is below the channel layer ([IM-Links](IM-Links.md#3-records)). DATAGRAM carries the service id, needs no channel and is never retransmitted.
4. RESET aborts one channel. A malformed frame, an OPEN with a wrong channel number or credit beyond the window closes the session; data beyond the window resets only that channel. FIN ends one direction; a channel is removed when both finished and the end was read.
5. The node delivers an OPEN with the authenticated remote identity; the program accepts or rejects; nothing is delivered before.

Decoding is strict: an unknown kind, mode or reason ends the channel or session, and senders never use undefined codes. New kinds need a new suite version ([IM-Releases](IM-Releases.md#4-wire-format-freeze)).

## 3. Programs on the mesh

**Scenario.** Ten participants run a blockchain node next to IndieMesh; one (G) has internet and is linked only to H, who is linked to the rest. Everyone relays. G learns the newest block from the internet and the others get the tip and blocks over the mesh across H, with no internet; if G goes offline they keep exchanging what they have. The main case is the mesh-only case: any participant with the best chain is a source. A chain node can use the mesh in two ways: **mesh peers** (preferred; `.indie` addresses, one copy per hop) or **through a gateway** (ordinary internet peers over the SOCKS5 proxy). Nothing in the design is specific to chains.

**What the mesh offers for it.** A tip (a few dozen octets) goes out as a small signed topic message, one copy per link, so it fits a LoRa frame; nodes that see a higher tip fetch the missing blocks over a session channel across any number of hops, also over a radio hop (the session record follows the path MTU). Radio is slow (LoRa 0.3 to 12 kbit/s): the routing cost prefers fast links for bulk, a radio-only mesh suits tips, headers, transactions and small blocks, and the program should fetch headers first and spread blocks over several providers. Small control messages get priority within each link's airtime budget ([IM-Radio](IM-Radio.md#5-airtime-and-routing)). Sources are found by service records, not configured.

| Use | Built from |
| --- | --- |
| Website or web app hosted by a participant | local bridge (`expose` the server, `dial` it) plus names |
| File sharing, backups | sessions and channels, service records to find providers |
| Chat, group chat, shared logs | chat (3.6): channels, sessions and topics |
| Mail for people who are offline | deferred delivery (3.5) |
| Any existing TCP program | local bridge, no change to the program |
| The internet, when a gateway exists | SOCKS5 through a gateway (section 4) |

### 3.1 Service records (frame kind 4)

Frame: header (kind 4, hop limit, two zero octets), version 2, kind 4, identity (38), sequence (4), lifetime in seconds (2), count (1, at most 4), `count` service ids (16 each), Ed25519 signature (64) over `IndieMesh/IM-0051/v1/services:` and the fields from version to the last id, then the hops travelled (1, unsigned). With two services it is 160 octets: it fits 172 octet links and refuses smaller ones; the routing announcement is separate and always fits.

A receiver checks in order, before any signature work: not its own identity, hop limit and lifetime valid, a route to the identity exists (the directory cannot grow with identities not on the mesh), the sequence is newer and not earlier than the minimum announcement interval after the stored one, a free slot exists (512 records on a host, 32 lite, none kept or forwarded when zero). Then the signature is verified against the verification budget, the record is stored until its lifetime ends and, with forwarding on, passed on with a lower hop limit. The owner publishes every three announcement intervals and after a change; an empty list withdraws it. Only hashes are announced: a name can be tested but not listed. `Node::offer_services`, `Node::providers` (nearest first by route metric, each dialable by its identity), C `im_node_offer_services`, `im_node_providers`.

### 3.2 Topics (frame kind 5)

One-to-many delivery without a server. A topic id is the first 16 octets of SHA-256 over `IndieMesh/IM-0051/v1/topic-id:` and the name. Frame: header (kind 5, hop limit, two zero octets), version 2, kind 5, publisher identity (38), topic id (16), sequence (4), payload length (1, at most 40), payload, Ed25519 signature (64) over `IndieMesh/IM-0051/v1/topic:` and everything from version to payload; the hop limit is the only unsigned field. A 40 octet payload gives a 170 octet frame that fits the 172 octet radio link; bulk data goes over channels.

Receiver, in order: drop own messages and hop limit zero; drop a message whose id (first 16 octets of its signature) was seen; spend verification credit and verify (a forged copy never enters the cache); remember the id in a bounded cache (4096 host, 256 lite); if subscribed, run the program's check and deliver; then, with forwarding on and hops left, pass on to at most `topic_fanout` other neighbours (32 host, 8 lite, random subset) through the router's per-neighbour queues. Relays pass topics they did not subscribe to, so a radio-only chain in the middle needs no program software. Limits: flooding with duplicate suppression, not a tree; no lazy gossip yet (a node that missed one hears the next, completeness is fetched over a channel); old messages can be replayed after the cache forgot them, so the sequence lets the program discard what it saw. `Node::subscribe`, `set_topic_check`, `publish`, `Event::Topic`; C `im_node_subscribe`, `im_node_publish`, `IM_EVENT_TOPIC`.

### 3.3 Local bridge

`im_app::bridge::Expose` listens on a mesh service name and, for every stream channel a remote opens, connects to a local TCP address and relays both ways with the channel's flow control (64 KiB buffers, half close passed on, idle connections end after ten minutes, at most 64 connections, an admit callback per remote identity). `Dial` binds a loopback port and opens a stream channel to one remote identity's service for every connection. The remote is authenticated by the session, so a program behind `dial` talks to the identity it named and nobody else; the bridge adds no encryption of its own.

In the daemon: `indiemesh expose NAME HOST:PORT` and `indiemesh dial ADDRESS NAME PORT` ([IM-Clients](IM-Clients.md#3-control-channel)). `expose` accepts only a loopback target, so a node never becomes a proxy into its local network, keeps at most four services, lists them with `offer_services` and accepts routed sessions from anyone. `dial` takes a local port other than zero, connects over the mesh (a routed session when the identity is no direct peer, retried every five seconds) and also accepts a contact's petname instead of the address. A chain node, database or web server therefore runs unchanged on both sides.

**Proxy for other programs.** `indiemesh socks PORT` (or the expert page) starts a SOCKS5 proxy on `127.0.0.1:PORT` (loopback only, no authentication, CONNECT only; 0 turns it off; the port is kept in the data folder). A program that is set to use it reaches a service of a person on the mesh by the host name `SERVICE.ADDRESS.indie`, for example `mysql.xxxx.indie`; `ADDRESS` is the one label of the person's address, and a slash in the service name is written as two hyphens (`db--1` is `db/1`). The port the program asks for is ignored, the proxy opens a stream channel to that service of that identity (a routed session when the person is no direct neighbour, retried every five seconds, given up after 30). The answer to the program comes when the other side accepted or refused the channel (`not allowed` when the service does not serve this identity, `host unreachable` when it does not exist or nobody answers). The program must let the proxy resolve names (`socks5h`, "remote DNS"), otherwise it asks its own resolver for a name that does not exist. Other host names go to an application gateway ([4](#4-gateway)) when the proxy knows one; the daemon does not look for gateways yet, so these requests are answered with "network unreachable". Examples: `curl --socks5-hostname 127.0.0.1:1080 http://web.xxxx.indie/`; for a database client, set its proxy or use `dial`, which needs no proxy support in the program.

**Service list (expert mode).** The daemon keeps the offered services as a saved list (`services.txt` in the data folder, at most 16 entries): display name, address and port of the program, name on the mesh, who may use it and on or off. A change takes effect at once, without a restart: an enabled entry is an `Expose`, a disabled or removed one stops listening. The first four enabled entries are published in the service record (the record has room for four); the others are reached by name with `dial`. **Who may use it** is chosen per entry: *contacts* (the default: only identities the user added and did not block; the set is refreshed every five seconds) or *everybody*. A service for everybody may only point at this device (127.0.0.1), as before; a service for contacts may point at another address, for example a NAS in the home network, so the node then is a proxy into that network for the user's contacts and for nobody else. Saving checks the target with a short connect and says "saved, the program does not answer" when it is down, but keeps the entry. The command `expose` creates an entry for everybody on a loopback target, as it always did, and is saved now.

### 3.4 Names

Addresses are self-authenticating and unreadable; people need readable names, with no registry. Local first: each person keeps a **petname list** (their labels, as in the contacts of the simple mode), and services may publish a human chosen name signed by their identity, which others take as a suggestion, never truth.

`im_app::names`: a **claim** is a signed statement: version, name (1 to 32 octets UTF-8, no control characters, no blanks at the ends), identity (38), Ed25519 signature (64) over `IndieMesh/IM-0051/v1/name:`, the identity and the name; decoding is strict. A node that wants to be named runs a `NameServer` that answers a stream channel on `indiemesh/name/1` with its claim (and refuses everybody when it has none). `NameQuery` asks one connected peer and accepts only a claim naming the peer asked. `Suggestions` keeps at most N claims, one per identity; `find(name)` returns every identity that suggested it, and more than one means the name is ambiguous and a screen shows the addresses. Suggestions grant nothing. Claims are not shown in the simple mode yet. A shared name system on top is a later separate design and must not become a point of control.

### 3.5 Deferred delivery

Who stores messages for an offline receiver, for how long, under which quotas, with no privileged class? Nobody has to, anybody may.

**Sealing.** `im_session::sealed::seal(sender, recipient, payload)` is one message of `Noise_X_25519_ChaChaPoly_SHA256` with the prologue `IndieMesh/IM-0051/v1/sealed`. The static keys are the X25519 forms of the Ed25519 identities (`PeerId::x25519_public`, `IdentityKey::x25519_secret`). The plaintext is the sender's 38 octet identity and the payload; `open` returns the sender only if that identity is the one whose static key authenticated the message. Overhead 134 octets. Only the recipient can read it and the sender is authenticated. No forward secrecy against a later loss of the recipient's key, no deniability, and a leaked sender key lets an attacker send to that sender's recipients as the sender. Using one key for signing and Diffie-Hellman is the choice the dependency's documentation warns about; it is made so the identity stays the only key a person keeps. It needs a cryptographic review before the wire freeze.

**Mailbox.** `im_app::mail::MailServer` is an ordinary feature an operator turns on. On a stream channel to `indiemesh/mail/1`: `PUT` (recipient routing id, lifetime, length, sealed message; one status octet back), `GET` (lists the messages of the authenticated asker only) and `ACK` (count; only then deleted, so a lost connection means they arrive again and receivers tolerate duplicates). Default quotas: 8 MiB total, 64 messages per recipient, 64 per sender, 1100 octets per message, seven days at most, 32 sessions; the same sealed message stored twice counts once; every refusal names its reason. A mailbox offers itself like any service, so senders find mailboxes with `providers` and may store the same message in several. A mailbox learns the recipient's routing id, the sender's identity, size and time, not the content; it can drop or delay messages, so senders who care use several. Delivery to an online peer never needs one. Not built: a daemon command and screen, automatic mailbox choice, sender retries, padding.

### 3.6 Chat

A small chat program on top of what exists, with no server, no account and no new protocol layer. Two parts: **direct chat** with a contact and **rooms**, temporary rooms joined by an invite. Modelled on what works in offline chat programs such as [Bitchat](https://github.com/permissionlesstech/bitchat/blob/main/WHITEPAPER.md) (channels with a shared secret, messages kept in memory by default, store and forward for people who are away, Noise sessions between peers), with three differences: the secret of a room is random and travels in the invite (a password can be guessed), nobody owns a room, and offline delivery reuses the mailboxes of 3.5.

**Direct chat.** The service `indiemesh/chat/1`. A message is a record: version 1, kind 1 (text), message id (8 random octets), time of the sender in milliseconds (a hint, shown as sent), text (UTF-8, at most 900 octets so that the sealed form fits a mailbox message). It goes over a Message channel (reliable, bounded, acknowledged, duplicates dropped) on the session to the contact, direct or routed ([IM-Routing](IM-Routing.md)); the acknowledgement is "delivered". There are no read receipts and no typing indicators. A node serves the service only to **contacts** (decided: strangers are refused, there is no request list) (the trust store grants `Caps::MESSAGE` to people the user added); everybody else is refused without an answer. Strangers write only after being added, which is one step on the Add screen. When the contact is not connected the message waits in a bounded outbox (64 messages, 7 days) and goes out when the session is up; after ten minutes it is also sealed and deposited at a mailbox found with `providers` (3.5), so the person gets it when they come online anywhere. History: the last 500 messages per contact in the data folder, sealed with the same key as the identity where the platform has one, cleared per chat with one action.

**Ping.** A contact can be pinged: chat record kind 3, version 1, message id (8) and time (8), 18 octets, acknowledged like a text. It carries no text; the log shows it as a bell entry and it counts as unread, so it alerts like a message. A sender pings a contact at most every 10 seconds, a receiver drops pings of one contact that come closer than 10 seconds (and still acknowledges them), so a ping cannot be used to flood. A ping that has not got out is not saved over a restart. On Android the background service plays the sound of an alert notification when the number of unread messages grows (a text, a ping); it does not play for the first count after the service starts. Not built: muting a contact or a room, a different sound per contact, pings in rooms.

**Rooms.** A room is a random room id (16 octets) and a random room key (32 octets). The **invite** is a link, also as QR code: `indiemesh-room:` and the base32 of version 1, room id, key, end time (minutes since 2026-01-01, 4 octets) and a name of at most 16 octets; at most 126 characters (69 octets), so it fits the QR code of `im-simple`. Whoever holds the invite can join, read and write; nobody can be removed, so a leaked invite means a new room. Rooms are **temporary**: the creator picks the lifetime (1 hour to 7 days, default 24 hours), every member drops the room, its members and its messages at the end time, and a member may leave earlier. History stays in memory only and is not synchronised; a late joiner sees what is said after joining. Size: at most 16 members, soft.

How it works without a server: the room topic (a topic id from the room id) carries only **presence**. A member publishes every 60 seconds (jittered) a topic message whose 16 octet payload is a keyed tag over the room id, the publisher and the sequence (`HMAC-SHA256`, key the room key, label `IndieMesh/IM-0052/v1/room-presence:`); the signed topic frame already names the publisher, and the tag shows that the publisher knows the key, so strangers cannot fake members and relays cannot read anything. A member who hears a valid presence from a member it has no session with dials a routed session to it if its own peer id is the smaller one (so only one side dials), opens a Message channel to `indiemesh/room/1` and sends a join record with a tag over both identities and the room id; the other side checks it with the room key. Messages then go to every member over these sessions (up to 15 copies), each carrying the room id, the sender's message id and the text (at most 900 octets); the end-to-end session encrypts and authenticates, so every message has an authentic author, shown by the nick of 3.4 or the short form ([IM-Identity](IM-Identity.md#2-address)). The creator's CLOSE record ends the room for everybody who receives it; it is only a courtesy, the end time decides. Muting a member is local.

**Privacy and limits.** Relays see the topic id (a hash of the room id, unlinkable without the id), presence volume and the routed sessions between members (source, destination, volume, as always: [IM-Anonymity](IM-Anonymity.md)). No forward secrecy for the room key; the sessions have it. A room key in the invite is only as private as the place the invite was sent to. No moderation by design: block and mute are local. Rooms over a radio link are possible for presence (40 octets) and short messages; long messages need a link that carries them.

**Clients.** The daemon holds the chats; clients ask over the control channel (IM-Clients): `chat-send ADDRESS TEXT`, `chat-log ADDRESS SINCE` (messages with a counter above SINCE), `chats` (with unread counts), `room-new NAME HOURS` (answers with the invite), `room-join INVITE`, `room-send ID TEXT`, `room-log ID SINCE`, `rooms`, `room-leave ID`. Android shows a Chat screen from the contact and a Rooms entry on Home (create, join by paste or scan, share the invite as link or QR). The desktop opens every conversation in its **own window** (double click on a contact or a room), each polling `chat-log` or `room-log`.

**Built (C3).** `im_app::room`: `Invite::link` and `parse` (strict, canonical base32, at most 126 characters), presence tag `HMAC-SHA256(key, label, room id, publisher)` cut to 16 octets (no sequence: the signed frame names the publisher, a replay only repeats a true member), join and joined tags over room id, opener and acceptor, `Rooms::{create, join, leave, send, log, read, list, save, restore, poll}`. The member with the smaller identity opens the routed session (if none), the channel and the join; the other side answers and accepts only from a smaller identity. A member who hears a new face publishes its presence at once, otherwise every 45 to 60 seconds. Records: JOIN, JOINED (version, kind, room id, tag) and MSG (version, kind, room id, message id, time, length, text). Rooms are kept as invites in the saved state and dropped at their end; texts are in memory only (200 per room). Tested over two nodes, with a wrong key and over a relay that is no member. Not built: the creator's CLOSE record, a member limit, mute.

**Steps.** C1 `im-app::chat` (done: records, strict decoding, outbox, history, save and restore, contacts only, tested over two nodes; wired into `Easy`, the saved state and the control channel commands; C5 and C6 done in a first form: a conversation screen on Android, one window per contact on the desktop, `indiemesh chat`); C2 deposit at a mailbox for offline contacts; C3 rooms (done, see Built); C4 control channel commands and the command line (`indiemesh chat`, `indiemesh room`); C5 Android screens; C6 Qt windows; C7 vectors for the records, the invite and the tags (done: [IM-Vectors](IM-Vectors.md#chat-and-rooms), checked by `tools/conformance/check.py`). Labels `IndieMesh/IM-0052/v1/...` are reserved for it.

**Open for the owner.** Whether direct history should be kept at all by default. The default room lifetime. Whether a room may also have a fixed creator who can close it for everybody (as above, a courtesy) or none.

### 3.7 Files and pictures in chat

Core built (F1), the rest planned. Text chat (3.6) stays text; a file or a picture is a separate transfer between two contacts, shown as one entry in the conversation (a thumbnail for a picture, name and size for another file). Rooms carry files too (F7 below).

**Transfer.** The service `indiemesh/file/1`, one Stream channel per file over the session to the contact (direct or routed, never a mailbox). Contacts only, like chat (`Caps::MESSAGE`); strangers are refused. The sender opens the channel and writes an OFFER: version 1, kind 1, file id (8 random octets), size (4 octets), SHA-256 of the content (32), name length (1) and name (UTF-8, at most 64 octets, no path separator, no control character). The receiver answers ACCEPT (kind 2: id, offset it already has, so an interrupted transfer resumes) or REFUSE (kind 3: id). After ACCEPT the sender streams the rest of the bytes; the receiver checks size and SHA-256 and answers DONE (kind 4: id) or REFUSE, which is what "delivered" means. A wrong hash or a wrong size discards the file. Nothing is trusted from the offer: the name is only shown, never used as a path.

**Limits and consent.** At most 16 MiB per file, 8 files in flight, 256 MiB of received and sent files kept (oldest first; clearing a chat deletes its files). A **picture** of at most 4 MiB is accepted automatically; every other file waits for a tap on Accept, so a contact cannot fill the phone or hand over something unasked. A link that carries only small datagrams (a radio link, path MTU under 1000 octets) refuses files unless the user chose to send anyway; a routed session over a radio hop is slow and costs airtime. A file for a contact who is away waits in the outbox like a text (seven days) and starts when the session is up.

**Privacy.** The app offers to **shrink a picture before sending** (long side 1280 pixels, re-encoded as JPEG, which also drops the location and camera data of the metadata); on by default for pictures, off for other files. Files are stored in the data directory under the file id, never under the sent name, and are never opened or executed by the program; the user opens or saves them with the system's own viewer or save dialog. Pictures are decoded only by the platform's decoder (Android `BitmapFactory`, Qt `QImage`), never by IndieMesh code, and only after the hash matched. Relays see only the volume of the routed session, as always ([IM-Anonymity](IM-Anonymity.md)).

**Clients.** Commands `file-send ADDRESS PATH [shrink]` (the client puts the file where the node can read it: on Android it copies it into the app's cache first), `file-accept ID`, `file-refuse ID`, `file-save ID PATH` (copies a received file out). `chat-log` lines gain a kind: a `file` line with counter, flags, time, file id, size, state (waiting, sending or receiving with percent, done, refused, failed) and name. Android: an attach button next to the input (system file picker, and the camera later), a progress bar in the entry, tap to open or save. Qt: drag and drop onto the chat window and a button.

**Built (F1).** `im_app::file`: `Files::{send, accept, refuse, remove, list, info, stored_path, poll}`, strict OFFER and reply records, the limits above, hash check before a file counts as received, resume from the offset after a lost channel or session (up to five new tries, 15 seconds apart), files kept under their id in the given directory. Tested over two nodes: a picture without a tap, a file after a tap, refusal, a stranger, resume after a reset, name and offer checks, limits. Also fixed in the node: frames that were already on their way for a channel this side had just reset (credit, data, finish) closed the whole session; the last 16 reset channels per peer are now tolerated.

**Built (F2).** `Easy::{set_file_dir, file_send, file_accept, file_refuse, file_remove, file_list, file_path}`; a host that has a data directory turns files on with `set_file_dir`. The list of transfers is a last section `F` of the saved state (after the shared secrets), finished files stay in the directory under their id, an unfinished transfer continues after a restart, a missing file drops its entry; clearing a chat deletes its files; refused and failed transfers take no room and are not saved. Error text `simple.error.file`. Clients merge the file list with `chat_log` by time.

**Built (F3).** The commands of [IM-Clients](IM-Clients.md) (`file-send`, `file-accept`, `file-refuse`, `file-remove`, `file-save`, `files`) and the command line (`send`, `files`, `accept`, `refuse`, `save`). The desktop daemon (control channel, so the Qt window) and the Android app reach them through the same command handler; only their screens are missing (F4, F5).

**Built (F4).** Android: the "+" button, shrinking, file cards, accept, decline, open, save, preview (see [IM-Clients](IM-Clients.md)). Only compiled by CI; not yet seen on a device.

**Built (F5).** Qt: "+", drag and drop, list with accept, decline and save.

**Built (F6).** Pinned octets for the service identifier, OFFER, ACCEPT and DONE ([IM-Vectors](IM-Vectors.md#chat-and-rooms)), checked by an independent Python implementation in `tools/conformance/check.py`; the decoders for OFFER, replies and ids are in the fuzz target `app_records`.

**Rooms (F7, design).** Owner: pictures and files in rooms work like in a chat. A room has no contacts, only people who hold the key, so the transfer is a **push to the members** over the same service, with a proof instead of the contact rule. Decisions:
- *Recipients.* The sender offers the file to every member heard in the last 200 seconds (at most 8), each over the session the room already has with that member. Members who are away miss it, as they miss texts: a room is live, nothing is stored for them. The sender sees one card with the number of members who have it.
- *Offer.* A second offer kind, ROOM OFFER (kind 5): the OFFER fields plus the room id (16) and a proof (16), the first 16 octets of HMAC-SHA-256 under the key of the room over `file`, room id, the identity of the sender, the file id and the SHA-256 of the content. A receiver that is no contact accepts the offer only when the proof is valid for a room it has joined; a contact's ordinary rules stay as they are. The proof binds the offer to the sender and the content, so a stolen offer cannot be reused by somebody else or for another file.
- *Consent and limits.* The same as for contacts: a picture of at most 4 MiB is accepted at once, other files wait for a tap. In a room the largest file is 4 MiB (rooms are for quick sharing, a bigger file goes to a contact), 8 recipients per file, and up to 32 transfers in flight (8 for a contact chat).
- *Storage.* One stored copy per sent file, shared by its transfers; the saved list records which room a transfer belongs to (list version 3) so that the room shows it among its messages by time, with the author's name.
- *Not in F7.* Resume for members who return later, a room that stores files for the absent, a file bigger than 4 MiB.

**Steps.** F1 `im_app::file` (done, see above; a lossy link test is still open). F2 chat integration (done): the file list per contact, the saved state, resume after restart, clearing, the storage cap. F3 control channel commands and the command line. F4 Android: picker, shrinking, progress, thumbnails, open and save. F5 Qt: window, drop, save. F6 vectors for the records and a fuzz target for the decoder. F7 rooms (not for 1.0).

## 4. Gateway

Status: first implementation in `im-app` (`gateway`, `socks`), tested over a direct link and across a relay. No IP tunnel.

An **application gateway** relays TCP connections to internet hosts for clients on the mesh, covering browsing and most programs without carrying raw IP. Anyone may run one and anyone may choose one; nothing here makes a gateway necessary.

**Operator control.** A node is a gateway only if its operator creates a `Gateway` and feeds it events; it is off by default. The operator decides which client identities may use it (`admit`), which destinations are allowed (`Policy`) and how much each client may use (`Config`), and never dictates policy to other nodes. It may announce the capability (`RouterConfig::gateway`, flag 2 of the routing announcement), a signed claim only. Operators carry the legal responsibility of their jurisdiction. There is no anonymity: the gateway sees the client identity and the destination.

**Protocol.** The client opens a stream channel to the service `indiemesh/gateway/1`, directly or through an end to end session over relays, and sends as first bytes:

| Octets | Meaning |
| --- | --- |
| 1 | Version, 1 |
| 1 | Command, 1 = connect |
| 1 | Address type: 1 IPv4, 2 IPv6, 3 host name |
| 4, 16 or 1 + n | Address, or length n (1 to 253) and name in ASCII letters, digits, `-`, `_`, `.` |
| 2 | Port, big endian |

The gateway replies with version 1 and a status: 0 ok, 1 denied by policy, 2 unreachable, 3 busy, 4 malformed, 5 timeout. After status 0 the stream carries raw bytes both ways with half close; after any other status the gateway ends the stream. A request longer than 262 octets or with unknown fields gets status 4.

**Destination policy.** Ports: the operator's list (default 80 and 443). Names: allow and deny suffix lists (`example.org` matches itself and `www.example.org`), deny first, folded to lower case. Private space (loopback, private, link local, 100.64.0.0/10, multicast, documentation, unspecified, broadcast, IPv6 unique local and link local, IPv4 mapped forms) is refused unless the operator allows it, checked on literal addresses and on every address a name resolves to, right before connecting, so a name cannot lead into the operator's network. DNS is resolved at the gateway, so the client's resolver learns nothing.

**Quotas.** At most `max_sessions` in total, `max_per_client` per identity and `max_connecting` unfinished connects; beyond that the channel is rejected with Busy. A byte budget per client identity (`rate` per second with a `burst`) shared by all its tunnels and both directions; a client over budget is not read from, so back pressure reaches it through the channel window. Idle sessions end after `idle_timeout`; a client that does not finish after a final status is reset after five seconds. Buffers are 64 KiB per session and direction; connecting runs on a bounded number of short threads. The gateway keeps counters (`Stats`) and nothing else: no destinations, addresses or content. `revoke(peer)` ends all sessions of a client. Identities cost nothing, so a determined client can multiply its share; the global limits are the real bound, and a public gateway that needs more must charge in a resource that cannot be created for free.

**SOCKS5 front end.** `socks::Proxy` lets unmodified programs use a gateway (RFC 1928): only no-authentication and CONNECT (BIND and UDP ASSOCIATE get "command not supported", unknown address types "address type not supported"); the listener must be loopback unless `allow_remote` (it has no authentication); names are not resolved locally, so nothing leaks to the local network; statuses map to reply codes (denied to "connection not allowed", unreachable to "host unreachable", timeout to "TTL expired", busy and malformed to "general failure", no gateway to "network unreachable"); bounds: 64 connections, 30 s setup, 300 s idle, 64 KiB per direction; it is polled with the node (`Proxy::poll` after `Node::poll`) and never blocks.

**Choosing a gateway.** `gateway::client::Client::drive` after `Node::poll` counts tunnels that ended without an answer and selects the gateway for the proxy. Order: gateways the local trust store authorizes (`Node::trusted_gateways`, nearest first), then the network's announcements (`announced_gateways`, nearest first). A directly connected gateway is used as is, otherwise the client opens an end to end session and waits up to 20 s. Three tunnels in a row without an answer, loss of the peer or a refused or timed out session drop the gateway; it is not used again for 5 s, doubling per failure up to 300 s; a working tunnel clears the history (bounded at 64 entries). A client that wants a fixed gateway sets it on the proxy itself.

**Tests.** Request encoding and every truncation, garbage and invalid names; address classification; policy matrices; 400 KB echo intact; name resolution at the gateway; refusal of private destinations by literal and by name; port and name policy; unreachable destinations; malformed requests; per-client share; unadmitted clients; revocation; idle end; rate measured over time; a client reaching a gateway across a relay after finding it by its flag. SOCKS5: connect by address and name, 300 KB with half close, status mapping, unsupported commands and types, foreign protocols, no gateway, loopback binding, connection limit, setup timeout, a vanishing program.

## 5. Local access and security

| Access path | Use |
| --- | --- |
| Rust crate | In-process node for embedded software, tests, tools |
| Local daemon | Control channel on loopback with a token ([IM-Clients](IM-Clients.md#3-control-channel)) for desktop and server programs |
| C ABI version 1 (`im-capi`) | Opaque handles, explicit buffer lengths, no callbacks, no panics across the boundary; basis for Swift, Kotlin or JNI, Python |
| SOCKS5 proxy | Existing programs reach internet services through a chosen gateway unchanged |

The C ABI covers links (TCP and UDP, client and server), listeners, channels in both modes (integer handles never reused), datagrams, bounded event polling, routing (`im_node_enable_routing`, routed sessions and datagrams), the gateway (`im_node_gateway_start`), the SOCKS5 proxy (`im_node_socks_start`), local trust (`im_trust_*`) and identity backup (`im_backup_*`); a C program in CI runs an echo between two nodes over reliable UDP. Not yet: system keystore access, Kotlin and Swift wrappers, independent loss recovery per channel (all channels of a link share one ordered stream).

Rules: the node owns all private keys and programs never see key material. Each program has its own quotas and, if it wants, its own identity; the platform decides which programs may use the node. Using a gateway and relaying for others are separate permissions that default to off, and a program cannot enable forwarding. Local blocking affects only that node; programs may add their own filtering. The interface never exposes link details or other programs' traffic.

Security:

- The interface is a trust boundary: every call is validated and sized, and a misbehaving program exhausts only its own quota.
- Relays see source, destination and volume ([IM-Anonymity](IM-Anonymity.md)). Hashed service and topic ids hide names only from casual inspection; they can be guessed.
- Any identity may connect to a listening service. Accept policy, quotas and program-level authentication are the program's defense; a valid identity proof is not authorization.
- A program that forwards content is responsible for what it validates, under its operator's law.
- The gateway cannot read mesh traffic between participants; it sees only what a program sends through it. Nothing here needs a central directory.

## 6. Status and open points

Done: `Node` with listeners, channels in both modes with credit, datagrams, bounded events and the frame codec over open-profile TCP and UDP links (`serve_udp` serves many UDP initiators on one socket, the policy decides before the node signs, sessions are bounded); datagram-only UDP links (`open` returns `Unreliable`); routed sessions across relays, also across a simulated radio hop; service records, topics, local bridge, names, mailbox, gateway and SOCKS5; the C ABI; examples (`chat`, `minichain`, `webpage`); a ten node scenario test (hub, one gateway node, three nodes behind a lossy 200 octet radio medium: a tip reaches all nine with and without the gateway, a provider behind the radio is found by name and a block fetched over a routed session while tips flow). Not measured: airtime fairness between bulk and tips (the simulated medium has no per-class airtime model).

Open:

1. Channel wire layout against real loss and reordering.
2. Topics: lazy gossip, mesh maintenance, replay protection beyond the cache.
3. Whether application identities derive from the node identity or are independent keys with a signed binding, for backup and migration.
4. A registry-free naming pattern for people (local petnames, signed contact cards) beyond 3.4.
5. Interface version policy and deprecation window.
6. Gateway: a trusted gateway that appears later does not displace the current one; no probing of latency or throughput; UDP and DNS as separate commands; the IP tunnel; payment or proof of work for public gateways and abuse handling beyond blocking identities; a production gateway needs an event loop and load testing.
7. The sealing construction needs a cryptographic review; no independent review of the gateway.
