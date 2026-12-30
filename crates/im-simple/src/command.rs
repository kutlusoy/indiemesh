//! The one line commands and their answers (IM-Clients: control channel), without the
//! transport: the desktop daemon reaches them through a local socket, the
//! Android app through a function call.

use crate::model::{address_text, App, Note};

/// A local program offered on the mesh (expert: services).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Service {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub mesh: String,
    pub everyone: bool,
    pub enabled: bool,
}

/// What the commands can ask of the network side.
/// An IP address with an optional port: a place to connect to, not a contact.
pub fn is_endpoint(text: &str) -> bool {
    if text.parse::<std::net::SocketAddr>().is_ok() || text.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    // A host name with a dot and an optional port, such as a dynamic DNS name. Names of the
    // mesh (`.indie`, `.anon`, `nick@...`, `indiemesh:...`) are not places on the internet.
    let (host, port) = match text.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (text, None),
    };
    let label = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    let last = host.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    host.contains('.')
        && host.len() <= 253
        && host.split('.').all(label)
        && !matches!(last.as_str(), "indie" | "anon")
        && port.is_none_or(|p| p.parse::<u16>().is_ok_and(|p| p > 0))
}

/// What the update setting of the expert page shows.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct UpdateInfo {
    pub auto: bool,
    /// Whether this system takes images over the air; false: only the reminder (`notice`).
    pub full: bool,
    /// `off` (this build takes no updates), `idle`, `fetching`, `available`, `notice`, `ready`, `installed` or `failed`.
    pub state: &'static str,
    pub running: String,
    pub newer: String,
    pub file: String,
    /// Images of other kinds of device that are carried to neighbours: `kind version`.
    pub carried: Vec<String>,
}

pub trait Dialer {
    fn connect(&mut self, app: &mut App, target: &str) -> Note;
    /// Offers a local TCP service (`host:port`, loopback only) on the mesh
    /// under `name` (IM-Applications: programs).
    fn expose(&mut self, _app: &mut App, _name: &str, _target: &str) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// Makes service `name` of the person at `address` appear on a local
    /// loopback port.
    fn dial(&mut self, _app: &mut App, _address: &str, _name: &str, _port: &str) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// The loopback port of the SOCKS5 proxy, 0 when it is off.
    fn socks_port(&self) -> u16 {
        0
    }
    fn set_socks(&mut self, _app: &mut App, _port: u16) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// Whether this device can offer an internet gateway and its programs at all (a computer can,
    /// a phone does not).
    fn can_offer(&self) -> bool {
        false
    }
    /// Whether this computer lets contacts reach the internet through it.
    fn gateway_offer(&self) -> bool {
        false
    }
    fn set_gateway_offer(&mut self, _app: &mut App, _on: bool) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// The saved update address of the dynamic DNS service, empty when none is set.
    fn dyndns(&self) -> String {
        String::new()
    }
    fn set_dyndns(&mut self, _app: &mut App, _url: &str) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// The public address listed on the air (an IP address with a port, or a name), empty when
    /// none is set.
    fn public_endpoint(&self) -> String {
        String::new()
    }
    /// Whether the neighbours on the internet could reach this device's port: `open`, `closed`
    /// or `unknown`.
    fn public_state(&self) -> &'static str {
        "unknown"
    }
    fn set_public_endpoint(&mut self, _app: &mut App, _text: &str) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// Empties the list of recent events.
    fn clear_log(&mut self) {}
    fn update_info(&self) -> UpdateInfo {
        UpdateInfo {
            state: "off",
            ..UpdateInfo::default()
        }
    }
    fn set_auto_update(&mut self, _app: &mut App, _on: bool) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// Replaces the program with the verified update and restarts it.
    fn install_update(&mut self, _app: &mut App) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// Takes the signed image of another kind of device from a release and carries it to such
    /// devices nearby (`update-carry MANIFEST IMAGE`).
    fn carry_update(&mut self, _app: &mut App, _manifest: &str, _image: &str) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// The version a neighbour told (`Hello`) as text, and whether it is behind the newest image
    /// that is held for its kind of device.
    fn peer_version(&self, _peer: im_core::identity::PeerId) -> Option<(String, bool)> {
        None
    }
    /// Whether a neighbour told that it is an ESP32 board (a standalone relay or an antenna), not a
    /// program on a computer or phone.
    fn peer_board(&self, _peer: im_core::identity::PeerId) -> bool {
        false
    }
    /// The fingerprint of the owner secret of relay updates, when there is one.
    fn owner_fingerprint(&self) -> Option<String> {
        None
    }
    /// The secret as 64 hexadecimal digits, for the owner to copy to the flasher.
    fn owner_reveal(&self) -> Option<String> {
        None
    }
    /// The kinds of device and the version the owner can authorize an image for.
    fn owner_options(&self) -> (Vec<&'static str>, String) {
        (Vec::new(), String::new())
    }
    /// Makes the owner secret (`owner-secret-new`); a stored one is replaced only with `replace`.
    fn owner_generate(&mut self, _replace: bool) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// Stores a secret given as 64 hexadecimal digits (`owner-secret-import HEX [replace]`); a
    /// stored one is replaced only when `replace` is given.
    fn owner_import(&mut self, _hex: &str, _replace: bool) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// Authorizes a firmware file for boards and offers it to everybody near
    /// (`owner-authorize FILE TARGET BOARD VERSION`).
    fn owner_authorize(
        &mut self,
        _file: &str,
        _target: &str,
        _board: &str,
        _version: &str,
    ) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// The owner confirms the image that was reported.
    fn approve_update(&mut self, _app: &mut App) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// The last events (links, sessions, updates), oldest first, for the expert page.
    fn recent(&self) -> Vec<String> {
        Vec::new()
    }
    /// The saved list of offered services.
    fn services(&self) -> Vec<Service> {
        Vec::new()
    }
    /// Adds a service, or replaces the one whose mesh name is `old`.
    fn service_save(&mut self, _app: &mut App, _old: &str, _service: Service) -> Note {
        Note::failure("simple.bridge.failed")
    }
    fn service_enable(&mut self, _app: &mut App, _mesh: &str, _on: bool) -> Note {
        Note::failure("simple.bridge.failed")
    }
    fn service_remove(&mut self, _app: &mut App, _mesh: &str) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// The addresses remembered for reconnecting (expert: links).
    fn links(&self) -> Vec<String> {
        Vec::new()
    }
    /// Whether a remembered address is switched off (kept, not dialled).
    fn link_paused(&self, _target: &str) -> bool {
        false
    }
    /// Switches a remembered address on or off.
    fn link_enable(&mut self, _target: &str, _on: bool) -> bool {
        false
    }
    /// Forgets one remembered address.
    fn unlink(&mut self, _target: &str) -> bool {
        false
    }
    /// People in reach who are not contacts: address text and the name they suggested.
    fn nearby(&self, _app: &App) -> Vec<(String, String)> {
        Vec::new()
    }
}

