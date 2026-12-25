//! Updates of the program itself (IM-Radio: updates over the air): the same signed manifest and
//! checks as on the boards. The device hears the announcement of its kind of device, asks its
//! neighbours for the image, checks every answer and keeps the verified file. With auto update on
//! it fetches by itself; off (the default) it only reports that a newer image exists, and the owner
//! confirms. The verified file is then kept for the owner to install: the program replaces nothing
//! on its own, and on Android the system asks before it installs a package. A device that holds an
//! image serves it to its neighbours.

use im_app::{Event, Node, TopicId};
use im_core::identity::PeerId;
use im_update::{
    announce::{topic, Announcement},
    fetch::{Client, Get, Held, Progress, Reply},
    Manifest, Policy,
};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const SETTING: &str = "update";
const ASK: Duration = Duration::from_secs(3);
const MISSES: u32 = 30;
const PAUSE: Duration = Duration::from_secs(60);
/// A holder repeats its announcement now and then, and soon after a neighbour connects.
const REANNOUNCE: Duration = Duration::from_secs(600);
const AFTER_CONNECT: Duration = Duration::from_secs(2);
const REPEAT: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    /// No release key is pinned in this build, or no update exists for this system.
    Off,
    Idle,
    Fetching,
    /// Valid and newer, auto update is off: waiting for the owner.
    Available(Manifest),
    /// The verified file is kept (`Updates::file`).
    Ready(Manifest),
    Failed,
}

pub struct Updates {
    dir: PathBuf,
    auto: bool,
    keys: &'static [[u8; 32]],
    threshold: usize,
    version: u32,
    target: u8,
    client: Option<Client<'static>>,
    pending: Option<(Get, Instant)>,
    turn: usize,
    misses: u32,
    image: Vec<u8>,
    state: State,
    held: Option<Held>,
    pause_until: Option<Instant>,
    subscribed: bool,
    /// When to publish the announcement of the held image next.
    announce_at: Option<Instant>,
    /// Quick repeats left after a neighbour connected: the first one can be lost while routes form.
    repeats: u8,
}

/// `major.minor.patch` as one number that grows with the version.
pub fn version_number(text: &str) -> u32 {
    let mut parts = text.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let (a, b, c) = (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    );
    a.min(99) * 10_000 + b.min(99) * 100 + c.min(99)
}

pub fn version_text(number: u32) -> String {
    format!(
        "{}.{}.{}",
        number / 10_000,
        number / 100 % 100,
        number % 100
    )
}

fn own_target() -> u8 {
    if cfg!(target_os = "android") {
        im_update::ANDROID
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        im_update::LINUX_X86_64
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        im_update::LINUX_AARCH64
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        im_update::WINDOWS_X86_64
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        im_update::MACOS_AARCH64
    } else {
        0
    }
}

/// The release keys of this build: `IM_UPDATE_KEYS` at build time, up to 8 of 64 hexadecimal
/// digits, separated by commas. None: no update is ever accepted.
fn build_keys() -> Vec<[u8; 32]> {
    option_env!("IM_UPDATE_KEYS")
        .unwrap_or("")
        .split(',')
        .filter_map(|k| {
            let k = k.trim();
            let bytes: Option<Vec<u8>> = (k.len() == 64)
                .then(|| {
                    (0..32)
                        .map(|i| u8::from_str_radix(&k[2 * i..2 * i + 2], 16).ok())
                        .collect()
                })
                .flatten();
            bytes.and_then(|b| b.try_into().ok())
        })
        .take(im_update::MAX_KEYS)
        .collect()
}

impl Updates {
    pub fn new(dir: &Path) -> Self {
        let keys = build_keys();
        let threshold = option_env!("IM_UPDATE_THRESHOLD")
            .and_then(|t| t.parse().ok())
            .unwrap_or(2);
        Self::with(
            dir,
            keys,
            threshold,
            version_number(env!("CARGO_PKG_VERSION")),
            own_target(),
        )
    }

    pub fn with(
        dir: &Path,
        keys: Vec<[u8; 32]>,
        threshold: usize,
        version: u32,
        target: u8,
    ) -> Self {
        let off = keys.is_empty() || target == 0;
        let auto = fs::read_to_string(dir.join(SETTING)).is_ok_and(|t| t.trim() == "auto");
        Self {
            dir: dir.to_path_buf(),
            auto,
            keys: Box::leak(keys.into_boxed_slice()),
            threshold,
            version,
            target,
            client: None,
            pending: None,
            turn: 0,
            misses: 0,
            image: Vec::new(),
            state: if off { State::Off } else { State::Idle },
            held: None,
            pause_until: None,
            subscribed: false,
            announce_at: None,
            repeats: 0,
        }
    }

    pub fn auto(&self) -> bool {
        self.auto
    }

