use crate::frame::{self, Frame, MAX_BODY};
use crate::link::{Link, LinkFailure};
use crate::radio::RadioLink;
use crate::routed::{self, Handshake, RoutedLink, Step};
use crate::served::ServedLink;
use crate::{Mode, Reason, ServiceId, TopicId};
use im_core::{
    address::Address,
    identity::{IdentityKey, PeerId},
    trust::{Caps, TrustStore},
};
use im_discovery::Discovery;
use im_link::{
    admission::Admission,
    tcp::{LinkError, TcpLink},
    udp::{listener, stream::UdpStreamLink, UdpError, UdpLink},
    PskRules,
};
use im_route::{
    router::{Output, Router, RouterConfig, SendError},
    table::NeighbourId,
    wire::DestId,
};
use im_session::{open::cookie::CookieGate, EntropyError, Psk};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    net::{SocketAddr, TcpStream, UdpSocket},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Bounds of one node. Nothing grows beyond them.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub max_peers: usize,
    pub max_channels_per_peer: usize,
    pub max_listeners: usize,
    /// Receive window granted per channel, in bytes.
    pub window: u32,
    pub max_events: usize,
    pub io_timeout: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_peers: 16,
            max_channels_per_peer: 32,
            max_listeners: 16,
            window: 16 * 1024,
            max_events: 256,
            io_timeout: Duration::from_secs(2),
        }
    }
}

#[derive(Debug)]
pub enum Error {
    /// A topic message was too large or no neighbour could take it.
    TopicNotSent,
    Link(LinkError),
    Udp(UdpError),
    InvalidConfig,
    PeerLimit,
    DuplicatePeer,
    /// Internet links are switched off (`set_local_only`) and the link comes from a public address.
    InternetOff,
    SelfConnection,
    NoPeer,
    NoChannel,
    ChannelLimit,
    /// A contact that has a shared secret is connected only as a neighbour (it came without the
    /// secret): protected services are not served to it.
    Unprotected,
    ListenerLimit,
    ChannelIdsExhausted,
    /// The channel is not open for this operation.
    WrongState,
    /// No credit or queue space now; try again after a `Writable` event.
    WouldBlock,
    TooLarge,
    /// Empty messages are not allowed; they would look like the end of the channel.
    EmptyMessage,
    BufferTooSmall,
    /// The peer is reached over a datagram link, which has no channels.
    Unreliable,
    /// A datagram was not sent; the link is intact.
    NotSent,
    /// Routing is not enabled on this node.
    RoutingOff,
    /// No route to the destination (yet).
    NoRoute,
    /// The routing queue is full.
    Congested,
}

impl From<LinkError> for Error {
    fn from(error: LinkError) -> Self {
        Self::Link(error)
    }
}

impl From<UdpError> for Error {
    fn from(error: UdpError) -> Self {
        Self::Udp(error)
    }
}

impl From<LinkFailure> for Error {
    fn from(failure: LinkFailure) -> Self {
        match failure {
            LinkFailure::Tcp(error) => Self::Link(error),
            LinkFailure::Udp(error) => Self::Udp(error),
        }
    }
}

/// Who may use which secret: each contact its own, the open pairing code only a new one.
fn rules_of(psks: &HashMap<PeerId, Psk>, pairing: Option<Psk>) -> PskRules {
    let mut rules = PskRules::new(pairing);
    for (peer, secret) in psks {
        rules.bind(*peer, vec![*secret], false);
    }
    rules
}

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ChannelId {
    peer: PeerId,
    id: u32,
}

impl ChannelId {
    pub fn peer(&self) -> PeerId {
        self.peer
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    /// A remote opened a channel to a service this node listens on.
    /// Answer with `accept` or `reject`.
    Incoming {
        channel: ChannelId,
        service: ServiceId,
        mode: Mode,
    },
    Accepted(ChannelId),
    Rejected(ChannelId, Reason),
    /// Data may be readable. Events are hints and can be stale: a later
    /// `receive` may report `WouldBlock` or, after the channel ended, `NoChannel`.
    Readable(ChannelId),
    Writable(ChannelId),
    /// The remote finished sending; remaining data can still be read.
    RemoteFinished(ChannelId),
    /// The channel was aborted by the remote or by a protocol violation.
    Reset(ChannelId),
    Datagram {
        peer: PeerId,
        service: ServiceId,
        data: Vec<u8>,
    },
    PeerClosed(PeerId),
    /// An end-to-end session over the mesh is up (`connect_routed` or an
    /// accepted one). The peer is usable like any other.
    Connected(PeerId),
    /// `connect_routed` gave up: no answer, or the identity did not match.
    RoutedFailed(DestId),
    /// A frame that was routed to this node over one or more hops. The
    /// routers on the way do not authenticate `source`: it is a hint, and
    /// applications must authenticate end to end.
    Routed {
        source: DestId,
        payload: Vec<u8>,
    },
    /// A signed message on a subscribed topic (`subscribe`). The publisher's
    /// key signed it, so `publisher` is authentic; the message may still be
    /// old, because relays do not know the time.
    Topic(TopicMessage),
    /// A direct peer sent an address book payload (`send_peers`). The content
    /// is unverified; see `book::Payload::decode`.
    Peers {
        peer: PeerId,
        data: Vec<u8>,
    },
    /// A direct peer sent a question or answer of the update transport (`send_update`). The
    /// content is unverified; see `im_update::fetch`.
    Update {
        peer: PeerId,
        data: Vec<u8>,
    },
}

/// A verified message of a topic (IM-Applications: programs).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TopicMessage {
    pub topic: TopicId,
    pub publisher: PeerId,
    /// Counts up per publisher; a number the application has seen is stale.
    pub sequence: u32,
    pub payload: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum State {
    /// We sent OPEN and wait for the answer.
    Opening,
    /// The remote sent OPEN and the application has not answered yet.
    Pending,
    Open,
}

struct Chan {
    service: ServiceId,
    mode: Mode,
    state: State,
    /// Bytes we may still send.
    credit: u64,
    /// Bytes the remote may still send to us.
    allowance: u64,
    /// The window the remote granted in total; credit never exceeds it.
    peer_window: u32,
    queue: VecDeque<Vec<u8>>,
    offset: usize,
    local_fin: bool,
    remote_fin: bool,
}

impl Chan {
    fn new(service: ServiceId, mode: Mode, state: State, window: u32) -> Self {
        Self {
            service,
            mode,
            state,
            credit: 0,
            allowance: u64::from(window),
            peer_window: 0,
            queue: VecDeque::new(),
            offset: 0,
            local_fin: false,
            remote_fin: false,
        }
    }

    fn drained(&self) -> bool {
        self.queue.is_empty()
    }
}

/// How a session reaches the other node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    Tcp,
    Udp,
    /// An IP link made by a direct carrier without a router (Wi-Fi Aware).
    Direct,
    /// A BLE GATT connection.
    Ble,
    /// Another radio (LoRa, ESP-NOW).
    Radio,
    /// Through other nodes, not a link of its own.
    Routed,
}

impl LinkKind {
    /// How much a link is preferred to another one to the same peer, smaller is better: a link
    /// in the shared network, then a direct IP link, then BLE, then another radio. A session over
    /// the mesh is no link and never replaces one.
    pub fn rank(self) -> u8 {
        match self {
            Self::Tcp | Self::Udp => 0,
            Self::Direct => 1,
            Self::Ble => 2,
            Self::Radio => 3,
            Self::Routed => 4,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
            Self::Direct => "direct",
            Self::Ble => "ble",
            Self::Radio => "radio",
            Self::Routed => "routed",
        }
    }
}

struct Peer {
    id: PeerId,
    link: Link,
    channels: HashMap<u32, Chan>,
    /// Channels this side reset lately; frames already on the way for them are dropped.
    reset: VecDeque<u32>,
    next_id: u32,
    neighbour: Option<NeighbourId>,
    /// This node dialed the link. Of two links between the same pair, the one
    /// dialed by the smaller identifier survives on both ends.
    /// `None` when the embedder attached the link and the direction is unknown.
    outbound: Option<bool>,
    /// This session ran without the secret although one is held for the contact: it is a
    /// neighbour session, whatever is stored. Set when the session is added, never by a refused one.
    plain: bool,
    direct: bool,
}

impl Peer {
    fn kind(&self) -> LinkKind {
        Self::kind_of(&self.link, self.direct)
    }

    fn kind_of(link: &Link, direct: bool) -> LinkKind {
        match link {
            Link::Tcp(_) | Link::UdpStream(_) | Link::Udp(_) | Link::Served(_) if direct => {
                LinkKind::Direct
            }
            Link::Tcp(_) => LinkKind::Tcp,
            Link::Udp(_) | Link::UdpStream(_) | Link::Served(_) => LinkKind::Udp,
            Link::Radio(link) if link.class() == im_radio::BLE => LinkKind::Ble,
            Link::Radio(_) => LinkKind::Radio,
            Link::Routed(_) => LinkKind::Routed,
        }
    }

    /// The side with the smaller identifier uses odd channel numbers, so that
    /// both sides can open channels without coordination.
    fn parity(local: PeerId, remote: PeerId) -> u32 {
        if local.as_bytes() < remote.as_bytes() {
            1
        } else {
            2
        }
    }

    fn remote_parity(&self, local: PeerId) -> u32 {
        3 - Self::parity(local, self.id)
    }
}

/// An identity that offers a service, as the directory shows it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Provider {
    pub dest: DestId,
    /// Relays between this node and the provider.
    pub hops: u8,
    /// Routing metric of the best route (lower is better).
    pub metric: u16,
}

/// The mark is a multiple of this, at least one block above the sequence: it changes once in a
/// block of announcements (one every 20 s on IP links: about two days), not at every save, and
/// leaves that many announcements between two times the state is kept.
const SEQUENCE_BLOCK: u32 = 8_192;
/// Contacts that may open sessions over the mesh.
pub const MAX_ROUTE_CONTACTS: usize = 1024;