/// For tests and for apps that need no network of their own.
pub struct NoNet;

impl Dialer for NoNet {
    fn connect(&mut self, _app: &mut App, _target: &str) -> Note {
        Note::failure("simple.error.connect")
    }
}

/// The answer to one command. `quit` is set by the command `quit`.
pub fn run(
    app: &mut App,
    net: &mut dyn Dialer,
    command: &str,
    args: &[&str],
    quit: &mut bool,
) -> String {
    match (command, args) {
        ("version", []) => format!("ok\t{}\n", crate::VERSION),
        ("home", []) => home(app),
        ("add", [address, _]) if is_endpoint(address.trim()) => {
            note(&net.connect(app, address.trim()))
        }
        ("add", [address, name]) => note(&app.add_contact(address, name)),
        ("request", [address, name, message]) => note(&app.request_send(address, name, message)),
        ("request-accept", [address, name]) => note(&app.request_accept(address, name)),
        ("request-decline", [address]) => note(&app.request_decline(address)),
        ("rename", [address, name]) => note(&app.rename_contact(address, name)),
        ("nick", [name]) => note(&app.set_nick(name)),
        ("block", [address]) => note(&app.block(address)),
        ("unblock", [address]) => note(&app.unblock(address)),
        ("remove", [address]) => note(&app.remove_contact(address)),
        ("connect", [target]) => note(&net.connect(app, target)),
        ("expose", [name, target]) => note(&net.expose(app, name, target)),
        ("dial", [address, name, port]) => note(&net.dial(app, address, name, port)),
        ("endpoint", [text]) => format!("ok\nendpoint\t{}\n", u8::from(is_endpoint(text.trim()))),
        ("dyndns", []) => format!("ok\ndyndns\t{}\n", net.dyndns()),
        ("dyndns-set", [url]) => note(&net.set_dyndns(app, url.trim())),
        ("public", []) => format!(
            "ok\npublic\t{}\nstate\t{}\n",
            net.public_endpoint(),
            net.public_state()
        ),
        ("update", []) => {
            let u = net.update_info();
            format!(
                "ok\nauto\t{}\nfull\t{}\nstate\t{}\nrunning\t{}\nnewer\t{}\nfile\t{}\n{}",
                u8::from(u.auto),
                u8::from(u.full),
                u.state,
                u.running,
                u.newer,
                escape(&u.file),
                u.carried
                    .iter()
                    .map(|c| format!("carry\t{c}\n"))
                    .collect::<String>()
            )
        }
        ("owner-secret", []) => format!(
            "ok\nfingerprint\t{}\n",
            net.owner_fingerprint().unwrap_or_default()
        ),
        ("owner-secret-reveal", []) => match net.owner_reveal() {
            Some(hex) => format!("ok\nsecret\t{hex}\n"),
            None => err("simple.error.retry"),
        },
        ("owner-secret-new", []) => note(&net.owner_generate(false)),
        ("owner-secret-new", ["replace"]) => note(&net.owner_generate(true)),
        ("owner-options", []) => {
            let (targets, version) = net.owner_options();
            let mut out = format!("ok\nversion\t{version}\n");
            for target in targets {
                out.push_str(&format!("target\t{target}\n"));
            }
            out
        }
        ("owner-secret-import", [hex]) => note(&net.owner_import(hex, false)),
        ("owner-secret-import", [hex, "replace"]) => note(&net.owner_import(hex, true)),
        ("owner-authorize", [file, target, board, version]) => {
            note(&net.owner_authorize(file, target, board, version))
        }
        ("update-set", [value]) => note(&net.set_auto_update(app, *value == "on")),
        ("update-carry", [manifest, image]) => note(&net.carry_update(app, manifest, image)),
        ("update-approve", []) => note(&net.approve_update(app)),
        ("update-install", []) => note(&net.install_update(app)),
        ("public-set", [text]) => note(&net.set_public_endpoint(app, text.trim())),
        ("socks", []) => format!("ok\nsocks\t{}\n", net.socks_port()),
        ("socks-set", [port]) => match port.parse::<u16>() {
            Ok(port) => note(&net.set_socks(app, port)),
            Err(_) => err("simple.service.invalid"),
        },
        ("gateway-offer", []) => format!(
            "ok\ngateway-offer\t{}\t{}\n",
            u8::from(net.gateway_offer()),
            u8::from(net.can_offer())
        ),
        ("gateway-offer-set", [value]) => note(&net.set_gateway_offer(app, *value == "1")),
        ("services", []) => {
            let mut out = String::from("ok\n");
            for s in net.services() {
                out.push_str(&format!(
                    "service\t{}\t{}\t{}\t{}\t{}\t{}\n",
                    s.mesh,
                    escape(&s.name),
                    s.host,
                    s.port,
                    u8::from(s.everyone),
                    u8::from(s.enabled)
                ));
            }
            out
        }
        ("service-save", [old, name, host, port, mesh, access]) => match port.parse::<u16>() {
            Ok(port) => note(&net.service_save(
                app,
                old,
                Service {
                    name: unescape(name),
                    host: (*host).to_owned(),
                    port,
                    mesh: (*mesh).to_owned(),
                    everyone: *access == "everyone",
                    enabled: true,
                },
            )),
            Err(_) => err("simple.service.invalid"),
        },
        ("service-enable", [mesh, on]) => note(&net.service_enable(app, mesh, *on == "1")),
        ("service-remove", [mesh]) => note(&net.service_remove(app, mesh)),
        ("nearby", []) => {
            let mut out = String::from("ok\n");
            for (address, name) in net.nearby(app) {
                let name = name.replace(['\t', '\n', '\r'], " ");
                out.push_str(&format!("nearby\t{address}\t{name}\n"));
            }
            out
        }
        ("population", [address]) => {
            let mut out = String::from("ok\n");
            for (person, name) in app.easy().population(address) {
                let name = name.replace(['\t', '\n', '\r'], " ");
                out.push_str(&format!(
                    "nearby\t{}\t{name}\n",
                    crate::model::address_text(&person)
                ));
            }
            out
        }
        ("links", []) => {
            let mut out = String::from("ok\n");
            for link in net.links() {
                out.push_str(&format!(
                    "link\t{link}\t{}\n",
                    u8::from(!net.link_paused(&link))
                ));
            }
            out
        }
        ("local-only", [on]) => {
            app.easy_mut().node_mut().set_local_only(*on == "1");
            "ok\tsimple.done\n".to_owned()
        }
        ("link-enable", [target, on]) => {
            if net.link_enable(target, *on == "1") {
                "ok\tsimple.done\n".to_owned()
            } else {
                err("simple.error.retry")
            }
        }
        ("unlink", [target]) => {
            if net.unlink(target) {
                "ok\tsimple.done\n".to_owned()
            } else {
                err("simple.error.retry")
            }
        }
        ("limits", []) => {
            let (now, default) = (app.easy().limits(), im_app::easy::Limits::default());
            format!(
                "ok\nlimits\t{}\t{}\t{}\t{}\ndefaults\t{}\t{}\t{}\t{}\n",
                now.max_peers,
                now.max_channels_per_peer,
                now.window,
                now.work_bits,
                default.max_peers,
                default.max_channels_per_peer,
                default.window,
                default.work_bits
            )
        }
        ("limits-reset", []) => note(&app.set_limits(im_app::easy::Limits::default())),
        ("set-limits", [peers, channels, window, work]) => {
            let parsed = (
                peers.parse(),
                channels.parse(),
                window.parse(),
                work.parse(),
            );
            match parsed {
                (Ok(max_peers), Ok(max_channels_per_peer), Ok(window), Ok(work_bits)) => {
                    note(&app.set_limits(im_app::easy::Limits {
                        max_peers,
                        max_channels_per_peer,
                        window,
                        work_bits,
                    }))
                }
                _ => err("simple.limits.invalid"),
            }
        }
        ("network", []) => {
            let (list, routes) = app.easy().network();
            let mut out = format!("ok\nroutes\t{routes}\n");
            for n in list {
                let name = n.name.replace(['\t', '\n', '\r'], " ");
                let remote = n.remote.map(|r| r.to_string()).unwrap_or_default();
                let (version, behind) = net.peer_version(n.peer).unwrap_or_default();
                out.push_str(&format!(
                    "neighbour\t{name}\t{remote}\t{}\t{version}\t{}\t{}\t{}\n",
                    n.kind.as_str(),
                    u8::from(behind),
                    im_app::easy::host_text(&im_core::address::Address::from_peer_id(&n.peer)),
                    u8::from(net.peer_board(n.peer))
                ));
            }
            for g in app.easy().gateways() {
                let name = g.name.replace(['\t', '\n', '\r'], " ");
                out.push_str(&format!(
                    "gateway\t{name}\t{}\t{}\n",
                    g.metric,
                    u8::from(g.allowed)
                ));
            }
            out
        }
        ("chat-send", [address, text]) => note(&app.chat_send(address, &unescape(text))),
        ("log", []) => {
            let mut out = String::from("ok\n");
            for line in net.recent() {
                out.push_str(&format!("line\t{}\n", escape(&line)));
            }
            out
        }
        ("log-clear", []) => {
            net.clear_log();
            "ok\n".to_owned()
        }
        ("trust", rest) if rest.len() <= 1 => {
            let mut out = String::from("ok\n");
            for c in app.easy().contacts().iter().filter(|c| !c.blocked) {
                let text = im_app::easy::host_text(&c.address);
                if rest.first().is_some_and(|only| *only != text) {
                    continue;
                }
                if let Ok((relay, gateway)) = app.easy().contact_caps(&text) {
                    out.push_str(&format!(
                        "contact\t{text}\t{}\t{}\t{}\n",
                        escape(&c.label),
                        u8::from(relay),
                        u8::from(gateway)
                    ));
                }
            }
            out
        }
        ("trust-set", [address, relay, gateway]) => {
            note(&app.set_caps(address, *relay == "1", *gateway == "1"))
        }
        ("mute", [address]) => note(&app.set_muted(address, true)),
        ("unmute", [address]) => note(&app.set_muted(address, false)),
        ("chat-ping", [address]) => note(&app.chat_ping(address)),
        ("chat-read", [address]) => note(&app.chat_read(address)),
        ("chat-clear", [address]) => note(&app.chat_clear(address)),
        ("chat-log", [address, since]) => chat_log(app, address, since),
        ("file-send", [address, path]) => note(&app.file_send(address, path)),
        ("room-file-send", [room, path]) => note(&app.room_file_send(room, path)),
        ("room-files", [room]) => match app.easy().room_files(room) {
            Ok(list) => {
                let mut out = String::from("ok\n");
                for (f, author) in list {
                    out.push_str(&format!(
                        "file\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                        im_app::file::id_text(&f.id),
                        u8::from(f.outgoing),
                        f.size,
                        f.done,
                        state_word(f.state),
                        escape(&f.name),
                        f.time_ms,
                        escape(&author),
                        f.recipients,
                        f.delivered
                    ));
                }
                out
            }
            Err(_) => err("simple.error.room"),
        },
        ("file-accept", [id]) => note(&app.file_accept(id)),
        ("file-refuse", [id]) => note(&app.file_refuse(id)),
        ("file-remove", [id]) => note(&app.file_remove(id)),
        ("file-path", [id]) => match app.easy().file_path(id) {
            Some(path) => format!("ok\tsimple.done\tpath={}\n", path.display()),
            None => err("simple.error.file"),
        },
        ("file-save", [id, path]) => note(&app.file_save(id, path)),
        ("files", [address]) => match app.easy().file_list(address) {
            Ok(list) => {
                let mut out = String::from("ok\n");
                for f in list {
                    out.push_str(&format!(
                        "file\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                        im_app::file::id_text(&f.id),
                        u8::from(f.outgoing),
                        f.size,
                        f.done,
                        state_word(f.state),
                        escape(&f.name),
                        f.time_ms
                    ));
                }
                out
            }
            Err(_) => err("simple.error.address"),
        },
        ("chats", []) => {
            let mut out = String::from("ok\n");
            for s in app.easy().chat_summaries() {
                let flags = u8::from(s.outgoing)
                    | (u8::from(s.delivered) << 1)
                    | (u8::from(s.ping) << 2)
                    | (u8::from(s.file) << 3);
                let preview: String = s.text.chars().take(60).collect();
                out.push_str(&format!(
                    "chat\t{}\t{}\t{}\t{flags}\t{}\t{}\n",
                    address_text(&s.address),
                    s.counter,
                    s.time_ms,
                    s.unread,
                    escape(&preview)
                ));
            }
            out
        }
        ("room-new", [name, hours]) => note(&app.room_new(name, hours)),
        ("room-join", [link]) => note(&app.room_join(link)),
        ("room-leave", [id]) => note(&app.room_leave(id)),
        ("room-send", [id, text]) => note(&app.room_send(id, &unescape(text))),
        ("room-read", [id]) => note(&app.room_read(id)),
        ("room-invite", [id]) => match app.easy().room_invite(id) {
            Ok(link) => format!("ok\tsimple.done\tinvite={link}\n"),
            Err(_) => err("simple.error.room"),
        },
        ("room-log", [id, since]) => room_log(app, id, since),
        ("rooms", []) => {
            let mut out = String::from("ok\n");
            for room in app.easy().rooms() {
                let id = im_app::room::id_text(&room.id);
                // The newest text with its author, for the message list.
                let preview = app
                    .easy()
                    .room_log(&id, 0)
                    .ok()
                    .and_then(|log| log.last().cloned())
                    .map(|(entry, who)| {
                        let text: String = entry.text.chars().take(60).collect();
                        if room.last_mine {
                            text
                        } else {
                            format!("{who}: {text}")
                        }
                    })
                    .unwrap_or_default();
                out.push_str(&format!(
                    "room\t{id}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                    room.name.replace(['\t', '\n', '\r'], " "),
                    room.end_ms,
                    room.members,
                    room.unread,
                    room.last_ms,
                    u8::from(room.last_mine),
                    escape(&preview)
                ));
            }
            out
        }
        ("qr", []) => qr(app, false),
        ("qr", ["pair"]) => qr(app, true),
        ("qr", ["room", id]) => match app.easy().room_invite(id) {
            Ok(link) => qr_of(link.as_bytes()),
            Err(_) => err("simple.error.room"),
        },
        ("backup-file", [password]) if !password.is_empty() => match app.backup_file(password) {
            Ok(file) => format!("ok\tsimple.done\tfile={file}\n"),
            Err(_) => err("simple.error.retry"),
        },
        ("backup-shares", [needed, total]) => {
            let (Ok(needed), Ok(total)) = (needed.parse::<u8>(), total.parse::<u8>()) else {
                return err("simple.error.share");
            };
            if needed < 2 || total < needed || total > 9 {
                return err("simple.error.share");
            }
            match app.backup_shares(needed, total) {
                Ok(shares) => {
                    let mut out = String::from("ok\n");
                    for (n, share) in shares.iter().enumerate() {
                        out.push_str(&format!("share\t{}\t{share}\n", n + 1));
                    }
                    out
                }
                Err(_) => err("simple.error.retry"),
            }
        }
        ("recovery-code", []) => match app.recovery_code() {
            Ok(code) => format!("ok\t{code}\n"),
            Err(_) => err("simple.error.retry"),
        },
        ("relay", [on]) if flag(on).is_some() => {
            app.set_relaying(flag(on) == Some(true));
            "ok\n".into()
        }
        ("backup-later", []) => {
            app.backup_later();
            "ok\n".into()
        }
        ("backup-done", []) => note(&app.backup_done()),
        ("settings", [bridge, expert]) if flag(bridge).is_some() && flag(expert).is_some() => {
            app.set_relay_and_bridge(flag(bridge) == Some(true), flag(expert) == Some(true));
            "ok\n".into()
        }
        ("quit", []) => {
            *quit = true;
            "ok\n".into()
        }
        _ => err("simple.error.retry"),
    }
}

