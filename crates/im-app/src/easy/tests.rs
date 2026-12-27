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
    a.add_contact(&format!("indiemesh:{bare}"), "From a code")
        .unwrap();
    a.add_contact(&format!("IndieMesh:{bare}"), "Upper")
        .unwrap();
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

#[test]
fn the_state_survives_a_restart() {
    let mut a = Easy::start_with(
        identity(1),
        Settings {
            relaying: false,
            internet_bridge: false,
            expert: true,
        },
        Limits {
            max_peers: 8,
            max_channels_per_peer: 4,
            window: 4096,
            work_bits: 6,
        },
    )
    .unwrap();
    a.add_contact(&address_of(2), "Berit").unwrap();
    a.add_contact(&address_of(3), "Ünal").unwrap();
    a.block(&address_of(4)).unwrap();
    a.backup.mark_shown(12_345);
    let saved = a.save();
    let b = Easy::restore(identity(1), &saved).unwrap();
    assert_eq!(b.settings(), a.settings());
    assert_eq!(b.limits(), a.limits());
    assert_eq!(b.contacts(), a.contacts());
    assert_eq!(b.backup, a.backup);
    assert_eq!(b.save(), saved);
}

#[test]
fn a_damaged_or_unknown_state_is_refused_whole() {
    let mut a = easy(1);
    a.add_contact(&address_of(2), "Berit").unwrap();
    let saved = a.save();
    // The last section (the announcement mark) is optional, so a state may end before it.
    let without_mark = saved.len() - 5;
    for n in (0..saved.len()).filter(|n| *n != without_mark) {
        assert!(Easy::restore(identity(1), &saved[..n]).is_err(), "{n}");
    }
    assert!(Easy::restore(identity(1), &saved[..without_mark]).is_ok());
    let mut longer = saved.clone();
    longer.push(0);
    assert!(matches!(
        Easy::restore(identity(1), &longer),
        Err(EasyError::State(StateError::Trailing))
    ));
    let mut wrong = saved.clone();
    wrong[0] = b'X';
    assert!(matches!(
        Easy::restore(identity(1), &wrong),
        Err(EasyError::State(StateError::Magic))
    ));
    let mut newer = saved.clone();
    newer[4] = 2;
    assert!(matches!(
        Easy::restore(identity(1), &newer),
        Err(EasyError::State(StateError::Format))
    ));
    let mut flags = saved.clone();
    flags[5] |= 0x80;
    assert!(Easy::restore(identity(1), &flags).is_err());
    let mut nonsense = saved;
    let at = nonsense.len() - 5 - 1 - "Berit".len() - 1;
    nonsense[at] = 7;
    assert!(Easy::restore(identity(1), &nonsense).is_err());
}

#[test]
fn limits_are_validated() {
    let bad = |f: fn(&mut Limits)| {
        let mut limits = Limits::default();
        f(&mut limits);
        Easy::start_with(identity(1), Settings::default(), limits).is_err()
    };
    assert!(bad(|l| l.max_peers = 0));
    assert!(bad(|l| l.window = 10));
    assert!(bad(|l| l.work_bits = 40));
    assert!(!bad(|_| {}));
}

fn settle(nodes: &mut [&mut Easy], done: impl Fn(&[&mut Easy]) -> bool) -> bool {
    for _ in 0..400 {
        for node in nodes.iter_mut() {
            node.poll(Duration::from_millis(5));
        }
        if done(nodes) {
            return true;
        }
    }
    false
}

#[test]
fn a_far_node_makes_the_status_mesh_without_any_configuration() {
    let (mut a, mut b, mut c) = (easy(1), easy(2), easy(3));
    connect(&mut a, &mut b);
    connect(&mut b, &mut c);
    assert!(settle(&mut [&mut a, &mut b, &mut c], |n| n[0].status()
        == Status::Mesh));
    // The middle node is next to both of them: it has nothing farther away.
    assert_eq!(b.status(), Status::Nearby);
}

