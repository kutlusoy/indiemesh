//! The services this node offers on the mesh (IM-Applications: local bridge): a saved list of
//! local TCP programs, each switched on or off, kept in `services.txt` next to the other
//! settings. An enabled entry is an `Expose` of the bridge; the first four enabled ones are also
//! published in the signed service record, the others are reached by name.

use crate::model::App;
use im_app::{
    bridge::{Config as BridgeConfig, Expose},
    Event, ServiceId,
};
use im_core::{
    address::{parse_host, Address},
    identity::PeerId,
};
use std::{
    collections::HashSet,
    fs,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const FILE: &str = "services.txt";
/// Entries in the list, enabled or not.
pub const MAX_SERVICES: usize = 16;
/// Enabled entries that appear in the service record; the record has room for four.
pub const ANNOUNCED: usize = 4;
const MAX_NAME: usize = 64;
const CONTACTS_EVERY: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub mesh: String,
    /// Offered to everybody; otherwise only to the contacts of the user.
    pub everyone: bool,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Problem {
    Invalid,
    Exists,
    Full,
    /// A service for everybody may only point at this machine.
    PublicNeedsLocal,
}

impl Problem {
    pub fn key(self) -> &'static str {
        match self {
            Self::Invalid => "simple.service.invalid",
            Self::Exists => "simple.service.exists",
            Self::Full => "simple.service.full",
            Self::PublicNeedsLocal => "simple.service.public_local",
        }
    }
}

impl Entry {
    pub fn target(&self) -> Option<SocketAddr> {
        Some(SocketAddr::new(
            self.host.parse::<IpAddr>().ok()?,
            self.port,
        ))
    }

    fn check(&self) -> Result<(), Problem> {
        let clean = |s: &str, max: usize| {
            !s.is_empty() && s.len() <= max && !s.contains(['\t', '\n', '\r'])
        };
        let Some(target) = self.target() else {
            return Err(Problem::Invalid);
        };
        if !clean(&self.name, MAX_NAME)
            || !clean(&self.mesh, MAX_NAME)
            || self.mesh.contains(char::is_whitespace)
            || self.port == 0
        {
            return Err(Problem::Invalid);
        }
        if self.everyone && !target.ip().is_loopback() {
            return Err(Problem::PublicNeedsLocal);
        }
        Ok(())
    }
}

pub struct Services {
    path: PathBuf,
    list: Vec<Entry>,
    live: Vec<(String, Expose)>,
    /// Services that were switched off or changed: their connections end at the next `poll`.
    ended: Vec<Expose>,
    /// Mesh names whose listener must stop at the next `poll`.
    released: Vec<ServiceId>,
    contacts: Arc<Mutex<HashSet<PeerId>>>,
    contacts_at: Option<Instant>,
    pending: bool,
}

impl Services {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join(FILE);
        let list = fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .filter_map(parse_line)
            .filter(|e| e.check().is_ok())
            .take(MAX_SERVICES)
            .collect();
        Self {
            path,
            list,
            live: Vec::new(),
            ended: Vec::new(),
            released: Vec::new(),
            contacts: Arc::new(Mutex::new(HashSet::new())),
            contacts_at: None,
            pending: true,
        }
    }

    pub fn list(&self) -> &[Entry] {
        &self.list
    }

    pub fn any_live(&self) -> bool {
        self.list.iter().any(|e| e.enabled)
    }

    /// Adds an entry, or replaces the one named `old` (its mesh name).
    pub fn save(&mut self, old: &str, entry: Entry) -> Result<(), Problem> {
        entry.check()?;
        let at = self.list.iter().position(|e| e.mesh == old);
        if self
            .list
            .iter()
            .enumerate()
            .any(|(i, e)| e.mesh == entry.mesh && Some(i) != at)
        {
            return Err(Problem::Exists);
        }
        match at {
            Some(i) => {
                self.release(old);
                self.release(&entry.mesh);
                self.list[i] = entry;
            }
            None if self.list.len() >= MAX_SERVICES => return Err(Problem::Full),
            None => self.list.push(entry),
        }
        self.changed();
        Ok(())
    }

    pub fn set_enabled(&mut self, mesh: &str, on: bool) -> bool {
        let Some(entry) = self.list.iter_mut().find(|e| e.mesh == mesh) else {
            return false;
        };
        entry.enabled = on;
        self.release(mesh);
        self.changed();
        true
    }

    pub fn remove(&mut self, mesh: &str) -> bool {
        let before = self.list.len();
        self.list.retain(|e| e.mesh != mesh);
        self.release(mesh);
        self.changed();
        self.list.len() < before
    }

    fn release(&mut self, mesh: &str) {
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.live)
            .into_iter()
            .partition(|(m, _)| m == mesh);
        self.live = kept;
        self.ended.extend(gone.into_iter().map(|(_, e)| e));
        self.released.push(ServiceId::from_name(mesh));
    }

    fn changed(&mut self) {
        self.pending = true;
        let text: String = self.list.iter().map(line).collect();
        let _ = fs::write(&self.path, text);
    }

    /// Applies changes to the node and moves the bytes of the live services.
    pub fn poll(&mut self, app: &mut App, events: &[Event]) {
        let refresh = self
            .contacts_at
            .is_none_or(|at| at.elapsed() >= CONTACTS_EVERY);
        if refresh && self.list.iter().any(|e| e.enabled && !e.everyone) {
            self.contacts_at = Some(Instant::now());
            let set: HashSet<PeerId> = app
                .home()
                .contacts
                .iter()
                .filter(|c| !c.blocked)
                .filter_map(|c| {
                    let text = c.address.as_bytes();
                    let address = parse_host(text)
                        .map(|h| h.address)
                        .or_else(|_| Address::decode(text))
                        .ok()?;
                    address.to_peer_id().ok()
                })
                .collect();
            if let Ok(mut shared) = self.contacts.lock() {
                *shared = set;
            }
        }
        let node = app.easy_mut().node_mut();
        for mut expose in self.ended.drain(..) {
            expose.close_all(node);
        }
        if std::mem::take(&mut self.pending) {
            for id in self.released.drain(..) {
                node.unlisten(id);
            }
            for entry in self.list.iter().filter(|e| e.enabled) {
                if self.live.iter().any(|(m, _)| *m == entry.mesh) {
                    continue;
                }
                let Some(target) = entry.target() else {
                    continue;
                };
                let contacts = Arc::clone(&self.contacts);
                let everyone = entry.everyone;
                let expose =
                    Expose::new(&entry.mesh, target, BridgeConfig::default(), move |peer| {
                        everyone || contacts.lock().is_ok_and(|set| set.contains(&peer))
                    });
                self.live.push((entry.mesh.clone(), expose));
            }
            let offered: Vec<ServiceId> = self
                .list
                .iter()
                .filter(|e| e.enabled)
                .take(ANNOUNCED)
                .map(|e| ServiceId::from_name(&e.mesh))
                .collect();
            if !self.live.is_empty() {
                node.accept_routed(|_| true);
            }
            let _ = node.offer_services(&offered);
        }
        for (_, expose) in &mut self.live {
            expose.revoke_unadmitted(node);
            expose.poll(node, events);
        }
    }
}

