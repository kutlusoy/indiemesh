use super::*;
use crate::{
    gateway::tests::{join, key},
    Config,
};
use std::time::Duration;

const TICK: Duration = Duration::from_millis(2);

struct Side {
    node: Node,
    files: Files,
    trust: TrustStore<8>,
}

fn dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("im-file-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    path
}

fn side(seed: u8, name: &str) -> Side {
    let node = Node::new(key(seed), Config::default()).unwrap();
    let trust = TrustStore::new(node.peer_id());
    Side {
        node,
        files: Files::new(dir(name)).unwrap(),
        trust,
    }
}

fn add(side: &mut Side, other: PeerId) {
    side.trust.trust_verified(other, Caps::MESSAGE).unwrap();
}

fn step(a: &mut Side, b: &mut Side, now: u64) {
    for s in [&mut *a, &mut *b] {
        let events = s.node.poll(TICK);
        s.files.poll(&mut s.node, &s.trust, &events, now);
    }
}

fn run(
    a: &mut Side,
    b: &mut Side,
    from: u64,
    rounds: u64,
    done: impl Fn(&Side, &Side) -> bool,
) -> bool {
    for i in 0..rounds {
        step(a, b, from + i);
        if done(a, b) {
            return true;
        }
    }
    false
}

fn pair(name: &str) -> (Side, Side, PeerId, PeerId) {
    let (mut a, mut b) = (side(1, &format!("{name}a")), side(2, &format!("{name}b")));
    let (pa, pb) = (a.node.peer_id(), b.node.peer_id());
    add(&mut a, pb);
    add(&mut b, pa);
    step(&mut a, &mut b, 0);
    join(&mut a.node, &mut b.node);
    (a, b, pa, pb)
}

fn source(name: &str, size: usize) -> (PathBuf, Vec<u8>) {
    let data: Vec<u8> = (0..size).map(|i| (i * 7 + i / 251) as u8).collect();
    let path = dir(name);
    fs::write(&path, &data).unwrap();
    (path, data)
}

fn state(side: &Side, id: &FileId) -> State {
    side.files.info(id).unwrap().state
}

#[test]
fn a_picture_arrives_without_a_tap_and_matches() {
    let (mut a, mut b, pa, pb) = pair("pic");
    let (path, data) = source("pic-src", 100_000);
    let id = a.files.send(pb, "photo.jpg", &path, 1).unwrap();
    assert!(run(&mut a, &mut b, 1, 3000, |a, _| state(a, &id) == State::Done));
    assert_eq!(fs::read(b.files.stored_path(&id).unwrap()).unwrap(), data);
    let got = b.files.list(&pa);
    assert_eq!(got.len(), 1);
    assert_eq!(
        (got[0].name.as_str(), got[0].state),
        ("photo.jpg", State::Done)
    );
}

#[test]
fn another_file_waits_for_a_tap() {
    let (mut a, mut b, pa, pb) = pair("tap");
    let (path, data) = source("tap-src", 20_000);
    let id = a.files.send(pb, "notes.txt", &path, 1).unwrap();
    run(&mut a, &mut b, 1, 300, |_, b| b.files.info(&id).is_some());
    assert_eq!(state(&b, &id), State::Offered);
    assert!(!run(&mut a, &mut b, 400, 200, |a, _| state(a, &id)
        == State::Done));
    b.files.accept(&id).unwrap();
    assert!(run(&mut a, &mut b, 700, 2000, |a, _| state(a, &id)
        == State::Done));
    assert_eq!(state(&b, &id), State::Done);
    assert_eq!(fs::read(b.files.stored_path(&id).unwrap()).unwrap(), data);
    assert_eq!(b.files.list(&pa)[0].size, 20_000);
}

#[test]
fn an_offer_counts_for_the_alert_only_while_it_waits_for_a_decision() {
    let (mut a, mut b, pa, pb) = pair("alert");
    let (path, _) = source("alert-src", 20_000);
    let id = a.files.send(pb, "notes.txt", &path, 1).unwrap();
    assert!(
        a.files.offered_peers().is_empty(),
        "outgoing files do not count"
    );
    run(&mut a, &mut b, 1, 300, |_, b| b.files.info(&id).is_some());
    assert_eq!(b.files.offered_peers(), vec![pa]);
    b.files.refuse(&id).unwrap();
    assert!(b.files.offered_peers().is_empty());
}