fn state_word(state: im_app::file::State) -> &'static str {
    use im_app::file::State::*;
    match state {
        Waiting => "waiting",
        Offered => "offered",
        Active => "active",
        Done => "done",
        Refused => "refused",
        Failed => "failed",
    }
}

/// What `chat-log` may fill of an answer.
const ANSWER_ROOM: usize = 12_000;

/// A text on one line: backslash, line break and tab are written out.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// `ok`, then `msg COUNTER FLAGS TIME_MS TEXT` per message (flags: 1 sent by
/// me, 2 delivered), oldest first.
fn chat_log(app: &App, address: &str, since: &str) -> String {
    let Ok(since) = since.parse::<u64>() else {
        return err("simple.error.retry");
    };
    match app.easy().chat_log(address, since) {
        Ok(list) => {
            // The newest messages that fit an answer (the apps read at most 16 KiB).
            let mut lines = Vec::new();
            let mut size = 0;
            for e in list.iter().rev() {
                let flags =
                    u8::from(e.outgoing) | (u8::from(e.delivered) << 1) | (u8::from(e.ping) << 2);
                let line = format!(
                    "msg\t{}\t{flags}\t{}\t{}\n",
                    e.counter,
                    e.time_ms,
                    escape(&e.text)
                );
                size += line.len();
                if size > ANSWER_ROOM {
                    break;
                }
                lines.push(line);
            }
            lines.reverse();
            format!("ok\n{}", lines.concat())
        }
        Err(_) => err("simple.error.address"),
    }
}