pub struct Node {
    identity: IdentityKey,
    /// The sequence mark that was read from the state (`raise_sequence`).
    sequence_floor: u32,
    local: PeerId,
    config: Config,
    admission: Admission,
    gate: CookieGate,
    peers: Vec<Peer>,
    offered: Vec<[u8; crate::SERVICE_LEN]>,
    endpoint_entries: Vec<[u8; crate::SERVICE_LEN]>,
    /// Topics the node hears whatever `subscribe` is given (the update announcements).
    kept_topics: Vec<[u8; crate::SERVICE_LEN]>,
    listeners: HashSet<ServiceId>,
    events: VecDeque<Event>,
    routing: Option<Routing>,
    handshakes: BTreeMap<DestId, Handshake>,
    accept_policy: Option<Box<dyn Fn(PeerId) -> bool + Send>>,
    /// Contacts that may open a session over the mesh (`set_route_contacts`), next to the policy.
    route_contacts: HashSet<PeerId>,
    /// Identities the local trust store prefers as forwarders.
    relay_preferred: HashSet<PeerId>,
    /// Earliest next dial and failures so far, per discovered identity.
    dial_backoff: HashMap<PeerId, (u64, u32)>,
    udp_server: Option<UdpServer>,
    /// Where each direct peer was reached from or to (IM-Routing: address book).
    remotes: HashMap<PeerId, SocketAddr>,
    /// The next link added comes from a direct carrier (`connect_direct`, `accept_direct`).
    direct_next: bool,
    local_only: bool,
    /// The secret shared with each contact: permanent until replaced by hand.
    psks: HashMap<PeerId, Psk>,
    /// A secret offered in a pairing code that nobody has used yet.
    pairing: Option<Psk>,
    strict_psk: bool,
    psk_changed: bool,
    /// Contacts with a secret that last met this node in a plain session.
    unpaired: HashSet<PeerId>,
    /// Contacts whose next dial is a plain one: the dial under the secret failed, and a plain
    /// neighbour link is made instead (`limited`, no protected services).
    plain_next: HashSet<PeerId>,
    /// The contact of a routed dial under a secret, to note how it ended.
    dialing: BTreeMap<DestId, PeerId>,
    /// Secrets of radio sessions to renew once the peer has proved the session.
    unconfirmed: HashMap<PeerId, (Option<Psk>, Option<Psk>)>,
}

struct UdpServer {
    listener: listener::UdpListener,
    policy: Box<dyn Fn(PeerId) -> bool + Send>,
}

struct Routing {
    router: Router,
    started: Instant,
    /// Added to the elapsed time, so that clocks stay comparable after a restart.
    base_ms: u64,
}

impl Routing {
    fn now(&self) -> u64 {
        self.base_ms + self.started.elapsed().as_millis() as u64
    }
}

enum Violation {
    Frame,
    Protocol,
    /// The peer was already removed by a failed send.
    Gone,
}

impl Node {
    pub fn new(identity: IdentityKey, config: Config) -> Result<Self, Error> {
        if config.max_peers == 0
            || config.max_channels_per_peer == 0
            || config.window == 0
            || config.max_events == 0
            || config.io_timeout.is_zero()
        {
            return Err(Error::InvalidConfig);
        }
        let local = identity.peer_id().map_err(|_| Error::InvalidConfig)?;
        Ok(Self {
            identity,
            local,
            config,
            admission: Admission::default(),
            gate: CookieGate::from_entropy(entropy).map_err(|_| Error::InvalidConfig)?,
            peers: Vec::new(),
            offered: Vec::new(),
            endpoint_entries: Vec::new(),
            kept_topics: Vec::new(),
            listeners: HashSet::new(),
            events: VecDeque::new(),
            routing: None,
            sequence_floor: 0,
            handshakes: BTreeMap::new(),
            accept_policy: None,
            route_contacts: HashSet::new(),
            relay_preferred: HashSet::new(),
            dial_backoff: HashMap::new(),
            udp_server: None,
            remotes: HashMap::new(),
            direct_next: false,
            local_only: false,
            psks: HashMap::new(),
            pairing: None,
            strict_psk: true,
            psk_changed: false,
            unpaired: HashSet::new(),
            unconfirmed: HashMap::new(),
            plain_next: HashSet::new(),
            dialing: BTreeMap::new(),
        })
    }

    pub fn peer_id(&self) -> PeerId {
        self.local
    }

    pub fn address(&self) -> Address {
        Address::from_peer_id(&self.local)
    }

    /// The name this node likes to be called, signed with its identity.
    pub fn name_claim(
        &self,
        name: &str,
    ) -> Result<crate::names::NameClaim, crate::names::NameError> {
        crate::names::NameClaim::sign(&self.identity, name)
    }

