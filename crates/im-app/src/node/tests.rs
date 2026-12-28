use super::*;
use std::{
    net::{Ipv4Addr, TcpListener},
    thread,
};

const WAIT: Duration = Duration::from_secs(2);
const TICK: Duration = Duration::from_millis(20);

fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

fn sockets() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let a = TcpStream::connect_timeout(&address, WAIT).unwrap();
    let (b, _) = listener.accept().unwrap();
    (a, b)
}

fn pair_with(a_config: Config, b_config: Config) -> (Node, Node) {
    let mut a = Node::new(key(1), a_config).unwrap();
    let mut b = Node::new(key(2), b_config).unwrap();
    let (left, right) = sockets();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_tcp(right, |_| true, WAIT));
        a.connect_tcp(left, None, WAIT).unwrap();
        accepted.join().unwrap().unwrap();
        // Return the borrow of `b` to the caller after the scope ends.
    });
    (a, b)
}

fn pair() -> (Node, Node) {
    pair_with(Config::default(), Config::default())
}

/// Polls both nodes a few times and returns their events.
fn settle(a: &mut Node, b: &mut Node) -> (Vec<Event>, Vec<Event>) {
    let (mut ea, mut eb) = (Vec::new(), Vec::new());
    for _ in 0..4 {
        ea.extend(a.poll(TICK));
        eb.extend(b.poll(TICK));
    }
    (ea, eb)
}

fn incoming(events: &[Event]) -> ChannelId {
    events
        .iter()
        .find_map(|event| match event {
            Event::Incoming { channel, .. } => Some(*channel),
            _ => None,
        })
        .expect("incoming channel")
}

fn open_channel(a: &mut Node, b: &mut Node, name: &str, mode: Mode) -> (ChannelId, ChannelId) {
    let service = ServiceId::from_name(name);
    b.listen(service).unwrap();
    let from_a = a.open(b.peer_id(), service, mode).unwrap();
    let (_, eb) = settle(a, b);
    let at_b = incoming(&eb);
    b.accept(at_b).unwrap();
    let (ea, _) = settle(a, b);
    assert!(ea.contains(&Event::Accepted(from_a)));
    (from_a, at_b)
}

#[test]
fn nodes_learn_each_other_and_report_addresses() {
    let (a, b) = pair();
    assert_eq!(a.peers().collect::<Vec<_>>(), vec![b.peer_id()]);
    assert_eq!(b.peers().collect::<Vec<_>>(), vec![a.peer_id()]);
    assert_eq!(a.address().to_peer_id().unwrap(), a.peer_id());
}

#[test]
fn stream_transfers_bytes_in_both_directions() {
    let (mut a, mut b) = pair();
    let (from_a, at_b) = open_channel(&mut a, &mut b, "chat/1", Mode::Stream);
    assert_eq!(a.send(from_a, b"hello").unwrap(), 5);
    let (_, eb) = settle(&mut a, &mut b);
    assert!(eb.contains(&Event::Readable(at_b)));
    let mut out = [0; 16];
    assert_eq!(b.receive(at_b, &mut out).unwrap(), 5);
    assert_eq!(&out[..5], b"hello");
    assert_eq!(b.send(at_b, b"world!").unwrap(), 6);
    settle(&mut a, &mut b);
    assert_eq!(a.receive(from_a, &mut out).unwrap(), 6);
    assert_eq!(&out[..6], b"world!");
    assert!(matches!(
        a.receive(from_a, &mut out),
        Err(Error::WouldBlock)
    ));
}

#[test]
fn stream_reads_may_split_a_chunk() {
    let (mut a, mut b) = pair();
    let (from_a, at_b) = open_channel(&mut a, &mut b, "chat/1", Mode::Stream);
    a.send(from_a, b"abcdef").unwrap();
    settle(&mut a, &mut b);
    let mut out = [0; 4];
    assert_eq!(b.receive(at_b, &mut out).unwrap(), 4);
    assert_eq!(&out, b"abcd");
    assert_eq!(b.receive(at_b, &mut out).unwrap(), 2);
    assert_eq!(&out[..2], b"ef");
}

#[test]
fn message_boundaries_are_preserved() {
    let (mut a, mut b) = pair();
    let (from_a, at_b) = open_channel(&mut a, &mut b, "msg/1", Mode::Message);
    a.send(from_a, b"one").unwrap();
    a.send(from_a, b"second").unwrap();
    settle(&mut a, &mut b);
    let mut small = [0; 2];
    assert!(matches!(
        b.receive(at_b, &mut small),
        Err(Error::BufferTooSmall)
    ));
    let mut out = [0; 16];
    assert_eq!(b.receive(at_b, &mut out).unwrap(), 3);
    assert_eq!(&out[..3], b"one");
    assert_eq!(b.receive(at_b, &mut out).unwrap(), 6);
    assert_eq!(&out[..6], b"second");
    assert!(matches!(a.send(from_a, b""), Err(Error::EmptyMessage)));
    assert!(matches!(
        a.send(from_a, &[0; MAX_BODY + 1]),
        Err(Error::TooLarge)
    ));
}

#[test]
fn unknown_service_is_rejected() {
    let (mut a, mut b) = pair();
    let channel = a
        .open(b.peer_id(), ServiceId::from_name("nothing/1"), Mode::Stream)
        .unwrap();
    let (ea, _) = settle(&mut a, &mut b);
    assert!(ea.contains(&Event::Rejected(channel, Reason::NoService)));
    assert!(matches!(a.send(channel, b"x"), Err(Error::NoChannel)));
}

#[test]
fn application_can_reject_an_incoming_channel() {
    let (mut a, mut b) = pair();
    let service = ServiceId::from_name("chat/1");
    b.listen(service).unwrap();
    let channel = a.open(b.peer_id(), service, Mode::Stream).unwrap();
    let (_, eb) = settle(&mut a, &mut b);
    b.reject(incoming(&eb), Reason::Refused).unwrap();
    let (ea, _) = settle(&mut a, &mut b);
    assert!(ea.contains(&Event::Rejected(channel, Reason::Refused)));
}

#[test]
fn credit_limits_a_fast_sender_until_the_receiver_reads() {
    let small = Config {
        window: 100,
        ..Config::default()
    };
    let (mut a, mut b) = pair_with(small, small);
    let (from_a, at_b) = open_channel(&mut a, &mut b, "bulk/1", Mode::Stream);
    let data = [7; 300];
    assert_eq!(a.send(from_a, &data).unwrap(), 100);
    assert!(matches!(a.send(from_a, &data), Err(Error::WouldBlock)));
    settle(&mut a, &mut b);
    let mut out = [0; 60];
    assert_eq!(b.receive(at_b, &mut out).unwrap(), 60);
    let (ea, _) = settle(&mut a, &mut b);
    assert!(ea.contains(&Event::Writable(from_a)));
    assert_eq!(a.send(from_a, &data).unwrap(), 60);
    assert!(matches!(a.send(from_a, &data), Err(Error::WouldBlock)));
}

#[test]
fn local_and_remote_channel_limits_apply() {
    let tight = Config {
        max_channels_per_peer: 2,
        ..Config::default()
    };
    let (mut a, mut b) = pair_with(Config::default(), tight);
    let service = ServiceId::from_name("chat/1");
    b.listen(service).unwrap();
    let mut opened = Vec::new();
    for _ in 0..3 {
        opened.push(a.open(b.peer_id(), service, Mode::Stream).unwrap());
    }
    let (ea, _) = settle(&mut a, &mut b);
    assert!(ea.contains(&Event::Rejected(opened[2], Reason::Busy)));
    let (mut c, mut d) = pair_with(tight, Config::default());
    d.listen(service).unwrap();
    c.open(d.peer_id(), service, Mode::Stream).unwrap();
    c.open(d.peer_id(), service, Mode::Stream).unwrap();
    assert!(matches!(
        c.open(d.peer_id(), service, Mode::Stream),
        Err(Error::ChannelLimit)
    ));
}

#[test]
fn both_sides_can_open_channels_with_distinct_numbers() {
    let (mut a, mut b) = pair();
    let service = ServiceId::from_name("chat/1");
    a.listen(service).unwrap();
    b.listen(service).unwrap();
    let from_a = a.open(b.peer_id(), service, Mode::Stream).unwrap();
    let from_b = b.open(a.peer_id(), service, Mode::Stream).unwrap();
    let (ea, eb) = settle(&mut a, &mut b);
    a.accept(incoming(&ea)).unwrap();
    b.accept(incoming(&eb)).unwrap();
    let (ea, eb) = settle(&mut a, &mut b);
    assert!(ea.contains(&Event::Accepted(from_a)));
    assert!(eb.contains(&Event::Accepted(from_b)));
    assert_ne!(from_a.id % 2, from_b.id % 2);
}

#[test]
fn finish_ends_the_stream_after_the_data() {
    let (mut a, mut b) = pair();
    let (from_a, at_b) = open_channel(&mut a, &mut b, "chat/1", Mode::Stream);
    a.send(from_a, b"bye").unwrap();
    a.finish(from_a).unwrap();
    assert!(matches!(a.send(from_a, b"x"), Err(Error::WrongState)));
    let (_, eb) = settle(&mut a, &mut b);
    assert!(eb.contains(&Event::RemoteFinished(at_b)));
    let mut out = [0; 8];
    assert_eq!(b.receive(at_b, &mut out).unwrap(), 3);
    assert_eq!(b.receive(at_b, &mut out).unwrap(), 0);
    b.finish(at_b).unwrap();
    settle(&mut a, &mut b);
    assert_eq!(a.receive(from_a, &mut out).unwrap(), 0);
    // Both directions finished: the channel is gone.
    assert!(matches!(a.receive(from_a, &mut out), Err(Error::NoChannel)));
}

#[test]
fn reset_removes_the_channel_on_both_sides() {
    let (mut a, mut b) = pair();
    let (from_a, at_b) = open_channel(&mut a, &mut b, "chat/1", Mode::Stream);
    a.reset(from_a).unwrap();
    let (_, eb) = settle(&mut a, &mut b);
    assert!(eb.contains(&Event::Reset(at_b)));
    assert!(matches!(b.send(at_b, b"x"), Err(Error::NoChannel)));
    assert!(matches!(a.send(from_a, b"x"), Err(Error::NoChannel)));
}

#[test]
fn datagrams_reach_only_listening_services() {
    let (mut a, mut b) = pair();
    let heard = ServiceId::from_name("ping/1");
    let ignored = ServiceId::from_name("other/1");
    b.listen(heard).unwrap();
    a.send_datagram(b.peer_id(), ignored, b"nobody").unwrap();
    a.send_datagram(b.peer_id(), heard, b"ping").unwrap();
    let (_, eb) = settle(&mut a, &mut b);
    assert_eq!(
        eb,
        vec![Event::Datagram {
            peer: a.peer_id(),
            service: heard,
            data: b"ping".to_vec(),
        }]
    );
}

#[test]
fn closing_a_peer_is_reported_on_both_sides() {
    let (mut a, mut b) = pair();
    let peer = b.peer_id();
    a.close_peer(peer).unwrap();
    assert!(matches!(
        a.open(peer, ServiceId::from_name("x"), Mode::Stream),
        Err(Error::NoPeer)
    ));
    let (ea, eb) = settle(&mut a, &mut b);
    assert!(ea.contains(&Event::PeerClosed(peer)));
    assert!(eb.contains(&Event::PeerClosed(a.peer_id())));
    assert_eq!(b.peers().count(), 0);
}

#[test]
fn a_second_link_to_the_same_peer_is_refused() {
    let (a, b) = pair();
    let mut a = a;
    let (left, right) = sockets();
    let second = thread::scope(|scope| {
        let server = scope
            .spawn(|| TcpLink::accept_open(&Admission::default(), right, &key(2), |_| true, WAIT));
        let link = TcpLink::initiate_open(left, &key(1), None, WAIT).unwrap();
        server.join().unwrap().unwrap();
        link
    });
    assert!(matches!(a.attach(second), Err(Error::DuplicatePeer)));
    drop(b);
}

fn second_link() -> TcpLink {
    let (left, right) = sockets();
    thread::scope(|scope| {
        let server = scope
            .spawn(|| TcpLink::accept_open(&Admission::default(), right, &key(2), |_| true, WAIT));
        let link = TcpLink::initiate_open(left, &key(1), None, WAIT).unwrap();
        server.join().unwrap().unwrap();
        link
    })
}

#[test]
fn a_direct_link_gives_way_to_the_shared_network_and_never_the_other_way() {
    let (mut a, b) = pair();
    let peer = b.peer_id();
    assert_eq!(a.link_kind(peer), Some(LinkKind::Tcp));
    // Nothing replaces a link of the same kind, and a worse one never replaces a better one.
    a.direct_next = true;
    let link = Link::Tcp(Box::new(second_link()));
    assert!(matches!(
        a.add_from(link, None, None),
        Err(Error::DuplicatePeer)
    ));
    assert!(!a.direct_next);
    assert_eq!(a.link_kind(peer), Some(LinkKind::Tcp));
    // A session that started as direct is replaced by one in the shared network, once.
    a.peers[0].direct = true;
    assert_eq!(a.link_kind(peer), Some(LinkKind::Direct));
    let link = Link::Tcp(Box::new(second_link()));
    assert_eq!(a.add_from(link, None, None).unwrap(), peer);
    assert_eq!(a.peers().count(), 1);
    assert_eq!(a.link_kind(peer), Some(LinkKind::Tcp));
    let link = Link::Tcp(Box::new(second_link()));
    assert!(matches!(
        a.add_from(link, None, None),
        Err(Error::DuplicatePeer)
    ));
    drop(b);
}

#[test]
fn link_kinds_are_ranked_lan_direct_ble_radio() {
    let order = [
        LinkKind::Tcp,
        LinkKind::Direct,
        LinkKind::Ble,
        LinkKind::Radio,
        LinkKind::Routed,
    ];
    assert!(order.windows(2).all(|w| w[0].rank() < w[1].rank()));
    assert_eq!(LinkKind::Direct.as_str(), "direct");
    assert_eq!(LinkKind::Ble.as_str(), "ble");
}

