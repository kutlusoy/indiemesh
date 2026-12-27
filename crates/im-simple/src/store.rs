//! The files of the desktop app (IM-Clients: desktop): the identity as the
//! recovery code in text form, and the saved state of the simple mode.

use crate::vault::{self, Vault};
use im_core::identity::IdentityKey;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const IDENTITY: &str = "identity.key";
const STATE: &str = "state.bin";
/// Present while the identity lives in the secret store of the system: a
/// store that does not answer then stops the start instead of making a new
/// identity.
const IN_VAULT: &str = "identity.vault";
const SECRETS_IN_VAULT: &str = "contacts.vault";

/// The data folder of the current user, from the environment.
pub fn data_dir() -> io::Result<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let path = if cfg!(windows) {
        var("APPDATA").map(|p| p.join("IndieMesh"))
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|p| p.join("Library/Application Support/IndieMesh"))
    } else {
        var("XDG_DATA_HOME")
            .or_else(|| var("HOME").map(|p| p.join(".local/share")))
            .map(|p| p.join("indiemesh"))
    };
    path.ok_or_else(|| io::Error::other("no data folder: HOME or APPDATA is not set"))
}

/// Starts the text of a backup file.
pub const BACKUP_PREFIX: &str = "indiemesh-backup:";

pub struct Store {
    dir: PathBuf,
    vault: Option<Box<dyn Vault + Send>>,
    /// The shared secrets of paired contacts, kept apart from `state.bin`.
    secrets: Option<Box<dyn Vault + Send>>,
}

/// An identity loaded or made by `Store::identity`.
pub struct Loaded {
    pub key: IdentityKey,
    /// True when the file was made just now: the app shows the backup offer.
    pub created: bool,
}

fn write_private(path: &Path, bytes: &[u8], create_new: bool) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true);
    if create_new {
        options.create_new(true);
    } else {
        options.create(true).truncate(true);
    }
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

impl Store {
    /// A store that keeps the identity in a file only.
    pub fn open(dir: impl Into<PathBuf>) -> io::Result<Self> {
        Self::open_with(dir, None)
    }

    /// A store for the person's own data folder: the identity goes to the
    /// secret store of the system when there is one. A folder chosen with
    /// `--data-dir` or `INDIEMESH_DIR` (a second node, a service) keeps its
    /// identity in the file, as does `INDIEMESH_IDENTITY=file`.
    pub fn for_user(dir: impl Into<PathBuf>) -> io::Result<Self> {
        let dir = dir.into();
        let own = data_dir().is_ok_and(|d| d == dir)
            && std::env::var_os("INDIEMESH_DIR").is_none()
            && std::env::var_os("INDIEMESH_IDENTITY").is_none_or(|v| v != "file");
        let vault = own.then(|| vault::system(&dir)).flatten();
        let secrets = own
            .then(|| vault::system_for(&dir, "contact-secrets"))
            .flatten();
        Ok(Self::open_with(dir, vault)?.with_secret_vault(secrets))
    }

    /// A store whose identity is sealed under `key`, held by the host.
    pub fn with_key(dir: impl Into<PathBuf>, key: [u8; 32]) -> io::Result<Self> {
        let dir = dir.into();
        let vault = Box::new(vault::Sealed::new(&dir, key));
        let secrets = Box::new(vault::Sealed::named(
            &dir,
            key,
            "contacts.sealed",
            b"IndieMesh/contacts/v1",
        ));
        Ok(Self::open_with(dir, Some(vault))?.with_secret_vault(Some(secrets)))
    }

    /// Keeps the shared secrets of contacts in `vault` instead of in the state file.
    pub fn with_secret_vault(mut self, vault: Option<Box<dyn Vault + Send>>) -> Self {
        self.secrets = vault;
        self
    }