#[test]
fn a_refused_file_is_not_kept() {
    let (mut a, mut b, _, pb) = pair("no");
    let (path, _) = source("no-src", 5_000);
    let id = a.files.send(pb, "x.bin", &path, 1).unwrap();
    run(&mut a, &mut b, 1, 300, |_, b| b.files.info(&id).is_some());
    b.files.refuse(&id).unwrap();
    assert!(run(&mut a, &mut b, 400, 500, |a, _| state(a, &id)
        == State::Refused));
    assert!(b.files.stored_path(&id).is_none());
}

#[test]
fn a_stranger_gets_no_file() {
    let (mut a, mut b, pa, pb) = pair("stranger");
    b.trust = TrustStore::new(b.node.peer_id());
    let (path, _) = source("stranger-src", 5_000);
    let id = a.files.send(pb, "x.png", &path, 1).unwrap();
    run(&mut a, &mut b, 1, 300, |_, _| false);
    assert!(b.files.list(&pa).is_empty());
    assert_ne!(state(&a, &id), State::Done);
}

#[test]
fn an_interrupted_transfer_resumes() {
    let (mut a, mut b, _, pb) = pair("resume");
    let (path, data) = source("resume-src", 300_000);
    let id = a.files.send(pb, "big.png", &path, 1).unwrap();
    run(&mut a, &mut b, 1, 3000, |_, b| {
        b.files.info(&id).is_some_and(|i| i.done > 20_000)
    });
    let mid = b.files.info(&id).unwrap().done;
    assert!(mid > 0 && mid < 300_000);
    let ca = a.files.items[0].channel.unwrap();
    a.node.reset(ca).unwrap();
    // The clock runs fast so that the wait before the next try costs few rounds.
    let mut done = false;
    for i in 0..20_000u64 {
        step(&mut a, &mut b, 5_000 + i * 100);
        if state(&a, &id) == State::Done {
            done = true;
            break;
        }
    }
    assert!(done);
    assert_eq!(fs::read(b.files.stored_path(&id).unwrap()).unwrap(), data);
}

#[test]
fn names_and_offers_are_checked() {
    assert!(valid_name("a b.txt"));
    for bad in ["", ".", "..", "a/b", "a\\b", "c:x", "a\nb"] {
        assert!(!valid_name(bad), "{bad:?}");
    }
    let hash = [7u8; 32];
    let offer = encode_offer(&[1; 8], 9, &hash, "x.txt");
    assert_eq!(decode_offer(&offer).unwrap().3, "x.txt");
    assert!(decode_offer(&offer[..offer.len() - 1]).is_none());
    let mut bad = offer.clone();
    bad[1] = 9;
    assert!(decode_offer(&bad).is_none());
    assert!(decode_reply(&reply(ACCEPT, &[1; 8], 5)).is_some());
    assert!(decode_reply(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).is_none());
}

#[test]
fn limits_are_kept() {
    let (mut a, _, _, pb) = pair("limit");
    let empty = dir("limit-empty");
    fs::write(&empty, b"").unwrap();
    assert_eq!(
        a.files.send(pb, "e", &empty, 1),
        Err(FileError::InvalidSize)
    );
    let (path, _) = source("limit-src", 10);
    assert_eq!(
        a.files.send(pb, "a/b", &path, 1),
        Err(FileError::InvalidName)
    );
    for _ in 0..MAX_ACTIVE {
        a.files.send(pb, "f.bin", &path, 1).unwrap();
    }
    assert_eq!(a.files.send(pb, "f.bin", &path, 1), Err(FileError::TooMany));
}

#[test]
fn a_list_saved_without_times_is_still_read() {
    let (mut a, _, _, pb) = pair("v1");
    let (path, _) = source("v1-src", 50);
    let id = a.files.send(pb, "a.txt", &path, 7_000).unwrap();
    let v2 = a.files.save();
    assert_eq!(a.files.info(&id).unwrap().time_ms, 7_000);
    let mut b = Files::new(dir("v1-b")).unwrap();
    b.restore(&v2).unwrap();
    // The same item as the old format wrote it: no time after the done octet.
    let mut v1 = vec![1u8, 0, 1];
    v1.extend_from_slice(pb.as_bytes());
    v1.extend_from_slice(&id);
    v1.extend_from_slice(&[1, 0]);
    v1.extend_from_slice(&50u32.to_be_bytes());
    v1.extend_from_slice(&[0; 32]);
    v1.push(5);
    v1.extend_from_slice(b"a.txt");
    let mut old = Files::new(a.files.dir.clone()).unwrap();
    old.restore(&v1).unwrap();
    let info = old.info(&id).unwrap();
    assert_eq!((info.name.as_str(), info.state), ("a.txt", State::Waiting));
    assert!(info.time_ms > 0);
    assert!(old.restore(&v1[..v1.len() - 1]).is_err());
}

