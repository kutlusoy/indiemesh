//! The simple mode of the application interface (IM-Clients: simple mode): one value to
//! start, one status for the screen, and a contact list. Nothing here adds
//! protocol; it composes `Node`, the trust store and routing with the
//! default policy. Expert code keeps using `Node` through `node` and
//! `node_mut`.

use crate::{
    chat::{self, Chat},
    file::{self, Files},
    names::{self, NameQuery, NameServer, Suggestions},
    request::{self, Requests},
    room::{self, Rooms},
    Config, Error, Event, LinkKind, Node, RouterConfig,
};
mod state;
use im_core::{
    address::{parse_host, Address, AddressError},
    identity::{IdentityKey, PeerId},
    trust::{Caps, Level, TrustError, TrustStore},
};
use im_route::wire::DestId;
pub use state::StateError;
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const MAX_CONTACTS: usize = 64;
pub const MAX_LABEL: usize = 64;
const MAX_LABEL_BYTES: usize = 255;
/// People met since the start whose short address can be typed in.
const MAX_SEEN: usize = 64;
const REMINDER_INTERVAL_MS: u64 = 7 * 24 * 3_600_000;

/// What the home screen shows in one line.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    /// Nobody in reach.
    NotConnected,
    /// Connected to people nearby, nothing beyond them known yet.
    Nearby,
    /// People beyond the nearby ones are reachable through others.
    Mesh,
    /// As `Mesh`, and an internet bridge is reachable.
    MeshWithInternet,
}

/// The few switches of the simple mode, and the expert flag.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Settings {
    /// Help others reach each other (forward their traffic).
    pub relaying: bool,
    /// Use an internet bridge when one is reachable.
    pub internet_bridge: bool,
    /// Show the expert screens. Changes nothing else.
    pub expert: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            relaying: true,
            internet_bridge: true,
            expert: false,
        }
    }
}

#[derive(Debug)]
pub enum EasyError {
    /// The text is not an address.
    Address(AddressError),
    /// The address is the user's own.
    OwnAddress,
    /// The label is empty or longer than `MAX_LABEL` characters.
    Label,
    /// The contact list is full.
    ContactLimit,
    /// A short form (`nick@abc12345.indie`) that matches nobody met, or
    /// several people: the full address is needed.
    Short,
    /// Chat is for contacts only.
    NotContact,
    /// The text cannot be sent (empty, too long, outbox full).
    Chat(chat::ChatError),
    /// A contact request cannot be sent (message empty or too long, too many waiting).
    Request(request::RequestError),
    /// There is no such request waiting.
    NoRequest,
    File(file::FileError),
    /// A room cannot be made, joined or written to.
    Room(room::RoomError),
    /// The person is blocked; unblock first.
    Blocked,
    /// The saved state is damaged or from a newer version.
    State(StateError),
    Node(Error),
}

impl From<TrustError> for EasyError {
    fn from(error: TrustError) -> Self {
        match error {
            TrustError::Blocked => Self::Blocked,
            TrustError::SelfReference => Self::OwnAddress,
            _ => Self::ContactLimit,
        }
    }
}

/// A node this one has a session with (see `Easy::network`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Neighbour {
    pub peer: PeerId,
    pub name: String,
    pub remote: Option<std::net::SocketAddr>,
    pub kind: LinkKind,
}

/// A destination that announces the internet gateway capability (see `Easy::gateways`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatewayRow {
    /// The label of the contact, else the first octets of the destination id in hexadecimal.
    pub name: String,
    /// The metric of the best route, smaller is nearer.
    pub metric: u16,
    /// The user allows this contact as an internet gateway (an announcement alone never does).
    pub allowed: bool,
}

/// The newest message of a conversation and what is unread in it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChatSummary {
    pub address: Address,
    pub counter: u64,
    pub time_ms: u64,
    pub outgoing: bool,
    pub delivered: bool,
    pub ping: bool,
    /// The newest thing is a file; `text` is its name.
    pub file: bool,
    pub text: String,
    pub unread: usize,
}

/// A contact as the screen lists it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Contact {
    pub address: Address,
    pub label: String,
    pub blocked: bool,
    /// Connected right now.
    pub online: bool,
    /// The last session ran without the shared secret: pair again in person.
    pub repair: bool,
    /// Silenced here: no alert sound for its messages. A local choice, nobody is told.
    pub muted: bool,
    /// When a contact that is not connected now was last connected (seconds since 1970),
    /// kept on this device only; nobody is told.
    pub last_seen: Option<u64>,
}

/// When to offer the backup (IM-Clients: simple mode): after first use, then every
/// seven days until a backup was made, then never.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BackupReminder {
    made: bool,
    last_shown_ms: Option<u64>,
}

impl BackupReminder {
    pub fn made(&self) -> bool {
        self.made
    }

    pub fn mark_made(&mut self) {
        self.made = true;
    }

    pub fn mark_shown(&mut self, now_ms: u64) {
        self.last_shown_ms = Some(now_ms);
    }

