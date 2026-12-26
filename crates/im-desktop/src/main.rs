#[cfg(not(windows))]
use im_desktop::service::{self, Scope, Systemd};
use im_desktop::{
    cli, control, daemon,
    model::App,
    store::{self, Store},
    text::{Lang, Text},
    VERSION,
};
use std::{path::PathBuf, process::ExitCode};

const HELP: &str = "indiemesh: a node of the IndieMesh network

usage: indiemesh [--data-dir DIR] <command>

  run                      run the node in the foreground
  status                   show the state of a running node
  address                  print your address
  qr                       show your address as a QR code in the terminal
  qr pair                  the same with a fresh shared secret: show it in person only,
                           whoever scans it gets sessions closed to a quantum computer
  connect HOST:PORT        connect to a node (udp:HOST:PORT for UDP)
  network                  list direct neighbours and the number of known routes
  nearby                   list direct neighbours that are not contacts
  expose NAME HOST:PORT    offer a local TCP service (loopback) under NAME
  dial ADDRESS NAME PORT   make NAME of that person appear on 127.0.0.1:PORT
  socks PORT               SOCKS5 proxy on 127.0.0.1:PORT for other programs (0 turns it off)
  relay on|off             help others reach each other (on by default)
  contacts                 list contacts
  chat ADDRESS [TEXT]      send a text to a contact, or show the conversation
  mute ADDRESS | unmute    silence or restore the alert sound of a contact
  ping ADDRESS             ping a contact (a signal, no text)
  send ADDRESS PATH        send a file or picture to a contact
  files ADDRESS            list the files with a contact (id, direction, size, state)
  accept ID | refuse ID    take or decline an offered file
  save ID PATH             copy a received file out
  room new NAME HOURS      make a temporary room, prints its invite
  room join INVITE | leave ID | invite ID | send ID TEXT | log ID
  room                     list the rooms
  contacts add ADDRESS NAME
  contacts block|unblock|remove ADDRESS
  backup                   print the recovery code (keep it secret)
  backup done              mark the backup as made
  stop                     stop a running node
  backup shares NEEDED TOTAL  split the account among friends (restore with NEEDED shares)
  backup file PASSWORD     print a backup file (text) locked with the password
  restore CODE [PASSWORD]  use the account of a recovery code or a backup file text
                           (restore preview:CODE tells the address first)
                           (node must be stopped)
  service install|uninstall|start|stop|status [--system]
                           run the node in the background (Linux: systemd,
                           --system for the whole machine, needs sudo;
                           Windows: a service, needs an administrator prompt)
  --version, --help
";

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut dir = std::env::var_os("INDIEMESH_DIR").map(PathBuf::from);
    if args.first().map(String::as_str) == Some("--data-dir") {
        if args.len() < 2 {
            return usage();
        }
        dir = Some(PathBuf::from(args.remove(1)));
        args.remove(0);
    }
    let text = Text::new(Lang::from_env());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    match refs.as_slice() {
        ["--version"] | ["-V"] => {
            println!("indiemesh {VERSION}");
            ExitCode::SUCCESS
        }
        ["--help"] | ["-h"] | [] => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        _ => {
            let dir = match dir.map_or_else(store::data_dir, Ok) {
                Ok(dir) => dir,
                Err(e) => return fail(&e.to_string()),
            };
            if let ["service", verb, rest @ ..] = refs.as_slice() {
                return service_command(verb, rest, dir);
            }
            if refs == ["run"] || refs == ["run", "--service"] {
                run(dir, text, refs.len() == 2)
            } else {
                client(&dir, &text, &refs)
            }
        }
    }
}

fn usage() -> ExitCode {
    eprint!("{HELP}");
    ExitCode::from(2)
}

fn fail(message: &str) -> ExitCode {
    eprintln!("indiemesh: {message}");
    ExitCode::FAILURE
}

fn run(dir: PathBuf, text: Text, service: bool) -> ExitCode {
    #[cfg(windows)]
    if service {
        return match im_desktop::winservice::dispatch(dir) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(&e.to_string()),
        };
    }
    if service {
        return fail("--service is only for the Windows service");
    }
    let stop = std::sync::atomic::AtomicBool::new(false);
    match daemon::run(&dir, text.lang(), &stop, true) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(&e.to_string()),
    }
}

