//! Local bridge (IM-Applications: programs): lets programs that speak TCP use the
//! mesh unchanged. `Expose` offers a local TCP service (a chain node, a web
//! server) as a mesh service: every channel a remote opens to it becomes a
//! TCP connection to the local program. `Dial` is the other end: a loopback
//! port whose every connection opens a channel to a service of a remote
//! identity. Bytes are relayed in both directions with flow control, the
//! identity of the remote is authenticated by the session, and the mesh
//! provides no anonymity.

use crate::{ChannelId, Error, Event, Mode, Node, Reason, ServiceId};
use im_core::identity::PeerId;
use std::{
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    time::{Duration, Instant},
};

const BUFFER: usize = 64 * 1024;
const CHUNK: usize = 16 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub max_connections: usize,
    /// A connection without traffic in either direction ends after this.
    pub idle_timeout: Duration,
    /// Time to reach the local program (`Expose`).
    pub connect_timeout: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_connections: 64,
            idle_timeout: Duration::from_secs(600),
            connect_timeout: Duration::from_secs(3),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Stats {
    pub accepted: u64,
    pub refused: u64,
    pub failed: u64,
    pub finished: u64,
}

/// Both directions of one relayed connection.
struct Pipe {
    channel: ChannelId,
    stream: TcpStream,
    up: Vec<u8>,
    down: Vec<u8>,
    local_eof: bool,
    remote_eof: bool,
    fin_sent: bool,
    shut: bool,
    last: Instant,
}

impl Pipe {
    fn new(channel: ChannelId, stream: TcpStream) -> Self {
        Self {
            channel,
            stream,
            up: Vec::new(),
            down: Vec::new(),
            local_eof: false,
            remote_eof: false,
            fin_sent: false,
            shut: false,
            last: Instant::now(),
        }
    }

