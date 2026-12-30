//! Updates of the program itself (IM-Radio: updates over the air): the same signed manifest and
//! checks as on the boards. The device hears the announcement of its kind of device, asks its
//! neighbours for the image, checks every answer and keeps the verified file. With auto update on
//! it fetches by itself; off (the default) it only reports that a newer image exists, and the owner
//! confirms. The verified file is then kept for the owner to install: the program replaces nothing
//! on its own, and on Android the system asks before it installs a package. A device that holds an
//! image serves it to its neighbours.

use im_app::{Event, Node, TopicId};
use im_core::identity::PeerId;
use im_simple::vault::Vault;
use im_update::{
    announce::{topic, Announcement},
    fetch::{Carrier, Client, Get, Held, Hello, Progress, Reply},
    manifest_of, Manifest, Policy, Verdict,
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const SETTING: &str = "update";
/// `new V` after an install, `pending V` after the first start, gone once the program ran well.
const TRIAL: &str = "update-trial";
/// Updates below this version are not taken: the version that failed its trial plus one.
const FLOOR: &str = "update-floor";
/// How long a new program must run before it counts as good.
const CONFIRM: Duration = Duration::from_secs(120);
const ASK: Duration = Duration::from_secs(3);
/// Parts asked for in a row (a session over several hops has a long round trip).
const WINDOW: usize = 8;
/// How long a session over the mesh to a far holder may take before the neighbours are asked.
const FAR: Duration = Duration::from_secs(40);
/// Questions to the holder before the other neighbours are tried as well.
const HOLDER_TRIES: u32 = 3;
const MISSES: u32 = 30;
const PAUSE: Duration = Duration::from_secs(60);
/// A package that failed this often is not fetched again for `SHUNNED`; at most `REMEMBERED`
/// failed packages are kept, so a stream of invented announcements costs a few attempts and no
/// memory.
const FAILURES: u32 = 3;
const SHUNNED: Duration = Duration::from_secs(3600);
const REMEMBERED: usize = 16;
/// A holder repeats its announcement now and then, and soon after a neighbour connects.
const REANNOUNCE: Duration = Duration::from_secs(600);
const AFTER_CONNECT: Duration = Duration::from_secs(2);
/// After a neighbour connected the first announcement can be lost while routes form: it is
/// repeated after 4, 8, 16, 32, 64 and 128 seconds, then every `REANNOUNCE`.
const REPEAT: Duration = Duration::from_secs(4);
const REPEATS: u8 = 6;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    /// No owner secret is held, or no update exists for this system.
    Off,
    Idle,
    Fetching,
    /// Valid and newer, auto update is off: waiting for the owner.
    Available(Manifest),
    /// Valid and newer, but this kind of system takes no image over the air: only the reminder.
    Notice(Manifest),
    /// The verified file is kept (`Updates::file`).
    Ready(Manifest),
    /// The program was replaced; the new one starts on the next start of the process.
    Installed(Manifest),
    Failed,
}

pub struct Updates {
    dir: PathBuf,
    /// Whether this kind of system fetches and installs images itself (see `autonomous`).
    full: bool,
    auto: bool,
    version: u32,
    target: u8,
    client: Option<Client<'static>>,
    pending: Vec<(Get, Instant)>,
    turn: usize,
    misses: u32,
    /// Packages whose fetch failed: the package id, how often and when last.
    failed: Vec<([u8; 32], u32, Instant)>,
    image: Vec<u8>,
    state: State,
    held: Carrier,
    /// Who announced the image that is being fetched, and the session over the mesh that was
    /// opened to reach it when it is not a neighbour.
    holder: Option<PeerId>,
    far: Option<(PeerId, Instant)>,
    /// When the first try to reach the holder over the mesh began.
    far_from: Option<Instant>,
    /// Sessions over the mesh are accepted (a holder is asked by devices that are not neighbours).
    accepting: bool,
    pause_until: Option<Instant>,
    subscribed: bool,
    started: Instant,
    restart: bool,
    /// The exe that this process runs (tests use another).
    exe: Option<PathBuf>,
    /// When to publish the announcement of the held image next.
    announce_at: Option<Instant>,
    /// Quick repeats left after a neighbour connected: the first one can be lost while routes form.
    repeats: u8,
    /// Neighbours at the last poll.
    neighbours: usize,
    /// The version and kind each neighbour told (`Hello`), for the owner to see who is behind.
    versions: HashMap<PeerId, (u32, u8)>,
    greeted: HashSet<PeerId>,
    /// The owner secret of relay updates (`update.secret`), when this device is its owner's.
    owner: Option<&'static [u8; 32]>,
    /// Where the secret is kept when the system has a secret store (else the private file).
    vault: Option<Box<dyn Vault + Send>>,
    /// The vault holds something that could not be read (locked, stopped, damaged): no new
    /// secret is made over it.
    unreadable: bool,
}

const SECRET: &str = "update.secret";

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

/// The systems that run on their own, boards and the program on Linux (routers, Raspberry Pi,
/// servers), take an image over the air. Windows, macOS and Android only get the reminder that a
/// newer version exists: they are looked after by a person, and the network carries no image for
/// them.
pub fn autonomous(target: u8) -> bool {
    matches!(
        target,
        im_update::ESP32C2
            ..=im_update::ESP32S3 | im_update::LINUX_X86_64 | im_update::LINUX_AARCH64
    )
}

/// The kinds of device whose image the owner can authorize (the ones that update over the air).
pub fn owner_targets() -> Vec<&'static str> {
    (1..=im_update::ANDROID)
        .filter(|t| autonomous(*t))
        .map(target_name)
        .collect()
}

/// The version of this program, which the images of the same release carry.
pub fn own_version() -> String {
    version_text(version_number(env!("CARGO_PKG_VERSION")))
}