#[test]
fn a_gateway_shows_as_internet_only_when_the_bridge_is_allowed() {
    let fast = RouterConfig {
        announce_interval_ms: 500,
        lifetime_s: 10,
        forward_jitter_ms: 20,
        ..RouterConfig::host()
    };
    let settings = |internet_bridge| Settings {
        internet_bridge,
        ..Settings::default()
    };
    let mut gateway = Easy::bare(identity(3)).unwrap();
    gateway
        .node_mut()
        .enable_routing(RouterConfig {
            gateway: true,
            ..fast
        })
        .unwrap();
    let mut a = Easy::start(identity(1), settings(true)).unwrap();
    let mut b = Easy::start(identity(2), settings(true)).unwrap();
    connect(&mut a, &mut b);
    connect(&mut b, &mut gateway);
    assert!(settle(&mut [&mut a, &mut b, &mut gateway], |n| n[0]
        .status()
        == Status::MeshWithInternet));
    a.set_internet_bridge(false);
    assert_eq!(a.status(), Status::Mesh);
    a.set_internet_bridge(true);
    assert_eq!(a.status(), Status::MeshWithInternet);
    // The list names what the network announces and whether the user allows it.
    let rows = a.gateways();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name.len(), 8, "a stranger shows as a short id");
    assert!(!rows[0].allowed);
    a.add_contact(&address_of(3), "Hub").unwrap();
    assert_eq!(a.gateways()[0].name, "Hub");
    assert!(
        !a.gateways()[0].allowed,
        "an announcement alone allows nothing"
    );
    a.set_contact_caps(&address_of(3), false, true).unwrap();
    assert!(a.gateways()[0].allowed);
}

#[test]
fn relaying_is_on_by_default_and_can_be_switched_while_running() {
    let mut a = easy(1);
    assert!(Settings::default().relaying && a.settings().relaying && a.node().forwarding());
    a.set_relaying(false);
    assert!(!a.settings().relaying && !a.node().forwarding());
    a.set_relaying(true);
    assert!(a.node().forwarding());
}

fn meet(a: &mut Easy, b: &mut Easy) {
    a.poll(Duration::from_millis(1));
    b.poll(Duration::from_millis(1));
    connect(a, b);
    for _ in 0..40 {
        a.poll(Duration::from_millis(5));
        b.poll(Duration::from_millis(5));
    }
}

#[test]
fn a_neighbour_is_offered_by_its_nick_but_is_no_contact() {
    let (mut a, mut b) = (easy(1), easy(2));
    b.set_nick("Berit").unwrap();
    meet(&mut a, &mut b);
    let b_address = Address::from_peer_id(&identity(2).peer_id().unwrap());
    let key = names::short_key(&b_address);
    assert_eq!(key.len(), 8);
    let nearby = a.nearby();
    assert_eq!(nearby.len(), 1);
    assert_eq!(nearby[0].1, format!("Berit@{key}.indie"));
    assert_eq!(nearby[0].0.encode(), b_address.encode());
    assert!(a.contacts().is_empty());
    assert!(a.trust().entries().next().is_none());
    a.add_contact(&host_text(&b_address), "Berit").unwrap();
    assert!(a.nearby().is_empty());
}

#[test]
fn a_neighbour_without_a_nick_shows_its_short_address() {
    let (mut a, mut b) = (easy(1), easy(2));
    meet(&mut a, &mut b);
    let b_address = Address::from_peer_id(&identity(2).peer_id().unwrap());
    assert_eq!(a.nearby()[0].1, names::short_name(None, &b_address));
}

#[test]
fn the_short_form_adds_the_one_person_met_and_nobody_else() {
    let (mut a, mut b) = (easy(1), easy(2));
    b.set_nick("Berit").unwrap();
    meet(&mut a, &mut b);
    let key = names::short_key(&Address::from_peer_id(&identity(2).peer_id().unwrap()));
    a.add_contact(&format!("Berit@{key}.indie"), "").unwrap();
    let list = a.contacts();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].label, "Berit");
    assert_eq!(
        list[0].address.encode(),
        Address::from_peer_id(&identity(2).peer_id().unwrap()).encode()
    );
    // A stranger, or a wrong key, needs the full address.
    let other = names::short_key(&Address::from_peer_id(&identity(3).peer_id().unwrap()));
    assert!(matches!(
        a.add_contact(&format!("x@{other}.indie"), "X"),
        Err(EasyError::Short)
    ));
    assert!(matches!(
        a.add_contact("x@abc.indie", "X"),
        Err(EasyError::Address(_))
    ));
}