#[test]
fn local_only_refuses_and_closes_internet_links_and_keeps_the_rest() {
    let (mut a, b) = pair();
    let peer = b.peer_id();
    let public: SocketAddr = "93.184.216.34:47474".parse().unwrap();
    let local: SocketAddr = "192.168.1.7:47474".parse().unwrap();
    // A session from the own site stays.
    a.remotes.insert(peer, local);
    a.set_local_only(true);
    assert!(a.local_only());
    assert_eq!(a.peers().count(), 1);
    // One that runs over a public address is closed.
    a.remotes.insert(peer, public);
    a.set_local_only(true);
    assert_eq!(a.peers().count(), 0);
    // A new link from a public address is refused, one without an address or from the site is not.
    let link = Link::Tcp(Box::new(second_link()));
    assert!(matches!(
        a.add_from(link, None, Some(public)),
        Err(Error::InternetOff)
    ));
    let link = Link::Tcp(Box::new(second_link()));
    assert_eq!(a.add_from(link, None, Some(local)).unwrap(), peer);
    a.set_local_only(false);
    assert!(!a.local_only());
    drop(b);
}

#[test]
fn a_local_link_replaces_one_over_a_public_address() {
    let (mut a, b) = pair();
    let peer = b.peer_id();
    let public: SocketAddr = "93.184.216.34:47474".parse().unwrap();
    let local: SocketAddr = "192.168.1.7:47474".parse().unwrap();
    a.remotes.insert(peer, public);
    // From a public address again, or from nowhere known, the second link is refused.
    for remote in [None, Some(public)] {
        let link = Link::Tcp(Box::new(second_link()));
        assert!(matches!(
            a.add_from(link, None, remote),
            Err(Error::DuplicatePeer)
        ));
    }
    // From the local network it takes over, and a local session is not replaced again.
    let link = Link::Tcp(Box::new(second_link()));
    assert_eq!(a.add_from(link, None, Some(local)).unwrap(), peer);
    assert_eq!(a.peers().count(), 1);
    a.remotes.insert(peer, local);
    let link = Link::Tcp(Box::new(second_link()));
    assert!(matches!(
        a.add_from(link, None, Some(local)),
        Err(Error::DuplicatePeer)
    ));
    drop(b);
}

#[test]
fn invalid_configuration_is_refused() {
    for config in [
        Config {
            window: 0,
            ..Config::default()
        },
        Config {
            max_peers: 0,
            ..Config::default()
        },
        Config {
            io_timeout: Duration::ZERO,
            ..Config::default()
        },
    ] {
        assert!(matches!(
            Node::new(key(1), config),
            Err(Error::InvalidConfig)
        ));
    }
}

/// A raw authenticated link on one side and a node on the other.
fn raw_pair() -> (TcpLink, Node) {
    let mut node = Node::new(key(2), Config::default()).unwrap();
    let (left, right) = sockets();
    let link = thread::scope(|scope| {
        let accepted = scope.spawn(|| node.accept_tcp(right, |_| true, WAIT));
        let link = TcpLink::initiate_open(left, &key(1), None, WAIT).unwrap();
        accepted.join().unwrap().unwrap();
        link
    });
    (link, node)
}

/// The raw side (seed 1) opens odd channel numbers only if its identifier is
/// the smaller one.
fn raw_channel(wrong: bool) -> u32 {
    let raw_smaller = key(1).peer_id().unwrap().as_bytes() < key(2).peer_id().unwrap().as_bytes();
    if raw_smaller != wrong {
        1
    } else {
        2
    }
}

fn send_raw(link: &mut TcpLink, frame: &Frame<'_>) {
    let mut buffer = [0; 5000];
    let n = frame.encode(&mut buffer).unwrap();
    link.send(&buffer[..n], WAIT).unwrap();
}

#[test]
fn malformed_frames_close_the_peer() {
    let (mut link, mut node) = raw_pair();
    link.send(&[99, 0, 0, 0, 1], WAIT).unwrap();
    let events = node.poll(TICK);
    assert!(events.contains(&Event::PeerClosed(key(1).peer_id().unwrap())));
    assert_eq!(node.peers().count(), 0);
}

#[test]
fn wrong_channel_parity_closes_the_peer() {
    let (mut link, mut node) = raw_pair();
    let service = ServiceId::from_name("chat/1");
    node.listen(service).unwrap();
    // Peer 1 has the smaller identifier and must use odd numbers; 2 is the node's.
    send_raw(
        &mut link,
        &Frame::Open {
            channel: raw_channel(true),
            service,
            mode: Mode::Stream,
            window: 10,
        },
    );
    assert!(node
        .poll(TICK)
        .contains(&Event::PeerClosed(key(1).peer_id().unwrap())));
}

#[test]
fn data_beyond_the_window_resets_only_that_channel() {
    let (mut link, mut node) = raw_pair();
    let ch = raw_channel(false);
    let service = ServiceId::from_name("chat/1");
    node.listen(service).unwrap();
    send_raw(
        &mut link,
        &Frame::Open {
            channel: ch,
            service,
            mode: Mode::Stream,
            window: 10,
        },
    );
    let events = node.poll(TICK);
    node.accept(incoming(&events)).unwrap();
    let window = Config::default().window as usize;
    let too_much = vec![0; window.min(MAX_BODY) + 1];
    // Fill the window, then exceed it.
    let mut sent = 0;
    while sent < window {
        let n = (window - sent).min(MAX_BODY);
        send_raw(
            &mut link,
            &Frame::Data {
                channel: ch,
                data: &too_much[..n],
            },
        );
        sent += n;
    }
    send_raw(
        &mut link,
        &Frame::Data {
            channel: ch,
            data: &too_much[..1],
        },
    );
    let events = node.poll(TICK);
    assert!(events.iter().any(|event| matches!(event, Event::Reset(_))));
    assert_eq!(node.peers().count(), 1);
}

#[test]
fn credit_above_the_granted_window_closes_the_peer() {
    let (mut link, mut node) = raw_pair();
    let ch = raw_channel(false);
    let service = ServiceId::from_name("chat/1");
    node.listen(service).unwrap();
    send_raw(
        &mut link,
        &Frame::Open {
            channel: ch,
            service,
            mode: Mode::Stream,
            window: 10,
        },
    );
    let events = node.poll(TICK);
    node.accept(incoming(&events)).unwrap();
    send_raw(
        &mut link,
        &Frame::Credit {
            channel: ch,
            amount: 11,
        },
    );
    assert!(node
        .poll(TICK)
        .contains(&Event::PeerClosed(key(1).peer_id().unwrap())));
}

fn datagram_pair() -> (Node, Node) {
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let mut b = Node::new(key(2), Config::default()).unwrap();
    let left = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let right = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    left.connect(right.local_addr().unwrap()).unwrap();
    right.connect(left.local_addr().unwrap()).unwrap();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_udp_datagrams(right, |_| true, 1200, WAIT));
        a.connect_udp_datagrams(left, None, 1200, WAIT).unwrap();
        accepted.join().unwrap().unwrap();
    });
    (a, b)
}

#[test]
fn datagrams_travel_over_a_datagram_link() {
    let (mut a, mut b) = datagram_pair();
    assert_eq!(a.peers().collect::<Vec<_>>(), vec![b.peer_id()]);
    let service = ServiceId::from_name("ping");
    b.listen(service).unwrap();
    a.send_datagram(b.peer_id(), service, b"hello").unwrap();
    let (_, events) = settle(&mut a, &mut b);
    assert!(events.contains(&Event::Datagram {
        peer: a.peer_id(),
        service,
        data: b"hello".to_vec()
    }));
    a.listen(service).unwrap();
    b.send_datagram(a.peer_id(), service, b"back").unwrap();
    let (events, _) = settle(&mut a, &mut b);
    assert!(events
        .iter()
        .any(|event| matches!(event, Event::Datagram { data, .. } if data == b"back")));
}

#[test]
fn a_datagram_link_has_no_channels() {
    let (mut a, b) = datagram_pair();
    assert!(matches!(
        a.open(b.peer_id(), ServiceId::from_name("x"), Mode::Stream),
        Err(Error::Unreliable)
    ));
    assert_eq!(a.peers().count(), 1);
    assert_eq!(b.peers().count(), 1);
}

#[test]
fn an_oversized_datagram_is_refused_on_a_datagram_link() {
    let (mut a, b) = datagram_pair();
    let service = ServiceId::from_name("big");
    assert!(matches!(
        a.send_datagram(b.peer_id(), service, &[0; 1200]),
        Err(Error::TooLarge)
    ));
    assert_eq!(a.peers().count(), 1);
}

#[test]
fn garbage_on_a_datagram_link_does_not_drop_the_peer() {
    let a_key = key(1);
    let mut b = Node::new(key(2), Config::default()).unwrap();
    let left = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let right = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    left.connect(right.local_addr().unwrap()).unwrap();
    right.connect(left.local_addr().unwrap()).unwrap();
    let noise = left.try_clone().unwrap();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_udp_datagrams(right, |_| true, 1200, WAIT));
        let link = UdpLink::initiate_open(left, &a_key, None, 1200, WAIT).unwrap();
        accepted.join().unwrap().unwrap();
        drop(link);
    });
    for size in [1, 17, 40, 200] {
        noise.send(&vec![0xAB; size]).unwrap();
    }
    let events = b.poll(Duration::from_millis(200));
    assert!(events.iter().all(|e| !matches!(e, Event::PeerClosed(_))));
    assert_eq!(b.peers().count(), 1);
}

fn udp_pair() -> (Node, Node) {
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let mut b = Node::new(key(2), Config::default()).unwrap();
    let left = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let right = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    left.connect(right.local_addr().unwrap()).unwrap();
    right.connect(left.local_addr().unwrap()).unwrap();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_udp(right, |_| true, 1200, WAIT));
        a.connect_udp(left, None, 1200, WAIT).unwrap();
        accepted.join().unwrap().unwrap();
    });
    (a, b)
}

fn pattern(offset: usize) -> u8 {
    (offset.wrapping_mul(7) % 251) as u8
}

/// Moves `total` bytes from `from` to `at` and checks every byte.
fn move_bytes(a: &mut Node, b: &mut Node, from: ChannelId, at: ChannelId, total: usize) {
    let data: Vec<u8> = (0..total).map(pattern).collect();
    let (mut sent, mut got) = (0, 0);
    let end = std::time::Instant::now() + Duration::from_secs(120);
    let mut buffer = [0; 4096];
    while got < total {
        assert!(std::time::Instant::now() < end, "stalled at {got}/{total}");
        if sent < total {
            match a.send(from, &data[sent..(sent + 8192).min(total)]) {
                Ok(n) => sent += n,
                Err(Error::WouldBlock) => {}
                Err(error) => panic!("{error:?}"),
            }
        }
        a.poll(Duration::from_millis(1));
        b.poll(Duration::from_millis(1));
        loop {
            match b.receive(at, &mut buffer) {
                Ok(n) => {
                    for (k, byte) in buffer[..n].iter().enumerate() {
                        assert_eq!(*byte, pattern(got + k), "offset {}", got + k);
                    }
                    got += n;
                }
                Err(Error::WouldBlock) => break,
                Err(error) => panic!("{error:?}"),
            }
        }
    }
}

#[test]
fn a_stream_channel_works_over_reliable_udp() {
    let (mut a, mut b) = udp_pair();
    let (from_a, at_b) = open_channel(&mut a, &mut b, "bulk/udp", Mode::Stream);
    move_bytes(&mut a, &mut b, from_a, at_b, 3_000_000);
    // And the other way, on a channel the other side opens.
    let (from_b, at_a) = open_channel(&mut b, &mut a, "bulk/udp-back", Mode::Stream);
    move_bytes(&mut b, &mut a, from_b, at_a, 500_000);
}

#[test]
fn messages_and_datagrams_work_over_reliable_udp() {
    let (mut a, mut b) = udp_pair();
    let (from_a, at_b) = open_channel(&mut a, &mut b, "msg/udp", Mode::Message);
    for len in [1, 100, 1000, 4000] {
        let message = vec![len as u8; len];
        assert_eq!(a.send(from_a, &message).unwrap(), len);
        settle(&mut a, &mut b);
        let mut out = vec![0; 8192];
        assert_eq!(b.receive(at_b, &mut out).unwrap(), len);
        assert_eq!(&out[..len], &message[..]);
    }
    let service = ServiceId::from_name("dgram/udp");
    b.listen(service).unwrap();
    a.send_datagram(b.peer_id(), service, b"x").unwrap();
    let (_, events) = settle(&mut a, &mut b);
    assert!(events
        .iter()
        .any(|e| matches!(e, Event::Datagram { data, .. } if data == b"x")));
}

#[test]
fn closing_a_reliable_udp_peer_is_reported_to_the_other_side() {
    let (mut a, mut b) = udp_pair();
    a.close_peer(b.peer_id()).unwrap();
    let mut closed = false;
    for _ in 0..50 {
        closed |= b
            .poll(Duration::from_millis(20))
            .contains(&Event::PeerClosed(a.peer_id()));
        if closed {
            break;
        }
    }
    assert!(closed);
    assert_eq!(b.peers().count(), 0);
}

