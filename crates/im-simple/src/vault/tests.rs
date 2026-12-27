use super::*;
use std::{cell::RefCell, collections::HashMap};

/// A fake `secret-tool`: one stored value per folder, like the real one.
#[derive(Default)]
struct Fake {
    store: RefCell<HashMap<String, Vec<u8>>>,
    calls: RefCell<Vec<Vec<String>>>,
    broken: bool,
}

impl Run for Fake {
    fn run(&self, program: &str, args: &[&str], input: &[u8]) -> io::Result<(i32, Vec<u8>)> {
        assert_eq!(program, "secret-tool");
        if self.broken {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        self.calls
            .borrow_mut()
            .push(args.iter().map(|a| a.to_string()).collect());
        let folder = args.last().unwrap().to_string();
        let mut store = self.store.borrow_mut();
        Ok(match args[0] {
            "store" => {
                store.insert(folder, input.to_vec());
                (0, vec![])
            }
            "lookup" => match store.get(&folder) {
                Some(v) => (0, v.clone()),
                None => (1, vec![]),
            },
            _ => {
                store.remove(&folder);
                (0, vec![])
            }
        })
    }
}

#[test]
fn a_secret_is_stored_read_and_cleared_per_folder() {
    let a = SecretTool::with(Path::new("/a"), "identity", Fake::default());
    assert_eq!(a.load().unwrap(), None);
    a.save(b"secret").unwrap();
    assert_eq!(a.load().unwrap().as_deref(), Some(&b"secret"[..]));
    a.clear().unwrap();
    assert_eq!(a.load().unwrap(), None);
}

#[test]
fn two_folders_do_not_share_an_identity() {
    let fake = Fake::default();
    let a = SecretTool {
        account: "/a".into(),
        kind: "identity",
        runner: &fake,
    };
    let b = SecretTool {
        account: "/b".into(),
        kind: "identity",
        runner: &fake,
    };
    a.save(b"one").unwrap();
    assert_eq!(b.load().unwrap(), None);
}

#[test]
fn the_secret_never_appears_in_the_arguments() {
    let tool = SecretTool::with(Path::new("/a"), "identity", Fake::default());
    tool.save(b"topsecret").unwrap();
    assert!(tool
        .runner
        .calls
        .borrow()
        .iter()
        .flatten()
        .all(|arg| !arg.contains("topsecret")));
}

#[test]
fn a_missing_tool_is_an_error_not_an_empty_store() {
    let tool = SecretTool::with(
        Path::new("/a"),
        "identity",
        Fake {
            broken: true,
            ..Fake::default()
        },
    );
    assert!(tool.load().is_err());
    assert!(tool.save(b"x").is_err());
}

impl<T: Run> Run for &T {
    fn run(&self, program: &str, args: &[&str], input: &[u8]) -> io::Result<(i32, Vec<u8>)> {
        (**self).run(program, args, input)
    }
}

#[test]
fn two_secrets_under_one_key_do_not_open_as_each_other() {
    let dir = std::env::temp_dir().join(format!("im-vault-two-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let key = [7u8; 32];
    let identity = Sealed::new(&dir, key);
    let update = Sealed::named(&dir, key, "update.sealed", b"IndieMesh/update-secret/v1");
    identity.save(b"one").unwrap();
    update.save(b"two").unwrap();
    assert_eq!(identity.load().unwrap(), Some(b"one".to_vec()));
    assert_eq!(update.load().unwrap(), Some(b"two".to_vec()));
    // The files swapped: the context text keeps them apart.
    let wrong = Sealed::named(&dir, key, "update.sealed", b"IndieMesh/identity/v1");
    assert!(wrong.load().is_err());
    let _ = std::fs::remove_dir_all(dir);
}

/// A fake `security`: one entry per account, `-i` reads the add command from standard input.
#[derive(Default)]
struct FakeKeychain {
    store: RefCell<HashMap<String, String>>,
    calls: RefCell<Vec<String>>,
}

impl Run for FakeKeychain {
    fn run(&self, program: &str, args: &[&str], input: &[u8]) -> io::Result<(i32, Vec<u8>)> {
        assert_eq!(program, "security");
        self.calls.borrow_mut().push(args.join(" "));
        let mut store = self.store.borrow_mut();
        Ok(match args[0] {
            "-i" => {
                let line = String::from_utf8(input.to_vec()).unwrap();
                let from = line.find(" -a ").unwrap() + 4;
                let to = line.find(" -l ").unwrap();
                let account = line[from + 1..to - 1]
                    .replace("\\\"", "\"")
                    .replace("\\\\", "\\");
                let hex = line.trim().rsplit(' ').next().unwrap().to_string();
                store.insert(account, hex);
                (0, vec![])
            }
            "find-generic-password" => match store.get(args[4]) {
                Some(v) => (0, format!("{v}\n").into_bytes()),
                None => (KEYCHAIN_MISSING, vec![]),
            },
            _ => {
                store.remove(args[4]);
                (0, vec![])
            }
        })
    }
}

#[test]
fn the_keychain_stores_reads_and_clears_a_secret_and_keeps_it_out_of_the_arguments() {
    let key = Keychain::with(
        Path::new("/a \"b\""),
        "update-secret",
        FakeKeychain::default(),
    );
    assert_eq!(key.load().unwrap(), None);
    key.save(&[0, 1, 0xfe, 0xff]).unwrap();
    assert_eq!(
        key.load().unwrap().as_deref(),
        Some(&[0, 1, 0xfe, 0xff][..])
    );
    assert!(key
        .runner
        .calls
        .borrow()
        .iter()
        .all(|call| !call.contains("0001feff")));
    key.save(b"new").unwrap();
    assert_eq!(key.load().unwrap().as_deref(), Some(&b"new"[..]));
    key.clear().unwrap();
    assert_eq!(key.load().unwrap(), None);
}

#[test]
fn a_folder_name_with_a_line_break_cannot_be_used_for_the_keychain() {
    let key = Keychain::with(Path::new("/a\nb"), "identity", FakeKeychain::default());
    assert!(key.save(b"x").is_err());
}

/// A store that answers with a fixed exit code, as a locked keychain or a stopped service does.
struct Fixed(i32, &'static [u8]);

impl Run for Fixed {
    fn run(&self, _: &str, _: &[&str], _: &[u8]) -> io::Result<(i32, Vec<u8>)> {
        Ok((self.0, self.1.to_vec()))
    }
}

#[test]
fn a_locked_or_refusing_store_is_an_error_and_never_an_empty_store() {
    let locked = Keychain::with(Path::new("/a"), "update-secret", Fixed(36, b""));
    assert!(locked.load().is_err());
    assert!(locked.clear().is_err());
    let missing = Keychain::with(Path::new("/a"), "update-secret", Fixed(44, b""));
    assert_eq!(missing.load().unwrap(), None);
    assert!(missing.clear().is_ok());
    let damaged = Keychain::with(Path::new("/a"), "update-secret", Fixed(0, b"xyz\n"));
    assert!(damaged.load().is_err());
    let service = SecretTool::with(Path::new("/a"), "identity", Fixed(2, b""));
    assert!(service.load().is_err());
    assert!(service.clear().is_err());
    let none = SecretTool::with(Path::new("/a"), "identity", Fixed(1, b""));
    assert_eq!(none.load().unwrap(), None);
}