#[test]
fn the_own_nick_survives_a_restart_and_a_blank_one_clears_it() {
    let mut a = easy(1);
    a.set_nick("  Ali ").unwrap();
    assert_eq!(a.nick(), Some("Ali"));
    assert!(a.my_short().starts_with("Ali@"));
    let again = Easy::restore(identity(1), &a.save()).unwrap();
    assert_eq!(again.nick(), Some("Ali"));
    assert!(a.set_nick(&"x".repeat(33)).is_err());
    a.set_nick(" ").unwrap();
    assert_eq!(a.nick(), None);
}

#[test]
fn a_contact_can_be_renamed_and_a_stranger_cannot() {
    let mut a = easy(1);
    a.add_contact(&address_of(2), "Berit").unwrap();
    a.rename_contact(&address_of(2), " Bea ").unwrap();
    assert_eq!(a.contacts()[0].label, "Bea");
    assert!(matches!(
        a.rename_contact(&address_of(2), "  "),
        Err(EasyError::Label)
    ));
    assert!(matches!(
        a.rename_contact(&address_of(3), "Tom"),
        Err(EasyError::NotContact)
    ));
    let again = Easy::restore(identity(1), &a.save()).unwrap();
    assert_eq!(again.contacts()[0].label, "Bea");
}

#[test]
fn a_pairing_link_makes_a_paired_contact_that_survives_a_restart() {
    let mut a = easy(1);
    let mut b = easy(2);
    let link = a.pairing_link().unwrap();
    assert!(link.starts_with("indiemesh:") && link.contains("?k="));
    b.add_contact(&link, "Ayla").unwrap();
    assert!(b.is_paired(&address_of(1)));
    assert!(!b.is_paired(&address_of(3)));
    // The secret is kept with the state and gone with the contact.
    let saved = b.save();
    let again = Easy::restore(identity(2), &saved).unwrap();
    assert!(again.is_paired(&address_of(1)));
    assert_eq!(again.save(), saved);
    let mut c = again;
    c.unpair(&address_of(1)).unwrap();
    assert!(!c.is_paired(&address_of(1)));
    assert!(b.remove_contact(&address_of(1)).unwrap());
    assert!(!b.is_paired(&address_of(1)));
    // A damaged secret is refused and adds nobody.
    let mut d = easy(3);
    for bad in [
        format!("{}?k=12", address_of(1)),
        format!("{}?k={}", address_of(1), "zz".repeat(32)),
    ] {
        assert!(d.add_contact(&bad, "X").is_err());
    }
    assert!(d.contacts().is_empty());
    // The first contact that uses the code is bound on the showing side.
    let mut e = easy(1);
    let mut f = easy(2);
    let link = e.pairing_link().unwrap();
    f.add_contact(&link, "Ayla").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let left = TcpStream::connect(addr).unwrap();
    let (right, _) = listener.accept().unwrap();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| e.node_mut().accept_tcp(right, |_| true, WAIT));
        f.node_mut()
            .connect_tcp(left, Some(identity(1).peer_id().unwrap()), WAIT)
            .unwrap();
        accepted.join().unwrap().unwrap();
    });
    assert!(e.node().has_psk(identity(2).peer_id().unwrap()));
    assert!(!e.node().pairing_open());
    // The renewed secret is to be saved, once.
    assert!(e.secrets_changed() && !e.secrets_changed());
}

#[test]
fn the_secret_of_a_contact_survives_a_restart_and_a_split_record() {
    let peer = identity(2).peer_id().unwrap();
    let mut e = easy(1);
    e.add_contact(&address_of(2), "B").unwrap();
    e.node_mut().restore_psk(peer, [1; 32]);
    let expected = e.node().psk_state();
    let again = Easy::restore(identity(1), &e.save()).unwrap();
    assert_eq!(again.node().psk_state(), expected);
    // Kept apart: the state has none, the record gives them back.
    let apart = e.save_without_secrets();
    assert!(!apart.windows(32).any(|w| w == [1; 32]));
    let mut other = Easy::restore(identity(1), &apart).unwrap();
    assert!(!other.node().has_psk(peer));
    other.load_secrets(&e.secrets()).unwrap();
    assert_eq!(other.node().psk_state(), expected);
    assert!(other.load_secrets(&[2, 0, 1, 9]).is_err());
}

