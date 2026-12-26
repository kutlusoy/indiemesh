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
    fn run(&self, program: &str, args: &[&str], input: &[u8]) -> io::Result<(bool, Vec<u8>)> {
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
                (true, vec![])
            }
            "lookup" => match store.get(&folder) {
                Some(v) => (true, v.clone()),
                None => (false, vec![]),
            },
            _ => {
                store.remove(&folder);
                (true, vec![])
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
    fn run(&self, program: &str, args: &[&str], input: &[u8]) -> io::Result<(bool, Vec<u8>)> {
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
