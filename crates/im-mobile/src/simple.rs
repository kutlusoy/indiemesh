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