/// Builds from before kept older secrets as well; only the current one is taken over.
#[test]
fn the_secrets_of_builds_that_renewed_them_are_read_as_their_current_secret() {
    let peer = identity(2).peer_id().unwrap();
    let mut e = easy(1);
    e.add_contact(&address_of(2), "B").unwrap();
    let base = e.save_without_secrets();
    for (tag, slots) in [(b'P', 1usize), (b'Q', 3)] {
        let mut old = base.clone();
        old.push(tag);
        old.extend_from_slice(&1u16.to_be_bytes());
        old.extend_from_slice(peer.as_bytes());
        old.extend_from_slice(&[7; 32]);
        old.push(1);
        old.extend(std::iter::repeat_n(5u8, 32 * slots));
        let read = Easy::restore(identity(1), &old).unwrap();
        assert_eq!(read.node().psk_state(), vec![(peer, [7; 32])], "{tag}");
        assert!(read.save().windows(32).all(|w| w != [5; 32]), "older gone");
    }
    // The record of the secret store, three slots and no version octet.
    let mut record = 1u16.to_be_bytes().to_vec();
    record.extend_from_slice(peer.as_bytes());
    record.extend_from_slice(&[7; 32]);
    record.push(2);
    record.extend(std::iter::repeat_n(5u8, 96));
    let mut read = Easy::restore(identity(1), &base).unwrap();
    read.load_secrets(&record).unwrap();
    assert_eq!(read.node().psk_state(), vec![(peer, [7; 32])]);
}