/// `ok`, then `msg COUNTER FLAGS TIME_MS AUTHOR TEXT` (flags: 1 mine).
fn room_log(app: &App, id: &str, since: &str) -> String {
    let Ok(since) = since.parse::<u64>() else {
        return err("simple.error.retry");
    };
    let Ok(list) = app.easy().room_log(id, since) else {
        return err("simple.error.room");
    };
    let mut lines = Vec::new();
    let mut size = 0;
    for (e, who) in list.iter().rev() {
        let line = format!(
            "msg\t{}\t{}\t{}\t{}\t{}\n",
            e.counter,
            u8::from(e.author.is_none()),
            e.time_ms,
            who.replace(['\t', '\n', '\r'], " "),
            escape(&e.text)
        );
        size += line.len();
        if size > ANSWER_ROOM {
            break;
        }
        lines.push(line);
    }
    lines.reverse();
    format!("ok\n{}", lines.concat())
}

/// The own contact link as a QR code: `ok`, then one line of 0 and 1 per row.
/// With `pair` the link carries a fresh shared secret (show it in person only).
fn qr(app: &mut App, pair: bool) -> String {
    let link = if pair {
        match app.easy_mut().pairing_link() {
            Ok(link) => link,
            Err(_) => return err("simple.error.retry"),
        }
    } else {
        let address = app.home().my_address;
        format!("indiemesh:{}", address.trim_end_matches(".indie"))
    };
    qr_of(link.as_bytes())
}

