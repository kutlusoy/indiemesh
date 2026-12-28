use super::*;
use crate::update::Updates;
use crate::{store::Store, text::Lang};
use std::{
    net::Ipv4Addr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("im-desktop-net-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    d
}

const OWNER: [u8; 32] = [5; 32];

/// Updates of a program whose owner secret is the shared test one.
fn updates(d: &Path, version: u32, target: u8) -> Updates {
    fs::create_dir_all(d).unwrap();
    let file = d.join("update.secret");
    if !file.exists() {
        fs::write(&file, "05".repeat(32)).unwrap();
    }
    Updates::with(d, version, target)
}

const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

/// A node that listens on this thread until told to stop; reports its ports
/// and its status.
fn listener(name: &'static str) -> (thread::JoinHandle<Vec<String>>, Arc<AtomicBool>, (u16, u16)) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let (tx, rx) = mpsc::channel();
    let handle = thread::spawn(move || {
        let d = dir(name);
        let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
        let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
        tx.send(net.ports()).unwrap();
        let mut seen = Vec::new();
        while !flag.load(Ordering::Relaxed) {
            app.tick(Duration::from_millis(5));
            net.step(&mut app);
            let s = app.home().status_key.to_owned();
            if seen.last() != Some(&s) {
                seen.push(s);
            }
        }
        let _ = fs::remove_dir_all(d);
        seen
    });
    let ports = rx.recv().unwrap();
    (handle, stop, ports)
}

fn connect_and_check(
    target: impl Fn((u16, u16)) -> String,
    name: &'static str,
    client: &'static str,
) {
    let (handle, stop, ports) = listener(name);
    let d = dir(client);
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
    let note = net.connect(&mut app, &target(ports));
    assert!(note.ok, "{note:?}");
    assert_eq!(note.key, "simple.connect.done");
    let end = Instant::now() + Duration::from_secs(5);
    while app.home().status_key == "simple.status.not_connected" && Instant::now() < end {
        app.tick(Duration::from_millis(5));
    }
    assert_ne!(app.home().status_key, "simple.status.not_connected");
    assert_eq!(net.known().len(), 1);
    stop.store(true, Ordering::Relaxed);
    let seen = handle.join().unwrap();
    assert!(
        seen.iter().any(|s| s != "simple.status.not_connected"),
        "{seen:?}"
    );
    let _ = fs::remove_dir_all(d);
}

#[test]
fn two_nodes_connect_over_tcp() {
    connect_and_check(
        |(tcp, _)| format!("127.0.0.1:{tcp}"),
        "tcp-listener",
        "tcp-client",
    );
}

#[test]
fn two_nodes_connect_over_udp() {
    connect_and_check(
        |(_, udp)| format!("udp:127.0.0.1:{udp}"),
        "udp-listener",
        "udp-client",
    );
}

#[test]
fn ports_are_kept_between_starts_and_bad_targets_fail() {
    let d = dir("ports");
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let first = Net::start(&d, &mut app, LOCAL, None).unwrap().ports();
    assert_ne!(first.0, 0);
    assert!(fs::read_to_string(d.join(CONF))
        .unwrap()
        .contains(&format!("tcp={}", first.0)));
    drop(app);
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
    assert_eq!(net.ports(), first);
    for bad in ["", "nonsense", "a b:5", "udp:127.0.0.1:1x"] {
        let note = net.connect(&mut app, bad);
        assert!(!note.ok, "{bad}");
        assert_eq!(note.key, "simple.error.connect");
    }
    assert!(net.known().is_empty());
    // Addresses that do not answer wait on the list, also after a restart, until removed.
    let note = net.connect(&mut app, "127.0.0.1:1, 127.0.0.1:2");
    assert!(note.ok && note.key == "simple.connect.waiting");
    assert_eq!(net.links(), ["127.0.0.1:1", "127.0.0.1:2"]);
    assert!(net.known().is_empty());
    drop(net);
    drop(app);
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
    assert_eq!(net.links().len(), 2);
    // A switched off address stays on the list, also after a restart, and is not dialled.
    assert!(net.link_enable("127.0.0.1:1", false));
    assert!(!net.link_enable("127.0.0.1:9", false), "unknown address");
    assert!(net.link_paused("127.0.0.1:1") && !net.link_paused("127.0.0.1:2"));
    drop(net);
    drop(app);
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
    assert_eq!(net.links().len(), 2);
    assert!(net.link_paused("127.0.0.1:1"));
    // Typed in again, it is wanted again.
    net.connect(&mut app, "127.0.0.1:1");
    assert!(!net.link_paused("127.0.0.1:1"));
    assert!(net.link_enable("127.0.0.1:2", false));
    assert!(net.unlink("127.0.0.1:1") && net.unlink("127.0.0.1:2"));
    assert!(net.links().is_empty());
    assert!(!net.link_paused("127.0.0.1:2"), "removed with the address");
    let _ = fs::remove_dir_all(d);
}

#[test]
fn remembered_addresses_survive_a_restart() {
    let d = dir("known");
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
    net.remember("a.example:1");
    net.remember("b.example:2");
    net.remember("a.example:1");
    drop(net);
    drop(app);
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let net = Net::start(&d, &mut app, LOCAL, None).unwrap();
    assert_eq!(net.known(), ["b.example:2", "a.example:1"]);
    let _ = fs::remove_dir_all(d);
}

fn echo() -> SocketAddr {
    use std::io::{Read, Write};
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            thread::spawn(move || {
                let mut buf = [0; 4096];
                while let Ok(n) = stream.read(&mut buf) {
                    if n == 0 || stream.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            });
        }
    });
    address
}

#[test]
fn a_local_program_uses_a_service_of_another_node_through_expose_and_dial() {
    use std::io::{Read, Write};
    let (da, db) = (dir("bridge-a"), dir("bridge-b"));
    let target = echo();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let (tx, rx) = mpsc::channel();
    let dir_a = da.clone();
    let server = thread::spawn(move || {
        let mut a = App::open(Store::open(&dir_a).unwrap(), Lang::En).unwrap();
        let mut na = Net::start(&dir_a, &mut a, LOCAL, None).unwrap();
        assert!(na.expose(&mut a, "test/echo/1", &target.to_string()).ok);
        for bad in ["10.0.0.5:80", "no port", "[::2]:80"] {
            assert!(!na.expose(&mut a, "x", bad).ok, "{bad}");
        }
        assert!(!na.expose(&mut a, "", &target.to_string()).ok);
        tx.send((na.ports().0, a.home().my_address)).unwrap();
        while !flag.load(Ordering::Relaxed) {
            let events = a.tick(Duration::from_millis(2));
            na.step(&mut a);
            na.bridge(&mut a, &events);
        }
    });
    let (tcp, address) = rx.recv().unwrap();
    let mut b = App::open(Store::open(&db).unwrap(), Lang::En).unwrap();
    let mut nb = Net::start(&db, &mut b, LOCAL, None).unwrap();
    assert!(!nb.dial(&mut b, "junk", "test/echo/1", "1234").ok);
    // The name of a contact works like its address.
    assert!(b.add_contact(&address, "Berit").ok);
    assert!(!nb.dial(&mut b, &address, "test/echo/1", "0").ok);
    let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    assert!(
        nb.dial(&mut b, "Berit", "test/echo/1", &port.to_string())
            .ok
    );
    assert!(nb.connect(&mut b, &format!("127.0.0.1:{tcp}")).ok);
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream.set_nonblocking(true).unwrap();
    let data: Vec<u8> = (0..50_000u32).map(|i| (i % 251) as u8).collect();
    let (mut sent, mut got) = (0, Vec::new());
    let end = Instant::now() + Duration::from_secs(20);
    let mut buf = [0; 8192];
    while got.len() < data.len() && Instant::now() < end {
        if sent < data.len() {
            if let Ok(n) = stream.write(&data[sent..]) {
                sent += n;
            }
        }
        if let Ok(n) = stream.read(&mut buf) {
            got.extend_from_slice(&buf[..n]);
        }
        let events = b.tick(Duration::from_millis(2));
        nb.step(&mut b);
        nb.bridge(&mut b, &events);
    }
    stop.store(true, Ordering::Relaxed);
    server.join().unwrap();
    assert!(got == data, "got {} of {}", got.len(), data.len());
    let _ = fs::remove_dir_all(da);
    let _ = fs::remove_dir_all(db);
}

