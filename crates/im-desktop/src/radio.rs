//! A radio dongle on a serial port (IM-Radio: radio port). The program finds
//! a dongle, announces its identity on the radio and, when it hears another
//! node, opens one link to it. Whoever has the smaller identity initiates.

use im_app::LinkKind;
use im_core::identity::PeerId;
use im_radio::{frame::Region, Dongle, Error, Info, RadioPort, Received, Wire, ESP_NOW};
use serialport::{SerialPort, SerialPortType};
use std::{
    collections::VecDeque,
    io,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

/// USB vendors of the boards (Espressif, WCH, Silicon Labs bridge chips).
const VENDORS: [u16; 3] = [0x303A, 0x1A86, 0x10C4];
const BAUD: u32 = 115_200;
const SCAN_EVERY: Duration = Duration::from_secs(5);
const BEACON_EVERY: Duration = Duration::from_secs(3);
const BEACON_TAG: u8 = 0x42;
const BEACON_LEN: usize = 33;
/// Frames kept for a link that does not read.
const QUEUE_MAX: usize = 64;
/// Radio neighbours per dongle.
const MAX_NEIGHBOURS: usize = 4;
pub const HANDSHAKE: Duration = Duration::from_secs(4);

pub type Port = Box<dyn RadioPort + Send>;

struct Serial(Box<dyn SerialPort>);

impl Wire for Serial {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        io::Write::write_all(&mut self.0, bytes)?;
        io::Write::flush(&mut self.0)
    }

    fn read(&mut self, buf: &mut [u8], wait: Duration) -> io::Result<usize> {
        self.0.set_timeout(wait.max(Duration::from_millis(1)))?;
        match io::Read::read(&mut self.0, buf) {
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(0),
            other => other,
        }
    }
}

type Queue = Arc<Mutex<VecDeque<Received>>>;

/// One dongle, several readers. Every frame is heard by all links of the
/// radio: each one keeps what authenticates for it and drops the rest, so a
/// frame read for one is passed on to the queues of the others.
struct Hub {
    port: Port,
    queues: Vec<Weak<Mutex<VecDeque<Received>>>>,
}

#[derive(Clone)]
struct Shared(Arc<Mutex<Hub>>);

struct Handle {
    hub: Shared,
    queue: Queue,
}

impl Shared {
    fn new(port: Port) -> Self {
        Self(Arc::new(Mutex::new(Hub {
            port,
            queues: Vec::new(),
        })))
    }

    fn handle(&self) -> Handle {
        let queue = Queue::default();
        let mut hub = self.0.lock().unwrap();
        hub.queues.retain(|q| q.strong_count() > 0);
        hub.queues.push(Arc::downgrade(&queue));
        Handle {
            hub: self.clone(),
            queue,
        }
    }
}

impl RadioPort for Handle {
    fn info(&self) -> Info {
        self.hub.0.lock().unwrap().port.info()
    }

    fn send(&mut self, frame: &[u8]) -> Result<(), Error> {
        self.hub.0.lock().unwrap().port.send(frame)
    }

    fn receive(&mut self, wait: Duration) -> Result<Option<Received>, Error> {
        let mut hub = self.hub.0.lock().unwrap();
        if let Some(frame) = self.queue.lock().unwrap().pop_front() {
            return Ok(Some(frame));
        }
        let Some(frame) = hub.port.receive(wait)? else {
            return Ok(None);
        };
        for queue in hub.queues.iter().filter_map(Weak::upgrade) {
            if Arc::ptr_eq(&queue, &self.queue) {
                continue;
            }
            let mut queue = queue.lock().unwrap();
            if queue.len() < QUEUE_MAX {
                queue.push_back(Received {
                    rssi: frame.rssi,
                    snr: frame.snr,
                    data: frame.data.clone(),
                });
            }
        }
        Ok(Some(frame))
    }
}

fn open(name: &str) -> Option<Port> {
    // No DTR on open: it would reset some boards.
    let serial = serialport::new(name, BAUD).dtr_on_open(false).open().ok()?;
    let mut dongle = Dongle::open(Serial(serial)).ok()?;
    if dongle.info().class == ESP_NOW {
        dongle.set_region(Region::Open).ok()?;
    }
    // A radio with small frames shows a bigger MTU (pieces), for the beacons as for the links.
    Some(im_radio::split::wrap(Box::new(dongle)))
}