    /// True when the screen should offer the backup now.
    pub fn due(&self, now_ms: u64) -> bool {
        if self.made {
            return false;
        }
        match self.last_shown_ms {
            None => true,
            Some(shown) => now_ms.saturating_sub(shown) >= REMINDER_INTERVAL_MS,
        }
    }
}

/// The limits the expert screens edit. The defaults are those of `Config`
/// and `RouterConfig`; the simple mode never changes them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub max_peers: u16,
    pub max_channels_per_peer: u16,
    /// Receive window per channel in bytes.
    pub window: u32,
    /// Leading zero bits asked of announcements this node publishes
    /// (IM-Routing: routing); 0 is free.
    pub work_bits: u8,
}

impl Default for Limits {
    fn default() -> Self {
        let config = Config::default();
        Self {
            max_peers: config.max_peers as u16,
            max_channels_per_peer: config.max_channels_per_peer as u16,
            window: config.window,
            work_bits: 0,
        }
    }
}

impl Limits {
    pub fn validate(self) -> Result<(), Error> {
        let valid = self.max_peers >= 1
            && self.max_channels_per_peer >= 1
            && self.window >= 1024
            && self.window <= 1 << 24
            && self.work_bits <= im_route::wire::MAX_WORK_BITS;
        valid.then_some(()).ok_or(Error::InvalidConfig)
    }
}

pub struct Easy {
    limits: Limits,
    node: Node,
    trust: TrustStore<MAX_CONTACTS>,
    labels: HashMap<PeerId, String>,
    settings: Settings,
    pub backup: BackupReminder,
    nick: Option<String>,
    names: Suggestions,
    who: crate::who::Who,
    server: NameServer,
    queries: Vec<NameQuery>,
    asked: HashSet<PeerId>,
    seen: Vec<PeerId>,
    chat: Chat,
    rooms: Rooms,
    requests: Requests,
    files: Option<Files>,
    muted: HashSet<PeerId>,
    last_online: HashMap<PeerId, u64>,
    /// Saved list of transfers, taken in by `set_file_dir`.
    saved_files: Vec<u8>,
}