/// A node that only beacons and listens; it reports its status until stopped.
fn beaconing(
    name: &'static str,
    mine: u16,
    other: u16,
) -> (
    thread::JoinHandle<Vec<String>>,
    Arc<AtomicBool>,
    Arc<AtomicBool>,
) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let up = Arc::new(AtomicBool::new(false));
    let seen_up = up.clone();
    let handle = thread::spawn(move || {
        let d = dir(name);
        let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
        let config = beacon::Config {
            port: mine,
            targets: vec![SocketAddr::new(LOCAL, other)],
            // The IPv6 socket sits on port + 1: on a dual stack host it would take the port of the
            // other test node and leave that one without beacons.
            v6: false,
            ..beacon::Config::default()
        };
        let mut net = Net::start_with(&d, &mut app, LOCAL, None, config).unwrap();
        let mut seen = Vec::new();
        while !flag.load(Ordering::Relaxed) {
            app.tick(Duration::from_millis(5));
            net.step(&mut app);
            let s = app.home().status_key.to_owned();
            if s != "simple.status.not_connected" {
                seen_up.store(true, Ordering::Relaxed);
            }
            if seen.last() != Some(&s) {
                seen.push(s);
            }
        }
        let _ = fs::remove_dir_all(d);
        seen
    });
    (handle, stop, up)
}

#[test]
fn two_nodes_find_each_other_by_beacon_without_any_address() {
    let (a, stop_a, up_a) = beaconing("beacon-a", 47611, 47612);
    let (b, stop_b, up_b) = beaconing("beacon-b", 47612, 47611);
    // A slow machine needs more than one dial round (one every 8 seconds): wait for both.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(60)
        && !(up_a.load(Ordering::Relaxed) && up_b.load(Ordering::Relaxed))
    {
        thread::sleep(Duration::from_millis(100));
    }
    stop_a.store(true, Ordering::Relaxed);
    stop_b.store(true, Ordering::Relaxed);
    let (seen_a, seen_b) = (a.join().unwrap(), b.join().unwrap());
    assert!(
        seen_a.iter().any(|s| s != "simple.status.not_connected"),
        "{seen_a:?}"
    );
    assert!(
        seen_b.iter().any(|s| s != "simple.status.not_connected"),
        "{seen_b:?}"
    );
}

/// Five nodes, each told about only the one before it. The address book must
/// connect the rest without any further help.
#[test]
fn the_address_book_connects_a_chain_of_nodes() {
    use std::sync::atomic::AtomicUsize;
    const N: usize = 5;
    let stop = Arc::new(AtomicBool::new(false));
    let counts: Vec<Arc<AtomicUsize>> = (0..N).map(|_| Arc::new(AtomicUsize::new(0))).collect();
    let ports: Arc<std::sync::Mutex<Vec<Option<u16>>>> =
        Arc::new(std::sync::Mutex::new(vec![None; N]));
    let handles: Vec<_> = (0..N)
        .map(|i| {
            let (stop, count, ports) = (stop.clone(), counts[i].clone(), ports.clone());
            thread::spawn(move || {
                let d = dir(&format!("book{i}"));
                let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
                let beacons = im_discovery::beacon::Config {
                    port: 0,
                    ..Default::default()
                };
                let mut net = Net::start_with(&d, &mut app, LOCAL, None, beacons).unwrap();
                net.set_book_timing(Duration::from_millis(1500), Duration::from_millis(200));
                ports.lock().unwrap()[i] = Some(net.ports().0);
                let mut told = false;
                while !stop.load(Ordering::Relaxed) {
                    let events = app.tick(Duration::from_millis(5));
                    net.bridge(&mut app, &events);
                    net.step(&mut app);
                    count.store(app.easy().node().peers().count(), Ordering::Relaxed);
                    // Only the one before is told about, once it is up.
                    let before = i.checked_sub(1).and_then(|j| ports.lock().unwrap()[j]);
                    if let (false, Some(port)) = (told, before) {
                        told = net.connect(&mut app, &format!("127.0.0.1:{port}")).ok;
                    }
                }
                let known = net.book_len();
                let _ = fs::remove_dir_all(d);
                known
            })
        })
        .collect();
    let end = Instant::now() + Duration::from_secs(40);
    let connected = |counts: &[Arc<AtomicUsize>]| {
        // A chain has 1 link at its ends and 2 inside: more means the book worked.
        counts
            .iter()
            .map(|c| c.load(Ordering::Relaxed))
            .sum::<usize>()
            > 2 * (N - 1) + 2
    };
    while !connected(&counts) && Instant::now() < end {
        thread::sleep(Duration::from_millis(100));
    }
    let total: usize = counts.iter().map(|c| c.load(Ordering::Relaxed)).sum();
    stop.store(true, Ordering::Relaxed);
    let books: Vec<usize> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    let peers: Vec<usize> = counts.iter().map(|c| c.load(Ordering::Relaxed)).collect();
    assert!(
        total > 2 * (N - 1) + 2,
        "links {total}, peers {peers:?}, books {books:?}"
    );
}

#[test]
fn verified_endpoints_survive_a_restart() {
    let d = dir("persist");
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let beacons = || im_discovery::beacon::Config {
        port: 0,
        ..Default::default()
    };
    let mut net = Net::start_with(&d, &mut app, LOCAL, None, beacons()).unwrap();
    assert_eq!(net.book_len(), 0);
    let endpoint = Endpoint {
        addr: "8.8.8.8:47474".parse().unwrap(),
        udp: false,
    };
    net.verified(endpoint, Instant::now());
    drop(net);
    let mut app2 = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    drop(app);
    let net = Net::start_with(&d, &mut app2, LOCAL, None, beacons()).unwrap();
    assert_eq!(net.book_len(), 1);
    let _ = fs::remove_dir_all(d);
}

#[test]
fn three_nodes_on_one_radio_medium_link_with_each_other() {
    use im_radio::{
        frame::Region,
        soft::{Medium, Soft},
        Dongle, Info, ESP_NOW,
    };
    let air = Medium::default();
    let info = Info {
        class: ESP_NOW,
        mtu: 250,
        budget: u32::MAX,
        cost: 300,
    };
    let dongles: Vec<_> = (0..3)
        .map(|_| {
            let mut d = Dongle::open(Soft::new(&air, info)).unwrap();
            d.set_region(Region::Open).unwrap();
            d
        })
        .collect();
    let handles: Vec<_> = dongles
        .into_iter()
        .enumerate()
        .map(|(i, dongle)| {
            thread::spawn(move || {
                let d = dir(["radio-a", "radio-b", "radio-c"][i]);
                let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
                let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
                let mut dongle = Some(dongle);
                net.set_radio_finder(Box::new(move || {
                    dongle.take().map(|d| Box::new(d) as radio::Port)
                }));
                // Stay until the others are linked too, then report.
                let end = Instant::now() + Duration::from_secs(40);
                let mut full = None;
                while Instant::now() < end {
                    app.tick(Duration::from_millis(5));
                    net.step(&mut app);
                    if app.easy().node().peers().count() == 2 && full.is_none() {
                        full = Some(Instant::now() + Duration::from_secs(4));
                    }
                    if full.is_some_and(|t| Instant::now() > t) {
                        break;
                    }
                }
                let count = app.easy().node().peers().count();
                let _ = fs::remove_dir_all(d);
                count
            })
        })
        .collect();
    let counts: Vec<usize> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(counts, vec![2, 2, 2]);
}

/// A dongle and a BLE adapter at once: the neighbour found on both ends up with one session,
/// and the better link (BLE over the dongle) takes it over without a second contact.
#[test]
fn two_radios_at_once_keep_one_session_and_the_better_link_wins() {
    use im_radio::{
        frame::Region,
        soft::{Medium, Soft},
        Dongle, Info, BLE, ESP_NOW,
    };
    let (usb, gatt) = (Medium::default(), Medium::default());
    let port = |air: &Medium, class: u8, mtu: u16| {
        let mut d = Dongle::open(Soft::new(
            air,
            Info {
                class,
                mtu,
                budget: u32::MAX,
                cost: 300,
            },
        ))
        .unwrap();
        d.set_region(Region::Open).unwrap();
        d
    };
    let ports: Vec<_> = (0..2)
        .map(|_| (port(&usb, ESP_NOW, 250), port(&gatt, BLE, 20)))
        .collect();
    let handles: Vec<_> = ports
        .into_iter()
        .enumerate()
        .map(|(i, (dongle, ble))| {
            thread::spawn(move || {
                let d = dir(["two-radios-a", "two-radios-b"][i]);
                let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
                let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
                let (mut dongle, mut ble) = (Some(dongle), Some(ble));
                net.set_radio_finder(Box::new(move || {
                    dongle.take().map(|d| Box::new(d) as radio::Port)
                }));
                net.add_radio_finder(
                    LinkKind::Ble,
                    Box::new(move || ble.take().map(|d| Box::new(d) as radio::Port)),
                );
                let end = Instant::now() + Duration::from_secs(40);
                let mut settled = None;
                while Instant::now() < end {
                    app.tick(Duration::from_millis(5));
                    net.step(&mut app);
                    let node = app.easy().node();
                    let ble_up = node
                        .peers()
                        .all(|p| node.link_kind(p) == Some(LinkKind::Ble));
                    if node.peers().count() == 1 && ble_up && settled.is_none() {
                        settled = Some(Instant::now() + Duration::from_secs(5));
                    }
                    if settled.is_some_and(|t| Instant::now() > t) {
                        break;
                    }
                }
                let node = app.easy().node();
                let result: Vec<_> = node.peers().map(|p| node.link_kind(p)).collect();
                let _ = fs::remove_dir_all(d);
                result
            })
        })
        .collect();
    for handle in handles {
        assert_eq!(handle.join().unwrap(), vec![Some(LinkKind::Ble)]);
    }
}