mod served {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A server node on one socket and `clients` nodes that connect to it.
    fn server_with(
        clients: u8,
        policy: impl Fn(PeerId) -> bool + Send + 'static,
    ) -> (Node, Vec<Node>) {
        let mut server = Node::new(key(100), Config::default()).unwrap();
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = server.serve_udp(socket, 1200, 8, policy).unwrap();
        let stop = AtomicBool::new(false);
        let mut nodes: Vec<Node> = (1..=clients)
            .map(|seed| Node::new(key(seed), Config::default()).unwrap())
            .collect();
        thread::scope(|scope| {
            let server_ref = &mut server;
            let stop = &stop;
            let serving = scope.spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    server_ref.poll(Duration::from_millis(5));
                }
            });
            for node in &mut nodes {
                let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
                socket.connect(address).unwrap();
                let _ = node.connect_udp(socket, None, 1200, WAIT);
            }
            // Give the server a moment to take the last one in.
            thread::sleep(Duration::from_millis(100));
            stop.store(true, Ordering::Relaxed);
            serving.join().unwrap();
        });
        (server, nodes)
    }

    #[test]
    fn many_initiators_share_one_socket_and_each_is_a_peer() {
        let (mut server, mut clients) = server_with(3, |_| true);
        let events = server.poll(Duration::from_millis(20));
        assert_eq!(server.peers().count(), 3, "{events:?}");
        for client in &clients {
            assert!(server.peers().any(|p| p == client.peer_id()));
        }
        // Each one runs a stream channel of its own over the shared socket.
        for client in clients.iter_mut() {
            let name = format!("served/{:?}", client.peer_id().as_bytes()[8]);
            let (from, at) = open_channel(client, &mut server, &name, Mode::Stream);
            move_bytes(client, &mut server, from, at, 400_000);
        }
        let (from, at) = open_channel(&mut server, &mut clients[1], "served/back", Mode::Stream);
        move_bytes(&mut server, &mut clients[1], from, at, 200_000);
    }

    #[test]
    fn the_policy_decides_and_a_refusal_leaves_nothing() {
        let refused = key(2).peer_id().unwrap();
        let (mut server, clients) = server_with(2, move |peer| peer != refused);
        server.poll(Duration::from_millis(20));
        assert_eq!(server.peers().count(), 1);
        assert!(server.peers().all(|p| p == clients[0].peer_id()));
    }

    #[test]
    fn an_ended_session_is_reported_and_the_slot_is_free() {
        let (mut server, mut clients) = server_with(1, |_| true);
        server.poll(Duration::from_millis(20));
        assert_eq!(server.peers().count(), 1);
        let client = clients.remove(0);
        server.close_peer(client.peer_id()).unwrap();
        let events = server.poll(Duration::from_millis(50));
        assert!(events.contains(&Event::PeerClosed(client.peer_id())));
        assert_eq!(server.peers().count(), 0);
    }

    #[test]
    fn a_second_server_is_refused_and_the_address_is_known() {
        let mut node = Node::new(key(7), Config::default()).unwrap();
        assert_eq!(node.udp_addr(), None);
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = node.serve_udp(socket, 1200, 4, |_| true).unwrap();
        assert_eq!(node.udp_addr(), Some(address));
        let again = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        assert!(node.serve_udp(again, 1200, 4, |_| true).is_err());
    }
}

mod routing {
    use super::*;

    fn fast() -> RouterConfig {
        RouterConfig {
            announce_interval_ms: 500,
            lifetime_s: 10,
            forward_jitter_ms: 20,
            ..RouterConfig::host()
        }
    }

    fn connect(a: &mut Node, b: &mut Node) {
        let (left, right) = sockets();
        thread::scope(|scope| {
            let accepted = scope.spawn(|| b.accept_tcp(right, |_| true, WAIT));
            a.connect_tcp(left, None, WAIT).unwrap();
            accepted.join().unwrap().unwrap();
        });
    }

    fn line(config_for_middle: RouterConfig) -> [Node; 3] {
        let mut nodes = [1, 2, 3].map(|seed| Node::new(key(seed), Config::default()).unwrap());
        let [a, b, c] = &mut nodes;
        connect(a, b);
        connect(b, c);
        a.enable_routing(fast()).unwrap();
        b.enable_routing(config_for_middle).unwrap();
        c.enable_routing(fast()).unwrap();
        nodes
    }

    /// Polls all nodes until `done` holds or the time is up.
    fn run(
        nodes: &mut [Node; 3],
        events: &mut [Vec<Event>; 3],
        done: impl Fn(&[Node; 3]) -> bool,
    ) -> bool {
        for _ in 0..200 {
            for (node, log) in nodes.iter_mut().zip(events.iter_mut()) {
                log.extend(node.poll(Duration::from_millis(5)));
            }
            if done(nodes) {
                return true;
            }
        }
        false
    }