fn stranger_pair(name: &str) -> (Side, Side, PeerId, PeerId) {
    let (mut a, mut b) = (side(1, &format!("{name}a")), side(2, &format!("{name}b")));
    let (pa, pb) = (a.node.peer_id(), b.node.peer_id());
    step(&mut a, &mut b, 0);
    join(&mut a.node, &mut b.node);
    (a, b, pa, pb)
}

const ROOM: [u8; 16] = [7; 16];
const KEY: [u8; 32] = [9; 32];

fn keys(key: [u8; 32]) -> HashMap<[u8; 16], [u8; 32]> {
    HashMap::from([(ROOM, key)])
}

#[test]
fn a_room_offer_survives_the_wire_and_the_proof_binds_sender_and_content() {
    let id = [1u8; 8];
    let hash = [2u8; 32];
    let sender = key(1).peer_id().unwrap();
    let other = key(2).peer_id().unwrap();
    let proof = room_proof(&KEY, &ROOM, &sender, &id, &hash);
    let bytes = encode_room_offer(&id, 500, &hash, "a.png", &ROOM, &proof);
    assert_eq!(bytes[1], OFFER_ROOM);
    let ((got, size, h, name), room, p) = decode_room_offer(&bytes).unwrap();
    assert_eq!(
        (got, size, h, name.as_str(), room, p),
        (id, 500, hash, "a.png", ROOM, proof)
    );
    assert!(decode_room_offer(&bytes[..bytes.len() - 1]).is_none());
    assert!(decode_offer(&bytes).is_none());
    assert_ne!(proof, room_proof(&KEY, &ROOM, &other, &id, &hash));
    assert_ne!(proof, room_proof(&KEY, &ROOM, &sender, &id, &[3u8; 32]));
    assert_ne!(proof, room_proof(&[8u8; 32], &ROOM, &sender, &id, &hash));
}

#[test]
fn the_room_offer_matches_the_pinned_vector() {
    let sender = key(1).peer_id().unwrap();
    let (id, hash) = ([5u8; 8], [6u8; 32]);
    let proof = room_proof(&[4; 32], &[3; 16], &sender, &id, &hash);
    let bytes = encode_room_offer(&id, 1000, &hash, "a.jpg", &[3; 16], &proof);
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(hex, "01050505050505050505000003e8060606060606060606060606060606060606060606060606060606060606060605612e6a7067030303030303030303030303030303036b99b0ac3a4b4ebfee766047be396834");
}

#[test]
fn members_who_are_no_contacts_get_a_picture_of_the_room() {
    let (mut a, mut b, _pa, pb) = stranger_pair("room");
    a.files.set_room_keys(keys(KEY));
    b.files.set_room_keys(keys(KEY));
    let (path, data) = source("room-src", 50_000);
    let id = a.files.send_room(&[pb], ROOM, "p.jpg", &path, 1).unwrap();
    assert!(run(&mut a, &mut b, 1, 3000, |a, _| state(a, &id) == State::Done));
    assert_eq!(fs::read(b.files.stored_path(&id).unwrap()).unwrap(), data);
    let card = &a.files.list_room(&ROOM)[0];
    assert_eq!(
        (card.recipients, card.delivered, card.state),
        (1, 1, State::Done)
    );
    assert_eq!(b.files.list_room(&ROOM).len(), 1);
    assert!(b.files.list(&a.node.peer_id()).is_empty());
}

#[test]
fn a_wrong_key_or_a_stranger_without_the_room_gets_nothing() {
    let (mut a, mut b, _pa, pb) = stranger_pair("wrong");
    a.files.set_room_keys(keys(KEY));
    b.files.set_room_keys(keys([1; 32]));
    let (path, _) = source("wrong-src", 1000);
    let id = a.files.send_room(&[pb], ROOM, "p.jpg", &path, 1).unwrap();
    assert!(!run(&mut a, &mut b, 1, 1500, |a, _| state(a, &id) == State::Done));
    assert!(b.files.list_room(&ROOM).is_empty());

    let (mut c, mut d, _pc, pd) = stranger_pair("plain");
    c.files.set_room_keys(keys(KEY));
    let (path, _) = source("plain-src", 1000);
    let id = c.files.send_room(&[pd], ROOM, "p.jpg", &path, 1).unwrap();
    assert!(!run(&mut c, &mut d, 1, 1500, |c, _| state(c, &id) == State::Done));
    assert!(d.files.list_room(&ROOM).is_empty());
}