/// A connection of a platform carrier (a GATT connection with the smallest ATT payload) becomes a
/// BLE link with the same peers rules; when the connection ends, the link ends with it.
#[test]
fn a_platform_connection_becomes_a_ble_link_and_ends_with_the_connection() {
    use im_radio::{channel, Info, BLE};
    let info = Info {
        class: BLE,
        mtu: 20,
        budget: u32::MAX,
        cost: 300,
    };
    let (pa, ea) = channel::open(info);
    let (pb, eb) = channel::open(info);
    let (stop, done) = (
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    );
    let pump = {
        let (ea, eb, stop) = (ea.clone(), eb.clone(), stop.clone());
        thread::spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let mut moved = false;
                while let Some(f) = ea.pull() {
                    eb.push(&f);
                    moved = true;
                }
                while let Some(f) = eb.pull() {
                    ea.push(&f);
                    moved = true;
                }
                if ea.is_closed() || eb.is_closed() {
                    ea.close();
                    eb.close();
                }
                if !moved {
                    thread::sleep(Duration::from_millis(1));
                }
            }
        })
    };
    let handles: Vec<_> = [(pa, ea), (pb, eb)]
        .into_iter()
        .enumerate()
        .map(|(i, (port, ends))| {
            let done = done.clone();
            thread::spawn(move || {
                let d = dir(["conn-a", "conn-b"][i]);
                let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
                let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
                net.set_radio_finder(Box::new(|| None));
                assert!(net.attach_connection(LinkKind::Ble, Box::new(port)));
                let end = Instant::now() + Duration::from_secs(40);
                let mut linked = false;
                let mut gone = false;
                while Instant::now() < end && !gone {
                    app.tick(Duration::from_millis(5));
                    net.step(&mut app);
                    let node = app.easy().node();
                    if !linked {
                        linked = node.peers().count() == 1
                            && node
                                .peers()
                                .all(|p| node.link_kind(p) == Some(LinkKind::Ble));
                        if linked && i == 0 {
                            ends.close();
                        }
                    } else {
                        gone = node.peers().count() == 0;
                    }
                }
                done.store(true, std::sync::atomic::Ordering::Relaxed);
                let _ = fs::remove_dir_all(d);
                (linked, gone)
            })
        })
        .collect();
    for handle in handles {
        assert_eq!(handle.join().unwrap(), (true, true));
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    pump.join().unwrap();
}

/// A and C are contacts and meet only through B: they open a session over the mesh by
/// themselves, so each shows the other as online.
#[test]
fn contacts_behind_a_relay_get_a_session_over_the_mesh() {
    let dirs: Vec<PathBuf> = ["route-a", "route-b", "route-c"]
        .iter()
        .map(|n| dir(n))
        .collect();
    let mut apps: Vec<App> = dirs
        .iter()
        .map(|d| App::open(Store::open(d).unwrap(), Lang::En).unwrap())
        .collect();
    let peers: Vec<PeerId> = apps.iter().map(|a| a.easy().node().peer_id()).collect();
    let text = |p: &PeerId| crate::model::address_text(&im_core::address::Address::from_peer_id(p));
    assert!(apps[0].add_contact(&text(&peers[2]), "c").ok);
    assert!(apps[2].add_contact(&text(&peers[0]), "a").ok);
    let stop = Arc::new(AtomicBool::new(false));
    let up = Arc::new(AtomicBool::new(false));
    let mut nets: Vec<Net> = apps
        .iter_mut()
        .zip(&dirs)
        .map(|(app, d)| Net::start(d, app, LOCAL, None).unwrap())
        .collect();
    let port_b = nets[1].ports().0;
    assert!(
        nets[0]
            .connect(&mut apps[0], &format!("127.0.0.1:{port_b}"))
            .ok
    );
    assert!(
        nets[2]
            .connect(&mut apps[2], &format!("127.0.0.1:{port_b}"))
            .ok
    );
    let handles: Vec<_> = apps
        .into_iter()
        .zip(nets)
        .enumerate()
        .map(|(i, (mut app, mut net))| {
            let (stop, up, peers) = (stop.clone(), up.clone(), peers.clone());
            thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    app.tick(Duration::from_millis(2));
                    net.step(&mut app);
                    if i == 0 {
                        let node = app.easy().node();
                        let online = app.easy().contacts().iter().any(|c| c.online);
                        if online && node.peers().any(|p| p == peers[2]) {
                            up.store(true, Ordering::Relaxed);
                        }
                    }
                }
            })
        })
        .collect();
    let end = Instant::now() + Duration::from_secs(150);
    while Instant::now() < end && !up.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(50));
    }
    stop.store(true, Ordering::Relaxed);
    for h in handles {
        h.join().unwrap();
    }
    for d in dirs {
        let _ = fs::remove_dir_all(d);
    }
    assert!(up.load(Ordering::Relaxed), "no session over the mesh");
}

/// A is linked to B and B to C: A is offered C on the contact page of B and in the nearby list,
/// but C is not a neighbour of A and nobody behind C is offered.
#[test]
fn the_people_behind_a_contact_are_offered() {
    let dirs: Vec<PathBuf> = ["pop-a", "pop-b", "pop-c"].iter().map(|n| dir(n)).collect();
    let mut apps: Vec<App> = dirs
        .iter()
        .map(|d| App::open(Store::open(d).unwrap(), Lang::En).unwrap())
        .collect();
    let peers: Vec<PeerId> = apps.iter().map(|a| a.easy().node().peer_id()).collect();
    let text = |p: &PeerId| crate::model::address_text(&im_core::address::Address::from_peer_id(p));
    let (b_text, c_text) = (text(&peers[1]), text(&peers[2]));
    assert!(apps[0].add_contact(&b_text, "b").ok);
    let stop = Arc::new(AtomicBool::new(false));
    let found = Arc::new(AtomicBool::new(false));
    let mut nets: Vec<Net> = apps
        .iter_mut()
        .zip(&dirs)
        .map(|(app, d)| Net::start(d, app, LOCAL, None).unwrap())
        .collect();
    let port_b = nets[1].ports().0;
    assert!(
        nets[0]
            .connect(&mut apps[0], &format!("127.0.0.1:{port_b}"))
            .ok
    );
    assert!(
        nets[2]
            .connect(&mut apps[2], &format!("127.0.0.1:{port_b}"))
            .ok
    );
    let handles: Vec<_> = apps
        .into_iter()
        .zip(nets)
        .enumerate()
        .map(|(i, (mut app, mut net))| {
            let (stop, found, b_text, c_text) =
                (stop.clone(), found.clone(), b_text.clone(), c_text.clone());
            thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    app.tick(Duration::from_millis(2));
                    net.step(&mut app);
                    if i == 0 {
                        let behind: Vec<String> = app
                            .easy()
                            .population(&b_text)
                            .iter()
                            .map(|(a, _)| crate::model::address_text(a))
                            .collect();
                        let offered = app
                            .easy()
                            .nearby()
                            .iter()
                            .any(|(a, _)| crate::model::address_text(a) == c_text);
                        if behind == [c_text.clone()] && offered {
                            found.store(true, Ordering::Relaxed);
                        }
                    }
                }
            })
        })
        .collect();
    let end = Instant::now() + Duration::from_secs(60);
    while Instant::now() < end && !found.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(50));
    }
    stop.store(true, Ordering::Relaxed);
    for h in handles {
        h.join().unwrap();
    }
    for d in dirs {
        let _ = fs::remove_dir_all(d);
    }
    assert!(
        found.load(Ordering::Relaxed),
        "the population was not offered"
    );
}