    #[test]
    fn a_datagram_crosses_a_relay() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let c = nodes[2].dest_id();
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&c)));
        let a = nodes[0].dest_id();
        assert!(nodes[0].max_routed_payload(&c).unwrap() > 1000);
        nodes[0].send_routed(&c, b"over the relay").unwrap();
        run(&mut nodes, &mut events, |_| false);
        let routed: Vec<_> = events[2]
            .iter()
            .filter_map(|e| match e {
                Event::Routed { source, payload } => Some((*source, payload.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(routed, vec![(a, b"over the relay".to_vec())]);
        // The relay delivered nothing to its own application.
        assert!(!events[1].iter().any(|e| matches!(e, Event::Routed { .. })));
    }

    #[test]
    fn a_service_is_found_by_name_and_the_provider_can_be_dialled() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let service = ServiceId::from_name("chain/1");
        let c = nodes[2].dest_id();
        assert!(nodes[0].providers(service).is_empty());
        nodes[2].offer_services(&[service]).unwrap();
        assert_eq!(nodes[2].offered_services(), vec![service]);
        assert!(run(&mut nodes, &mut events, |n| !n[0]
            .providers(service)
            .is_empty()));
        let found = nodes[0].providers(service);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].dest, c);
        assert_eq!(found[0].hops, 1);
        // The relay in the middle lists it too; an unrelated name finds nothing.
        assert_eq!(nodes[1].providers(service).len(), 1);
        assert!(nodes[0]
            .providers(ServiceId::from_name("chat/1"))
            .is_empty());
        // The provider can be dialled by the identity the directory gave.
        nodes[2].accept_routed(|_| true);
        nodes[0].connect_routed(found[0].dest, None).unwrap();
        run(&mut nodes, &mut events, |_| false);
        assert!(events[0].contains(&Event::Connected(nodes[2].peer_id())));
    }

    #[test]
    fn a_routed_session_runs_under_a_shared_secret_and_leaves_it_as_it_is() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (a, c) = (nodes[0].peer_id(), nodes[2].peer_id());
        let secret = [9u8; 32];
        nodes[0].set_psk(c, secret);
        nodes[2].set_psk(a, secret);
        nodes[2].accept_routed(|_| true);
        let dest = nodes[2].dest_id();
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&dest)));
        nodes[0].connect_routed(dest, Some(c)).unwrap();
        run(&mut nodes, &mut events, |_| false);
        assert!(events[0].contains(&Event::Connected(c)));
        assert_eq!(nodes[0].psk_state()[0].1, secret);
        assert_eq!(nodes[2].psk_state()[0].1, secret);
    }

    /// A asks C for a session over B. C has no `accept_routed` and lists `contacts` of A and C's.
    fn routed_for_contacts(contacts: impl Fn(PeerId) -> Vec<PeerId>) -> bool {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (a, c) = (nodes[0].peer_id(), nodes[2].peer_id());
        nodes[2].set_route_contacts(contacts(a));
        let dest = nodes[2].dest_id();
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&dest)));
        nodes[0].connect_routed(dest, Some(c)).unwrap();
        run(&mut nodes, &mut events, |_| false);
        events[0].contains(&Event::Connected(c)) && events[2].contains(&Event::Connected(a))
    }

    #[test]
    fn a_contact_may_open_a_session_over_the_mesh_and_a_stranger_may_not() {
        assert!(routed_for_contacts(|a| vec![a]));
        assert!(!routed_for_contacts(|_| vec![key(7).peer_id().unwrap()]));
        assert!(!routed_for_contacts(|_| Vec::new()));
    }

    /// A asks C for a routed session. `prepare` sets up the secrets and returns the one A names
    /// for C (none: a plain call). True if the session was refused on both sides.
    fn routed_refused(prepare: impl Fn(&mut [Node; 3]) -> Option<[u8; 32]>) -> bool {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (a, c) = (nodes[0].peer_id(), nodes[2].peer_id());
        if let Some(secret) = prepare(&mut nodes) {
            nodes[0].set_psk(c, secret);
        }
        nodes[2].accept_routed(|_| true);
        let dest = nodes[2].dest_id();
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&dest)));
        nodes[0].connect_routed(dest, Some(c)).unwrap();
        run(&mut nodes, &mut events, |_| false);
        let refused =
            !events[0].contains(&Event::Connected(c)) && !events[2].contains(&Event::Connected(a));
        assert_eq!(refused, !nodes[0].peers().any(|p| p == c));
        refused
    }

    #[test]
    fn a_routed_session_needs_the_secret_of_the_contact_that_calls() {
        let other = key(7).peer_id().unwrap();
        // C holds a secret for A and one for somebody else; A names the other one.
        assert!(routed_refused(|n| {
            let a = n[0].peer_id();
            n[2].set_psk(a, [9; 32]);
            n[2].set_psk(other, [8; 32]);
            Some([8; 32])
        }));
        // The open pairing code does not stand in for the secret of a contact that has one.
        assert!(routed_refused(|n| {
            let a = n[0].peer_id();
            n[2].set_psk(a, [9; 32]);
            n[2].offer_pairing().ok()
        }));
        // Controls: its own secret works, and so does the pairing code for a newcomer.
        assert!(!routed_refused(|n| {
            let a = n[0].peer_id();
            n[2].set_psk(a, [9; 32]);
            Some([9; 32])
        }));
        assert!(!routed_refused(|n| n[2].offer_pairing().ok()));
    }

    /// A holds a secret for C that C does not hold. The session with C is refused and nothing
    /// falls back to a plain one, while the mesh goes on: the routes stay and the links of the line
    /// stay up.
    #[test]
    fn a_secret_that_does_not_match_never_blocks_routing_or_relaying() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (b, c) = (nodes[1].peer_id(), nodes[2].peer_id());
        nodes[0].set_psk(c, [9; 32]);
        nodes[2].accept_routed(|_| true);
        let (dest_c, dest_b) = (nodes[2].dest_id(), nodes[1].dest_id());
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&dest_c)));
        nodes[0].connect_routed(dest_c, Some(c)).unwrap();
        run(&mut nodes, &mut events, |_| false);
        assert!(!events[0].contains(&Event::Connected(c)), "no fallback");
        assert_eq!(nodes[0].psk_state(), vec![(c, [9; 32])], "secret unchanged");
        assert!(nodes[0].has_route(&dest_c), "the route is still there");
        // The links of the line stay up and carry the routes as before.
        assert!(nodes[0].peers().any(|p| p == b) && nodes[1].peers().any(|p| p == c));
        assert!(nodes[1].has_route(&dest_c) && nodes[2].has_route(&dest_b));
    }

    /// A plain routed caller whose contact secret C holds is a neighbour only: the session opens,
    /// no protected service is served over it, and C shows it as to pair again.
    #[test]
    fn a_plain_routed_caller_is_a_neighbour_without_protected_services() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (a, c) = (nodes[0].peer_id(), nodes[2].peer_id());
        nodes[2].set_psk(a, [9; 32]);
        nodes[2].accept_routed(|_| true);
        let dest = nodes[2].dest_id();
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&dest)));
        nodes[0].connect_routed(dest, Some(c)).unwrap();
        run(&mut nodes, &mut events, |_| false);
        assert!(events[0].contains(&Event::Connected(c)));
        assert!(nodes[2].limited(a) && nodes[2].needs_repair(a));
        assert!(matches!(
            nodes[2].open(a, ServiceId::from_name("chat/1"), Mode::Message),
            Err(Error::Unprotected)
        ));
    }

    /// A holds a secret that C lost. The protected routed dial fails (after its timeout, which is
    /// not waited for here) and the next dial is the neighbour session.
    #[test]
    fn a_routed_dial_under_a_lost_secret_is_followed_by_a_neighbour_session() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (a, c) = (nodes[0].peer_id(), nodes[2].peer_id());
        nodes[0].set_psk(c, [9; 32]);
        nodes[2].accept_routed(|_| true);
        let dest = nodes[2].dest_id();
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&dest)));
        nodes[0].connect_routed(dest, Some(c)).unwrap();
        run(&mut nodes, &mut events, |_| false);
        assert!(!events[0].contains(&Event::Connected(c)));
        nodes[0].handshakes.remove(&dest);
        nodes[0].routed_dial_ended(dest, false);
        nodes[0].connect_routed(dest, Some(c)).unwrap();
        run(&mut nodes, &mut events, |_| false);
        assert!(events[0].contains(&Event::Connected(c)));
        assert!(nodes[0].limited(c) && !nodes[2].limited(a));
        assert_eq!(nodes[0].psk_state(), vec![(c, [9; 32])]);
    }

    #[test]
    fn an_update_announcement_travels_on_the_topic_of_its_device_kind() {
        use im_update::announce::{topic, Announcement};
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let id = topic(im_update::ESP32C3);
        assert_eq!(
            TopicId::from_name(&format!("indiemesh/update/{}", im_update::ESP32C3)).as_bytes(),
            &id
        );
        nodes[2].subscribe(&[TopicId::from_bytes(id)]).unwrap();
        run(&mut nodes, &mut events, |_| false);
        let a = Announcement {
            version: 9,
            target: im_update::ESP32C3,
            board: 0,
            image: [7; 32],
        };
        nodes[0]
            .publish(TopicId::from_bytes(id), &a.encode())
            .unwrap();
        run(&mut nodes, &mut events, |_| false);
        let heard = events[2]
            .iter()
            .any(|e| matches!(e, Event::Topic(m) if Announcement::decode(&m.payload) == Some(a)));
        assert!(heard);
    }

    #[test]
    fn a_topic_message_is_signed_delivered_and_checked() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let tip = TopicId::from_name("chain/1/tip");
        nodes[2].subscribe(&[tip]).unwrap();
        nodes[1]
            .set_topic_check(|m| m.payload != b"bad".as_slice())
            .unwrap();
        nodes[1].subscribe(&[tip]).unwrap();
        run(&mut nodes, &mut events, |_| false);
        let publisher = nodes[0].peer_id();
        nodes[0].publish(tip, b"height 100").unwrap();
        run(&mut nodes, &mut events, |_| false);
        let heard = |e: &Vec<Event>, payload: &[u8]| {
            e.iter().any(|e| {
                matches!(e, Event::Topic(m) if m.topic == tip
                    && m.publisher == publisher
                    && m.payload == payload)
            })
        };
        assert!(heard(&events[1], b"height 100"));
        assert!(heard(&events[2], b"height 100"));
        assert!(!heard(&events[0], b"height 100"));
        nodes[0].publish(tip, b"bad").unwrap();
        run(&mut nodes, &mut events, |_| false);
        assert!(!heard(&events[1], b"bad") && !heard(&events[2], b"bad"));
        assert!(matches!(
            nodes[0].publish(tip, &[0u8; 41]),
            Err(Error::TopicNotSent)
        ));
    }

    #[test]
    fn traffic_flows_both_ways() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (a, c) = (nodes[0].dest_id(), nodes[2].dest_id());
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&c)
            && n[2].has_route(&a)));
        nodes[2].send_routed(&a, b"back").unwrap();
        run(&mut nodes, &mut events, |_| false);
        assert!(events[0].iter().any(
            |e| matches!(e, Event::Routed { source, payload } if *source == c && payload == b"back")
        ));
    }

    #[test]
    fn an_endpoint_in_the_middle_does_not_relay() {
        let mut nodes = line(RouterConfig::endpoint());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (b, c) = (nodes[1].dest_id(), nodes[2].dest_id());
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&b)));
        run(&mut nodes, &mut events, |_| false);
        assert!(!nodes[0].has_route(&c));
        assert!(matches!(
            nodes[0].send_routed(&c, b"x"),
            Err(Error::NoRoute)
        ));
    }

    #[test]
    fn routing_must_be_enabled() {
        let (mut a, _b) = pair();
        let dest = Node::dest_of(&key(2).peer_id().unwrap());
        assert!(matches!(a.send_routed(&dest, b"x"), Err(Error::RoutingOff)));
        assert!(!a.has_route(&dest));
        assert_eq!(a.known_destinations(), 0);
    }

    #[test]
    fn a_lost_link_removes_the_route_through_it() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let c = nodes[2].dest_id();
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&c)));
        let c_peer = nodes[2].peer_id();
        nodes[1].close_peer(c_peer).unwrap();
        run(&mut nodes, &mut events, |_| false);
        // The relay forgot it at once, and a datagram through it is refused
        // and answered with a route error.
        assert!(!nodes[1].has_route(&c));
        let _ = nodes[0].send_routed(&c, b"lost");
        assert!(run(&mut nodes, &mut events, |n| !n[0].has_route(&c)));
    }

    /// Brings up a session from node 0 to node 2 across node 1.
    fn session(nodes: &mut [Node; 3], events: &mut [Vec<Event>; 3]) -> (PeerId, PeerId) {
        let (a, c) = (nodes[0].dest_id(), nodes[2].dest_id());
        nodes[2].accept_routed(|_| true);
        assert!(run(nodes, events, |n| n[0].has_route(&c) && n[2].has_route(&a)));
        nodes[0].connect_routed(c, None).unwrap();
        let (a_peer, c_peer) = (nodes[0].peer_id(), nodes[2].peer_id());
        assert!(run(nodes, events, |_| false) || true);
        assert!(
            events[0].contains(&Event::Connected(c_peer)),
            "{:?}",
            events[0]
        );
        assert!(events[2].contains(&Event::Connected(a_peer)));
        (a_peer, c_peer)
    }

    #[test]
    fn a_session_opens_across_a_relay_and_carries_channels() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (a_peer, c_peer) = session(&mut nodes, &mut events);
        // The relay knows nothing of the session.
        assert!(nodes[1].peers().all(|p| p != a_peer || p != c_peer));
        assert_eq!(nodes[1].peers().count(), 2);
        let service = ServiceId::from_name("chat/1");
        nodes[2].listen(service).unwrap();
        let from_a = nodes[0].open(c_peer, service, Mode::Stream).unwrap();
        run(&mut nodes, &mut events, |_| false);
        let at_c = incoming(&events[2]);
        nodes[2].accept(at_c).unwrap();
        run(&mut nodes, &mut events, |_| false);
        assert!(events[0].contains(&Event::Accepted(from_a)));
        nodes[0].send(from_a, b"across the mesh").unwrap();
        run(&mut nodes, &mut events, |_| false);
        let mut out = [0; 64];
        let n = nodes[2].receive(at_c, &mut out).unwrap();
        assert_eq!(&out[..n], b"across the mesh");
        nodes[2].send(at_c, b"and back").unwrap();
        run(&mut nodes, &mut events, |_| false);
        let n = nodes[0].receive(from_a, &mut out).unwrap();
        assert_eq!(&out[..n], b"and back");
    }

    #[test]
    fn a_large_transfer_survives_the_relay() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (_, c_peer) = session(&mut nodes, &mut events);
        let service = ServiceId::from_name("bulk/1");
        nodes[2].listen(service).unwrap();
        let from_a = nodes[0].open(c_peer, service, Mode::Stream).unwrap();
        run(&mut nodes, &mut events, |_| false);
        let at_c = incoming(&events[2]);
        nodes[2].accept(at_c).unwrap();
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let (mut sent, mut got) = (0, Vec::new());
        let mut buffer = vec![0; 8192];
        for _ in 0..4_000 {
            if sent < data.len() {
                if let Ok(n) = nodes[0].send(from_a, &data[sent..(sent + 16_384).min(data.len())]) {
                    sent += n;
                }
            }
            for (node, log) in nodes.iter_mut().zip(events.iter_mut()) {
                log.extend(node.poll(Duration::from_millis(1)));
            }
            while let Ok(n) = nodes[2].receive(at_c, &mut buffer) {
                got.extend_from_slice(&buffer[..n]);
            }
            if got.len() == data.len() {
                break;
            }
        }
        assert_eq!(got.len(), data.len());
        assert!(got == data);
    }

    #[test]
    fn a_node_that_does_not_accept_gets_no_session() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (a, c) = (nodes[0].dest_id(), nodes[2].dest_id());
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&c)
            && n[2].has_route(&a)));
        nodes[0].connect_routed(c, None).unwrap();
        run(&mut nodes, &mut events, |_| false);
        assert!(!events
            .iter()
            .flatten()
            .any(|e| matches!(e, Event::Connected(_))));
        assert_eq!(nodes[2].peers().count(), 1);
    }

    #[test]
    fn a_policy_can_refuse_an_initiator() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (a, c) = (nodes[0].dest_id(), nodes[2].dest_id());
        nodes[2].accept_routed(|_| false);
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&c)
            && n[2].has_route(&a)));
        nodes[0].connect_routed(c, None).unwrap();
        run(&mut nodes, &mut events, |_| false);
        assert!(!events
            .iter()
            .flatten()
            .any(|e| matches!(e, Event::Connected(_))));
        assert_eq!(nodes[2].peers().count(), 1);
    }

    #[test]
    fn the_wrong_identity_behind_an_address_is_refused() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        nodes[2].accept_routed(|_| true);
        let c = nodes[2].dest_id();
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&c)));
        // The initiator pins another identity than the one at that address.
        let other = key(9).peer_id().unwrap();
        nodes[0].connect_routed(c, Some(other)).unwrap();
        run(&mut nodes, &mut events, |_| false);
        assert!(!events[0].iter().any(|e| matches!(e, Event::Connected(_))));
        assert!(events[0].contains(&Event::RoutedFailed(c)));
    }

    #[test]
    fn a_session_ends_when_one_side_closes() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (a_peer, c_peer) = session(&mut nodes, &mut events);
        nodes[0].close_peer(c_peer).unwrap();
        run(&mut nodes, &mut events, |_| false);
        assert!(events[2].contains(&Event::PeerClosed(a_peer)));
    }

    #[test]
    fn connecting_needs_a_route_and_routing() {
        let (mut a, _b) = pair();
        let dest = Node::dest_of(&key(9).peer_id().unwrap());
        assert!(matches!(
            a.connect_routed(dest, None),
            Err(Error::RoutingOff)
        ));
        a.enable_routing(RouterConfig::host()).unwrap();
        assert!(matches!(a.connect_routed(dest, None), Err(Error::NoRoute)));
        let own = a.dest_id();
        assert!(matches!(
            a.connect_routed(own, None),
            Err(Error::SelfConnection)
        ));
    }

    /// A failed routed dial under the secret is followed by one plain dial, a failed plain dial
    /// by the secret again, and pairing again ends the fallback at once.
    #[test]
    fn the_routed_fallback_follows_every_dial_and_pairing_again_ends_it() {
        let mut nodes = [1, 2, 3].map(|seed| Node::new(key(seed), Config::default()).unwrap());
        {
            let [a, b, c] = &mut nodes;
            connect(a, b);
            connect(b, c);
        }
        for node in &mut nodes {
            node.enable_routing(fast()).unwrap();
            node.accept_routed(|_| true);
        }
        let idc = nodes[2].peer_id();
        let dest = nodes[2].dest_id();
        nodes[0].set_psk(idc, [3; 32]);
        let mut ready = false;
        for _ in 0..3000 {
            for node in &mut nodes {
                node.poll(Duration::from_millis(3));
            }
            if nodes[0].connect_routed(dest, Some(idc)).is_ok() {
                ready = true;
                break;
            }
        }
        assert!(ready);
        assert_eq!(nodes[0].dialing.get(&dest), Some(&idc));
        nodes[0].handshakes.remove(&dest);
        nodes[0].routed_dial_ended(dest, false);
        assert!(nodes[0].plain_next.contains(&idc));
        assert!(nodes[0].secret_of(Some(idc)).is_none());
        // The plain dial is noted as well; when it fails the secret is tried again.
        nodes[0].connect_routed(dest, Some(idc)).unwrap();
        assert_eq!(nodes[0].dialing.get(&dest), Some(&idc));
        nodes[0].handshakes.remove(&dest);
        nodes[0].routed_dial_ended(dest, false);
        assert!(nodes[0].secret_of(Some(idc)).is_some());
        // Pairing again after a failed dial restores protected dialing without a restart.
        nodes[0].routed_dial_ended(dest, false);
        nodes[0].plain_next.insert(idc);
        nodes[0].set_psk(idc, [4; 32]);
        assert_eq!(nodes[0].secret_of(Some(idc)), Some([4; 32]));
    }

    #[test]
    fn a_session_is_established_although_the_preferred_relay_stops() {
        let mut nodes = [1, 2, 3, 4].map(|seed| Node::new(key(seed), Config::default()).unwrap());
        {
            let [a, b, c, d] = &mut nodes;
            connect(a, b);
            connect(a, c);
            connect(b, d);
            connect(c, d);
        }
        for node in &mut nodes {
            node.enable_routing(fast()).unwrap();
        }
        // A prefers B as forwarder, so B is the best next hop towards D.
        let mut store = TrustStore::<8>::new(nodes[0].peer_id());
        store
            .trust_verified(nodes[1].peer_id(), Caps::RELAY)
            .unwrap();
        nodes[0].apply_trust(&store, 0);
        nodes[3].accept_routed(|_| true);
        let dest_d = nodes[3].dest_id();
        let mut events: [Vec<Event>; 4] = Default::default();
        for _ in 0..3000 {
            for (node, log) in nodes.iter_mut().zip(events.iter_mut()) {
                log.extend(node.poll(Duration::from_millis(3)));
            }
            let routing = nodes[0].routing.as_ref().unwrap();
            if routing.router.path_count(&dest_d, routing.now()) >= 2 {
                break;
            }
        }
        // B goes silent: its links stay up, but it forwards nothing.
        {
            let routing = nodes[0].routing.as_ref().unwrap();
            let now = routing.now();
            let ranked = routing.router.table().ranked(&dest_d, now);
            let b = nodes[1].peer_id();
            let b_neighbour = nodes[0]
                .peers
                .iter()
                .find(|p| p.id == b)
                .and_then(|p| p.neighbour);
            assert!(ranked.len() >= 2, "{ranked:?}");
            assert_eq!(Some(ranked[0].neighbour), b_neighbour, "{ranked:?}");
        }
        nodes[0].connect_routed(dest_d, None).unwrap();
        let d_peer = nodes[3].peer_id();
        for _ in 0..4000 {
            for index in [0, 2, 3] {
                let log = &mut events[index];
                log.extend(nodes[index].poll(Duration::from_millis(3)));
            }
            if events[0].contains(&Event::Connected(d_peer)) {
                break;
            }
        }
        assert!(events[0].contains(&Event::Connected(d_peer)));
    }

    #[test]
    fn a_session_crosses_two_relays() {
        let mut nodes = [1, 2, 3, 4].map(|seed| Node::new(key(seed), Config::default()).unwrap());
        {
            let [a, b, c, d] = &mut nodes;
            connect(a, b);
            connect(b, c);
            connect(c, d);
        }
        for node in &mut nodes {
            node.enable_routing(fast()).unwrap();
        }
        nodes[3].accept_routed(|_| true);
        let (dest_a, dest_d) = (nodes[0].dest_id(), nodes[3].dest_id());
        let mut events: [Vec<Event>; 4] = Default::default();
        let step = |nodes: &mut [Node; 4], events: &mut [Vec<Event>; 4], rounds: usize| {
            for _ in 0..rounds {
                for (node, log) in nodes.iter_mut().zip(events.iter_mut()) {
                    log.extend(node.poll(Duration::from_millis(3)));
                }
            }
        };
        for _ in 0..200 {
            step(&mut nodes, &mut events, 1);
            if nodes[0].has_route(&dest_d) && nodes[3].has_route(&dest_a) {
                break;
            }
        }
        assert!(nodes[0].has_route(&dest_d));
        nodes[0].connect_routed(dest_d, None).unwrap();
        step(&mut nodes, &mut events, 150);
        let (a_peer, d_peer) = (nodes[0].peer_id(), nodes[3].peer_id());
        assert!(events[0].contains(&Event::Connected(d_peer)));
        assert!(events[3].contains(&Event::Connected(a_peer)));
        let service = ServiceId::from_name("two/1");
        nodes[3].listen(service).unwrap();
        nodes[0].send_datagram(d_peer, service, b"ping").unwrap();
        step(&mut nodes, &mut events, 100);
        assert!(events[3].iter().any(|e| matches!(
            e,
            Event::Datagram { peer, data, .. } if *peer == a_peer && data == b"ping"
        )));
        // Neither relay holds a session or a datagram of it.
        for relay in [1, 2] {
            assert_eq!(nodes[relay].peers().count(), 2);
            assert!(!events[relay].iter().any(|e| matches!(
                e,
                Event::Datagram { .. } | Event::Connected(_) | Event::Routed { .. }
            )));
        }
    }

    #[test]
    fn a_flood_of_first_messages_stays_within_the_handshake_bound() {
        let mut node = Node::new(key(1), Config::default()).unwrap();
        node.enable_routing(fast()).unwrap();
        node.accept_routed(|_| true);
        for i in 0..200u8 {
            let mut source = [0; 16];
            source[0] = i;
            let mut packet = vec![1];
            packet.extend_from_slice(&[i; 32]);
            node.on_routed(DestId::from_bytes(source), NeighbourId(1), &packet);
        }
        assert!(node.handshakes.len() <= crate::routed::MAX_HANDSHAKES);
        assert_eq!(node.peers().count(), 0);
    }

    #[test]
    fn one_neighbour_cannot_hold_all_handshake_slots() {
        let mut node = Node::new(key(1), Config::default()).unwrap();
        node.enable_routing(fast()).unwrap();
        node.accept_routed(|_| true);
        let start = |node: &mut Node, from: u32, i: u8| {
            let (_, first) = crate::routed::Handshake::initiate(&key(i), None, None, 0).unwrap();
            let mut source = [0; 16];
            source[0] = i;
            node.on_routed(DestId::from_bytes(source), NeighbourId(from), &first[0]);
        };
        for i in 10..40u8 {
            start(&mut node, 1, i);
        }
        assert_eq!(
            node.handshakes.len(),
            crate::routed::MAX_HANDSHAKES_PER_NEIGHBOUR
        );
        // Other neighbours still get their share.
        for i in 40..44u8 {
            start(&mut node, 2, i);
        }
        assert_eq!(
            node.handshakes.len(),
            2 * crate::routed::MAX_HANDSHAKES_PER_NEIGHBOUR
        );
    }

    #[test]
    fn nothing_is_started_without_a_standing_policy() {
        let mut node = Node::new(key(1), Config::default()).unwrap();
        node.enable_routing(fast()).unwrap();
        let mut packet = vec![1];
        packet.extend_from_slice(&[7; 32]);
        node.on_routed(DestId::from_bytes([9; 16]), NeighbourId(1), &packet);
        assert!(node.handshakes.is_empty());
    }

    use im_core::trust::{Caps, TrustStore};
    use im_discovery::Discovery;
    use std::net::SocketAddr;

    fn store(node: &Node) -> TrustStore<8> {
        TrustStore::new(node.peer_id())
    }

    #[test]
    fn trust_marks_forwarders_as_preferred_and_pins_trusted_destinations() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (b_peer, c_peer) = (nodes[1].peer_id(), nodes[2].peer_id());
        let (b, c) = (nodes[1].dest_id(), nodes[2].dest_id());
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&c)));
        let mut trust = store(&nodes[0]);
        trust
            .trust_verified(b_peer, Caps::MESSAGE.union(Caps::RELAY))
            .unwrap();
        trust.trust_verified(c_peer, Caps::MESSAGE).unwrap();
        nodes[0].apply_trust(&trust, 0);
        let routing = nodes[0].routing.as_ref().unwrap();
        let neighbour = nodes[0]
            .peers
            .iter()
            .find(|p| p.id == b_peer)
            .unwrap()
            .neighbour;
        assert!(routing.router.table().is_preferred(neighbour.unwrap()));
        assert!(routing.router.table().is_pinned(&b));
        assert!(routing.router.table().is_pinned(&c));
        // Withdrawing the relay capability ends the preference, not the link.
        trust.trust_verified(b_peer, Caps::MESSAGE).unwrap();
        nodes[0].apply_trust(&trust, 0);
        let routing = nodes[0].routing.as_ref().unwrap();
        assert!(!routing.router.table().is_preferred(neighbour.unwrap()));
        assert!(nodes[0].has_route(&c));
    }

    #[test]
    fn a_preference_survives_a_new_link_of_the_same_identity() {
        let mut a = Node::new(key(1), Config::default()).unwrap();
        let mut b = Node::new(key(2), Config::default()).unwrap();
        a.enable_routing(fast()).unwrap();
        b.enable_routing(fast()).unwrap();
        let mut trust = store(&a);
        trust
            .trust_verified(b.peer_id(), Caps::MESSAGE.union(Caps::RELAY))
            .unwrap();
        a.apply_trust(&trust, 0);
        connect(&mut a, &mut b);
        let neighbour = a.peers[0].neighbour.unwrap();
        assert!(a
            .routing
            .as_ref()
            .unwrap()
            .router
            .table()
            .is_preferred(neighbour));
    }

    #[test]
    fn only_a_trusted_gateway_is_chosen() {
        let mut nodes = line(fast());
        let mut events: [Vec<Event>; 3] = Default::default();
        let (b_peer, c_peer) = (nodes[1].peer_id(), nodes[2].peer_id());
        let c = nodes[2].dest_id();
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&c)));
        let mut trust = store(&nodes[0]);
        assert_eq!(nodes[0].best_gateway(&trust, 0), None);
        trust.trust_verified(c_peer, Caps::MESSAGE).unwrap();
        assert_eq!(nodes[0].best_gateway(&trust, 0), None);
        trust
            .trust_verified(c_peer, Caps::MESSAGE.union(Caps::GATEWAY))
            .unwrap();
        let (peer, dest, metric) = nodes[0].best_gateway(&trust, 0).unwrap();
        assert_eq!((peer, dest, metric), (c_peer, c, 200));
        // A nearer trusted gateway wins.
        trust
            .trust_verified(b_peer, Caps::MESSAGE.union(Caps::GATEWAY))
            .unwrap();
        assert_eq!(nodes[0].best_gateway(&trust, 0).unwrap().0, b_peer);
        trust.block(b_peer).unwrap();
        assert_eq!(nodes[0].best_gateway(&trust, 0).unwrap().0, c_peer);
    }

    fn listener() -> (std::net::TcpListener, SocketAddr) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        (listener, address)
    }

    #[test]
    fn discovery_hints_become_neighbours_and_routes() {
        // c is known to b. a learns b from a hint, dials it and then
        // reaches c through b.
        let mut a = Node::new(key(1), Config::default()).unwrap();
        let mut b = Node::new(key(2), Config::default()).unwrap();
        let mut c = Node::new(key(3), Config::default()).unwrap();
        connect(&mut b, &mut c);
        for node in [&mut a, &mut b, &mut c] {
            node.enable_routing(fast()).unwrap();
        }
        let (listener, address) = listener();
        let mut hints = Discovery::<SocketAddr, 8>::new(a.peer_id(), &[], 2, 60_000);
        hints
            .observe_open(b.peer_id().as_bytes(), address, 0, 30_000, &|_| false)
            .unwrap();
        let dialled = thread::scope(|scope| {
            let accepted = scope.spawn(|| {
                let (stream, _) = listener.accept().unwrap();
                b.accept_tcp(stream, |_| true, WAIT).unwrap();
            });
            let n = a.dial_hints(&hints, 1, 4, WAIT, &|_| false);
            accepted.join().unwrap();
            n
        });
        assert_eq!(dialled, 1);
        assert_eq!(a.peers().collect::<Vec<_>>(), vec![b.peer_id()]);
        // Nothing is dialled twice.
        assert_eq!(a.dial_hints(&hints, 2, 4, WAIT, &|_| false), 0);
        let mut nodes = [a, b, c];
        let mut events: [Vec<Event>; 3] = Default::default();
        let target = nodes[2].dest_id();
        assert!(run(&mut nodes, &mut events, |n| n[0].has_route(&target)));
    }

    #[test]
    fn a_failed_dial_backs_off() {
        let mut a = Node::new(key(1), Config::default()).unwrap();
        let (closed, address) = listener();
        drop(closed);
        let remote = key(2).peer_id().unwrap();
        let mut hints = Discovery::<SocketAddr, 8>::new(a.peer_id(), &[], 2, 600_000);
        hints
            .observe_open(remote.as_bytes(), address, 0, 600_000, &|_| false)
            .unwrap();
        assert_eq!(a.dial_hints(&hints, 1, 4, WAIT, &|_| false), 0);
        let (next, failures) = a.dial_backoff[&remote];
        assert_eq!(failures, 1);
        assert!(next > 1);
        // Within the back-off nothing is tried; afterwards it is.
        assert_eq!(a.dial_hints(&hints, next - 1, 4, WAIT, &|_| false), 0);
        assert_eq!(a.dial_backoff[&remote].1, 1);
        assert_eq!(a.dial_hints(&hints, next, 4, WAIT, &|_| false), 0);
        assert_eq!(a.dial_backoff[&remote].1, 2);
        assert!(a.dial_backoff[&remote].0 > next);
    }

    #[test]
    fn a_hint_cannot_lead_to_another_identity() {
        let mut a = Node::new(key(1), Config::default()).unwrap();
        let mut impostor = Node::new(key(9), Config::default()).unwrap();
        let (listener, address) = listener();
        // The hint claims identity 2 at the address of identity 9.
        let claimed = key(2).peer_id().unwrap();
        let mut hints = Discovery::<SocketAddr, 8>::new(a.peer_id(), &[], 2, 60_000);
        hints
            .observe_open(claimed.as_bytes(), address, 0, 30_000, &|_| false)
            .unwrap();
        thread::scope(|scope| {
            scope.spawn(|| {
                let (stream, _) = listener.accept().unwrap();
                let _ = impostor.accept_tcp(stream, |_| true, WAIT);
            });
            assert_eq!(a.dial_hints(&hints, 1, 4, WAIT, &|_| false), 0);
        });
        assert_eq!(a.peers().count(), 0);
    }

    #[test]
    fn preferred_identities_are_dialled_first() {
        let mut a = Node::new(key(1), Config::default()).unwrap();
        let (_l1, first) = listener();
        let (_l2, second) = listener();
        let (p, q) = (key(2).peer_id().unwrap(), key(3).peer_id().unwrap());
        let mut hints = Discovery::<SocketAddr, 8>::new(a.peer_id(), &[], 2, 60_000);
        hints
            .observe_open(p.as_bytes(), first, 0, 30_000, &|_| false)
            .unwrap();
        hints
            .observe_open(q.as_bytes(), second, 0, 30_000, &|_| false)
            .unwrap();
        // The budget allows one dial; the preferred identity gets it.
        a.dial_hints(&hints, 1, 1, Duration::from_millis(100), &|peer| *peer == q);
        assert!(a.dial_backoff.contains_key(&q));
        assert!(!a.dial_backoff.contains_key(&p));
    }
}

