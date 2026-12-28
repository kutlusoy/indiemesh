//! C ABI version 1 of the IndieMesh node interface (IM-Applications: interface).
//! The header is `include/indiemesh.h`.

#![allow(clippy::missing_safety_doc)]

use im_app::{
    easy::{host_text, Easy, EasyError, Settings, Status},
    gateway::{client::Client, Config as GatewayConfig, Gateway},
    socks::{Config as SocksConfig, Proxy},
    ChannelId, DestId, Error, Event, Mode, RouterConfig, ServiceId, TopicId,
};
use im_core::{
    identity::{IdentityKey, PeerId},
    trust::Caps,
};
use std::{
    collections::{HashMap, VecDeque},
    ffi::{c_char, CStr},
    net::{TcpListener, TcpStream, ToSocketAddrs, UdpSocket},
    panic::{catch_unwind, AssertUnwindSafe},
    ptr, slice,
    sync::Mutex,
    time::{Duration, Instant},
};

pub const ABI_VERSION: u32 = 1;
const PEER_ID_LEN: usize = 38;
const SERVICE_LEN: usize = 16;

const OK: i32 = 0;
const ERR_ARGUMENT: i32 = -1;
const ERR_WOULD_BLOCK: i32 = -2;
const ERR_NO_PEER: i32 = -3;
const ERR_NO_CHANNEL: i32 = -4;
const ERR_CLOSED: i32 = -5;
const ERR_IO: i32 = -6;
const ERR_LIMIT: i32 = -7;
const ERR_STATE: i32 = -8;
const ERR_TOO_LARGE: i32 = -9;
const ERR_PANIC: i32 = -10;

/// Datagram payloads kept for the application, so a slow reader cannot make
/// the library grow without bound.
const DATAGRAM_QUEUE: usize = 256;
const MAX_PENDING: usize = 1024;

#[repr(C)]
pub struct ImEvent {
    pub kind: u32,
    pub channel: u64,
    pub peer: [u8; PEER_ID_LEN],
    pub service: [u8; SERVICE_LEN],
    pub mode: u32,
    pub reason: u32,
    pub data_len: u32,
}

const _: () = assert!(std::mem::size_of::<ImEvent>() == 88);
const _: () = assert!(im_backup::file::FILE_LEN == 91);
const _: () = assert!(im_backup::code::TEXT_LEN == 64 && im_backup::shares::TEXT_LEN == 64);

struct Inner {
    easy: Easy,
    next_channel: u64,
    by_handle: HashMap<u64, ChannelId>,
    by_channel: HashMap<ChannelId, u64>,
    datagrams: VecDeque<Vec<u8>>,
    /// Events the caller's buffer had no room for yet.
    pending: VecDeque<Event>,
    started: Instant,
    gateway: Option<Gateway>,
    socks: Option<Socks>,
}

struct Socks {
    proxy: Proxy,
    client: Client,
    faults_seen: u64,
}

pub struct ImNode {
    inner: Mutex<Inner>,
}

impl Inner {
    fn handle_of(&mut self, channel: ChannelId) -> u64 {
        if let Some(handle) = self.by_channel.get(&channel) {
            return *handle;
        }
        self.next_channel += 1;
        let handle = self.next_channel;
        self.by_handle.insert(handle, channel);
        self.by_channel.insert(channel, handle);
        handle
    }

    fn forget(&mut self, channel: ChannelId) {
        if let Some(handle) = self.by_channel.remove(&channel) {
            self.by_handle.remove(&handle);
        }
    }

    fn channel(&self, handle: u64) -> Result<ChannelId, i32> {
        self.by_handle.get(&handle).copied().ok_or(ERR_NO_CHANNEL)
    }
}

fn code(error: &Error) -> i32 {
    match error {
        Error::WouldBlock | Error::Congested => ERR_WOULD_BLOCK,
        Error::NoPeer | Error::NoRoute => ERR_NO_PEER,
        Error::NoChannel => ERR_NO_CHANNEL,
        Error::PeerLimit | Error::ChannelLimit | Error::ListenerLimit => ERR_LIMIT,
        Error::WrongState | Error::Unreliable | Error::RoutingOff | Error::Unprotected => ERR_STATE,
        Error::TooLarge | Error::BufferTooSmall | Error::EmptyMessage => ERR_TOO_LARGE,
        Error::InvalidConfig
        | Error::DuplicatePeer
        | Error::InternetOff
        | Error::SelfConnection => ERR_ARGUMENT,
        Error::NotSent => ERR_WOULD_BLOCK,
        Error::TopicNotSent => ERR_TOO_LARGE,
        Error::Link(_) | Error::Udp(_) | Error::ChannelIdsExhausted => ERR_IO,
    }
}

/// Runs `body` without letting a panic cross the ABI.
fn guarded<T>(fallback: T, body: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(fallback)
}

unsafe fn node_of<'a>(node: *const ImNode) -> Option<&'a ImNode> {
    unsafe { node.as_ref() }
}

unsafe fn text<'a>(value: *const c_char) -> Option<&'a str> {
    if value.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(value) }.to_str().ok()
}

/// The largest buffer the library takes from or gives to a caller in one call.
const MAX_BUFFER: usize = 16 << 20;

unsafe fn bytes<'a>(data: *const u8, len: usize) -> Option<&'a [u8]> {
    if len > MAX_BUFFER {
        return None;
    }
    if len == 0 {
        return Some(&[]);
    }
    if data.is_null() {
        return None;
    }
    Some(unsafe { slice::from_raw_parts(data, len) })
}

unsafe fn peer_of(peer: *const u8) -> Option<PeerId> {
    PeerId::decode(unsafe { bytes(peer, PEER_ID_LEN) }?).ok()
}

fn mode_of(mode: u32) -> Option<Mode> {
    match mode {
        0 => Some(Mode::Message),
        1 => Some(Mode::Stream),
        _ => None,
    }
}

fn resolve(address: &str) -> Option<std::net::SocketAddr> {
    address.to_socket_addrs().ok()?.next()
}

#[no_mangle]
pub extern "C" fn im_abi_version() -> u32 {
    ABI_VERSION
}

/// The library version as a NUL terminated string, for example "0.1.0". It
/// lives as long as the library.
#[no_mangle]
pub extern "C" fn im_version() -> *const c_char {
    concat!(env!("CARGO_PKG_VERSION"), "\0").as_ptr().cast()
}

#[no_mangle]
pub unsafe extern "C" fn im_node_new(
    seed: *const u8,
    seed_len: usize,
    out: *mut *mut ImNode,
) -> i32 {
    guarded(ERR_PANIC, || {
        if out.is_null() || seed_len != 32 {
            return ERR_ARGUMENT;
        }
        let Some(seed) = (unsafe { bytes(seed, seed_len) }) else {
            return ERR_ARGUMENT;
        };
        let mut array = [0u8; 32];
        array.copy_from_slice(seed);
        let Ok(identity) = IdentityKey::from_seed(&array) else {
            return ERR_ARGUMENT;
        };
        let Ok(easy) = Easy::bare(identity) else {
            return ERR_ARGUMENT;
        };
        let handle = Box::new(ImNode {
            inner: Mutex::new(Inner {
                easy,
                next_channel: 0,
                by_handle: HashMap::new(),
                by_channel: HashMap::new(),
                datagrams: VecDeque::new(),
                pending: VecDeque::new(),
                started: Instant::now(),
                gateway: None,
                socks: None,
            }),
        });
        unsafe { *out = Box::into_raw(handle) };
        OK
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_node_free(node: *mut ImNode) {
    if !node.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(node) })));
    }
}