#[test]
fn a_protected_contact_is_reached_only_under_its_secret() {
    let (dl, dc) = (dir("psk-listener"), dir("psk-client"));
    let mut server = App::open(Store::open(&dl).unwrap(), Lang::En).unwrap();
    let mut client = App::open(Store::open(&dc).unwrap(), Lang::En).unwrap();
    let (sp, cp) = (
        server.easy().node().peer_id(),
        client.easy().node().peer_id(),
    );
    let secret = [5u8; 32];
    server.easy_mut().node_mut().set_psk(cp, secret);
    client.easy_mut().node_mut().set_psk(sp, secret);
    let mut server_net = Net::start(&dl, &mut server, LOCAL, None).unwrap();
    let ports = server_net.ports();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let handle = thread::spawn(move || {
        while !flag.load(Ordering::Relaxed) {
            server.tick(Duration::from_millis(5));
            server_net.step(&mut server);
        }
        let _ = fs::remove_dir_all(dl);
    });
    let mut net = Net::start(&dc, &mut client, LOCAL, None).unwrap();
    let target = format!("127.0.0.1:{}", ports.0);
    // An endpoint that names no key is answered plain first; the contact is then redialled under
    // its secret, and that session is the one that stays.
    assert_eq!(
        net.dial_endpoint(&mut client, &target, Duration::from_secs(5)),
        Ok(sp)
    );
    assert!(client.easy().node().peers().any(|p| p == sp));
    assert!(!client.easy().node().limited(sp));
    client.easy_mut().node_mut().close_peer(sp).unwrap();
    thread::sleep(Duration::from_millis(300));
    // A secret that does not match: the dial under it fails, and the next one is a neighbour link
    // (no protected service), never a protected session.
    client.easy_mut().node_mut().set_psk(sp, [6; 32]);
    assert_eq!(
        net.dial_endpoint(&mut client, &target, Duration::from_secs(5)),
        Err(())
    );
    assert!(!client.easy().node().peers().any(|p| p == sp));
    assert_eq!(
        net.dial_endpoint(&mut client, &target, Duration::from_secs(5)),
        Ok(sp)
    );
    assert!(client.easy().node().limited(sp));
    client.easy_mut().node_mut().close_peer(sp).unwrap();
    client.easy_mut().node_mut().set_psk(sp, secret);
    // The secret is as it was.
    assert_eq!(client.easy().node().psk_state()[0].1, secret);
    stop.store(true, Ordering::Relaxed);
    handle.join().unwrap();
    let _ = fs::remove_dir_all(dc);
}

#[test]
fn a_service_for_contacts_serves_only_contacts_and_follows_the_list() {
    use im_simple::command::Service;
    use std::io::{Read, Write};
    let (da, db) = (dir("svc-a"), dir("svc-b"));
    let target = echo();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let (tx, rx) = mpsc::channel();
    let (add_tx, add_rx) = mpsc::channel::<String>();
    let dir_a = da.clone();
    let server = thread::spawn(move || {
        let mut a = App::open(Store::open(&dir_a).unwrap(), Lang::En).unwrap();
        let mut na = Net::start(&dir_a, &mut a, LOCAL, None).unwrap();
        let service = Service {
            name: "Echo".into(),
            host: "127.0.0.1".into(),
            port: target.port(),
            mesh: "test/svc/1".into(),
            everyone: false,
            enabled: true,
        };
        assert!(na.service_save(&mut a, "", service.clone()).ok);
        assert_eq!(na.services().len(), 1);
        tx.send((na.ports().0, a.home().my_address)).unwrap();
        while !flag.load(Ordering::Relaxed) {
            if let Ok(address) = add_rx.try_recv() {
                assert!(a.add_contact(&address, "Berit").ok);
            }
            let events = a.tick(Duration::from_millis(2));
            na.step(&mut a);
            na.bridge(&mut a, &events);
        }
        // It survives a restart and can be switched off and removed.
        assert!(na.service_enable(&mut a, "test/svc/1", false).ok);
        assert!(!na.services()[0].enabled);
        let kept = crate::services::Services::load(&dir_a);
        assert_eq!(kept.list().len(), 1);
        assert!(!kept.list()[0].enabled);
        assert!(na.service_remove(&mut a, "test/svc/1").ok);
        assert!(na.services().is_empty());
        assert!(!na.service_remove(&mut a, "test/svc/1").ok);
    });
    let (tcp, address) = rx.recv().unwrap();
    let mut b = App::open(Store::open(&db).unwrap(), Lang::En).unwrap();
    let mut nb = Net::start(&db, &mut b, LOCAL, None).unwrap();
    assert!(b.add_contact(&address, "Anna").ok);
    let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    assert!(nb.dial(&mut b, "Anna", "test/svc/1", &port.to_string()).ok);
    assert!(nb.connect(&mut b, &format!("127.0.0.1:{tcp}")).ok);
    let ask = |nb: &mut Net, b: &mut App, seconds: u64| -> bool {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stream.set_nonblocking(true).unwrap();
        let _ = stream.write(b"hello");
        let mut got = Vec::new();
        let end = Instant::now() + Duration::from_secs(seconds);
        let mut buf = [0; 64];
        while got.len() < 5 && Instant::now() < end {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => got.extend_from_slice(&buf[..n]),
                Err(_) => {}
            }
            let events = b.tick(Duration::from_millis(2));
            nb.step(b);
            nb.bridge(b, &events);
        }
        got == b"hello"
    };
    assert!(!ask(&mut nb, &mut b, 3), "a stranger was served");
    add_tx.send(b.home().my_address).unwrap();
    let end = Instant::now() + Duration::from_secs(25);
    let mut served = false;
    while !served && Instant::now() < end {
        served = ask(&mut nb, &mut b, 2);
    }
    stop.store(true, Ordering::Relaxed);
    server.join().unwrap();
    assert!(served, "a contact was not served");
    let _ = fs::remove_dir_all(da);
    let _ = fs::remove_dir_all(db);
}

#[test]
fn a_program_reaches_a_service_of_another_node_through_the_socks_proxy() {
    use std::io::{Read, Write};
    let (da, db) = (dir("socks-a"), dir("socks-b"));
    let target = echo();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let (tx, rx) = mpsc::channel();
    let dir_a = da.clone();
    let server = thread::spawn(move || {
        let mut a = App::open(Store::open(&dir_a).unwrap(), Lang::En).unwrap();
        let mut na = Net::start(&dir_a, &mut a, LOCAL, None).unwrap();
        assert!(na.expose(&mut a, "test/echo/1", &target.to_string()).ok);
        tx.send((na.ports().0, a.home().my_address)).unwrap();
        while !flag.load(Ordering::Relaxed) {
            let events = a.tick(Duration::from_millis(2));
            na.step(&mut a);
            na.bridge(&mut a, &events);
        }
    });
    let (tcp, address) = rx.recv().unwrap();
    let mut b = App::open(Store::open(&db).unwrap(), Lang::En).unwrap();
    let mut nb = Net::start(&db, &mut b, LOCAL, None).unwrap();
    let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    assert!(nb.set_socks(&mut b, port).ok);
    assert_eq!(nb.socks_port(), port);
    assert!(nb.connect(&mut b, &format!("127.0.0.1:{tcp}")).ok);
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream.set_nonblocking(true).unwrap();
    let host = format!("test--echo--1.{address}");
    let mut hello = vec![5, 1, 0];
    hello.extend_from_slice(&[5, 1, 0, 3, host.len() as u8]);
    hello.extend_from_slice(host.as_bytes());
    hello.extend_from_slice(&[0, 80]);
    let data: Vec<u8> = (0..30_000u32).map(|i| (i % 251) as u8).collect();
    let mut out = hello;
    let mut sent = 0;
    let mut got = Vec::new();
    let end = Instant::now() + Duration::from_secs(20);
    let mut buf = [0; 8192];
    while got.len() < 12 + data.len() && Instant::now() < end {
        // The program waits for the reply of the proxy before it sends its own bytes.
        if sent < out.len() {
            if let Ok(n) = stream.write(&out[sent..]) {
                sent += n;
            }
        } else if got.len() >= 12 && out.len() < 13 + data.len() {
            out.extend_from_slice(&data);
        }
        if let Ok(n) = stream.read(&mut buf) {
            got.extend_from_slice(&buf[..n]);
        }
        let events = b.tick(Duration::from_millis(2));
        nb.step(&mut b);
        nb.bridge(&mut b, &events);
    }
    stop.store(true, Ordering::Relaxed);
    server.join().unwrap();
    assert_eq!(&got[..2], &[5, 0], "method answer");
    assert_eq!(&got[2..4], &[5, 0], "request answer");
    assert!(
        got[12..] == data[..],
        "got {} of {}",
        got.len() - 12,
        data.len()
    );
    assert!(nb.set_socks(&mut b, 0).ok);
    assert_eq!(nb.socks_port(), 0);
    let _ = fs::remove_dir_all(da);
    let _ = fs::remove_dir_all(db);
}

#[test]
fn the_proxy_answers_network_unreachable_while_no_gateway_is_known() {
    use std::io::{Read, Write};
    let d = dir("socks-nogateway");
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
    let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    assert!(net.set_socks(&mut app, port).ok);
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream.set_nonblocking(true).unwrap();
    let host = "example.com";
    let mut out = vec![5, 1, 0, 5, 1, 0, 3, host.len() as u8];
    out.extend_from_slice(host.as_bytes());
    out.extend_from_slice(&[0, 80]);
    stream.write_all(&out).unwrap();
    let mut got = Vec::new();
    let end = Instant::now() + Duration::from_secs(10);
    let mut buf = [0; 64];
    while got.len() < 12 && Instant::now() < end {
        if let Ok(n) = stream.read(&mut buf) {
            got.extend_from_slice(&buf[..n]);
        }
        let events = app.tick(Duration::from_millis(2));
        net.step(&mut app);
        net.bridge(&mut app, &events);
    }
    assert_eq!(&got[..2], &[5, 0], "method answer");
    // 3 is "network unreachable" in SOCKS5.
    assert_eq!(got.get(3).copied(), Some(3), "{got:?}");
    let _ = fs::remove_dir_all(d);
}

