use super::*;
use crate::{store::Store, text::Lang};
use std::{
    net::Ipv4Addr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    thread,
};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("im-desktop-net-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    d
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
    for bad in ["", "nonsense", "127.0.0.1:1", "a b:5", "udp:127.0.0.1:1x"] {
        let note = net.connect(&mut app, bad);
        assert!(!note.ok, "{bad}");
        assert_eq!(note.key, "simple.error.connect");
    }
    assert!(net.known().is_empty());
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