fn seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Easy {
    /// Creates the node with the default policy and turns routing on.
    /// `settings.relaying` (on by default) decides whether this device
    /// forwards for others; `set_relaying` changes it while running.
    pub fn start(identity: IdentityKey, settings: Settings) -> Result<Self, Error> {
        Self::start_with(identity, settings, Limits::default())
    }

    pub fn start_with(
        identity: IdentityKey,
        settings: Settings,
        limits: Limits,
    ) -> Result<Self, Error> {
        limits.validate()?;
        let local = identity.peer_id().map_err(|_| Error::InvalidConfig)?;
        let config = Config {
            max_peers: usize::from(limits.max_peers),
            max_channels_per_peer: usize::from(limits.max_channels_per_peer),
            window: limits.window,
            ..Config::default()
        };
        let mut node = Node::new(identity, config)?;
        node.listen(request::service())?;
        // Registered at the start, so that the first list of a new neighbour is not lost.
        node.listen(crate::who::service())?;
        let mut router = if settings.relaying {
            RouterConfig::host()
        } else {
            RouterConfig::endpoint()
        };
        router.work_bits = limits.work_bits;
        node.enable_routing(router)?;
        Ok(Self {
            limits,
            node,
            trust: TrustStore::new(local),
            labels: HashMap::new(),
            settings,
            backup: BackupReminder::default(),
            nick: None,
            names: Suggestions::new(MAX_SEEN),
            who: crate::who::Who::new(),
            server: NameServer::new(None),
            queries: Vec::new(),
            asked: HashSet::new(),
            seen: Vec::new(),
            chat: Chat::new(),
            rooms: Rooms::new(),
            requests: Requests::new(),
            files: None,
            muted: HashSet::new(),
            last_online: HashMap::new(),
            saved_files: Vec::new(),
        })
    }

    /// Like `start`, without routing: for embedders that turn routing on
    /// themselves (the C interface of the expert mode).
    pub fn bare(identity: IdentityKey) -> Result<Self, Error> {
        let local = identity.peer_id().map_err(|_| Error::InvalidConfig)?;
        let mut node = Node::new(identity, Config::default())?;
        node.listen(request::service())?;
        // Registered at the start, so that the first list of a new neighbour is not lost.
        node.listen(crate::who::service())?;
        Ok(Self {
            limits: Limits::default(),
            node,
            trust: TrustStore::new(local),
            labels: HashMap::new(),
            settings: Settings::default(),
            backup: BackupReminder::default(),
            nick: None,
            names: Suggestions::new(MAX_SEEN),
            who: crate::who::Who::new(),
            server: NameServer::new(None),
            queries: Vec::new(),
            asked: HashSet::new(),
            seen: Vec::new(),
            chat: Chat::new(),
            rooms: Rooms::new(),
            requests: Requests::new(),
            files: None,
            muted: HashSet::new(),
            last_online: HashMap::new(),
            saved_files: Vec::new(),
        })
    }

    /// The node and the trust store at once, for callers that pass the store
    /// to node functions.
    pub fn parts_mut(&mut self) -> (&mut Node, &mut TrustStore<MAX_CONTACTS>) {
        (&mut self.node, &mut self.trust)
    }

    pub fn node(&self) -> &Node {
        &self.node
    }

    /// The expert door: everything `Node` can do.
    pub fn node_mut(&mut self) -> &mut Node {
        &mut self.node
    }

    pub fn trust(&self) -> &TrustStore<MAX_CONTACTS> {
        &self.trust
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Replaces the limits; they are saved and take effect at the next start.
    pub fn set_limits(&mut self, limits: Limits) -> Result<(), Error> {
        limits.validate()?;
        self.limits = limits;
        Ok(())
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    pub fn set_expert(&mut self, expert: bool) {
        self.settings.expert = expert;
    }

    /// Turns forwarding for others on or off at once.
    pub fn set_relaying(&mut self, on: bool) {
        self.settings.relaying = on;
        self.node.set_forwarding(on);
    }

    pub fn set_internet_bridge(&mut self, on: bool) {
        self.settings.internet_bridge = on;
    }

    /// The text to show and to put in a code: `<address>.indie`.
    pub fn my_address(&self) -> String {
        host_text(&self.node.address())
    }

    pub fn status(&self) -> Status {
        let nearby = self.node.peers().count();
        if nearby == 0 {
            return Status::NotConnected;
        }
        if self.settings.internet_bridge && !self.node.announced_gateways().is_empty() {
            return Status::MeshWithInternet;
        }
        if self.node.known_destinations() > nearby {
            Status::Mesh
        } else {
            Status::Nearby
        }
    }

    /// Adds a person by the address text or the full `.indie` name.
    pub fn add_contact(&mut self, text: &str, label: &str) -> Result<Address, EasyError> {
        let (text, secret) = split_secret(text)?;
        let short = names::parse_short(text);
        let (text, label) = match &short {
            Some((nick, key)) => {
                let address = self.resolve_short(key)?;
                let label = if label.trim().is_empty() { nick } else { label };
                (host_text(&address), label)
            }
            None => (text.to_owned(), label),
        };
        let text = text.as_str();
        let label = label.trim();
        if label.is_empty() || label.chars().count() > MAX_LABEL || label.len() > MAX_LABEL_BYTES {
            return Err(EasyError::Label);
        }
        let address = parse_address(text).map_err(EasyError::Address)?;
        let peer = address.to_peer_id().map_err(EasyError::Address)?;
        self.trust.trust_verified(peer, Caps::MESSAGE)?;
        self.labels.insert(peer, label.to_owned());
        self.node.apply_trust(&self.trust, seconds());
        if let Some(secret) = secret {
            self.node.set_psk(peer, secret);
        }
        Ok(address)
    }

    /// The contact link with a fresh shared secret in it, for a QR code that
    /// is shown in person: whoever scans it becomes a contact whose sessions
    /// are closed to a quantum computer, and the first one to use it is bound
    /// to the secret on this side. Showing another code replaces the offer.
    pub fn pairing_link(&mut self) -> Result<String, EasyError> {
        let secret = self.node.offer_pairing().map_err(EasyError::Node)?;
        let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        Ok(format!(
            "indiemesh:{}?k={hex}",
            host_text(&self.node.address()).trim_end_matches(".indie")
        ))
    }

    /// True once after the shared secrets changed: save the state.
    pub fn secrets_changed(&mut self) -> bool {
        self.node.take_psk_changed()
    }

    /// Whether sessions with this contact run under a shared secret.
    pub fn is_paired(&self, text: &str) -> bool {
        parse_address(text)
            .and_then(|a| a.to_peer_id())
            .is_ok_and(|peer| self.node.has_psk(peer))
    }

    /// Forgets the shared secret of a contact: the next pairing starts again.
    pub fn unpair(&mut self, text: &str) -> Result<(), EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        self.node.remove_psk(peer);
        Ok(())
    }

    /// Gives a contact a new name.
    pub fn rename_contact(&mut self, text: &str, label: &str) -> Result<(), EasyError> {
        let label = label.trim();
        if label.is_empty() || label.chars().count() > MAX_LABEL || label.len() > MAX_LABEL_BYTES {
            return Err(EasyError::Label);
        }
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        let known = self
            .trust
            .get(&peer)
            .is_some_and(|e| matches!(e.level(), Level::Verified | Level::Blocked));
        if !known {
            return Err(EasyError::NotContact);
        }
        self.labels.insert(peer, label.to_owned());
        Ok(())
    }

    /// The one person met since the start whose short key this is.
    fn resolve_short(&self, key: &str) -> Result<Address, EasyError> {
        let mut found = self
            .seen
            .iter()
            .map(Address::from_peer_id)
            .filter(|address| names::short_key(address) == key);
        match (found.next(), found.next()) {
            (Some(address), None) => Ok(address),
            _ => Err(EasyError::Short),
        }
    }

    /// The name this person likes to be called, as the screens show it.
    pub fn my_short(&self) -> String {
        names::short_name(self.nick.as_deref(), &self.node.address())
    }

    pub fn nick(&self) -> Option<&str> {
        self.nick.as_deref()
    }

    /// Sets the own nick; empty clears it. Nearby people ask for it after
    /// the handshake; nobody has to accept it.
    pub fn set_nick(&mut self, nick: &str) -> Result<(), EasyError> {
        let nick = nick.trim();
        if nick.is_empty() {
            self.nick = None;
            self.requests.set_nick("");
            self.server.set_claim(None);
            return Ok(());
        }
        let claim = self.node.name_claim(nick).map_err(|_| EasyError::Label)?;
        self.server.set_claim(Some(claim));
        self.nick = Some(nick.to_owned());
        self.requests.set_nick(nick);
        Ok(())
    }

    /// Refuses the person. They cannot reach this user; others can.
    pub fn block(&mut self, text: &str) -> Result<(), EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        self.trust.block(peer)?;
        self.requests.forget(&peer);
        let _ = self.node.close_peer(peer);
        self.node.apply_trust(&self.trust, seconds());
        Ok(())
    }

    pub fn unblock(&mut self, text: &str) -> Result<bool, EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        Ok(self.trust.unblock(&peer))
    }

    /// What a contact may do for this user besides messages: relay traffic, be an internet
    /// gateway. A local choice (IM-Identity: trust is a local preference), nobody is told.
    pub fn contact_caps(&self, text: &str) -> Result<(bool, bool), EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        match self.trust.get(&peer) {
            Some(e) if e.level() == Level::Verified => Ok((
                e.caps().contains(Caps::RELAY),
                e.caps().contains(Caps::GATEWAY),
            )),
            _ => Err(EasyError::NotContact),
        }
    }

    pub fn set_contact_caps(
        &mut self,
        text: &str,
        relay: bool,
        gateway: bool,
    ) -> Result<(), EasyError> {
        self.contact_caps(text)?;
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        let mut caps = Caps::MESSAGE;
        if relay {
            caps = caps.union(Caps::RELAY);
        }
        if gateway {
            caps = caps.union(Caps::GATEWAY);
        }
        self.trust.trust_verified(peer, caps)?;
        self.node.apply_trust(&self.trust, seconds());
        Ok(())
    }

    /// Silences or restores the alert sound of a contact (the messages still arrive).
    pub fn set_muted(&mut self, text: &str, on: bool) -> Result<(), EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        if !self
            .trust
            .get(&peer)
            .is_some_and(|e| e.level() == Level::Verified)
        {
            return Err(EasyError::NotContact);
        }
        if on {
            self.muted.insert(peer);
        } else {
            self.muted.remove(&peer);
        }
        Ok(())
    }

    /// Offers of files that wait for a decision, from contacts that are not muted: the apps
    /// alert when the number rises.
    pub fn file_offers(&self) -> usize {
        self.files
            .iter()
            .flat_map(Files::offered_peers)
            .filter(|peer| !self.muted.contains(peer))
            .count()
    }

    pub fn is_muted(&self, address: &Address) -> bool {
        address
            .to_peer_id()
            .is_ok_and(|peer| self.muted.contains(&peer))
    }

    /// Removes a contact; the person is neither trusted nor blocked after.
    pub fn remove_contact(&mut self, text: &str) -> Result<bool, EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        self.labels.remove(&peer);
        self.muted.remove(&peer);
        self.node.remove_psk(peer);
        let removed = self.trust.remove(&peer);
        self.node.apply_trust(&self.trust, seconds());
        Ok(removed)
    }

    /// The people in the contact list (not the blocked ones): they may open a session over the
    /// mesh and this node opens one to them when they are not connected.
    pub fn known_peers(&self) -> Vec<PeerId> {
        self.trust
            .entries()
            .filter(|entry| entry.level() == Level::Verified)
            .map(|entry| entry.peer())
            .collect()
    }

    /// People in reach right now who are neither contacts nor blocked, with
    /// the name they suggested (`nick@abc12345.indie`, or `abc..xyz12`).
    /// Trusted with nothing; the Add screen offers them.
    pub fn nearby(&self) -> Vec<(Address, String)> {
        let known: Vec<Address> = self.contacts().into_iter().map(|c| c.address).collect();
        let mut out: Vec<(Address, String)> = self
            .node
            .peers()
            .map(|peer| Address::from_peer_id(&peer))
            .filter(|address| !known.contains(address))
            .map(|address| {
                let peer = address.to_peer_id().expect("own peers are valid");
                let name = names::short_name(self.names.name_of(&peer), &address);
                (address, name)
            })
            .collect();
        // The people behind the neighbours (one hop, `who`), who are not contacts or blocked.
        for (peer, nick, _) in self.who.everybody() {
            let address = Address::from_peer_id(&peer);
            if known.contains(&address) || out.iter().any(|(a, _)| *a == address) {
                continue;
            }
            out.push((address, names::short_name(nick.as_deref(), &address)));
        }
        out
    }

    /// The people who are behind the neighbour `via` (a contact, say), who are not contacts and
    /// not neighbours themselves: the population of a bridge. Their names are hints.
    pub fn population(&self, via: &str) -> Vec<(Address, String)> {
        let Some(via) = parse_address(via)
            .ok()
            .and_then(|address| address.to_peer_id().ok())
        else {
            return Vec::new();
        };
        let known: Vec<Address> = self.contacts().into_iter().map(|c| c.address).collect();
        let direct: Vec<PeerId> = self.node.peers().collect();
        self.who
            .behind(via)
            .into_iter()
            .filter(|(peer, _)| !direct.contains(peer))
            .map(|(peer, nick)| {
                let address = Address::from_peer_id(&peer);
                (address, nick)
            })
            .filter(|(address, _)| !known.contains(address))
            .map(|(address, nick)| (address, names::short_name(nick.as_deref(), &address)))
            .collect()
    }

    /// Direct neighbours for the expert view: a name (contact label, else the
    /// suggested name) and where the link goes, and how many destinations
    /// the routing table knows.
    pub fn network(&self) -> (Vec<Neighbour>, usize) {
        let labels: Vec<Contact> = self.contacts();
        let list = self
            .node
            .peers()
            .map(|peer| {
                let address = Address::from_peer_id(&peer);
                let name = labels
                    .iter()
                    .find(|c| c.address == address)
                    .map(|c| c.label.clone())
                    .unwrap_or_else(|| names::short_name(self.names.name_of(&peer), &address));
                Neighbour {
                    peer,
                    name,
                    remote: self.node.remote(peer),
                    kind: self.node.link_kind(peer).unwrap_or(LinkKind::Routed),
                }
            })
            .collect();
        (list, self.node.known_destinations())
    }

    /// The gateways the network announces, nearest first, and whether the user allows each.
    pub fn gateways(&self) -> Vec<GatewayRow> {
        self.node
            .announced_gateways()
            .into_iter()
            .map(|(dest, metric)| {
                let entry = self
                    .trust
                    .entries()
                    .find(|e| e.level() == Level::Verified && DestId::of(&e.peer()) == dest);
                let name = entry
                    .and_then(|e| self.labels.get(&e.peer()).cloned())
                    .filter(|l| !l.is_empty())
                    .unwrap_or_else(|| {
                        dest.as_bytes()[..4]
                            .iter()
                            .map(|b| format!("{b:02x}"))
                            .collect()
                    });
                GatewayRow {
                    name,
                    metric,
                    allowed: entry.is_some_and(|e| e.caps().contains(Caps::GATEWAY)),
                }
            })
            .collect()
    }

    /// Sends a text to a contact (see `chat`); it waits if the contact is away.
    pub fn chat_send(&mut self, text: &str, message: &str) -> Result<(), EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        let known = self
            .trust
            .get(&peer)
            .is_some_and(|e| e.level() == Level::Verified);
        if !known {
            return Err(EasyError::NotContact);
        }
        let now_ms = seconds().saturating_mul(1000);
        self.chat
            .send(peer, message, now_ms)
            .map(|_| ())
            .map_err(EasyError::Chat)
    }

    /// Asks somebody who is not a contact yet to become one, with a first personal message (see
    /// `request`). The person is added as a contact here, since the user chose the address; the
    /// message appears at the top of the conversation and is sent as soon as the person can be
    /// reached, over any link or a route over the air. Nothing is granted to the other side.
    pub fn request_send(
        &mut self,
        text: &str,
        label: &str,
        message: &str,
    ) -> Result<Address, EasyError> {
        let now_ms = seconds().saturating_mul(1000);
        let probe = message.trim();
        if probe.is_empty() || probe.len() > request::MAX_MESSAGE {
            return Err(EasyError::Request(request::RequestError::InvalidMessage));
        }
        let address = self.add_contact(text, label)?;
        let peer = address.to_peer_id().map_err(EasyError::Address)?;
        let id = self
            .requests
            .send(peer, message, now_ms)
            .map_err(EasyError::Request)?;
        self.chat.note(peer, id, now_ms, true, message.trim());
        Ok(address)
    }

    /// Requests that wait for an answer: who, the name they suggest, their words.
    pub fn requests(&self) -> Vec<(Address, String, String)> {
        self.requests
            .pending()
            .iter()
            .map(|r| {
                (
                    Address::from_peer_id(&r.peer),
                    r.nick.clone(),
                    r.message.clone(),
                )
            })
            .collect()
    }

    /// Accepts a request: the sender becomes a contact (named `label`, else what they suggested)
    /// and their words open the conversation.
    pub fn request_accept(&mut self, text: &str, label: &str) -> Result<Address, EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        let request = self
            .requests
            .pending()
            .iter()
            .find(|r| r.peer == peer)
            .cloned()
            .ok_or(EasyError::NoRequest)?;
        let fallback = if request.nick.is_empty() {
            names::short_name(None, &Address::from_peer_id(&peer))
        } else {
            request.nick.clone()
        };
        let label = if label.trim().is_empty() {
            fallback.as_str()
        } else {
            label
        };
        let address = self.add_contact(&host_text(&Address::from_peer_id(&peer)), label)?;
        self.requests.take(&peer);
        let now_ms = seconds().saturating_mul(1000);
        self.chat
            .note(peer, request.id, request.time_ms, false, &request.message);
        // The contact is accepted either way. Without a secret (no randomness, too many owed) it
        // stays a contact without protection and the caller is told, so it is shown and can be
        // paired in person.
        self.requests
            .grant(&mut self.node, peer, request.id, now_ms)
            .map_err(EasyError::Request)?;
        Ok(address)
    }

    /// Call it once the state, secrets included, is saved durably: a secret that came over the
    /// network is confirmed to the sender only then.
    /// Asks for a new save of the secrets (a save failed).
    pub fn retry_secrets(&mut self) {
        self.node.mark_psk_changed();
    }

    pub fn confirm_saved(&mut self) {
        self.requests.confirm_saved(&mut self.node);
    }

    /// Declines a request; that sender is not heard again for a week.
    pub fn request_decline(&mut self, text: &str) -> Result<bool, EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        let now_ms = seconds().saturating_mul(1000);
        Ok(self.requests.decline(&peer, now_ms))
    }

    /// Pings a contact: a signal that asks for attention (see `chat`).
    pub fn chat_ping(&mut self, text: &str) -> Result<(), EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        let known = self
            .trust
            .get(&peer)
            .is_some_and(|e| e.level() == Level::Verified);
        if !known {
            return Err(EasyError::NotContact);
        }
        let now_ms = seconds().saturating_mul(1000);
        self.chat
            .ping(peer, now_ms)
            .map(|_| ())
            .map_err(EasyError::Chat)
    }

    /// A new room for `hours`; the invite link to hand out.
    pub fn room_new(&mut self, name: &str, hours: u32) -> Result<String, EasyError> {
        let now_ms = seconds().saturating_mul(1000);
        self.rooms
            .create(name, hours, now_ms)
            .map(|invite| invite.link())
            .map_err(EasyError::Room)
    }

    pub fn room_join(&mut self, link: &str) -> Result<(), EasyError> {
        let now_ms = seconds().saturating_mul(1000);
        self.rooms
            .join(link, now_ms)
            .map(|_| ())
            .map_err(EasyError::Room)
    }

    pub fn room_leave(&mut self, id: &str) -> Result<(), EasyError> {
        if let (Ok(room), Some(files)) = (self.rooms.room_id(id), self.files.as_mut()) {
            files.clear_room(&room);
        }
        self.rooms.leave(id).map_err(EasyError::Room)
    }

    pub fn room_invite(&self, id: &str) -> Result<String, EasyError> {
        self.rooms.invite(id).map_err(EasyError::Room)
    }

    pub fn room_send(&mut self, id: &str, text: &str) -> Result<(), EasyError> {
        let now_ms = seconds().saturating_mul(1000);
        self.rooms.send(id, text, now_ms).map_err(EasyError::Room)
    }

    pub fn room_read(&mut self, id: &str) -> Result<(), EasyError> {
        self.rooms.read(id).map_err(EasyError::Room)
    }

    pub fn rooms(&self) -> Vec<room::Info> {
        self.rooms.list(seconds().saturating_mul(1000))
    }

    /// The texts of a room with the name of each author: the label of a
    /// contact, else the name suggested, else the short address.
    pub fn room_log(&self, id: &str, since: u64) -> Result<Vec<(room::Entry, String)>, EasyError> {
        let list = self.rooms.log(id, since).map_err(EasyError::Room)?;
        Ok(list
            .into_iter()
            .map(|entry| {
                let who = entry.author.map_or_else(String::new, |peer| {
                    match self.labels.get(&peer).filter(|l| !l.is_empty()) {
                        Some(label) => label.clone(),
                        None => names::short_name(
                            self.names.name_of(&peer),
                            &Address::from_peer_id(&peer),
                        ),
                    }
                });
                (entry.clone(), who)
            })
            .collect())
    }

    /// Marks a conversation as read.
    pub fn chat_read(&mut self, text: &str) -> Result<(), EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        self.chat.mark_read(&peer);
        Ok(())
    }

    /// People with unread messages and how many.
    pub fn unread(&self) -> Vec<(Address, usize)> {
        self.chat
            .unread()
            .into_iter()
            .map(|(peer, n)| (Address::from_peer_id(&peer), n))
            .collect()
    }

    /// True once after the chats changed, so that the caller saves the state.
    pub fn chat_changed(&mut self) -> bool {
        let rooms = self.rooms.take_changed() | self.requests.take_changed();
        let files = self.files.as_mut().is_some_and(Files::take_changed);
        self.chat.take_changed() || rooms || files
    }

    /// The messages of one conversation with a counter above `since`.
    pub fn chat_log(&self, text: &str, since: u64) -> Result<Vec<chat::Entry>, EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        Ok(self.chat.log(&peer, since).into_iter().cloned().collect())
    }

    /// Conversations, newest first, with the counter of the newest message.
    pub fn chats(&self) -> Vec<(Address, u64)> {
        self.chat
            .chats()
            .into_iter()
            .map(|(peer, newest)| (Address::from_peer_id(&peer), newest))
            .collect()
    }

    /// One line per conversation for the message list, newest first.
    pub fn chat_summaries(&self) -> Vec<ChatSummary> {
        let mut list: Vec<ChatSummary> = self
            .chat
            .summaries()
            .into_iter()
            .map(|(peer, e, unread)| ChatSummary {
                address: Address::from_peer_id(&peer),
                counter: e.counter,
                time_ms: e.time_ms,
                outgoing: e.outgoing,
                delivered: e.delivered,
                ping: e.ping,
                file: false,
                text: e.text.clone(),
                unread,
            })
            .collect();
        // A file newer than the newest text is the newest entry of its conversation.
        for file in self.files.iter().flat_map(Files::newest_per_peer) {
            let address = Address::from_peer_id(&file.peer);
            match list.iter_mut().find(|s| s.address == address) {
                Some(s) if s.time_ms >= file.time_ms => {}
                found => {
                    let (counter, unread) =
                        found.as_ref().map_or((0, 0), |s| (s.counter, s.unread));
                    let entry = ChatSummary {
                        address,
                        counter,
                        time_ms: file.time_ms,
                        outgoing: file.outgoing,
                        delivered: false,
                        ping: false,
                        file: true,
                        text: file.name.clone(),
                        unread,
                    };
                    match found {
                        Some(s) => *s = entry,
                        None => list.push(entry),
                    }
                }
            }
        }
        list
    }

    pub fn chat_clear(&mut self, text: &str) -> Result<(), EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        self.chat.clear(&peer);
        if let Some(files) = &mut self.files {
            files.clear(&peer);
        }
        Ok(())
    }

    /// Turns on files in chat; they are kept in `dir`.
    pub fn set_file_dir(&mut self, dir: std::path::PathBuf) -> Result<(), EasyError> {
        let mut files = Files::new(dir).map_err(|_| EasyError::File(file::FileError::Io))?;
        // A list that cannot be read is dropped; the files stay in the folder.
        let _ = files.restore(&std::mem::take(&mut self.saved_files));
        self.files = Some(files);
        Ok(())
    }

    fn files_mut(&mut self) -> Result<&mut Files, EasyError> {
        self.files
            .as_mut()
            .ok_or(EasyError::File(file::FileError::NoFile))
    }

    /// Sends the file at `path` to a contact under the display name `name`.
    pub fn file_send(
        &mut self,
        text: &str,
        name: &str,
        path: &std::path::Path,
    ) -> Result<String, EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        if !self
            .trust
            .get(&peer)
            .is_some_and(|e| e.level() == Level::Verified)
        {
            return Err(EasyError::NotContact);
        }
        let id = self
            .files_mut()?
            .send(peer, name, path, seconds().saturating_mul(1000))
            .map_err(EasyError::File)?;
        Ok(file::id_text(&id))
    }

    pub fn file_accept(&mut self, id: &str) -> Result<(), EasyError> {
        let id = file::parse_id(id).ok_or(EasyError::File(file::FileError::NoFile))?;
        self.files_mut()?.accept(&id).map_err(EasyError::File)
    }

    pub fn file_refuse(&mut self, id: &str) -> Result<(), EasyError> {
        let id = file::parse_id(id).ok_or(EasyError::File(file::FileError::NoFile))?;
        self.files_mut()?.refuse(&id).map_err(EasyError::File)
    }

    pub fn file_remove(&mut self, id: &str) -> Result<(), EasyError> {
        let id = file::parse_id(id).ok_or(EasyError::File(file::FileError::NoFile))?;
        self.files_mut()?.remove(&id);
        Ok(())
    }

    /// Shares the file at `path` with the members of a room heard lately (at most eight).
    /// The result is the file id and the number of members it goes to.
    pub fn room_file_send(
        &mut self,
        room: &str,
        name: &str,
        path: &std::path::Path,
    ) -> Result<(String, usize), EasyError> {
        let now_ms = seconds().saturating_mul(1000);
        let id = self.rooms.room_id(room).map_err(EasyError::Room)?;
        let members = self.rooms.members(room, now_ms).map_err(EasyError::Room)?;
        let keys = self.rooms.keys();
        let files = self.files_mut()?;
        files.set_room_keys(keys);
        let count = members.len().min(file::ROOM_RECIPIENTS);
        let file = files
            .send_room(&members, id, name, path, now_ms)
            .map_err(EasyError::File)?;
        Ok((file::id_text(&file), count))
    }

    /// Files shared in a room, each with the name of its author (empty for the own ones).
    pub fn room_files(&self, room: &str) -> Result<Vec<(file::Info, String)>, EasyError> {
        let id = self.rooms.room_id(room).map_err(EasyError::Room)?;
        let Some(files) = &self.files else {
            return Ok(Vec::new());
        };
        Ok(files
            .list_room(&id)
            .into_iter()
            .map(|info| {
                let who = if info.outgoing {
                    String::new()
                } else {
                    match self.labels.get(&info.peer).filter(|l| !l.is_empty()) {
                        Some(label) => label.clone(),
                        None => names::short_name(
                            self.names.name_of(&info.peer),
                            &Address::from_peer_id(&info.peer),
                        ),
                    }
                };
                (info, who)
            })
            .collect())
    }

    /// Transfers with one contact, oldest first.
    pub fn file_list(&self, text: &str) -> Result<Vec<file::Info>, EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        Ok(self
            .files
            .as_ref()
            .map(|f| f.list(&peer))
            .unwrap_or_default())
    }

    /// Where a finished file lies, for the system viewer or a copy.
    pub fn file_path(&self, id: &str) -> Option<std::path::PathBuf> {
        let id = file::parse_id(id)?;
        self.files.as_ref()?.stored_path(&id)
    }

    /// Contacts and blocked people, sorted by label.
    pub fn contacts(&self) -> Vec<Contact> {
        let online: Vec<PeerId> = self.node.peers().collect();
        let mut list: Vec<Contact> = self
            .trust
            .entries()
            .filter(|entry| matches!(entry.level(), Level::Verified | Level::Blocked))
            .map(|entry| {
                let peer = entry.peer();
                Contact {
                    address: Address::from_peer_id(&peer),
                    label: self.labels.get(&peer).cloned().unwrap_or_default(),
                    blocked: entry.level() == Level::Blocked,
                    online: online.contains(&peer),
                    repair: self.node.needs_repair(peer),
                    muted: self.muted.contains(&peer),
                    last_seen: (!online.contains(&peer))
                        .then(|| self.last_online.get(&peer).copied())
                        .flatten(),
                }
            })
            .collect();
        list.sort_by(|a, b| {
            a.label
                .cmp(&b.label)
                .then(a.address.encode().cmp(&b.address.encode()))
        });
        list
    }

    /// Lets the node work for `time`: links, channels, routing.
    pub fn poll(&mut self, time: Duration) -> Vec<Event> {
        let events = self.node.poll(time);
        self.meet(&events);
        let now_ms = seconds().saturating_mul(1000);
        self.chat.poll(&mut self.node, &self.trust, &events, now_ms);
        for (peer, id) in self
            .requests
            .poll(&mut self.node, &self.trust, &events, now_ms)
        {
            self.chat.mark_delivered(&peer, id);
        }
        self.rooms.poll(&mut self.node, &events, now_ms);
        let trust = &self.trust;
        self.who.poll(&mut self.node, &events, &self.names, |peer| {
            trust
                .get(&peer)
                .is_some_and(|e| e.level() == Level::Blocked)
        });
        if let Some(files) = &mut self.files {
            files.set_room_keys(self.rooms.keys());
            files.poll(&mut self.node, &self.trust, &events, now_ms);
        }
        events
    }

    /// Lists every new neighbour and asks it for the name it suggests. A
    /// neighbour that returns is asked again; one that suggests nothing is
    /// shown by its short address.
    fn meet(&mut self, events: &[Event]) {
        self.server.poll(&mut self.node, events);
        for event in events {
            if let Event::PeerClosed(peer) = event {
                if self
                    .trust
                    .get(peer)
                    .is_some_and(|e| e.level() == Level::Verified)
                {
                    self.last_online.insert(*peer, seconds());
                }
                self.asked.remove(peer);
                self.queries.retain(|query| query.peer() != *peer);
            }
        }
        let peers: Vec<PeerId> = self.node.peers().collect();
        for peer in peers {
            if !self.asked.insert(peer) {
                continue;
            }
            if !self.seen.contains(&peer) {
                if self.seen.len() >= MAX_SEEN {
                    self.seen.remove(0);
                }
                self.seen.push(peer);
            }
            if let Ok(query) = NameQuery::open(&mut self.node, peer) {
                self.queries.push(query);
            }
        }
        let (node, names) = (&mut self.node, &mut self.names);
        self.queries.retain_mut(|query| match query.poll(node) {
            Ok(None) => true,
            Ok(Some(claim)) => {
                names.add(&claim);
                false
            }
            Err(_) => false,
        });
    }
}