    pub fn open_with(
        dir: impl Into<PathBuf>,
        vault: Option<Box<dyn Vault + Send>>,
    ) -> io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        Ok(Self {
            dir,
            vault,
            secrets: None,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn identity_path(&self) -> PathBuf {
        self.dir.join(IDENTITY)
    }

    fn marker(&self) -> PathBuf {
        self.dir.join(IN_VAULT)
    }

    /// The identity text, from the secret store or the file.
    fn read_identity(&self) -> io::Result<Option<Vec<u8>>> {
        if let Some(vault) = &self.vault {
            let kept = self.marker().exists();
            match vault.load() {
                Ok(Some(text)) => return Ok(Some(text)),
                Ok(None) if kept => {}
                Err(_) if kept => {}
                _ => return self.read_file(),
            }
            return Err(io::Error::other(
                "the identity is in the secret store of the system, which did not give it; nothing was changed",
            ));
        } else if self.marker().exists() && !self.identity_path().exists() {
            return Err(io::Error::other(
                "the identity is in the secret store of the system, which is not available here",
            ));
        }
        self.read_file()
    }

    fn read_file(&self) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.identity_path()) {
            Ok(text) => {
                self.move_to_vault(&text);
                Ok(Some(text))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Puts the identity into the secret store and removes the file, but only
    /// after reading it back. Any failure leaves the file as it is.
    fn move_to_vault(&self, text: &[u8]) -> bool {
        let Some(vault) = &self.vault else {
            return false;
        };
        let stored = vault.save(text).is_ok()
            && matches!(vault.load(), Ok(Some(back)) if back == text)
            && fs::write(self.marker(), b"").is_ok();
        if stored {
            let _ = fs::remove_file(self.identity_path());
        }
        stored
    }

    /// Writes a new identity: into the secret store if possible, else the file.
    fn write_identity(&self, text: &[u8], replace: bool) -> io::Result<()> {
        if self.move_to_vault(text) {
            return Ok(());
        }
        if let Some(vault) = &self.vault {
            let _ = vault.clear();
        }
        let _ = fs::remove_file(self.marker());
        write_private(&self.identity_path(), text, !replace)
    }

    pub fn has_identity(&self) -> bool {
        self.marker().exists() || self.identity_path().exists()
    }

    /// Loads the identity, or makes a new one on the first start.
    pub fn identity(&self) -> io::Result<Loaded> {
        if let Some(text) = self.read_identity()? {
            let seed = im_backup::code::decode(&text)
                .map_err(|e| io::Error::other(format!("unreadable identity file: {e:?}")))?;
            let key = IdentityKey::from_seed(&seed)
                .map_err(|_| io::Error::other("identity file holds an invalid key"))?;
            return Ok(Loaded {
                key,
                created: false,
            });
        }
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).map_err(|e| io::Error::other(e.to_string()))?;
        let code = im_backup::code::display(&seed);
        self.write_identity(&code[..], false)?;
        let key = IdentityKey::from_seed(&seed)
            .map_err(|_| io::Error::other("generated an invalid key"))?;
        Ok(Loaded { key, created: true })
    }

    /// The recovery code of the stored identity, for the backup screen.
    pub fn recovery_code(&self) -> io::Result<String> {
        let text = self
            .read_identity()?
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let seed = im_backup::code::decode(&text)
            .map_err(|e| io::Error::other(format!("unreadable identity file: {e:?}")))?;
        Ok(String::from_utf8_lossy(&im_backup::code::display(&seed)[..]).into_owned())
    }

    /// The identity as the text of a backup file, locked with `password`
    /// (Argon2id, ChaCha20-Poly1305): `indiemesh-backup:` and hex.
    pub fn backup_file(&self, password: &str) -> io::Result<String> {
        let text = self
            .read_identity()?
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let seed = im_backup::code::decode(&text)
            .map_err(|e| io::Error::other(format!("unreadable identity file: {e:?}")))?;
        let entropy = |out: &mut [u8]| getrandom::fill(out).map_err(|_| im_backup::EntropyError);
        let file = im_backup::file::export(
            &seed,
            password.as_bytes(),
            im_backup::file::Params::DEFAULT,
            entropy,
        )
        .map_err(|e| io::Error::other(format!("{e:?}")))?;
        let hex: String = file.iter().map(|b| format!("{b:02x}")).collect();
        Ok(format!("{BACKUP_PREFIX}{hex}"))
    }

    /// The identity split into `count` shares, any `threshold` of which
    /// restore it (Shamir, `im-backup`), each as text to write down or send.
    pub fn backup_shares(&self, threshold: u8, count: u8) -> io::Result<Vec<String>> {
        let text = self
            .read_identity()?
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let seed = im_backup::code::decode(&text)
            .map_err(|e| io::Error::other(format!("unreadable identity file: {e:?}")))?;
        let entropy = |out: &mut [u8]| getrandom::fill(out).map_err(|_| im_backup::EntropyError);
        let shares = im_backup::shares::split(&seed, threshold, count, entropy)
            .map_err(|e| io::Error::other(format!("{e:?}")))?;
        Ok(shares
            .iter()
            .map(|s| String::from_utf8_lossy(&s.display()[..]).into_owned())
            .collect())
    }

    /// Replaces the identity with the one of a recovery code, or of a backup
    /// file text and its password (`indiemesh-backup:HEX PASSWORD`). The
    /// saved state is removed: it belongs to the old identity.
    pub fn restore_identity(&self, code: &str) -> Result<(), RestoreError> {
        let seed = Self::seed_of(code)?;
        let display = im_backup::code::display(&seed);
        self.write_identity(&display[..], true)
            .map_err(RestoreError::Io)?;
        let _ = fs::remove_file(self.dir.join(STATE));
        if let Some(vault) = &self.secrets {
            let _ = vault.clear();
        }
        let _ = fs::remove_file(self.dir.join(SECRETS_IN_VAULT));
        Ok(())
    }

    /// The address that a recovery code (or backup file text) opens, without changing anything:
    /// shown before a restore, so that shares of different splits or a wrong file are noticed.
    pub fn preview_identity(code: &str) -> Result<String, RestoreError> {
        let seed = Self::seed_of(code)?;
        let peer = IdentityKey::from_seed(&seed)
            .and_then(|k| k.peer_id())
            .map_err(|_| RestoreError::Code)?;
        Ok(im_app::easy::host_text(
            &im_core::address::Address::from_peer_id(&peer),
        ))
    }

    fn seed_of(code: &str) -> Result<im_backup::Seed, RestoreError> {
        let code = code.trim();
        let seed = match code.strip_prefix(BACKUP_PREFIX) {
            Some(rest) => {
                let (hex, password) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                let password = password.trim_start();
                let bytes: Option<Vec<u8>> = (hex.len() % 2 == 0 && hex.is_ascii())
                    .then(|| {
                        (0..hex.len() / 2)
                            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok())
                            .collect()
                    })
                    .flatten();
                let bytes = bytes.ok_or(RestoreError::Code)?;
                im_backup::file::import(&bytes, password.as_bytes())
                    .map_err(|_| RestoreError::Code)?
            }
            None => {
                // Shares of 64 characters each, written one after the other.
                let clean: Vec<u8> = code.bytes().filter(u8::is_ascii_alphanumeric).collect();
                if clean.len() >= 2 * im_backup::shares::TEXT_LEN
                    && clean.len().is_multiple_of(im_backup::shares::TEXT_LEN)
                {
                    let shares: Result<Vec<_>, _> = clean
                        .chunks(im_backup::shares::TEXT_LEN)
                        .map(im_backup::shares::Share::decode)
                        .collect();
                    let shares = shares.map_err(|_| RestoreError::Code)?;
                    im_backup::shares::combine(&shares).map_err(|_| RestoreError::Code)?
                } else {
                    im_backup::code::decode(code.as_bytes()).map_err(|_| RestoreError::Code)?
                }
            }
        };
        IdentityKey::from_seed(&seed).map_err(|_| RestoreError::Code)?;
        Ok(seed)
    }

    /// The record of contact secrets from the secret store: `None` when they are not kept there.
    /// A store that holds them but does not answer is an error, never an empty answer: the next
    /// save would otherwise overwrite them.
    pub fn load_secrets(&self) -> io::Result<Option<Vec<u8>>> {
        let Some(vault) = &self.secrets else {
            return Ok(None);
        };
        if !self.dir.join(SECRETS_IN_VAULT).exists() {
            return Ok(None);
        }
        match vault.load() {
            Ok(Some(bytes)) => Ok(Some(bytes)),
            _ => Err(io::Error::other(
                "the shared secrets of the contacts are in the secret store, which did not give them; nothing was changed",
            )),
        }
    }

    /// Puts the record into the secret store, read back before it counts. False when the
    /// secrets stay in the state file (no secret store, or nothing to keep yet).
    pub fn save_secrets(&self, record: &[u8]) -> bool {
        let Some(vault) = &self.secrets else {
            return false;
        };
        let marker = self.dir.join(SECRETS_IN_VAULT);
        if record.is_empty() && !marker.exists() {
            return false;
        }
        let record = if record.is_empty() {
            &[0, 0][..]
        } else {
            record
        };
        vault.save(record).is_ok()
            && matches!(vault.load(), Ok(Some(back)) if back == record)
            && fs::write(&marker, b"").is_ok()
    }

    /// True when the secret store holds the secrets of the contacts and is the one that counts at
    /// the next start.
    pub fn secrets_in_vault(&self) -> bool {
        self.secrets.is_some() && self.dir.join(SECRETS_IN_VAULT).exists()
    }

    pub fn load_state(&self) -> io::Result<Option<Vec<u8>>> {
        match fs::read(self.dir.join(STATE)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Writes the state through a temporary file, so a crash leaves the old
    /// state or the new one, never half of it.
    pub fn save_state(&self, bytes: &[u8]) -> io::Result<()> {
        let tmp = self.dir.join("state.bin.tmp");
        write_private(&tmp, bytes, false)?;
        fs::rename(&tmp, self.dir.join(STATE))
    }
}

#[derive(Debug)]
pub enum RestoreError {
    /// The code is mistyped or not a recovery code.
    Code,
    Io(io::Error),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("im-desktop-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_identity_is_made_once_and_reloaded() {
        let dir = temp("identity");
        let store = Store::open(&dir).unwrap();
        assert!(!store.has_identity());
        let first = store.identity().unwrap();
        assert!(first.created);
        let second = store.identity().unwrap();
        assert!(!second.created);
        assert_eq!(first.key.peer_id().unwrap(), second.key.peer_id().unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.join(IDENTITY))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
            assert_eq!(
                fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_code_tells_its_address_before_anything_is_restored() {
        let (a, b) = (temp("preview-a"), temp("preview-b"));
        let (one, two) = (Store::open(&a).unwrap(), Store::open(&b).unwrap());
        let key = one.identity().unwrap().key;
        let mine = two.identity().unwrap().key.peer_id().unwrap();
        let shown = Store::preview_identity(&one.recovery_code().unwrap()).unwrap();
        let address = im_core::address::Address::from_peer_id(&key.peer_id().unwrap());
        assert_eq!(shown, im_app::easy::host_text(&address));
        assert!(Store::preview_identity("not a code").is_err());
        // Nothing was changed by looking.
        assert_eq!(two.identity().unwrap().key.peer_id().unwrap(), mine);
        let note =
            crate::model::App::restore(&two, &format!("preview:{}", one.recovery_code().unwrap()));
        assert!(note.ok && note.key == "simple.restore.preview" && note.args[0].1 == shown);
        assert_eq!(two.identity().unwrap().key.peer_id().unwrap(), mine);
        let _ = (fs::remove_dir_all(a), fs::remove_dir_all(b));
    }

    #[test]
    fn restoring_a_code_replaces_the_identity_and_drops_the_old_state() {
        let (a, b) = (temp("restore-a"), temp("restore-b"));
        let (one, two) = (Store::open(&a).unwrap(), Store::open(&b).unwrap());
        let original = one.identity().unwrap().key.peer_id().unwrap();
        two.identity().unwrap();
        two.save_state(b"old").unwrap();
        two.restore_identity(&one.recovery_code().unwrap()).unwrap();
        assert_eq!(two.identity().unwrap().key.peer_id().unwrap(), original);
        assert_eq!(two.load_state().unwrap(), None);
        assert!(matches!(
            two.restore_identity("not a code"),
            Err(RestoreError::Code)
        ));
        assert_eq!(two.identity().unwrap().key.peer_id().unwrap(), original);
        let _ = (fs::remove_dir_all(a), fs::remove_dir_all(b));
    }

    #[test]
    fn a_backup_file_restores_the_account_only_with_its_password() {
        let (a, b) = (temp("file-a"), temp("file-b"));
        let one = Store::open(&a).unwrap();
        let original = one.identity().unwrap().key.peer_id().unwrap();
        let file = one.backup_file("correct horse").unwrap();
        assert!(file.starts_with(BACKUP_PREFIX));
        let two = Store::open(&b).unwrap();
        two.identity().unwrap();
        two.save_state(b"old").unwrap();
        assert!(matches!(
            two.restore_identity(&format!("{file} wrong")),
            Err(RestoreError::Code)
        ));
        assert!(matches!(
            two.restore_identity(&file),
            Err(RestoreError::Code)
        ));
        assert!(matches!(
            two.restore_identity(&format!("{}zz correct horse", &file[..file.len() - 2])),
            Err(RestoreError::Code)
        ));
        assert!(two.load_state().unwrap().is_some());
        two.restore_identity(&format!("{file}\ncorrect horse"))
            .unwrap();
        assert_eq!(two.identity().unwrap().key.peer_id().unwrap(), original);
        assert_eq!(two.load_state().unwrap(), None);
        assert!(one.backup_file("").is_err());
        let _ = (fs::remove_dir_all(a), fs::remove_dir_all(b));
    }

    #[test]
    fn shares_given_to_friends_restore_the_account_when_enough_come_together() {
        let (a, b) = (temp("share-a"), temp("share-b"));
        let one = Store::open(&a).unwrap();
        let original = one.identity().unwrap().key.peer_id().unwrap();
        let shares = one.backup_shares(2, 3).unwrap();
        assert_eq!(shares.len(), 3);
        assert!(one.backup_shares(1, 3).is_err());
        let two = Store::open(&b).unwrap();
        two.identity().unwrap();
        assert!(matches!(
            two.restore_identity(&shares[0]),
            Err(RestoreError::Code)
        ));
        two.restore_identity(&format!("{}\n{}", shares[2], shares[0]))
            .unwrap();
        assert_eq!(two.identity().unwrap().key.peer_id().unwrap(), original);
        let mut broken = shares[1].clone();
        broken.replace_range(0..1, if broken.starts_with('a') { "b" } else { "a" });
        assert!(matches!(
            two.restore_identity(&format!("{} {broken}", shares[0])),
            Err(RestoreError::Code)
        ));
        let _ = (fs::remove_dir_all(a), fs::remove_dir_all(b));
    }

    #[test]
    fn the_state_round_trips_and_a_missing_file_is_none() {
        let dir = temp("state");
        let store = Store::open(&dir).unwrap();
        assert_eq!(store.load_state().unwrap(), None);
        store.save_state(b"one").unwrap();
        store.save_state(b"two").unwrap();
        assert_eq!(store.load_state().unwrap().as_deref(), Some(&b"two"[..]));
        assert!(!dir.join("state.bin.tmp").exists());
        let _ = fs::remove_dir_all(dir);
    }

    use std::sync::{Arc, Mutex};

    /// A vault in memory that can be made to fail or to forget.
    #[derive(Clone, Default)]
    struct Memory {
        value: Arc<Mutex<Option<Vec<u8>>>>,
        broken: Arc<Mutex<bool>>,
    }

    impl Vault for Memory {
        fn load(&self) -> io::Result<Option<Vec<u8>>> {
            if *self.broken.lock().unwrap() {
                return Err(io::Error::other("no secret store"));
            }
            Ok(self.value.lock().unwrap().clone())
        }
        fn save(&self, secret: &[u8]) -> io::Result<()> {
            if *self.broken.lock().unwrap() {
                return Err(io::Error::other("no secret store"));
            }
            *self.value.lock().unwrap() = Some(secret.to_vec());
            Ok(())
        }
        fn clear(&self) -> io::Result<()> {
            *self.value.lock().unwrap() = None;
            Ok(())
        }
    }

    fn with_vault(dir: &Path, vault: &Memory) -> Store {
        Store::open_with(dir, Some(Box::new(vault.clone()))).unwrap()
    }

    #[test]
    fn a_new_identity_goes_to_the_secret_store_and_not_to_a_file() {
        let dir = temp("vault-new");
        let vault = Memory::default();
        let store = with_vault(&dir, &vault);
        let first = store.identity().unwrap();
        assert!(first.created && vault.value.lock().unwrap().is_some());
        assert!(!dir.join(IDENTITY).exists());
        let again = with_vault(&dir, &vault).identity().unwrap();
        assert_eq!(first.key.peer_id().unwrap(), again.key.peer_id().unwrap());
        assert!(store.recovery_code().is_ok());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn an_existing_file_moves_into_the_secret_store() {
        let dir = temp("vault-move");
        let id = Store::open(&dir)
            .unwrap()
            .identity()
            .unwrap()
            .key
            .peer_id()
            .unwrap();
        let vault = Memory::default();
        let moved = with_vault(&dir, &vault).identity().unwrap();
        assert_eq!(moved.key.peer_id().unwrap(), id);
        assert!(vault.value.lock().unwrap().is_some());
        assert!(!dir.join(IDENTITY).exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn without_a_working_secret_store_the_file_is_used() {
        let dir = temp("vault-broken");
        let vault = Memory::default();
        *vault.broken.lock().unwrap() = true;
        let store = with_vault(&dir, &vault);
        let first = store.identity().unwrap();
        assert!(dir.join(IDENTITY).exists() && !dir.join(IN_VAULT).exists());
        let again = store.identity().unwrap();
        assert_eq!(first.key.peer_id().unwrap(), again.key.peer_id().unwrap());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_silent_secret_store_never_leads_to_a_new_identity() {
        let dir = temp("vault-silent");
        let vault = Memory::default();
        with_vault(&dir, &vault).identity().unwrap();
        *vault.value.lock().unwrap() = None;
        assert!(with_vault(&dir, &vault).identity().is_err());
        *vault.broken.lock().unwrap() = true;
        assert!(with_vault(&dir, &vault).identity().is_err());
        assert!(Store::open(&dir).unwrap().identity().is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_restore_replaces_the_identity_in_the_secret_store() {
        let (a, b) = (temp("vault-ra"), temp("vault-rb"));
        let other = Store::open(&a).unwrap();
        let id = other.identity().unwrap().key.peer_id().unwrap();
        let vault = Memory::default();
        let store = with_vault(&b, &vault);
        store.identity().unwrap();
        store
            .restore_identity(&other.recovery_code().unwrap())
            .unwrap();
        assert_eq!(store.identity().unwrap().key.peer_id().unwrap(), id);
        assert!(!b.join(IDENTITY).exists());
        let _ = (fs::remove_dir_all(a), fs::remove_dir_all(b));
    }

    #[test]
    fn a_sealed_identity_is_not_on_disk_in_the_clear_and_needs_its_key() {
        let dir = temp("sealed");
        let first = Store::with_key(&dir, [7; 32]).unwrap().identity().unwrap();
        assert!(first.created);
        assert!(!dir.join(IDENTITY).exists());
        let sealed = fs::read(dir.join("identity.sealed")).unwrap();
        let id = first.key.peer_id().unwrap();
        assert!(!sealed
            .windows(id.as_bytes().len())
            .any(|w| w == id.as_bytes()));
        let again = Store::with_key(&dir, [7; 32]).unwrap().identity().unwrap();
        assert_eq!(first.key.peer_id().unwrap(), again.key.peer_id().unwrap());
        assert!(!again.created);
        // A wrong key never makes a new identity.
        assert!(Store::with_key(&dir, [8; 32]).unwrap().identity().is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_plain_file_identity_moves_under_the_key() {
        let dir = temp("sealed-move");
        let plain = Store::open(&dir).unwrap().identity().unwrap();
        assert!(dir.join(IDENTITY).exists());
        let moved = Store::with_key(&dir, [9; 32]).unwrap().identity().unwrap();
        assert_eq!(plain.key.peer_id().unwrap(), moved.key.peer_id().unwrap());
        assert!(!dir.join(IDENTITY).exists());
        assert!(dir.join("identity.sealed").exists());
        let _ = fs::remove_dir_all(dir);
    }
}