#[test]
fn a_contact_reaches_the_gateway_of_a_pc_through_the_proxy_and_the_policy_answers() {
    use std::io::{Read, Write};
    let (da, db) = (dir("gate-a"), dir("gate-b"));
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let (tx, rx) = mpsc::channel();
    let (add_tx, add_rx) = mpsc::channel::<String>();
    let dir_a = da.clone();
    let server = thread::spawn(move || {
        let mut a = App::open(Store::open(&dir_a).unwrap(), Lang::En).unwrap();
        let mut na = Net::start(&dir_a, &mut a, LOCAL, None).unwrap();
        assert!(!na.gateway_offer(), "off unless turned on");
        assert!(na.set_gateway_offer(&mut a, true).ok);
        assert!(na.gateway_offer());
        tx.send((na.ports().0, a.home().my_address)).unwrap();
        while !flag.load(Ordering::Relaxed) {
            if let Ok(text) = add_rx.try_recv() {
                a.easy_mut().add_contact(&text, "B").unwrap();
            }
            let events = a.tick(Duration::from_millis(2));
            na.step(&mut a);
            na.bridge(&mut a, &events);
        }
    });
    let (tcp, address) = rx.recv().unwrap();
    let mut b = App::open(Store::open(&db).unwrap(), Lang::En).unwrap();
    let mut nb = Net::start(&db, &mut b, LOCAL, None).unwrap();
    b.easy_mut().add_contact(&address, "A").unwrap();
    b.easy_mut()
        .set_contact_caps(&address, false, true)
        .unwrap();
    add_tx.send(b.home().my_address).unwrap();
    let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    assert!(nb.set_socks(&mut b, port).ok);
    assert!(nb.connect(&mut b, &format!("127.0.0.1:{tcp}")).ok);
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream.set_nonblocking(true).unwrap();
    // A private address on port 80: the gateway must refuse it, which proves the whole way.
    let out = [5, 1, 0, 5, 1, 0, 1, 127, 0, 0, 1, 0, 80];
    stream.write_all(&out).unwrap();
    let mut got = Vec::new();
    let mut buf = [0; 64];
    let end = Instant::now() + Duration::from_secs(25);
    while Instant::now() < end {
        if let Ok(n) = stream.read(&mut buf) {
            got.extend_from_slice(&buf[..n]);
        }
        // Network unreachable (3) means no gateway yet: keep asking.
        if got.len() >= 12 && got[3] != 3 {
            break;
        }
        if got.len() >= 12 {
            got.clear();
            stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            stream.set_nonblocking(true).unwrap();
            stream.write_all(&out).unwrap();
        }
        let events = b.tick(Duration::from_millis(2));
        nb.step(&mut b);
        nb.bridge(&mut b, &events);
    }
    stop.store(true, Ordering::Relaxed);
    server.join().unwrap();
    assert_eq!(
        got.get(3).copied(),
        Some(2),
        "not allowed expected: {got:?}"
    );
    let _ = fs::remove_dir_all(da);
    let _ = fs::remove_dir_all(db);
}

