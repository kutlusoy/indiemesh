//! Installing the node as a background service (clients/desktop section 5).
//! Linux: a systemd unit, per user by default or for the whole machine.
//! Uninstalling never touches the data folder or the identity.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const UNIT: &str = "indiemesh.service";
/// Data folder of the system service (systemd `StateDirectory`).
pub const SYSTEM_DATA: &str = "/var/lib/indiemesh";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    User,
    System,
}

#[derive(Debug)]
pub enum ServiceError {
    /// A path holds a character that cannot be written into a unit file.
    Path,
    /// Root is needed (system scope).
    Permission,
    /// systemctl failed; its command line and exit state.
    Command(String),
    Io(io::Error),
}

impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Path => f.write_str("the path holds a character that a service file cannot hold"),
            Self::Permission => f.write_str("this needs administrator rights (run it with sudo)"),
            Self::Command(c) => write!(f, "failed: {c}"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

fn quoted(path: &Path) -> Result<String, ServiceError> {
    let text = path.to_str().ok_or(ServiceError::Path)?;
    if text
        .chars()
        .any(|c| matches!(c, '"' | '\\' | '%' | '$') || c.is_control())
    {
        return Err(ServiceError::Path);
    }
    Ok(format!("\"{text}\""))
}

/// The text of the unit file.
pub fn unit_text(scope: Scope, exe: &Path, data: &Path) -> Result<String, ServiceError> {
    let exec = format!("{} --data-dir {} run", quoted(exe)?, quoted(data)?);
    let mut out = String::from(
        "[Unit]\nDescription=IndieMesh node\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\nType=simple\n",
    );
    out.push_str(&format!(
        "ExecStart={exec}\nRestart=on-failure\nRestartSec=5\nNoNewPrivileges=yes\n"
    ));
    out.push_str("RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX\n");
    match scope {
        Scope::User => out.push_str("\n[Install]\nWantedBy=default.target\n"),
        Scope::System => {
            out.push_str("DynamicUser=yes\nStateDirectory=indiemesh\nStateDirectoryMode=0700\n");
            out.push_str(
                "ProtectSystem=strict\nProtectHome=yes\nPrivateTmp=yes\nPrivateDevices=yes\n",
            );
            out.push_str(
                "ProtectKernelTunables=yes\nProtectKernelModules=yes\nProtectControlGroups=yes\n",
            );
            out.push_str(
                "LockPersonality=yes\nMemoryDenyWriteExecute=yes\nRestrictNamespaces=yes\n",
            );
            out.push_str("\n[Install]\nWantedBy=multi-user.target\n");
        }
    }
    Ok(out)
}

/// Where the unit file goes.
pub fn unit_dir(scope: Scope) -> Option<PathBuf> {
    match scope {
        Scope::System => Some(PathBuf::from("/etc/systemd/system")),
        Scope::User => std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|h| PathBuf::from(h).join(".config"))
            })
            .map(|p| p.join("systemd/user")),
    }
}

/// Runs `systemctl` with the arguments; true when it succeeded.
pub type Runner = Box<dyn FnMut(&[&str]) -> io::Result<bool>>;

pub fn real_runner(scope: Scope) -> Runner {
    Box::new(move |args| {
        let mut command = std::process::Command::new("systemctl");
        if scope == Scope::User {
            command.arg("--user");
        }
        Ok(command.args(args).status()?.success())
    })
}

pub struct Systemd {
    scope: Scope,
    dir: PathBuf,
    run: Runner,
}

impl Systemd {
    pub fn new(scope: Scope, dir: PathBuf, run: Runner) -> Self {
        Self { scope, dir, run }
    }

    pub fn system() -> Option<Self> {
        let scope = Scope::System;
        Some(Self::new(scope, unit_dir(scope)?, real_runner(scope)))
    }

    pub fn user() -> Option<Self> {
        let scope = Scope::User;
        Some(Self::new(scope, unit_dir(scope)?, real_runner(scope)))
    }

    fn unit_path(&self) -> PathBuf {
        self.dir.join(UNIT)
    }

    fn systemctl(&mut self, args: &[&str]) -> Result<(), ServiceError> {
        match (self.run)(args) {
            Ok(true) => Ok(()),
            Ok(false) => Err(ServiceError::Command(format!(
                "systemctl {}",
                args.join(" ")
            ))),
            Err(e) => Err(ServiceError::Io(e)),
        }
    }

    fn io(e: io::Error) -> ServiceError {
        if e.kind() == io::ErrorKind::PermissionDenied {
            ServiceError::Permission
        } else {
            ServiceError::Io(e)
        }
    }

