//! The screens of IM-Clients: simple mode as a state machine over `Easy`. No
//! window code: the window draws `Home` and friends and calls the actions.
//! Every action answers with a `Note` that names a text key, so all words
//! come from the catalogue.

use crate::{
    store::{RestoreError, Store},
    text::{Lang, Text},
};
use im_app::easy::{Contact, Easy, EasyError, Settings, Status};
use std::{
    io,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Screen {
    Welcome,
    Home,
    AddContact,
    Backup,
    Restore,
    Settings,
}

/// What an action tells the user: a text key and its arguments.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Note {
    pub ok: bool,
    pub key: &'static str,
    pub args: Vec<(&'static str, String)>,
}

impl Note {
    pub fn success(key: &'static str) -> Self {
        Self::ok(key)
    }

    pub fn failure(key: &'static str) -> Self {
        Self::error(key)
    }

    fn ok(key: &'static str) -> Self {
        Self {
            ok: true,
            key,
            args: Vec::new(),
        }
    }

    fn error(key: &'static str) -> Self {
        Self {
            ok: false,
            key,
            args: Vec::new(),
        }
    }

    fn with(mut self, name: &'static str, value: &str) -> Self {
        self.args.push((name, value.to_owned()));
        self
    }
}

fn error_note(error: &EasyError) -> Note {
    Note::error(match error {
        EasyError::Address(_) => "simple.error.address",
        EasyError::OwnAddress => "simple.error.own_address",
        EasyError::Label => "simple.error.name",
        EasyError::ContactLimit => "simple.error.full",
        EasyError::Blocked => "simple.error.blocked",
        EasyError::Short => "simple.error.short",
        EasyError::NotContact => "simple.error.not_contact",
        EasyError::Chat(_) => "simple.error.chat",
        EasyError::Request(_) => "simple.error.request",
        EasyError::NoRequest => "simple.error.no_request",
        EasyError::File(_) => "simple.error.file",
        EasyError::Room(im_app::room::RoomError::Invite) => "simple.error.invite",
        EasyError::Room(im_app::room::RoomError::Ended) => "simple.error.room_ended",
        EasyError::Room(_) => "simple.error.room",
        EasyError::State(_) | EasyError::Node(_) => "simple.error.retry",
    })
}

/// One line of the contact list.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row {
    pub name: String,
    pub address: String,
    pub blocked: bool,
    pub online: bool,
    pub repair: bool,
    pub muted: bool,
    /// Seconds since 1970 when the contact was last connected, if it is not now.
    pub last_seen: Option<u64>,
}

/// Everything the home screen shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Home {
    pub status_key: &'static str,
    pub my_address: String,
    pub my_nick: String,
    pub my_short: String,
    pub contacts: Vec<Row>,
    pub offer_backup: bool,
}