#[test]
fn a_room_takes_only_small_files_and_few_members() {
    let (mut a, _b, _pa, pb) = stranger_pair("limit");
    a.files.set_room_keys(keys(KEY));
    let (big, _) = source("limit-big", MAX_ROOM_FILE as usize + 1);
    assert_eq!(
        a.files.send_room(&[pb], ROOM, "big.bin", &big, 1),
        Err(FileError::InvalidSize)
    );
    let (small, _) = source("limit-small", 100);
    assert_eq!(
        a.files.send_room(&[pb], [5; 16], "s.bin", &small, 1),
        Err(FileError::NoFile)
    );
    let many: Vec<PeerId> = (10..30).map(|s| key(s).peer_id().unwrap()).collect();
    a.files.send_room(&many, ROOM, "s.bin", &small, 1).unwrap();
    assert_eq!(a.files.items.len(), ROOM_RECIPIENTS);
}

#[test]
fn the_saved_list_keeps_the_room() {
    let (mut a, _b, _pa, pb) = stranger_pair("save");
    a.files.set_room_keys(keys(KEY));
    let (small, _) = source("save-src", 100);
    let id = a.files.send_room(&[pb], ROOM, "s.bin", &small, 1).unwrap();
    let bytes = a.files.save();
    let mut again = Files::new(a.files.dir.clone()).unwrap();
    again.restore(&bytes).unwrap();
    assert_eq!(again.info(&id).unwrap().room, Some(ROOM));
    assert!(again.list(&pb).is_empty());
    a.files.clear_room(&ROOM);
    assert!(a.files.list_room(&ROOM).is_empty());
}

fn fake(peer: PeerId, id: FileId, state: State, time_ms: u64) -> Item {
    Item {
        info: Info {
            id,
            peer,
            outgoing: false,
            name: "x.bin".into(),
            size: 10,
            state,
            done: 0,
            time_ms,
            room: None,
            recipients: 0,
            delivered: 0,
        },
        hash: [0; 32],
        channel: None,
        stage: Stage::Idle,
        tx: Vec::new(),
        rx: Vec::new(),
        accepted: false,
        file: None,
        read: 0,
        retry_at: 0,
        tries: 0,
        closing: false,
    }
}

#[test]
fn an_id_that_another_transfer_uses_is_not_served() {
    let (mut a, mut b, pa, pb) = pair("clash");
    let (path, _) = source("clash-src", 5_000);
    let id = a.files.send(pb, "x.png", &path, 1).unwrap();
    // B already has an outgoing transfer under the same id (a sender chose it on purpose).
    let own = b.files.send(pa, "y.png", &path, 1).unwrap();
    b.files.items[0].info.id = id;
    let _ = own;
    run(&mut a, &mut b, 1, 600, |_, _| false);
    assert_ne!(state(&a, &id), State::Done);
    assert_eq!(b.files.items.len(), 1);
    assert!(b.files.items[0].info.outgoing);
    // The same id from another sender is no different.
    b.files.items.clear();
    b.files
        .items
        .push(fake(key(9).peer_id().unwrap(), id, State::Done, 1));
    run(&mut a, &mut b, 700, 600, |_, _| false);
    assert_ne!(state(&a, &id), State::Done);
    assert_eq!(b.files.items.len(), 1);
}

#[test]
fn the_list_is_bounded_and_old_refused_entries_make_way() {
    let (mut a, mut b, pa, pb) = pair("cap");
    let other = key(9).peer_id().unwrap();
    for n in 0..MAX_ITEMS {
        let id = (n as u64).to_be_bytes();
        b.files.items.push(fake(other, id, State::Done, 1000));
    }
    let (path, _) = source("cap-src", 5_000);
    let id = a.files.send(pb, "x.bin", &path, 1).unwrap();
    run(&mut a, &mut b, 1, 600, |_, _| false);
    assert_eq!(b.files.items.len(), MAX_ITEMS);
    assert!(b.files.list(&pa).is_empty());
    assert_ne!(state(&a, &id), State::Done);
    // An old refused entry is dropped for the new offer.
    b.files.items[5].info.state = State::Refused;
    b.files.items[5].info.time_ms = 1;
    run(&mut a, &mut b, 20_000, 1500, |_, b| {
        b.files.info(&id).is_some()
    });
    assert_eq!(b.files.items.len(), MAX_ITEMS);
    assert!(b.files.info(&id).is_some());
}

