//! A one-to-one chat over a direct IndieMesh link.
//!
//! ```text
//! chat listen 127.0.0.1:7000 [--identity FILE]
//! chat connect 127.0.0.1:7000 [--identity FILE] [--peer ADDRESS]
//! ```
//!
//! The identity file holds the recovery code of the node key (IM-Identity: backup); it is
//! created on first use. `--peer` pins the address of the expected peer
//! (`<address>.indie`, `indiemesh:<address>` or the bare address). Type lines
//! to send them; `/quit` leaves, `/addr` shows your own address.

use im_app::{ChannelId, Config, Error, Event, Mode, Node, Reason, ServiceId};
use im_core::{
    address::{self, Address},
    identity::{IdentityKey, PeerId},
};
use std::{
    collections::VecDeque,
    env, fs,
    io::{self, BufRead, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

const SERVICE: &str = "chat/1";
const WAIT: Duration = Duration::from_secs(10);
const TICK: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Role {
    Opener,
    Acceptor,
}

fn short(peer: PeerId) -> String {
    let text = Address::from_peer_id(&peer).encode();
    String::from_utf8_lossy(&text[..8]).into_owned()
}

/// Runs the chat with one connected peer until either side leaves.
fn chat_loop(
    node: &mut Node,
    peer: PeerId,
    role: Role,
    input: &Receiver<String>,
    out: &mut dyn Write,
) -> io::Result<()> {
    let service = ServiceId::from_name(SERVICE);
    node.listen(service).map_err(to_io)?;
    let mut channel: Option<ChannelId> = None;
    if role == Role::Opener {
        channel = Some(node.open(peer, service, Mode::Message).map_err(to_io)?);
    }
    let mut ready = false;
    let mut queued: VecDeque<String> = VecDeque::new();
    let mut leaving: Option<Instant> = None;
    let name = short(peer);
    loop {
        for event in node.poll(TICK) {
            match event {
                Event::Incoming {
                    channel: incoming,
                    service: s,
                    ..
                } if s == service && channel.is_none() => {
                    node.accept(incoming).map_err(to_io)?;
                    channel = Some(incoming);
                    ready = true;
                }
                Event::Incoming { channel: other, .. } => {
                    let _ = node.reject(other, Reason::Busy);
                }
                Event::Accepted(accepted) if Some(accepted) == channel => ready = true,
                Event::Rejected(_, reason) => {
                    writeln!(out, "* the peer refused the chat ({reason:?})")?;
                    return Ok(());
                }
                Event::Readable(readable) if Some(readable) == channel => {
                    let mut buffer = [0; im_app::MAX_BODY];
                    loop {
                        match node.receive(readable, &mut buffer) {
                            Ok(0) => break,
                            Ok(n) => {
                                writeln!(out, "[{name}] {}", String::from_utf8_lossy(&buffer[..n]))?
                            }
                            // Events are hints: an earlier one may already have drained
                            // the channel or ended it.
                            Err(Error::WouldBlock | Error::NoChannel | Error::WrongState) => break,
                            Err(error) => return Err(to_io(error)),
                        }
                    }
                }
                Event::RemoteFinished(_) | Event::Reset(_) | Event::PeerClosed(_) => {
                    writeln!(out, "* {name} left")?;
                    return Ok(());
                }
                _ => {}
            }
        }
        if let Some(deadline) = leaving {
            if Instant::now() >= deadline {
                return Ok(());
            }
            continue;
        }
        loop {
            match input.try_recv() {
                Ok(line) => queued.push_back(line),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    queued.push_back("/quit".into());
                    break;
                }
            }
        }
        let current = channel.filter(|_| ready);
        while let Some(current) = current {
            let Some(line) = queued.pop_front() else {
                break;
            };
            match line.trim() {
                "" => {}
                "/quit" => {
                    let _ = node.finish(current);
                    // Give the last frames a moment to leave before closing.
                    leaving = Some(Instant::now() + Duration::from_millis(300));
                    queued.clear();
                }
                text => match node.send(current, text.as_bytes()) {
                    Ok(_) => {}
                    Err(Error::WouldBlock) => {
                        writeln!(out, "* not sent, the peer is not reading fast enough")?;
                    }
                    Err(Error::TooLarge) => writeln!(out, "* line too long, not sent")?,
                    Err(error) => return Err(to_io(error)),
                },
            }
        }
    }
}

fn to_io(error: Error) -> io::Error {
    io::Error::other(format!("{error:?}"))
}

fn parse_peer(text: &str) -> Result<PeerId, String> {
    let text = text.strip_prefix("indiemesh:").unwrap_or(text);
    let address = if text.len() == address::TEXT_LEN {
        Address::decode(text.as_bytes())
    } else {
        address::parse_host(text.as_bytes()).map(|host| host.address)
    }
    .map_err(|error| format!("invalid address: {error:?}"))?;
    address
        .to_peer_id()
        .map_err(|error| format!("invalid address: {error:?}"))
}

/// Loads the identity file or creates it with a fresh random key.
fn load_identity(path: &Path) -> io::Result<IdentityKey> {
    if path.exists() {
        let text = fs::read(path)?;
        let seed = im_backup::code::decode(&text)
            .map_err(|error| io::Error::other(format!("unreadable identity file: {error:?}")))?;
        return IdentityKey::from_seed(&seed)
            .map_err(|_| io::Error::other("identity file holds an invalid key"));
    }
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|error| io::Error::other(error.to_string()))?;
    let code = im_backup::code::display(&seed);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(&code[..])?;
    eprintln!("New identity saved to {}.", path.display());
    eprintln!("Recovery code (keep it secret, it restores this identity):");
    eprintln!("  {}", String::from_utf8_lossy(&code[..]));
    IdentityKey::from_seed(&seed).map_err(|_| io::Error::other("generated an invalid key"))
}