/// `<address>.indie` for an address.
pub fn host_text(address: &Address) -> String {
    let text = address.encode();
    format!("{}.indie", String::from_utf8_lossy(&text))
}

/// Splits `?k=<64 hex digits>` (a pairing code) off a contact link.
fn split_secret(text: &str) -> Result<(&str, Option<[u8; 32]>), EasyError> {
    let Some((head, tail)) = text.split_once("?k=") else {
        return Ok((text, None));
    };
    let bad = || EasyError::Address(AddressError::InvalidHost);
    let tail = tail.trim();
    if tail.len() != 64 || !tail.is_ascii() {
        return Err(bad());
    }
    let mut secret = [0u8; 32];
    for (byte, pair) in secret.iter_mut().zip(tail.as_bytes().chunks(2)) {
        let pair = std::str::from_utf8(pair).map_err(|_| bad())?;
        *byte = u8::from_str_radix(pair, 16).map_err(|_| bad())?;
    }
    Ok((head, Some(secret)))
}

/// Accepts the bare address text or `[service.]<address>.indie`.
fn parse_address(text: &str) -> Result<Address, AddressError> {
    let text = text.trim();
    // The portable contact link (IM-Identity: address).
    let text = match text.get(..10) {
        Some(head) if head.eq_ignore_ascii_case("indiemesh:") => &text[10..],
        _ => text,
    };
    match parse_host(text.as_bytes()) {
        Ok(host) => Ok(host.address),
        Err(AddressError::InvalidHost) => Address::decode(text.as_bytes()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests;