    pub fn peers(&self) -> impl Iterator<Item = PeerId> + '_ {
        self.peers.iter().map(|peer| peer.id)
    }

    /// What carries the session with `peer`.
    pub fn link_kind(&self, peer: PeerId) -> Option<LinkKind> {
        self.peers.iter().find(|p| p.id == peer).map(Peer::kind)
    }

    /// The network address a direct peer is connected to, if it has one.
    pub fn remote(&self, peer: PeerId) -> Option<SocketAddr> {
        self.remotes.get(&peer).copied()
    }

    /// The most octets of an address book payload that one frame to `peer` carries
    /// (`Payload::encode_within`); radio links have small frames.
    pub fn peers_limit(&self, peer: PeerId) -> Option<usize> {
        let index = self.index(peer).ok()?;
        Some(
            self.peers[index]
                .link
                .max_frame()
                .saturating_sub(frame::HEADER_LEN),
        )
    }

    /// Sends an address book payload (`book::Payload`) to a direct peer; the
    /// peer answers with `Event::Peers`. Only reliable links carry it.
    pub fn send_peers(&mut self, peer: PeerId, data: &[u8]) -> Result<(), Error> {
        let index = self.index(peer)?;
        self.transmit(index, &Frame::Peers { data })
    }

    /// Sends a question or answer of the update transport (`im_update::fetch`) to a direct peer;
    /// the peer sees `Event::Update`. Any link carries it, radio links too (parts are small).
    pub fn send_update(&mut self, peer: PeerId, data: &[u8]) -> Result<(), Error> {
        let index = self.index(peer)?;
        self.transmit(index, &Frame::Update { data })
    }

    pub fn listen(&mut self, service: ServiceId) -> Result<(), Error> {
        if !self.listeners.contains(&service) && self.listeners.len() >= self.config.max_listeners {
            return Err(Error::ListenerLimit);
        }
        self.listeners.insert(service);
        Ok(())
    }

    pub fn unlisten(&mut self, service: ServiceId) {
        self.listeners.remove(&service);
    }

    /// Opens the open-profile handshake as initiator. `expected` pins the peer.
    pub fn connect_tcp(
        &mut self,
        stream: TcpStream,
        expected: Option<PeerId>,
        timeout: Duration,
    ) -> Result<PeerId, Error> {
        self.check_capacity()?;
        let remote = stream.peer_addr().ok();
        let made = match self.secret_of(expected) {
            Some(psk) => TcpLink::initiate_open_psk(stream, &self.identity, expected, psk, timeout),
            None => TcpLink::initiate_open(stream, &self.identity, expected, timeout),
        };
        let link = self.dialed(expected, made)?;
        let next = link.next_psk();
        let id = self.add_from(Link::Tcp(Box::new(link)), Some(true), remote)?;
        self.note_session(id, None, next);
        self.note_remote(id, remote);
        Ok(id)
    }

    /// Like `connect_tcp` for a stream of a direct carrier (Wi-Fi Aware): the session is of
    /// kind `Direct`, which a link in the shared network replaces and which replaces BLE.
    pub fn connect_direct(
        &mut self,
        stream: TcpStream,
        expected: Option<PeerId>,
        timeout: Duration,
    ) -> Result<PeerId, Error> {
        self.direct_next = true;
        let result = self.connect_tcp(stream, expected, timeout);
        self.direct_next = false;
        result
    }

    /// Like `accept_tcp` for a stream of a direct carrier.
    pub fn accept_direct<F>(
        &mut self,
        stream: TcpStream,
        policy: F,
        timeout: Duration,
    ) -> Result<PeerId, Error>
    where
        F: FnOnce(PeerId) -> bool,
    {
        self.direct_next = true;
        let result = self.accept_tcp(stream, policy, timeout);
        self.direct_next = false;
        result
    }

    /// Accepts an unknown initiator; `policy` decides on its identity.
    pub fn accept_tcp<F>(
        &mut self,
        stream: TcpStream,
        policy: F,
        timeout: Duration,
    ) -> Result<PeerId, Error>
    where
        F: FnOnce(PeerId) -> bool,
    {
        self.check_capacity()?;
        let remote = stream.peer_addr().ok();
        let rules = self.psk_rules();
        let secrets = rules.secrets();
        // A secret is valid only for the contact it belongs to. A plain session of a contact
        // that has one is a neighbour only (`limited`).
        let policy = |peer: PeerId, used: Option<Psk>| rules.admits(peer, used) && policy(peer);
        let link = TcpLink::accept_open_psk(
            &self.admission,
            stream,
            &self.identity,
            &secrets,
            policy,
            timeout,
        );
        let link = link?;
        let (used, next) = (link.used_psk(), link.next_psk());
        let id = self.add_from(Link::Tcp(Box::new(link)), Some(false), remote)?;
        self.note_session(id, used, next);
        self.note_remote(id, remote);
        Ok(id)
    }

    fn settle_radio_secrets(&mut self) {
        if self.unconfirmed.is_empty() {
            return;
        }
        let live: HashMap<PeerId, bool> = self
            .peers
            .iter()
            .map(|p| (p.id, p.link.confirmed()))
            .collect();
        let pending = std::mem::take(&mut self.unconfirmed);
        for (peer, (used, next)) in pending {
            match live.get(&peer) {
                Some(true) => self.note_session(peer, used, next),
                Some(false) => {
                    self.unconfirmed.insert(peer, (used, next));
                }
                None => {}
            }
        }
    }

    fn psk_rules(&self) -> PskRules {
        rules_of(&self.psks, self.pairing)
    }

    fn secret_of(&self, peer: Option<PeerId>) -> Option<Psk> {
        let peer = peer?;
        if self.plain_next.contains(&peer) {
            return None;
        }
        self.psks.get(&peer).copied()
    }

    /// Sets the secret shared with a contact (from an invitation); sessions
    /// with that contact then run under it and renew it, and plain sessions
    /// with it are refused.
    pub fn set_psk(&mut self, peer: PeerId, psk: Psk) {
        self.psk_changed = true;
        self.psks.insert(peer, psk);
        self.plain_next.remove(&peer);
        // A stored secret is no proof: a session that is up now was not made under it.
        let mut live = false;
        for entry in self.peers.iter_mut().filter(|p| p.id == peer) {
            entry.plain = true;
            live = true;
        }
        if live {
            self.unpaired.insert(peer);
            self.revoke_protected(peer);
        } else {
            self.unpaired.remove(&peer);
        }
    }

    pub fn has_psk(&self, peer: PeerId) -> bool {
        self.psks.contains_key(&peer)
    }

    /// Forgets the secret: the contact must pair again.
    pub fn remove_psk(&mut self, peer: PeerId) {
        self.psk_changed = true;
        self.psks.remove(&peer);
        self.plain_next.remove(&peer);
        self.unpaired.remove(&peer);
        for entry in self.peers.iter_mut().filter(|p| p.id == peer) {
            entry.plain = false;
        }
    }

    /// True once after the secrets changed: the state is to be saved.
    /// True when the last session with `peer` was plain although a secret is
    /// shared with it: one side lost the secret, so pair again in person.
    pub fn needs_repair(&self, peer: PeerId) -> bool {
        self.unpaired.contains(&peer)
    }

    pub fn mark_psk_changed(&mut self) {
        self.psk_changed = true;
    }

    pub fn take_psk_changed(&mut self) -> bool {
        std::mem::take(&mut self.psk_changed)
    }

    /// The secrets to keep across restarts: contact and secret.
    pub fn psk_state(&self) -> Vec<(PeerId, Psk)> {
        self.psks.iter().map(|(peer, p)| (*peer, *p)).collect()
    }

    pub fn restore_psk(&mut self, peer: PeerId, secret: Psk) {
        self.psks.insert(peer, secret);
    }

    /// A pairing code that nobody has used yet: the secret in it is accepted
    /// from whoever scans it, and binds to that contact on first use.
    pub fn offer_pairing(&mut self) -> Result<Psk, Error> {
        let mut secret = [0; 32];
        entropy(&mut secret).map_err(|_| Error::InvalidConfig)?;
        self.pairing = Some(secret);
        Ok(secret)
    }

    pub fn pairing_open(&self) -> bool {
        self.pairing.is_some()
    }

    /// In strict mode (the default) a contact that has a shared secret is not served without
    /// it. A secret is valid in either mode only for the contact it belongs to.
    pub fn set_strict_psk(&mut self, strict: bool) {
        self.strict_psk = strict;
        let limited: Vec<PeerId> = self
            .peers
            .iter()
            .map(|p| p.id)
            .filter(|p| self.limited(*p))
            .collect();
        for peer in limited {
            self.revoke_protected(peer);
        }
    }

    /// A contact with a shared secret that is connected without it: a neighbour for the mesh
    /// (routes, forwarding, discovery), not a contact. The one place that decides it.
    pub fn limited(&self, peer: PeerId) -> bool {
        self.strict_psk
            && self.psks.contains_key(&peer)
            && self.peers.iter().any(|p| p.id == peer && p.plain)
    }

    /// Whether `service` is withheld from `peer`: protected contact services (chat, files, rooms,
    /// mail, gateway, bridged services) are served to a limited neighbour no more, in either
    /// direction; only the name query and contact requests stay open (publishing a service is no
    /// permission to use it).
    fn denied(&self, peer: PeerId, service: ServiceId) -> bool {
        self.limited(peer)
            && service != crate::names::service()
            && service != crate::request::service()
    }

    /// Ends the channels of `peer` that carry a protected service: the authorization of the
    /// session is gone, and a channel opened before must not outlive it.
    fn revoke_protected(&mut self, peer: PeerId) {
        let Some(index) = self.peers.iter().position(|p| p.id == peer) else {
            return;
        };
        let doomed: Vec<u32> = self.peers[index]
            .channels
            .iter()
            .filter(|(_, chan)| self.denied(peer, chan.service))
            .map(|(id, _)| *id)
            .collect();
        for id in doomed {
            let channel = ChannelId { peer, id };
            let _ = self.reset(channel);
            self.push_event(Event::Reset(channel));
        }
    }

    /// Notes how a dial ended. After a failed dial under the secret of a contact the next one is
    /// a plain neighbour link (the contact may have lost the secret), never a protected one; after
    /// a failed plain one the secret is tried again.
    fn dialed<T, E>(&mut self, peer: Option<PeerId>, result: Result<T, E>) -> Result<T, E> {
        let Some(peer) = peer.filter(|p| self.psks.contains_key(p)) else {
            return result;
        };
        if result.is_ok() || self.plain_next.contains(&peer) {
            self.plain_next.remove(&peer);
        } else {
            self.plain_next.insert(peer);
        }
        result
    }

    /// A routed dial ended: the same rule as for the other dials.
    fn routed_dial_ended(&mut self, dest: DestId, ok: bool) {
        if let Some(peer) = self.dialing.remove(&dest) {
            let _ = self.dialed(Some(peer), if ok { Ok(()) } else { Err(()) });
        }
    }

    /// A session was added. The secret of a contact never changes; an open pairing code that
    /// `used` binds to the first contact that comes with it. A session that ran without the secret
    /// although one is held is a neighbour session: the contact is shown as to be paired again and
    /// is served no protected service over it. Only an added session counts, so a refused second
    /// connection changes nothing about the one that is up.
    fn note_session(&mut self, peer: PeerId, used: Option<Psk>, next: Option<Psk>) {
        if let Some(used) = used {
            if next.is_some() && Some(used) == self.pairing && !self.psks.contains_key(&peer) {
                self.pairing = None;
                self.psk_changed = true;
                self.psks.insert(peer, used);
            }
        }
        let plain = next.is_none() && self.psks.contains_key(&peer);
        if plain {
            self.unpaired.insert(peer);
        } else if next.is_some() {
            self.unpaired.remove(&peer);
        }
        if let Some(entry) = self.peers.iter_mut().find(|p| p.id == peer) {
            entry.plain = plain;
        }
    }

    fn note_remote(&mut self, peer: PeerId, remote: Option<SocketAddr>) {
        if let Some(remote) = remote {
            self.remotes.insert(peer, remote);
        }
    }

    fn check_capacity(&self) -> Result<(), Error> {
        if self.peers.len() >= self.config.max_peers {
            return Err(Error::PeerLimit);
        }
        Ok(())
    }

    /// Adds an authenticated link. One link per peer.
    pub fn attach(&mut self, link: TcpLink) -> Result<PeerId, Error> {
        self.add(Link::Tcp(Box::new(link)), None)
    }

    /// Adds an authenticated datagram link. It carries datagrams only.
    pub fn attach_udp_datagrams(&mut self, link: UdpLink) -> Result<PeerId, Error> {
        self.add(Link::Udp(Box::new(link)), None)
    }

    /// Adds an authenticated radio link (IM-Radio: radio port). It carries datagrams only.
    pub fn attach_radio(&mut self, link: RadioLink) -> Result<PeerId, Error> {
        self.add(Link::Radio(Box::new(link)), None)
    }

    /// Opens a radio link to `peer` as initiator (the compact handshake).
    pub fn connect_radio(
        &mut self,
        port: Box<dyn im_radio::RadioPort + Send>,
        peer: PeerId,
        timeout: Duration,
    ) -> Result<PeerId, Error> {
        self.check_capacity()?;
        let psk = self.secret_of(Some(peer));
        let made = RadioLink::connect_with(port, &self.identity, peer, psk, entropy, timeout);
        let link = self.dialed(Some(peer), made)?;
        let next = link.next_psk();
        let id = self.attach_radio(link)?;
        self.note_session(id, None, next);
        Ok(id)
    }

    /// Waits on the radio for `peer` as responder, and serves nobody else.
    pub fn accept_radio(
        &mut self,
        port: Box<dyn im_radio::RadioPort + Send>,
        peer: PeerId,
        timeout: Duration,
    ) -> Result<PeerId, Error> {
        self.check_capacity()?;
        let known = move |key: &[u8; 32]| (peer.x25519_public() == *key).then_some(peer);
        let held = self.psks.get(&peer).copied();
        let pairing = self.pairing;
        let requires = false;
        let link = RadioLink::accept_with(
            port,
            &self.identity,
            entropy,
            known,
            move |_| held.or(pairing),
            move |_| requires,
            timeout,
        )?;
        let used = link.next_psk().map(|_| held.or(pairing)).unwrap_or(None);
        // The responder of the compact handshake is done before the caller proved the secret:
        // the secret moves on only once a valid record has arrived.
        let next = link.next_psk();
        let id = self.attach_radio(link)?;
        match next {
            Some(next) => {
                self.unconfirmed.insert(peer, (used, Some(next)));
            }
            None => self.note_session(id, used, None),
        }
        Ok(id)
    }

    /// Adds an authenticated reliable UDP link (IM-Links: reliable stream).
    pub fn attach_udp(&mut self, link: UdpStreamLink) -> Result<PeerId, Error> {
        self.add(Link::UdpStream(Box::new(link)), None)
    }

    /// Open-profile handshake over UDP as initiator, with ordered and
    /// reliable delivery. `socket` must be connected to the remote address.
    pub fn connect_udp(
        &mut self,
        socket: UdpSocket,
        expected: Option<PeerId>,
        mtu: usize,
        timeout: Duration,
    ) -> Result<PeerId, Error> {
        self.check_capacity()?;
        let remote = socket.peer_addr().ok();
        let made = match self.secret_of(expected) {
            Some(psk) => UdpStreamLink::initiate_open_psk(
                socket,
                &self.identity,
                expected,
                psk,
                mtu,
                timeout,
            ),
            None => UdpStreamLink::initiate_open(socket, &self.identity, expected, mtu, timeout),
        };
        let link = self.dialed(expected, made)?;
        let next = link.next_psk();
        let id = self.add_from(Link::UdpStream(Box::new(link)), Some(true), remote)?;
        self.note_session(id, None, next);
        self.note_remote(id, remote);
        Ok(id)
    }

    /// Accepts an unknown UDP initiator on a connected socket; `policy`
    /// decides on its identity. The first message is answered with a Retry.
    pub fn accept_udp<F>(
        &mut self,
        socket: UdpSocket,
        policy: F,
        mtu: usize,
        timeout: Duration,
    ) -> Result<PeerId, Error>
    where
        F: FnOnce(PeerId) -> bool,
    {
        self.check_capacity()?;
        let remote = socket.peer_addr().ok();
        let rules = self.psk_rules();
        let secrets = rules.secrets();
        let policy = |peer: PeerId, used: Option<Psk>| rules.admits(peer, used) && policy(peer);
        let link = UdpStreamLink::accept_open_psk(
            &self.admission,
            &self.gate,
            socket,
            &self.identity,
            &secrets,
            policy,
            mtu,
            timeout,
        );
        let link = link?;
        let (used, next) = (link.used_psk(), link.next_psk());
        let id = self.add_from(Link::UdpStream(Box::new(link)), Some(false), remote)?;
        self.note_session(id, used, next);
        self.note_remote(id, remote);
        Ok(id)
    }

    /// Like `connect_udp`, but datagrams only: no ordering, no retransmission
    /// and no channels, so nothing waits behind a lost packet.
    pub fn connect_udp_datagrams(
        &mut self,
        socket: UdpSocket,
        expected: Option<PeerId>,
        mtu: usize,
        timeout: Duration,
    ) -> Result<PeerId, Error> {
        self.check_capacity()?;
        let made = match self.secret_of(expected) {
            Some(psk) => {
                UdpLink::initiate_open_psk(socket, &self.identity, expected, psk, mtu, timeout)
            }
            None => UdpLink::initiate_open(socket, &self.identity, expected, mtu, timeout),
        };
        let link = self.dialed(expected, made)?;
        let next = link.next_psk();
        let id = self.attach_udp_datagrams(link)?;
        self.note_session(id, None, next);
        Ok(id)
    }

    /// Like `accept_udp`, but datagrams only.
    pub fn accept_udp_datagrams<F>(
        &mut self,
        socket: UdpSocket,
        policy: F,
        mtu: usize,
        timeout: Duration,
    ) -> Result<PeerId, Error>
    where
        F: FnOnce(PeerId) -> bool,
    {
        self.check_capacity()?;
        let rules = self.psk_rules();
        let secrets = rules.secrets();
        let policy = |peer: PeerId, used: Option<Psk>| rules.admits(peer, used) && policy(peer);
        let link = UdpLink::accept_open_psk(
            &self.admission,
            &self.gate,
            socket,
            &self.identity,
            &secrets,
            policy,
            mtu,
            timeout,
        );
        let link = link?;
        let (used, next) = (link.used_psk(), link.next_psk());
        let id = self.attach_udp_datagrams(link)?;
        self.note_session(id, used, next);
        Ok(id)
    }

    fn add(&mut self, link: Link, outbound: Option<bool>) -> Result<PeerId, Error> {
        self.add_from(link, outbound, None)
    }

    /// `remote` is where the link comes from, when known. A link from the local network
    /// replaces a session with the same identity that runs over a public address (mobile data
    /// or the internet): back on the same Wi-Fi, the fast local link takes over.
    fn add_from(
        &mut self,
        link: Link,
        outbound: Option<bool>,
        remote: Option<SocketAddr>,
    ) -> Result<PeerId, Error> {
        let id = link.peer();
        let direct = std::mem::take(&mut self.direct_next);
        if self.local_only && remote.is_some_and(|r| crate::book::is_public(r.ip())) {
            return Err(Error::InternetOff);
        }
        if id == self.local {
            return Err(Error::SelfConnection);
        }
        if let Some(index) = self.peers.iter().position(|peer| peer.id == id) {
            // Two nodes that dial each other at the same moment make two
            // links. Both ends keep the one the smaller identifier dialed,
            // so they agree without talking.
            let lower = self.local.as_bytes().min(id.as_bytes());
            let dialer = |outbound: bool| {
                if outbound {
                    self.local.as_bytes()
                } else {
                    id.as_bytes()
                }
            };
            let old = &self.peers[index];
            let crossed = matches!((outbound, old.outbound), (Some(new), Some(old))
                    if dialer(new) == lower && dialer(old) != lower);
            let nearer = remote.is_some_and(|new| {
                !crate::book::is_public(new.ip())
                    && self
                        .remotes
                        .get(&id)
                        .is_some_and(|old| crate::book::is_public(old.ip()))
            });
            // A link that is built and authenticated replaces one of a worse kind; one of the
            // same kind only by the rules above. Never the other way, so nothing switches back.
            let better = Peer::kind_of(&link, direct).rank() < old.kind().rank();
            let replace = (crossed || nearer || better)
                && !matches!(link, Link::Routed(_))
                && !matches!(old.link, Link::Routed(_));
            if !replace {
                return Err(Error::DuplicatePeer);
            }
            self.peers[index].link.close();
            self.drop_peer(index);
        }
        self.check_capacity()?;
        let parity = Peer::parity(self.local, id);
        let neighbour = match &mut self.routing {
            // A session over the mesh is no neighbour: it rides on the router.
            Some(_) if matches!(link, Link::Routed(_)) => None,
            Some(routing) => {
                let mtu = link.max_frame().saturating_sub(frame::HEADER_LEN);
                let mtu = u16::try_from(mtu).unwrap_or(u16::MAX);
                let now = routing.now();
                routing.router.add_neighbour(link.cost(), mtu, now)
            }
            None => None,
        };
        if let (Some(routing), Some(neighbour)) = (&mut self.routing, neighbour) {
            if self.relay_preferred.contains(&id) {
                routing.router.set_preferred(neighbour, true);
            }
        }
        self.peers.push(Peer {
            id,
            link,
            channels: HashMap::new(),
            reset: VecDeque::new(),
            next_id: parity,
            neighbour,
            outbound,
            plain: false,
            direct,
        });
        Ok(id)
    }

    /// A frame for a channel this side reset a moment ago is no violation.
    fn late(&self, index: usize, channel: u32) -> bool {
        let peer = &self.peers[index];
        !peer.channels.contains_key(&channel) && peer.reset.contains(&channel)
    }

    fn index(&self, peer: PeerId) -> Result<usize, Error> {
        self.peers
            .iter()
            .position(|p| p.id == peer)
            .ok_or(Error::NoPeer)
    }

    fn push_event(&mut self, event: Event) {
        // The oldest event is dropped when the application stops polling.
        if self.events.len() >= self.config.max_events {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    fn drop_peer(&mut self, index: usize) {
        let peer = self.peers.remove(index);
        self.remotes.remove(&peer.id);
        if let (Link::Served(_), Some(server)) = (&peer.link, &mut self.udp_server) {
            server.listener.close(peer.id);
        }
        if let (Some(routing), Some(neighbour)) = (&mut self.routing, peer.neighbour) {
            routing.router.remove_neighbour(neighbour);
        }
        self.push_event(Event::PeerClosed(peer.id));
    }

    fn transmit(&mut self, index: usize, frame: &Frame<'_>) -> Result<(), Error> {
        let mut buffer = [0; frame::HEADER_LEN + MAX_BODY];
        let n = frame.encode(&mut buffer).map_err(|_| Error::TooLarge)?;
        match self.peers[index]
            .link
            .send(&buffer[..n], self.config.io_timeout)
        {
            Ok(()) => Ok(()),
            // One bad or oversized datagram does not end a datagram link.
            Err(error) if self.peers[index].link.tolerates(&error) => Err(Error::NotSent),
            Err(error) => {
                self.drop_peer(index);
                Err(error.into())
            }
        }
    }

    /// Requests a channel to `service` at `peer`.
    pub fn open(
        &mut self,
        peer: PeerId,
        service: ServiceId,
        mode: Mode,
    ) -> Result<ChannelId, Error> {
        let index = self.index(peer)?;
        if !self.peers[index].link.reliable() {
            return Err(Error::Unreliable);
        }
        if self.denied(peer, service) {
            return Err(Error::Unprotected);
        }
        let entry = &mut self.peers[index];
        if entry.channels.len() >= self.config.max_channels_per_peer {
            return Err(Error::ChannelLimit);
        }
        let id = entry.next_id;
        entry.next_id = id.checked_add(2).ok_or(Error::ChannelIdsExhausted)?;
        entry.channels.insert(
            id,
            Chan::new(service, mode, State::Opening, self.config.window),
        );
        let window = self.config.window;
        self.transmit(
            index,
            &Frame::Open {
                channel: id,
                service,
                mode,
                window,
            },
        )?;
        Ok(ChannelId { peer, id })
    }

    fn chan(&mut self, channel: ChannelId) -> Result<(usize, u32), Error> {
        let index = self.index(channel.peer)?;
        if !self.peers[index].channels.contains_key(&channel.id) {
            return Err(Error::NoChannel);
        }
        Ok((index, channel.id))
    }

    /// Service and mode of a channel.
    pub fn info(&self, channel: ChannelId) -> Result<(ServiceId, Mode), Error> {
        let index = self.index(channel.peer)?;
        self.peers[index]
            .channels
            .get(&channel.id)
            .map(|chan| (chan.service, chan.mode))
            .ok_or(Error::NoChannel)
    }

    /// Accepts a channel announced by `Event::Incoming`.
    pub fn accept(&mut self, channel: ChannelId) -> Result<(), Error> {
        let (index, id) = self.chan(channel)?;
        let window = self.config.window;
        let chan = self.peers[index]
            .channels
            .get_mut(&id)
            .ok_or(Error::NoChannel)?;
        if chan.state != State::Pending {
            return Err(Error::WrongState);
        }
        chan.state = State::Open;
        self.transmit(
            index,
            &Frame::Accept {
                channel: id,
                window,
            },
        )
    }

    pub fn reject(&mut self, channel: ChannelId, reason: Reason) -> Result<(), Error> {
        let (index, id) = self.chan(channel)?;
        let chan = self.peers[index]
            .channels
            .get(&id)
            .ok_or(Error::NoChannel)?;
        if chan.state != State::Pending {
            return Err(Error::WrongState);
        }
        self.peers[index].channels.remove(&id);
        self.transmit(
            index,
            &Frame::Reject {
                channel: id,
                reason,
            },
        )
    }

    /// Sends data. A stream accepts as many bytes as credit allows and
    /// returns the count; a message is sent whole or not at all.
    pub fn send(&mut self, channel: ChannelId, data: &[u8]) -> Result<usize, Error> {
        let (index, id) = self.chan(channel)?;
        let chan = self.peers[index]
            .channels
            .get_mut(&id)
            .ok_or(Error::NoChannel)?;
        if chan.state != State::Open || chan.local_fin {
            return Err(Error::WrongState);
        }
        let take = match chan.mode {
            Mode::Message => {
                if data.is_empty() {
                    return Err(Error::EmptyMessage);
                }
                if data.len() > MAX_BODY {
                    return Err(Error::TooLarge);
                }
                if (data.len() as u64) > chan.credit {
                    return Err(Error::WouldBlock);
                }
                data.len()
            }
            Mode::Stream => {
                if data.is_empty() {
                    return Ok(0);
                }
                let n = data
                    .len()
                    .min(MAX_BODY)
                    .min(chan.credit.min(u64::from(u32::MAX)) as usize);
                if n == 0 && !data.is_empty() {
                    return Err(Error::WouldBlock);
                }
                n
            }
        };
        chan.credit -= take as u64;
        self.transmit(
            index,
            &Frame::Data {
                channel: id,
                data: &data[..take],
            },
        )?;
        Ok(take)
    }

    /// Reads received data. A stream returns bytes, a message returns one whole
    /// message and needs a large enough buffer. `Ok(0)` means the remote
    /// finished and everything was read; once this side has finished as well,
    /// reading the end removes the channel. `Err(WouldBlock)` means nothing is
    /// available yet.
    pub fn receive(&mut self, channel: ChannelId, out: &mut [u8]) -> Result<usize, Error> {
        let (index, id) = self.chan(channel)?;
        let chan = self.peers[index]
            .channels
            .get_mut(&id)
            .ok_or(Error::NoChannel)?;
        if chan.state != State::Open {
            return Err(Error::WrongState);
        }
        if chan.queue.is_empty() {
            if !chan.remote_fin {
                return Err(Error::WouldBlock);
            }
            if chan.local_fin {
                self.peers[index].channels.remove(&id);
            }
            return Ok(0);
        }
        let taken = match chan.mode {
            Mode::Message => {
                let needed = chan.queue.front().map_or(0, Vec::len);
                if out.len() < needed {
                    return Err(Error::BufferTooSmall);
                }
                let message = chan.queue.pop_front().unwrap_or_default();
                out[..message.len()].copy_from_slice(&message);
                message.len()
            }
            Mode::Stream => {
                let mut copied = 0;
                while copied < out.len() {
                    let Some(front) = chan.queue.front() else {
                        break;
                    };
                    let available = &front[chan.offset..];
                    let n = available.len().min(out.len() - copied);
                    out[copied..copied + n].copy_from_slice(&available[..n]);
                    copied += n;
                    if n == available.len() {
                        chan.queue.pop_front();
                        chan.offset = 0;
                    } else {
                        chan.offset += n;
                    }
                }
                copied
            }
        };
        // The window reopens as the application consumes data.
        chan.allowance += taken as u64;
        let grant = (taken > 0 && !chan.remote_fin).then_some(taken as u32);
        if let Some(amount) = grant {
            self.transmit(
                index,
                &Frame::Credit {
                    channel: id,
                    amount,
                },
            )?;
        }
        Ok(taken)
    }

    /// Ends the sending direction. Reading remains possible.
    pub fn finish(&mut self, channel: ChannelId) -> Result<(), Error> {
        let (index, id) = self.chan(channel)?;
        let chan = self.peers[index]
            .channels
            .get_mut(&id)
            .ok_or(Error::NoChannel)?;
        if chan.state != State::Open || chan.local_fin {
            return Err(Error::WrongState);
        }
        chan.local_fin = true;
        if chan.remote_fin && chan.drained() {
            self.peers[index].channels.remove(&id);
        }
        self.transmit(index, &Frame::Fin { channel: id })
    }

    /// Aborts a channel in both directions.
    pub fn reset(&mut self, channel: ChannelId) -> Result<(), Error> {
        let (index, id) = self.chan(channel)?;
        self.peers[index].channels.remove(&id);
        let recent = &mut self.peers[index].reset;
        recent.push_back(id);
        if recent.len() > 16 {
            recent.pop_front();
        }
        self.transmit(index, &Frame::Reset { channel: id })
    }

    /// One unreliable message to a service of a peer.
    pub fn send_datagram(
        &mut self,
        peer: PeerId,
        service: ServiceId,
        data: &[u8],
    ) -> Result<(), Error> {
        let index = self.index(peer)?;
        let room = MAX_BODY.min(
            self.peers[index]
                .link
                .max_frame()
                .saturating_sub(frame::HEADER_LEN),
        );
        if data.len() > room.saturating_sub(crate::SERVICE_LEN) {
            return Err(Error::TooLarge);
        }
        self.transmit(index, &Frame::Datagram { service, data })
    }

    /// Switches internet links off or on: while off, links from or to a public address are
    /// refused and the ones that run are closed; networks of the own site, direct links and radios
    /// go on. Sessions over the mesh are not touched.
    pub fn set_local_only(&mut self, on: bool) {
        self.local_only = on;
        if !on {
            return;
        }
        let public: Vec<PeerId> = self
            .peers
            .iter()
            .filter(|p| {
                self.remotes
                    .get(&p.id)
                    .is_some_and(|r| crate::book::is_public(r.ip()))
            })
            .map(|p| p.id)
            .collect();
        for peer in public {
            let _ = self.close_peer(peer);
        }
    }

    pub fn local_only(&self) -> bool {
        self.local_only
    }

    pub fn close_peer(&mut self, peer: PeerId) -> Result<(), Error> {
        let index = self.index(peer)?;
        self.peers[index].link.close();
        // A session over the mesh sends its closing packet through the router.
        self.route_step();
        if let Ok(index) = self.index(peer) {
            self.drop_peer(index);
        }
        Ok(())
    }

    /// Reads from all peers for at most about `timeout` and returns events.
    pub fn poll(&mut self, timeout: Duration) -> Vec<Event> {
        self.pump_server(timeout.min(Duration::from_millis(10)));
        let slice = (timeout / (self.peers.len().max(1) as u32)).max(Duration::from_millis(1));
        let mut index = 0;
        while index < self.peers.len() {
            let before = self.peers.len();
            self.poll_peer(index, slice);
            if self.peers.len() == before {
                index += 1;
            }
        }
        self.settle_radio_secrets();
        self.flush_server();
        self.route_step();
        self.events.drain(..).collect()
    }

    /// Serves many UDP initiators on `socket` with the open handshake and
    /// the reliable transport (IM-Links: open handshake, IM-Links: reliable stream). Every initiator that
    /// `policy` accepts becomes a peer, like one from `accept_tcp`, and is
    /// announced with `Event::Connected`. `mtu` and `max_sessions` bound the
    /// datagram size and the number of sessions on the socket.
    pub fn serve_udp<F>(
        &mut self,
        socket: UdpSocket,
        mtu: usize,
        max_sessions: usize,
        policy: F,
    ) -> Result<SocketAddr, Error>
    where
        F: Fn(PeerId) -> bool + Send + 'static,
    {
        if self.udp_server.is_some() {
            return Err(Error::InvalidConfig);
        }
        let gate = CookieGate::from_entropy(entropy).map_err(|_| Error::InvalidConfig)?;
        let config = listener::Config {
            mtu,
            max_sessions: max_sessions.max(1),
            reliable: true,
            ..listener::Config::default()
        };
        let listener = listener::UdpListener::new(socket, gate, config)?;
        let address = listener.local_addr().map_err(|e| Error::Udp(e.into()))?;
        self.udp_server = Some(UdpServer {
            listener,
            policy: Box::new(policy),
        });
        Ok(address)
    }

    /// The address of the UDP server, if one runs.
    pub fn udp_addr(&self) -> Option<SocketAddr> {
        self.udp_server
            .as_ref()
            .and_then(|server| server.listener.local_addr().ok())
    }

    fn pump_server(&mut self, wait: Duration) {
        let Some(server) = self.udp_server.as_mut() else {
            return;
        };
        let full = self.peers.len() >= self.config.max_peers;
        let served: HashSet<PeerId> = self
            .peers
            .iter()
            .filter(|p| matches!(p.link, Link::Served(_)))
            .map(|p| p.id)
            .collect();
        let rules = rules_of(&self.psks, self.pairing);
        server.listener.set_rules(rules);
        let policy = &server.policy;
        let events = server
            .listener
            .poll(&self.identity, wait, |peer, _| {
                (served.contains(&peer) || !full) && policy(peer)
            })
            .unwrap_or_default();
        for event in events {
            match event {
                listener::Event::Accepted { peer, address } => {
                    let renewal = self
                        .udp_server
                        .as_mut()
                        .and_then(|server| server.listener.take_renewal(peer));
                    if let Some(index) = self
                        .peers
                        .iter()
                        .position(|p| p.id == peer && matches!(p.link, Link::Served(_)))
                    {
                        self.drop_peer(index);
                    }
                    match self.add_from(
                        Link::Served(Box::new(ServedLink::new(peer))),
                        Some(false),
                        Some(address),
                    ) {
                        Ok(_) => {
                            match renewal {
                                Some((used, next)) => {
                                    self.note_session(peer, Some(used), Some(next))
                                }
                                None => self.note_session(peer, None, None),
                            }
                            self.remotes.insert(peer, address);
                            self.push_event(Event::Connected(peer));
                        }
                        Err(_) => {
                            if let Some(server) = self.udp_server.as_mut() {
                                server.listener.close(peer);
                            }
                        }
                    }
                }
                listener::Event::Record { peer, data } => {
                    let link = self.peers.iter_mut().find_map(|p| match &mut p.link {
                        Link::Served(link) if link.peer() == peer => Some(link),
                        _ => None,
                    });
                    if let Some(link) = link {
                        if !link.push(data) {
                            link.end();
                        }
                    }
                }
                listener::Event::Expired { peer } => {
                    for peer in self.peers.iter_mut().filter(|p| p.id == peer) {
                        if let Link::Served(link) = &mut peer.link {
                            link.end();
                        }
                    }
                }
                listener::Event::Datagram { .. } => {}
            }
        }
    }

    /// Hands what the served links queued to the server.
    fn flush_server(&mut self) {
        let Some(server) = self.udp_server.as_mut() else {
            return;
        };
        let mut ended = Vec::new();
        for peer in &mut self.peers {
            let Link::Served(link) = &mut peer.link else {
                continue;
            };
            while let Some(record) = link.pending() {
                match server.listener.send_record(peer.id, record) {
                    Ok(()) => link.sent(),
                    Err(UdpError::Timeout) => break,
                    Err(_) => {
                        link.end();
                        break;
                    }
                }
            }
            if link.is_closed() && link.pending().is_none() {
                ended.push(peer.id);
            }
        }
        for id in ended {
            if let Ok(index) = self.index(id) {
                self.drop_peer(index);
            }
        }
    }

    /// Turns on multi-hop routing (IM-Routing: routing). Existing and later links become
    /// routing neighbours. Endpoints use `RouterConfig::endpoint()`: they are
    /// reachable but relay nothing.
    pub fn enable_routing(&mut self, config: RouterConfig) -> Result<(), Error> {
        if self.routing.is_some() {
            return Ok(());
        }
        let mut seed = [0; 8];
        entropy(&mut seed).map_err(|_| Error::InvalidConfig)?;
        // The sequence number must exceed every one this identity used
        // before. Seconds since the epoch do, as long as announcements are
        // issued less often than once a second.
        let base_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let sequence = (base_ms / 1_000) as u32;
        let router = Router::new(
            &self.identity,
            sequence,
            config,
            u64::from_le_bytes(seed),
            0,
        )
        .ok_or(Error::InvalidConfig)?;
        let mut routing = Routing {
            router,
            started: Instant::now(),
            base_ms: 0,
        };
        let now = routing.now();
        for peer in &mut self.peers {
            let mtu = peer.link.max_frame().saturating_sub(frame::HEADER_LEN);
            let mtu = u16::try_from(mtu).unwrap_or(u16::MAX);
            peer.neighbour = routing.router.add_neighbour(peer.link.cost(), mtu, now);
        }
        self.routing = Some(routing);
        Ok(())
    }

    /// What a restart must number above: the sequence of the last announcement and a margin for
    /// those sent after the last time this was kept. The node starts from the wall clock, which
    /// without a time source can be far behind (a board or a router without a clock after a power
    /// cut, a phone whose clock was reset): peers drop announcements that are numbered lower than
    /// the ones they remember, so the number is kept with the state and only ever lifts the start.
    pub fn sequence_mark(&self) -> Option<u32> {
        self.routing.as_ref().map(|r| {
            let sequence = r.router.sequence();
            if sequence <= self.sequence_floor {
                // nothing announced since the start: the mark is the one that was read
                self.sequence_floor
            } else {
                (sequence / SEQUENCE_BLOCK)
                    .saturating_add(2)
                    .saturating_mul(SEQUENCE_BLOCK)
            }
        })
    }

    /// Lifts the sequence numbers to a mark taken with `sequence_mark`.
    pub fn raise_sequence(&mut self, mark: u32) {
        if let Some(r) = self.routing.as_mut() {
            r.router.raise_sequence(mark);
            self.sequence_floor = self.sequence_floor.max(mark);
        }
    }

    /// Whether routing is on and this node forwards for others.
    pub fn forwarding(&self) -> bool {
        self.routing.as_ref().is_some_and(|r| r.router.forwarding())
    }

    /// Turns forwarding for others on or off while running (no effect
    /// without routing).
    pub fn set_forwarding(&mut self, on: bool) {
        if let Some(routing) = &mut self.routing {
            routing.router.set_forwarding(on);
        }
    }

    /// Announces the gateway capability or stops doing so while running (no effect without
    /// routing).
    pub fn set_gateway_flag(&mut self, on: bool) {
        if let Some(routing) = &mut self.routing {
            routing.router.set_gateway(on);
        }
    }

    /// Destinations that announce the gateway capability, nearest first. This
    /// is what the network claims; `best_gateway` is what the local trust
    /// store authorizes.
    pub fn announced_gateways(&self) -> Vec<(DestId, u16)> {
        self.routing
            .as_ref()
            .map(|routing| routing.router.announced_gateways(routing.now()))
            .unwrap_or_default()
    }

    /// The connected peer whose routing identifier is `dest`, if any.
    pub fn peer_for(&self, dest: &DestId) -> Option<PeerId> {
        self.peers
            .iter()
            .map(|p| p.id)
            .find(|id| DestId::of(id) == *dest)
    }

    /// Whether the session to `peer` runs over the mesh and not over a link.
    pub fn is_routed(&self, peer: PeerId) -> bool {
        self.peers
            .iter()
            .any(|p| p.id == peer && matches!(p.link, Link::Routed(_)))
    }

    /// Sets the services this node offers on the mesh (IM-Applications: programs): at most
    /// four, published in a signed record that others see with `providers`.
    /// Only hashed identifiers are published. An empty list withdraws them.
    pub fn offer_services(&mut self, services: &[ServiceId]) -> Result<(), Error> {
        if self.routing.is_none() {
            return Err(Error::RoutingOff);
        }
        self.offered = services.iter().map(|s| *s.as_bytes()).collect();
        self.publish_services()
    }

    /// Lists a public address that others can dial, in the service record, so that nodes far
    /// away over radio learn it (long range discovery). It takes one of the four entries of
    /// the record, so with it at most three services are published. `None` withdraws it.
    pub fn offer_endpoint(&mut self, endpoint: Option<crate::book::Endpoint>) -> Result<(), Error> {
        self.offer_endpoints(&endpoint.into_iter().collect::<Vec<_>>())
    }

    /// The same for several addresses (a fixed address and a name, say): at most
    /// `MAX_ENDPOINTS` of them, each taking one entry of the record; the rest is left out.
    pub fn offer_endpoints(&mut self, endpoints: &[crate::book::Endpoint]) -> Result<(), Error> {
        let mut entries = Vec::new();
        for e in endpoints {
            let entry = crate::lrip::encode(*e).ok_or(Error::InvalidConfig)?;
            if !entries.contains(&entry) && entries.len() < crate::lrip::MAX_ENDPOINTS {
                entries.push(entry);
            }
        }
        self.endpoint_entries = entries;
        self.publish_services()
    }

    fn publish_services(&mut self) -> Result<(), Error> {
        let routing = self.routing.as_mut().ok_or(Error::RoutingOff)?;
        let room = crate::MAX_SERVICE_ENTRIES - self.endpoint_entries.len();
        let mut list: Vec<[u8; crate::SERVICE_LEN]> =
            self.offered.iter().take(room).copied().collect();
        list.extend(self.endpoint_entries.iter().copied());
        routing.router.set_services(&list);
        Ok(())
    }

    /// Public addresses that other identities listed in their service records, each with
    /// the identity that signed it. They are hints to dial, nothing more.
    pub fn heard_endpoints(&self) -> Vec<(PeerId, crate::book::Endpoint)> {
        let Some(routing) = &self.routing else {
            return Vec::new();
        };
        let now = routing.now();
        routing
            .router
            .entries_with_prefix(&crate::lrip::MAGIC, now)
            .into_iter()
            .filter_map(|(identity, entry)| {
                let peer = PeerId::decode(&identity).ok()?;
                Some((peer, crate::lrip::decode(&entry)?))
            })
            .collect()
    }

    /// The services this node publishes.
    pub fn offered_services(&self) -> Vec<ServiceId> {
        self.routing.as_ref().map_or_else(Vec::new, |routing| {
            routing
                .router
                .services()
                .iter()
                .filter(|s| !self.endpoint_entries.contains(s))
                .map(|s| ServiceId::from_bytes(*s))
                .collect()
        })
    }

    /// Hears the messages of these topics (`Event::Topic`). Replaces the
    /// earlier list. Every node passes topic messages on, subscribed or not.
    pub fn subscribe(&mut self, topics: &[TopicId]) -> Result<(), Error> {
        let routing = self.routing.as_mut().ok_or(Error::RoutingOff)?;
        let mut list: Vec<[u8; crate::SERVICE_LEN]> =
            topics.iter().map(|t| *t.as_bytes()).collect();
        list.extend(
            self.kept_topics
                .iter()
                .filter(|k| !list.contains(k))
                .copied()
                .collect::<Vec<_>>(),
        );
        routing.router.set_topics(&list);
        Ok(())
    }

    /// Topics that stay heard next to every `subscribe` list, so that a part of the program
    /// (the update announcements) and the program's own topics do not replace each other.
    pub fn keep_subscribed(&mut self, topics: &[TopicId]) -> Result<(), Error> {
        self.kept_topics = topics.iter().map(|t| *t.as_bytes()).collect();
        let current: Vec<TopicId> = self
            .routing
            .as_ref()
            .ok_or(Error::RoutingOff)?
            .router
            .topics()
            .iter()
            .map(|t| TopicId::from_bytes(*t))
            .collect();
        self.subscribe(&current)
    }

    /// Checks messages of subscribed topics before they are delivered and
    /// passed on (return false to drop). Without one all verified messages pass.
    pub fn set_topic_check<F>(&mut self, mut check: F) -> Result<(), Error>
    where
        F: FnMut(&TopicMessage) -> bool + Send + 'static,
    {
        let routing = self.routing.as_mut().ok_or(Error::RoutingOff)?;
        routing.router.set_topic_check(Some(Box::new(move |m| {
            let Ok(publisher) = PeerId::decode(&m.publisher) else {
                return false;
            };
            check(&TopicMessage {
                topic: TopicId::from_bytes(m.topic),
                publisher,
                sequence: m.sequence,
                payload: m.payload().to_vec(),
            })
        })));
        Ok(())
    }

    /// Publishes a signed message of at most 40 octets (a tip, a hash, a
    /// pointer: bulk data goes over a channel) to the neighbours.
    pub fn publish(&mut self, topic: TopicId, payload: &[u8]) -> Result<(), Error> {
        let routing = self.routing.as_mut().ok_or(Error::RoutingOff)?;
        routing
            .router
            .publish(&self.identity, *topic.as_bytes(), payload)
            .map_err(|_| Error::TopicNotSent)?;
        self.pump_routed();
        Ok(())
    }

    /// Reachable identities that offer `service`, nearest first.
    pub fn providers(&self, service: ServiceId) -> Vec<Provider> {
        let Some(routing) = &self.routing else {
            return Vec::new();
        };
        routing
            .router
            .providers(service.as_bytes(), routing.now())
            .into_iter()
            .map(|(dest, hops, metric)| Provider { dest, hops, metric })
            .collect()
    }

    /// The routing identifier of this node.
    pub fn dest_id(&self) -> DestId {
        DestId::of(&self.local)
    }

    /// The routing identifier of `peer`.
    pub fn dest_of(peer: &PeerId) -> DestId {
        DestId::of(peer)
    }

    /// Whether a route to `dest` is known now.
    pub fn has_route(&self, dest: &DestId) -> bool {
        self.routing
            .as_ref()
            .is_some_and(|routing| routing.router.table().best(dest, routing.now()).is_some())
    }

    /// Number of destinations the routing table knows.
    pub fn known_destinations(&self) -> usize {
        self.routing
            .as_ref()
            .map_or(0, |routing| routing.router.table().len())
    }

    /// Largest payload `send_routed` accepts for `dest` now.
    pub fn max_routed_payload(&self, dest: &DestId) -> Option<usize> {
        let routing = self.routing.as_ref()?;
        routing
            .router
            .max_payload(dest, routing.now())?
            .checked_sub(1)
    }

    /// Sends `payload` to `dest` over the mesh. Delivery is best effort: the
    /// frame can be lost, and nothing authenticates it end to end.
    pub fn send_routed(&mut self, dest: &DestId, payload: &[u8]) -> Result<(), Error> {
        let routing = self.routing.as_mut().ok_or(Error::RoutingOff)?;
        let now = routing.now();
        routing
            .router
            .send_data(dest, &routed::app_packet(payload), now)
            .map_err(|error| match error {
                SendError::NoRoute => Error::NoRoute,
                SendError::TooLarge => Error::TooLarge,
                SendError::QueueFull => Error::Congested,
            })?;
        self.route_step();
        Ok(())
    }

    /// Runs the router and the end-to-end sessions on top of it and moves
    /// their frames to the links.
    fn route_step(&mut self) {
        if self.routing.is_none() {
            return;
        }
        for _ in 0..2 {
            self.pump_routed();
            let Some(routing) = &mut self.routing else {
                return;
            };
            let now = routing.now();
            routing.router.poll(&self.identity, now, 64);
            self.flush_router();
        }
    }

    fn flush_router(&mut self) {
        while let Some(output) = self.routing.as_mut().and_then(|r| r.router.take_output()) {
            match output {
                Output::Deliver {
                    source,
                    via,
                    payload,
                } => self.on_routed(source, via, &payload),
                Output::Topic { message } => {
                    if let Ok(publisher) = PeerId::decode(&message.publisher) {
                        self.push_event(Event::Topic(TopicMessage {
                            topic: TopicId::from_bytes(message.topic),
                            publisher,
                            sequence: message.sequence,
                            payload: message.payload().to_vec(),
                        }));
                    }
                }
                Output::Send { to, frame } => {
                    let Some(index) = self.peers.iter().position(|p| p.neighbour == Some(to))
                    else {
                        continue;
                    };
                    // A frame that is not sent is lost, like on any lossy link.
                    let _ = self.transmit(index, &Frame::Route { data: &frame });
                }
            }
        }
    }

    /// Queues packets of an end-to-end session for `dest`. A packet without a
    /// route is lost, and the session's own retransmission repairs it.
    fn send_mesh(&mut self, dest: &DestId, packets: Vec<Vec<u8>>, path: usize) {
        let Some(routing) = &mut self.routing else {
            return;
        };
        let now = routing.now();
        for packet in packets {
            let _ = routing.router.send_data_path(dest, &packet, now, path);
        }
    }

    /// Retransmits handshakes and drives the transports of routed sessions.
    fn pump_routed(&mut self) {
        let Some(routing) = &self.routing else {
            return;
        };
        let now = routing.now();
        let mut expired = Vec::new();
        let mut sends = Vec::new();
        for (dest, handshake) in &mut self.handshakes {
            let mut out = Vec::new();
            if !handshake.tick(now, &mut out) {
                expired.push(*dest);
            }
            sends.push((*dest, out, handshake.path()));
        }
        for dest in expired {
            if let Some(handshake) = self.handshakes.remove(&dest) {
                if handshake.initiated() {
                    self.routed_dial_ended(dest, false);
                    self.push_event(Event::RoutedFailed(dest));
                }
            }
        }
        let mut failed = Vec::new();
        for peer in &mut self.peers {
            if let Link::Routed(link) = &mut peer.link {
                if link.step().is_err() {
                    failed.push(peer.id);
                }
                let path = link.path();
                sends.push((link.dest(), link.take_outbox(), path));
            }
        }
        for (dest, packets, path) in sends {
            self.send_mesh(&dest, packets, path);
        }
        for id in failed {
            if let Ok(index) = self.index(id) {
                self.drop_peer(index);
            }
        }
    }

    /// A frame for this node arrived over the mesh.
    fn on_routed(&mut self, source: DestId, via: NeighbourId, payload: &[u8]) {
        let Some((&kind, body)) = payload.split_first() else {
            return;
        };
        if kind == routed::APP {
            self.push_event(Event::Routed {
                source,
                payload: body.to_vec(),
            });
            return;
        }
        let existing = self.peers.iter_mut().find_map(|peer| match &mut peer.link {
            Link::Routed(link) if link.dest() == source => Some(link),
            _ => None,
        });
        if let Some(link) = existing {
            link.deliver(kind, body);
            return;
        }
        let Some(now) = self.routing.as_ref().map(|r| r.now()) else {
            return;
        };
        let mut out = Vec::new();
        let step = if let Some(handshake) = self.handshakes.get_mut(&source) {
            let policy = self.accept_policy.as_deref();
            let contacts = &self.route_contacts;
            let rules = rules_of(&self.psks, self.pairing);
            let secrets = rules.secrets();
            let accept = |peer: PeerId, used: Option<Psk>| {
                rules.admits(peer, used)
                    && (contacts.contains(&peer) || policy.is_some_and(|accept| accept(peer)))
            };
            let initiated = handshake.initiated();
            let accept: &dyn Fn(PeerId, Option<Psk>) -> bool =
                if initiated { &|_, _| true } else { &accept };
            handshake.receive(
                (kind, body),
                (&self.identity, &source),
                accept,
                &secrets,
                now,
                &mut out,
            )
        } else if kind == 1
            && (self.accept_policy.is_some() || !self.route_contacts.is_empty())
            && self.handshakes.len() < routed::MAX_HANDSHAKES
            && self.peers.len() < self.config.max_peers
            && self
                .handshakes
                .values()
                .filter(|h| h.via == Some(via))
                .count()
                < routed::MAX_HANDSHAKES_PER_NEIGHBOUR
        {
            let secrets = self.psk_rules().secrets();
            if let Some((mut handshake, first)) =
                Handshake::respond(&self.identity, body, &secrets, now)
            {
                handshake.via = Some(via);
                self.handshakes.insert(source, handshake);
                out = first;
            }
            Step::Pending
        } else {
            return;
        };
        let path = self.handshakes.get(&source).map_or(0, |h| h.path());
        self.send_mesh(&source, out, path);
        match step {
            Step::Pending => {}
            Step::Failed => {
                if let Some(handshake) = self.handshakes.remove(&source) {
                    if handshake.initiated() {
                        self.routed_dial_ended(source, false);
                        self.push_event(Event::RoutedFailed(source));
                    }
                }
            }
            Step::Done(session, proof, renewal) => {
                self.handshakes.remove(&source);
                self.routed_dial_ended(source, true);
                let room = self
                    .routing
                    .as_ref()
                    .and_then(|r| r.router.max_payload(&source, r.now()))
                    .unwrap_or(routed::PATH_NEED);
                if let Ok(link) =
                    RoutedLink::new(source, *session, proof, routed::session_mtu(room))
                {
                    if let Ok(peer) = self.add(Link::Routed(Box::new(link)), None) {
                        match renewal {
                            Some((used, next)) => self.note_session(peer, Some(used), Some(next)),
                            None => self.note_session(peer, None, None),
                        }
                        self.push_event(Event::Connected(peer));
                    }
                }
            }
        }
    }

    /// Applies the local trust store to routing (IM-Architecture: principles: trust is a
    /// preference, never permission). Neighbours authorized for the relay
    /// capability are preferred forwarders: they win close calls between
    /// feasible routes, get twice the table quota and two turns in the fair
    /// queue. Destinations of trusted identities are pinned, so table
    /// pressure evicts them last. Call it after the store changes and after
    /// attaching links; later links of a preferred identity are marked on
    /// attach.
    pub fn apply_trust<const N: usize>(&mut self, store: &TrustStore<N>, now: u64) {
        self.relay_preferred = store
            .entries()
            .map(|entry| entry.peer())
            .filter(|peer| store.authorized(peer, Caps::RELAY, now))
            .collect();
        let Some(routing) = &mut self.routing else {
            return;
        };
        for peer in &self.peers {
            if let Some(neighbour) = peer.neighbour {
                routing
                    .router
                    .set_preferred(neighbour, self.relay_preferred.contains(&peer.id));
            }
        }
        let table = routing.router.table_mut();
        table.clear_pins();
        for entry in store.entries() {
            if store.authorized(&entry.peer(), Caps::MESSAGE, now)
                && !table.pin(DestId::of(&entry.peer()))
            {
                break;
            }
        }
    }

    /// The gateways the local trust store authorizes that have a route,
    /// nearest first. Nobody else is listed, whatever its announcement claims.
    pub fn trusted_gateways<const N: usize>(
        &self,
        store: &TrustStore<N>,
        now: u64,
    ) -> Vec<(PeerId, DestId, u16)> {
        let Some(routing) = self.routing.as_ref() else {
            return Vec::new();
        };
        let at = routing.now();
        let mut found: Vec<(PeerId, DestId, u16)> = store
            .entries()
            .map(|entry| entry.peer())
            .filter(|peer| store.authorized(peer, Caps::GATEWAY, now))
            .filter_map(|peer| {
                let dest = DestId::of(&peer);
                let best = routing.router.table().best(&dest, at)?;
                Some((peer, dest, best.metric))
            })
            .collect();
        found.sort_by_key(|(peer, dest, metric)| (*metric, *dest, *peer.as_bytes()));
        found
    }

    /// The nearest gateway the local trust store authorizes.
    pub fn best_gateway<const N: usize>(
        &self,
        store: &TrustStore<N>,
        now: u64,
    ) -> Option<(PeerId, DestId, u16)> {
        self.trusted_gateways(store, now).into_iter().next()
    }

    /// Dials identities that discovery hints at and that are not connected
    /// yet, at most `max_dials` per call, `prefer` first (typically the
    /// identities in the trust store). Every dial pins the hinted identity,
    /// so a hint can only lead to a session with that identity. A failed dial
    /// backs off, doubling up to five minutes. `now_ms` is the clock of the
    /// discovery book. Blocking: each dial waits up to `timeout`.
    pub fn dial_hints<const N: usize>(
        &mut self,
        hints: &Discovery<'_, SocketAddr, N>,
        now_ms: u64,
        max_dials: usize,
        timeout: Duration,
        prefer: &dyn Fn(&PeerId) -> bool,
    ) -> usize {
        let mut wanted: Vec<(PeerId, SocketAddr)> = hints
            .active(now_ms)
            .map(|c| (c.peer(), *c.locator()))
            .filter(|(peer, _)| {
                *peer != self.local
                    && self.peers.iter().all(|p| p.id != *peer)
                    && self
                        .dial_backoff
                        .get(peer)
                        .is_none_or(|(next, _)| now_ms >= *next)
            })
            .collect();
        wanted.sort_by_key(|(peer, _)| !prefer(peer));
        let mut connected = 0;
        let mut dialled = 0;
        let mut tried = HashSet::new();
        for (peer, address) in wanted {
            if dialled >= max_dials || self.check_capacity().is_err() {
                break;
            }
            // One attempt per identity and call, however many locators it has.
            if !tried.insert(peer) {
                continue;
            }
            dialled += 1;
            let result = TcpStream::connect_timeout(&address, timeout)
                .map_err(|_| ())
                .and_then(|stream| {
                    self.connect_tcp(stream, Some(peer), timeout)
                        .map_err(|_| ())
                });
            if result.is_ok() {
                self.dial_backoff.remove(&peer);
                connected += 1;
            } else {
                let failures = self.dial_backoff.get(&peer).map_or(0, |(_, n)| *n) + 1;
                let wait = 5_000u64.saturating_mul(1 << failures.min(6)).min(300_000);
                if self.dial_backoff.len() >= 256 && !self.dial_backoff.contains_key(&peer) {
                    self.dial_backoff.clear();
                }
                self.dial_backoff
                    .insert(peer, (now_ms.saturating_add(wait), failures));
            }
        }
        connected
    }

    /// Opens an end-to-end session to the node at `dest` over the mesh. The
    /// result arrives as `Event::Connected` or `Event::RoutedFailed`.
    /// `expected` pins the identity if it is known; the identity must hash
    /// to `dest` in any case. A route to `dest` must exist.
    pub fn connect_routed(&mut self, dest: DestId, expected: Option<PeerId>) -> Result<(), Error> {
        let routing = self.routing.as_ref().ok_or(Error::RoutingOff)?;
        let now = routing.now();
        self.check_capacity()?;
        if dest == self.dest_id() {
            return Err(Error::SelfConnection);
        }
        if self.handshakes.contains_key(&dest)
            || self.peers.iter().any(|p| DestId::of(&p.id) == dest)
        {
            return Err(Error::DuplicatePeer);
        }
        if self.handshakes.len() >= routed::MAX_HANDSHAKES {
            return Err(Error::PeerLimit);
        }
        match routing.router.max_payload(&dest, now) {
            None => return Err(Error::NoRoute),
            Some(room) if room < routed::PATH_NEED => return Err(Error::TooLarge),
            Some(_) => {}
        }
        let psk = self.secret_of(expected);
        let (handshake, first) = Handshake::initiate(&self.identity, expected, psk, now)?;
        // Plain dials count as well: a failed plain dial puts the secret back in use.
        if let Some(peer) = expected.filter(|p| self.psks.contains_key(p)) {
            self.dialing.insert(dest, peer);
        }
        self.handshakes.insert(dest, handshake);
        self.send_mesh(&dest, first, 0);
        self.route_step();
        Ok(())
    }

    /// Lets other nodes open end-to-end sessions to this one over the mesh.
    /// `policy` decides on the authenticated initiator before this node signs.
    pub fn accept_routed<F>(&mut self, policy: F)
    where
        F: Fn(PeerId) -> bool + Send + 'static,
    {
        self.accept_policy = Some(Box::new(policy));
    }

    /// The contacts that may open an end-to-end session over the mesh, whatever `accept_routed`
    /// says: the open mesh admits anybody as a neighbour, a session over several hops is for
    /// people the owner knows. At most `MAX_ROUTE_CONTACTS`; the shared secret rules still apply.
    pub fn set_route_contacts(&mut self, peers: impl IntoIterator<Item = PeerId>) {
        self.route_contacts = peers.into_iter().take(MAX_ROUTE_CONTACTS).collect();
    }

    pub fn refuse_routed(&mut self) {
        self.accept_policy = None;
    }

    fn poll_peer(&mut self, index: usize, first: Duration) {
        let mut buffer = [0; im_session::MAX_PLAINTEXT];
        let mut wait = first;
        for _ in 0..64 {
            // Only start reading when bytes are there: a record that is cut
            // off by a short timeout would close the link.
            match self.peers[index].link.wait_readable(wait) {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) if self.peers[index].link.tolerates(&error) => return,
                Err(_) => {
                    self.drop_peer(index);
                    return;
                }
            }
            match self.peers[index]
                .link
                .receive(&mut buffer, self.config.io_timeout)
            {
                Ok(n) => {
                    wait = Duration::from_millis(1);
                    let outcome = match frame::decode(&buffer[..n]) {
                        Ok(frame) => self.handle(index, frame),
                        Err(_) => Err(Violation::Frame),
                    };
                    match outcome {
                        Ok(()) => {}
                        Err(Violation::Frame | Violation::Protocol) => {
                            self.peers[index].link.close();
                            self.drop_peer(index);
                            return;
                        }
                        Err(Violation::Gone) => return,
                    }
                }
                // A datagram that does not authenticate is dropped.
                Err(error) if self.peers[index].link.tolerates(&error) => {
                    wait = Duration::from_millis(1)
                }
                Err(_) => {
                    self.drop_peer(index);
                    return;
                }
            }
        }
    }

    fn handle(&mut self, index: usize, frame: Frame<'_>) -> Result<(), Violation> {
        let peer = self.peers[index].id;
        let id = |channel| ChannelId { peer, id: channel };
        if !self.peers[index].link.reliable() {
            match &frame {
                Frame::Datagram { .. } | Frame::Route { .. } | Frame::Update { .. } => {}
                Frame::Open { channel, .. } => {
                    return self.answer(
                        index,
                        Frame::Reject {
                            channel: *channel,
                            reason: Reason::Refused,
                        },
                    );
                }
                _ => return Ok(()),
            }
        }
        match frame {
            Frame::Open {
                channel,
                service,
                mode,
                window,
            } => {
                let remote_parity = self.peers[index].remote_parity(self.local);
                if channel % 2 != remote_parity % 2
                    || self.peers[index].channels.contains_key(&channel)
                {
                    return Err(Violation::Protocol);
                }
                if !self.listeners.contains(&service) || self.denied(self.peers[index].id, service)
                {
                    return self.answer(
                        index,
                        Frame::Reject {
                            channel,
                            reason: Reason::NoService,
                        },
                    );
                }
                if self.peers[index].channels.len() >= self.config.max_channels_per_peer {
                    return self.answer(
                        index,
                        Frame::Reject {
                            channel,
                            reason: Reason::Busy,
                        },
                    );
                }
                let mut chan = Chan::new(service, mode, State::Pending, self.config.window);
                chan.credit = u64::from(window);
                chan.peer_window = window;
                self.peers[index].channels.insert(channel, chan);
                self.push_event(Event::Incoming {
                    channel: id(channel),
                    service,
                    mode,
                });
            }
            Frame::Accept { channel, window } => {
                let chan = self.peers[index]
                    .channels
                    .get_mut(&channel)
                    .ok_or(Violation::Protocol)?;
                if chan.state != State::Opening {
                    return Err(Violation::Protocol);
                }
                chan.state = State::Open;
                chan.credit = u64::from(window);
                chan.peer_window = window;
                self.push_event(Event::Accepted(id(channel)));
            }
            Frame::Reject { channel, reason } => {
                let chan = self.peers[index]
                    .channels
                    .get(&channel)
                    .ok_or(Violation::Protocol)?;
                if chan.state != State::Opening {
                    return Err(Violation::Protocol);
                }
                self.peers[index].channels.remove(&channel);
                self.push_event(Event::Rejected(id(channel), reason));
            }
            Frame::Data { channel, data } => {
                if self.late(index, channel) {
                    return Ok(());
                }
                let chan = self.peers[index]
                    .channels
                    .get_mut(&channel)
                    .ok_or(Violation::Protocol)?;
                if chan.state != State::Open || chan.remote_fin {
                    return Err(Violation::Protocol);
                }
                if (data.len() as u64) > chan.allowance {
                    // The sender ignored the credit: abort only this channel.
                    self.peers[index].channels.remove(&channel);
                    self.push_event(Event::Reset(id(channel)));
                    return self.answer(index, Frame::Reset { channel });
                }
                chan.allowance -= data.len() as u64;
                if !data.is_empty() {
                    chan.queue.push_back(data.to_vec());
                }
                self.push_event(Event::Readable(id(channel)));
            }
            Frame::Credit { channel, amount } => {
                if self.late(index, channel) {
                    return Ok(());
                }
                let chan = self.peers[index]
                    .channels
                    .get_mut(&channel)
                    .ok_or(Violation::Protocol)?;
                if chan.state != State::Open {
                    return Err(Violation::Protocol);
                }
                chan.credit = chan
                    .credit
                    .checked_add(u64::from(amount))
                    .filter(|total| *total <= u64::from(chan.peer_window))
                    .ok_or(Violation::Protocol)?;
                self.push_event(Event::Writable(id(channel)));
            }
            Frame::Fin { channel } => {
                if self.late(index, channel) {
                    return Ok(());
                }
                let chan = self.peers[index]
                    .channels
                    .get_mut(&channel)
                    .ok_or(Violation::Protocol)?;
                if chan.state != State::Open || chan.remote_fin {
                    return Err(Violation::Protocol);
                }
                chan.remote_fin = true;
                self.push_event(Event::RemoteFinished(id(channel)));
            }
            Frame::Reset { channel } => {
                // A reset may race with our own close; unknown channels are ignored.
                if self.peers[index].channels.remove(&channel).is_some() {
                    self.push_event(Event::Reset(id(channel)));
                }
            }
            Frame::Route { data } => {
                if let (Some(routing), Some(neighbour)) =
                    (&mut self.routing, self.peers[index].neighbour)
                {
                    let now = routing.now();
                    routing.router.receive(neighbour, data, now);
                }
            }
            Frame::Peers { data } => {
                self.push_event(Event::Peers {
                    peer,
                    data: data.to_vec(),
                });
            }
            Frame::Update { data } => {
                self.push_event(Event::Update {
                    peer,
                    data: data.to_vec(),
                });
            }
            Frame::Datagram { service, data } => {
                if self.listeners.contains(&service) {
                    self.push_event(Event::Datagram {
                        peer,
                        service,
                        data: data.to_vec(),
                    });
                }
            }
        }
        Ok(())
    }

    fn answer(&mut self, index: usize, frame: Frame<'_>) -> Result<(), Violation> {
        // A failed send already removed the peer.
        match self.transmit(index, &frame) {
            Ok(()) => Ok(()),
            Err(Error::NotSent) => Ok(()),
            Err(_) => Err(Violation::Gone),
        }
    }
}

#[cfg(test)]
mod tests;