    /// Moves bytes; `Err` when the connection is over (both sides finished
    /// or failed).
    fn pump(&mut self, node: &mut Node) -> Result<(), ()> {
        let mut moved = false;
        let mut chunk = vec![0; CHUNK];
        if !self.local_eof && self.up.len() < BUFFER {
            match self.stream.read(&mut chunk) {
                Ok(0) => self.local_eof = true,
                Ok(n) => {
                    self.up.extend_from_slice(&chunk[..n]);
                    moved = true;
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => return Err(()),
            }
        }
        if !self.up.is_empty() {
            match node.send(self.channel, &self.up) {
                Ok(n) => {
                    self.up.drain(..n);
                    moved |= n > 0;
                }
                // Not accepted yet, or no credit yet.
                Err(Error::WouldBlock | Error::WrongState) => {}
                Err(_) => return Err(()),
            }
        }
        if self.local_eof && self.up.is_empty() && !self.fin_sent {
            match node.finish(self.channel) {
                Ok(()) => self.fin_sent = true,
                Err(Error::WrongState) => {}
                Err(_) => return Err(()),
            }
        }
        if !self.down.is_empty() {
            match self.stream.write(&self.down) {
                Ok(n) => {
                    self.down.drain(..n);
                    moved |= n > 0;
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => return Err(()),
            }
        }
        if !self.remote_eof && self.down.len() < BUFFER {
            match node.receive(self.channel, &mut chunk) {
                Ok(0) => self.remote_eof = true,
                Ok(n) => {
                    self.down.extend_from_slice(&chunk[..n]);
                    moved = true;
                }
                Err(Error::WouldBlock | Error::WrongState) => {}
                Err(_) => return Err(()),
            }
        }
        if self.remote_eof && self.down.is_empty() && !self.shut {
            let _ = self.stream.shutdown(Shutdown::Write);
            self.shut = true;
        }
        if moved {
            self.last = Instant::now();
        }
        if self.fin_sent && self.local_eof && self.remote_eof && self.down.is_empty() {
            return Err(());
        }
        Ok(())
    }
}

fn drive(pipes: &mut Vec<Pipe>, node: &mut Node, idle: Duration, stats: &mut Stats) {
    let mut index = 0;
    while index < pipes.len() {
        let over = pipes[index].last.elapsed() > idle;
        match if over {
            Err(())
        } else {
            pipes[index].pump(node)
        } {
            Ok(()) => index += 1,
            Err(()) => {
                let pipe = pipes.swap_remove(index);
                if pipe.fin_sent && pipe.remote_eof {
                    stats.finished += 1;
                } else {
                    stats.failed += 1;
                    let _ = node.reset(pipe.channel);
                }
            }
        }
    }
}

fn forget(pipes: &mut Vec<Pipe>, channel: ChannelId) {
    pipes.retain(|p| p.channel != channel);
}

/// Streams that another front end (the SOCKS proxy) opened a channel for and hands over.
pub struct Handover {
    idle: Duration,
    pipes: Vec<Pipe>,
    stats: Stats,
}

impl Handover {
    pub fn new(idle: Duration) -> Self {
        Self {
            idle,
            pipes: Vec::new(),
            stats: Stats::default(),
        }
    }

    pub fn connections(&self) -> usize {
        self.pipes.len()
    }

    /// Relays `stream` (non blocking) over the accepted `channel` from now on.
    pub fn adopt(&mut self, channel: ChannelId, stream: TcpStream) {
        self.pipes.push(Pipe::new(channel, stream));
    }

    pub fn poll(&mut self, node: &mut Node, events: &[Event]) {
        for event in events {
            match event {
                Event::Reset(channel) | Event::Rejected(channel, _) => {
                    forget(&mut self.pipes, *channel)
                }
                Event::PeerClosed(peer) => self.pipes.retain(|p| p.channel.peer() != *peer),
                _ => {}
            }
        }
        drive(&mut self.pipes, node, self.idle, &mut self.stats);
    }
}

/// Offers a local TCP service to the mesh.
pub struct Expose {
    service: ServiceId,
    target: SocketAddr,
    config: Config,
    admit: Box<dyn Fn(PeerId) -> bool + Send>,
    pipes: Vec<Pipe>,
    stats: Stats,
}

impl Expose {
    /// `admit` decides per remote identity; `|_| true` offers the service to
    /// everybody. Nothing is offered before the first `poll`.
    pub fn new<F>(name: &str, target: SocketAddr, config: Config, admit: F) -> Self
    where
        F: Fn(PeerId) -> bool + Send + 'static,
    {
        Self {
            service: ServiceId::from_name(name),
            target,
            config,
            admit: Box::new(admit),
            pipes: Vec::new(),
            stats: Stats::default(),
        }
    }

    pub fn service(&self) -> ServiceId {
        self.service
    }

    pub fn connections(&self) -> usize {
        self.pipes.len()
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Resets every connection (the service is switched off or changed).
    pub fn close_all(&mut self, node: &mut Node) {
        for pipe in self.pipes.drain(..) {
            self.stats.failed += 1;
            let _ = node.reset(pipe.channel);
        }
    }

    /// Resets the connections of every remote that the admission rule no longer lets in.
    pub fn revoke_unadmitted(&mut self, node: &mut Node) {
        let mut index = 0;
        while index < self.pipes.len() {
            if (self.admit)(self.pipes[index].channel.peer()) {
                index += 1;
            } else {
                let pipe = self.pipes.swap_remove(index);
                self.stats.failed += 1;
                let _ = node.reset(pipe.channel);
            }
        }
    }

    /// Handles node events and moves data. Call it after every
    /// `Node::poll` with that poll's events. The first call makes the node
    /// listen on the service; list it with `Node::offer_services` to make it
    /// findable. Never blocks longer than `connect_timeout` per new
    /// connection.
    pub fn poll(&mut self, node: &mut Node, events: &[Event]) {
        let _ = node.listen(self.service);
        for event in events {
            match event {
                Event::Incoming {
                    channel,
                    service,
                    mode,
                } if *service == self.service => self.incoming(node, *channel, *mode),
                Event::Reset(channel) => forget(&mut self.pipes, *channel),
                Event::PeerClosed(peer) => self.pipes.retain(|p| p.channel.peer() != *peer),
                _ => {}
            }
        }
        drive(
            &mut self.pipes,
            node,
            self.config.idle_timeout,
            &mut self.stats,
        );
    }

    fn incoming(&mut self, node: &mut Node, channel: ChannelId, mode: Mode) {
        if mode != Mode::Stream || !(self.admit)(channel.peer()) {
            self.stats.refused += 1;
            let _ = node.reject(channel, Reason::Refused);
            return;
        }
        if self.pipes.len() >= self.config.max_connections {
            self.stats.refused += 1;
            let _ = node.reject(channel, Reason::Busy);
            return;
        }
        let stream = TcpStream::connect_timeout(&self.target, self.config.connect_timeout)
            .and_then(|s| s.set_nonblocking(true).map(|()| s));
        let Ok(stream) = stream else {
            self.stats.failed += 1;
            let _ = node.reject(channel, Reason::Refused);
            return;
        };
        let _ = stream.set_nodelay(true);
        if node.accept(channel).is_ok() {
            self.stats.accepted += 1;
            self.pipes.push(Pipe::new(channel, stream));
        }
    }
}

/// Makes a service of a remote identity appear on a local port.
pub struct Dial {
    listener: TcpListener,
    peer: PeerId,
    service: ServiceId,
    config: Config,
    pipes: Vec<Pipe>,
    stats: Stats,
}

impl Dial {
    /// `address` must be a loopback address. `peer` must be connected
    /// (directly or through a routed session) when connections arrive.
    pub fn bind(address: SocketAddr, peer: PeerId, name: &str, config: Config) -> io::Result<Self> {
        if !address.ip().is_loopback() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the local port must be a loopback address",
            ));
        }
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            peer,
            service: ServiceId::from_name(name),
            config,
            pipes: Vec::new(),
            stats: Stats::default(),
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    pub fn peer(&self) -> PeerId {
        self.peer
    }

    pub fn connections(&self) -> usize {
        self.pipes.len()
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Accepts local connections and moves data. Call it after every
    /// `Node::poll`. It never blocks.
    pub fn poll(&mut self, node: &mut Node, events: &[Event]) {
        for event in events {
            match event {
                Event::Reset(channel) | Event::Rejected(channel, _) => {
                    forget(&mut self.pipes, *channel)
                }
                Event::PeerClosed(peer) if *peer == self.peer => self.pipes.clear(),
                _ => {}
            }
        }
        for _ in 0..16 {
            let Ok((stream, _)) = self.listener.accept() else {
                break;
            };
            if self.pipes.len() >= self.config.max_connections
                || stream.set_nonblocking(true).is_err()
            {
                self.stats.refused += 1;
                continue;
            }
            let _ = stream.set_nodelay(true);
            match node.open(self.peer, self.service, Mode::Stream) {
                Ok(channel) => {
                    self.stats.accepted += 1;
                    self.pipes.push(Pipe::new(channel, stream));
                }
                Err(_) => self.stats.failed += 1,
            }
        }
        drive(
            &mut self.pipes,
            node,
            self.config.idle_timeout,
            &mut self.stats,
        );
    }
}

#[cfg(test)]
mod tests;