fn ask(dir: &std::path::Path, command: &[&str]) -> Result<String, String> {
    control::request(dir, command)
        .map_err(|e| format!("no running node found ({e}). Start one with `indiemesh run`."))
}

fn client(dir: &std::path::Path, text: &Text, args: &[&str]) -> ExitCode {
    let note = |command: &[&str]| match ask(dir, command) {
        Ok(answer) => {
            let (ok, line) = cli::render_note(text, &answer);
            if ok {
                if !line.is_empty() {
                    println!("{line}");
                }
                ExitCode::SUCCESS
            } else {
                fail(&line)
            }
        }
        Err(e) => fail(&e),
    };
    let home = || {
        ask(dir, &["home"])
            .and_then(|a| cli::parse_home(text, &a).ok_or_else(|| "unexpected answer".to_owned()))
    };
    match args {
        ["status"] => match home() {
            Ok(h) => {
                print!("{}", cli::render_status(text, &h));
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        ["address"] => match home() {
            Ok(h) => {
                println!("{}", h.address);
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        ["contacts"] => match home() {
            Ok(h) => {
                print!("{}", cli::render_contacts(text, &h));
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        ["connect", target] => note(&["connect", target]),
        ["expose", name, target] => note(&["expose", name, target]),
        ["dial", address, name, port] => note(&["dial", address, name, port]),
        ["socks", port] => note(&["socks-set", port]),
        ["relay", state @ ("on" | "off")] => {
            note(&["relay", if *state == "on" { "1" } else { "0" }])
        }
        ["network"] => match ask(dir, &["network"]) {
            Ok(answer) => {
                for line in answer.lines().skip(1) {
                    println!("{}", line.replace('\t', "  "));
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        ["nearby"] => match ask(dir, &["nearby"]) {
            Ok(answer) => {
                for line in answer.lines().skip(1) {
                    let f: Vec<&str> = line.split('\t').collect();
                    if let ["nearby", address, name] = f.as_slice() {
                        println!("{address}\t{name}");
                    }
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        ["chat", address, words @ ..] if !words.is_empty() => {
            let text = im_simple::command::escape(&words.join(" "));
            note(&["chat-send", address, &text])
        }
        ["chat", address] => match ask(dir, &["chat-log", address, "0"]) {
            Ok(answer) => {
                for line in answer.lines().skip(1) {
                    let f: Vec<&str> = line.split('\t').collect();
                    if let ["msg", _, flags, _, text] = f.as_slice() {
                        let mine = flags.parse::<u8>().unwrap_or(0) & 1 != 0;
                        let text = im_simple::command::unescape(text).replace('\n', " / ");
                        let text = if flags.parse::<u8>().unwrap_or(0) & 4 != 0 {
                            "(ping)".to_owned()
                        } else {
                            text
                        };
                        println!("{} {text}", if mine { ">" } else { "<" });
                    }
                }
                let _ = ask(dir, &["chat-read", address]);
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        ["mute", address] => note(&["mute", address]),
        ["unmute", address] => note(&["unmute", address]),
        ["ping", address] => note(&["chat-ping", address]),
        ["send", address, path] => note(&["file-send", address, path]),
        ["files", address] => match ask(dir, &["files", address]) {
            Ok(answer) => {
                for line in answer.lines().skip(1) {
                    let f: Vec<&str> = line.split('\t').collect();
                    if let ["file", id, out, size, done, state, name] = f.as_slice() {
                        let arrow = if *out == "1" { ">" } else { "<" };
                        let name = im_simple::command::unescape(name);
                        println!("{id} {arrow} {name} {done}/{size} {state}");
                    }
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        ["accept", id] => note(&["file-accept", id]),
        ["refuse", id] => note(&["file-refuse", id]),
        ["save", id, path] => note(&["file-save", id, path]),
        ["room", "new", name, hours] => match ask(dir, &["room-new", name, hours]) {
            Ok(answer) => match answer.trim_end().split_once("invite=") {
                Some((_, link)) => {
                    println!("{link}");
                    ExitCode::SUCCESS
                }
                None => note(&["room-new", name, hours]),
            },
            Err(e) => fail(&e),
        },
        ["room", "join", link] => note(&["room-join", link]),
        ["room", "leave", id] => note(&["room-leave", id]),
        ["room", "invite", id] => match ask(dir, &["room-invite", id]) {
            Ok(answer) => {
                match answer.trim_end().split_once("invite=") {
                    Some((_, link)) => println!("{link}"),
                    None => eprintln!("no such room"),
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        ["room", "send", id, words @ ..] if !words.is_empty() => {
            let text = im_simple::command::escape(&words.join(" "));
            note(&["room-send", id, &text])
        }
        ["room", "log", id] => match ask(dir, &["room-log", id, "0"]) {
            Ok(answer) => {
                for line in answer.lines().skip(1) {
                    let f: Vec<&str> = line.split('\t').collect();
                    if let ["msg", _, flags, _, who, text] = f.as_slice() {
                        let who = if *flags == "1" { "me" } else { who };
                        let text = im_simple::command::unescape(text).replace('\n', " / ");
                        println!("{who}: {text}");
                    }
                }
                let _ = ask(dir, &["room-read", id]);
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        ["room"] | ["rooms"] => match ask(dir, &["rooms"]) {
            Ok(answer) => {
                for line in answer.lines().skip(1) {
                    let f: Vec<&str> = line.split('\t').collect();
                    if let ["room", id, name, _, members, unread] = f.as_slice() {
                        println!("{id}\t{name}\t{members} here\t{unread} new");
                    }
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        ["contacts", "add", address, name] => note(&["add", address, name]),
        ["contacts", verb @ ("block" | "unblock" | "remove"), address] => note(&[verb, address]),
        ["qr", mode @ ..] if mode.is_empty() || mode == ["pair"] => match ask(
            dir,
            &std::iter::once("qr")
                .chain(mode.iter().copied())
                .collect::<Vec<_>>(),
        ) {
            Ok(a) => {
                let rows: Vec<&str> = a.lines().filter_map(|l| l.strip_prefix("qr\t")).collect();
                print!("{}", terminal_code(&rows));
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        },
        ["backup"] => match ask(dir, &["recovery-code"]) {
            Ok(a) => match a.strip_prefix("ok\t") {
                Some(code) => {
                    print!("{code}");
                    ExitCode::SUCCESS
                }
                None => fail("no recovery code"),
            },
            Err(e) => fail(&e),
        },
        ["backup", "done"] => note(&["backup-done"]),
        ["backup", "shares", needed, total] => match ask(dir, &["backup-shares", needed, total]) {
            Ok(answer) => {
                let mut any = false;
                for line in answer.lines() {
                    let f: Vec<&str> = line.split('\t').collect();
                    if let ["share", n, share] = f.as_slice() {
                        println!("{n}\t{share}");
                        any = true;
                    }
                }
                if any {
                    ExitCode::SUCCESS
                } else {
                    fail(text.get("simple.error.share"))
                }
            }
            Err(e) => fail(&e),
        },
        ["backup", "file", password] => match ask(dir, &["backup-file", password]) {
            Ok(answer) => match answer.trim_end().split_once("file=") {
                Some((_, file)) => {
                    println!("{file}");
                    ExitCode::SUCCESS
                }
                None => fail("no backup file"),
            },
            Err(e) => fail(&e),
        },
        ["restore", code, rest @ ..] => {
            let code = &std::iter::once(*code)
                .chain(rest.iter().copied())
                .collect::<Vec<_>>()
                .join(" ");
            if control::request(dir, &["version"]).is_ok() {
                return fail("stop the running node first (`indiemesh stop`)");
            }
            let store = match Store::for_user(dir) {
                Ok(s) => s,
                Err(e) => return fail(&e.to_string()),
            };
            let note = App::restore(&store, code);
            let args: Vec<(&str, &str)> = note.args.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let message = text.format(note.key, &args);
            if note.ok {
                println!("{message}");
                ExitCode::SUCCESS
            } else {
                fail(&message)
            }
        }
        ["restore-address", code, rest @ ..] => {
            let code = std::iter::once(*code)
                .chain(rest.iter().copied())
                .collect::<Vec<_>>()
                .join(" ");
            match Store::preview_identity(&code) {
                Ok(address) => {
                    println!("{address}");
                    ExitCode::SUCCESS
                }
                Err(_) => fail(text.get("simple.restore.wrong")),
            }
        }
        ["stop"] => match ask(dir, &["quit"]) {
            Ok(_) => ExitCode::SUCCESS,
            Err(e) => fail(&e),
        },
        _ => usage(),
    }
}

#[cfg(windows)]
fn service_command(verb: &str, rest: &[&str], _dir: PathBuf) -> ExitCode {
    use im_desktop::winservice as w;
    if !rest.is_empty() {
        return usage();
    }
    let data = match w::data_dir() {
        Ok(d) => d,
        Err(e) => return fail(&e.to_string()),
    };
    let result = match verb {
        "install" => std::env::current_exe().and_then(|exe| w::install(&exe, &data)),
        "uninstall" => w::uninstall(),
        "start" => w::start(),
        "stop" => w::stop(),
        "status" => {
            println!(
                "{}",
                match w::is_running() {
                    Ok(None) => "not installed",
                    Ok(Some(true)) => "running",
                    Ok(Some(false)) => "installed, not running",
                    Err(e) => return fail(&e.to_string()),
                }
            );
            return ExitCode::SUCCESS;
        }
        _ => return usage(),
    };
    match result {
        Ok(()) => {
            match verb {
                "install" => println!(
                    "Installed and started. Data is in {}; use `indiemesh --data-dir \"{}\" status` from an administrator prompt.",
                    data.display(),
                    data.display()
                ),
                "uninstall" => println!("Removed. Your data and your identity were kept."),
                _ => {}
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            let hint = if e.kind() == std::io::ErrorKind::PermissionDenied
                || e.to_string().contains("os error 5")
            {
                " (run it from an administrator prompt)"
            } else {
                ""
            };
            fail(&format!("{e}{hint}"))
        }
    }
}

#[cfg(not(windows))]
fn service_command(verb: &str, rest: &[&str], dir: PathBuf) -> ExitCode {
    if !cfg!(target_os = "linux") {
        return fail("services are not supported on this system");
    }
    let system = match rest {
        [] => false,
        ["--system"] => true,
        _ => return usage(),
    };
    let scope = if system { Scope::System } else { Scope::User };
    let Some(mut svc) = (if system {
        Systemd::system()
    } else {
        Systemd::user()
    }) else {
        return fail("cannot find the service folder: HOME is not set");
    };
    let data = if system {
        PathBuf::from(service::SYSTEM_DATA)
    } else {
        dir
    };
    let result = match verb {
        "install" => std::env::current_exe()
            .map_err(service::ServiceError::Io)
            .and_then(|exe| svc.install(&exe, &data)),
        "uninstall" => svc.uninstall(),
        "start" => svc.start(),
        "stop" => svc.stop(),
        "status" => {
            let state = if !svc.is_installed() {
                "not installed"
            } else if svc.is_running() {
                "running"
            } else {
                "installed, not running"
            };
            println!("{state}");
            return ExitCode::SUCCESS;
        }
        _ => return usage(),
    };
    match result {
        Ok(()) => {
            match (verb, scope) {
                ("install", Scope::User) => println!(
                    "Installed and started. To keep it running without a login: loginctl enable-linger $USER"
                ),
                ("install", Scope::System) => println!(
                    "Installed and started. Data is in {}; use `sudo indiemesh --data-dir {} status`.",
                    service::SYSTEM_DATA,
                    service::SYSTEM_DATA
                ),
                ("uninstall", _) => println!("Removed. Your data and your identity were kept."),
                _ => {}
            }
            ExitCode::SUCCESS
        }
        Err(e) => fail(&e.to_string()),
    }
}

/// Two rows of modules per line with half blocks. Light modules are drawn
/// as blocks, so a terminal with a dark background shows a dark code on a
/// light ground, with a quiet zone around it.
fn terminal_code(rows: &[&str]) -> String {
    let dark = |x: i32, y: i32| {
        usize::try_from(y)
            .ok()
            .and_then(|y| rows.get(y))
            .and_then(|r| usize::try_from(x).ok().and_then(|x| r.as_bytes().get(x)))
            == Some(&b'1')
    };
    let n = rows.len() as i32;
    let mut out = String::new();
    let mut y = -2;
    while y < n + 2 {
        for x in -2..n + 2 {
            out.push(match (dark(x, y), dark(x, y + 1)) {
                (false, false) => '\u{2588}',
                (true, false) => '\u{2584}',
                (false, true) => '\u{2580}',
                (true, true) => ' ',
            });
        }
        out.push('\n');
        y += 2;
    }
    out
}