#[test]
fn a_file_goes_to_a_contact_and_the_list_survives_a_restart() {
    let base = std::env::temp_dir().join(format!("im-easy-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let (mut a, mut b) = (easy(1), easy(2));
    a.add_contact(&address_of(2), "B").unwrap();
    b.add_contact(&address_of(1), "A").unwrap();
    a.set_file_dir(base.join("a")).unwrap();
    b.set_file_dir(base.join("b")).unwrap();
    connect(&mut a, &mut b);
    let source = base.join("hello.txt");
    std::fs::write(&source, b"hello files").unwrap();
    let id = a.file_send(&address_of(2), "hello.txt", &source).unwrap();
    let mut offered = false;
    for _ in 0..3000 {
        a.poll(Duration::from_millis(2));
        b.poll(Duration::from_millis(2));
        if !offered && !b.file_list(&address_of(1)).unwrap().is_empty() {
            b.file_accept(&id).unwrap();
            offered = true;
        }
        if b.file_path(&id).is_some() {
            break;
        }
    }
    assert_eq!(
        std::fs::read(b.file_path(&id).unwrap()).unwrap(),
        b"hello files"
    );
    for _ in 0..50 {
        a.poll(Duration::from_millis(2));
        b.poll(Duration::from_millis(2));
    }
    assert!(a.chat_changed());
    // The file is the newest entry of the conversation on both sides, with no text at all.
    for side in [&a, &b] {
        let list = side.chat_summaries();
        assert_eq!(list.len(), 1);
        assert!(list[0].file && list[0].text == "hello.txt");
    }
    assert!(a.chat_summaries()[0].outgoing && !b.chat_summaries()[0].outgoing);
    let state = b.save();
    let mut again = Easy::restore(identity(2), &state).unwrap();
    again.set_file_dir(base.join("b")).unwrap();
    let list = again.file_list(&address_of(1)).unwrap();
    assert_eq!((list.len(), list[0].name.as_str()), (1, "hello.txt"));
    assert!(again.file_path(&id).is_some());
    again.chat_clear(&address_of(1)).unwrap();
    assert!(again.file_path(&id).is_none());
    assert!(matches!(
        a.file_send(&address_of(3), "x", &source),
        Err(EasyError::NotContact)
    ));
}

#[test]
fn a_muted_contact_is_remembered_and_forgotten_with_the_contact() {
    let mut a = easy(1);
    a.add_contact(&address_of(2), "B").unwrap();
    assert!(!a.contacts()[0].muted);
    a.set_muted(&address_of(2), true).unwrap();
    assert!(a.contacts()[0].muted);
    assert!(matches!(
        a.set_muted(&address_of(3), true),
        Err(EasyError::NotContact)
    ));
    let again = Easy::restore(identity(1), &a.save()).unwrap();
    assert!(again.contacts()[0].muted);
    a.remove_contact(&address_of(2)).unwrap();
    a.add_contact(&address_of(2), "B").unwrap();
    assert!(!a.contacts()[0].muted);
}

#[test]
fn the_message_list_has_the_newest_message_and_the_unread_count() {
    let mut a = easy(1);
    a.add_contact(&address_of(2), "B").unwrap();
    assert!(a.chat_summaries().is_empty());
    a.chat_send(&address_of(2), "first").unwrap();
    a.chat_send(&address_of(2), "second").unwrap();
    let list = a.chat_summaries();
    assert_eq!(list.len(), 1);
    assert_eq!(
        (list[0].text.as_str(), list[0].outgoing, list[0].unread),
        ("second", true, 0)
    );
}

#[test]
fn what_a_contact_may_do_is_a_local_choice_and_survives_a_restart() {
    let mut a = easy(3);
    let address = address_of(4);
    a.add_contact(&address, "Friend").unwrap();
    assert_eq!(a.contact_caps(&address).unwrap(), (false, false));
    a.set_contact_caps(&address, true, true).unwrap();
    assert_eq!(a.contact_caps(&address).unwrap(), (true, true));
    let saved = a.save();
    let b = Easy::restore(identity(3), &saved).unwrap();
    assert_eq!(b.contact_caps(&address).unwrap(), (true, true));
    assert!(b.contact_caps("unknown").is_err());
    assert!(a.set_contact_caps(&address_of(5), true, false).is_err());
}

#[test]
fn a_contact_shows_when_it_was_last_connected_and_the_time_is_kept() {
    let mut a = Easy::start(identity(1), Settings::default()).unwrap();
    let mut b = Easy::start(identity(2), Settings::default()).unwrap();
    a.add_contact(&address_of(2), "Berit").unwrap();
    assert_eq!(a.contacts()[0].last_seen, None, "never connected");
    connect(&mut a, &mut b);
    assert!(settle(&mut [&mut a, &mut b], |n| n[0].contacts()[0].online));
    assert_eq!(a.contacts()[0].last_seen, None, "online now");
    let peer = identity(2).peer_id().unwrap();
    a.node_mut().close_peer(peer).unwrap();
    assert!(settle(&mut [&mut a, &mut b], |n| !n[0].contacts()[0].online));
    let seen = a.contacts()[0]
        .last_seen
        .expect("last seen after the close");
    assert!(seen > 1_700_000_000);
    // The time survives a restart; a contact never connected stays without one.
    a.add_contact(&address_of(3), "Ünal").unwrap();
    let again = Easy::restore(identity(1), &a.save()).unwrap();
    let list = again.contacts();
    let berit = list.iter().find(|c| c.label == "Berit").unwrap();
    let unal = list.iter().find(|c| c.label == "Ünal").unwrap();
    assert_eq!(berit.last_seen, Some(seen));
    assert_eq!(unal.last_seen, None);
}

#[test]
fn a_contact_request_carries_the_first_words_and_a_stranger_can_answer_it() {
    let mut a = easy(1);
    let mut b = easy(2);
    a.set_nick("Anna").unwrap();
    a.request_send(&address_of(2), "Berit", "Hi, we met at the market")
        .unwrap();
    assert_eq!(a.contacts().len(), 1);
    assert_eq!(
        a.chat_log(&address_of(2), 0).unwrap()[0].text,
        "Hi, we met at the market"
    );
    assert!(b.requests().is_empty() && b.contacts().is_empty());
    connect(&mut a, &mut b);
    assert!(settle(&mut [&mut a, &mut b], |n| !n[1]
        .requests()
        .is_empty()));
    let (address, nick, message) = b.requests().remove(0);
    assert_eq!(host_text(&address), address_of(1));
    assert_eq!(
        (nick.as_str(), message.as_str()),
        ("Anna", "Hi, we met at the market")
    );
    // Nothing is granted: no contact, no chat from the stranger, until it is accepted.
    assert!(b.contacts().is_empty());
    assert!(settle(&mut [&mut a, &mut b], |n| n[0]
        .chat_log(&address_of(2), 0)
        .unwrap()[0]
        .delivered));
    b.request_accept(&address_of(1), "").unwrap();
    assert!(b.requests().is_empty());
    let contacts = b.contacts();
    assert_eq!(contacts[0].label, "Anna");
    let log = b.chat_log(&address_of(1), 0).unwrap();
    assert_eq!(
        (log[0].text.as_str(), log[0].outgoing),
        ("Hi, we met at the market", false)
    );
    // Now both are contacts and hold a secret: the session ends and the next one is protected.
    let pb = identity(2).peer_id().unwrap();
    assert!(settle_saving(&mut [&mut a, &mut b], |n| n[0]
        .node()
        .has_psk(pb)
        && !n[0].node().peers().any(|p| p == pb)));
    connect_to(&mut a, &mut b, 2);
    assert!(settle(&mut [&mut a, &mut b], |n| n[0]
        .node()
        .peers()
        .any(|p| p == pb)));
    b.chat_send(&address_of(1), "Hello Anna").unwrap();
    assert!(settle(&mut [&mut a, &mut b], |n| n[0]
        .chat_log(&address_of(2), 0)
        .unwrap()
        .len()
        == 2));
}

/// Like `settle`, and saves as an app does: secrets that came in are confirmed once saved.
fn settle_saving(nodes: &mut [&mut Easy], done: impl Fn(&[&mut Easy]) -> bool) -> bool {
    for _ in 0..400 {
        for node in nodes.iter_mut() {
            node.poll(Duration::from_millis(5));
            if node.secrets_changed() {
                node.confirm_saved();
            }
        }
        if done(nodes) {
            return true;
        }
    }
    false
}

#[test]
fn a_declined_or_blocked_sender_is_not_heard_and_a_contact_needs_no_request() {
    let mut a = easy(1);
    let mut b = easy(2);
    a.request_send(&address_of(2), "B", "first").unwrap();
    connect(&mut a, &mut b);
    assert!(settle(&mut [&mut a, &mut b], |n| !n[1]
        .requests()
        .is_empty()));
    assert!(b.request_decline(&address_of(1)).unwrap());
    assert!(b.requests().is_empty() && b.contacts().is_empty());
    // A second request of the declined sender is acknowledged and dropped.
    a.request_send(&address_of(2), "B", "second").unwrap();
    assert!(settle(&mut [&mut a, &mut b], |n| n[0]
        .chat_log(&address_of(2), 0)
        .unwrap()
        .iter()
        .all(|e| e.delivered)));
    assert!(b.requests().is_empty());
    // The decision survives a restart.
    let mut again = Easy::restore(identity(2), &b.save()).unwrap();
    assert!(again.request_decline(&address_of(1)).is_ok());
    // A blocked sender is refused at the door.
    let mut c = easy(3);
    b.block(&address_of(3)).unwrap();
    c.request_send(&address_of(2), "B", "hello").unwrap();
    connect(&mut c, &mut b);
    assert!(!settle(&mut [&mut c, &mut b], |n| !n[1]
        .requests()
        .is_empty()));
    // A contact has no need for a request: it is ignored.
    let mut d = easy(4);
    b.add_contact(&address_of(4), "D").unwrap();
    d.request_send(&address_of(2), "B", "hi again").unwrap();
    connect(&mut d, &mut b);
    assert!(!settle(&mut [&mut d, &mut b], |n| !n[1]
        .requests()
        .is_empty()));
}

#[test]
fn requests_are_bounded_and_kept_across_a_restart() {
    let mut a = easy(1);
    assert!(matches!(
        a.request_send(&address_of(2), "B", "  "),
        Err(EasyError::Request(request::RequestError::InvalidMessage))
    ));
    let long = "x".repeat(request::MAX_MESSAGE + 1);
    assert!(a.request_send(&address_of(2), "B", &long).is_err());
    assert!(
        a.contacts().is_empty(),
        "nothing is added by a refused request"
    );
    a.request_send(&address_of(2), "B", &"x".repeat(request::MAX_MESSAGE))
        .unwrap();
    let mut b = easy(2);
    connect(&mut a, &mut b);
    assert!(settle(&mut [&mut a, &mut b], |n| !n[1]
        .requests()
        .is_empty()));
    let state = b.save();
    let mut again = Easy::restore(identity(2), &state).unwrap();
    assert_eq!(again.requests().len(), 1);
    assert!(matches!(
        again.request_accept(&address_of(9), ""),
        Err(EasyError::NoRequest)
    ));
    let mut damaged = state.clone();
    let last = damaged.len() - 1;
    damaged[last] ^= 0xff;
    let _ = Easy::restore(identity(2), &damaged);
}

fn connect_to(a: &mut Easy, b: &mut Easy, expected: u8) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let left = TcpStream::connect(addr).unwrap();
    let (right, _) = listener.accept().unwrap();
    let peer = identity(expected).peer_id().unwrap();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.node_mut().accept_tcp(right, |_| true, WAIT));
        a.node_mut().connect_tcp(left, Some(peer), WAIT).unwrap();
        accepted.join().unwrap().unwrap();
    });
}