    pub fn set_auto(&mut self, on: bool) {
        self.auto = on;
        let _ = fs::write(
            self.dir.join(SETTING),
            if on { "auto\n" } else { "manual\n" },
        );
        // A report waiting for the owner goes on by itself when the owner turns auto update on.
        if on {
            self.approve();
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    /// The kept file of a verified image.
    pub fn file(&self) -> Option<PathBuf> {
        match self.state {
            State::Ready(m) => Some(self.path(m.version)),
            _ => None,
        }
    }

    fn path(&self, version: u32) -> PathBuf {
        self.dir.join(format!(
            "update-{}-{}.bin",
            self.target,
            version_text(version)
        ))
    }

    /// The owner confirmed the image that was reported.
    pub fn approve(&mut self) {
        if let (State::Available(_), Some(client)) = (self.state, self.client.as_mut()) {
            client.approve();
            self.state = State::Fetching;
        }
    }

    fn policy(&self) -> Policy<'static> {
        Policy {
            auto_update: self.auto,
            version: self.version,
            min_version: 0,
            target: self.target,
            board: 0,
            slot_size: im_update::MAX_IMAGE,
            keys: self.keys,
            threshold: self.threshold,
        }
    }

    /// Call it after every `App::tick` with the events it returned.
    pub fn poll(&mut self, node: &mut Node, events: &[Event]) {
        if self.state == State::Off {
            return;
        }
        if !self.subscribed {
            self.subscribed = node
                .keep_subscribed(&[TopicId::from_bytes(topic(self.target))])
                .is_ok();
        }
        for event in events {
            match event {
                Event::Topic(m) if m.topic.as_bytes() == &topic(self.target) => {
                    self.hear(&m.payload)
                }
                Event::Update { peer, data } => self.on_update(node, *peer, data),
                Event::Connected(_) if self.held.is_some() => {
                    self.announce_at = Some(Instant::now() + AFTER_CONNECT);
                    self.repeats = 3;
                }
                _ => {}
            }
        }
        if self.state == State::Failed && self.pause_until.is_some_and(|t| Instant::now() >= t) {
            self.state = State::Idle;
        }
        if self.state == State::Fetching {
            self.ask(node);
        }
        if self.announce_at.is_some_and(|t| Instant::now() >= t) {
            self.announce_at =
                Some(Instant::now() + if self.repeats > 0 { REPEAT } else { REANNOUNCE });
            self.repeats = self.repeats.saturating_sub(1);
            if let (State::Ready(m), true) = (self.state, self.held.is_some()) {
                let a = Announcement {
                    version: m.version,
                    target: m.target,
                    board: m.board,
                    image: m.image_hash,
                };
                let _ = node.publish(TopicId::from_bytes(topic(self.target)), &a.encode());
            }
        }
    }

    fn hear(&mut self, payload: &[u8]) {
        let Some(a) = Announcement::decode(payload) else {
            return;
        };
        if self.state == State::Idle && a.worth_asking(&self.policy()) {
            self.client = Some(Client::new(self.policy()));
            self.pending = None;
            self.misses = 0;
            self.image.clear();
            self.state = State::Fetching;
        }
    }

    fn on_update(&mut self, node: &mut Node, peer: PeerId, data: &[u8]) {
        if let Some(get) = Get::decode(data) {
            if let Some(held) = &self.held {
                let _ = node.send_update(peer, &held.serve(&get).encode());
            }
            return;
        }
        let (Some((get, _)), Some(reply)) = (self.pending, Reply::decode(data)) else {
            return;
        };
        self.pending = None;
        let Some(client) = self.client.as_mut() else {
            return;
        };
        match client.on_reply(&get, &reply) {
            Ok(progress) => {
                self.misses = 0;
                if let Some(chunk) = client.take_chunk() {
                    self.image.extend_from_slice(&chunk);
                }
                match progress {
                    Progress::More => {}
                    Progress::Available(m) => self.state = State::Available(m),
                    Progress::Complete(m) => self.finish(m),
                }
            }
            Err(_) => self.miss(),
        }
    }

    fn miss(&mut self) {
        self.turn += 1;
        self.misses += 1;
        if self.misses > MISSES {
            self.client = None;
            self.state = State::Failed;
            self.pause_until = Some(Instant::now() + PAUSE);
        }
    }

    fn ask(&mut self, node: &mut Node) {
        if let Some((_, at)) = self.pending {
            if at.elapsed() < ASK {
                return;
            }
            self.pending = None;
            self.miss();
            if self.state != State::Fetching {
                return;
            }
        }
        let Some(get) = self.client.as_ref().and_then(Client::request) else {
            return;
        };
        let peers: Vec<PeerId> = node.peers().collect();
        if peers.is_empty() {
            return;
        }
        if node
            .send_update(peers[self.turn % peers.len()], &get.encode())
            .is_ok()
        {
            self.pending = Some((get, Instant::now()));
        }
    }

    fn finish(&mut self, manifest: Manifest) {
        let manifest_bytes = self
            .client
            .as_ref()
            .map(|c| c.manifest_bytes().to_vec())
            .unwrap_or_default();
        self.client = None;
        let image = std::mem::take(&mut self.image);
        if fs::write(self.path(manifest.version), &image).is_err() {
            self.state = State::Failed;
            self.pause_until = Some(Instant::now() + PAUSE);
            return;
        }
        let list = Manifest::for_image(&image, manifest.version, manifest.target, manifest.board)
            .map(|(_, list)| list);
        self.held = list.and_then(|list| Held::new(manifest_bytes, list, image));
        self.announce_at = Some(Instant::now());
        self.state = State::Ready(manifest);
    }
}

#[cfg(test)]
impl Updates {
    /// A device that already holds a verified image (tests).
    pub(crate) fn hold(&mut self, manifest: Manifest, manifest_bytes: Vec<u8>, image: Vec<u8>) {
        let list = Manifest::for_image(&image, manifest.version, manifest.target, manifest.board)
            .map(|(_, list)| list)
            .unwrap();
        self.held = Held::new(manifest_bytes, list, image);
        self.state = State::Ready(manifest);
        self.announce_at = Some(Instant::now());
    }
}