fn usage() -> ! {
    eprintln!("usage: chat listen <addr:port> [--identity FILE]");
    eprintln!("       chat connect <addr:port> [--identity FILE] [--peer ADDRESS]");
    std::process::exit(2);
}

fn main() -> io::Result<()> {
    let mut args = env::args().skip(1);
    if matches!(args.next().as_deref(), Some("--version")) {
        println!("indie-chat {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut args = env::args().skip(1);
    let (Some(mode), Some(target)) = (args.next(), args.next()) else {
        usage()
    };
    let mut identity = "indie-chat.key".to_string();
    let mut pinned = None;
    while let Some(flag) = args.next() {
        match (flag.as_str(), args.next()) {
            ("--identity", Some(value)) => identity = value,
            ("--peer", Some(value)) => {
                pinned = Some(parse_peer(&value).unwrap_or_else(|error| {
                    eprintln!("{error}");
                    std::process::exit(2)
                }))
            }
            _ => usage(),
        }
    }
    let mut node =
        Node::new(load_identity(Path::new(&identity))?, Config::default()).map_err(to_io)?;
    println!(
        "your address: {}.indie",
        String::from_utf8_lossy(&Address::from_peer_id(&node.peer_id()).encode())
    );
    let (peer, role) = match mode.as_str() {
        "listen" => {
            let listener = TcpListener::bind(&target)?;
            println!("waiting for a peer on {} ...", listener.local_addr()?);
            let (stream, from) = listener.accept()?;
            let peer = node
                .accept_tcp(
                    stream,
                    |peer| {
                        println!("peer {from} presents {}", short(peer));
                        true
                    },
                    WAIT,
                )
                .map_err(to_io)?;
            (peer, Role::Acceptor)
        }
        "connect" => {
            let stream = TcpStream::connect(&target)?;
            let peer = node.connect_tcp(stream, pinned, WAIT).map_err(to_io)?;
            (peer, Role::Opener)
        }
        _ => usage(),
    };
    println!(
        "connected to {}. Type to chat, /quit to leave.",
        short(peer)
    );
    let (sender, input) = mpsc::channel();
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if line.trim() == "/addr" {
                continue;
            }
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    chat_loop(&mut node, peer, role, &input, &mut io::stdout())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<u8>>>);

    impl Write for Capture {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Capture {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
    }

    fn key(seed: u8) -> IdentityKey {
        IdentityKey::from_seed(&[seed; 32]).unwrap()
    }

    fn connected() -> (Node, Node) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let mut a = Node::new(key(1), Config::default()).unwrap();
        let mut b = Node::new(key(2), Config::default()).unwrap();
        thread::scope(|scope| {
            let accepted = scope.spawn(|| {
                let (stream, _) = listener.accept().unwrap();
                b.accept_tcp(stream, |_| true, WAIT).unwrap();
            });
            a.connect_tcp(TcpStream::connect(address).unwrap(), None, WAIT)
                .unwrap();
            accepted.join().unwrap();
        });
        (a, b)
    }

    fn typist(lines: &[&str], pause: Duration) -> Receiver<String> {
        let (sender, receiver) = mpsc::channel();
        let lines: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            for line in lines {
                sender.send(line).unwrap();
            }
            thread::sleep(pause);
            let _ = sender.send("/quit".into());
        });
        receiver
    }

    #[test]
    fn two_people_exchange_lines_and_leave() {
        let (mut a, mut b) = connected();
        let (a_id, b_id) = (a.peer_id(), b.peer_id());
        let (out_a, out_b) = (Capture::default(), Capture::default());
        let (mut sink_a, mut sink_b) = (out_a.clone(), out_b.clone());
        let input_a = typist(&["hello from a", "second line"], Duration::from_millis(600));
        let input_b = typist(&["hi from b"], Duration::from_millis(900));
        let (node_a, node_b) = (&mut a, &mut b);
        thread::scope(|scope| {
            let left =
                scope.spawn(move || chat_loop(node_a, b_id, Role::Opener, &input_a, &mut sink_a));
            let right =
                scope.spawn(move || chat_loop(node_b, a_id, Role::Acceptor, &input_b, &mut sink_b));
            left.join().unwrap().unwrap();
            right.join().unwrap().unwrap();
        });
        let (text_a, text_b) = (out_a.text(), out_b.text());
        assert!(text_b.contains("hello from a"), "{text_b}");
        assert!(text_b.contains("second line"), "{text_b}");
        assert!(text_a.contains("hi from b"), "{text_a}");
        assert!(text_a.contains(" left") || text_b.contains(" left"));
    }

    #[test]
    fn lines_typed_before_the_channel_is_ready_are_not_lost() {
        let (mut a, mut b) = connected();
        let (a_id, b_id) = (a.peer_id(), b.peer_id());
        let (out_b, mut sink_a, mut sink_b) =
            (Capture::default(), Capture::default(), Capture::default());
        sink_b.0 = out_b.0.clone();
        // The lines are queued before the first poll, so before the channel opens.
        let (early, input_a) = mpsc::channel();
        early.send("first".to_string()).unwrap();
        early.send("second".to_string()).unwrap();
        let (quit, input_b) = mpsc::channel::<String>();
        let late = thread::spawn(move || {
            thread::sleep(Duration::from_millis(800));
            let _ = early.send("/quit".into());
            let _ = quit.send("/quit".into());
        });
        let (node_a, node_b) = (&mut a, &mut b);
        thread::scope(|scope| {
            let left =
                scope.spawn(move || chat_loop(node_a, b_id, Role::Opener, &input_a, &mut sink_a));
            let right =
                scope.spawn(move || chat_loop(node_b, a_id, Role::Acceptor, &input_b, &mut sink_b));
            left.join().unwrap().unwrap();
            right.join().unwrap().unwrap();
        });
        late.join().unwrap();
        let text = out_b.text();
        let first = text.find("first").expect("first line delivered");
        let second = text.find("second").expect("second line delivered");
        assert!(first < second, "{text}");
    }

    #[test]
    fn an_unknown_service_ends_the_chat_with_a_message() {
        let (mut a, mut b) = connected();
        let (b_id, a_id) = (b.peer_id(), a.peer_id());
        let _ = a_id;
        let mut out = Capture::default();
        let (_hold, input) = mpsc::channel::<String>();
        // The peer node never listens on the chat service.
        let result = thread::scope(|scope| {
            scope.spawn(|| {
                let end = Instant::now() + Duration::from_millis(600);
                while Instant::now() < end {
                    b.poll(TICK);
                }
            });
            chat_loop(&mut a, b_id, Role::Opener, &input, &mut out)
        });
        result.unwrap();
        assert!(out.text().contains("refused"), "{}", out.text());
    }

    #[test]
    fn peers_parse_in_every_accepted_form() {
        let id = key(3).peer_id().unwrap();
        let text = String::from_utf8(Address::from_peer_id(&id).encode().to_vec()).unwrap();
        assert_eq!(parse_peer(&text), Ok(id));
        assert_eq!(parse_peer(&format!("{text}.indie")), Ok(id));
        assert_eq!(parse_peer(&format!("indiemesh:{text}")), Ok(id));
        assert!(parse_peer("chat-1.nonsense.indie").is_err());
    }

    #[test]
    fn identity_file_is_created_once_and_reloaded() {
        let path = std::env::temp_dir().join(format!("indie-chat-test-{}", std::process::id()));
        let _ = fs::remove_file(&path);
        let first = load_identity(&path).unwrap().peer_id().unwrap();
        let second = load_identity(&path).unwrap().peer_id().unwrap();
        assert_eq!(first, second);
        fs::remove_file(&path).unwrap();
    }
}