#[test]
fn the_dynamic_dns_address_is_kept_and_only_https_is_taken() {
    let dir = std::env::temp_dir().join(format!("im-dyndns-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut app = App::open(Store::open(&dir).unwrap(), Lang::En).unwrap();
    let mut net = Net::start(&dir, &mut app, LOCAL, None).unwrap();
    assert_eq!(net.dyndns(), "");
    let url = "https://www.duckdns.org/update?domains=x&token=t";
    assert!(net.set_dyndns(&mut app, url).ok);
    assert_eq!(net.dyndns(), url);
    assert!(!net.set_dyndns(&mut app, "http://www.duckdns.org/update").ok);
    assert!(!net.set_dyndns(&mut app, "https://").ok);
    assert_eq!(net.dyndns(), url);
    assert!(net.set_dyndns(&mut app, "").ok);
    assert_eq!(net.dyndns(), "");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_public_address_listed_over_radio_reaches_the_book_of_a_far_node() {
    use im_radio::{
        frame::Region,
        soft::{Medium, Soft},
        Dongle, Info, ESP_NOW,
    };
    let air = Medium::default();
    let info = Info {
        class: ESP_NOW,
        mtu: 250,
        budget: u32::MAX,
        cost: 300,
    };
    let mut ports = Vec::new();
    for _ in 0..2 {
        let mut d = Dongle::open(Soft::new(&air, info)).unwrap();
        d.set_region(Region::Open).unwrap();
        ports.push(d);
    }
    let done = Arc::new(AtomicBool::new(false));
    let handles: Vec<_> = ports
        .into_iter()
        .enumerate()
        .map(|(i, dongle)| {
            let done = done.clone();
            thread::spawn(move || {
                let d = dir(["lrip-a", "lrip-b"][i]);
                let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
                let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
                let mut dongle = Some(dongle);
                net.set_radio_finder(Box::new(move || {
                    dongle.take().map(|d| Box::new(d) as radio::Port)
                }));
                net.set_lrip_every(Duration::from_millis(300));
                if i == 0 {
                    assert!(!net.set_public_endpoint("192.168.1.2:47474"));
                    assert!(!net.set_public_endpoint("not an address"));
                    assert!(net.set_public_endpoint("93.184.216.34:47474"));
                    assert!(net.public_endpoint().is_some());
                }
                let end = Instant::now() + Duration::from_secs(30);
                while Instant::now() < end && !done.load(Ordering::Relaxed) {
                    app.tick(Duration::from_millis(5));
                    net.step(&mut app);
                    // The node that lists the address sees nothing to learn from itself.
                    if i == 1 && net.book_len() > 0 {
                        done.store(true, Ordering::Relaxed);
                        break;
                    }
                }
                let len = net.book_len();
                let _ = fs::remove_dir_all(d);
                len
            })
        })
        .collect();
    let lens: Vec<usize> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(lens[1], 1, "the far node did not learn the address");
}

#[test]
fn the_public_address_takes_an_ip_or_a_name_and_nothing_else() {
    let d = dir("public-text");
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
    for ok in [
        "93.184.216.34",
        "93.184.216.34:5000",
        "udp:93.184.216.34:5000",
        "home.duckdns.org",
        "home.duckdns.org:5000",
    ] {
        assert!(net.set_public_endpoint(ok), "{ok}");
        assert_eq!(net.public_text(), ok);
    }
    for bad in [
        "192.168.0.1:5000",
        "127.0.0.1",
        "[2001:db8::1]:5000",
        "localhost",
        "a b.org",
        "name.indie",
        "x@y.org",
        "home.duckdns.org:0",
        "udp:home.duckdns.org",
    ] {
        assert!(!net.set_public_endpoint(bad), "{bad}");
    }
    // Several addresses: a fixed one and a name, at most three, every part must be valid.
    assert!(net.set_public_endpoint("93.184.216.34:5000, home.duckdns.org"));
    assert_eq!(net.public_text(), "93.184.216.34:5000 home.duckdns.org");
    assert_eq!(
        net.public_endpoints(),
        ["93.184.216.34:5000"
            .parse::<SocketAddr>()
            .map(|addr| Endpoint { addr, udp: false })
            .unwrap()]
    );
    assert!(!net.set_public_endpoint("93.184.216.34 nonsense"));
    assert!(!net.set_public_endpoint("93.184.216.34 93.184.216.35 93.184.216.36 93.184.216.37"));
    // A failed change leaves the old one gone only when asked: the last good text stays.
    assert!(net.set_public_endpoint(""));
    assert_eq!(net.public_text(), "");
    assert!(net.public_endpoint().is_none());
    let _ = fs::remove_dir_all(d);
}

#[test]
fn the_own_address_is_taken_from_what_several_neighbours_report() {
    let d = dir("auto-address");
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
    assert!(net.set_public_endpoint("auto"));
    let id = |n: u8| {
        im_core::identity::IdentityKey::from_seed(&[n; 32])
            .unwrap()
            .peer_id()
            .unwrap()
    };
    let (a, b): (IpAddr, IpAddr) = ("93.184.216.34".parse().unwrap(), "8.8.4.4".parse().unwrap());
    let now = Instant::now();
    assert_eq!(net.auto_address(), None);
    net.seen.push((id(1), a, now));
    assert_eq!(net.auto_address(), None, "one report is not enough");
    net.seen.push((id(2), b, now));
    assert_eq!(net.auto_address(), None, "two different answers");
    net.seen.push((id(3), a, now - Duration::from_secs(3_600)));
    assert_eq!(net.auto_address(), None, "an old report does not count");
    net.seen.push((id(4), a, now));
    assert_eq!(net.auto_address(), Some(a));
    let endpoint = net.public_endpoint().unwrap();
    assert_eq!(endpoint.addr, SocketAddr::new(a, net.ports().0));
    assert_eq!(net.public_text(), "auto");
    let _ = fs::remove_dir_all(d);
}

#[test]
fn the_port_state_follows_what_neighbours_found() {
    let d = dir("port-state");
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
    let id = |n: u8| {
        im_core::identity::IdentityKey::from_seed(&[n; 32])
            .unwrap()
            .peer_id()
            .unwrap()
    };
    let now = Instant::now();
    assert_eq!(net.port_state(), PortState::Unknown);
    net.reports.push((id(1), false, now));
    assert_eq!(
        net.port_state(),
        PortState::Unknown,
        "one refusal is not enough"
    );
    net.reports.push((id(2), false, now));
    assert_eq!(net.port_state(), PortState::Closed);
    net.reports.push((id(3), true, now));
    assert_eq!(
        net.port_state(),
        PortState::Open,
        "one that got through is enough"
    );
    net.reports.clear();
    net.reports
        .push((id(1), false, now - Duration::from_secs(7_200)));
    net.reports
        .push((id(2), false, now - Duration::from_secs(7_200)));
    assert_eq!(
        net.port_state(),
        PortState::Unknown,
        "old reports do not count"
    );
    let _ = fs::remove_dir_all(d);
}

#[test]
fn a_probe_tells_an_open_port_from_a_closed_one() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let open = listener.local_addr().unwrap();
    assert!(probe_open(open));
    drop(listener);
    assert!(!probe_open(open));
}

/// A device that holds a signed image announces it; a neighbour with auto update on fetches it
/// and keeps the verified file, one with it off only reports it until the owner confirms.
#[test]
fn a_signed_update_travels_between_programs_and_waits_for_the_owner_unless_auto() {
    use im_update::{Manifest, LINUX_X86_64};
    let image: Vec<u8> = (0..30_000u32).map(|i| (i * 7 + 3) as u8).collect();
    let (m, _) = Manifest::for_image(&image, 20_000, LINUX_X86_64, 0).unwrap();
    let bytes = im_update::authorize(&m, &OWNER);

    let stop = Arc::new(AtomicBool::new(false));
    let approve = Arc::new(AtomicBool::new(false));
    // What each program has learned of the versions of its neighbours.
    let seen = Arc::new(Mutex::new(Vec::<(&'static str, u32, bool)>::new()));
    // One thread per program; each reports its state and the file it kept.
    let run = |name: &'static str, tcp: Option<u16>, hold: bool, auto: bool, wait: bool| {
        let (stop, approve, seen) = (stop.clone(), approve.clone(), seen.clone());
        let (image, m, bytes) = (image.clone(), m, bytes.clone());
        let report = Arc::new(Mutex::new((String::new(), Vec::<u8>::new())));
        let out = report.clone();
        let (tx, rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            let d = dir(name);
            let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
            let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
            net.updates = updates(&d, 100, LINUX_X86_64);
            net.updates.set_exe(None);
            if hold {
                net.updates.hold(m, bytes, image);
            }
            net.updates.set_auto(auto);
            if let Some(tcp) = tcp {
                assert!(net.connect(&mut app, &format!("127.0.0.1:{tcp}")).ok);
            }
            tx.send(net.ports().0).unwrap();
            while !stop.load(Ordering::Relaxed) {
                let events = app.tick(Duration::from_millis(2));
                net.step(&mut app);
                net.bridge(&mut app, &events);
                if wait && approve.load(Ordering::Relaxed) {
                    net.updates.approve();
                }
                let kept = net.updates.file().and_then(|f| fs::read(f).ok());
                *out.lock().unwrap() = (
                    format!("{:?}", net.updates.state()),
                    kept.unwrap_or_default(),
                );
                for n in app.easy().network().0 {
                    if let Some((v, behind)) = net.updates.version_of(n.peer) {
                        let mut seen = seen.lock().unwrap();
                        seen.retain(|(who, _, _)| *who != name);
                        seen.push((name, v, behind));
                    }
                }
            }
            let _ = fs::remove_dir_all(d);
        });
        (handle, report, rx.recv().unwrap())
    };
    let (ha, _, tcp) = run("upd-a", None, true, false, false);
    let (hb, rb, _) = run("upd-b", Some(tcp), false, true, false);
    let (hc, rc, _) = run("upd-c", Some(tcp), false, false, true);
    let until = |report: &Arc<Mutex<(String, Vec<u8>)>>, text: &str| {
        let end = Instant::now() + Duration::from_secs(90);
        while Instant::now() < end && !report.lock().unwrap().0.starts_with(text) {
            thread::sleep(Duration::from_millis(20));
        }
        report.lock().unwrap().0.starts_with(text)
    };
    assert!(until(&rb, "Ready"), "{:?}", rb.lock().unwrap().0);
    assert!(until(&rc, "Available"), "{:?}", rc.lock().unwrap().0);
    assert_eq!(rb.lock().unwrap().1, image);
    assert!(rc.lock().unwrap().1.is_empty());
    // The owner confirms: the third one fetches too.
    approve.store(true, Ordering::Relaxed);
    assert!(until(&rc, "Ready"), "{:?}", rc.lock().unwrap().0);
    assert_eq!(rc.lock().unwrap().1, image);
    // Every program told its version (100) to its neighbours; the holder of a newer image sees
    // that the others are behind it.
    let seen = seen.lock().unwrap().clone();
    for who in ["upd-a", "upd-b", "upd-c"] {
        assert!(
            seen.iter().any(|(w, v, _)| *w == who && *v == 100),
            "{seen:?}"
        );
    }
    assert!(
        seen.iter().any(|(w, _, behind)| *w == "upd-a" && *behind),
        "{seen:?}"
    );
    stop.store(true, Ordering::Relaxed);
    for h in [ha, hb, hc] {
        h.join().unwrap();
    }
}

#[test]
fn a_program_without_an_owner_secret_takes_no_update_and_the_choice_is_kept() {
    use crate::update::{version_number, version_text, State};
    let d = dir("upd-off");
    fs::create_dir_all(&d).unwrap();
    let mut u = Updates::with(&d, 100, im_update::LINUX_X86_64);
    assert_eq!(u.state(), State::Off);
    assert!(!u.auto());
    u.set_auto(true);
    assert!(Updates::with(&d, 100, im_update::LINUX_X86_64).auto());
    u.set_auto(false);
    assert!(!Updates::with(&d, 100, im_update::LINUX_X86_64).auto());
    assert_eq!(version_number("0.1.0"), 100);
    assert_eq!(version_text(version_number("1.12.3")), "1.12.3");
    let _ = fs::remove_dir_all(d);
}

/// An installed update is a trial: it replaces the program, a start that finds the trial
/// unconfirmed puts the old program back and bans that version.
#[test]
fn an_installed_update_is_a_trial_and_gives_way_to_the_old_program_when_it_does_not_confirm() {
    use crate::update::State;
    use im_update::{Manifest, LINUX_X86_64};
    let d = dir("upd-install");
    fs::create_dir_all(&d).unwrap();
    let exe = d.join("indiemesh");
    fs::write(&exe, b"old program").unwrap();
    let image = b"new program".to_vec();
    let (m, _) = Manifest::for_image(&image, 20_000, LINUX_X86_64, 0).unwrap();
    let mut u = updates(&d, 100, LINUX_X86_64);
    u.set_exe(Some(exe.clone()));
    assert!(!u.install(), "nothing to install yet");
    u.hold(m, im_update::authorize(&m, &[5; 32]), image.clone());
    fs::write(d.join(format!("update-{LINUX_X86_64}-2.0.0.bin")), &image).unwrap();
    assert!(u.install());
    assert!(matches!(u.state(), State::Installed(_)));
    assert!(u.take_restart() && !u.take_restart());
    assert_eq!(fs::read(&exe).unwrap(), image);
    assert_eq!(fs::read(d.join("indiemesh.old")).unwrap(), b"old program");
    // First start of the new program: it becomes pending and stays.
    let mut first = updates(&d, 20_000, LINUX_X86_64);
    first.set_exe(Some(exe.clone()));
    assert!(!first.trial_at_start());
    assert_eq!(fs::read(&exe).unwrap(), image);
    // The next start finds it unconfirmed: the old program is back and the version is banned.
    let mut second = updates(&d, 20_000, LINUX_X86_64);
    second.set_exe(Some(exe.clone()));
    assert!(second.trial_at_start());
    assert_eq!(fs::read(&exe).unwrap(), b"old program");
    assert_eq!(
        fs::read_to_string(d.join("update-floor")).unwrap().trim(),
        "20001"
    );
    assert!(!d.join("update-trial").exists());
    let _ = fs::remove_dir_all(d);
}

/// Windows, macOS and Android only get the reminder; boards and Linux take the image.
#[test]
fn a_system_that_nobody_leaves_alone_gets_the_reminder_and_no_image() {
    use crate::update::{autonomous, State};
    use im_update::{Manifest, ANDROID, ESP32C3, LINUX_AARCH64, MACOS_AARCH64, WINDOWS_X86_64};
    for target in [ESP32C3, LINUX_AARCH64] {
        assert!(autonomous(target));
    }
    for target in [WINDOWS_X86_64, MACOS_AARCH64, ANDROID, 0] {
        assert!(!autonomous(target));
    }
    let d = dir("upd-notice");
    fs::create_dir_all(&d).unwrap();
    let (m, _) = Manifest::for_image(&[7; 100], 20_000, WINDOWS_X86_64, 0).unwrap();
    let mut u = updates(&d, 100, WINDOWS_X86_64);
    u.set_auto(true);
    u.offer(m);
    assert_eq!(u.state(), State::Notice(m));
    assert!(!u.full());
    u.approve();
    assert_eq!(
        u.state(),
        State::Notice(m),
        "nothing goes on after the reminder"
    );
    let mut l = updates(&d, 100, LINUX_AARCH64);
    l.offer(m);
    assert_eq!(l.state(), State::Available(m));
    let _ = fs::remove_dir_all(d);
}

/// A program that was restarted serves the image it kept, as long as it still verifies.
#[test]
fn a_restarted_program_holds_its_image_again() {
    use crate::update::State;
    use im_update::{Manifest, LINUX_X86_64};
    let image = vec![9u8; 5_000];
    let (m, _) = Manifest::for_image(&image, 20_000, LINUX_X86_64, 0).unwrap();
    let d = dir("upd-reload");
    fs::create_dir_all(&d).unwrap();
    let mut first = updates(&d, 100, LINUX_X86_64);
    first.hold(m, im_update::authorize(&m, &OWNER), image.clone());
    drop(first);
    let again = updates(&d, 100, LINUX_X86_64);
    assert_eq!(again.state(), State::Ready(m));
    assert!(again.serving());
    let running = updates(&d, 20_000, LINUX_X86_64);
    assert_eq!(
        running.state(),
        State::Idle,
        "the running version is not newer"
    );
    assert!(running.serving());
    fs::write(d.join("update.secret"), "09".repeat(32)).unwrap();
    let other = updates(&d, 100, LINUX_X86_64);
    assert!(
        !other.serving(),
        "a manifest another owner made is not served"
    );
    let _ = fs::remove_dir_all(d);
}

/// A PC that got a release by hand carries the image of a board kind and keeps it.
#[test]
fn a_program_carries_the_image_of_another_kind_of_device() {
    use im_update::fetch::{Client, Reply};
    use im_update::{Manifest, Policy, ESP32C3, WINDOWS_X86_64};
    let image: Vec<u8> = (0..3_000u32).map(|i| (i * 5) as u8).collect();
    let (m, _) = Manifest::for_image(&image, 20_000, ESP32C3, 0).unwrap();
    let d = dir("upd-carry");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("relay.manifest"), im_update::authorize(&m, &OWNER)).unwrap();
    fs::write(d.join("relay.bin"), &image).unwrap();
    let mut pc = updates(&d, 100, WINDOWS_X86_64);
    assert!(pc.carry(&d.join("relay.manifest"), &d.join("relay.bin")));
    fs::write(d.join("bad.bin"), b"other").unwrap();
    assert!(!pc.carry(&d.join("relay.manifest"), &d.join("bad.bin")));
    assert_eq!(pc.carried(), vec![m]);
    // A board of that kind asks the PC and gets a verified image; a board of another kind does not.
    let policy = Policy {
        auto_update: true,
        version: 100,
        min_version: 0,
        target: ESP32C3,
        board: 0,
        slot_size: im_update::MAX_IMAGE,
        secret: Some(&OWNER),
    };
    let package = im_update::fetch::package_id(&im_update::authorize(&m, &OWNER));
    let mut board = Client::new(policy, package);
    let mut got = Vec::new();
    for _ in 0..200 {
        let Some(get) = board.request() else { break };
        let reply = pc.serve(&get);
        assert!(!matches!(reply, Reply::Missing(_)));
        match board.on_reply(&get, &reply).unwrap() {
            im_update::fetch::Progress::Complete(_) => {
                got.extend(board.take_chunk().unwrap());
                break;
            }
            _ => {
                if let Some(c) = board.take_chunk() {
                    got.extend(c);
                }
            }
        }
    }
    assert_eq!(got, image);
    let other = Client::new(
        Policy {
            target: 3,
            ..policy
        },
        [3; 32],
    );
    assert!(matches!(
        pc.serve(&other.request().unwrap()),
        Reply::Missing(_)
    ));
    // After a restart it is carried again.
    drop(pc);
    let again = updates(&d, 100, WINDOWS_X86_64);
    assert_eq!(again.carried(), vec![m]);
    let _ = fs::remove_dir_all(d);
}

/// The secret authorizes a firmware file, the program
/// carries it for boards and serves it, and it is the same after a restart.
#[test]
fn an_owner_authorizes_a_board_image_with_the_secret_alone() {
    use im_update::fetch::{Client, Reply};
    use im_update::{Policy, ESP32C6, WINDOWS_X86_64};
    let d = dir("upd-owner");
    fs::create_dir_all(&d).unwrap();
    let image: Vec<u8> = (0..5_000u32).map(|i| (i * 13 + 2) as u8).collect();
    fs::write(d.join("relay.bin"), &image).unwrap();
    let mut pc = Updates::with(&d, 100, WINDOWS_X86_64);
    assert!(pc.owner_fingerprint().is_none());
    assert!(
        !pc.authorize(&d.join("relay.bin"), ESP32C6, 0, 200),
        "no secret yet"
    );
    assert!(!pc.owner_import("zz"));
    assert!(pc.owner_generate());
    let fingerprint = pc.owner_fingerprint().unwrap();
    assert_eq!(fingerprint.len(), 16);
    let secret = pc.owner_reveal().unwrap();
    assert_eq!(secret.len(), 64);
    assert!(
        !pc.owner_generate(),
        "a stored secret is never replaced by a new one"
    );
    assert!(pc.owner_replace(), "unless the owner asks for it");
    assert_ne!(pc.owner_fingerprint().unwrap(), fingerprint);
    assert!(pc.owner_import(&secret), "the first one is back");
    assert_eq!(pc.owner_fingerprint().unwrap(), fingerprint);
    assert!(pc.authorize(&d.join("relay.bin"), ESP32C6, 0, 200));
    assert!(pc.serving());
    // A board that holds the same secret takes the image; one with another secret does not.
    let mut key = [0u8; 32];
    for (n, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&secret[2 * n..2 * n + 2], 16).unwrap();
    }
    let policy = |secret: &'static [u8; 32]| Policy {
        auto_update: true,
        version: 100,
        min_version: 0,
        target: ESP32C6,
        board: 0,
        slot_size: im_update::MAX_IMAGE,
        secret: Some(secret),
    };
    let (m, _) = im_update::Manifest::for_image(&image, 200, ESP32C6, 0).unwrap();
    let package = im_update::fetch::package_id(&im_update::authorize(&m, &key));
    let mut board = Client::new(policy(Box::leak(Box::new(key))), package);
    let mut got = Vec::new();
    for _ in 0..200 {
        let Some(get) = board.request() else { break };
        let reply = pc.serve(&get);
        assert!(!matches!(reply, Reply::Missing(_)));
        match board.on_reply(&get, &reply).unwrap() {
            im_update::fetch::Progress::Complete(_) => {
                got.extend(board.take_chunk().unwrap());
                break;
            }
            _ => {
                if let Some(c) = board.take_chunk() {
                    got.extend(c);
                }
            }
        }
    }
    assert_eq!(got, image);
    let mut stranger = Client::new(policy(Box::leak(Box::new([9u8; 32]))), package);
    let get = stranger.request().unwrap();
    assert!(stranger.on_reply(&get, &pc.serve(&get)).is_err());
    // The secret and the image are there after a restart; the file is private.
    drop(pc);
    let again = updates(&d, 100, WINDOWS_X86_64);
    assert_eq!(again.owner_fingerprint(), Some(fingerprint));
    assert!(again.serving());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(d.join("update.secret"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0);
    }
    let _ = fs::remove_dir_all(d);
}

