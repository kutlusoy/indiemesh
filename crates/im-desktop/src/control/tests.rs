use super::*;
use crate::{net::NoNet, store::Store, text::Lang};
use std::{path::PathBuf, sync::mpsc, thread};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("im-desktop-ctl-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    d
}

fn other_address() -> String {
    let key = Store::open(dir("peer")).unwrap().identity().unwrap().key;
    let text = im_core::address::Address::from_peer_id(&key.peer_id().unwrap()).encode();
    format!("{}.indie", String::from_utf8_lossy(&text))
}

/// Runs the daemon loop on this thread while a client thread talks to it.
fn session(name: &str, client: impl FnOnce(PathBuf) + Send + 'static) {
    let d = dir(name);
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut control = Control::bind(&d).unwrap();
    let (tx, rx) = mpsc::channel();
    let path = d.clone();
    let handle = thread::spawn(move || {
        client(path);
        tx.send(()).unwrap();
    });
    while rx.try_recv().is_err() {
        control.serve_once(&mut app, &mut NoNet).unwrap();
        thread::sleep(Duration::from_millis(2));
    }
    handle.join().unwrap();
    let _ = fs::remove_dir_all(d);
}

#[test]
fn the_commands_work_over_the_channel() {
    let other = other_address();
    session("commands", move |d| {
        assert!(request(&d, &["version"]).unwrap().starts_with("ok\t0."));
        let home = request(&d, &["home"]).unwrap();
        assert!(home.starts_with("ok\nstatus\tsimple.status.not_connected\naddress\t"));
        assert!(home.contains("\nbackup\t1\n"));
        assert_eq!(
            request(&d, &["add", &other, "Berit"]).unwrap(),
            "ok\tsimple.add.done\tname=Berit\n"
        );
        assert_eq!(
            request(&d, &["add", "junk", "x"]).unwrap(),
            "err\tsimple.error.address\n"
        );
        assert!(request(&d, &["home"])
            .unwrap()
            .contains(&format!("contact\tBerit\t{other}\t0\n")));
        assert!(request(&d, &["block", &other]).unwrap().starts_with("ok"));
        assert!(request(&d, &["home"])
            .unwrap()
            .contains(&format!("\t{other}\t1\n")));
        assert!(request(&d, &["unblock", &other]).unwrap().starts_with("ok"));
        assert!(request(&d, &["remove", &other]).unwrap().starts_with("ok"));
        assert_eq!(request(&d, &["backup-later"]).unwrap(), "ok\n");
        assert!(request(&d, &["home"]).unwrap().contains("\nbackup\t0\n"));
        assert!(request(&d, &["recovery-code"]).unwrap().starts_with("ok\t"));
        assert!(request(&d, &["home"]).unwrap().contains("\nrelay\t1\n"));
        assert_eq!(request(&d, &["relay", "0"]).unwrap(), "ok\n");
        assert!(request(&d, &["home"]).unwrap().contains("\nrelay\t0\n"));
        assert_eq!(request(&d, &["relay", "1"]).unwrap(), "ok\n");
        assert_eq!(
            request(&d, &["relay", "x"]).unwrap(),
            "err\tsimple.error.retry\n"
        );
        assert_eq!(request(&d, &["settings", "1", "0"]).unwrap(), "ok\n");
        assert_eq!(
            request(&d, &["settings", "2", "0"]).unwrap(),
            "err\tsimple.error.retry\n"
        );
        assert_eq!(
            request(&d, &["connect", "127.0.0.1:1"]).unwrap(),
            "err\tsimple.error.connect\n"
        );
        assert_eq!(request(&d, &["nope"]).unwrap(), "err\tsimple.error.retry\n");
        assert_eq!(
            request(&d, &["home", "extra"]).unwrap(),
            "err\tsimple.error.retry\n"
        );
    });
}

#[test]
fn a_wrong_token_or_a_broken_request_gets_no_answer() {
    session("token", |d| {
        let port: u16 = fs::read_to_string(d.join(PORT_FILE))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        for bad in [
            "00\thome\n".to_owned(),
            "\thome\n".to_owned(),
            format!(
                "{}\n",
                fs::read_to_string(d.join(TOKEN_FILE)).unwrap().trim()
            ),
        ] {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(bad.as_bytes()).unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            assert!(out.is_empty(), "{bad:?}");
        }
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(&vec![b'a'; MAX_LINE + 10]).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        assert!(out.is_empty());
        assert!(request(&d, &["version"]).is_ok());
        assert!(request(&d, &["add", "a\tb", "c"]).is_err());
    });
}

#[test]
fn quit_is_remembered_and_the_files_are_private() {
    let d = dir("quit");
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut control = Control::bind(&d).unwrap();
    assert_eq!(
        control.port().to_string(),
        fs::read_to_string(d.join(PORT_FILE)).unwrap()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(d.join(TOKEN_FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let token = fs::read_to_string(d.join(TOKEN_FILE)).unwrap();
    assert_eq!(token.len(), 64);
    assert!(!control.quit_requested());
    assert_eq!(
        control
            .handle(&mut app, &mut NoNet, &format!("{token}\tquit"))
            .as_deref(),
        Some("ok\n")
    );
    assert!(control.quit_requested());
    assert_eq!(control.handle(&mut app, &mut NoNet, "bad\tquit"), None);
    let _ = fs::remove_dir_all(d);
}