#[test]
fn entries_nothing_will_use_are_forgotten_after_their_time() {
    let (mut a, mut b, _, _) = pair("prune");
    let other = key(9).peer_id().unwrap();
    b.files
        .items
        .push(fake(other, [1; 8], State::Refused, 1000));
    b.files
        .items
        .push(fake(other, [2; 8], State::Offered, 1000));
    b.files.items.push(fake(other, [3; 8], State::Done, 1000));
    let day = 24 * 3600 * 1000;
    run(&mut a, &mut b, 2 * day, 3, |_, _| false);
    assert!(b.files.info(&[1; 8]).is_none());
    assert!(b.files.info(&[2; 8]).is_some(), "an offer waits a week");
    run(&mut a, &mut b, 8 * day + 1000, 3, |_, _| false);
    assert!(b.files.info(&[2; 8]).is_none());
    assert!(b.files.info(&[3; 8]).is_some(), "a received file stays");
}

#[test]
fn a_repeat_offer_that_changes_name_or_room_is_not_the_same_transfer() {
    for (name, room, same) in [
        ("x.png", None, true),
        ("other.png", None, false),
        ("x.png", Some([7u8; 16]), false),
    ] {
        let (mut a, mut b, pa, pb) = pair("repeat");
        let (path, _) = source("repeat-src", 5_000);
        let id = a.files.send(pb, "x.png", &path, 1).unwrap();
        // B already knows this offer, under the context given here.
        let mut known = fake(pa, id, State::Offered, 1);
        known.info.size = a.files.items[0].info.size;
        known.info.name = name.into();
        known.info.room = room;
        known.hash = a.files.items[0].hash;
        b.files.items.push(known);
        run(&mut a, &mut b, 1, 100, |_, _| false);
        assert_eq!(b.files.items[0].channel.is_some(), same, "{name} {room:?}");
        assert_eq!(b.files.items.len(), 1);
        assert_eq!(b.files.items[0].info.name, name);
    }
}

#[test]
fn two_real_senders_with_one_id_cannot_overwrite_each_other() {
    let (mut a, mut b, pa, pb) = pair("two");
    let mut c = side(3, "twoc");
    let pc = c.node.peer_id();
    add(&mut c, pb);
    add(&mut b, pc);
    join(&mut c.node, &mut b.node);
    let (path_a, data_a) = source("two-a", 6_000);
    let (path_c, _) = source("two-c", 7_000);
    let id = a.files.send(pb, "a.png", &path_a, 1).unwrap();
    let other = c.files.send(pb, "c.png", &path_c, 1).unwrap();
    // The second sender chose the same id on purpose.
    let at = c
        .files
        .items
        .iter()
        .position(|i| i.info.id == other)
        .unwrap();
    c.files.items[at].info.id = id;
    for now in 1..4000 {
        for s in [&mut a, &mut b, &mut c] {
            let events = s.node.poll(TICK);
            s.files.poll(&mut s.node, &s.trust, &events, now);
        }
        if b.files.info(&id).is_some_and(|i| i.state == State::Done) {
            break;
        }
    }
    // One transfer owns the id on the receiver; the file is whole and from one sender only.
    assert_eq!(b.files.items.iter().filter(|i| i.info.id == id).count(), 1);
    let item = b.files.info(&id).unwrap();
    if item.state == State::Done {
        let got = fs::read(b.files.stored_path(&id).unwrap()).unwrap();
        let from_a = item.peer == pa && got == data_a;
        let from_c = item.peer == pc && got.len() == 7_000;
        assert!(from_a || from_c, "a mixed file");
    }
    assert!(b.files.items.len() <= 2);
}

#[test]
fn a_full_list_drops_a_room_offer_until_an_old_refused_entry_makes_way() {
    let (mut a, mut b, _pa, pb) = stranger_pair("roomcap");
    a.files.set_room_keys(keys(KEY));
    b.files.set_room_keys(keys(KEY));
    let other = key(9).peer_id().unwrap();
    for n in 0..MAX_ITEMS {
        b.files
            .items
            .push(fake(other, (n as u64).to_be_bytes(), State::Done, 1000));
    }
    let (path, _) = source("roomcap-src", 3_000);
    let id = a.files.send_room(&[pb], ROOM, "p.jpg", &path, 1).unwrap();
    run(&mut a, &mut b, 1, 600, |_, _| false);
    assert_eq!(b.files.items.len(), MAX_ITEMS);
    assert!(b.files.list_room(&ROOM).is_empty());
    assert_ne!(state(&a, &id), State::Done);
    b.files.items[5].info.state = State::Refused;
    b.files.items[5].info.time_ms = 1;
    run(&mut a, &mut b, 20_000, 1500, |_, b| {
        b.files.info(&id).is_some()
    });
    assert_eq!(b.files.items.len(), MAX_ITEMS);
    assert!(b.files.info(&id).is_some());
}
