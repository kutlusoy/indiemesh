//! Where the identity is kept besides a plain file (IM-Clients: desktop): the
//! secret store of the system. The file stays the fallback.

use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305,
};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// A place for one secret. `load` gives `None` when nothing is stored.
pub trait Vault {
    fn load(&self) -> io::Result<Option<Vec<u8>>>;
    fn save(&self, secret: &[u8]) -> io::Result<()>;
    fn clear(&self) -> io::Result<()>;
}

/// The vault of this system for the data folder `dir`, if the system has one.
pub fn system(dir: &Path) -> Option<Box<dyn Vault + Send>> {
    system_for(dir, "identity")
}

/// The same for another secret of the program, named by `kind` (`update-secret`).
pub fn system_for(dir: &Path, kind: &'static str) -> Option<Box<dyn Vault + Send>> {
    #[cfg(windows)]
    {
        Some(Box::new(dpapi::Dpapi::named(dir, kind)))
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android")))]
    {
        Some(Box::new(SecretTool::new(dir, kind)))
    }
    #[cfg(target_os = "macos")]
    {
        Some(Box::new(Keychain::new(dir, kind)))
    }
    #[cfg(target_os = "android")]
    {
        let _ = (dir, kind);
        None
    }
}

/// The identity in a file, encrypted under a key the host holds (on Android a
/// key wrapped by the Keystore, which never leaves the device): a copy of the
/// folder alone reveals nothing. Layout: 12 octet nonce, then the encrypted
/// secret with its tag.
pub struct Sealed {
    path: PathBuf,
    key: zeroize::Zeroizing<[u8; 32]>,
    aad: &'static [u8],
}

const SEALED_FILE: &str = "identity.sealed";
const AAD: &[u8] = b"IndieMesh/identity/v1";

impl Sealed {
    pub fn new(dir: &Path, key: [u8; 32]) -> Self {
        Self::named(dir, key, SEALED_FILE, AAD)
    }

    /// Another secret under the same key: its own file and its own context text, so a sealed
    /// file of one kind never opens as the other.
    pub fn named(dir: &Path, key: [u8; 32], file: &str, aad: &'static [u8]) -> Self {
        Self {
            path: dir.join(file),
            key: zeroize::Zeroizing::new(key),
            aad,
        }
    }

    fn cipher(&self) -> ChaCha20Poly1305 {
        ChaCha20Poly1305::new(&(*self.key).into())
    }
}

impl Vault for Sealed {
    fn load(&self) -> io::Result<Option<Vec<u8>>> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let (nonce, body) = bytes
            .split_at_checked(12)
            .ok_or_else(|| io::Error::other("the sealed identity is damaged"))?;
        let nonce: [u8; 12] = nonce.try_into().expect("12 octets");
        self.cipher()
            .decrypt(
                &nonce.into(),
                Payload {
                    msg: body,
                    aad: self.aad,
                },
            )
            .map(Some)
            .map_err(|_| io::Error::other("the sealed identity does not open with this key"))
    }

    fn save(&self, secret: &[u8]) -> io::Result<()> {
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce).map_err(|_| io::Error::other("no randomness"))?;
        let body = self
            .cipher()
            .encrypt(
                &nonce.into(),
                Payload {
                    msg: secret,
                    aad: self.aad,
                },
            )
            .map_err(|_| io::Error::other("could not seal the identity"))?;
        let mut out = nonce.to_vec();
        out.extend(body);
        let tmp = self.path.with_extension("tmp");
        fs::write(&tmp, out)?;
        fs::rename(&tmp, &self.path)
    }

    fn clear(&self) -> io::Result<()> {
        match fs::remove_file(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// How a program is run: the program, its arguments and what it reads on
/// standard input. The answer is its exit code (-1 when it was killed) and what it printed.
pub trait Run {
    fn run(&self, program: &str, args: &[&str], input: &[u8]) -> io::Result<(i32, Vec<u8>)>;
}

pub struct Process;

impl Run for Process {
    fn run(&self, program: &str, args: &[&str], input: &[u8]) -> io::Result<(i32, Vec<u8>)> {
        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdin = child.stdin.take().expect("piped");
        let input = input.to_vec();
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let out = child.wait_with_output()?;
        let _ = writer.join();
        Ok((out.status.code().unwrap_or(-1), out.stdout))
    }
}

/// The keychain of macOS through the command `security`. The secret is kept as hexadecimal text
/// and goes through standard input to `security -i`, never through the argument list.
pub struct Keychain<R: Run = Process> {
    account: String,
    kind: &'static str,
    runner: R,
}

impl Keychain {
    pub fn new(dir: &Path, kind: &'static str) -> Self {
        Self::with(dir, kind, Process)
    }
}

impl<R: Run> Keychain<R> {
    pub fn with(dir: &Path, kind: &'static str, runner: R) -> Self {
        Self {
            account: dir.to_string_lossy().into_owned(),
            kind,
            runner,
        }
    }

    fn quoted(text: &str) -> io::Result<String> {
        if text.contains(['\n', '\r', '\0']) {
            return Err(io::Error::other("the folder name cannot be used"));
        }
        Ok(format!(
            "\"{}\"",
            text.replace('\\', "\\\\").replace('"', "\\\"")
        ))
    }

    fn service(&self) -> String {
        format!("indiemesh-{}", self.kind)
    }
}

/// The exit code of `security` for an item that does not exist (errSecItemNotFound).
const KEYCHAIN_MISSING: i32 = 44;

impl<R: Run> Vault for Keychain<R> {
    fn load(&self) -> io::Result<Option<Vec<u8>>> {
        let (service, account) = (self.service(), &self.account);
        let (code, out) = self.runner.run(
            "security",
            &["find-generic-password", "-s", &service, "-a", account, "-w"],
            b"",
        )?;
        // Only "no such item" means that nothing is stored; a locked or refusing keychain is
        // an error, so that no secret is made anew over one that exists.
        match code {
            0 => {}
            KEYCHAIN_MISSING => return Ok(None),
            _ => return Err(io::Error::other("the keychain cannot be read")),
        }
        let text = String::from_utf8_lossy(&out);
        let text = text.trim();
        if text.is_empty() || !text.len().is_multiple_of(2) || !text.is_ascii() {
            return Err(io::Error::other("the keychain entry is damaged"));
        }
        (0..text.len() / 2)
            .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16))
            .collect::<Result<Vec<u8>, _>>()
            .map(Some)
            .map_err(|_| io::Error::other("the keychain entry is damaged"))
    }

    fn save(&self, secret: &[u8]) -> io::Result<()> {
        let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        let command = format!(
            "add-generic-password -U -s {} -a {} -l \"IndieMesh\" -w {hex}\n",
            Self::quoted(&self.service())?,
            Self::quoted(&self.account)?
        );
        let (code, _) = self.runner.run("security", &["-i"], command.as_bytes())?;
        (code == 0)
            .then_some(())
            .ok_or_else(|| io::Error::other("the keychain refused the secret"))
    }

    fn clear(&self) -> io::Result<()> {
        let (service, account) = (self.service(), &self.account);
        let (code, _) = self.runner.run(
            "security",
            &["delete-generic-password", "-s", &service, "-a", account],
            b"",
        )?;
        match code {
            0 | KEYCHAIN_MISSING => Ok(()),
            _ => Err(io::Error::other("the keychain did not remove the secret")),
        }
    }
}