fn line(e: &Entry) -> String {
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}\n",
        u8::from(e.enabled),
        u8::from(e.everyone),
        e.port,
        e.host,
        e.mesh,
        e.name
    )
}

fn parse_line(text: &str) -> Option<Entry> {
    let mut f = text.splitn(6, '\t');
    let enabled = f.next()? == "1";
    let everyone = f.next()? == "1";
    let port = f.next()?.parse().ok()?;
    let host = f.next()?.to_owned();
    let mesh = f.next()?.to_owned();
    let name = f.next()?.to_owned();
    Some(Entry {
        name,
        host,
        port,
        mesh,
        everyone,
        enabled,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(mesh: &str) -> Entry {
        Entry {
            name: "MySQL".into(),
            host: "127.0.0.1".into(),
            port: 3306,
            mesh: mesh.into(),
            everyone: false,
            enabled: true,
        }
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("im-services-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_list_is_checked_edited_and_kept() {
        let d = dir("list");
        let mut s = Services::load(&d);
        s.save("", entry("mysql")).unwrap();
        assert_eq!(s.save("", entry("mysql")), Err(Problem::Exists));
        let mut bad = entry("x y");
        assert_eq!(s.save("", bad.clone()), Err(Problem::Invalid));
        bad.mesh = "web".into();
        bad.host = "192.168.1.5".into();
        bad.everyone = true;
        assert_eq!(s.save("", bad.clone()), Err(Problem::PublicNeedsLocal));
        bad.everyone = false;
        s.save("", bad).unwrap();
        let mut renamed = entry("db/1");
        renamed.port = 3307;
        s.save("mysql", renamed).unwrap();
        assert!(s.set_enabled("web", false));
        assert!(!s.set_enabled("nothing", true));
        let again = Services::load(&d);
        assert_eq!(again.list().len(), 2);
        assert_eq!(again.list()[0].mesh, "db/1");
        assert_eq!(again.list()[0].port, 3307);
        assert!(!again.list()[1].enabled);
        let mut s = again;
        assert!(s.remove("db/1"));
        assert_eq!(Services::load(&d).list().len(), 1);
        for i in 0..MAX_SERVICES {
            let _ = s.save("", entry(&format!("s{i}")));
        }
        assert_eq!(s.save("", entry("one-more")), Err(Problem::Full));
        assert_eq!(s.list().len(), MAX_SERVICES);
    }

    #[test]
    fn a_garbled_file_is_skipped_line_by_line() {
        let d = dir("garbled");
        fs::write(
            d.join(FILE),
            "junk\n1\t0\t80\t127.0.0.1\tweb\tWeb\n1\t0\t0\t127.0.0.1\tzero\tZero\n1\t1\t80\t10.0.0.1\tpub\tPublic\n",
        )
        .unwrap();
        let s = Services::load(&d);
        assert_eq!(s.list().len(), 1);
        assert_eq!(s.list()[0].mesh, "web");
    }
}
