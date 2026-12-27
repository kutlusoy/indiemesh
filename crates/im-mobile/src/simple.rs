//! The simple mode for the Android app (IM-Clients: android step 2): the same one line
//! commands as the desktop daemon (IM-Clients: control channel), called as functions. The app
//! holds no state logic; this module owns the node, the files and the
//! network glue.

use im_desktop::net::{Net, DEFAULT_PORT};
use im_simple::{command, model::App, store::Store, text::Lang};
use std::{net::Ipv4Addr, path::Path, sync::Mutex, time::Duration};

struct State {
    app: App,
    net: Net,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static KEY: Mutex<Option<[u8; 32]>> = Mutex::new(None);

/// The key the host seals the identity with (on Android wrapped by the
/// Keystore). Set it before `open` and `restore`; without it the identity is
/// kept in a plain file.
pub fn set_key(key: [u8; 32]) {
    *KEY.lock().unwrap_or_else(|e| e.into_inner()) = Some(key);
}

fn store(dir: &Path) -> std::io::Result<Store> {
    match *KEY.lock().unwrap_or_else(|e| e.into_inner()) {
        Some(key) => Store::with_key(dir, key),
        None => Store::for_user(dir),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    NotOpen,
    AlreadyOpen,
    Failed,
    TooLong,
}

fn lock() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Opens the node in the data folder `dir` and starts its network side.
pub fn open(dir: &Path, locale: &str) -> Result<(), Error> {
    let mut state = lock();
    if state.is_some() {
        return Err(Error::AlreadyOpen);
    }
    let store = store(dir).map_err(|_| Error::Failed)?;
    let mut app = App::open(store, Lang::from_locale(locale)).map_err(|_| Error::Failed)?;
    let mut net = Net::start(
        dir,
        &mut app,
        Ipv4Addr::UNSPECIFIED.into(),
        Some(DEFAULT_PORT),
    )
    .map_err(|_| Error::Failed)?;
    if let Some(key) = *KEY.lock().unwrap_or_else(|e| e.into_inner()) {
        net.use_secret_vault(Box::new(im_simple::vault::Sealed::named(
            dir,
            key,
            "update.sealed",
            b"IndieMesh/update-secret/v1",
        )));
    }
    *state = Some(State { app, net });
    Ok(())
}

/// Restores the account of a recovery code into the data folder `dir`; the
/// node must not be open. The answer is a note line as for `request`.
pub fn restore(dir: &Path, code: &str) -> Result<String, Error> {
    if lock().is_some() {
        return Err(Error::AlreadyOpen);
    }
    let store = store(dir).map_err(|_| Error::Failed)?;
    Ok(command::note_line(&App::restore(&store, code)))
}

/// One request line `command TAB argument TAB ...`; the answer is the text
/// of IM-Clients: control channel.
pub fn request(line: &str) -> Result<String, Error> {
    let mut state = lock();
    let State { app, net } = state.as_mut().ok_or(Error::NotOpen)?;
    if line.contains(['\n', '\r']) {
        return Err(Error::Failed);
    }
    let mut fields = line.split('\t');
    let name = fields.next().unwrap_or_default();
    let args: Vec<&str> = fields.collect();
    let mut quit = false;
    Ok(command::run(app, net, name, &args, &mut quit))
}

/// Lets the node work for at most `budget`.
pub fn tick(budget: Duration) -> Result<(), Error> {
    let mut state = lock();
    let State { app, net } = state.as_mut().ok_or(Error::NotOpen)?;
    let events = app.tick(budget);
    net.step(app);
    net.bridge(app, &events);
    Ok(())
}

/// The node is one per process, so tests that open it take turns.
#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

pub fn close() {
    *lock() = None;
    for (_, ends) in channels().drain(..) {
        ends.close();
    }
}

/// Connections of a carrier the platform runs, by number (IM-Radio: direct links without a
/// router). The platform pushes and pulls frames; the node sees one radio port for each.
static CHANNELS: Mutex<Vec<(u32, im_radio::channel::Ends)>> = Mutex::new(Vec::new());
static NEXT_CHANNEL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

fn channels() -> std::sync::MutexGuard<'static, Vec<(u32, im_radio::channel::Ends)>> {
    CHANNELS.lock().unwrap_or_else(|e| e.into_inner())
}

fn channel(id: u32) -> Option<im_radio::channel::Ends> {
    channels()
        .iter()
        .find(|(i, _)| *i == id)
        .map(|(_, e)| e.clone())
}

/// Smallest and largest frame of a BLE connection: the default ATT payload, and what a
/// negotiated MTU can carry.
pub const BLE_MIN_MTU: u16 = 20;
pub const BLE_MAX_MTU: u16 = 244;

/// A BLE GATT connection came up with `mtu` octets of payload per write or notification.
/// Answers its number. After an MTU change the platform closes the connection and opens it again.
pub fn ble_open(mtu: u16) -> Result<u32, Error> {
    let mut state = lock();
    let State { net, .. } = state.as_mut().ok_or(Error::NotOpen)?;
    let mut all = channels();
    all.retain(|(_, e)| !e.is_closed());
    let info = im_radio::Info {
        class: im_radio::BLE,
        mtu: mtu.clamp(BLE_MIN_MTU, BLE_MAX_MTU),
        budget: u32::MAX,
        cost: BLE_COST,
    };
    let (port, ends) = im_radio::channel::open(info);
    if !net.attach_connection(im_app::LinkKind::Ble, Box::new(port)) {
        return Err(Error::Failed);
    }
    let id = NEXT_CHANNEL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    all.push((id, ends));
    Ok(id)
}

/// A hop over BLE costs more than over IP and about as much as ESP-NOW.
const BLE_COST: u16 = 300;

/// A frame that arrived on connection `id`. `false` when it was dropped.
pub fn ble_push(id: u32, frame: &[u8]) -> bool {
    channel(id).is_some_and(|e| e.push(frame))
}

/// The next frame to send on connection `id`, empty when none waits.
pub fn ble_pull(id: u32) -> Option<Vec<u8>> {
    channel(id).map(|e| e.pull().unwrap_or_default())
}

/// The connection `id` ended.
pub fn ble_close(id: u32) {
    let mut all = channels();
    if let Some(at) = all.iter().position(|(i, _)| *i == id) {
        all.remove(at).1.close();
    }
}

/// A stream of a direct IP carrier (Wi-Fi Aware). The node owns the descriptor from here on, also
/// when the handshake fails; the platform must have detached it from its own object.
#[cfg(unix)]
pub fn direct_attach(fd: i32, initiator: bool) -> Result<(), Error> {
    use std::os::fd::FromRawFd;
    if fd < 0 {
        return Err(Error::Failed);
    }
    // SAFETY: the caller hands over a descriptor it no longer owns.
    let stream = unsafe { std::net::TcpStream::from_raw_fd(fd) };
    let mut state = lock();
    let State { app, net } = state.as_mut().ok_or(Error::NotOpen)?;
    net.attach_direct(app, stream, initiator)
        .map(|_| ())
        .map_err(|_| Error::Failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_ask_tick_and_close() {
        let _turn = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("im-mobile-simple-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(request("version"), Err(Error::NotOpen));
        open(&dir, "de").unwrap();
        assert_eq!(open(&dir, "de"), Err(Error::AlreadyOpen));
        let version = request("version").unwrap();
        assert!(version.starts_with("ok\t"), "{version}");
        let home = request("home").unwrap();
        assert!(
            home.starts_with("ok\n") || home.starts_with("ok\t"),
            "{home}"
        );
        assert!(request("home\nversion").is_err());
        tick(Duration::from_millis(5)).unwrap();
        assert!(request("nonsense").unwrap().starts_with("err"));
        close();
        assert_eq!(tick(Duration::from_millis(1)), Err(Error::NotOpen));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