/// A holder two hops away is reached over the mesh: the program in the middle only reports.
#[test]
fn an_update_is_fetched_from_a_holder_that_is_not_a_neighbour() {
    use im_update::{Manifest, LINUX_X86_64};
    let image: Vec<u8> = (0..12_000u32).map(|i| (i * 11 + 1) as u8).collect();
    let (m, _) = Manifest::for_image(&image, 20_000, LINUX_X86_64, 0).unwrap();
    let bytes = im_update::authorize(&m, &OWNER);
    let stop = Arc::new(AtomicBool::new(false));
    // role: 0 holds the image, 1 sits between (hears the announcement, takes nothing), 2 wants it.
    let run = |name: &'static str, tcp: Option<u16>, role: u8| {
        let stop = stop.clone();
        let (image, m, bytes) = (image.clone(), m, bytes.clone());
        let report = Arc::new(Mutex::new((String::new(), Vec::<u8>::new())));
        let out = report.clone();
        let (tx, rx) = mpsc::channel();
        let handle = thread::spawn(move || {
            let d = dir(name);
            let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
            let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
            net.updates = updates(&d, 100, LINUX_X86_64);
            net.updates.set_exe(None);
            if role == 0 {
                net.updates.hold(m, bytes, image);
            }
            net.updates.set_auto(role == 2);
            if let Some(tcp) = tcp {
                assert!(net.connect(&mut app, &format!("127.0.0.1:{tcp}")).ok);
            }
            tx.send(net.ports().0).unwrap();
            while !stop.load(Ordering::Relaxed) {
                let events = app.tick(Duration::from_millis(2));
                net.step(&mut app);
                net.bridge(&mut app, &events);
                let kept = net.updates.file().and_then(|f| fs::read(f).ok());
                *out.lock().unwrap() = (
                    format!("{:?}", net.updates.state()),
                    kept.unwrap_or_default(),
                );
            }
            let _ = fs::remove_dir_all(d);
        });
        (handle, report, rx.recv().unwrap())
    };
    let (ha, _, tcp_a) = run("far-a", None, 0);
    let (hb, _, tcp_b) = run("far-b", Some(tcp_a), 1);
    let (hc, rc, _) = run("far-c", Some(tcp_b), 2);
    let end = Instant::now() + Duration::from_secs(120);
    while Instant::now() < end && !rc.lock().unwrap().0.starts_with("Ready") {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(
        rc.lock().unwrap().0.starts_with("Ready"),
        "{:?}",
        rc.lock().unwrap().0
    );
    assert_eq!(rc.lock().unwrap().1, image);
    stop.store(true, Ordering::Relaxed);
    for h in [ha, hb, hc] {
        h.join().unwrap();
    }
}

