use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

fn bin(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_indiemesh"))
        .arg("--data-dir")
        .arg(dir)
        .args(args)
        .env("LC_ALL", "en_US.UTF-8")
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("im-desktop-bin-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn start(dir: &Path) -> Child {
    let child = Command::new(env!("CARGO_BIN_EXE_indiemesh"))
        .arg("--data-dir")
        .arg(dir)
        .arg("run")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while !dir.join("control.port").exists() {
        assert!(Instant::now() < end, "daemon did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(50));
    child
}

#[test]
fn version_and_help_need_no_node() {
    let d = temp("version");
    let (ok, out, _) = bin(&d, &["--version"]);
    assert!(ok && out.starts_with("indiemesh 0."));
    assert!(bin(&d, &["--help"]).1.contains("contacts add ADDRESS NAME"));
    let (ok, _, err) = bin(&d, &["status"]);
    assert!(!ok && err.contains("indiemesh run"));
    assert!(!bin(&d, &["nonsense"]).0);
}

#[test]
fn the_daemon_and_the_command_line_work_together() {
    let d = temp("daemon");
    let mut daemon = start(&d);
    let (ok, status, _) = bin(&d, &["status"]);
    assert!(
        ok && status.contains("Nobody in reach yet") && status.contains(".indie"),
        "{status}"
    );
    let (_, address, _) = bin(&d, &["address"]);
    let address = address.trim().to_owned();
    assert!(address.ends_with(".indie"));

    let other = temp("other");
    let peer = {
        let mut other_daemon = start(&other);
        let a = bin(&other, &["address"]).1.trim().to_owned();
        assert!(bin(&other, &["stop"]).0);
        other_daemon.wait().unwrap();
        a
    };
    let (ok, out, _) = bin(&d, &["contacts", "add", &peer, "Berit"]);
    assert!(ok && out.contains("Berit was added."), "{out}");
    assert!(bin(&d, &["contacts"]).1.contains("Berit"));
    let (ok, _, err) = bin(&d, &["contacts", "add", "junk", "X"]);
    assert!(!ok && err.contains("not an address"));
    let (_, code, _) = bin(&d, &["backup"]);
    assert!(!code.trim().is_empty());
    assert!(bin(&d, &["backup", "done"]).0);
    assert!(!bin(&d, &["status"]).1.contains("Save your account"));

    assert!(bin(&d, &["stop"]).0);
    assert!(daemon.wait().unwrap().success());
    let mut again = start(&d);
    assert_eq!(bin(&d, &["address"]).1.trim(), address);
    assert!(bin(&d, &["contacts"]).1.contains("Berit"));
    assert!(bin(&d, &["stop"]).0);
    again.wait().unwrap();
    let _ = (std::fs::remove_dir_all(d), std::fs::remove_dir_all(other));
}