/// The name of a kind of device, for the owner.
pub fn target_name(target: u8) -> &'static str {
    match target {
        im_update::ESP32C2 => "esp32-c2",
        im_update::ESP32C3 => "esp32-c3",
        im_update::ESP32C5 => "esp32-c5",
        im_update::ESP32C6 => "esp32-c6",
        im_update::ESP32C61 => "esp32-c61",
        im_update::ESP32S3 => "esp32-s3",
        im_update::LINUX_X86_64 => "linux-x86_64",
        im_update::LINUX_AARCH64 => "linux-aarch64",
        im_update::WINDOWS_X86_64 => "windows-x86_64",
        im_update::MACOS_AARCH64 => "macos-aarch64",
        im_update::ANDROID => "android",
        _ => "other",
    }
}

/// The code of a kind of device from its name (`target_name`), as the owner types it.
pub fn target_code(name: &str) -> Option<u8> {
    (1..=im_update::ANDROID).find(|t| target_name(*t) == name)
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

impl Updates {
    pub fn new(dir: &Path) -> Self {
        let mut updates = Self::with(dir, version_number(env!("CARGO_PKG_VERSION")), own_target());
        // The secret of the owner goes to the secret store of the system, in the person's own
        // data folder only (the same rule as for the identity).
        let own = im_simple::store::data_dir().is_ok_and(|d| d == dir)
            && std::env::var_os("INDIEMESH_DIR").is_none()
            && std::env::var_os("INDIEMESH_IDENTITY").is_none_or(|v| v != "file");
        if let Some(vault) = own
            .then(|| im_simple::vault::system_for(dir, "update-secret"))
            .flatten()
        {
            updates.use_vault(vault);
        }
        // The Android app has no program file of its own to replace: the system installs packages.
        if !cfg!(target_os = "android") {
            updates.exe = std::env::current_exe().ok();
        }
        updates
    }

    /// The program file that an install replaces (tests use a copy).
    pub fn set_exe(&mut self, exe: Option<PathBuf>) {
        self.exe = exe;
    }

    pub fn with(dir: &Path, version: u32, target: u8) -> Self {
        let auto = fs::read_to_string(dir.join(SETTING)).is_ok_and(|t| t.trim() == "auto");
        let mut updates = Self {
            dir: dir.to_path_buf(),
            full: autonomous(target),
            auto,
            version,
            target,
            client: None,
            pending: Vec::new(),
            turn: 0,
            misses: 0,
            failed: Vec::new(),
            image: Vec::new(),
            state: State::Off,
            held: Carrier::default(),
            holder: None,
            far: None,
            far_from: None,
            accepting: false,
            pause_until: None,
            subscribed: false,
            started: Instant::now(),
            restart: false,
            exe: None,
            announce_at: None,
            repeats: 0,
            neighbours: 0,
            versions: HashMap::new(),
            greeted: HashSet::new(),
            owner: None,
            vault: None,
            unreadable: false,
        };
        let key = updates.read_secret();
        updates.owner = key.map(|k| &*Box::leak(Box::new(k)));
        if updates.owner.is_some() && target != 0 {
            updates.state = State::Idle;
        }
        if updates.owner.is_some() {
            updates.reload();
        }
        updates
    }

    /// Takes `key` as the owner secret and forgets everything the old one authorized: downloads
    /// and a waiting approval end, held and carried images go (the files are read again and only
    /// those that verify under the new secret come back), the state starts again. The secret is
    /// leaked into a `'static` reference that the policy needs; a rotation is a rare, manual act.
    fn set_owner(&mut self, key: Option<[u8; 32]>) {
        self.owner = key.map(|k| &*Box::leak(Box::new(k)));
        self.client = None;
        self.pending.clear();
        self.image.clear();
        self.holder = None;
        self.far = None;
        self.far_from = None;
        self.held = Carrier::default();
        self.announce_at = None;
        self.repeats = 0;
        self.forget_partial();
        self.state = State::Off;
        if self.owner.is_some() && self.target != 0 {
            self.state = State::Idle;
        }
        if self.owner.is_some() {
            self.reload();
        }
    }

    /// After a start: the newest image kept in the folder is held and served again (an image
    /// that was installed is the one this program runs), as long as it still verifies.
    fn reload(&mut self) {
        let prefix = format!("update-{}-", self.target);
        let mut versions: Vec<u32> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let text = name.strip_prefix(&prefix)?.strip_suffix(".manifest")?;
                Some(version_number(text))
            })
            .filter(|v| *v >= self.version && *v > 0)
            .collect();
        versions.sort_unstable_by(|a, b| b.cmp(a));
        for version in versions {
            let (Ok(bytes), Ok(image)) = (
                fs::read(self.path(version).with_extension("manifest")),
                fs::read(self.path(version)),
            ) else {
                continue;
            };
            let Some((m, held)) = self.check(bytes, image, self.target, version) else {
                continue;
            };
            self.held.add(held);
            self.announce_at = Some(Instant::now());
            if version > self.version {
                self.state = State::Ready(m);
            }
            break;
        }
        self.reload_carried();
    }

    /// A signed manifest and its image that carry the owner's tag for `target` (the version is
    /// not compared: the image is only kept and passed on).
    fn check(
        &self,
        bytes: Vec<u8>,
        image: Vec<u8>,
        target: u8,
        version: u32,
    ) -> Option<(Manifest, Held)> {
        let m = manifest_of(&bytes).ok()?;
        let mut policy = Policy {
            version: version.checked_sub(1)?,
            target,
            board: m.board,
            ..self.policy()
        };
        if target != self.target {
            policy.min_version = 0;
        }
        let (Verdict::Install(m) | Verdict::Notify(m)) =
            im_update::evaluate(&bytes, &policy).ok()?;
        let (again, list) = Manifest::for_image(&image, m.version, m.target, m.board)?;
        (again == m).then_some(())?;
        Some((m, Held::new(bytes, list, image)?))
    }

    fn carry_dir(&self) -> PathBuf {
        self.dir.join("carry")
    }

    fn reload_carried(&mut self) {
        for entry in fs::read_dir(self.carry_dir())
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "manifest") {
                continue;
            }
            let image_path = path.with_extension("bin");
            let small = |p: &Path| {
                fs::metadata(p).is_ok_and(|m| m.len() <= u64::from(im_update::MAX_IMAGE))
            };
            if !small(&path) || !small(&image_path) {
                continue;
            }
            let (Ok(bytes), Ok(image)) = (fs::read(&path), fs::read(&image_path)) else {
                continue;
            };
            let Some(m) = manifest_of(&bytes).ok() else {
                continue;
            };
            if let Some((_, held)) = self.check(bytes, image, m.target, m.version) {
                self.held.add(held);
                self.announce_at = Some(Instant::now());
            }
        }
    }

    /// Takes the signed image of another kind of device (an ESP32 board, say) from a release, to
    /// bring it to such devices nearby: checked against the owner secret, kept and announced.
    pub fn carry(&mut self, manifest: &Path, image: &Path) -> bool {
        self.try_carry(manifest, image).is_some()
    }

    fn try_carry(&mut self, manifest: &Path, image: &Path) -> Option<()> {
        if self.state == State::Off {
            return None;
        }
        let (bytes, data) = (fs::read(manifest).ok()?, fs::read(image).ok()?);
        let m = manifest_of(&bytes).ok()?;
        let (m, held) = self.check(bytes.clone(), data.clone(), m.target, m.version)?;
        self.keep_carried(m, &bytes, &data)?;
        self.held.add(held);
        self.announce_now();
        Some(())
    }

    fn keep_carried(&self, m: Manifest, bytes: &[u8], data: &[u8]) -> Option<()> {
        let dir = self.carry_dir();
        let stem = format!("{}-{}-{}", m.target, m.board, version_text(m.version));
        // Only the newest image of a kind of device stays on disk.
        let kind = format!("{}-{}-", m.target, m.board);
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(&kind) && !name.starts_with(&format!("{stem}.")) {
                let _ = fs::remove_file(entry.path());
            }
        }
        fs::create_dir_all(&dir)
            .and_then(|()| fs::write(dir.join(format!("{stem}.manifest")), bytes))
            .and_then(|()| fs::write(dir.join(format!("{stem}.bin")), data))
            .ok()
    }

    /// Announces at once and repeats quickly: for an image that was just taken, or neighbours
    /// that are behind.
    fn announce_now(&mut self) {
        self.announce_at = Some(Instant::now());
        self.repeats = REPEATS;
    }

    fn read_secret(&mut self) -> Option<[u8; 32]> {
        self.unreadable = false;
        let file = fs::read_to_string(self.dir.join(SECRET))
            .ok()
            .and_then(|t| parse_secret(&t));
        let damaged = file.is_none() && self.dir.join(SECRET).exists();
        let Some(vault) = &self.vault else {
            self.unreadable = damaged;
            return file;
        };
        let loaded = vault.load();
        let mut unreadable = damaged;
        let key = match loaded {
            Ok(Some(bytes)) => {
                let key = <[u8; 32]>::try_from(bytes).ok().filter(|k| *k != [0; 32]);
                unreadable = key.is_none();
                key
            }
            // A secret from before the store was used moves into it, and the file goes.
            Ok(None) => file.filter(|k| {
                vault.save(k).is_ok() && {
                    let _ = fs::remove_file(self.dir.join(SECRET));
                    true
                }
            }),
            // The store did not answer: nothing is replaced and no secret is used.
            Err(_) => {
                unreadable = true;
                None
            }
        };
        self.unreadable = unreadable;
        key
    }

    /// Keeps the secret in `vault` from now on (the host gives one: Android seals it under the
    /// key of the Keystore). A secret already stored as a file moves into it.
    pub fn use_vault(&mut self, vault: Box<dyn Vault + Send>) {
        self.vault = Some(vault);
        let key = self.read_secret();
        self.set_owner(key);
    }

    /// The fingerprint of the owner secret, for comparing it with the flasher (never the secret).
    pub fn owner_fingerprint(&self) -> Option<String> {
        self.owner.map(fingerprint)
    }

    /// The secret as 64 hexadecimal digits, for the owner to copy to the flasher.
    pub fn owner_reveal(&self) -> Option<String> {
        self.owner.map(secret_hex)
    }

    /// Makes the owner secret (a new one never replaces a stored one: that takes `owner_import`
    /// after the owner has seen the warning).
    pub fn owner_generate(&mut self) -> bool {
        if self.owner.is_some() || self.unreadable {
            return false;
        }
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).is_ok() && key != [0; 32] && self.owner_import(&secret_hex(&key))
    }

    /// Makes a new secret over a stored one. Relays flashed with the old one keep it.
    pub fn owner_replace(&mut self) -> bool {
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).is_ok() && key != [0; 32] && self.owner_import(&secret_hex(&key))
    }

    /// Stores the secret given as 64 hexadecimal digits. The old file stays when writing fails.
    pub fn owner_import(&mut self, text: &str) -> bool {
        let Some(key) = parse_secret(text.trim()) else {
            return false;
        };
        let (path, temp) = (self.dir.join(SECRET), self.dir.join("update.secret.new"));
        let written = match &self.vault {
            Some(vault) => vault.save(&key).map(|()| {
                let _ = fs::remove_file(&path);
            }),
            None => write_private(&temp, &secret_hex(&key)).and_then(|()| fs::rename(&temp, &path)),
        };
        if written.is_err() {
            let _ = fs::remove_file(&temp);
            return false;
        }
        self.set_owner(Some(key));
        true
    }

    /// The owner authorizes a firmware file for boards of `target` (and `board`, 0 for every
    /// one) at `version`, keeps it and announces it to everybody near at once.
    pub fn authorize(&mut self, image: &Path, target: u8, board: u16, version: u32) -> bool {
        let Some(secret) = self.owner else {
            return false;
        };
        let Ok(data) = fs::read(image) else {
            return false;
        };
        let Some((m, _)) = Manifest::for_image(&data, version, target, board) else {
            return false;
        };
        let bytes = im_update::authorize(&m, secret);
        let Some((m, held)) = self.check(bytes.clone(), data.clone(), target, version) else {
            return false;
        };
        if self.keep_carried(m, &bytes, &data).is_none() {
            return false;
        }
        self.held.add(held);
        self.announce_now();
        true
    }

    /// The neighbour told that it is an ESP32 board.
    pub fn is_board(&self, peer: PeerId) -> bool {
        self.versions
            .get(&peer)
            .is_some_and(|(_, target)| (im_update::ESP32C2..=im_update::ESP32S3).contains(target))
    }

    /// The version a neighbour told, as text, and whether it is older than the newest image
    /// that is held for its kind of device.
    pub fn version_of(&self, peer: PeerId) -> Option<(u32, bool)> {
        let (version, target) = *self.versions.get(&peer)?;
        let behind = self
            .held
            .manifests()
            .iter()
            .any(|m| m.target == target && m.version > version);
        Some((version, behind))
    }

    /// Tells every new neighbour this device's version and takes theirs. A neighbour that is
    /// behind the image held here is told at once (a new announcement).
    fn greet(&mut self, node: &mut Node, events: &[Event]) {
        let peers: HashSet<PeerId> = node.peers().collect();
        self.greeted.retain(|p| peers.contains(p));
        self.versions.retain(|p, _| peers.contains(p));
        let hello = Hello {
            version: self.version,
            target: self.target,
        }
        .encode();
        for peer in &peers {
            if self.greeted.insert(*peer) {
                let _ = node.send_update(*peer, &hello);
            }
        }
        for event in events {
            if let Event::Update { peer, data } = event {
                let Some(h) = Hello::decode(data) else {
                    continue;
                };
                if !peers.contains(peer) {
                    continue;
                }
                self.versions.insert(*peer, (h.version, h.target));
                if self.version_of(*peer).is_some_and(|(_, behind)| behind) {
                    self.announce_now();
                }
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn serve(&self, get: &Get) -> Reply {
        self.held.serve(get)
    }

    /// The kinds of device and versions that are carried or held, for the owner to see.
    pub fn carried(&self) -> Vec<Manifest> {
        self.held.manifests()
    }

    /// Whether an image is held for the neighbours.
    pub fn serving(&self) -> bool {
        !self.held.is_empty()
    }

    /// Whether this system takes images over the air (false: reminder only).
    pub fn full(&self) -> bool {
        self.full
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

    /// Looks at the trial of a program that an update installed. Call it once at the start: a
    /// trial that was not confirmed (the program did not run for two minutes) puts the old
    /// program back and bans that version; true means the process must start again.
    pub fn trial_at_start(&mut self) -> bool {
        let file = self.dir.join(TRIAL);
        let Ok(text) = fs::read_to_string(&file) else {
            return false;
        };
        let mut words = text.split_whitespace();
        let (phase, version) = (
            words.next().unwrap_or(""),
            words
                .next()
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0),
        );
        if phase == "new" {
            let _ = fs::write(&file, format!("pending {version}\n"));
            return false;
        }
        // Pending: the last start never confirmed.
        let _ = fs::write(
            self.dir.join(FLOOR),
            format!("{}\n", version.saturating_add(1)),
        );
        let restored = self.exe.as_ref().is_some_and(|exe| {
            let old = old_path(exe);
            old.exists() && fs::rename(&old, exe).is_ok()
        });
        let _ = fs::remove_file(&file);
        restored
    }

    /// Whether the process was replaced by an update and has to start again (see `restart`);
    /// asking clears it.
    pub fn take_restart(&mut self) -> bool {
        std::mem::take(&mut self.restart)
    }

    /// Replaces the program with the verified file: the old one stays as `<name>.old`, the new one
    /// is a trial until it ran for two minutes. The process restarts on its own where the owner
    /// is not at hand (`restart_due`).
    pub fn install(&mut self) -> bool {
        let (State::Ready(m), Some(exe)) = (self.state, self.exe.clone()) else {
            return false;
        };
        let new = self.path(m.version);
        // What is staged is what verifies now: the kept manifest against the current owner secret,
        // target and floor, and the image against its list, read again from the disk.
        let (Ok(bytes), Ok(image)) = (fs::read(new.with_extension("manifest")), fs::read(&new))
        else {
            return false;
        };
        let Some((checked, _)) = self.check(bytes, image.clone(), self.target, m.version) else {
            return false;
        };
        if checked != m {
            return false;
        }
        let staged = exe.with_extension("new");
        let old = old_path(&exe);
        let copied = fs::write(&staged, &image).is_ok()
            && fs::read(&staged).is_ok_and(|back| back == image)
            && {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&staged, fs::Permissions::from_mode(0o755)).is_ok()
                }
                #[cfg(not(unix))]
                {
                    true
                }
            };
        let _ = fs::remove_file(&old);
        // A running program can be renamed on Linux and on Windows, not overwritten on Windows.
        let swapped = copied && fs::rename(&exe, &old).is_ok() && {
            let ok = fs::rename(&staged, &exe).is_ok();
            if !ok {
                let _ = fs::rename(&old, &exe);
            }
            ok
        };
        if !swapped {
            let _ = fs::remove_file(&staged);
            return false;
        }
        // Without the trial record a bad program would never be put back: undo the swap.
        if fs::write(self.dir.join(TRIAL), format!("new {}\n", m.version)).is_err() {
            let _ = fs::rename(&exe, &staged);
            let _ = fs::rename(&old, &exe);
            let _ = fs::remove_file(&staged);
            return false;
        }
        self.state = State::Installed(m);
        self.restart = true;
        true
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
            auto_update: self.auto && self.full,
            version: self.version,
            min_version: fs::read_to_string(self.dir.join(FLOOR))
                .ok()
                .and_then(|t| t.trim().parse().ok())
                .unwrap_or(0),
            target: self.target,
            board: 0,
            slot_size: im_update::MAX_IMAGE,
            secret: self.owner,
        }
    }

    /// Call it after every `App::tick` with the events it returned.
    pub fn poll(&mut self, node: &mut Node, events: &[Event]) {
        self.greet(node, events);
        if self.state == State::Off {
            return;
        }
        if !self.subscribed {
            self.subscribed = node
                .keep_subscribed(&[TopicId::from_bytes(topic(self.target))])
                .is_ok();
        }
        if !self.accepting && !self.held.is_empty() {
            node.accept_routed(|_| true);
            self.accepting = true;
        }
        // A new neighbour: announce soon (counted here, not from the connect event, which a
        // busy program can miss).
        let near = node.peers().count();
        if near > self.neighbours && !self.held.is_empty() {
            self.announce_at = Some(Instant::now() + AFTER_CONNECT);
            self.repeats = REPEATS;
        }
        self.neighbours = near;
        for event in events {
            match event {
                Event::Topic(m) if m.topic.as_bytes() == &topic(self.target) => {
                    self.hear(&m.payload, m.publisher)
                }
                Event::Update { peer, data } => self.on_update(node, *peer, data),
                _ => {}
            }
        }
        if self.started.elapsed() >= CONFIRM {
            let _ = fs::remove_file(self.dir.join(TRIAL));
        }
        if self.state == State::Failed && self.pause_until.is_some_and(|t| Instant::now() >= t) {
            self.state = State::Idle;
        }
        if self.state == State::Fetching {
            self.ask(node);
        } else if self.far.is_some() {
            self.hang_up(node);
        }
        if self.announce_at.is_some_and(|t| Instant::now() >= t) {
            self.announce_at = Some(
                Instant::now()
                    + if self.repeats > 0 {
                        REPEAT * (1 << (REPEATS - self.repeats))
                    } else {
                        REANNOUNCE
                    },
            );
            self.repeats = self.repeats.saturating_sub(1);
            for (m, package) in self.held.packages() {
                let a = Announcement {
                    version: m.version,
                    target: m.target,
                    board: m.board,
                    image: package,
                };
                let _ = node.publish(TopicId::from_bytes(topic(m.target)), &a.encode());
            }
        }
    }

    fn hear(&mut self, payload: &[u8], publisher: PeerId) {
        let Some(a) = Announcement::decode(payload) else {
            return;
        };
        if self.state == State::Idle && a.worth_asking(&self.policy()) && !self.shunned(&a.image) {
            self.pending.clear();
            self.misses = 0;
            self.image.clear();
            self.holder = Some(publisher);
            self.far = None;
            self.far_from = None;
            self.client = match self.resume(&a) {
                Some(client) => Some(client),
                None => {
                    self.forget_partial();
                    Some(Client::new(self.policy(), a.image))
                }
            };
            self.state = State::Fetching;
        }
    }

    fn partial(&self, extension: &str) -> PathBuf {
        self.dir
            .join(format!("update-{}-partial.{extension}", self.target))
    }

    fn forget_partial(&self) {
        for extension in ["bin", "manifest", "list"] {
            let _ = fs::remove_file(self.partial(extension));
        }
    }

    /// An interrupted download of this very image is taken up again where it stopped (the signed
    /// manifest, the hash list and the whole chunks are checked again).
    fn resume(&mut self, announced: &Announcement) -> Option<Client<'static>> {
        let manifest = fs::read(self.partial("manifest")).ok()?;
        let list = fs::read(self.partial("list")).ok()?;
        let image = fs::read(self.partial("bin")).ok()?;
        let (client, taken) = Client::resume(self.policy(), &manifest, &list, &image)?;
        if client.package() != announced.image {
            return None;
        }
        self.image = image[..taken].to_vec();
        fs::OpenOptions::new()
            .write(true)
            .open(self.partial("bin"))
            .and_then(|f| f.set_len(taken as u64))
            .ok()?;
        Some(client)
    }

    /// Keeps a verified chunk so that a download that is cut off can go on later.
    fn keep_chunk(&self, manifest: &[u8], list: &[u8], chunk: &[u8]) {
        use std::io::Write;
        if !self.partial("manifest").exists() {
            let _ = fs::write(self.partial("list"), list);
            let _ = fs::write(self.partial("manifest"), manifest);
        }
        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.partial("bin"))
        {
            let _ = file.write_all(chunk);
        }
    }

    fn on_update(&mut self, node: &mut Node, peer: PeerId, data: &[u8]) {
        if let Some(get) = Get::decode(data) {
            if !self.held.is_empty() {
                let _ = node.send_update(peer, &self.held.serve(&get).encode());
            }
            return;
        }
        let Some(reply) = Reply::decode(data) else {
            return;
        };
        let at = match &reply {
            Reply::Data {
                kind, index, part, ..
            } => self
                .pending
                .iter()
                .position(|(g, _)| g.kind == *kind && g.index == *index && g.part == *part),
            Reply::Missing(asked) => self.pending.iter().position(|(g, _)| g == asked),
        };
        let Some(at) = at else {
            return;
        };
        let (get, _) = self.pending.remove(at);
        let Some(client) = self.client.as_mut() else {
            return;
        };
        match client.on_reply(&get, &reply) {
            Ok(progress) => {
                self.misses = 0;
                if let Some(chunk) = client.take_chunk() {
                    let (manifest, list) = (
                        client.manifest_bytes().to_vec(),
                        client.list_bytes().to_vec(),
                    );
                    self.image.extend_from_slice(&chunk);
                    self.keep_chunk(&manifest, &list, &chunk);
                }
                match progress {
                    Progress::More => {}
                    Progress::Available(m) => self.available(m),
                    Progress::Complete(m) => self.finish(m),
                }
            }
            Err(_) => {
                self.pending.clear();
                self.miss();
            }
        }
    }

    /// A signed newer image exists. An autonomous system waits for the owner (or goes on by
    /// itself with auto update); the others keep the reminder and fetch nothing more.
    fn available(&mut self, manifest: Manifest) {
        if self.full {
            self.state = State::Available(manifest);
        } else {
            self.client = None;
            self.pending.clear();
            self.state = State::Notice(manifest);
        }
    }

    fn shunned(&self, package: &[u8; 32]) -> bool {
        self.failed
            .iter()
            .any(|(p, n, at)| p == package && *n >= FAILURES && at.elapsed() < SHUNNED)
    }

    fn remember_failure(&mut self, package: [u8; 32]) {
        if let Some(entry) = self.failed.iter_mut().find(|(p, ..)| *p == package) {
            if entry.2.elapsed() >= SHUNNED {
                entry.1 = 0;
            }
            entry.1 += 1;
            entry.2 = Instant::now();
            return;
        }
        if self.failed.len() >= REMEMBERED {
            self.failed.remove(0);
        }
        self.failed.push((package, 1, Instant::now()));
    }

    fn miss(&mut self) {
        self.turn += 1;
        self.misses += 1;
        if self.misses > MISSES {
            if let Some(package) = self.client.as_ref().map(|c| c.package()) {
                self.remember_failure(package);
            }
            self.client = None;
            self.state = State::Failed;
            self.pause_until = Some(Instant::now() + PAUSE);
        }
    }

    fn ask(&mut self, node: &mut Node) {
        if let Some((_, at)) = self.pending.first() {
            if at.elapsed() < ASK {
                // The window is topped up while answers come in.
                if self.pending.len() >= WINDOW {
                    return;
                }
            } else {
                self.pending.clear();
                self.miss();
                if self.state != State::Fetching {
                    return;
                }
            }
        }
        let window = self
            .client
            .as_ref()
            .map(|c| c.window(WINDOW))
            .unwrap_or_default();
        if window.is_empty() {
            return;
        }
        let peers: Vec<PeerId> = node.peers().collect();
        // The holder first. A holder that is not a neighbour is reached over the mesh: a session
        // is opened to it (the routes are there, the announcement came the same way) and closed
        // again when the fetch is over.
        let mut target = None;
        if let Some(holder) = self.holder.filter(|_| self.misses < HOLDER_TRIES) {
            if peers.contains(&holder) {
                target = Some(holder);
            } else {
                match self.far {
                    None => {
                        let since = *self.far_from.get_or_insert_with(Instant::now);
                        if node
                            .connect_routed(Node::dest_of(&holder), Some(holder))
                            .is_ok()
                        {
                            self.far = Some((holder, Instant::now()));
                        } else if since.elapsed() >= FAR {
                            // No route (yet): the neighbours are asked instead.
                            self.misses = HOLDER_TRIES;
                        }
                        return;
                    }
                    Some((_, at)) if at.elapsed() < FAR => return,
                    Some(_) => self.misses = HOLDER_TRIES,
                }
            }
        }
        let target = target.or_else(|| (!peers.is_empty()).then(|| peers[self.turn % peers.len()]));
        let Some(target) = target else {
            return;
        };
        for get in window {
            if self.pending.iter().any(|(g, _)| *g == get) {
                continue;
            }
            if node.send_update(target, &get.encode()).is_err() {
                break;
            }
            self.pending.push((get, Instant::now()));
        }
    }

    /// The session over the mesh that was opened for a fetch is not needed any more.
    fn hang_up(&mut self, node: &mut Node) {
        if let Some((peer, _)) = self.far.take() {
            let _ = node.close_peer(peer);
        }
    }

    fn finish(&mut self, manifest: Manifest) {
        let manifest_bytes = self
            .client
            .as_ref()
            .map(|c| c.manifest_bytes().to_vec())
            .unwrap_or_default();
        self.client = None;
        self.forget_partial();
        let image = std::mem::take(&mut self.image);
        if fs::write(self.path(manifest.version), &image).is_err()
            || fs::write(
                self.path(manifest.version).with_extension("manifest"),
                &manifest_bytes,
            )
            .is_err()
        {
            self.state = State::Failed;
            self.pause_until = Some(Instant::now() + PAUSE);
            return;
        }
        let list = Manifest::for_image(&image, manifest.version, manifest.target, manifest.board)
            .map(|(_, list)| list);
        if let Some(held) = list.and_then(|list| Held::new(manifest_bytes, list, image)) {
            self.held.add(held);
        }
        self.announce_at = Some(Instant::now());
        self.state = State::Ready(manifest);
        if self.auto && self.exe.is_some() {
            self.install();
        }
    }
}

