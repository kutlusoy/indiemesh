//! The one line commands and their answers (IM-0048 section 2), without the
//! transport: the desktop daemon reaches them through a local socket, the
//! Android app through a function call.

use crate::model::{App, Note};

/// What the commands can ask of the network side.
pub trait Dialer {
    fn connect(&mut self, app: &mut App, target: &str) -> Note;
    /// Whether this node announces itself on the local network.
    fn visible(&self) -> bool {
        false
    }
    fn set_visible(&mut self, _on: bool) {}
    /// Offers a local TCP service (`host:port`, loopback only) on the mesh
    /// under `name` (IM-0051 section 7).
    fn expose(&mut self, _app: &mut App, _name: &str, _target: &str) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// Makes service `name` of the person at `address` appear on a local
    /// loopback port.
    fn dial(&mut self, _app: &mut App, _address: &str, _name: &str, _port: &str) -> Note {
        Note::failure("simple.bridge.failed")
    }
    /// People seen on the local network: address text and socket.
    fn nearby(&self) -> Vec<(String, String)> {
        Vec::new()
    }
}

/// For tests and for apps that need no network of their own.
pub struct NoNet;

impl Dialer for NoNet {
    fn connect(&mut self, _app: &mut App, _target: &str) -> Note {
        Note::failure("simple.error.connect")
    }
}

/// The answer to one command. `quit` is set by the command `quit`.
pub fn run(
    app: &mut App,
    net: &mut dyn Dialer,
    command: &str,
    args: &[&str],
    quit: &mut bool,
) -> String {
    match (command, args) {
        ("version", []) => format!("ok\t{}\n", crate::VERSION),
        ("home", []) => home(app, net),
        ("add", [address, name]) => note(&app.add_contact(address, name)),
        ("block", [address]) => note(&app.block(address)),
        ("unblock", [address]) => note(&app.unblock(address)),
        ("remove", [address]) => note(&app.remove_contact(address)),
        ("connect", [target]) => note(&net.connect(app, target)),
        ("expose", [name, target]) => note(&net.expose(app, name, target)),
        ("dial", [address, name, port]) => note(&net.dial(app, address, name, port)),
        ("visible", [on]) if flag(on).is_some() => {
            net.set_visible(flag(on) == Some(true));
            "ok\n".into()
        }
        ("nearby", []) => {
            let mut out = String::from("ok\n");
            for (address, socket) in net.nearby() {
                out.push_str(&format!("nearby\t{address}\t{socket}\n"));
            }
            out
        }
        ("recovery-code", []) => match app.recovery_code() {
            Ok(code) => format!("ok\t{code}\n"),
            Err(_) => err("simple.error.retry"),
        },
        ("relay", [on]) if flag(on).is_some() => {
            app.set_relaying(flag(on) == Some(true));
            "ok\n".into()
        }
        ("backup-later", []) => {
            app.backup_later();
            "ok\n".into()
        }
        ("backup-done", []) => note(&app.backup_done()),
        ("settings", [bridge, expert]) if flag(bridge).is_some() && flag(expert).is_some() => {
            app.set_relay_and_bridge(flag(bridge) == Some(true), flag(expert) == Some(true));
            "ok\n".into()
        }
        ("quit", []) => {
            *quit = true;
            "ok\n".into()
        }
        _ => err("simple.error.retry"),
    }
}

fn flag(text: &str) -> Option<bool> {
    match text {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

fn err(key: &str) -> String {
    format!("err\t{key}\n")
}

fn note(note: &Note) -> String {
    note_line(note)
}

/// A note as the one line of the answers.
pub fn note_line(note: &Note) -> String {
    let mut out = format!("{}\t{}", if note.ok { "ok" } else { "err" }, note.key);
    for (name, value) in &note.args {
        out.push_str(&format!(
            "\t{name}={}",
            value.replace(['\t', '\n', '\r'], " ")
        ));
    }
    out.push('\n');
    out
}

fn home(app: &App, net: &dyn Dialer) -> String {
    let home = app.home();
    let mut out = format!(
        "ok\nstatus\t{}\naddress\t{}\nbackup\t{}\nrelay\t{}\nbridge\t{}\nexpert\t{}\nvisible\t{}\n",
        home.status_key,
        home.my_address,
        u8::from(home.offer_backup),
        u8::from(app.easy().settings().relaying),
        u8::from(app.easy().settings().internet_bridge),
        u8::from(app.easy().settings().expert),
        u8::from(net.visible())
    );
    for row in home.contacts {
        let flags = u8::from(row.blocked) | (u8::from(row.online) << 1);
        let name = row.name.replace(['\t', '\n', '\r'], " ");
        out.push_str(&format!("contact\t{name}\t{}\t{flags}\n", row.address));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{store::Store, text::Lang};

    #[test]
    fn commands_answer_without_any_transport() {
        let dir = std::env::temp_dir().join(format!("im-simple-cmd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut app = App::open(Store::open(&dir).unwrap(), Lang::En).unwrap();
        let mut quit = false;
        let mut ask = |command: &str, args: &[&str], quit: &mut bool| {
            run(&mut app, &mut NoNet, command, args, quit)
        };
        assert_eq!(
            ask("version", &[], &mut quit),
            format!("ok\t{}\n", crate::VERSION)
        );
        assert!(ask("home", &[], &mut quit).starts_with("ok\nstatus\t"));
        assert_eq!(ask("nonsense", &[], &mut quit), "err\tsimple.error.retry\n");
        assert!(!quit);
        assert_eq!(ask("quit", &[], &mut quit), "ok\n");
        assert!(quit);
        let _ = std::fs::remove_dir_all(dir);
    }
}
