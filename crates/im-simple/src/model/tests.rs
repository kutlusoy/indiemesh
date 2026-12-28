use super::*;
use std::path::PathBuf;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("im-desktop-model-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn address_of_other() -> String {
    let other = Store::open(dir("other")).unwrap();
    let key = other.identity().unwrap().key;
    let text = im_core::address::Address::from_peer_id(&key.peer_id().unwrap()).encode();
    format!("{}.indie", String::from_utf8_lossy(&text))
}

#[test]
fn the_first_start_shows_the_welcome_and_later_starts_the_home() {
    let d = dir("first");
    let app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    assert!(app.first_start());
    assert_eq!(app.screen(), Screen::Welcome);
    drop(app);
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    assert!(!app.first_start());
    assert_eq!(app.screen(), Screen::Home);
    app.go(Screen::Settings);
    assert_eq!(app.screen(), Screen::Settings);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn contacts_survive_a_restart_and_notes_name_catalogue_keys() {
    let d = dir("contacts");
    let other = address_of_other();
    let mut app = App::open(Store::open(&d).unwrap(), Lang::De).unwrap();
    let note = app.add_contact(&other, "Berit");
    assert_eq!(
        note,
        Note {
            ok: true,
            key: "simple.add.done",
            args: vec![("name", "Berit".into())]
        }
    );
    let args: Vec<(&str, &str)> = note.args.iter().map(|(a, b)| (*a, b.as_str())).collect();
    assert_eq!(
        app.text().format(note.key, &args),
        "Berit wurde hinzugefügt."
    );
    assert_eq!(app.add_contact("nonsense", "x").key, "simple.error.address");
    assert_eq!(app.add_contact(&other, " ").key, "simple.error.name");
    drop(app);

    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let home = app.home();
    assert_eq!(home.contacts.len(), 1);
    assert_eq!(home.contacts[0].name, "Berit");
    assert_eq!(home.status_key, "simple.status.not_connected");
    assert!(home.my_address.ends_with(".indie"));
    assert!(app.block(&other).ok);
    assert!(app.home().contacts[0].blocked);
    assert_eq!(app.add_contact(&other, "Berit").key, "simple.error.blocked");
    assert!(app.unblock(&other).ok);
    assert!(app.remove_contact(&other).ok);
    assert!(app.home().contacts.is_empty());
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn every_text_key_a_note_can_name_exists_in_every_language() {
    for lang in [
        Lang::En,
        Lang::De,
        Lang::Es,
        Lang::Fr,
        Lang::It,
        Lang::Tr,
        Lang::Ru,
        Lang::Pt,
        Lang::Pl,
        Lang::Nl,
        Lang::Zh,
        Lang::Ja,
    ] {
        let text = Text::new(lang);
        for key in [
            "simple.add.done",
            "simple.error.address",
            "simple.error.own_address",
            "simple.error.name",
            "simple.error.full",
            "simple.error.blocked",
            "simple.error.retry",
            "simple.restore.wrong",
            "simple.backup.done",
            "simple.restore.done",
            "simple.limits.saved",
            "simple.limits.invalid",
            "simple.status.not_connected",
            "simple.status.nearby",
            "simple.status.network",
            "simple.status.internet",
            "simple.contact.online",
        ] {
            assert_ne!(text.get(key), key, "{key} missing for {lang:?}");
        }
    }
}

#[test]
fn the_backup_is_offered_until_it_is_made() {
    let d = dir("backup");
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    assert!(app.home().offer_backup);
    app.backup_later();
    assert!(!app.home().offer_backup);
    let code = app.recovery_code().unwrap();
    assert!(im_backup::code::decode(code.as_bytes()).is_ok());
    assert!(app.backup_done().ok);
    drop(app);
    let app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    assert!(!app.home().offer_backup);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn restoring_a_code_gives_the_same_address_on_a_new_device() {
    let (a, b) = (dir("device-a"), dir("device-b"));
    let one = App::open(Store::open(&a).unwrap(), Lang::En).unwrap();
    let address = one.home().my_address;
    let code = one.recovery_code().unwrap();
    drop(one);
    let store = Store::open(&b).unwrap();
    assert_eq!(App::restore(&store, "wrong").key, "simple.restore.wrong");
    assert!(App::restore(&store, &code).ok);
    let two = App::open(Store::open(&b).unwrap(), Lang::En).unwrap();
    assert_eq!(two.home().my_address, address);
    let _ = (std::fs::remove_dir_all(a), std::fs::remove_dir_all(b));
}

#[test]
fn limits_are_saved_and_a_bad_value_is_refused() {
    let d = dir("limits");
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut limits = app.easy().limits();
    limits.max_peers = 5;
    assert!(app.set_limits(limits).ok);
    limits.max_peers = 0;
    let bad = app.set_limits(limits);
    assert!(!bad.ok);
    assert_eq!(bad.key, "simple.limits.invalid");
    drop(app);
    let again = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    assert_eq!(again.easy().limits().max_peers, 5);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn the_limits_return_to_their_defaults_and_stay_there() {
    use crate::command::{run, Dialer};
    struct None_;
    impl Dialer for None_ {
        fn connect(&mut self, _: &mut App, _: &str) -> Note {
            Note::failure("simple.bridge.failed")
        }
    }
    let d = dir("limits-reset");
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    let mut limits = app.easy().limits();
    let default = limits;
    limits.max_peers = 5;
    limits.work_bits = 4;
    assert!(app.set_limits(limits).ok);
    assert_ne!(app.easy().limits(), default);
    let mut quit = false;
    let answer = run(&mut app, &mut None_, "limits-reset", &[], &mut quit);
    assert!(answer.starts_with("ok"), "{answer}");
    assert_eq!(app.easy().limits(), default);
    drop(app);
    let again = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    assert_eq!(again.easy().limits(), default);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn the_secrets_of_paired_contacts_stay_out_of_the_state_file() {
    let d = dir("secrets-apart");
    let key = [7u8; 32];
    let other = address_of_other();
    let secret = "5a".repeat(32);
    let mut app = App::open(Store::with_key(&d, key).unwrap(), Lang::En).unwrap();
    assert!(app.add_contact(&format!("{other}?k={secret}"), "Berit").ok);
    assert!(app.easy().is_paired(&other));
    let state = std::fs::read(d.join("state.bin")).unwrap();
    let needle = [0x5a; 32];
    assert!(
        !state.windows(32).any(|w| w == needle),
        "secret in state.bin"
    );
    assert!(d.join("contacts.vault").exists());
    assert!(!std::fs::read(d.join("contacts.sealed"))
        .unwrap()
        .windows(32)
        .any(|w| w == needle));
    drop(app);
    let app = App::open(Store::with_key(&d, key).unwrap(), Lang::En).unwrap();
    assert!(app.easy().is_paired(&other), "back after a restart");
    drop(app);
    // A store that holds them but cannot open them stops the start; nothing is overwritten.
    assert!(App::open(Store::with_key(&d, [8u8; 32]).unwrap(), Lang::En).is_err());
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn secrets_in_an_older_state_file_move_to_the_store_on_the_next_start() {
    let d = dir("secrets-move");
    let other = address_of_other();
    let secret = "5a".repeat(32);
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    assert!(app.add_contact(&format!("{other}?k={secret}"), "Berit").ok);
    drop(app);
    let needle = [0x5a; 32];
    assert!(std::fs::read(d.join("state.bin"))
        .unwrap()
        .windows(32)
        .any(|w| w == needle));
    // The same folder, now with a store for secrets.
    let key = [7u8; 32];
    let _ = std::fs::remove_file(d.join("identity.sealed"));
    let store =
        Store::open(&d)
            .unwrap()
            .with_secret_vault(Some(Box::new(crate::vault::Sealed::named(
                &d,
                key,
                "contacts.sealed",
                b"IndieMesh/contacts/v1",
            ))));
    let app = App::open(store, Lang::En).unwrap();
    assert!(app.easy().is_paired(&other));
    assert!(!std::fs::read(d.join("state.bin"))
        .unwrap()
        .windows(32)
        .any(|w| w == needle));
    let _ = std::fs::remove_dir_all(d);
}

/// A secret store that can be made to refuse writes.
#[derive(Clone, Default)]
struct Flaky {
    value: std::sync::Arc<std::sync::Mutex<Option<Vec<u8>>>>,
    broken: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl crate::vault::Vault for Flaky {
    fn load(&self) -> io::Result<Option<Vec<u8>>> {
        Ok(self.value.lock().unwrap().clone())
    }
    fn save(&self, secret: &[u8]) -> io::Result<()> {
        if self.broken.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(io::Error::other("refused"));
        }
        *self.value.lock().unwrap() = Some(secret.to_vec());
        Ok(())
    }
    fn clear(&self) -> io::Result<()> {
        *self.value.lock().unwrap() = None;
        Ok(())
    }
}

/// Where the secret store holds the secrets, a refused write is no save: the state file does not
/// take the secrets over (the stale store would win at the next start), nothing is confirmed and
/// the write is tried again.
#[test]
fn a_refused_write_to_the_secret_store_is_no_save_and_is_tried_again() {
    let d = dir("flaky");
    let other = {
        let key = Store::open(dir("flaky-other"))
            .unwrap()
            .identity()
            .unwrap()
            .key;
        let text = im_core::address::Address::from_peer_id(&key.peer_id().unwrap()).encode();
        format!("{}.indie", String::from_utf8_lossy(&text))
    };
    let vault = Flaky::default();
    let open = |vault: &Flaky| {
        let store = Store::open(&d)
            .unwrap()
            .with_secret_vault(Some(Box::new(vault.clone())));
        App::open(store, Lang::En).unwrap()
    };
    let mut app = open(&vault);
    app.add_contact(&other, "Berit");
    let peer = app.easy().contacts()[0].address.to_peer_id().unwrap();
    app.easy_mut().node_mut().set_psk(peer, [7; 32]);
    app.save_secrets();
    assert!(app.store.secrets_in_vault());
    assert!(app.secrets_retry.is_none());
    vault
        .broken
        .store(true, std::sync::atomic::Ordering::Relaxed);
    app.easy_mut().node_mut().set_psk(peer, [8; 32]);
    app.save_secrets();
    assert!(app.secrets_retry.is_some());
    let state = std::fs::read(d.join("state.bin")).unwrap();
    assert!(!state.windows(32).any(|w| w == [8; 32]));
    vault
        .broken
        .store(false, std::sync::atomic::Ordering::Relaxed);
    app.secrets_retry = Some(std::time::Instant::now() - Duration::from_secs(6));
    app.tick(Duration::from_millis(1));
    assert!(app.secrets_retry.is_none());
    drop(app);
    let app = open(&vault);
    assert_eq!(app.easy().node().psk_state()[0].1, [8; 32]);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn the_announcement_mark_is_saved_when_it_moves_and_survives_a_restart() {
    let d = dir("mark");
    let mut app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    app.tick(Duration::from_millis(1));
    let before = app.easy().node().sequence_mark().unwrap();
    // The clock of a restart can be far behind: a high number is lifted into the mark.
    app.easy_mut().node_mut().raise_sequence(before + 100_000);
    let moved = app.easy().node().sequence_mark().unwrap();
    assert!(moved > before);
    app.tick(Duration::from_millis(1));
    drop(app);
    let app = App::open(Store::open(&d).unwrap(), Lang::En).unwrap();
    assert!(app.easy().node().sequence_mark().unwrap() >= moved);
    let _ = std::fs::remove_dir_all(d);
}
