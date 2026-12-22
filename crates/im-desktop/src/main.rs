use im_desktop::{
    cli,
    control::{self, Control},
    model::App,
    service::{self, Scope, Systemd},
    store::{self, Store},
    text::{Lang, Text},
    VERSION,
};
use std::{path::PathBuf, process::ExitCode, time::Duration};

const HELP: &str = "indiemesh: a node of the IndieMesh network

usage: indiemesh [--data-dir DIR] <command>

  run                      run the node in the foreground
  status                   show the state of a running node
  address                  print your address
  contacts                 list contacts
  contacts add ADDRESS NAME
  contacts block|unblock|remove ADDRESS
  backup                   print the recovery code (keep it secret)
  backup done              mark the backup as made
  stop                     stop a running node
  service install|uninstall|start|stop|status [--system]
                           run the node in the background (Linux, systemd);
                           --system for the whole machine, needs sudo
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
            if refs == ["run"] {
                run(dir, text)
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

fn run(dir: PathBuf, text: Text) -> ExitCode {
    let lang = text.lang();
    let go = || -> std::io::Result<()> {
        let mut app = App::open(Store::open(&dir)?, lang)?;
        let mut control = Control::bind(&dir)?;
        println!(
            "indiemesh {VERSION} running, address {}",
            app.home().my_address
        );
        while !control.quit_requested() {
            app.tick(Duration::from_millis(20));
            if !control.serve_once(&mut app)? {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Ok(())
    };
    match go() {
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
                println!("{line}");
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
        ["contacts", "add", address, name] => note(&["add", address, name]),
        ["contacts", verb @ ("block" | "unblock" | "remove"), address] => note(&[verb, address]),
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
        ["stop"] => match ask(dir, &["quit"]) {
            Ok(_) => ExitCode::SUCCESS,
            Err(e) => fail(&e),
        },
        _ => usage(),
    }
}

fn service_command(verb: &str, rest: &[&str], dir: PathBuf) -> ExitCode {
    if !cfg!(target_os = "linux") {
        return fail("services are only supported on Linux in this version");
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