fn with<T: From<i8>>(node: *const ImNode, body: impl FnOnce(&mut Inner) -> T) -> T {
    let Some(node) = (unsafe { node_of(node) }) else {
        return T::from(ERR_ARGUMENT as i8);
    };
    guarded(T::from(ERR_PANIC as i8), || match node.inner.lock() {
        Ok(mut inner) => body(&mut inner),
        Err(_) => T::from(ERR_PANIC as i8),
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_node_peer_id(node: *const ImNode, out: *mut u8, len: usize) -> i32 {
    if out.is_null() || len < PEER_ID_LEN {
        return ERR_ARGUMENT;
    }
    with(node, |inner| {
        let id = inner.easy.node_mut().peer_id();
        unsafe { ptr::copy_nonoverlapping(id.as_bytes().as_ptr(), out, PEER_ID_LEN) };
        PEER_ID_LEN as i32
    })
}

fn duration(ms: u32) -> Duration {
    Duration::from_millis(u64::from(ms.max(1)))
}

#[no_mangle]
pub unsafe extern "C" fn im_node_connect_tcp(
    node: *mut ImNode,
    address: *const c_char,
    timeout_ms: u32,
) -> i32 {
    let Some(address) = (unsafe { text(address) }).and_then(resolve) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        let timeout = duration(timeout_ms);
        let Ok(stream) = TcpStream::connect_timeout(&address, timeout) else {
            return ERR_IO;
        };
        match inner.easy.node_mut().connect_tcp(stream, None, timeout) {
            Ok(_) => OK,
            Err(error) => code(&error),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_node_connect_udp(
    node: *mut ImNode,
    address: *const c_char,
    timeout_ms: u32,
) -> i32 {
    let Some(address) = (unsafe { text(address) }).and_then(resolve) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        let bind = if address.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        };
        let Ok(socket) = UdpSocket::bind(bind) else {
            return ERR_IO;
        };
        if socket.connect(address).is_err() {
            return ERR_IO;
        }
        match inner
            .easy
            .node_mut()
            .connect_udp(socket, None, 1200, duration(timeout_ms))
        {
            Ok(_) => OK,
            Err(error) => code(&error),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_node_serve_udp(
    node: *mut ImNode,
    bind_address: *const c_char,
    max_sessions: u32,
    port_out: *mut u16,
) -> i32 {
    let Some(address) = (unsafe { text(bind_address) }).and_then(resolve) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        let Ok(socket) = UdpSocket::bind(address) else {
            return ERR_IO;
        };
        match inner
            .easy
            .node_mut()
            .serve_udp(socket, 1200, max_sessions as usize, |_| true)
        {
            Ok(bound) => {
                if !port_out.is_null() {
                    unsafe { *port_out = bound.port() };
                }
                OK
            }
            Err(error) => code(&error),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_node_accept_tcp(
    node: *mut ImNode,
    bind_address: *const c_char,
    timeout_ms: u32,
    port_out: *mut u16,
) -> i32 {
    let Some(address) = (unsafe { text(bind_address) }).and_then(resolve) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        let Ok(listener) = TcpListener::bind(address) else {
            return ERR_IO;
        };
        if !port_out.is_null() {
            if let Ok(bound) = listener.local_addr() {
                unsafe { *port_out = bound.port() };
            }
        }
        let timeout = duration(timeout_ms);
        let deadline = std::time::Instant::now() + timeout;
        if listener.set_nonblocking(true).is_err() {
            return ERR_IO;
        }
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if std::time::Instant::now() >= deadline {
                        return ERR_WOULD_BLOCK;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => return ERR_IO,
            }
        };
        if stream.set_nonblocking(false).is_err() {
            return ERR_IO;
        }
        match inner.easy.node_mut().accept_tcp(stream, |_| true, timeout) {
            Ok(_) => OK,
            Err(error) => code(&error),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_node_listen(node: *mut ImNode, service: *const c_char) -> i32 {
    let Some(name) = (unsafe { text(service) }) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        match inner.easy.node_mut().listen(ServiceId::from_name(name)) {
            Ok(()) => OK,
            Err(error) => code(&error),
        }
    })
}

fn fill(inner: &mut Inner, event: Event, out: &mut ImEvent) -> bool {
    let peer: Option<PeerId>;
    match event {
        Event::Incoming {
            channel,
            service,
            mode,
        } => {
            out.kind = 1;
            out.channel = inner.handle_of(channel);
            out.service = *service.as_bytes();
            out.mode = match mode {
                Mode::Message => 0,
                Mode::Stream => 1,
            };
            peer = Some(channel.peer());
        }
        Event::Accepted(channel) => {
            out.kind = 2;
            out.channel = inner.handle_of(channel);
            peer = Some(channel.peer());
        }
        Event::Rejected(channel, reason) => {
            out.kind = 3;
            out.channel = inner.handle_of(channel);
            out.reason = match reason {
                im_app::Reason::NoService => 1,
                im_app::Reason::Busy => 2,
                im_app::Reason::Refused => 3,
            };
            peer = Some(channel.peer());
            inner.forget(channel);
        }
        Event::Readable(channel) => {
            out.kind = 4;
            out.channel = inner.handle_of(channel);
            peer = Some(channel.peer());
        }
        Event::Writable(channel) => {
            out.kind = 5;
            out.channel = inner.handle_of(channel);
            peer = Some(channel.peer());
        }
        Event::RemoteFinished(channel) => {
            out.kind = 6;
            out.channel = inner.handle_of(channel);
            peer = Some(channel.peer());
        }
        Event::Reset(channel) => {
            out.kind = 7;
            out.channel = inner.handle_of(channel);
            peer = Some(channel.peer());
            inner.forget(channel);
        }
        Event::Datagram {
            peer: from,
            service,
            data,
        } => {
            if inner.datagrams.len() >= DATAGRAM_QUEUE {
                return false;
            }
            out.kind = 8;
            out.service = *service.as_bytes();
            out.data_len = data.len() as u32;
            inner.datagrams.push_back(data);
            peer = Some(from);
        }
        Event::PeerClosed(from) => {
            out.kind = 9;
            peer = Some(from);
            let gone: Vec<ChannelId> = inner
                .by_channel
                .keys()
                .filter(|c| c.peer() == from)
                .copied()
                .collect();
            for channel in gone {
                inner.forget(channel);
            }
        }
        Event::Connected(from) => {
            out.kind = 10;
            peer = Some(from);
        }
        Event::RoutedFailed(dest) => {
            out.kind = 12;
            out.service = *dest.as_bytes();
            peer = None;
        }
        Event::Topic(message) => {
            if inner.datagrams.len() >= DATAGRAM_QUEUE {
                return false;
            }
            out.kind = 13;
            out.service = *message.topic.as_bytes();
            out.data_len = message.payload.len() as u32;
            inner.datagrams.push_back(message.payload);
            peer = Some(message.publisher);
        }
        // The address book belongs to the desktop daemon, not to programs.
        Event::Peers { .. } | Event::Update { .. } => return false,
        Event::Routed { source, payload } => {
            if inner.datagrams.len() >= DATAGRAM_QUEUE {
                return false;
            }
            out.kind = 11;
            out.service = *source.as_bytes();
            out.data_len = payload.len() as u32;
            inner.datagrams.push_back(payload);
            peer = None;
        }
    }
    if let Some(peer) = peer {
        out.peer.copy_from_slice(peer.as_bytes());
    }
    true
}

#[no_mangle]
pub unsafe extern "C" fn im_node_poll(
    node: *mut ImNode,
    timeout_ms: u32,
    events: *mut ImEvent,
    capacity: usize,
) -> i32 {
    if events.is_null() || capacity == 0 {
        return ERR_ARGUMENT;
    }
    with(node, |inner| {
        let list = inner
            .easy
            .node_mut()
            .poll(Duration::from_millis(u64::from(timeout_ms)));
        let _ = inner.easy.parts_mut().1.advance(unix_seconds());
        let now_ms = inner.started.elapsed().as_millis() as u64;
        let Inner {
            easy,
            gateway,
            socks,
            ..
        } = &mut *inner;
        let (node, store) = easy.parts_mut();
        if let Some(gateway) = gateway {
            gateway.poll(node, &list);
        }
        if let Some(socks) = socks {
            socks.client.drive(
                node,
                &list,
                store,
                now_ms,
                &mut socks.proxy,
                &mut socks.faults_seen,
            );
            socks.proxy.poll(node, &list);
        }
        inner.pending.extend(list);
        // A caller that polls with a tiny buffer and never catches up must not
        // make the queue grow: hints go first, requests and ends stay.
        while inner.pending.len() > MAX_PENDING {
            let hint = inner
                .pending
                .iter()
                .position(|e| matches!(e, Event::Readable(_) | Event::Writable(_)));
            match hint {
                Some(index) => {
                    inner.pending.remove(index);
                }
                None => break,
            }
        }
        let mut written = 0;
        // What does not fit stays queued for the next call: an incoming
        // channel request is not a hint and must not be lost.
        while written < capacity {
            let Some(event) = inner.pending.pop_front() else {
                break;
            };
            let mut out = ImEvent {
                kind: 0,
                channel: 0,
                peer: [0; PEER_ID_LEN],
                service: [0; SERVICE_LEN],
                mode: 0,
                reason: 0,
                data_len: 0,
            };
            if fill(inner, event, &mut out) {
                unsafe { events.add(written).write(out) };
                written += 1;
            }
        }
        written as i32
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_node_datagram_read(node: *mut ImNode, out: *mut u8, len: usize) -> i32 {
    if out.is_null() {
        return ERR_ARGUMENT;
    }
    with(node, |inner| {
        let Some(front) = inner.datagrams.front() else {
            return ERR_WOULD_BLOCK;
        };
        if front.len() > len {
            return ERR_TOO_LARGE;
        }
        let datagram = inner.datagrams.pop_front().unwrap_or_default();
        unsafe { ptr::copy_nonoverlapping(datagram.as_ptr(), out, datagram.len()) };
        datagram.len() as i32
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_channel_open(
    node: *mut ImNode,
    peer: *const u8,
    service: *const c_char,
    mode: u32,
    out: *mut u64,
) -> i32 {
    let (Some(peer), Some(name), Some(mode)) = (
        unsafe { peer_of(peer) },
        unsafe { text(service) },
        mode_of(mode),
    ) else {
        return ERR_ARGUMENT;
    };
    if out.is_null() {
        return ERR_ARGUMENT;
    }
    with(node, |inner| {
        match inner
            .easy
            .node_mut()
            .open(peer, ServiceId::from_name(name), mode)
        {
            Ok(channel) => {
                unsafe { *out = inner.handle_of(channel) };
                OK
            }
            Err(error) => code(&error),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_channel_accept(node: *mut ImNode, channel: u64) -> i32 {
    with(node, |inner| match inner.channel(channel) {
        Ok(id) => inner
            .easy
            .node_mut()
            .accept(id)
            .map_or_else(|e| code(&e), |()| OK),
        Err(error) => error,
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_channel_reject(node: *mut ImNode, channel: u64, reason: u32) -> i32 {
    let reason = match reason {
        1 => im_app::Reason::NoService,
        2 => im_app::Reason::Busy,
        3 => im_app::Reason::Refused,
        _ => return ERR_ARGUMENT,
    };
    with(node, |inner| match inner.channel(channel) {
        Ok(id) => {
            let result = inner.easy.node_mut().reject(id, reason);
            inner.forget(id);
            result.map_or_else(|e| code(&e), |()| OK)
        }
        Err(error) => error,
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_channel_send(
    node: *mut ImNode,
    channel: u64,
    data: *const u8,
    len: usize,
) -> i64 {
    let Some(data) = (unsafe { bytes(data, len) }) else {
        return i64::from(ERR_ARGUMENT);
    };
    with(node, |inner| match inner.channel(channel) {
        Ok(id) => match inner.easy.node_mut().send(id, data) {
            Ok(n) => n as i64,
            Err(error) => i64::from(code(&error)),
        },
        Err(error) => i64::from(error),
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_channel_receive(
    node: *mut ImNode,
    channel: u64,
    out: *mut u8,
    len: usize,
) -> i64 {
    if out.is_null() || len == 0 || len > MAX_BUFFER {
        return i64::from(ERR_ARGUMENT);
    }
    let buffer = unsafe { slice::from_raw_parts_mut(out, len) };
    with(node, |inner| match inner.channel(channel) {
        Ok(id) => match inner.easy.node_mut().receive(id, buffer) {
            Ok(0) => i64::from(ERR_CLOSED),
            Ok(n) => n as i64,
            Err(error) => i64::from(code(&error)),
        },
        Err(error) => i64::from(error),
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_channel_finish(node: *mut ImNode, channel: u64) -> i32 {
    with(node, |inner| match inner.channel(channel) {
        Ok(id) => inner
            .easy
            .node_mut()
            .finish(id)
            .map_or_else(|e| code(&e), |()| OK),
        Err(error) => error,
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_channel_reset(node: *mut ImNode, channel: u64) -> i32 {
    with(node, |inner| match inner.channel(channel) {
        Ok(id) => {
            let result = inner.easy.node_mut().reset(id);
            inner.forget(id);
            result.map_or_else(|e| code(&e), |()| OK)
        }
        Err(error) => error,
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_send_datagram(
    node: *mut ImNode,
    peer: *const u8,
    service: *const c_char,
    data: *const u8,
    len: usize,
) -> i32 {
    let (Some(peer), Some(name), Some(data)) =
        (unsafe { peer_of(peer) }, unsafe { text(service) }, unsafe {
            bytes(data, len)
        })
    else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        match inner
            .easy
            .node_mut()
            .send_datagram(peer, ServiceId::from_name(name), data)
        {
            Ok(()) => OK,
            Err(error) => code(&error),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_peer_close(node: *mut ImNode, peer: *const u8) -> i32 {
    let Some(peer) = (unsafe { peer_of(peer) }) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        inner
            .easy
            .node_mut()
            .close_peer(peer)
            .map_or_else(|e| code(&e), |()| OK)
    })
}

/// Routing flags for `im_node_enable_routing`.
const ROUTE_FORWARD: u32 = 1;
const ROUTE_GATEWAY: u32 = 2;

#[no_mangle]
pub unsafe extern "C" fn im_node_enable_routing(node: *mut ImNode, flags: u32) -> i32 {
    with(node, |inner| {
        let config = RouterConfig {
            forwarding: flags & ROUTE_FORWARD != 0,
            gateway: flags & ROUTE_GATEWAY != 0,
            ..RouterConfig::host()
        };
        inner
            .easy
            .node_mut()
            .enable_routing(config)
            .map_or_else(|e| code(&e), |()| OK)
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_node_dest_id(node: *const ImNode, out: *mut u8, len: usize) -> i32 {
    if out.is_null() || len < SERVICE_LEN {
        return ERR_ARGUMENT;
    }
    with(node, |inner| {
        let id = inner.easy.node_mut().dest_id();
        unsafe { ptr::copy_nonoverlapping(id.as_bytes().as_ptr(), out, SERVICE_LEN) };
        SERVICE_LEN as i32
    })
}

unsafe fn dest_of(dest: *const u8) -> Option<DestId> {
    let bytes = unsafe { bytes(dest, SERVICE_LEN) }?;
    let mut id = [0u8; SERVICE_LEN];
    id.copy_from_slice(bytes);
    Some(DestId::from_bytes(id))
}

/// 1 when a route to the destination exists, 0 when not.
#[no_mangle]
pub unsafe extern "C" fn im_node_has_route(node: *const ImNode, dest: *const u8) -> i32 {
    let Some(dest) = (unsafe { dest_of(dest) }) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        i32::from(inner.easy.node_mut().has_route(&dest))
    })
}

/// Publishes the services this node offers (IM-Applications: programs): service names, one per
/// line, at most four; an empty string withdraws them. Only hashes go on the
/// mesh.
#[no_mangle]
pub unsafe extern "C" fn im_node_offer_services(node: *mut ImNode, names: *const c_char) -> i32 {
    let Some(names) = (unsafe { text(names) }) else {
        return ERR_ARGUMENT;
    };
    let list: Vec<ServiceId> = names
        .lines()
        .filter(|line| !line.is_empty())
        .map(ServiceId::from_name)
        .collect();
    if list.len() > 4 {
        return ERR_ARGUMENT;
    }
    with(node, |inner| {
        inner
            .easy
            .node_mut()
            .offer_services(&list)
            .map_or_else(|e| code(&e), |()| OK)
    })
}

/// Subscribes to topics (IM-Applications: programs): names, one per line, at most 16; replaces
/// the earlier list. Messages arrive as IM_EVENT_TOPIC.
#[no_mangle]
pub unsafe extern "C" fn im_node_subscribe(node: *mut ImNode, names: *const c_char) -> i32 {
    let Some(names) = (unsafe { text(names) }) else {
        return ERR_ARGUMENT;
    };
    let list: Vec<TopicId> = names
        .lines()
        .filter(|line| !line.is_empty())
        .map(TopicId::from_name)
        .collect();
    if list.len() > 16 {
        return ERR_ARGUMENT;
    }
    with(node, |inner| {
        inner
            .easy
            .node_mut()
            .subscribe(&list)
            .map_or_else(|e| code(&e), |()| OK)
    })
}

/// Publishes a signed message of at most 40 octets on a topic.
#[no_mangle]
pub unsafe extern "C" fn im_node_publish(
    node: *mut ImNode,
    topic: *const c_char,
    data: *const u8,
    len: usize,
) -> i32 {
    let (Some(name), Some(data)) = (unsafe { text(topic) }, unsafe { bytes(data, len) }) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        inner
            .easy
            .node_mut()
            .publish(TopicId::from_name(name), data)
            .map_or_else(|e| code(&e), |()| OK)
    })
}

/// Size of one record of `im_node_providers`: the 16 octet destination, the
/// relays on the way and the route metric, both as big endian numbers.
const PROVIDER_RECORD: usize = SERVICE_LEN + 1 + 2;

/// Writes the reachable providers of `service`, nearest first, as records of
/// 19 octets into `out` and returns how many were found (records that do not
/// fit are left out).
#[no_mangle]
pub unsafe extern "C" fn im_node_providers(
    node: *const ImNode,
    service: *const c_char,
    out: *mut u8,
    out_len: usize,
) -> i32 {
    let Some(name) = (unsafe { text(service) }) else {
        return ERR_ARGUMENT;
    };
    if out.is_null() && out_len != 0 {
        return ERR_ARGUMENT;
    }
    with(node, |inner| {
        let found = inner.easy.node_mut().providers(ServiceId::from_name(name));
        let mut written = 0;
        for provider in found.iter().take(out_len / PROVIDER_RECORD) {
            let mut record = [0u8; PROVIDER_RECORD];
            record[..SERVICE_LEN].copy_from_slice(provider.dest.as_bytes());
            record[SERVICE_LEN] = provider.hops;
            record[SERVICE_LEN + 1..].copy_from_slice(&provider.metric.to_be_bytes());
            unsafe {
                ptr::copy_nonoverlapping(
                    record.as_ptr(),
                    out.add(written * PROVIDER_RECORD),
                    PROVIDER_RECORD,
                )
            };
            written += 1;
        }
        written as i32
    })
}

/// Starts an end-to-end session to `dest`; the result is an
/// IM_EVENT_CONNECTED or IM_EVENT_ROUTED_FAILED event.
#[no_mangle]
pub unsafe extern "C" fn im_node_connect_routed(node: *mut ImNode, dest: *const u8) -> i32 {
    let Some(dest) = (unsafe { dest_of(dest) }) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        inner
            .easy
            .node_mut()
            .connect_routed(dest, None)
            .map_or_else(|e| code(&e), |()| OK)
    })
}

/// Accepts end-to-end sessions from any identity.
#[no_mangle]
pub unsafe extern "C" fn im_node_accept_routed(node: *mut ImNode) -> i32 {
    with(node, |inner| {
        inner.easy.node_mut().accept_routed(|_| true);
        OK
    })
}

/// Best effort datagram to a destination; the source is not authenticated.
#[no_mangle]
pub unsafe extern "C" fn im_node_send_routed(
    node: *mut ImNode,
    dest: *const u8,
    data: *const u8,
    len: usize,
) -> i32 {
    let (Some(dest), Some(data)) = (unsafe { dest_of(dest) }, unsafe { bytes(data, len) }) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        inner
            .easy
            .node_mut()
            .send_routed(&dest, data)
            .map_or_else(|e| code(&e), |()| OK)
    })
}

/// Offers the node as an application gateway (IM-Applications: gateway) with the default
/// policy: ports 80 and 443, no private destinations, any client.
#[no_mangle]
pub unsafe extern "C" fn im_node_gateway_start(node: *mut ImNode) -> i32 {
    with(node, |inner| {
        if inner.gateway.is_some() {
            return ERR_STATE;
        }
        inner.gateway = Some(Gateway::new(GatewayConfig::default(), |_| true));
        OK
    })
}

/// Starts a SOCKS5 proxy on a loopback address that sends connections
/// through a gateway the node picks and replaces when it fails.
#[no_mangle]
pub unsafe extern "C" fn im_node_socks_start(
    node: *mut ImNode,
    bind_address: *const c_char,
    port_out: *mut u16,
) -> i32 {
    let Some(address) = (unsafe { text(bind_address) }).and_then(resolve) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        if inner.socks.is_some() {
            return ERR_STATE;
        }
        let Ok(proxy) = Proxy::bind(address, SocksConfig::default()) else {
            return ERR_IO;
        };
        if !port_out.is_null() {
            if let Ok(bound) = proxy.local_addr() {
                unsafe { *port_out = bound.port() };
            }
        }
        inner.socks = Some(Socks {
            proxy,
            client: Client::new(),
            faults_seen: 0,
        });
        OK
    })
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn trust_code(error: im_core::trust::TrustError) -> i32 {
    use im_core::trust::TrustError as T;
    match error {
        T::Capacity => ERR_LIMIT,
        T::Blocked => ERR_STATE,
        _ => ERR_ARGUMENT,
    }
}

/// Records that the user verified `peer` out of band and grants it `caps`
/// (IM-Architecture: principles). Trust is a local preference and never a permission to join.
#[no_mangle]
pub unsafe extern "C" fn im_trust_verify(node: *mut ImNode, peer: *const u8, caps: u32) -> i32 {
    let (Some(peer), Some(caps)) = (
        unsafe { peer_of(peer) },
        u8::try_from(caps).ok().and_then(Caps::from_bits),
    ) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        let (node, store) = inner.easy.parts_mut();
        let _ = store.advance(unix_seconds());
        match store.trust_verified(peer, caps) {
            Ok(()) => {
                node.apply_trust(store, unix_seconds());
                OK
            }
            Err(error) => trust_code(error),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_trust_block(node: *mut ImNode, peer: *const u8) -> i32 {
    let Some(peer) = (unsafe { peer_of(peer) }) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        let (node, store) = inner.easy.parts_mut();
        match store.block(peer) {
            Ok(()) => {
                node.apply_trust(store, unix_seconds());
                OK
            }
            Err(error) => trust_code(error),
        }
    })
}

/// Removes a block, a verified entry or an introduced entry. Returns 1 when
/// something was removed, 0 when not.
#[no_mangle]
pub unsafe extern "C" fn im_trust_forget(node: *mut ImNode, peer: *const u8) -> i32 {
    let Some(peer) = (unsafe { peer_of(peer) }) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        let (node, store) = inner.easy.parts_mut();
        let removed = store.unblock(&peer) | store.remove(&peer);
        node.apply_trust(store, unix_seconds());
        i32::from(removed)
    })
}

/// The capabilities granted to `peer` (0 when none, also when blocked), or
/// a negative error.
#[no_mangle]
pub unsafe extern "C" fn im_trust_caps(node: *const ImNode, peer: *const u8) -> i32 {
    let Some(peer) = (unsafe { peer_of(peer) }) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        inner
            .easy
            .trust()
            .get(&peer)
            .map_or(0, |entry| i32::from(entry.caps().bits()))
    })
}

// Simple mode (IM-Clients: simple mode). The same node, with the simple facade on top: a
// status for the home screen, contacts with labels, saved state and the
// backup reminder. Routing is on after `im_easy_new`.

fn easy_code(error: &EasyError) -> i32 {
    match error {
        EasyError::Address(_)
        | EasyError::OwnAddress
        | EasyError::Label
        | EasyError::Short
        | EasyError::NotContact
        | EasyError::Chat(_)
        | EasyError::Request(_)
        | EasyError::NoRequest
        | EasyError::File(_)
        | EasyError::Room(_) => ERR_ARGUMENT,
        EasyError::ContactLimit => ERR_LIMIT,
        EasyError::Blocked => ERR_STATE,
        EasyError::State(_) => ERR_ARGUMENT,
        EasyError::Node(error) => code(error),
    }
}

const SETTING_RELAYING: u32 = 1;
const SETTING_BRIDGE: u32 = 2;
const SETTING_EXPERT: u32 = 4;

/// Creates a node for the simple mode with routing on. `state` is what
/// `im_easy_save` returned, or NULL with length 0 for a fresh start. A damaged
/// state is refused with IM_ERR_ARGUMENT; start fresh then.
#[no_mangle]
pub unsafe extern "C" fn im_easy_new(
    seed: *const u8,
    seed_len: usize,
    state: *const u8,
    state_len: usize,
    out: *mut *mut ImNode,
) -> i32 {
    guarded(ERR_PANIC, || {
        if out.is_null() || seed_len != 32 {
            return ERR_ARGUMENT;
        }
        let (Some(seed), Some(state)) = (unsafe { bytes(seed, seed_len) }, unsafe {
            bytes(state, state_len)
        }) else {
            return ERR_ARGUMENT;
        };
        let mut array = [0u8; 32];
        array.copy_from_slice(seed);
        let Ok(identity) = IdentityKey::from_seed(&array) else {
            return ERR_ARGUMENT;
        };
        let easy = if state.is_empty() {
            Easy::start(identity, Settings::default()).map_err(|e| code(&e))
        } else {
            Easy::restore(identity, state).map_err(|e| easy_code(&e))
        };
        let easy = match easy {
            Ok(easy) => easy,
            Err(error) => return error,
        };
        let handle = Box::new(ImNode {
            inner: Mutex::new(Inner {
                easy,
                next_channel: 0,
                by_handle: HashMap::new(),
                by_channel: HashMap::new(),
                datagrams: VecDeque::new(),
                pending: VecDeque::new(),
                started: Instant::now(),
                gateway: None,
                socks: None,
            }),
        });
        unsafe { *out = Box::into_raw(handle) };
        OK
    })
}

/// 0 not connected, 1 nearby, 2 mesh, 3 mesh with an internet bridge.
#[no_mangle]
pub unsafe extern "C" fn im_easy_status(node: *const ImNode) -> i32 {
    with(node, |inner| match inner.easy.status() {
        Status::NotConnected => 0,
        Status::Nearby => 1,
        Status::Mesh => 2,
        Status::MeshWithInternet => 3,
    })
}

/// Writes the user's own address as `<address>.indie` (no terminator) and
/// returns its length.
#[no_mangle]
pub unsafe extern "C" fn im_easy_address(node: *const ImNode, out: *mut u8, len: usize) -> i32 {
    with(node, |inner| copy_text(&inner.easy.my_address(), out, len))
}

fn copy_text(text: &str, out: *mut u8, len: usize) -> i32 {
    if out.is_null() || len < text.len() {
        return ERR_TOO_LARGE;
    }
    unsafe { ptr::copy_nonoverlapping(text.as_ptr(), out, text.len()) };
    text.len() as i32
}

#[no_mangle]
pub unsafe extern "C" fn im_easy_add_contact(
    node: *mut ImNode,
    address: *const c_char,
    label: *const c_char,
) -> i32 {
    let (Some(address), Some(label)) = (unsafe { text(address) }, unsafe { text(label) }) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        inner
            .easy
            .add_contact(address, label)
            .map_or_else(|e| easy_code(&e), |_| OK)
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_easy_block(node: *mut ImNode, address: *const c_char) -> i32 {
    let Some(address) = (unsafe { text(address) }) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        inner
            .easy
            .block(address)
            .map_or_else(|e| easy_code(&e), |()| OK)
    })
}

/// 1 when a block was removed, 0 when there was none.
#[no_mangle]
pub unsafe extern "C" fn im_easy_unblock(node: *mut ImNode, address: *const c_char) -> i32 {
    let Some(address) = (unsafe { text(address) }) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        inner
            .easy
            .unblock(address)
            .map_or_else(|e| easy_code(&e), i32::from)
    })
}

/// 1 when the contact was removed, 0 when there was none.
#[no_mangle]
pub unsafe extern "C" fn im_easy_remove_contact(node: *mut ImNode, address: *const c_char) -> i32 {
    let Some(address) = (unsafe { text(address) }) else {
        return ERR_ARGUMENT;
    };
    with(node, |inner| {
        inner
            .easy
            .remove_contact(address)
            .map_or_else(|e| easy_code(&e), i32::from)
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_easy_contact_count(node: *const ImNode) -> i32 {
    with(node, |inner| inner.easy.contacts().len() as i32)
}

/// Contact `index` of the list sorted by label. The address is written as
/// `<address>.indie` and the label as UTF-8, both without terminator; their
/// lengths go to `address_len` and `label_len` (in: capacity, out: length).
/// `flags` gets 1 when blocked, 2 when connected now and 4 when the last
/// session ran without the shared secret (pair again).
#[no_mangle]
pub unsafe extern "C" fn im_easy_contact(
    node: *const ImNode,
    index: u32,
    address: *mut u8,
    address_len: *mut usize,
    label: *mut u8,
    label_len: *mut usize,
    flags: *mut u32,
) -> i32 {
    if address_len.is_null() || label_len.is_null() || flags.is_null() {
        return ERR_ARGUMENT;
    }
    with(node, |inner| {
        let contacts = inner.easy.contacts();
        let Some(contact) = contacts.get(index as usize) else {
            return ERR_NO_PEER;
        };
        let host = host_text(&contact.address);
        let (address_capacity, label_capacity) = unsafe { (*address_len, *label_len) };
        let (a, l) = (host.len(), contact.label.len());
        unsafe {
            *address_len = a;
            *label_len = l;
            *flags = u32::from(contact.blocked)
                | (u32::from(contact.online) << 1)
                | (u32::from(contact.repair) << 2)
                | (u32::from(contact.muted) << 3);
        }
        if address_capacity < a || label_capacity < l || address.is_null() || label.is_null() {
            return ERR_TOO_LARGE;
        }
        unsafe {
            ptr::copy_nonoverlapping(host.as_ptr(), address, a);
            ptr::copy_nonoverlapping(contact.label.as_ptr(), label, l);
        }
        OK
    })
}

/// Writes the state to keep (settings, contacts, reminder) and returns its
/// length. With `out` NULL and `len` 0 it returns the length only.
#[no_mangle]
pub unsafe extern "C" fn im_easy_save(node: *const ImNode, out: *mut u8, len: usize) -> i32 {
    with(node, |inner| {
        let state = inner.easy.save();
        if out.is_null() && len == 0 {
            return state.len() as i32;
        }
        if out.is_null() || len < state.len() {
            return ERR_TOO_LARGE;
        }
        unsafe { ptr::copy_nonoverlapping(state.as_ptr(), out, state.len()) };
        state.len() as i32
    })
}

/// The switches as a mask: 1 relaying, 2 internet bridge, 4 expert mode.
#[no_mangle]
pub unsafe extern "C" fn im_easy_settings(node: *const ImNode) -> i32 {
    with(node, |inner| {
        let s = inner.easy.settings();
        let mut mask = 0;
        for (on, bit) in [
            (s.relaying, SETTING_RELAYING),
            (s.internet_bridge, SETTING_BRIDGE),
            (s.expert, SETTING_EXPERT),
        ] {
            if on {
                mask |= bit;
            }
        }
        mask as i32
    })
}

/// Sets relaying (bit 1), the internet bridge (bit 2) and expert mode (bit 4)
/// from `mask`. Relaying applies at once when routing is on.
#[no_mangle]
pub unsafe extern "C" fn im_easy_set_settings(node: *mut ImNode, mask: u32) -> i32 {
    with(node, |inner| {
        inner.easy.set_relaying(mask & SETTING_RELAYING != 0);
        inner.easy.set_internet_bridge(mask & SETTING_BRIDGE != 0);
        inner.easy.set_expert(mask & SETTING_EXPERT != 0);
        OK
    })
}

/// 1 when the screen should offer the backup now (`now_ms` is any
/// monotonic clock the caller keeps, also across restarts).
#[no_mangle]
pub unsafe extern "C" fn im_easy_backup_due(node: *const ImNode, now_ms: u64) -> i32 {
    with(node, |inner| i32::from(inner.easy.backup.due(now_ms)))
}

#[no_mangle]
pub unsafe extern "C" fn im_easy_backup_shown(node: *mut ImNode, now_ms: u64) -> i32 {
    with(node, |inner| {
        inner.easy.backup.mark_shown(now_ms);
        OK
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_easy_backup_made(node: *mut ImNode) -> i32 {
    with(node, |inner| {
        inner.easy.backup.mark_made();
        OK
    })
}

fn entropy(out: &mut [u8]) -> Result<(), im_backup::EntropyError> {
    getrandom::fill(out).map_err(|_| im_backup::EntropyError)
}

fn backup_code(error: im_backup::Error) -> i32 {
    use im_backup::Error as E;
    match error {
        E::Entropy => ERR_IO,
        E::Authentication | E::Checksum => ERR_CLOSED,
        _ => ERR_ARGUMENT,
    }
}

unsafe fn seed_of(seed: *const u8) -> Option<[u8; 32]> {
    let bytes = unsafe { bytes(seed, 32) }?;
    let mut array = [0u8; 32];
    array.copy_from_slice(bytes);
    Some(array)
}

/// Writes the recovery code (IM-Identity: backup): `IM_BACKUP_CODE_LEN` ASCII octets.
#[no_mangle]
pub unsafe extern "C" fn im_backup_code_encode(seed: *const u8, out: *mut u8, len: usize) -> i32 {
    guarded(ERR_PANIC, || {
        let Some(seed) = (unsafe { seed_of(seed) }) else {
            return ERR_ARGUMENT;
        };
        let seed = zeroize::Zeroizing::new(seed);
        let text = im_backup::code::encode(&seed);
        if out.is_null() || len < text.len() {
            return ERR_ARGUMENT;
        }
        unsafe { ptr::copy_nonoverlapping(text.as_ptr(), out, text.len()) };
        text.len() as i32
    })
}

/// Reads a recovery code, with or without spaces and in any case, and
/// writes the 32 octet seed. IM_ERR_CLOSED means a typing error.
#[no_mangle]
pub unsafe extern "C" fn im_backup_code_decode(
    text: *const u8,
    len: usize,
    seed_out: *mut u8,
) -> i32 {
    guarded(ERR_PANIC, || {
        let Some(text) = (unsafe { bytes(text, len) }) else {
            return ERR_ARGUMENT;
        };
        if seed_out.is_null() {
            return ERR_ARGUMENT;
        }
        match im_backup::code::decode(text) {
            Ok(seed) => {
                unsafe { ptr::copy_nonoverlapping(seed.as_ptr(), seed_out, 32) };
                32
            }
            Err(error) => backup_code(error),
        }
    })
}

/// Writes the password protected backup file (`IM_BACKUP_FILE_LEN` octets).
#[no_mangle]
pub unsafe extern "C" fn im_backup_file_export(
    seed: *const u8,
    password: *const u8,
    password_len: usize,
    out: *mut u8,
    len: usize,
) -> i32 {
    guarded(ERR_PANIC, || {
        let (Some(seed), Some(password)) = (unsafe { seed_of(seed) }, unsafe {
            bytes(password, password_len)
        }) else {
            return ERR_ARGUMENT;
        };
        let seed = zeroize::Zeroizing::new(seed);
        if out.is_null() || len < im_backup::file::FILE_LEN {
            return ERR_ARGUMENT;
        }
        match im_backup::file::export(&seed, password, im_backup::file::Params::DEFAULT, entropy) {
            Ok(file) => {
                unsafe { ptr::copy_nonoverlapping(file.as_ptr(), out, file.len()) };
                file.len() as i32
            }
            Err(error) => backup_code(error),
        }
    })
}

/// Reads a backup file and writes the seed. A wrong password and a damaged
/// file both give IM_ERR_CLOSED.
#[no_mangle]
pub unsafe extern "C" fn im_backup_file_import(
    file: *const u8,
    file_len: usize,
    password: *const u8,
    password_len: usize,
    seed_out: *mut u8,
) -> i32 {
    guarded(ERR_PANIC, || {
        let (Some(file), Some(password)) = (unsafe { bytes(file, file_len) }, unsafe {
            bytes(password, password_len)
        }) else {
            return ERR_ARGUMENT;
        };
        if seed_out.is_null() {
            return ERR_ARGUMENT;
        }
        match im_backup::file::import(file, password) {
            Ok(seed) => {
                unsafe { ptr::copy_nonoverlapping(seed.as_ptr(), seed_out, 32) };
                32
            }
            Err(error) => backup_code(error),
        }
    })
}

/// Splits the seed into `count` shares, any `threshold` of which restore it.
/// Share `i` is written at `out + i * IM_BACKUP_SHARE_LEN`.
#[no_mangle]
pub unsafe extern "C" fn im_backup_shares_split(
    seed: *const u8,
    threshold: u32,
    count: u32,
    out: *mut u8,
    len: usize,
) -> i32 {
    guarded(ERR_PANIC, || {
        let Some(seed) = (unsafe { seed_of(seed) }) else {
            return ERR_ARGUMENT;
        };
        let seed = zeroize::Zeroizing::new(seed);
        let (Ok(threshold), Ok(count)) = (u8::try_from(threshold), u8::try_from(count)) else {
            return ERR_ARGUMENT;
        };
        let each = im_backup::shares::TEXT_LEN;
        if out.is_null() || len < usize::from(count) * each {
            return ERR_ARGUMENT;
        }
        match im_backup::shares::split(&seed, threshold, count, entropy) {
            Ok(shares) => {
                for (i, share) in shares.iter().enumerate() {
                    let text = share.encode();
                    unsafe { ptr::copy_nonoverlapping(text.as_ptr(), out.add(i * each), each) };
                }
                i32::from(count)
            }
            Err(error) => backup_code(error),
        }
    })
}

/// Combines shares written back to back, `IM_BACKUP_SHARE_LEN` octets each.
#[no_mangle]
pub unsafe extern "C" fn im_backup_shares_combine(
    shares: *const u8,
    len: usize,
    seed_out: *mut u8,
) -> i32 {
    guarded(ERR_PANIC, || {
        let each = im_backup::shares::TEXT_LEN;
        let Some(text) = (unsafe { bytes(shares, len) }) else {
            return ERR_ARGUMENT;
        };
        if seed_out.is_null() || len == 0 || !len.is_multiple_of(each) || len / each > 255 {
            return ERR_ARGUMENT;
        }
        let mut parsed = Vec::new();
        for chunk in text.chunks(each) {
            match im_backup::shares::Share::decode(chunk) {
                Ok(share) => parsed.push(share),
                Err(error) => return backup_code(error),
            }
        }
        match im_backup::shares::combine(&parsed) {
            Ok(seed) => {
                unsafe { ptr::copy_nonoverlapping(seed.as_ptr(), seed_out, 32) };
                32
            }
            Err(error) => backup_code(error),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const IM_ROUTE_FORWARD: u32 = ROUTE_FORWARD;
    const IM_ROUTE_GATEWAY: u32 = ROUTE_GATEWAY;

    struct Handle(*mut ImNode);
    unsafe impl Send for Handle {}

    fn empty() -> ImEvent {
        ImEvent {
            kind: 0,
            channel: 0,
            peer: [0; PEER_ID_LEN],
            service: [0; SERVICE_LEN],
            mode: 0,
            reason: 0,
            data_len: 0,
        }
    }

    #[test]
    fn lengths_over_the_limit_are_refused_before_any_slice_is_made() {
        unsafe {
            let byte = 0u8;
            assert!(bytes(&byte, MAX_BUFFER + 1).is_none());
            assert!(bytes(&byte, 1).is_some());
            assert_eq!(
                im_channel_receive(ptr::null_mut(), 1, &mut 0u8, MAX_BUFFER + 1),
                i64::from(ERR_ARGUMENT)
            );
        }
    }

    #[test]
    fn events_that_do_not_fit_stay_queued() {
        unsafe {
            let (mut server, mut client) = (ptr::null_mut(), ptr::null_mut());
            assert_eq!(im_node_new([1u8; 32].as_ptr(), 32, &mut server), OK);
            assert_eq!(im_node_new([2u8; 32].as_ptr(), 32, &mut client), OK);
            let mut port = 0u16;
            assert_eq!(im_node_listen(server, c"svc".as_ptr()), OK);
            assert_eq!(
                im_node_serve_udp(server, c"127.0.0.1:0".as_ptr(), 4, &mut port),
                OK
            );
            let mut id = [0u8; PEER_ID_LEN];
            assert_eq!(
                im_node_peer_id(server, id.as_mut_ptr(), id.len()),
                PEER_ID_LEN as i32
            );
            let (s, c) = (Handle(server), Handle(client));
            let address = std::ffi::CString::new(format!("127.0.0.1:{port}")).unwrap();
            let pump = std::thread::spawn(move || {
                let s = s;
                let mut events = [empty()];
                let mut seen = Vec::new();
                for _ in 0..600 {
                    // One slot at a time: nothing may be lost.
                    let n = im_node_poll(s.0, 5, events.as_mut_ptr(), 1);
                    if n == 1 && events[0].kind == 1 {
                        seen.push(events[0].channel);
                    }
                    if seen.len() == 3 {
                        break;
                    }
                }
                (s, seen)
            });
            assert_eq!(im_node_connect_udp(c.0, address.as_ptr(), 3000), OK);
            for _ in 0..3 {
                let mut channel = 0u64;
                assert_eq!(
                    im_channel_open(c.0, id.as_ptr(), c"svc".as_ptr(), 1, &mut channel),
                    OK
                );
            }
            let mut events = [empty()];
            for _ in 0..100 {
                im_node_poll(c.0, 5, events.as_mut_ptr(), 1);
            }
            let (s, seen) = pump.join().unwrap();
            assert_eq!(seen.len(), 3, "{seen:?}");
            im_node_free(c.0);
            im_node_free(s.0);
        }
    }

    #[test]
    fn services_are_offered_and_listed_through_the_abi() {
        unsafe {
            let mut node = ptr::null_mut();
            assert_eq!(im_node_new([5u8; 32].as_ptr(), 32, &mut node), OK);
            let mut out = [0u8; 40];
            assert_eq!(im_node_offer_services(node, ptr::null()), ERR_ARGUMENT);
            assert_eq!(
                im_node_offer_services(node, c"a\nb\nc\nd\ne".as_ptr()),
                ERR_ARGUMENT
            );
            assert_eq!(
                im_node_providers(node, ptr::null(), out.as_mut_ptr(), out.len()),
                ERR_ARGUMENT
            );
            // Without routing there is nothing to publish and nobody to list.
            assert_ne!(im_node_offer_services(node, c"chain/1".as_ptr()), OK);
            assert_eq!(
                im_node_providers(node, c"chain/1".as_ptr(), out.as_mut_ptr(), out.len()),
                0
            );
            assert_eq!(im_node_enable_routing(node, IM_ROUTE_FORWARD), OK);
            assert_eq!(
                im_node_offer_services(node, c"chain/1\nchat/1".as_ptr()),
                OK
            );
            assert_eq!(im_node_offer_services(node, c"".as_ptr()), OK);
            // A node does not list itself.
            assert_eq!(
                im_node_providers(node, c"chain/1".as_ptr(), out.as_mut_ptr(), out.len()),
                0
            );
            im_node_free(node);
        }
    }

    #[test]
    fn topics_are_checked_through_the_abi() {
        unsafe {
            let mut node = ptr::null_mut();
            assert_eq!(im_node_new([6u8; 32].as_ptr(), 32, &mut node), OK);
            assert_eq!(im_node_subscribe(node, ptr::null()), ERR_ARGUMENT);
            assert_eq!(
                im_node_publish(node, c"t".as_ptr(), ptr::null(), 1),
                ERR_ARGUMENT
            );
            assert_eq!(im_node_subscribe(node, c"t".as_ptr()), ERR_STATE);
            assert_eq!(im_node_enable_routing(node, IM_ROUTE_FORWARD), OK);
            assert_eq!(im_node_subscribe(node, c"t\nu".as_ptr()), OK);
            let big = [0u8; 41];
            assert_eq!(
                im_node_publish(node, c"t".as_ptr(), big.as_ptr(), big.len()),
                ERR_TOO_LARGE
            );
            // No neighbour yet: nothing to send to.
            assert_ne!(im_node_publish(node, c"t".as_ptr(), big.as_ptr(), 8), OK);
            im_node_free(node);
        }
    }

    #[test]
    fn a_socks_request_reaches_the_gateway_through_the_abi() {
        use std::io::{Read, Write};
        unsafe {
            let (mut gate, mut user) = (ptr::null_mut(), ptr::null_mut());
            assert_eq!(im_node_new([3u8; 32].as_ptr(), 32, &mut gate), OK);
            assert_eq!(im_node_new([4u8; 32].as_ptr(), 32, &mut user), OK);
            let mut port = 0u16;
            assert_eq!(
                im_node_serve_udp(gate, c"127.0.0.1:0".as_ptr(), 4, &mut port),
                OK
            );
            assert_eq!(
                im_node_enable_routing(gate, IM_ROUTE_FORWARD | IM_ROUTE_GATEWAY),
                OK
            );
            assert_eq!(im_node_accept_routed(gate), OK);
            assert_eq!(im_node_gateway_start(gate), OK);
            assert_eq!(im_node_gateway_start(gate), ERR_STATE);
            assert_eq!(im_node_enable_routing(user, IM_ROUTE_FORWARD), OK);
            let mut socks_port = 0u16;
            assert_eq!(
                im_node_socks_start(user, c"127.0.0.1:0".as_ptr(), &mut socks_port),
                OK
            );
            let address = std::ffi::CString::new(format!("127.0.0.1:{port}")).unwrap();
            let (g, u) = (Handle(gate), Handle(user));
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let run = |handle: Handle, stop: std::sync::Arc<std::sync::atomic::AtomicBool>| {
                std::thread::spawn(move || {
                    let handle = handle;
                    let mut events = [empty(), empty(), empty(), empty()];
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        im_node_poll(handle.0, 5, events.as_mut_ptr(), 4);
                    }
                    handle
                })
            };
            let gate_thread = run(g, stop.clone());
            assert_eq!(im_node_connect_udp(u.0, address.as_ptr(), 3000), OK);
            let user_thread = run(u, stop.clone());
            // The proxy answers once a gateway was found, a session opened
            // and the gateway judged the request. Loopback is not allowed.
            let mut reply = [0u8; 12];
            let mut code = None;
            for _ in 0..40 {
                let mut stream = std::net::TcpStream::connect(("127.0.0.1", socks_port)).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_millis(1500)))
                    .unwrap();
                stream.write_all(&[5, 1, 0]).unwrap();
                let mut method = [0u8; 2];
                stream.read_exact(&mut method).unwrap();
                stream
                    .write_all(&[5, 1, 0, 1, 127, 0, 0, 1, 0x1F, 0x90])
                    .unwrap();
                if stream.read_exact(&mut reply[..10]).is_ok() {
                    // 3 means no gateway yet; keep trying until one answers.
                    if reply[1] != 3 {
                        code = Some(reply[1]);
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let (g, u) = (gate_thread.join().unwrap(), user_thread.join().unwrap());
            assert_eq!(code, Some(2), "connection not allowed expected");
            im_node_free(u.0);
            im_node_free(g.0);
        }
    }

    #[test]
    fn trust_and_backup_round_trip() {
        unsafe {
            let mut node = ptr::null_mut();
            assert_eq!(im_node_new([1u8; 32].as_ptr(), 32, &mut node), OK);
            let mut other = ptr::null_mut();
            assert_eq!(im_node_new([2u8; 32].as_ptr(), 32, &mut other), OK);
            let mut peer = [0u8; PEER_ID_LEN];
            assert_eq!(
                im_node_peer_id(other, peer.as_mut_ptr(), peer.len()),
                PEER_ID_LEN as i32
            );
            assert_eq!(im_trust_caps(node, peer.as_ptr()), 0);
            assert_eq!(im_trust_verify(node, peer.as_ptr(), 4), OK);
            assert_eq!(im_trust_caps(node, peer.as_ptr()), 4);
            assert_eq!(im_trust_verify(node, peer.as_ptr(), 99), ERR_ARGUMENT);
            assert_eq!(im_trust_block(node, peer.as_ptr()), OK);
            assert_eq!(im_trust_caps(node, peer.as_ptr()), 0);
            assert_eq!(im_trust_verify(node, peer.as_ptr(), 1), ERR_STATE);
            assert_eq!(im_trust_forget(node, peer.as_ptr()), 1);
            assert_eq!(im_trust_forget(node, peer.as_ptr()), 0);
            im_node_free(node);
            im_node_free(other);

            let seed = [7u8; 32];
            let mut code = [0u8; 64];
            assert_eq!(
                im_backup_code_encode(seed.as_ptr(), code.as_mut_ptr(), code.len()),
                64
            );
            let mut back = [0u8; 32];
            assert_eq!(
                im_backup_code_decode(code.as_ptr(), code.len(), back.as_mut_ptr()),
                32
            );
            assert_eq!(back, seed);
            code[3] = if code[3] == b'a' { b'b' } else { b'a' };
            assert_eq!(
                im_backup_code_decode(code.as_ptr(), code.len(), back.as_mut_ptr()),
                ERR_CLOSED
            );

            let mut file = vec![0u8; im_backup::file::FILE_LEN];
            let pw = b"correct horse";
            assert_eq!(
                im_backup_file_export(
                    seed.as_ptr(),
                    pw.as_ptr(),
                    pw.len(),
                    file.as_mut_ptr(),
                    file.len()
                ),
                file.len() as i32
            );
            let mut back = [0u8; 32];
            assert_eq!(
                im_backup_file_import(
                    file.as_ptr(),
                    file.len(),
                    pw.as_ptr(),
                    pw.len(),
                    back.as_mut_ptr()
                ),
                32
            );
            assert_eq!(back, seed);
            assert_eq!(
                im_backup_file_import(
                    file.as_ptr(),
                    file.len(),
                    b"wrong".as_ptr(),
                    5,
                    back.as_mut_ptr()
                ),
                ERR_CLOSED
            );

            let each = im_backup::shares::TEXT_LEN;
            let mut shares = vec![0u8; 5 * each];
            assert_eq!(
                im_backup_shares_split(seed.as_ptr(), 3, 5, shares.as_mut_ptr(), shares.len()),
                5
            );
            let mut picked = Vec::new();
            for i in [4usize, 0, 2] {
                picked.extend_from_slice(&shares[i * each..(i + 1) * each]);
            }
            let mut back = [0u8; 32];
            assert_eq!(
                im_backup_shares_combine(picked.as_ptr(), picked.len(), back.as_mut_ptr()),
                32
            );
            assert_eq!(back, seed);
            assert!(im_backup_shares_combine(picked.as_ptr(), each * 2, back.as_mut_ptr()) < 0);
        }
    }

    #[test]
    fn the_simple_mode_works_through_the_abi() {
        use std::ffi::CString;
        unsafe {
            let version = CStr::from_ptr(im_version()).to_str().unwrap();
            assert_eq!(version, env!("CARGO_PKG_VERSION"));
            let mut node = ptr::null_mut();
            assert_eq!(
                im_easy_new([1u8; 32].as_ptr(), 32, ptr::null(), 0, &mut node),
                OK
            );
            assert_eq!(im_easy_status(node), 0);
            assert_eq!(im_easy_settings(node), 3);
            let mut address = [0u8; 128];
            let n = im_easy_address(node, address.as_mut_ptr(), address.len());
            assert_eq!(n, 62);
            assert!(address[..n as usize].ends_with(b".indie"));

            let mut other = ptr::null_mut();
            assert_eq!(
                im_easy_new([2u8; 32].as_ptr(), 32, ptr::null(), 0, &mut other),
                OK
            );
            let mut other_address = [0u8; 128];
            let m = im_easy_address(other, other_address.as_mut_ptr(), other_address.len());
            let other_text = CString::new(&other_address[..m as usize]).unwrap();
            let label = CString::new("Berit").unwrap();
            assert_eq!(
                im_easy_add_contact(node, other_text.as_ptr(), label.as_ptr()),
                OK
            );
            assert_eq!(
                im_easy_add_contact(node, c"nonsense".as_ptr(), label.as_ptr()),
                ERR_ARGUMENT
            );
            assert_eq!(im_easy_contact_count(node), 1);

            let (mut a, mut l) = ([0u8; 128], [0u8; 64]);
            let (mut a_len, mut l_len, mut flags) = (a.len(), l.len(), 0u32);
            assert_eq!(
                im_easy_contact(
                    node,
                    0,
                    a.as_mut_ptr(),
                    &mut a_len,
                    l.as_mut_ptr(),
                    &mut l_len,
                    &mut flags
                ),
                OK
            );
            assert_eq!(&a[..a_len], &other_address[..m as usize]);
            assert_eq!(&l[..l_len], b"Berit");
            assert_eq!(flags, 0);
            let mut tiny = 2usize;
            assert_eq!(
                im_easy_contact(
                    node,
                    0,
                    a.as_mut_ptr(),
                    &mut tiny,
                    l.as_mut_ptr(),
                    &mut l_len,
                    &mut flags
                ),
                ERR_TOO_LARGE
            );
            assert_eq!(
                im_easy_contact(
                    node,
                    5,
                    a.as_mut_ptr(),
                    &mut a_len,
                    l.as_mut_ptr(),
                    &mut l_len,
                    &mut flags
                ),
                ERR_NO_PEER
            );

            assert_eq!(im_easy_backup_due(node, 0), 1);
            assert_eq!(im_easy_backup_shown(node, 1000), OK);
            assert_eq!(im_easy_backup_due(node, 2000), 0);
            assert_eq!(im_easy_set_settings(node, 5), OK);
            assert_eq!(im_easy_settings(node), 5);
            assert_eq!(im_easy_set_settings(node, 4), OK);
            assert_eq!(im_easy_settings(node), 4);
            assert_eq!(im_easy_set_settings(node, 5), OK);

            let size = im_easy_save(node, ptr::null_mut(), 0);
            assert!(size > 0);
            let mut state = vec![0u8; size as usize];
            assert_eq!(im_easy_save(node, state.as_mut_ptr(), state.len()), size);
            assert_eq!(im_easy_save(node, state.as_mut_ptr(), 3), ERR_TOO_LARGE);
            im_node_free(node);

            let mut again = ptr::null_mut();
            assert_eq!(
                im_easy_new(
                    [1u8; 32].as_ptr(),
                    32,
                    state.as_ptr(),
                    state.len(),
                    &mut again
                ),
                OK
            );
            assert_eq!(im_easy_contact_count(again), 1);
            assert_eq!(im_easy_settings(again), 5);
            assert_eq!(im_easy_backup_due(again, 2000), 0);
            assert_eq!(im_easy_block(again, other_text.as_ptr()), OK);
            assert_eq!(
                im_easy_add_contact(again, other_text.as_ptr(), label.as_ptr()),
                ERR_STATE
            );
            assert_eq!(im_easy_unblock(again, other_text.as_ptr()), 1);
            assert_eq!(im_easy_remove_contact(again, other_text.as_ptr()), 0);
            state[0] = b'X';
            let mut bad = ptr::null_mut();
            assert_eq!(
                im_easy_new(
                    [1u8; 32].as_ptr(),
                    32,
                    state.as_ptr(),
                    state.len(),
                    &mut bad
                ),
                ERR_ARGUMENT
            );
            assert!(bad.is_null());
            im_node_free(again);
            im_node_free(other);
        }
    }

    #[test]
    fn invalid_arguments_are_refused_without_a_crash() {
        unsafe {
            let mut node = ptr::null_mut();
            assert_eq!(im_node_new(ptr::null(), 32, &mut node), ERR_ARGUMENT);
            assert_eq!(im_node_new([1u8; 32].as_ptr(), 31, &mut node), ERR_ARGUMENT);
            assert_eq!(
                im_node_new([1u8; 32].as_ptr(), 32, ptr::null_mut()),
                ERR_ARGUMENT
            );
            assert_eq!(im_node_new([1u8; 32].as_ptr(), 32, &mut node), OK);
            let mut id = [0u8; PEER_ID_LEN];
            assert_eq!(im_node_peer_id(node, id.as_mut_ptr(), 10), ERR_ARGUMENT);
            assert_eq!(
                im_node_peer_id(node, id.as_mut_ptr(), id.len()),
                PEER_ID_LEN as i32
            );
            assert_eq!(im_node_listen(node, ptr::null()), ERR_ARGUMENT);
            assert_eq!(im_node_poll(node, 0, ptr::null_mut(), 4), ERR_ARGUMENT);
            let mut out = 0u64;
            assert_eq!(
                im_channel_open(
                    node,
                    [0u8; PEER_ID_LEN].as_ptr(),
                    c"x".as_ptr(),
                    1,
                    &mut out
                ),
                ERR_ARGUMENT
            );
            assert_eq!(
                im_channel_open(node, id.as_ptr(), c"x".as_ptr(), 7, &mut out),
                ERR_ARGUMENT
            );
            assert_eq!(im_channel_accept(node, 99), ERR_NO_CHANNEL);
            assert_eq!(im_channel_reject(node, 99, 9), ERR_ARGUMENT);
            let mut datagram = [0u8; 4];
            assert_eq!(
                im_node_datagram_read(node, datagram.as_mut_ptr(), datagram.len()),
                ERR_WOULD_BLOCK
            );
            assert_eq!(
                im_node_connect_tcp(node, c"not an address".as_ptr(), 10),
                ERR_ARGUMENT
            );
            assert_eq!(im_abi_version(), 1);
            im_node_free(node);
            im_node_free(ptr::null_mut());
        }
    }
}