/// Finds a dongle: the port named by `want`, else the first USB serial port
/// of a known vendor that answers as a dongle.
pub fn find(want: Option<&str>) -> Option<Port> {
    if let Some(name) = want {
        return open(name);
    }
    serialport::available_ports()
        .ok()?
        .into_iter()
        .filter(|p| matches!(&p.port_type, SerialPortType::UsbPort(u) if VENDORS.contains(&u.vid)))
        .find_map(|p| open(&p.port_name))
}

pub struct Radio {
    find: Box<dyn FnMut() -> Option<Port> + Send>,
    hub: Option<Shared>,
    own: Option<Handle>,
    last_scan: Instant,
    last_beacon: Instant,
    /// The neighbours this radio has links to.
    linked: Vec<PeerId>,
    /// `LinkKind::rank` of the links of this radio: a neighbour that has a link of this rank or
    /// a better one is left alone, one with a worse link is tried.
    rank: u8,
    /// One connection (a BLE channel): once its port is gone the radio is spent.
    single: bool,
    started: bool,
}

pub enum Action {
    Connect(Port, PeerId),
    Accept(Port, PeerId),
}

impl Radio {
    pub fn new(find: Box<dyn FnMut() -> Option<Port> + Send>) -> Self {
        Self {
            find,
            hub: None,
            own: None,
            last_scan: Instant::now() - SCAN_EVERY,
            last_beacon: Instant::now() - BEACON_EVERY,
            linked: Vec::new(),
            rank: LinkKind::Radio.rank(),
            single: false,
            started: false,
        }
    }

    /// A radio that is one connection: `port` as it is, used once.
    pub fn connection(port: Port, kind: LinkKind) -> Self {
        let mut port = Some(port);
        let mut radio = Self::new(Box::new(move || port.take())).of_kind(kind);
        radio.single = true;
        radio.last_scan = Instant::now() - SCAN_EVERY;
        radio
    }

    pub fn is_connection(&self) -> bool {
        self.single
    }

    /// A connection radio whose connection ended.
    pub fn spent(&self) -> bool {
        self.single && self.started && self.hub.is_none()
    }

    /// A radio whose links are of kind `kind` (BLE ranks above the other radios).
    pub fn of_kind(mut self, kind: LinkKind) -> Self {
        self.rank = kind.rank();
        self
    }

    /// Neighbours with a link of this rank or a better one need no link of this radio.
    pub fn rank(&self) -> u8 {
        self.rank
    }

    pub fn has_dongle(&self) -> bool {
        self.hub.is_some()
    }

    /// One turn. `alive` tells whether the node has a link to a peer that makes one of this radio needless (a link of `rank` or better).
    /// Returns a handshake to run when a node was heard that has no link yet.
    pub fn step(&mut self, me: PeerId, alive: impl Fn(PeerId) -> bool) -> Option<Action> {
        self.linked.retain(|p| alive(*p));
        if self.hub.is_none() {
            if self.last_scan.elapsed() < SCAN_EVERY {
                return None;
            }
            self.last_scan = Instant::now();
            let hub = Shared::new((self.find)()?);
            self.own = Some(hub.handle());
            self.hub = Some(hub);
            self.started = true;
        }
        let own = self.own.as_mut()?;
        let lost = if self.last_beacon.elapsed() >= BEACON_EVERY {
            self.last_beacon = Instant::now();
            let mut beacon = vec![BEACON_TAG];
            beacon.extend_from_slice(&me.public_key());
            own.send(&beacon).is_err()
        } else {
            false
        };
        let heard = if lost {
            Err(Error::Protocol)
        } else {
            own.receive(Duration::from_millis(5))
        };
        let frame = match heard {
            Ok(Some(frame)) => frame,
            Ok(None) => return None,
            Err(_) => {
                self.hub = None;
                self.own = None;
                self.linked.clear();
                return None;
            }
        };
        let peer = beacon_of(&frame.data)
            .filter(|p| *p != me && !self.linked.contains(p) && !alive(*p))?;
        if self.linked.len() >= MAX_NEIGHBOURS {
            return None;
        }
        let handle: Port = Box::new(self.hub.as_ref()?.handle());
        self.linked.push(peer);
        Some(if me.as_bytes() < peer.as_bytes() {
            Action::Connect(handle, peer)
        } else {
            Action::Accept(handle, peer)
        })
    }

    /// The handshake failed: the next beacon of that node tries again.
    pub fn failed(&mut self, peer: PeerId) {
        self.linked.retain(|p| *p != peer);
    }
}

fn beacon_of(data: &[u8]) -> Option<PeerId> {
    if data.len() != BEACON_LEN || data[0] != BEACON_TAG {
        return None;
    }
    PeerId::from_public_key(data[1..].try_into().ok()?).ok()
}
