//! The owner secret of autonomous relay updates (doc/IM-Releases.md, owner-authorized updates):
//! 32 random octets kept as 64 hexadecimal digits in `update.secret` beside the program. It is
//! made or imported once, read at every start and written into the boards that are flashed.
//! It never goes into a log, an argument or an image.

use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const FILE: &str = "update.secret";

/// The folder of the program, so that the file is found whatever the working directory is.
pub fn folder() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Exactly 64 hexadecimal digits, one final line end allowed, and not all zero.
pub fn parse(text: &str) -> Result<[u8; 32], String> {
    let t = text.strip_suffix('\n').unwrap_or(text);
    let t = t.strip_suffix('\r').unwrap_or(t);
    if t.len() != 64 || !t.is_ascii() {
        return Err("The secret is 64 hexadecimal digits.".into());
    }
    let mut out = [0u8; 32];
    for (n, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&t[2 * n..2 * n + 2], 16)
            .map_err(|_| "The secret is 64 hexadecimal digits.".to_string())?;
    }
    if out == [0; 32] {
        return Err("An all-zero secret is not accepted.".into());
    }
    Ok(out)
}

pub fn hex(key: &[u8; 32]) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

/// For comparing two installations by eye: the first 8 octets of SHA-256 of the secret.
pub fn fingerprint(key: &[u8; 32]) -> String {
    Sha256::digest(key)[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn generate() -> Result<[u8; 32], String> {
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).map_err(|e| format!("No randomness: {e}"))?;
    if key == [0; 32] {
        return Err("No randomness.".into());
    }
    Ok(key)
}

pub enum State {
    Missing,
    Stored([u8; 32]),
    /// Present but unusable: never overwritten silently.
    Broken(String),
}

pub fn load(dir: &Path) -> State {
    let path = dir.join(FILE);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => State::Missing,
        Err(e) => State::Broken(format!("{}: {e}", path.display())),
        Ok(m) if !m.is_file() => State::Broken(format!("{} is not a plain file.", path.display())),
        Ok(_) => match std::fs::read_to_string(&path) {
            Ok(t) => match parse(&t) {
                Ok(k) => State::Stored(k),
                Err(e) => State::Broken(format!("{}: {e}", path.display())),
            },
            Err(e) => State::Broken(format!("{}: {e}", path.display())),
        },
    }
}

/// On Windows only the current user keeps access to the file (Unix gets the mode 0600 at creation).
fn restrict_to_owner(path: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let user = std::env::var("USERNAME").map_err(|_| std::io::Error::other("no user name"))?;
        let ok = std::process::Command::new("icacls")
            .arg(path)
            .args(["/inheritance:r", "/grant:r"])
            .arg(format!("{user}:F"))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?
            .success();
        if !ok {
            return Err(std::io::Error::other("icacls refused"));
        }
    }
    let _ = path;
    Ok(())
}

fn write(path: &Path, key: &[u8; 32], new_only: bool) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    if new_only {
        options.create_new(true);
    } else {
        options.create(true).truncate(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    restrict_to_owner(path)?;
    file.write_all(hex(key).as_bytes())?;
    file.write_all(b"\n")?;
    file.sync_all()
}

/// Stores the first secret; refuses to touch a file that is already there.
pub fn create(dir: &Path, key: &[u8; 32]) -> Result<(), String> {
    let path = dir.join(FILE);
    write(&path, key, true).map_err(|e| format!("{}: {e}", path.display()))
}

/// Replaces the stored secret (the owner confirmed it): the new file is written and synced
/// beside the old one and then renamed over it, so a failure leaves the old secret.
pub fn replace(dir: &Path, key: &[u8; 32]) -> Result<(), String> {
    let path = dir.join(FILE);
    let temp = dir.join(format!("{FILE}.new"));
    let _ = std::fs::remove_file(&temp);
    write(&temp, key, true)
        .and_then(|()| std::fs::rename(&temp, &path))
        .map_err(|e| {
            let _ = std::fs::remove_file(&temp);
            format!("{}: {e}", path.display())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("im-flasher-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn only_a_clean_secret_is_taken() {
        let k = [0xAB; 32];
        assert_eq!(parse(&hex(&k)), Ok(k));
        assert_eq!(parse(&format!("{}\r\n", hex(&k))), Ok(k));
        for bad in [
            "".to_string(),
            "ab".repeat(31),
            "ab".repeat(33),
            "zz".repeat(32),
            "00".repeat(32),
            format!(" {}", hex(&k)),
            format!("{}\n\n", hex(&k)),
        ] {
            assert!(parse(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_fingerprint_is_sixteen_digits_and_not_the_secret() {
        let f = fingerprint(&[1; 32]);
        assert_eq!(f.len(), 16);
        assert!(!hex(&[1; 32]).contains(&f));
    }

    #[test]
    fn it_is_created_once_replaced_atomically_and_never_recreated_over_damage() {
        let d = dir("life");
        assert!(matches!(load(&d), State::Missing));
        let a = generate().unwrap();
        create(&d, &a).unwrap();
        assert!(matches!(load(&d), State::Stored(k) if k == a));
        assert!(create(&d, &[2; 32]).is_err());
        assert!(matches!(load(&d), State::Stored(k) if k == a));
        replace(&d, &[3; 32]).unwrap();
        assert!(matches!(load(&d), State::Stored(k) if k == [3; 32]));
        assert!(!d.join("update.secret.new").exists());
        std::fs::write(d.join(FILE), "damaged").unwrap();
        assert!(matches!(load(&d), State::Broken(_)));
        assert_eq!(std::fs::read_to_string(d.join(FILE)).unwrap(), "damaged");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            replace(&d, &[4; 32]).unwrap();
            let mode = std::fs::metadata(d.join(FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_file_is_not_followed() {
        let d = dir("link");
        std::fs::write(d.join("other"), hex(&[5; 32])).unwrap();
        std::os::unix::fs::symlink(d.join("other"), d.join(FILE)).unwrap();
        assert!(matches!(load(&d), State::Broken(_)));
        let _ = std::fs::remove_dir_all(&d);
    }
}
