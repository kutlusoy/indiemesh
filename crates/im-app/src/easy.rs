//! The simple mode of the application interface (IM-Clients: simple mode): one value to
//! start, one status for the screen, and a contact list. Nothing here adds
//! protocol; it composes `Node`, the trust store and routing with the
//! default policy. Expert code keeps using `Node` through `node` and
//! `node_mut`.

use crate::{Config, Error, Node, RouterConfig};
mod state;
use im_core::{
    address::{parse_host, Address, AddressError},
    identity::{IdentityKey, PeerId},
    trust::{Caps, Level, TrustError, TrustStore},
};
pub use state::StateError;
use std::{
    collections::HashMap,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const MAX_CONTACTS: usize = 64;
pub const MAX_LABEL: usize = 64;
const MAX_LABEL_BYTES: usize = 255;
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

/// A contact as the screen lists it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Contact {
    pub address: Address,
    pub label: String,
    pub blocked: bool,
    /// Connected right now.
    pub online: bool,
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
        })
    }

    /// Like `start`, without routing: for embedders that turn routing on
    /// themselves (the C interface of the expert mode).
    pub fn bare(identity: IdentityKey) -> Result<Self, Error> {
        let local = identity.peer_id().map_err(|_| Error::InvalidConfig)?;
        Ok(Self {
            limits: Limits::default(),
            node: Node::new(identity, Config::default())?,
            trust: TrustStore::new(local),
            labels: HashMap::new(),
            settings: Settings::default(),
            backup: BackupReminder::default(),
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
        let label = label.trim();
        if label.is_empty() || label.chars().count() > MAX_LABEL || label.len() > MAX_LABEL_BYTES {
            return Err(EasyError::Label);
        }
        let address = parse_address(text).map_err(EasyError::Address)?;
        let peer = address.to_peer_id().map_err(EasyError::Address)?;
        self.trust.trust_verified(peer, Caps::MESSAGE)?;
        self.labels.insert(peer, label.to_owned());
        self.node.apply_trust(&self.trust, seconds());
        Ok(address)
    }

    /// Refuses the person. They cannot reach this user; others can.
    pub fn block(&mut self, text: &str) -> Result<(), EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        self.trust.block(peer)?;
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

    /// Removes a contact; the person is neither trusted nor blocked after.
    pub fn remove_contact(&mut self, text: &str) -> Result<bool, EasyError> {
        let peer = parse_address(text)
            .and_then(|a| a.to_peer_id())
            .map_err(EasyError::Address)?;
        self.labels.remove(&peer);
        let removed = self.trust.remove(&peer);
        self.node.apply_trust(&self.trust, seconds());
        Ok(removed)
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
    pub fn poll(&mut self, time: Duration) -> Vec<crate::Event> {
        self.node.poll(time)
    }
}

/// `<address>.indie` for an address.
pub fn host_text(address: &Address) -> String {
    let text = address.encode();
    format!("{}.indie", String::from_utf8_lossy(&text))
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
