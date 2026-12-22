use super::*;
use std::{
    net::{TcpListener, TcpStream},
    thread,
};

const WAIT: Duration = Duration::from_secs(5);

fn identity(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

fn easy(seed: u8) -> Easy {
    Easy::start(identity(seed), Settings::default()).unwrap()
}

fn address_of(seed: u8) -> String {
    host_text(&Address::from_peer_id(&identity(seed).peer_id().unwrap()))
}

fn connect(a: &mut Easy, b: &mut Easy) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let left = TcpStream::connect(addr).unwrap();
    let (right, _) = listener.accept().unwrap();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.node_mut().accept_tcp(right, |_| true, WAIT));
        a.node_mut().connect_tcp(left, None, WAIT).unwrap();
        accepted.join().unwrap().unwrap();
    });
}

#[test]
fn a_fresh_start_needs_no_configuration() {
    let easy = easy(1);
    assert_eq!(easy.status(), Status::NotConnected);
    assert_eq!(easy.settings(), Settings::default());
    assert!(easy.my_address().ends_with(".indie"));
    assert!(easy.contacts().is_empty());
}

#[test]
fn a_connection_shows_as_nearby_and_the_contact_as_online() {
    let (mut a, mut b) = (easy(1), easy(2));
    a.add_contact(&address_of(2), "Berit").unwrap();
    assert!(!a.contacts()[0].online);
    connect(&mut a, &mut b);
    for _ in 0..4 {
        a.poll(Duration::from_millis(5));
        b.poll(Duration::from_millis(5));
    }
    assert_eq!(a.status(), Status::Nearby);
    let contacts = a.contacts();
    assert_eq!(contacts.len(), 1);
    assert!(contacts[0].online && !contacts[0].blocked);
    assert_eq!(contacts[0].label, "Berit");
}

#[test]
fn contacts_accept_the_bare_text_the_full_name_and_reject_nonsense() {
    let mut a = easy(1);
    let full = address_of(2);
    let bare = full.trim_end_matches(".indie").to_owned();
    a.add_contact(&full, "Berit").unwrap();
    a.add_contact(&bare, "Berit again").unwrap();
    assert_eq!(a.contacts().len(), 1);
    assert!(matches!(
        a.add_contact("hello", "x"),
        Err(EasyError::Address(_))
    ));
    assert!(matches!(a.add_contact(&full, "  "), Err(EasyError::Label)));
    assert!(matches!(
        a.add_contact(&address_of(1), "me"),
        Err(EasyError::OwnAddress)
    ));
}

#[test]
fn blocking_disconnects_and_a_blocked_person_cannot_be_added_back_by_accident() {
    let (mut a, mut b) = (easy(1), easy(2));
    connect(&mut a, &mut b);
    a.block(&address_of(2)).unwrap();
    assert_eq!(a.node().peers().count(), 0);
    assert!(a.contacts()[0].blocked);
    assert!(matches!(
        a.add_contact(&address_of(2), "Berit"),
        Err(EasyError::Blocked)
    ));
    assert!(a.unblock(&address_of(2)).unwrap());
    a.add_contact(&address_of(2), "Berit").unwrap();
    assert!(a.remove_contact(&address_of(2)).unwrap());
    assert!(a.contacts().is_empty());
}

#[test]
fn the_backup_is_offered_after_first_use_then_weekly_until_made() {
    let mut reminder = BackupReminder::default();
    assert!(reminder.due(0));
    reminder.mark_shown(1_000);
    assert!(!reminder.due(2_000));
    assert!(!reminder.due(1_000 + REMINDER_INTERVAL_MS - 1));
    assert!(reminder.due(1_000 + REMINDER_INTERVAL_MS));
    reminder.mark_made();
    assert!(!reminder.due(u64::MAX));
}

#[test]
fn expert_mode_only_flips_a_flag() {
    let mut a = easy(1);
    let before = a.settings();
    a.set_expert(true);
    assert_eq!(
        a.settings(),
        Settings {
            expert: true,
            ..before
        }
    );
    a.node_mut()
        .listen(crate::ServiceId::from_name("x"))
        .unwrap();
}
