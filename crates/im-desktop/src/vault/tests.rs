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
    let a = SecretTool::with(Path::new("/a"), Fake::default());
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
        runner: &fake,
    };
    let b = SecretTool {
        account: "/b".into(),
        runner: &fake,
    };
    a.save(b"one").unwrap();
    assert_eq!(b.load().unwrap(), None);
}

#[test]
fn the_secret_never_appears_in_the_arguments() {
    let tool = SecretTool::with(Path::new("/a"), Fake::default());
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