/// The Secret Service of the desktop (GNOME Keyring, KWallet) through the
/// command `secret-tool`. The secret goes through standard input, never
/// through the argument list.
pub struct SecretTool<R: Run = Process> {
    account: String,
    kind: &'static str,
    runner: R,
}

impl SecretTool {
    pub fn new(dir: &Path, kind: &'static str) -> Self {
        Self::with(dir, kind, Process)
    }
}

impl<R: Run> SecretTool<R> {
    pub fn with(dir: &Path, kind: &'static str, runner: R) -> Self {
        Self {
            account: dir.to_string_lossy().into_owned(),
            kind,
            runner,
        }
    }

    fn attributes(&self) -> [&str; 4] {
        ["indiemesh", self.kind, "folder", &self.account]
    }
}

impl<R: Run> Vault for SecretTool<R> {
    fn load(&self) -> io::Result<Option<Vec<u8>>> {
        let mut args = vec!["lookup"];
        args.extend(self.attributes());
        let (code, out) = self.runner.run("secret-tool", &args, b"")?;
        // `secret-tool lookup` ends with 1 and prints nothing when no item matches. Any other
        // failure (no service, a locked store) is an error and never an empty store.
        match code {
            0 if !out.is_empty() => Ok(Some(out)),
            0 | 1 if out.is_empty() => Ok(None),
            _ => Err(io::Error::other("the secret store cannot be read")),
        }
    }