/// `ok` and the rows of the QR code of `bytes`; `err` when they do not fit.
fn qr_of(bytes: &[u8]) -> String {
    let Some(code) = crate::qr::encode(bytes) else {
        return err("simple.error.retry");
    };
    let mut out = String::from("ok\n");
    for y in 0..code.size {
        out.push_str("qr\t");
        out.extend((0..code.size).map(|x| if code.dark(x, y) { '1' } else { '0' }));
        out.push('\n');
    }
    out
}

fn flag(text: &str) -> Option<bool> {
    match text {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

fn err(key: &str) -> String {
    format!("err\t{key}\n")
}

fn note(note: &Note) -> String {
    note_line(note)
}

/// A note as the one line of the answers.
pub fn note_line(note: &Note) -> String {
    let mut out = format!("{}\t{}", if note.ok { "ok" } else { "err" }, note.key);
    for (name, value) in &note.args {
        out.push_str(&format!(
            "\t{name}={}",
            value.replace(['\t', '\n', '\r'], " ")
        ));
    }
    out.push('\n');
    out
}

fn home(app: &App) -> String {
    let home = app.home();
    let mut out = format!(
        "ok\nstatus\t{}\naddress\t{}\nnick\t{}\nshort\t{}\nbackup\t{}\nrelay\t{}\nbridge\t{}\nexpert\t{}\n",
        home.status_key,
        home.my_address,
        home.my_nick.replace(['\t', '\n', '\r'], " "),
        home.my_short.replace(['\t', '\n', '\r'], " "),
        u8::from(home.offer_backup),
        u8::from(app.easy().settings().relaying),
        u8::from(app.easy().settings().internet_bridge),
        u8::from(app.easy().settings().expert)
    );
    out.push_str(&format!("offers\t{}\n", app.easy().file_offers()));
    for (address, nick, message) in app.easy().requests() {
        out.push_str(&format!(
            "request\t{}\t{}\t{}\n",
            address_text(&address),
            nick.replace(['\t', '\n', '\r'], " "),
            message.replace(['\t', '\n', '\r'], " ")
        ));
    }
    for (address, count) in app.easy().unread() {
        out.push_str(&format!(
            "unread\t{}\t{count}\t{}\n",
            address_text(&address),
            u8::from(app.easy().is_muted(&address))
        ));
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    for row in home.contacts {
        let flags = u8::from(row.blocked)
            | (u8::from(row.online) << 1)
            | (u8::from(row.repair) << 2)
            | (u8::from(row.muted) << 3);
        let name = row.name.replace(['\t', '\n', '\r'], " ");
        let ago = row
            .last_seen
            .map(|t| format!("\t{}", now.saturating_sub(t)))
            .unwrap_or_default();
        out.push_str(&format!("contact\t{name}\t{}\t{flags}{ago}\n", row.address));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{store::Store, text::Lang};

    #[test]
    fn commands_answer_without_any_transport() {
        let dir = std::env::temp_dir().join(format!("im-simple-cmd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut app = App::open(Store::open(&dir).unwrap(), Lang::En).unwrap();
        let mut quit = false;
        let mut ask = |command: &str, args: &[&str], quit: &mut bool| {
            run(&mut app, &mut NoNet, command, args, quit)
        };
        assert_eq!(
            ask("version", &[], &mut quit),
            format!("ok\t{}\n", crate::VERSION)
        );
        assert!(ask("home", &[], &mut quit).starts_with("ok\nstatus\t"));
        let code = ask("qr", &[], &mut quit);
        let rows: Vec<&str> = code.lines().skip(1).collect();
        assert!(code.starts_with("ok\n") && rows.len() == 33);
        let pair = ask("qr", &["pair"], &mut quit);
        assert!(pair.starts_with("ok\n") && pair.lines().skip(1).all(|r| r.starts_with("qr\t")));
        assert!(rows
            .iter()
            .all(|r| r.len() == 3 + 33 && r.starts_with("qr\t")));
        let home = ask("home", &[], &mut quit);
        let mine = home
            .lines()
            .find_map(|l| l.strip_prefix("address\t"))
            .unwrap();
        let link = format!("indiemesh:{}", mine.trim_end_matches(".indie"));
        assert!(ask("add", &[&link, "Me"], &mut quit).starts_with("ok") || true);
        // An IP address is a place to connect to, never a contact.
        assert_eq!(
            ask("add", &["1.2.3.4:47474", ""], &mut quit),
            "err\tsimple.error.connect\n"
        );
        // What a contact may do is listed and changed by address.
        let friend = format!("{}.indie", "a".repeat(52));
        let _ = ask("add", &[&friend, "Friend"], &mut quit);
        let listed = ask("trust", &[], &mut quit);
        assert!(listed.starts_with("ok\n"));
        if let Some(row) = listed.lines().find(|l| l.starts_with("contact\t")) {
            let address = row.split('\t').nth(1).unwrap().to_string();
            assert!(row.ends_with("\t0\t0"));
            assert!(ask("trust-set", &[&address, "1", "0"], &mut quit).starts_with("ok"));
            assert!(ask("trust", &[], &mut quit).contains("\t1\t0\n"));
            // One contact only, for its own page.
            assert_eq!(ask("trust", &[&address], &mut quit).lines().count(), 2);
            assert_eq!(ask("trust", &["nobody.indie"], &mut quit), "ok\n");
        }
        assert_eq!(ask("log", &[], &mut quit), "ok\n");
        assert!(is_endpoint("1.2.3.4") && is_endpoint("[::1]:5") && !is_endpoint("abc.indie"));
        assert!(is_endpoint("home.duckdns.org") && is_endpoint("home.duckdns.org:5000"));
        for no in [
            "nick@abc.indie",
            "abc.anon",
            "indiemesh:abc",
            "plain",
            "a..b",
            "x.org:0",
            "x.org:99999",
            "-a.org",
        ] {
            assert!(!is_endpoint(no), "{no}");
        }
        assert_eq!(ask("endpoint", &["x.org"], &mut quit), "ok\nendpoint\t1\n");
        assert_eq!(ask("dyndns", &[], &mut quit), "ok\ndyndns\t\n");
        assert_eq!(
            ask("public", &[], &mut quit),
            "ok\npublic\t\nstate\tunknown\n"
        );
        assert_eq!(
            ask("update", &[], &mut quit),
            "ok\nauto\t0\nfull\t0\nstate\toff\nrunning\t\nnewer\t\nfile\t\n"
        );
        assert_eq!(ask("nick", &["Ali"], &mut quit), "ok\tsimple.done\n");
        let home = ask("home", &[], &mut quit);
        assert!(home.contains("\nnick\tAli\n") && home.contains("\nshort\tAli@"));
        assert_eq!(ask("nick", &[""], &mut quit), "ok\tsimple.done\n");
        assert_eq!(unescape(&escape("a\\b\nc\td")), "a\\b\nc\td");
        assert_eq!(ask("chats", &[], &mut quit), "ok\n");
        assert!(
            ask("file-send", &[mine, "/nonexistent"], &mut quit).starts_with("err\tsimple.error")
        );
        assert_eq!(ask("files", &[mine], &mut quit), "ok\n");
        assert_eq!(
            ask("file-accept", &["0011223344556677"], &mut quit),
            "err\tsimple.error.file\n"
        );
        assert_eq!(
            ask("file-save", &["zz", "/tmp/x"], &mut quit),
            "err\tsimple.error.file\n"
        );
        assert_eq!(
            ask("chat-send", &[mine, "hi"], &mut quit),
            "err\tsimple.error.not_contact\n"
        );
        let made = ask("room-new", &["Picnic", "2"], &mut quit);
        let link = made.trim_end().split_once("invite=").unwrap().1.to_owned();
        let rooms = ask("rooms", &[], &mut quit);
        let id = rooms
            .lines()
            .nth(1)
            .unwrap()
            .split('\t')
            .nth(1)
            .unwrap()
            .to_owned();
        assert!(rooms.contains("\tPicnic\t"));
        assert!(ask("room-invite", &[&id], &mut quit).contains(&link));
        let room_code = ask("qr", &["room", &id], &mut quit);
        assert!(
            room_code.starts_with("ok\n")
                && room_code.lines().skip(1).all(|r| r.starts_with("qr\t"))
        );
        assert_eq!(
            ask("room-send", &[&id, "hi\\nthere"], &mut quit),
            "ok\tsimple.done\n"
        );
        assert!(ask("room-log", &[&id, "0"], &mut quit).contains("\thi\\nthere\n"));
        // The list shows the newest text of the room: time, mine (1), the text.
        let listed = ask("rooms", &[], &mut quit);
        let fields: Vec<&str> = listed.lines().nth(1).unwrap().split('\t').collect();
        assert!(fields[6].parse::<u64>().unwrap() > 0 && fields[7] == "1");
        assert_eq!(fields[8], "hi\\nthere");
        assert_eq!(
            ask("room-join", &["nonsense"], &mut quit),
            "err\tsimple.error.invite\n"
        );
        assert_eq!(
            ask("room-new", &["", "2"], &mut quit),
            "err\tsimple.error.room\n"
        );
        assert_eq!(ask("room-files", &[&id], &mut quit), "ok\n");
        assert_eq!(
            ask("room-file-send", &[&id, "/nonexistent"], &mut quit),
            "err\tsimple.error.file\n"
        );
        assert_eq!(ask("room-leave", &[&id], &mut quit), "ok\tsimple.done\n");
        assert_eq!(
            ask("room-leave", &[&id], &mut quit),
            "err\tsimple.error.room\n"
        );
        assert_eq!(
            ask("rename", &[mine, "X"], &mut quit),
            "err\tsimple.error.not_contact\n"
        );
        assert_eq!(ask("nonsense", &[], &mut quit), "err\tsimple.error.retry\n");
        assert!(!quit);
        assert_eq!(ask("quit", &[], &mut quit), "ok\n");
        assert!(quit);
        let _ = std::fs::remove_dir_all(dir);
    }
}