    /// Writes the unit, enables it and starts it.
    pub fn install(&mut self, exe: &Path, data: &Path) -> Result<(), ServiceError> {
        let text = unit_text(self.scope, exe, data)?;
        fs::create_dir_all(&self.dir).map_err(Self::io)?;
        fs::write(self.unit_path(), text).map_err(Self::io)?;
        self.systemctl(&["daemon-reload"])?;
        self.systemctl(&["enable", "--now", UNIT])
    }

    /// Stops and removes the service. The data folder is left alone.
    pub fn uninstall(&mut self) -> Result<(), ServiceError> {
        if !self.unit_path().exists() {
            return Ok(());
        }
        let _ = self.systemctl(&["disable", "--now", UNIT]);
        fs::remove_file(self.unit_path()).map_err(Self::io)?;
        self.systemctl(&["daemon-reload"])
    }

    pub fn start(&mut self) -> Result<(), ServiceError> {
        self.systemctl(&["start", UNIT])
    }

    pub fn stop(&mut self) -> Result<(), ServiceError> {
        self.systemctl(&["stop", UNIT])
    }

    pub fn is_installed(&self) -> bool {
        self.unit_path().exists()
    }

    pub fn is_running(&mut self) -> bool {
        self.systemctl(&["is-active", "--quiet", UNIT]).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    fn recorder(ok: bool) -> (Runner, Rc<RefCell<Vec<String>>>) {
        let log = Rc::new(RefCell::new(Vec::new()));
        let inner = log.clone();
        (
            Box::new(move |args| {
                inner.borrow_mut().push(args.join(" "));
                Ok(ok)
            }),
            log,
        )
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("im-desktop-svc-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn user_and_system_units_differ_in_install_target_and_hardening() {
        let exe = Path::new("/opt/indie mesh/indiemesh");
        let user = unit_text(
            Scope::User,
            exe,
            Path::new("/home/a/.local/share/indiemesh"),
        )
        .unwrap();
        assert!(user.contains("ExecStart=\"/opt/indie mesh/indiemesh\" --data-dir \"/home/a/.local/share/indiemesh\" run\n"));
        assert!(user.contains("WantedBy=default.target"));
        assert!(!user.contains("DynamicUser"));
        let system = unit_text(Scope::System, exe, Path::new(SYSTEM_DATA)).unwrap();
        for line in [
            "DynamicUser=yes",
            "StateDirectory=indiemesh",
            "ProtectSystem=strict",
            "NoNewPrivileges=yes",
            "WantedBy=multi-user.target",
        ] {
            assert!(system.contains(line), "{line}");
        }
    }

    #[test]
    fn unsafe_paths_are_refused() {
        for bad in ["/a\"b", "/a%b", "/a\\b", "/a$b", "/a\nb"] {
            assert!(matches!(
                unit_text(Scope::User, Path::new(bad), Path::new("/d")),
                Err(ServiceError::Path)
            ));
        }
    }

    #[test]
    fn install_writes_the_unit_and_enables_it_and_uninstall_keeps_the_data() {
        let (dir, data) = (temp("units"), temp("data"));
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join("identity.key"), "secret").unwrap();
        let (run, log) = recorder(true);
        let mut service = Systemd::new(Scope::User, dir.clone(), run);
        assert!(!service.is_installed());
        service
            .install(Path::new("/usr/bin/indiemesh"), &data)
            .unwrap();
        assert!(service.is_installed());
        assert!(fs::read_to_string(dir.join(UNIT))
            .unwrap()
            .contains("indiemesh"));
        assert_eq!(
            *log.borrow(),
            ["daemon-reload", "enable --now indiemesh.service"]
        );
        service.start().unwrap();
        service.stop().unwrap();
        assert!(service.is_running());
        log.borrow_mut().clear();
        service.uninstall().unwrap();
        assert!(!service.is_installed());
        assert_eq!(
            *log.borrow(),
            ["disable --now indiemesh.service", "daemon-reload"]
        );
        assert_eq!(
            fs::read_to_string(data.join("identity.key")).unwrap(),
            "secret"
        );
        service.uninstall().unwrap();
        let _ = (fs::remove_dir_all(dir), fs::remove_dir_all(data));
    }

    #[test]
    fn a_failing_systemctl_is_reported() {
        let dir = temp("fail");
        let (run, _) = recorder(false);
        let mut service = Systemd::new(Scope::User, dir.clone(), run);
        assert!(matches!(
            service.install(Path::new("/usr/bin/indiemesh"), Path::new("/d")),
            Err(ServiceError::Command(_))
        ));
        assert!(!service.is_running());
        let _ = fs::remove_dir_all(dir);
    }
}
