//! The files of the desktop app (IM-0047 section 4): the identity as the
//! recovery code in text form, and the saved state of the simple mode.

use im_core::identity::IdentityKey;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const IDENTITY: &str = "identity.key";
const STATE: &str = "state.bin";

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

pub struct Store {
    dir: PathBuf,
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
    pub fn open(dir: impl Into<PathBuf>) -> io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        Ok(Self { dir })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn identity_path(&self) -> PathBuf {
        self.dir.join(IDENTITY)
    }

    pub fn has_identity(&self) -> bool {
        self.identity_path().exists()
    }

    /// Loads the identity, or makes a new one on the first start.
    pub fn identity(&self) -> io::Result<Loaded> {
        let path = self.identity_path();
        if path.exists() {
            let text = fs::read(&path)?;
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
        write_private(&path, &code[..], true)?;
        let key = IdentityKey::from_seed(&seed)
            .map_err(|_| io::Error::other("generated an invalid key"))?;
        Ok(Loaded { key, created: true })
    }

    /// The recovery code of the stored identity, for the backup screen.
    pub fn recovery_code(&self) -> io::Result<String> {
        let text = fs::read(self.identity_path())?;
        let seed = im_backup::code::decode(&text)
            .map_err(|e| io::Error::other(format!("unreadable identity file: {e:?}")))?;
        Ok(String::from_utf8_lossy(&im_backup::code::display(&seed)[..]).into_owned())
    }

    /// Replaces the identity with the one of a recovery code (restore). The
    /// saved state is removed: it belongs to the old identity.
    pub fn restore_identity(&self, code: &str) -> Result<(), RestoreError> {
        let seed = im_backup::code::decode(code.as_bytes()).map_err(|_| RestoreError::Code)?;
        IdentityKey::from_seed(&seed).map_err(|_| RestoreError::Code)?;
        let display = im_backup::code::display(&seed);
        write_private(&self.identity_path(), &display[..], false).map_err(RestoreError::Io)?;
        let _ = fs::remove_file(self.dir.join(STATE));
        Ok(())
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
}