#[cfg(test)]
impl Updates {
    /// A device that already holds a verified image (tests).
    pub(crate) fn hold(&mut self, manifest: Manifest, manifest_bytes: Vec<u8>, image: Vec<u8>) {
        let list = Manifest::for_image(&image, manifest.version, manifest.target, manifest.board)
            .map(|(_, list)| list)
            .unwrap();
        fs::write(self.path(manifest.version), &image).unwrap();
        fs::write(
            self.path(manifest.version).with_extension("manifest"),
            &manifest_bytes,
        )
        .unwrap();
        if let Some(held) = Held::new(manifest_bytes, list, image) {
            self.held.add(held);
        }
        self.state = State::Ready(manifest);
        self.announce_at = Some(Instant::now());
    }
}

fn parse_secret(text: &str) -> Option<[u8; 32]> {
    let text = text.trim_end_matches(['\r', '\n']);
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (n, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * n..2 * n + 2], 16).ok()?;
    }
    (out != [0; 32]).then_some(out)
}

fn secret_hex(key: &[u8; 32]) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

/// The first 8 octets of SHA-256 of the secret, 16 hexadecimal digits.
fn fingerprint(key: &[u8; 32]) -> String {
    use sha2::{Digest, Sha256};
    secret_hex_of(&Sha256::digest(key)[..8])
}