#[test]
fn an_announced_endpoint_is_verified_only_for_the_identity_that_announced_it() {
    let (dl, dc) = (dir("owner-listener"), dir("owner-client"));
    let mut server = App::open(Store::open(&dl).unwrap(), Lang::En).unwrap();
    let mut client = App::open(Store::open(&dc).unwrap(), Lang::En).unwrap();
    let sp = server.easy().node().peer_id();
    let other = Node::new(
        im_core::identity::IdentityKey::from_seed(&[77; 32]).unwrap(),
        im_app::Config::default(),
    )
    .unwrap()
    .peer_id();
    let mut server_net = Net::start(&dl, &mut server, LOCAL, None).unwrap();
    let ports = server_net.ports();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let handle = thread::spawn(move || {
        while !flag.load(Ordering::Relaxed) {
            server.tick(Duration::from_millis(5));
            server_net.step(&mut server);
        }
        let _ = fs::remove_dir_all(dl);
    });
    let mut net = Net::start(&dc, &mut client, LOCAL, None).unwrap();
    let endpoint = Endpoint {
        addr: format!("127.0.0.1:{}", ports.0).parse().unwrap(),
        udp: false,
    };
    net.book.set_retry(Duration::ZERO);
    net.book_wait = Duration::ZERO;
    // Somebody else claims the endpoint of the server: it answers, but not as that identity.
    assert!(net.book.learn_owned(other, endpoint, true, Instant::now()));
    net.book_step(&mut client);
    assert!(client.easy().node().peers().next().is_none());
    assert!(net.book.verified().is_empty());
    // The server announces it itself: it is dialled for that identity and verified.
    assert!(net.book.learn_owned(sp, endpoint, true, Instant::now()));
    let end = Instant::now() + Duration::from_secs(10);
    while !client.easy().node().peers().any(|p| p == sp) && Instant::now() < end {
        net.book_wait = Duration::ZERO;
        net.book_step(&mut client);
        thread::sleep(Duration::from_millis(300));
    }
    assert!(client.easy().node().peers().any(|p| p == sp));
    assert_eq!(net.book.verified(), vec![endpoint]);
    // After a restart the endpoint is back with the identity it answered as.
    drop((net, client));
    let mut second = App::open(Store::open(&dc).unwrap(), Lang::En).unwrap();
    let restarted = Net::start(&dc, &mut second, LOCAL, None).unwrap();
    assert_eq!(restarted.book.kept(), vec![(endpoint, Some(sp))]);
    // A line with a damaged identity is skipped, not read as an endpoint without owner.
    let file = fs::read_to_string(dc.join(super::BOOK_FILE)).unwrap();
    fs::write(
        dc.join(super::BOOK_FILE),
        format!("{file}tcp 127.0.0.1:9 zz\n"),
    )
    .unwrap();
    drop((restarted, second));
    let mut third = App::open(Store::open(&dc).unwrap(), Lang::En).unwrap();
    let again = Net::start(&dc, &mut third, LOCAL, None).unwrap();
    assert_eq!(again.book.kept(), vec![(endpoint, Some(sp))]);
    stop.store(true, Ordering::Relaxed);
    handle.join().unwrap();
    let _ = fs::remove_dir_all(dc);
}

#[test]
fn old_probe_answers_are_forgotten_and_the_list_is_bounded() {
    let d = dir("probe-list");
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
    let peer = |n: u8| {
        im_core::identity::IdentityKey::from_seed(&[n; 32])
            .unwrap()
            .peer_id()
            .unwrap()
    };
    let old = Instant::now() - Duration::from_secs(3600);
    for n in 1..=10 {
        net.probe_done.push((peer(n), true, old));
    }
    for n in 11..=60 {
        net.probe_done.push((peer(n), true, Instant::now()));
    }
    net.lrip_step(&mut app);
    assert!(net
        .probe_done
        .iter()
        .all(|(_, _, at)| at.elapsed() < Duration::from_secs(600)));
    assert_eq!(net.probe_done.len(), 32);
    let _ = fs::remove_dir_all(d);
}

/// With a secret store the owner secret lives there and not in a file; a file from before moves in.
#[test]
fn the_owner_secret_moves_into_the_secret_store_and_stays_there() {
    use im_simple::vault::Vault;
    use std::io;
    #[derive(Clone, Default)]
    struct Memory(Arc<Mutex<Option<Vec<u8>>>>);
    impl Vault for Memory {
        fn load(&self) -> io::Result<Option<Vec<u8>>> {
            Ok(self.0.lock().unwrap().clone())
        }
        fn save(&self, secret: &[u8]) -> io::Result<()> {
            *self.0.lock().unwrap() = Some(secret.to_vec());
            Ok(())
        }
        fn clear(&self) -> io::Result<()> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }
    let d = dir("upd-vault");
    fs::create_dir_all(&d).unwrap();
    let mut early = Updates::with(&d, 100, im_update::WINDOWS_X86_64);
    assert!(early.owner_generate());
    let fingerprint = early.owner_fingerprint().unwrap();
    assert!(d.join("update.secret").exists());
    drop(early);
    // A store takes the file's secret and the file is removed.
    let store = Memory::default();
    let mut u = Updates::with(&d, 100, im_update::WINDOWS_X86_64);
    u.use_vault(Box::new(store.clone()));
    assert_eq!(u.owner_fingerprint(), Some(fingerprint.clone()));
    assert_eq!(store.0.lock().unwrap().as_ref().map(Vec::len), Some(32));
    assert!(!d.join("update.secret").exists());
    // A new secret goes to the store only.
    assert!(u.owner_import(&"ab".repeat(32)));
    assert!(!d.join("update.secret").exists());
    assert_eq!(store.0.lock().unwrap().clone(), Some(vec![0xab; 32]));
    // After a restart the store gives it back.
    let mut again = Updates::with(&d, 100, im_update::WINDOWS_X86_64);
    assert!(again.owner_fingerprint().is_none());
    again.use_vault(Box::new(store));
    assert!(again.owner_fingerprint().is_some());
    assert_ne!(again.owner_fingerprint(), Some(fingerprint));
    let _ = fs::remove_dir_all(d);
}

#[test]
fn a_stored_owner_secret_is_replaced_only_when_asked() {
    let d = dir("owner-replace");
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut net = Net::start(&d, &mut app, LOCAL, None).unwrap();
    let (first, second) = ("0a".repeat(32), "0b".repeat(32));
    assert!(Dialer::owner_import(&mut net, &first, false).ok);
    let kept = net.owner_reveal();
    let refused = Dialer::owner_import(&mut net, &second, false);
    assert!(!refused.ok && refused.key == "expert.owner.exists");
    assert_eq!(net.owner_reveal(), kept, "nothing changed");
    assert!(Dialer::owner_import(&mut net, &second, true).ok);
    assert_eq!(net.owner_reveal().as_deref(), Some(second.as_str()));
}
