//! C ABI version 1 of the IndieMesh node interface (IM-0037 section 7).
//! The header is `include/indiemesh.h`.

#![allow(clippy::missing_safety_doc)]

use im_app::{
    gateway::{client::Client, Config as GatewayConfig, Gateway},
    socks::{Config as SocksConfig, Proxy},
    ChannelId, Config, DestId, Error, Event, Mode, Node, RouterConfig, ServiceId,
};
use im_core::{
    identity::{IdentityKey, PeerId},
    trust::TrustStore,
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

struct Inner {
    node: Node,
    next_channel: u64,
    by_handle: HashMap<u64, ChannelId>,
    by_channel: HashMap<ChannelId, u64>,
    datagrams: VecDeque<Vec<u8>>,
    /// Events the caller's buffer had no room for yet.
    pending: VecDeque<Event>,
    started: Instant,
    gateway: Option<Gateway>,
    socks: Option<Socks>,
    /// Local trust: empty, so the gateway client uses announced gateways.
    store: TrustStore<64>,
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
        Error::WrongState | Error::Unreliable | Error::RoutingOff => ERR_STATE,
        Error::TooLarge | Error::BufferTooSmall | Error::EmptyMessage => ERR_TOO_LARGE,
        Error::InvalidConfig | Error::DuplicatePeer | Error::SelfConnection => ERR_ARGUMENT,
        Error::NotSent => ERR_WOULD_BLOCK,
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

unsafe fn bytes<'a>(data: *const u8, len: usize) -> Option<&'a [u8]> {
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
        let Ok(node) = Node::new(identity, Config::default()) else {
            return ERR_ARGUMENT;
        };
        let local = node.peer_id();
        let handle = Box::new(ImNode {
            inner: Mutex::new(Inner {
                node,
                next_channel: 0,
                by_handle: HashMap::new(),
                by_channel: HashMap::new(),
                datagrams: VecDeque::new(),
                pending: VecDeque::new(),
                started: Instant::now(),
                gateway: None,
                socks: None,
                store: TrustStore::new(local),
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
        let id = inner.node.peer_id();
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
        match inner.node.connect_tcp(stream, None, timeout) {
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
            .node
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
            .node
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
        match inner.node.accept_tcp(stream, |_| true, timeout) {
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
        match inner.node.listen(ServiceId::from_name(name)) {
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
            .node
            .poll(Duration::from_millis(u64::from(timeout_ms)));
        let now_ms = inner.started.elapsed().as_millis() as u64;
        let Inner {
            node,
            gateway,
            socks,
            store,
            ..
        } = &mut *inner;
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
        match inner.node.open(peer, ServiceId::from_name(name), mode) {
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
        Ok(id) => inner.node.accept(id).map_or_else(|e| code(&e), |()| OK),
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
            let result = inner.node.reject(id, reason);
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
        Ok(id) => match inner.node.send(id, data) {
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
    if out.is_null() || len == 0 {
        return i64::from(ERR_ARGUMENT);
    }
    let buffer = unsafe { slice::from_raw_parts_mut(out, len) };
    with(node, |inner| match inner.channel(channel) {
        Ok(id) => match inner.node.receive(id, buffer) {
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
        Ok(id) => inner.node.finish(id).map_or_else(|e| code(&e), |()| OK),
        Err(error) => error,
    })
}

#[no_mangle]
pub unsafe extern "C" fn im_channel_reset(node: *mut ImNode, channel: u64) -> i32 {
    with(node, |inner| match inner.channel(channel) {
        Ok(id) => {
            let result = inner.node.reset(id);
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
            .node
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
            .node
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
            .node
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
        let id = inner.node.dest_id();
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
    with(node, |inner| i32::from(inner.node.has_route(&dest)))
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
            .node
            .connect_routed(dest, None)
            .map_or_else(|e| code(&e), |()| OK)
    })
}

/// Accepts end-to-end sessions from any identity.
#[no_mangle]
pub unsafe extern "C" fn im_node_accept_routed(node: *mut ImNode) -> i32 {
    with(node, |inner| {
        inner.node.accept_routed(|_| true);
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
            .node
            .send_routed(&dest, data)
            .map_or_else(|e| code(&e), |()| OK)
    })
}

/// Offers the node as an application gateway (IM-0041) with the default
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