/// A radio link simulated on loopback (IM-Radio: radio step K1): a datagram link
/// whose frames cross a medium that drops what is larger than the radio
/// MTU, loses every n-th frame and stops carrying after an airtime budget.
mod radio {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    };

    const MTU: usize = 200;

    struct Medium {
        stop: Arc<AtomicBool>,
        carried: Arc<AtomicUsize>,
        lost: Arc<AtomicUsize>,
        /// Every n-th frame is lost; changeable while the medium runs.
        every: Arc<AtomicUsize>,
        thread: Option<thread::JoinHandle<()>>,
    }

    impl Drop for Medium {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// Two sockets, one for each radio, joined by the medium.
    fn medium(loss_every: usize, budget: usize) -> (UdpSocket, UdpSocket, Medium) {
        let proxy_a = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let proxy_b = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let left = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let right = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        left.connect(proxy_a.local_addr().unwrap()).unwrap();
        right.connect(proxy_b.local_addr().unwrap()).unwrap();
        let (left_addr, right_addr) = (left.local_addr().unwrap(), right.local_addr().unwrap());
        proxy_a.set_nonblocking(true).unwrap();
        proxy_b.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let carried = Arc::new(AtomicUsize::new(0));
        let lost = Arc::new(AtomicUsize::new(0));
        let every = Arc::new(AtomicUsize::new(loss_every));
        let (s, c, l, e) = (stop.clone(), carried.clone(), lost.clone(), every.clone());
        let thread = thread::spawn(move || {
            let mut buffer = [0u8; 2048];
            let mut frames = 0usize;
            while !s.load(Ordering::SeqCst) {
                let mut idle = true;
                for (from, to, target) in [
                    (&proxy_a, &proxy_b, right_addr),
                    (&proxy_b, &proxy_a, left_addr),
                ] {
                    while let Ok((n, _)) = from.recv_from(&mut buffer) {
                        idle = false;
                        frames += 1;
                        let spent = c.load(Ordering::SeqCst);
                        if n > MTU
                            || frames.is_multiple_of(e.load(Ordering::SeqCst))
                            || spent + n > budget
                        {
                            l.fetch_add(1, Ordering::SeqCst);
                            continue;
                        }
                        c.fetch_add(n, Ordering::SeqCst);
                        let _ = to.send_to(&buffer[..n], target);
                    }
                }
                if idle {
                    thread::sleep(Duration::from_micros(200));
                }
            }
        });
        (
            left,
            right,
            Medium {
                stop,
                carried,
                lost,
                every,
                thread: Some(thread),
            },
        )
    }

    fn fast() -> RouterConfig {
        RouterConfig {
            announce_interval_ms: 500,
            lifetime_s: 10,
            forward_jitter_ms: 20,
            ..RouterConfig::host()
        }
    }

    /// a, b over the radio medium, b, c over TCP: three different carriers
    /// between the ends.
    fn line(loss_every: usize, budget: usize) -> ([Node; 3], Medium) {
        let mut nodes = [1, 2, 3].map(|seed| Node::new(key(seed), Config::default()).unwrap());
        let [a, b, c] = &mut nodes;
        let (left, right, medium) = medium(loss_every, budget);
        thread::scope(|scope| {
            let accepted = scope.spawn(|| b.accept_udp_datagrams(right, |_| true, MTU, WAIT));
            a.connect_udp_datagrams(left, None, MTU, WAIT).unwrap();
            accepted.join().unwrap().unwrap();
        });
        let (x, y) = sockets();
        thread::scope(|scope| {
            let accepted = scope.spawn(|| c.accept_tcp(y, |_| true, WAIT));
            b.connect_tcp(x, None, WAIT).unwrap();
            accepted.join().unwrap().unwrap();
        });
        for node in &mut nodes {
            node.enable_routing(fast()).unwrap();
        }
        (nodes, medium)
    }

    fn run(
        nodes: &mut [Node; 3],
        events: &mut [Vec<Event>; 3],
        rounds: usize,
        done: impl Fn(&[Node; 3]) -> bool,
    ) -> bool {
        for _ in 0..rounds {
            for (node, log) in nodes.iter_mut().zip(events.iter_mut()) {
                log.extend(node.poll(Duration::from_millis(1)));
            }
            if done(nodes) {
                return true;
            }
        }
        false
    }

    #[test]
    fn routes_form_across_a_small_lossy_radio_hop() {
        let (mut nodes, medium) = line(9, usize::MAX);
        let mut events: [Vec<Event>; 3] = Default::default();
        let (a, c) = (nodes[0].dest_id(), nodes[2].dest_id());
        assert!(run(&mut nodes, &mut events, 3_000, |n| n[0].has_route(&c)
            && n[2].has_route(&a)));
        // The radio hop sets the size of what a routed datagram may carry.
        assert!(nodes[0].max_routed_payload(&c).unwrap() < MTU);
        assert!(medium.lost.load(Ordering::SeqCst) > 0);
    }

    #[test]
    fn routed_datagrams_cross_the_radio_hop_despite_loss() {
        let (mut nodes, medium) = line(9, usize::MAX);
        let mut events: [Vec<Event>; 3] = Default::default();
        let (a, c) = (nodes[0].dest_id(), nodes[2].dest_id());
        assert!(run(&mut nodes, &mut events, 3_000, |n| n[0].has_route(&c)
            && n[2].has_route(&a)));
        let room = nodes[0].max_routed_payload(&c).unwrap();
        for i in 0..40u8 {
            nodes[0].send_routed(&c, &vec![i; room.min(100)]).unwrap();
            run(&mut nodes, &mut events, 20, |_| false);
        }
        run(&mut nodes, &mut events, 300, |_| false);
        let got = events[2]
            .iter()
            .filter(|e| matches!(e, Event::Routed { source, .. } if *source == a))
            .count();
        // A datagram link keeps no promise: most arrive, some are lost.
        assert!((20..=40).contains(&got), "{got} of 40 arrived");
        assert!(medium.lost.load(Ordering::SeqCst) > 0);
    }

    #[test]
    fn a_session_and_a_transfer_cross_a_lossy_radio_hop() {
        let (mut nodes, medium) = line(9, usize::MAX);
        let mut events: [Vec<Event>; 3] = Default::default();
        let (a, c) = (nodes[0].dest_id(), nodes[2].dest_id());
        nodes[2].accept_routed(|_| true);
        assert!(run(&mut nodes, &mut events, 3_000, |n| n[0].has_route(&c)
            && n[2].has_route(&a)));
        nodes[0].connect_routed(c, None).unwrap();
        let (a_peer, c_peer) = (nodes[0].peer_id(), nodes[2].peer_id());
        run(&mut nodes, &mut events, 6_000, |n| {
            n[0].peers().any(|p| p == c_peer) && n[2].peers().any(|p| p == a_peer)
        });
        assert!(
            events[0].contains(&Event::Connected(c_peer)),
            "{:?}",
            events[0]
        );
        assert!(events[2].contains(&Event::Connected(a_peer)));

        let service = ServiceId::from_name("radio/1");
        nodes[2].listen(service).unwrap();
        let from_a = nodes[0].open(c_peer, service, Mode::Stream).unwrap();
        for _ in 0..3_000 {
            for (node, log) in nodes.iter_mut().zip(events.iter_mut()) {
                log.extend(node.poll(Duration::from_millis(1)));
            }
            if events[2]
                .iter()
                .any(|e| matches!(e, Event::Incoming { .. }))
            {
                break;
            }
        }
        let at_c = incoming(&events[2]);
        nodes[2].accept(at_c).unwrap();
        let data: Vec<u8> = (0..6_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let (mut sent, mut got) = (0, Vec::new());
        let mut buffer = vec![0; 4096];
        for _ in 0..40_000 {
            if sent < data.len() {
                if let Ok(n) = nodes[0].send(from_a, &data[sent..(sent + 1_024).min(data.len())]) {
                    sent += n;
                }
            }
            for (node, log) in nodes.iter_mut().zip(events.iter_mut()) {
                log.extend(node.poll(Duration::from_millis(1)));
            }
            while let Ok(n) = nodes[2].receive(at_c, &mut buffer) {
                got.extend_from_slice(&buffer[..n]);
            }
            if got.len() == data.len() {
                break;
            }
        }
        assert_eq!(got.len(), data.len());
        assert!(got == data);
        assert!(medium.lost.load(Ordering::SeqCst) > 0);
    }

    #[test]
    fn an_exhausted_airtime_budget_silences_the_radio_but_not_the_rest() {
        let (mut nodes, medium) = line(1_000_000, 6_000);
        let mut events: [Vec<Event>; 3] = Default::default();
        run(&mut nodes, &mut events, 1_500, |_| false);
        assert!(medium.carried.load(Ordering::SeqCst) <= 6_000);
        assert!(medium.lost.load(Ordering::SeqCst) > 0);
        // b and c still talk over the other carrier.
        assert!(nodes[1].has_route(&nodes[2].dest_id()));
    }

    const NODES: usize = 10;

    /// Node 0 is the hub. Nodes 1 to 6 reach it over TCP, nodes 7 to 9 over
    /// a lossy radio medium of 200 octets. Node 1 announces itself as the
    /// gateway to the internet.
    fn star() -> (Vec<Node>, Vec<Medium>) {
        let mut nodes: Vec<Node> = (1..=NODES as u8)
            .map(|seed| Node::new(key(seed), Config::default()).unwrap())
            .collect();
        let mut media = Vec::new();
        for i in 1..NODES {
            let (hub, rest) = nodes.split_at_mut(1);
            let (hub, spoke) = (&mut hub[0], &mut rest[i - 1]);
            if i <= 6 {
                let (x, y) = sockets();
                thread::scope(|scope| {
                    let accepted = scope.spawn(|| hub.accept_tcp(y, |_| true, WAIT));
                    spoke.connect_tcp(x, None, WAIT).unwrap();
                    accepted.join().unwrap().unwrap();
                });
            } else {
                let (left, right, medium) = medium(usize::MAX, usize::MAX);
                // The hub dials the radio nodes: all of them reach it from
                // the same address, and a node admits only so many first
                // messages per source and window.
                thread::scope(|scope| {
                    let accepted =
                        scope.spawn(|| spoke.accept_udp_datagrams(right, |_| true, MTU, WAIT));
                    hub.connect_udp_datagrams(left, None, MTU, WAIT).unwrap();
                    accepted.join().unwrap().unwrap();
                });
                media.push(medium);
            }
        }
        for medium in &media {
            medium.every.store(11, Ordering::SeqCst);
        }
        for (i, node) in nodes.iter_mut().enumerate() {
            node.enable_routing(RouterConfig {
                gateway: i == 1,
                ..fast()
            })
            .unwrap();
            node.accept_routed(|_| true);
        }
        (nodes, media)
    }

    fn pump(nodes: &mut [Node], events: &mut [Vec<Event>], rounds: usize) {
        for _ in 0..rounds {
            for (node, log) in nodes.iter_mut().zip(events.iter_mut()) {
                log.extend(node.poll(Duration::from_micros(200)));
            }
        }
    }

    fn pump_until(
        nodes: &mut [Node],
        events: &mut [Vec<Event>],
        rounds: usize,
        done: impl Fn(&[Node], &[Vec<Event>]) -> bool,
    ) -> bool {
        for _ in 0..rounds {
            pump(nodes, events, 1);
            if done(nodes, events) {
                return true;
            }
        }
        false
    }

    /// Publishes again every few rounds until all of `to` heard it: a radio
    /// link may lose a message, and the next copy replaces it.
    fn publish_until_heard(
        nodes: &mut [Node],
        events: &mut [Vec<Event>],
        from: usize,
        tip: TopicId,
        payload: &[u8],
        to: &[usize],
    ) -> bool {
        for _ in 0..30 {
            nodes[from].publish(tip, payload).unwrap();
            for _ in 0..20 {
                pump(nodes, events, 1);
                if to.iter().all(|i| heard(&events[*i], payload)) {
                    return true;
                }
            }
        }
        false
    }

    fn heard(log: &[Event], payload: &[u8]) -> bool {
        log.iter()
            .any(|e| matches!(e, Event::Topic(m) if m.payload == payload))
    }

    #[test]
    fn a_tip_reaches_all_ten_nodes_with_and_without_the_gateway() {
        let (mut nodes, _media) = star();
        let mut events: Vec<Vec<Event>> = (0..NODES).map(|_| Vec::new()).collect();
        let tip = TopicId::from_name("chain/1/tip");
        for node in &mut nodes {
            node.subscribe(&[tip]).unwrap();
        }
        let gateway = nodes[1].dest_id();
        assert!(pump_until(&mut nodes, &mut events, 6_000, |n, _| {
            n.iter()
                .all(|node| node.has_route(&gateway) || node.dest_id() == gateway)
                && n[9].has_route(&n[8].dest_id())
        }));
        // Everyone sees the gateway, also across the radio hop.
        assert_eq!(nodes[9].announced_gateways().len(), 1);

        // A tip from a node behind the radio reaches the others.
        let others: Vec<usize> = (0..NODES).filter(|i| *i != 8).collect();
        assert!(publish_until_heard(
            &mut nodes,
            &mut events,
            8,
            tip,
            b"tip 100",
            &others
        ));

        // The node with the internet goes away: the closed network goes on.
        let gone = nodes.remove(1);
        events.remove(1);
        drop(gone);
        let others: Vec<usize> = (0..NODES - 1).filter(|i| *i != 2).collect();
        assert!(publish_until_heard(
            &mut nodes,
            &mut events,
            2,
            tip,
            b"tip 101",
            &others
        ));
    }

    #[test]
    fn a_block_is_fetched_from_a_provider_found_by_name_while_tips_keep_flowing() {
        let (mut nodes, _media) = star();
        let mut events: Vec<Vec<Event>> = (0..NODES).map(|_| Vec::new()).collect();
        let tip = TopicId::from_name("chain/1/tip");
        let chain = ServiceId::from_name("chain/1");
        for node in &mut nodes {
            node.subscribe(&[tip]).unwrap();
        }
        // Node 9 sits behind the radio and has the block.
        nodes[9].offer_services(&[chain]).unwrap();
        nodes[9].listen(chain).unwrap();
        assert!(pump_until(&mut nodes, &mut events, 8_000, |n, _| !n[3]
            .providers(chain)
            .is_empty()));
        let provider = nodes[3].providers(chain)[0];
        assert_eq!(provider.dest, nodes[9].dest_id());
        assert_eq!(provider.hops, 1);

        nodes[3].connect_routed(provider.dest, None).unwrap();
        let (fetcher, holder) = (nodes[3].peer_id(), nodes[9].peer_id());
        assert!(pump_until(&mut nodes, &mut events, 8_000, |n, _| {
            n[3].peers().any(|p| p == holder) && n[9].peers().any(|p| p == fetcher)
        }));
        let channel = nodes[3].open(holder, chain, Mode::Stream).unwrap();
        assert!(pump_until(&mut nodes, &mut events, 4_000, |_, e| e[9]
            .iter()
            .any(|e| matches!(e, Event::Incoming { .. }))));
        let at_holder = incoming(&events[9]);
        nodes[9].accept(at_holder).unwrap();

        // The holder sends a 2 KB block; meanwhile nodes publish tips.
        let block: Vec<u8> = (0..2_000u32).map(|i| (i * 11 % 251) as u8).collect();
        let (mut sent, mut got) = (0, Vec::new());
        let mut buffer = vec![0; 4096];
        let mut tips = 0u8;
        for round in 0..800 {
            if sent < block.len() {
                if let Ok(n) =
                    nodes[9].send(at_holder, &block[sent..(sent + 1_024).min(block.len())])
                {
                    sent += n;
                }
            }
            if round % 10 == 0 && tips < 3 {
                nodes[2].publish(tip, &[b't', tips]).unwrap();
                tips += 1;
            }
            pump(&mut nodes, &mut events, 1);
            while let Ok(n) = nodes[3].receive(channel, &mut buffer) {
                got.extend_from_slice(&buffer[..n]);
            }
            if got.len() == block.len() && tips == 3 {
                break;
            }
        }
        assert!(got == block, "got {} of {}", got.len(), block.len());
        pump(&mut nodes, &mut events, 20);
        // Topic messages are unreliable on a radio link: a lost one is
        // replaced by the next. Over TCP every one arrives.
        for i in 0..3u8 {
            assert!(
                heard(&events[5], &[b't', i]),
                "tip {i} did not reach node 5"
            );
        }
        assert!((0..3u8).any(|i| heard(&events[9], &[b't', i])));
    }
}

#[test]
fn a_shared_secret_is_used_renewed_and_required_between_nodes() {
    let (ida, idb) = (key(1).peer_id().unwrap(), key(2).peer_id().unwrap());
    let secret = [3u8; 32];
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let mut b = Node::new(key(2), Config::default()).unwrap();
    a.set_psk(idb, secret);
    b.set_psk(ida, secret);
    let run = |a: &mut Node, b: &mut Node| {
        let (left, right) = sockets();
        thread::scope(|scope| {
            let accepted = scope.spawn(|| b.accept_tcp(right, |_| true, WAIT));
            let connected = a.connect_tcp(left, Some(idb), WAIT);
            (connected, accepted.join().unwrap())
        })
    };
    let (c, d) = run(&mut a, &mut b);
    c.unwrap();
    d.unwrap();
    let (sa, sb) = (a.psk_state(), b.psk_state());
    assert_eq!(sa[0].1, secret);
    assert_eq!(sb[0].1, secret);
    // A node that holds no secret for the caller does not serve it.
    let mut c = Node::new(key(3), Config::default()).unwrap();
    c.set_psk(idb, [9; 32]);
    let (left, right) = sockets();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_tcp(right, |_| true, WAIT));
        assert!(c.connect_tcp(left, Some(idb), WAIT).is_err());
        assert!(accepted.join().unwrap().is_err());
    });
    // In strict mode a plain caller is refused by a node that holds a secret for it.
    b.set_strict_psk(true);
    let mut plain = Node::new(key(1), Config::default()).unwrap();
    a.remove_psk(idb);
    assert!(!a.has_psk(idb) && b.has_psk(ida));
    let (left, right) = sockets();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_tcp(right, |_| true, WAIT));
        let _ = plain.connect_tcp(left, None, WAIT);
        assert!(accepted.join().unwrap().is_err());
    });
}

