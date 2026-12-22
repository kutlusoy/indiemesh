//! The local control channel (IM-0048): one request line per connection on
//! 127.0.0.1, guarded by a token file.

use crate::{
    model::{App, Note},
    net::Dialer,
};
use std::{
    fs,
    io::{self, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    time::Duration,
};

const MAX_LINE: usize = 4096;
const TIMEOUT: Duration = Duration::from_secs(1);
pub const PORT_FILE: &str = "control.port";
pub const TOKEN_FILE: &str = "control.token";

pub struct Control {
    listener: TcpListener,
    token: String,
    quit: bool,
}

fn private_write(path: &Path, text: &str) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())
}

fn equal(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

impl Control {
    /// Listens on a free local port and writes the port and token files.
    pub fn bind(dir: &Path) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).map_err(|e| io::Error::other(e.to_string()))?;
        let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        private_write(&dir.join(TOKEN_FILE), &token)?;
        private_write(
            &dir.join(PORT_FILE),
            &listener.local_addr()?.port().to_string(),
        )?;
        Ok(Self {
            listener,
            token,
            quit: false,
        })
    }

    pub fn port(&self) -> u16 {
        self.listener.local_addr().map_or(0, |a| a.port())
    }

    /// True after a valid `quit` request.
    pub fn quit_requested(&self) -> bool {
        self.quit
    }

    /// Serves at most one waiting connection. Returns whether one was served.
    pub fn serve_once(&mut self, app: &mut App, net: &mut dyn Dialer) -> io::Result<bool> {
        let (mut stream, _) = match self.listener.accept() {
            Ok(pair) => pair,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(e) => return Err(e),
        };
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        if let Some(line) = read_line(&mut stream) {
            if let Some(answer) = self.handle(app, net, &line) {
                let _ = stream.write_all(answer.as_bytes());
            }
        }
        Ok(true)
    }

    /// The answer to one request line, or None when it is to be dropped.
    pub fn handle(&mut self, app: &mut App, net: &mut dyn Dialer, line: &str) -> Option<String> {
        let mut fields = line.split('\t');
        if !equal(fields.next()?, &self.token) {
            return None;
        }
        let command = fields.next()?;
        let args: Vec<&str> = fields.collect();
        Some(match (command, args.as_slice()) {
            ("version", []) => format!("ok\t{}\n", crate::VERSION),
            ("home", []) => home(app, net),
            ("add", [address, name]) => note(&app.add_contact(address, name)),
            ("block", [address]) => note(&app.block(address)),
            ("unblock", [address]) => note(&app.unblock(address)),
            ("remove", [address]) => note(&app.remove_contact(address)),
            ("connect", [target]) => note(&net.connect(app, target)),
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
                self.quit = true;
                "ok\n".into()
            }
            _ => err("simple.error.retry"),
        })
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
        "ok\nstatus\t{}\naddress\t{}\nbackup\t{}\nbridge\t{}\nexpert\t{}\nvisible\t{}\n",
        home.status_key,
        home.my_address,
        u8::from(home.offer_backup),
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

fn read_line(stream: &mut TcpStream) -> Option<String> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(1) => {
                if byte[0] == b'\n' {
                    return String::from_utf8(line).ok();
                }
                if line.len() >= MAX_LINE {
                    return None;
                }
                line.push(byte[0]);
            }
            _ => return None,
        }
    }
}

/// Client side: sends one command to the daemon whose files are in `dir`
/// and returns the whole answer.
pub fn request(dir: &Path, command: &[&str]) -> io::Result<String> {
    let port: u16 = fs::read_to_string(dir.join(PORT_FILE))?
        .trim()
        .parse()
        .map_err(|_| io::Error::other("bad control.port"))?;
    let token = fs::read_to_string(dir.join(TOKEN_FILE))?;
    if command.iter().any(|f| f.contains(['\t', '\n', '\r'])) {
        return Err(io::Error::other("control characters in the request"));
    }
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut line = token.trim().to_owned();
    for field in command {
        line.push('\t');
        line.push_str(field);
    }
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    if answer.is_empty() {
        return Err(io::Error::other("the daemon refused the request"));
    }
    Ok(answer)
}

#[cfg(test)]
mod tests;