#[test]
fn accepting_a_request_gives_both_sides_the_secret_over_the_session() {
    let (pa, pb) = (
        identity(1).peer_id().unwrap(),
        identity(2).peer_id().unwrap(),
    );
    let mut a = easy(1);
    let mut b = easy(2);
    a.request_send(&address_of(2), "B", "We met at the pass")
        .unwrap();
    connect(&mut a, &mut b);
    assert!(settle(&mut [&mut a, &mut b], |n| !n[1]
        .requests()
        .is_empty()));
    // Before the answer nobody holds a secret.
    assert!(!a.node().has_psk(pb) && !b.node().has_psk(pa));
    b.request_accept(&address_of(1), "").unwrap();
    // The secret goes back over the session; B ends that session once A confirmed.
    assert!(settle_saving(&mut [&mut a, &mut b], |n| n[0]
        .node()
        .has_psk(pb)
        && !n[0].node().peers().any(|p| p == pb)));
    assert_eq!(
        a.node().psk_state(),
        b.node()
            .psk_state()
            .iter()
            .map(|(_, s)| (pb, *s))
            .collect::<Vec<_>>()
    );
    // A new session runs under the secret: both are protected contacts, and chat works.
    connect_to(&mut a, &mut b, 2);
    assert!(settle(&mut [&mut a, &mut b], |n| n[0]
        .node()
        .peers()
        .any(|p| p == pb)));
    assert!(!a.node().limited(pb) && !b.node().limited(pa));
    assert!(!a.node().needs_repair(pb) && !b.node().needs_repair(pa));
    b.chat_send(&address_of(1), "Hello Anna").unwrap();
    assert!(settle(&mut [&mut a, &mut b], |n| n[0]
        .chat_log(&address_of(2), 0)
        .unwrap()
        .len()
        == 2));
    // The secret is permanent: a second request does not change it.
    let secret = a.node().psk_state();
    a.request_send(&address_of(2), "B", "again").unwrap();
    assert_eq!(a.node().psk_state(), secret);
}