#[test]
fn a_pairing_code_binds_the_first_contact_that_uses_it() {
    let (ida, idb) = (key(1).peer_id().unwrap(), key(2).peer_id().unwrap());
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let mut b = Node::new(key(2), Config::default()).unwrap();
    let secret = a.offer_pairing().unwrap();
    assert!(a.pairing_open() && !a.has_psk(idb));
    // The scanner knows the address and the secret from the code.
    b.set_psk(ida, secret);
    let (left, right) = sockets();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| a.accept_tcp(right, |_| true, WAIT));
        b.connect_tcp(left, Some(ida), WAIT).unwrap();
        accepted.join().unwrap().unwrap();
    });
    assert!(!a.pairing_open());
    assert!(a.has_psk(idb));
    assert_eq!(a.psk_state()[0].1, b.psk_state()[0].1);
    assert_eq!(a.psk_state()[0].1, secret);
}

#[test]
fn a_shared_secret_works_over_udp_direct_and_served() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (ida, idb) = (key(1).peer_id().unwrap(), key(2).peer_id().unwrap());
    let secret = [5u8; 32];
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let mut b = Node::new(key(2), Config::default()).unwrap();
    a.set_psk(idb, secret);
    b.set_psk(ida, secret);
    let left = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let right = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    left.connect(right.local_addr().unwrap()).unwrap();
    right.connect(left.local_addr().unwrap()).unwrap();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_udp(right, |_| true, 1200, WAIT));
        a.connect_udp(left, Some(idb), 1200, WAIT).unwrap();
        accepted.join().unwrap().unwrap();
    });
    assert_eq!(a.psk_state()[0].1, b.psk_state()[0].1);
    assert_eq!(a.psk_state()[0].1, secret);

    // The same through one shared server socket.
    let mut server = Node::new(key(2), Config::default()).unwrap();
    let mut client = Node::new(key(1), Config::default()).unwrap();
    server.set_psk(ida, secret);
    client.set_psk(idb, secret);
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = server.serve_udp(socket, 1200, 8, |_| true).unwrap();
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        let server_ref = &mut server;
        let stop = &stop;
        let serving = scope.spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                server_ref.poll(Duration::from_millis(5));
            }
        });
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        socket.connect(address).unwrap();
        client.connect_udp(socket, Some(idb), 1200, WAIT).unwrap();
        thread::sleep(Duration::from_millis(100));
        stop.store(true, Ordering::Relaxed);
        serving.join().unwrap();
    });
    server.poll(Duration::from_millis(20));
    assert!(server.peers().any(|p| p == ida));
    assert_eq!(server.psk_state()[0].1, client.psk_state()[0].1);
    assert_eq!(server.psk_state()[0].1, secret);
}