pub struct App {
    store: Store,
    easy: Easy,
    text: Text,
    screen: Screen,
    first_start: bool,
    /// Set while the secret store did not take the secrets: when to try again.
    secrets_retry: Option<std::time::Instant>,
    /// The announcement mark that is in the saved state (`Node::sequence_mark`).
    mark_saved: Option<u32>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl App {
    /// Opens the stored account, or makes one on the first start. A damaged
    /// state file is set aside and the app starts with empty settings.
    pub fn open(store: Store, lang: Lang) -> io::Result<Self> {
        let first_start = !store.has_identity();
        let identity = store.identity()?.key;
        let state = store.load_state()?;
        let easy = match state {
            Some(bytes) => match Easy::restore(identity, &bytes) {
                Ok(easy) => easy,
                Err(_) => {
                    let _ = std::fs::rename(
                        store.dir().join("state.bin"),
                        store.dir().join("state.bin.damaged"),
                    );
                    let again = store.identity()?.key;
                    Easy::start(again, Settings::default()).map_err(node_error)?
                }
            },
            None => Easy::start(identity, Settings::default()).map_err(node_error)?,
        };
        let mut easy = easy;
        // Contact secrets live in the secret store when there is one; a state file from before
        // holds them itself and is moved over by the save below.
        let moved = store.load_secrets()?;
        if let Some(record) = &moved {
            easy.load_secrets(record)
                .map_err(|_| io::Error::other("the shared secrets of the contacts are damaged"))?;
        } else if store.save_secrets(&easy.secrets()) {
            let _ = store.save_state(&easy.save_without_secrets());
        }
        easy.set_file_dir(store.dir().join("files"))
            .map_err(|_| io::Error::other("files"))?;
        Ok(Self {
            store,
            easy,
            text: Text::new(lang),
            screen: if first_start {
                Screen::Welcome
            } else {
                Screen::Home
            },
            first_start,
            secrets_retry: None,
            mark_saved: None,
        })
    }

    pub fn screen(&self) -> Screen {
        self.screen
    }

    pub fn go(&mut self, screen: Screen) {
        self.screen = screen;
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    pub fn set_lang(&mut self, lang: Lang) {
        self.text = Text::new(lang);
    }

    pub fn easy(&self) -> &Easy {
        &self.easy
    }

    /// The expert door (IM-Clients: simple mode).
    pub fn easy_mut(&mut self) -> &mut Easy {
        &mut self.easy
    }

    pub fn first_start(&self) -> bool {
        self.first_start
    }

    /// Leaves the welcome screen.
    pub fn start(&mut self) {
        self.screen = Screen::Home;
    }

    /// Lets the node work. Call it regularly from the window loop.
    pub fn tick(&mut self, budget: Duration) -> Vec<im_app::Event> {
        let events = self.easy.poll(budget);
        let changed = self.easy.chat_changed() | self.easy.secrets_changed();
        let retry = self
            .secrets_retry
            .is_some_and(|at| at.elapsed() >= Duration::from_secs(5));
        // The mark moves once in thousands of announcements; saving it then keeps a node whose
        // clock was reset from announcing below what its neighbours remember.
        let mark = self.easy.node().sequence_mark();
        let moved = self.mark_saved.is_some() && mark != self.mark_saved;
        if changed || retry || moved {
            self.persist();
        }
        self.mark_saved = mark;
        events
    }

    /// Saves the state when sessions renewed a shared secret since the last call.
    pub fn save_secrets(&mut self) {
        if self.easy.secrets_changed() {
            self.persist();
        }
    }

    pub fn chat_send(&mut self, address: &str, text: &str) -> Note {
        match self.easy.chat_send(address, text) {
            Ok(()) => {
                self.persist();
                Note::ok("simple.done")
            }
            Err(error) => error_note(&error),
        }
    }

    /// Sends the file at `path`; the name shown is the last part of the path.
    pub fn file_send(&mut self, address: &str, path: &str) -> Note {
        let path = std::path::Path::new(path);
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        match self.easy.file_send(address, name, path) {
            Ok(id) => {
                self.persist();
                Note::ok("simple.done").with("id", &id)
            }
            Err(error) => error_note(&error),
        }
    }

    /// Shares the file at `path` in a room with the members heard lately.
    pub fn room_file_send(&mut self, room: &str, path: &str) -> Note {
        let path = std::path::Path::new(path);
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        match self.easy.room_file_send(room, name, path) {
            Ok((id, count)) => {
                self.persist();
                Note::ok("simple.done")
                    .with("id", &id)
                    .with("members", &count.to_string())
            }
            Err(error) => error_note(&error),
        }
    }

    pub fn file_accept(&mut self, id: &str) -> Note {
        let result = self.easy.file_accept(id);
        self.file_note(result)
    }

    pub fn file_refuse(&mut self, id: &str) -> Note {
        let result = self.easy.file_refuse(id);
        self.file_note(result)
    }

    pub fn file_remove(&mut self, id: &str) -> Note {
        let result = self.easy.file_remove(id);
        self.file_note(result)
    }

    /// Copies a received file to `target`, which must not exist yet.
    pub fn file_save(&mut self, id: &str, target: &str) -> Note {
        let Some(from) = self.easy.file_path(id) else {
            return Note::error("simple.error.file");
        };
        let copied = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)
            .and_then(|mut out| std::io::copy(&mut std::fs::File::open(from)?, &mut out));
        match copied {
            Ok(_) => Note::ok("simple.done"),
            Err(_) => Note::error("simple.error.file"),
        }
    }

    fn file_note(&mut self, result: Result<(), EasyError>) -> Note {
        match result {
            Ok(()) => {
                self.persist();
                Note::ok("simple.done")
            }
            Err(error) => error_note(&error),
        }
    }

    pub fn set_caps(&mut self, address: &str, relay: bool, gateway: bool) -> Note {
        match self.easy.set_contact_caps(address, relay, gateway) {
            Ok(()) => {
                self.persist();
                Note::ok("simple.done")
            }
            Err(error) => error_note(&error),
        }
    }

    pub fn set_muted(&mut self, address: &str, on: bool) -> Note {
        match self.easy.set_muted(address, on) {
            Ok(()) => {
                self.persist();
                Note::ok("simple.done")
            }
            Err(error) => error_note(&error),
        }
    }

    pub fn chat_ping(&mut self, address: &str) -> Note {
        match self.easy.chat_ping(address) {
            Ok(()) => {
                self.persist();
                Note::ok("simple.done")
            }
            Err(EasyError::Chat(im_app::chat::ChatError::TooSoon)) => {
                Note::error("simple.error.ping")
            }
            Err(error) => error_note(&error),
        }
    }

    pub fn room_new(&mut self, name: &str, hours: &str) -> Note {
        let Ok(hours) = hours.parse::<u32>() else {
            return Note::error("simple.error.room");
        };
        match self.easy.room_new(name, hours) {
            Ok(link) => {
                self.persist();
                Note::ok("simple.done").with("invite", &link)
            }
            Err(error) => error_note(&error),
        }
    }

    pub fn room_join(&mut self, link: &str) -> Note {
        let result = self.easy.room_join(link);
        self.room_note(result)
    }

    pub fn room_leave(&mut self, id: &str) -> Note {
        let result = self.easy.room_leave(id);
        self.room_note(result)
    }

    pub fn room_send(&mut self, id: &str, text: &str) -> Note {
        let result = self.easy.room_send(id, text);
        self.room_note(result)
    }

    pub fn room_read(&mut self, id: &str) -> Note {
        let result = self.easy.room_read(id);
        self.room_note(result)
    }

    fn room_note(&mut self, result: Result<(), EasyError>) -> Note {
        match result {
            Ok(()) => {
                self.persist();
                Note::ok("simple.done")
            }
            Err(error) => error_note(&error),
        }
    }

    pub fn rename_contact(&mut self, address: &str, name: &str) -> Note {
        let result = self.easy.rename_contact(address, name);
        self.room_note(result)
    }

    pub fn chat_read(&mut self, address: &str) -> Note {
        match self.easy.chat_read(address) {
            Ok(()) => Note::ok("simple.done"),
            Err(error) => error_note(&error),
        }
    }

    pub fn chat_clear(&mut self, address: &str) -> Note {
        match self.easy.chat_clear(address) {
            Ok(()) => {
                self.persist();
                Note::ok("simple.done")
            }
            Err(error) => error_note(&error),
        }
    }

    /// Saves the state. The secrets of contacts go to the secret store when there is one; where
    /// that store already holds them it alone counts at the next start, so a failed write there is
    /// no save: the state file does not take them over, nothing is confirmed to a sender, and the
    /// write is tried again.
    fn persist(&mut self) {
        let in_vault = self.store.save_secrets(&self.easy.secrets());
        let pending = !in_vault && self.store.secrets_in_vault();
        let state = if in_vault || pending {
            self.easy.save_without_secrets()
        } else {
            self.easy.save()
        };
        let saved = self.store.save_state(&state).is_ok();
        if pending {
            self.secrets_retry = Some(std::time::Instant::now());
        } else {
            self.secrets_retry = None;
            if saved {
                self.easy.confirm_saved();
            }
        }
    }

    pub fn home(&self) -> Home {
        let status_key = match self.easy.status() {
            Status::NotConnected => "simple.status.not_connected",
            Status::Nearby => "simple.status.nearby",
            Status::Mesh => "simple.status.network",
            Status::MeshWithInternet => "simple.status.internet",
        };
        Home {
            status_key,
            my_address: self.easy.my_address(),
            my_nick: self.easy.nick().unwrap_or_default().to_owned(),
            my_short: self.easy.my_short(),
            contacts: self.easy.contacts().into_iter().map(row).collect(),
            offer_backup: self.easy.backup.due(now_ms()),
        }
    }

    pub fn add_contact(&mut self, address: &str, name: &str) -> Note {
        match self.easy.add_contact(address, name) {
            Ok(_) => {
                self.persist();
                Note::ok("simple.add.done").with("name", name.trim())
            }
            Err(error) => error_note(&error),
        }
    }

    /// Adds a person and asks them with a first personal message to add this user back.
    pub fn request_send(&mut self, address: &str, name: &str, message: &str) -> Note {
        match self.easy.request_send(address, name, message) {
            Ok(_) => {
                self.persist();
                Note::ok("simple.add.done").with("name", name.trim())
            }
            Err(error) => error_note(&error),
        }
    }

    pub fn request_accept(&mut self, address: &str, name: &str) -> Note {
        match self.easy.request_accept(address, name) {
            Ok(_) => {
                self.persist();
                Note::ok("simple.done")
            }
            Err(error) => error_note(&error),
        }
    }

    pub fn request_decline(&mut self, address: &str) -> Note {
        match self.easy.request_decline(address) {
            Ok(_) => {
                self.persist();
                Note::ok("simple.done")
            }
            Err(error) => error_note(&error),
        }
    }

    /// The nickname nearby people see; empty removes it.
    pub fn set_nick(&mut self, nick: &str) -> Note {
        match self.easy.set_nick(nick) {
            Ok(()) => {
                self.persist();
                Note::ok("simple.done")
            }
            Err(error) => error_note(&error),
        }
    }

    pub fn block(&mut self, address: &str) -> Note {
        self.change(|easy| easy.block(address).map(|()| true))
    }

    pub fn unblock(&mut self, address: &str) -> Note {
        self.change(|easy| easy.unblock(address))
    }

    pub fn remove_contact(&mut self, address: &str) -> Note {
        self.change(|easy| easy.remove_contact(address))
    }

    fn change(&mut self, action: impl FnOnce(&mut Easy) -> Result<bool, EasyError>) -> Note {
        match action(&mut self.easy) {
            Ok(_) => {
                self.persist();
                Note::ok("simple.done")
            }
            Err(error) => error_note(&error),
        }
    }

    pub fn set_relaying(&mut self, on: bool) {
        self.easy.set_relaying(on);
        self.persist();
    }

    pub fn set_relay_and_bridge(&mut self, bridge: bool, expert: bool) {
        self.easy.set_internet_bridge(bridge);
        self.easy.set_expert(expert);
        self.persist();
    }

    pub fn set_limits(&mut self, limits: im_app::easy::Limits) -> Note {
        match self.easy.set_limits(limits) {
            Ok(()) => {
                self.persist();
                Note::ok("simple.limits.saved")
            }
            Err(_) => Note::error("simple.limits.invalid"),
        }
    }

    /// The recovery code for the backup screen.
    pub fn backup_file(&self, password: &str) -> io::Result<String> {
        self.store.backup_file(password)
    }

    pub fn backup_shares(&self, needed: u8, total: u8) -> io::Result<Vec<String>> {
        self.store.backup_shares(needed, total)
    }

    pub fn recovery_code(&self) -> io::Result<String> {
        self.store.recovery_code()
    }

    /// The user saw the backup offer and chose "later".
    pub fn backup_later(&mut self) {
        self.easy.backup.mark_shown(now_ms());
        self.persist();
    }

    /// The user made a backup.
    pub fn backup_done(&mut self) -> Note {
        self.easy.backup.mark_made();
        self.persist();
        Note::ok("simple.backup.done")
    }

    /// Restores an account from a recovery code. The app has to be opened
    /// again afterwards (the node belongs to the old account).
    pub fn restore(store: &Store, code: &str) -> Note {
        // `preview:CODE` only says which address the code opens; nothing is changed.
        if let Some(code) = code.strip_prefix("preview:") {
            return match Store::preview_identity(code) {
                Ok(address) => Note::ok("simple.restore.preview").with("address", &address),
                Err(_) => Note::error("simple.restore.wrong"),
            };
        }
        match store.restore_identity(code) {
            Ok(()) => Note::ok("simple.restore.done"),
            Err(RestoreError::Code) => Note::error("simple.restore.wrong"),
            Err(RestoreError::Io(_)) => Note::error("simple.error.retry"),
        }
    }
}

pub fn address_text(address: &im_core::address::Address) -> String {
    im_app::easy::host_text(address)
}

fn node_error(error: im_app::Error) -> io::Error {
    io::Error::other(format!("cannot start the node: {error:?}"))
}

fn row(contact: Contact) -> Row {
    Row {
        name: contact.label,
        address: im_app::easy::host_text(&contact.address),
        blocked: contact.blocked,
        online: contact.online,
        repair: contact.repair,
        muted: contact.muted,
        last_seen: contact.last_seen,
    }
}

#[cfg(test)]
mod tests;