fn secret_hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A new file that only its owner may read (on Unix; elsewhere the folder of the program data).
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    im_simple::vault::restrict_to_owner(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

fn old_path(exe: &Path) -> PathBuf {
    let mut name = exe.as_os_str().to_owned();
    name.push(".old");
    PathBuf::from(name)
}

/// Starts the program again in place of this process: the same arguments, on Linux and macOS the
/// same process id, on Windows a new process and this one ends.
pub fn restart() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let _ = std::process::Command::new(exe).args(args).exec();
    }
    #[cfg(not(unix))]
    {
        if std::process::Command::new(exe).args(args).spawn().is_ok() {
            std::process::exit(0);
        }
    }
}

#[cfg(test)]
impl Updates {
    /// A signed manifest arrived (tests).
    pub(crate) fn offer(&mut self, manifest: Manifest) {
        self.client = Some(Client::new(self.policy(), [0; 32]));
        self.available(manifest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use im_update::{fetch::Held, LINUX_X86_64};

    const OWNER: [u8; 32] = [5; 32];

    /// Updates of a program whose owner secret is the shared test one.
    fn updates(d: &Path, version: u32, target: u8) -> Updates {
        fs::create_dir_all(d).unwrap();
        let file = d.join("update.secret");
        if !file.exists() {
            fs::write(&file, "05".repeat(32)).unwrap();
        }
        Updates::with(d, version, target)
    }

    /// A download that was cut off is taken up again where it stopped, after a restart.
    #[test]
    fn an_interrupted_download_resumes_after_a_restart() {
        let image: Vec<u8> = (0..20_000u32).map(|i| (i * 3) as u8).collect();
        let (m, list) = Manifest::for_image(&image, 20_000, LINUX_X86_64, 0).unwrap();
        let bytes = im_update::authorize(&m, &OWNER);
        let server = Held::new(bytes, list, image.clone()).unwrap();
        let dir = std::env::temp_dir().join(format!("im-upd-resume-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mut first = updates(&dir, 100, LINUX_X86_64);
        first.set_auto(true);
        let a = Announcement {
            version: m.version,
            target: m.target,
            board: 0,
            image: server.package(),
        };
        let holder = im_core::identity::IdentityKey::from_seed(&[51; 32])
            .unwrap()
            .peer_id()
            .unwrap();
        first.hear(&a.encode(), holder);
        assert_eq!(first.state, State::Fetching);
        // Answer by hand until two chunks are in and kept, then "crash".
        while first.image.len() < im_update::CHUNK * 2 {
            let get = first.client.as_ref().unwrap().request().unwrap();
            first.pending = vec![(get, Instant::now())];
            let reply = server.serve(&get);
            let client = first.client.as_mut().unwrap();
            client.on_reply(&get, &reply).unwrap();
            if let Some(chunk) = client.take_chunk() {
                let (manifest, list) = (
                    client.manifest_bytes().to_vec(),
                    client.list_bytes().to_vec(),
                );
                first.image.extend_from_slice(&chunk);
                first.keep_chunk(&manifest, &list, &chunk);
            }
        }
        let before = first.image.len();
        drop(first);

        let mut again = updates(&dir, 100, LINUX_X86_64);
        again.set_auto(true);
        again.hear(&a.encode(), holder);
        assert_eq!(again.state, State::Fetching);
        assert_eq!(again.image.len(), before, "the kept chunks are taken");
        assert_eq!(
            fs::metadata(again.partial("bin")).unwrap().len(),
            before as u64
        );
        // An announcement of another image does not take up the old partial download.
        let mut other = updates(&dir, 100, LINUX_X86_64);
        other.hear(
            &Announcement {
                image: [1; 32],
                ..a
            }
            .encode(),
            holder,
        );
        assert!(other.image.is_empty());
        assert!(!other.partial("manifest").exists());
        let _ = fs::remove_dir_all(dir);
    }

    /// A folder with a kept image that the shared test secret authorized, and a program to replace.
    fn kept(name: &str) -> (PathBuf, Updates, Vec<u8>) {
        let image: Vec<u8> = (0..9_000u32).map(|i| (i * 7) as u8).collect();
        let (m, _) = Manifest::for_image(&image, 200, LINUX_X86_64, 0).unwrap();
        let dir = std::env::temp_dir().join(format!("im-upd-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut u = updates(&dir, 100, LINUX_X86_64);
        let bin = u.path(200);
        fs::write(&bin, &image).unwrap();
        fs::write(
            bin.with_extension("manifest"),
            im_update::authorize(&m, &OWNER),
        )
        .unwrap();
        u = Updates::with(&dir, 100, LINUX_X86_64);
        assert!(matches!(u.state, State::Ready(_)));
        let exe = dir.join("program");
        fs::write(&exe, b"old program").unwrap();
        u.exe = Some(exe);
        (dir, u, image)
    }

    #[test]
    fn an_install_replaces_the_program_with_the_verified_bytes_and_starts_a_trial() {
        let (dir, mut u, image) = kept("install");
        assert!(u.install());
        let exe = u.exe.clone().unwrap();
        assert_eq!(fs::read(&exe).unwrap(), image);
        assert_eq!(fs::read(old_path(&exe)).unwrap(), b"old program");
        assert!(fs::read_to_string(dir.join(TRIAL))
            .unwrap()
            .starts_with("new "));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn bytes_that_changed_after_the_check_are_not_installed() {
        let (dir, mut u, mut image) = kept("changed");
        image[100] ^= 1;
        fs::write(u.path(200), &image).unwrap();
        assert!(!u.install());
        assert_eq!(fs::read(u.exe.clone().unwrap()).unwrap(), b"old program");
        assert!(!dir.join(TRIAL).exists());
        // A manifest that is cut or has another tag is no better.
        let (dir2, mut v, _) = kept("tag");
        let manifest = v.path(200).with_extension("manifest");
        let mut bytes = fs::read(&manifest).unwrap();
        bytes[112] ^= 1;
        fs::write(&manifest, bytes).unwrap();
        assert!(!v.install());
        assert_eq!(fs::read(v.exe.clone().unwrap()).unwrap(), b"old program");
        let _ = fs::remove_dir_all(dir);
        let _ = fs::remove_dir_all(dir2);
    }

    struct Locked;

    impl Vault for Locked {
        fn load(&self) -> std::io::Result<Option<Vec<u8>>> {
            Err(std::io::Error::other("locked"))
        }
        fn save(&self, _: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
        fn clear(&self) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct Zero;

    impl Vault for Zero {
        fn load(&self) -> std::io::Result<Option<Vec<u8>>> {
            Ok(Some(vec![0; 32]))
        }
        fn save(&self, _: &[u8]) -> std::io::Result<()> {
            Ok(())
        }
        fn clear(&self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_vault_that_cannot_be_read_never_gets_a_new_owner_secret() {
        for vault in [
            Box::new(Locked) as Box<dyn Vault + Send>,
            Box::new(Zero) as Box<dyn Vault + Send>,
        ] {
            let d = std::env::temp_dir().join(format!("im-upd-vault-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            let mut u = Updates::with(&d, 100, LINUX_X86_64);
            u.use_vault(vault);
            assert!(u.owner_fingerprint().is_none());
            assert!(!u.owner_generate(), "no secret over one that exists");
            let _ = fs::remove_dir_all(&d);
        }
        // A damaged or all zero file is no secret either, and is not replaced by generating.
        let d = std::env::temp_dir().join(format!("im-upd-file-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join(SECRET), "00".repeat(32)).unwrap();
        let mut u = Updates::with(&d, 100, LINUX_X86_64);
        assert!(u.owner_fingerprint().is_none() && !u.owner_generate());
        assert!(!u.owner_import(&"00".repeat(32)));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_new_owner_secret_ends_what_the_old_one_authorized() {
        let (dir, mut u, _) = kept("rotate");
        assert!(u.serving() && u.file().is_some());
        assert!(u.owner_import(&"06".repeat(32)));
        assert_eq!(u.state, State::Idle);
        assert!(!u.serving() && u.file().is_none());
        assert!(
            !u.install(),
            "nothing the old secret authorized is installed"
        );
        assert_eq!(fs::read(u.exe.clone().unwrap()).unwrap(), b"old program");
        // The same after a restart: the files are there, the new secret does not accept them.
        let again = Updates::with(&dir, 100, LINUX_X86_64);
        assert!(!again.serving() && again.file().is_none());
        let _ = fs::remove_dir_all(dir);
    }
    fn holder() -> PeerId {
        im_core::identity::IdentityKey::from_seed(&[51; 32])
            .unwrap()
            .peer_id()
            .unwrap()
    }

    /// An announcement for a package that never delivers is tried a few times, then ignored for
    /// a while; invented ones fill no memory beyond the list.
    #[test]
    fn a_package_that_keeps_failing_is_not_asked_for_again_and_again() {
        let dir = std::env::temp_dir().join(format!("im-upd-shun-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut u = updates(&dir, 100, LINUX_X86_64);
        u.set_auto(true);
        let announce = |package: [u8; 32]| {
            Announcement {
                version: 200,
                target: LINUX_X86_64,
                board: 0,
                image: package,
            }
            .encode()
        };
        for round in 0..FAILURES {
            u.hear(&announce([9; 32]), holder());
            assert_eq!(u.state, State::Fetching, "round {round}");
            for _ in 0..=MISSES {
                u.miss();
            }
            assert_eq!(u.state, State::Failed);
            u.state = State::Idle;
        }
        u.hear(&announce([9; 32]), holder());
        assert_eq!(u.state, State::Idle, "shunned after {FAILURES} failures");
        // Another package is still tried, and the list stays small.
        u.hear(&announce([8; 32]), holder());
        assert_eq!(u.state, State::Fetching);
        u.state = State::Idle;
        for n in 0..40u8 {
            u.client = Some(Client::new(u.policy(), [n; 32]));
            for _ in 0..=MISSES {
                u.miss();
            }
            u.misses = 0;
        }
        assert!(u.failed.len() <= REMEMBERED);
        let _ = fs::remove_dir_all(dir);
    }

    /// Only the newest image of a kind of device stays in the carry folder, and a device carries
    /// images for a few kinds only.
    #[test]
    fn carried_images_are_bounded() {
        let dir = std::env::temp_dir().join(format!("im-upd-carry-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let u = updates(&dir, 100, LINUX_X86_64);
        for version in [1, 2, 3] {
            let image = vec![version as u8; 300];
            let (m, _) = Manifest::for_image(&image, version, 7, 0).unwrap();
            u.keep_carried(m, b"manifest", &image).unwrap();
        }
        let files: Vec<_> = fs::read_dir(u.carry_dir()).unwrap().flatten().collect();
        assert_eq!(files.len(), 2, "one manifest and one image");
        let mut carrier = im_update::fetch::Carrier::default();
        for target in 1..=20u8 {
            let image = vec![target; 300];
            let (m, list) = Manifest::for_image(&image, 5, target, 0).unwrap();
            let bytes = im_update::authorize(&m, &OWNER);
            carrier.add(Held::new(bytes, list, image).unwrap());
        }
        assert_eq!(carrier.manifests().len(), im_update::fetch::MAX_KINDS);
        let _ = fs::remove_dir_all(dir);
    }
}