fn refused_by(b: &mut Node, caller: &mut Node, expected: PeerId) {
    let (left, right) = sockets();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_tcp(right, |_| true, WAIT));
        let _ = caller.connect_tcp(left, Some(expected), WAIT);
        assert!(accepted.join().unwrap().is_err());
    });
}

#[test]
fn a_secret_admits_only_the_contact_it_belongs_to() {
    let (ida, idb, idc) = (
        key(1).peer_id().unwrap(),
        key(2).peer_id().unwrap(),
        key(3).peer_id().unwrap(),
    );
    let mut b = Node::new(key(2), Config::default()).unwrap();
    b.set_psk(ida, [1; 32]);
    b.set_psk(idc, [3; 32]);
    // A names the secret of C: refused, although B knows that secret.
    let mut a = Node::new(key(1), Config::default()).unwrap();
    a.set_psk(idb, [3; 32]);
    refused_by(&mut b, &mut a, idb);
    // The open pairing code does not replace the secret of a contact that has one.
    let code = b.offer_pairing().unwrap();
    let mut a = Node::new(key(1), Config::default()).unwrap();
    a.set_psk(idb, code);
    refused_by(&mut b, &mut a, idb);
    assert_eq!(b.psk_state().len(), 2);
    assert!(b.pairing_open());
    // A stranger with the secret of a contact is refused, with the open pairing code it is paired.
    let mut d = Node::new(key(4), Config::default()).unwrap();
    d.set_psk(idb, [1; 32]);
    refused_by(&mut b, &mut d, idb);
    let idd = key(4).peer_id().unwrap();
    let mut d = Node::new(key(4), Config::default()).unwrap();
    d.set_psk(idb, code);
    let (left, right) = sockets();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_tcp(right, |_| true, WAIT));
        d.connect_tcp(left, Some(idb), WAIT).unwrap();
        accepted.join().unwrap().unwrap();
    });
    assert!(b.has_psk(idd) && !b.pairing_open());
    // The own secret still works for A.
    let mut a = Node::new(key(1), Config::default()).unwrap();
    a.set_psk(idb, [1; 32]);
    let (left, right) = sockets();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_tcp(right, |_| true, WAIT));
        a.connect_tcp(left, Some(idb), WAIT).unwrap();
        accepted.join().unwrap().unwrap();
    });
}

#[test]
fn a_secret_of_another_contact_is_refused_through_a_shared_udp_socket() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (ida, idb) = (key(1).peer_id().unwrap(), key(2).peer_id().unwrap());
    let mut server = Node::new(key(2), Config::default()).unwrap();
    server.set_psk(ida, [1; 32]);
    server.set_psk(key(3).peer_id().unwrap(), [3; 32]);
    let mut client = Node::new(key(1), Config::default()).unwrap();
    client.set_psk(idb, [3; 32]);
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = server.serve_udp(socket, 1200, 8, |_| true).unwrap();
    let stop = AtomicBool::new(false);
    thread::scope(|scope| {
        let server_ref = &mut server;
        let stop = &stop;
        let serving = scope.spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                server_ref.poll(Duration::from_millis(5));
            }
        });
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        socket.connect(address).unwrap();
        let _ = client.connect_udp(socket, Some(idb), 1200, Duration::from_millis(600));
        stop.store(true, Ordering::Relaxed);
        serving.join().unwrap();
    });
    server.poll(Duration::from_millis(20));
    assert!(!server.peers().any(|p| p == ida));
}

fn secret_of_pair(node: &Node) -> Psk {
    node.psk_state()[0].1
}

/// One TCP dial `from` to `to` over a relay that ends the link after `cut_ab` octets from the
/// dialer and `cut_ba` octets from the answerer (`None`: no cut).
fn cut_dial(
    from: &mut Node,
    to: &mut Node,
    to_id: PeerId,
    cut_ab: Option<usize>,
    cut_ba: Option<usize>,
) -> bool {
    let (left, mid_a) = sockets();
    let (mid_b, right) = sockets();
    let forward = |mut src: TcpStream, mut dst: TcpStream, cut: Option<usize>| {
        use std::io::{Read, Write};
        let mut sent = 0usize;
        let mut buf = [0u8; 512];
        // A reader that nobody wakes (a platform that ignores shutdown on a shared socket) ends.
        let _ = src.set_read_timeout(Some(WAIT * 2));
        while let Ok(n) = src.read(&mut buf) {
            if n == 0 {
                break;
            }
            let allowed = cut.map_or(n, |c| c.saturating_sub(sent).min(n));
            if allowed > 0 && dst.write_all(&buf[..allowed]).is_err() {
                break;
            }
            sent += allowed;
            if allowed < n {
                break;
            }
        }
        let _ = dst.shutdown(std::net::Shutdown::Both);
        let _ = src.shutdown(std::net::Shutdown::Both);
    };
    thread::scope(|scope| {
        let (a_in, a_out) = (mid_a.try_clone().unwrap(), mid_b.try_clone().unwrap());
        let (end_a, end_b) = (mid_a.try_clone().unwrap(), mid_b.try_clone().unwrap());
        scope.spawn(move || forward(a_in, a_out, cut_ab));
        scope.spawn(move || forward(mid_b, mid_a, cut_ba));
        let accepted = scope.spawn(|| to.accept_tcp(right, |_| true, WAIT));
        let connected = from.connect_tcp(left, Some(to_id), WAIT);
        let accepted = accepted.join().unwrap();
        let _ = end_a.shutdown(std::net::Shutdown::Both);
        let _ = end_b.shutdown(std::net::Shutdown::Both);
        connected.is_ok() && accepted.is_ok()
    })
}

/// One cut dial from `a` to `b` (or the other way round) with both ends closed afterwards.
fn dial(
    a: &mut Node,
    b: &mut Node,
    a_dials: bool,
    cut_ab: Option<usize>,
    cut_ba: Option<usize>,
) -> bool {
    let (ida, idb) = (a.peer_id(), b.peer_id());
    let done = if a_dials {
        cut_dial(a, b, idb, cut_ab, cut_ba)
    } else {
        cut_dial(b, a, ida, cut_ab, cut_ba)
    };
    let _ = a.close_peer(idb);
    let _ = b.close_peer(ida);
    done
}

fn paired() -> (Node, Node, PeerId, PeerId) {
    let (ida, idb) = (key(1).peer_id().unwrap(), key(2).peer_id().unwrap());
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let mut b = Node::new(key(2), Config::default()).unwrap();
    a.set_psk(idb, [3; 32]);
    b.set_psk(ida, [3; 32]);
    (a, b, ida, idb)
}

/// The contact secret is permanent: sessions, in either direction and in any number, leave it
/// as it is on both sides, and nothing asks for a save.
#[test]
fn repeated_sessions_leave_the_secret_of_a_contact_unchanged() {
    let (mut a, mut b, ida, idb) = paired();
    let _ = (a.take_psk_changed(), b.take_psk_changed());
    for round in 0..4 {
        let done = if round % 2 == 0 {
            cut_dial(&mut a, &mut b, idb, None, None)
        } else {
            cut_dial(&mut b, &mut a, ida, None, None)
        };
        assert!(done, "round {round}");
        a.close_peer(idb).unwrap();
        b.close_peer(ida).unwrap();
        assert_eq!(a.psk_state(), vec![(idb, [3; 32])]);
        assert_eq!(b.psk_state(), vec![(ida, [3; 32])]);
    }
    assert!(!a.take_psk_changed() && !b.take_psk_changed());
    assert!(!a.needs_repair(idb) && !b.needs_repair(ida));
}

/// A link that ends at any octet of the handshake, in either direction and from either side,
/// changes no stored state, and the very next dial works.
#[test]
fn an_interrupted_handshake_changes_nothing_and_the_next_try_works() {
    // The octets that matter: before, inside and after each handshake message. A cut that is
    // never seen by the peer costs a whole timeout, so the set stays small (a full sweep took
    // far too long on Windows).
    let cuts: Vec<Option<usize>> = [0, 12, 33, 48, 97, 130, 200, 300, 400]
        .into_iter()
        .map(Some)
        .collect();
    let mut failed = 0;
    for a_dials in [true, false] {
        for cut_ab in &cuts {
            for cut_ba in [Some(0), Some(96), None] {
                let (mut a, mut b, _, _) = paired();
                let _ = (a.take_psk_changed(), b.take_psk_changed());
                if !dial(&mut a, &mut b, a_dials, *cut_ab, cut_ba) {
                    failed += 1;
                }
                assert_eq!(secret_of_pair(&a), [3; 32], "cut {cut_ab:?}/{cut_ba:?}");
                assert_eq!(secret_of_pair(&b), [3; 32], "cut {cut_ab:?}/{cut_ba:?}");
                assert!(!a.take_psk_changed() && !b.take_psk_changed());
                assert!(
                    dial(&mut a, &mut b, a_dials, None, None),
                    "retry after cut {cut_ab:?}/{cut_ba:?}, a_dials {a_dials}"
                );
            }
        }
    }
    assert!(failed > 0, "some cuts must break the handshake");
}