/// Block removes a waiting request and keeps the sender out until the block is lifted; ignoring
/// removes it as well.
#[test]
fn blocking_or_ignoring_a_sender_removes_the_request() {
    let mut a = easy(1);
    let mut b = easy(2);
    a.set_nick("Anna").unwrap();
    a.request_send(&address_of(2), "Berit", "Hi").unwrap();
    connect(&mut a, &mut b);
    assert!(settle(&mut [&mut a, &mut b], |n| !n[1]
        .requests()
        .is_empty()));
    assert_eq!(b.requests().len(), 1);
    b.block(&address_of(1)).unwrap();
    assert!(b.requests().is_empty());
    assert!(matches!(
        b.request_accept(&address_of(1), ""),
        Err(EasyError::NoRequest)
    ));
    assert!(b.unblock(&address_of(1)).unwrap());
    let mut c = easy(3);
    c.request_send(&address_of(2), "Berit", "Hello").unwrap();
    connect(&mut c, &mut b);
    assert!(settle(&mut [&mut c, &mut b], |n| !n[1]
        .requests()
        .is_empty()));
    assert!(b.request_decline(&address_of(3)).unwrap());
    assert!(b.requests().is_empty());
}

/// The announcement number of a restart never falls below what the state kept: a clock that
/// went back (no time source) must not make the node's announcements look old to its neighbours.
#[test]
fn a_restart_numbers_its_announcements_above_the_kept_mark() {
    let mut easy = easy(1);
    easy.node.raise_sequence(4_000_000_000);
    let mark = easy.node.sequence_mark().unwrap();
    assert!(mark >= 4_000_000_000);
    let bytes = easy.save();
    let back = Easy::restore(identity(1), &bytes).unwrap();
    assert!(back.node.sequence_mark().unwrap() >= mark);
    // a state from before this section is still read
    let mut old = bytes.clone();
    let at = old.iter().position(|b| *b == b'N').unwrap();
    old.drain(at..at + 5);
    assert!(Easy::restore(identity(1), &old).is_ok());
}