    fn save(&self, secret: &[u8]) -> io::Result<()> {
        let mut args = vec!["store", "--label=IndieMesh identity"];
        args.extend(self.attributes());
        let (code, _) = self.runner.run("secret-tool", &args, secret)?;
        (code == 0)
            .then_some(())
            .ok_or_else(|| io::Error::other("the secret store refused the identity"))
    }

    fn clear(&self) -> io::Result<()> {
        let mut args = vec!["clear"];
        args.extend(self.attributes());
        let (code, _) = self.runner.run("secret-tool", &args, b"")?;
        match code {
            0 | 1 => Ok(()),
            _ => Err(io::Error::other(
                "the secret store did not remove the secret",
            )),
        }
    }
}

/// Leaves only the current Windows user with access to `path`: inherited rights go, the user gets
/// full control. Other systems already made the file private with the mode 0600.
pub fn restrict_to_owner(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        let user = std::env::var("USERNAME").map_err(|_| io::Error::other("no user name"))?;
        let status = Command::new("icacls")
            .arg(path)
            .args(["/inheritance:r", "/grant:r"])
            .arg(format!("{user}:F"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if !status.success() {
            return Err(io::Error::other("icacls refused"));
        }
    }
    let _ = path;
    Ok(())
}

#[cfg(windows)]
mod dpapi {
    use super::Vault;
    use std::{fs, io, path::PathBuf, ptr};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB},
    };

    /// The identity protected with the Windows account of the user: the file
    /// `identity.dpapi` is useless to another account or another computer.
    pub struct Dpapi {
        path: PathBuf,
    }

    impl Dpapi {
        pub fn named(dir: &std::path::Path, kind: &str) -> Self {
            Self {
                path: dir.join(format!("{kind}.dpapi")),
            }
        }
    }

    fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: bytes.len() as u32,
            pbData: bytes.as_ptr() as *mut u8,
        }
    }

    fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        // SAFETY: the system allocated `cbData` bytes at `pbData`; they are
        // copied and the allocation is released once.
        unsafe {
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData as _);
            bytes
        }
    }

    impl Vault for Dpapi {
        fn load(&self) -> io::Result<Option<Vec<u8>>> {
            let sealed = match fs::read(&self.path) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e),
            };
            let input = blob(&sealed);
            let mut out = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: ptr::null_mut(),
            };
            // SAFETY: `input` points to `sealed`, which lives through the call.
            let ok = unsafe {
                CryptUnprotectData(
                    &input,
                    ptr::null_mut(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    0,
                    &mut out,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Some(take(out)))
        }

        fn save(&self, secret: &[u8]) -> io::Result<()> {
            let input = blob(secret);
            let mut out = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: ptr::null_mut(),
            };
            // SAFETY: `input` points to `secret`, which lives through the call.
            let ok = unsafe {
                CryptProtectData(
                    &input,
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    0,
                    &mut out,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            let sealed = take(out);
            let tmp = self.path.with_extension("tmp");
            fs::write(&tmp, sealed)?;
            fs::rename(tmp, &self.path)
        }

        fn clear(&self) -> io::Result<()> {
            match fs::remove_file(&self.path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests;