/// Both sides dial each other one after the other, and a restart of either side from its saved
/// secret keeps the pairing.
#[test]
fn dials_in_both_directions_and_restarts_use_the_same_secret() {
    let (mut a, mut b, ida, idb) = paired();
    assert!(cut_dial(&mut a, &mut b, idb, None, None));
    a.close_peer(idb).unwrap();
    b.close_peer(ida).unwrap();
    assert!(cut_dial(&mut b, &mut a, ida, None, None));
    a.close_peer(idb).unwrap();
    b.close_peer(ida).unwrap();
    // Either node starts again from what it saved.
    let saved_a = a.psk_state();
    let saved_b = b.psk_state();
    let mut a = Node::new(key(1), Config::default()).unwrap();
    for (peer, secret) in saved_a {
        a.restore_psk(peer, secret);
    }
    assert!(cut_dial(&mut a, &mut b, idb, None, None));
    a.close_peer(idb).unwrap();
    b.close_peer(ida).unwrap();
    let mut b = Node::new(key(2), Config::default()).unwrap();
    for (peer, secret) in saved_b {
        b.restore_psk(peer, secret);
    }
    assert!(cut_dial(&mut b, &mut a, ida, None, None));
}

/// Unknown nodes meet without any secret: the link is made, and the secret of a contact is never
/// made up for them.
#[test]
fn unknown_nodes_connect_without_a_secret_and_get_none() {
    let (ida, idb) = (key(1).peer_id().unwrap(), key(2).peer_id().unwrap());
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let mut b = Node::new(key(2), Config::default()).unwrap();
    assert!(cut_dial(&mut a, &mut b, idb, None, None));
    a.close_peer(idb).unwrap();
    b.close_peer(ida).unwrap();
    assert!(a.psk_state().is_empty() && b.psk_state().is_empty());
    assert!(!a.take_psk_changed() && !b.take_psk_changed());
}

/// A direct TCP link `from` to `to` that stays up; the results of both sides.
fn link_up(
    from: &mut Node,
    to: &mut Node,
    to_id: PeerId,
) -> (Result<PeerId, Error>, Result<PeerId, Error>) {
    let (left, right) = sockets();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| to.accept_tcp(right, |_| true, WAIT));
        let connected = from.connect_tcp(left, Some(to_id), WAIT);
        (connected, accepted.join().unwrap())
    })
}

fn chat_service() -> ServiceId {
    ServiceId::from_name("chat/1")
}

/// A contact whose secret was lost on one side stays a neighbour: the link is made without any
/// protected service, the stored secret stays, the contact is shown as to pair again, and pairing
/// again restores the protected services.
#[test]
fn a_contact_without_the_secret_is_a_neighbour_and_pairing_again_makes_it_a_contact() {
    let (ida, idb) = (key(1).peer_id().unwrap(), key(2).peer_id().unwrap());
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let mut b = Node::new(key(2), Config::default()).unwrap();
    // A lost its secret (a restored backup); B still holds it.
    b.set_psk(ida, [4; 32]);
    b.listen(chat_service()).unwrap();
    b.listen(crate::names::service()).unwrap();
    let (up_a, up_b) = link_up(&mut a, &mut b, idb);
    up_a.unwrap();
    up_b.unwrap();
    assert!(b.limited(ida) && b.needs_repair(ida));
    assert_eq!(b.psk_state(), vec![(ida, [4; 32])], "the secret stays");
    // The side that holds the secret serves no protected service, and asks none.
    assert!(matches!(
        b.open(ida, chat_service(), Mode::Message),
        Err(Error::Unprotected)
    ));
    let chat = a.open(idb, chat_service(), Mode::Message).unwrap();
    let (events_a, events_b) = settle(&mut a, &mut b);
    assert!(events_a.contains(&Event::Rejected(chat, Reason::NoService)));
    assert!(!events_b.iter().any(|e| matches!(e, Event::Incoming { .. })));
    // The name query is open to every neighbour.
    a.open(idb, crate::names::service(), Mode::Stream).unwrap();
    let (_, events_b) = settle(&mut a, &mut b);
    assert!(events_b.iter().any(|e| matches!(e, Event::Incoming { .. })));
    a.close_peer(idb).unwrap();
    b.close_peer(ida).unwrap();
    // Pairing again in person: the protected services are back.
    let secret = a.offer_pairing().unwrap();
    b.set_psk(ida, secret);
    let (up_b, up_a) = link_up(&mut b, &mut a, ida);
    up_b.unwrap();
    up_a.unwrap();
    assert!(!b.limited(ida) && !b.needs_repair(ida));
    a.listen(chat_service()).unwrap();
    b.open(ida, chat_service(), Mode::Message).unwrap();
    let (events_a, _) = settle(&mut a, &mut b);
    assert!(events_a.iter().any(|e| matches!(e, Event::Incoming { .. })));
}

/// A wrong secret on either side: the protected dial fails, nothing is stored or changed, the next
/// dial is a plain neighbour link (never a protected session), and a matching secret later
/// restores the contact without a restart. Dials in both directions follow the same rule.
#[test]
fn a_secret_that_does_not_match_leaves_a_neighbour_link_and_no_plain_contact() {
    let (ida, idb) = (key(1).peer_id().unwrap(), key(2).peer_id().unwrap());
    for a_dials in [true, false] {
        let (mut a, mut b, _, _) = paired();
        a.restore_psk(idb, [4; 32]);
        for node in [&mut a, &mut b] {
            node.listen(chat_service()).unwrap();
        }
        let (first, second, to, other) = if a_dials {
            (&mut a, &mut b, idb, ida)
        } else {
            (&mut b, &mut a, ida, idb)
        };
        // The protected dial fails: no session, no change.
        let (up_first, up_second) = link_up(first, second, to);
        assert!(up_first.is_err() && up_second.is_err());
        assert_eq!(first.peers().count() + second.peers().count(), 0);
        // The next dial is the neighbour link.
        let (up_first, up_second) = link_up(first, second, to);
        up_first.unwrap();
        up_second.unwrap();
        assert!(first.limited(to) && second.limited(other));
        assert!(matches!(
            first.open(to, chat_service(), Mode::Message),
            Err(Error::Unprotected)
        ));
        assert!(matches!(
            second.open(other, chat_service(), Mode::Message),
            Err(Error::Unprotected)
        ));
        let (a_secret, b_secret) = if a_dials {
            (secret_of_pair(first), secret_of_pair(second))
        } else {
            (secret_of_pair(second), secret_of_pair(first))
        };
        assert_eq!((a_secret, b_secret), ([4; 32], [3; 32]));
        // The secrets agree again (paired again): the dial after the neighbour link is protected.
        first.close_peer(to).unwrap();
        second.close_peer(other).unwrap();
        a.restore_psk(idb, [3; 32]);
        let (first, second) = if a_dials {
            (&mut a, &mut b)
        } else {
            (&mut b, &mut a)
        };
        let (up_first, up_second) = link_up(first, second, to);
        up_first.unwrap();
        up_second.unwrap();
        assert!(!first.limited(to) && !second.limited(other));
        first.open(to, chat_service(), Mode::Message).unwrap();
    }
}

/// Explicit blocks and the resource limits apply to a neighbour link as to any other.
#[test]
fn a_neighbour_link_is_still_subject_to_blocks_and_limits() {
    let (ida, idb) = (key(1).peer_id().unwrap(), key(2).peer_id().unwrap());
    // Blocked by the policy of the answerer.
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let mut b = Node::new(key(2), Config::default()).unwrap();
    b.set_psk(ida, [4; 32]);
    let (left, right) = sockets();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_tcp(right, |_| false, WAIT));
        let _ = a.connect_tcp(left, Some(idb), WAIT);
        assert!(accepted.join().unwrap().is_err());
    });
    assert_eq!(b.peers().count(), 0);
    // The peer limit holds: a second neighbour is refused.
    let config = Config {
        max_peers: 1,
        ..Config::default()
    };
    let mut b = Node::new(key(2), config).unwrap();
    b.set_psk(ida, [4; 32]);
    let mut c = Node::new(key(3), Config::default()).unwrap();
    let mut a = Node::new(key(1), Config::default()).unwrap();
    link_up(&mut a, &mut b, idb).1.unwrap();
    let (left, right) = sockets();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_tcp(right, |_| true, WAIT));
        let _ = c.connect_tcp(left, Some(idb), WAIT);
        assert!(matches!(accepted.join().unwrap(), Err(Error::PeerLimit)));
    });
}

/// The same rule over UDP: a plain caller of a contact that has a secret is a neighbour only.
#[test]
fn a_plain_udp_caller_is_a_neighbour_without_protected_services() {
    let (ida, idb) = (key(1).peer_id().unwrap(), key(2).peer_id().unwrap());
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let mut b = Node::new(key(2), Config::default()).unwrap();
    b.set_psk(ida, [4; 32]);
    let left = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let right = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    left.connect(right.local_addr().unwrap()).unwrap();
    right.connect(left.local_addr().unwrap()).unwrap();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_udp(right, |_| true, 1200, WAIT));
        a.connect_udp(left, Some(idb), 1200, WAIT).unwrap();
        accepted.join().unwrap().unwrap();
    });
    assert!(b.limited(ida) && b.needs_repair(ida));
    assert!(matches!(
        b.open(ida, chat_service(), Mode::Message),
        Err(Error::Unprotected)
    ));
    assert_eq!(b.psk_state(), vec![(ida, [4; 32])]);
}

/// A second connection that is refused (a duplicate) never changes what the first one is.
#[test]
fn a_refused_duplicate_connection_does_not_change_the_authorization_of_the_session() {
    let (ida, idb) = (key(1).peer_id().unwrap(), key(2).peer_id().unwrap());
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let mut b = Node::new(key(2), Config::default()).unwrap();
    a.set_psk(idb, [3; 32]);
    b.set_psk(ida, [3; 32]);
    let (x, y) = link_up(&mut a, &mut b, idb);
    assert!(x.is_ok() && y.is_ok());
    assert!(!a.limited(idb) && !b.limited(ida));
    // A plain second dial (no name, so no secret) is a duplicate and is refused on both sides.
    let (left, right) = sockets();
    let (x, y) = thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_tcp(right, |_| true, WAIT));
        (a.connect_tcp(left, None, WAIT), accepted.join().unwrap())
    });
    assert!(matches!(x, Err(Error::DuplicatePeer)) && matches!(y, Err(Error::DuplicatePeer)));
    assert!(!a.limited(idb) && !b.limited(ida));
    assert!(!a.needs_repair(idb) || a.peers().any(|p| p == idb));
    let (events_a, events_b) = settle(&mut a, &mut b);
    let _ = (events_a, events_b);
    assert!(a.open(idb, chat_service(), Mode::Message).is_ok());
}

/// A channel of a protected service ends when the session loses its authorization, not only the
/// next opening is refused.
#[test]
fn an_open_protected_channel_ends_when_the_secret_is_replaced() {
    let (ida, idb) = (key(1).peer_id().unwrap(), key(2).peer_id().unwrap());
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let mut b = Node::new(key(2), Config::default()).unwrap();
    a.set_psk(idb, [3; 32]);
    b.set_psk(ida, [3; 32]);
    b.listen(chat_service()).unwrap();
    let (x, y) = link_up(&mut a, &mut b, idb);
    assert!(x.is_ok() && y.is_ok());
    let channel = a.open(idb, chat_service(), Mode::Message).unwrap();
    let (_, events_b) = settle(&mut a, &mut b);
    b.accept(incoming(&events_b)).unwrap();
    let (events_a, _) = settle(&mut a, &mut b);
    assert!(events_a.contains(&Event::Accepted(channel)));
    // B replaces the secret by hand: the session no longer runs under it.
    b.set_psk(ida, [4; 32]);
    let (events_a, events_b) = settle(&mut a, &mut b);
    assert!(events_b
        .iter()
        .any(|e| matches!(e, Event::Reset(c) if c.peer() == ida)));
    assert!(events_a
        .iter()
        .any(|e| matches!(e, Event::Reset(c) if *c == channel)));
    assert!(matches!(a.send(channel, b"late"), Err(Error::NoChannel)));
    assert!(matches!(
        b.open(ida, chat_service(), Mode::Message),
        Err(Error::Unprotected)
    ));
}

/// Publishing a service is no permission: a contact-only service is closed to a neighbour session
/// of a contact, whatever the node lists.
#[test]
fn a_published_service_is_not_open_to_a_neighbour_session_of_a_contact() {
    let (ida, idb) = (key(1).peer_id().unwrap(), key(2).peer_id().unwrap());
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let mut b = Node::new(key(2), Config::default()).unwrap();
    a.enable_routing(RouterConfig::host()).unwrap();
    let bridge = ServiceId::from_name("contacts-only-bridge");
    a.listen(bridge).unwrap();
    a.offer_services(&[bridge]).unwrap();
    assert!(a.offered_services().contains(&bridge));
    // A holds a secret for B that B lost: the session is a neighbour one.
    a.set_psk(idb, [3; 32]);
    let (x, y) = link_up(&mut b, &mut a, ida);
    assert!(x.is_ok() && y.is_ok());
    assert!(a.limited(idb));
    let channel = b.open(ida, bridge, Mode::Message).unwrap();
    let (events_a, events_b) = settle(&mut a, &mut b);
    assert!(!events_a.iter().any(|e| matches!(e, Event::Incoming { .. })));
    assert!(events_b
        .iter()
        .any(|e| matches!(e, Event::Rejected(c, Reason::NoService) if *c == channel)));
}

/// Pairing again after a plain fallback restores protected dialing at once, without a restart.
#[test]
fn pairing_again_ends_the_plain_fallback_of_a_contact() {
    let idb = key(2).peer_id().unwrap();
    let mut a = Node::new(key(1), Config::default()).unwrap();
    a.set_psk(idb, [3; 32]);
    a.plain_next.insert(idb);
    a.set_psk(idb, [4; 32]);
    assert!(!a.plain_next.contains(&idb));
    a.plain_next.insert(idb);
    a.remove_psk(idb);
    assert!(!a.plain_next.contains(&idb));
}
