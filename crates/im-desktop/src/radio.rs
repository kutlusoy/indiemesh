//! A radio dongle on a serial port (IM-Radio: radio port). The program finds
//! a dongle, announces its identity on the radio and, when it hears another
//! node, opens one link to it. Whoever has the smaller identity initiates.

use im_core::identity::PeerId;
use im_radio::{frame::Region, Dongle, Error, Info, RadioPort, Received, Wire, ESP_NOW};
use serialport::{SerialPort, SerialPortType};
use std::{
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// USB vendors of the boards (Espressif, WCH, Silicon Labs bridge chips).
const VENDORS: [u16; 3] = [0x303A, 0x1A86, 0x10C4];
const BAUD: u32 = 115_200;
const SCAN_EVERY: Duration = Duration::from_secs(5);
const BEACON_EVERY: Duration = Duration::from_secs(3);
const BEACON_TAG: u8 = 0x42;
const BEACON_LEN: usize = 33;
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

/// The dongle is shared so that it survives a failed handshake: the link
/// owns one handle, the radio keeps the other.
#[derive(Clone)]
struct Shared(Arc<Mutex<Port>>);

impl RadioPort for Shared {
    fn info(&self) -> Info {
        self.0.lock().unwrap().info()
    }
    fn send(&mut self, frame: &[u8]) -> Result<(), Error> {
        self.0.lock().unwrap().send(frame)
    }
    fn receive(&mut self, wait: Duration) -> Result<Option<Received>, Error> {
        self.0.lock().unwrap().receive(wait)
    }
}

fn open(name: &str) -> Option<Port> {
    // No DTR on open: it would reset some boards.
    let serial = serialport::new(name, BAUD).dtr_on_open(false).open().ok()?;
    let mut dongle = Dongle::open(Serial(serial)).ok()?;
    if dongle.info().class == ESP_NOW {
        dongle.set_region(Region::Open).ok()?;
    }
    Some(Box::new(dongle))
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
    port: Option<Shared>,
    last_scan: Instant,
    last_beacon: Instant,
    /// The neighbour of the current link.
    linked: Option<PeerId>,
}

pub enum Action {
    Connect(Port, PeerId),
    Accept(Port, PeerId),
}

impl Radio {
    pub fn new(find: Box<dyn FnMut() -> Option<Port> + Send>) -> Self {
        Self {
            find,
            port: None,
            last_scan: Instant::now() - SCAN_EVERY,
            last_beacon: Instant::now() - BEACON_EVERY,
            linked: None,
        }
    }

    pub fn linked(&self) -> Option<PeerId> {
        self.linked
    }

    pub fn has_dongle(&self) -> bool {
        self.port.is_some()
    }

    /// One turn. `alive` tells whether the node still has the radio link.
    /// Returns a handshake to run when another node was heard.
    pub fn step(&mut self, me: PeerId, alive: bool) -> Option<Action> {
        if self.linked.is_some() {
            if alive {
                return None;
            }
            self.linked = None;
        }
        if self.port.is_none() {
            if self.last_scan.elapsed() < SCAN_EVERY {
                return None;
            }
            self.last_scan = Instant::now();
            self.port = (self.find)().map(|p| Shared(Arc::new(Mutex::new(p))));
        }
        let port = self.port.as_mut()?;
        if self.last_beacon.elapsed() >= BEACON_EVERY {
            self.last_beacon = Instant::now();
            let mut beacon = vec![BEACON_TAG];
            beacon.extend_from_slice(&me.public_key());
            if port.send(&beacon).is_err() {
                self.port = None;
                return None;
            }
        }
        let frame = match port.receive(Duration::from_millis(5)) {
            Ok(Some(frame)) => frame,
            Ok(None) => return None,
            Err(_) => {
                self.port = None;
                return None;
            }
        };
        let peer = beacon_of(&frame.data).filter(|p| *p != me)?;
        self.last_beacon = Instant::now();
        let handle: Port = Box::new(port.clone());
        self.linked = Some(peer);
        Some(if me.as_bytes() < peer.as_bytes() {
            Action::Connect(handle, peer)
        } else {
            Action::Accept(handle, peer)
        })
    }

    /// The handshake failed: the radio stays, the next beacon tries again.
    pub fn failed(&mut self) {
        self.linked = None;
    }
}

fn beacon_of(data: &[u8]) -> Option<PeerId> {
    if data.len() != BEACON_LEN || data[0] != BEACON_TAG {
        return None;
    }
    PeerId::from_public_key(data[1..].try_into().ok()?).ok()
}
