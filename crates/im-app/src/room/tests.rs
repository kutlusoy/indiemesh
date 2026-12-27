use super::*;
use crate::{
    gateway::tests::{join, key},
    Config, RouterConfig,
};
use std::time::Duration;

const TICK: Duration = Duration::from_millis(2);
const NOW: u64 = 1_800_000_000_000;

struct Side {
    node: Node,
    rooms: Rooms,
}

fn side(seed: u8) -> Side {
    let mut node = Node::new(key(seed), Config::default()).unwrap();
    node.enable_routing(RouterConfig {
        announce_interval_ms: 500,
        lifetime_s: 10,
        forward_jitter_ms: 20,
        ..RouterConfig::host()
    })
    .unwrap();
    node.accept_routed(|_| true);
    Side {
        node,
        rooms: Rooms::new(),
    }
}

fn run(
    sides: &mut [&mut Side],
    from: u64,
    rounds: u64,
    done: impl Fn(&[&mut Side]) -> bool,
) -> bool {
    for i in 0..rounds {
        for s in sides.iter_mut() {
            let events = s.node.poll(TICK);
            s.rooms.poll(&mut s.node, &events, from + i);
        }
        if done(sides) {
            return true;
        }
    }
    false
}

fn texts(side: &Side, id: &str) -> Vec<String> {
    side.rooms
        .log(id, 0)
        .unwrap()
        .iter()
        .map(|e| e.text.clone())
        .collect()
}

#[test]
fn an_invite_survives_the_link_and_nothing_else_does() {
    let mut rooms = Rooms::new();
    let invite = rooms.create("Picnic", 24, NOW).unwrap();
    let link = invite.link();
    assert!(link.len() <= 126, "{}", link.len());
    let back = Invite::parse(&link).unwrap();
    assert_eq!(
        (back.id, back.key, back.name.as_str()),
        (invite.id, invite.key, "Picnic")
    );
    // The end is kept to the minute.
    assert!(back.end_ms.abs_diff(invite.end_ms) < 60_000);
    assert!(Invite::parse(&link.to_uppercase()).is_ok());
    assert_eq!(Invite::parse("indiemesh:abc"), Err(RoomError::Invite));
    assert_eq!(
        Invite::parse(&link[..link.len() - 1]),
        Err(RoomError::Invite)
    );
    assert_eq!(Invite::parse(&format!("{link}a")), Err(RoomError::Invite));
    assert_eq!(rooms.create("", 1, NOW), Err(RoomError::Arguments));
    assert_eq!(rooms.create("x", 0, NOW), Err(RoomError::Arguments));
    assert_eq!(
        rooms.create("x", MAX_HOURS + 1, NOW),
        Err(RoomError::Arguments)
    );
    assert_eq!(rooms.join(&link, back.end_ms + 1), Err(RoomError::Ended));
}

#[test]
fn two_members_find_each_other_and_talk_without_a_server() {
    let (mut a, mut b) = (side(1), side(2));
    join(&mut a.node, &mut b.node);
    let invite = a.rooms.create("Picnic", 1, NOW).unwrap();
    let id = id_text(&invite.id);
    b.rooms.join(&invite.link(), NOW).unwrap();
    assert!(run(&mut [&mut a, &mut b], NOW, 600, |s| {
        s.iter().all(|x| {
            x.rooms
                .chans
                .values()
                .any(|c| c.joined.contains(&invite.id))
        })
    }));
    a.rooms.send(&id, "hello room", NOW + 700).unwrap();
    b.rooms.send(&id, "hi there", NOW + 700).unwrap();
    assert!(run(&mut [&mut a, &mut b], NOW + 700, 300, |s| {
        s[0].rooms.log(&id, 0).unwrap().len() == 2 && s[1].rooms.log(&id, 0).unwrap().len() == 2
    }));
    let mut got = texts(&a, &id);
    got.sort();
    assert_eq!(got, ["hello room", "hi there"]);
    let from_b = a
        .rooms
        .log(&id, 0)
        .unwrap()
        .into_iter()
        .find(|e| e.text == "hi there")
        .unwrap();
    assert_eq!(from_b.author, Some(b.node.peer_id()));
    assert_eq!(a.rooms.list(NOW + 1000)[0].unread, 1);
    a.rooms.read(&id).unwrap();
    assert_eq!(a.rooms.list(NOW + 1000)[0].unread, 0);
    assert_eq!(a.rooms.list(NOW + 1000)[0].members, 1);
}

#[test]
fn somebody_with_the_wrong_key_is_not_a_member() {
    let (mut a, mut b) = (side(1), side(2));
    join(&mut a.node, &mut b.node);
    let invite = a.rooms.create("Picnic", 1, NOW).unwrap();
    // B knows the id but guesses the key.
    let forged = Invite {
        key: [7; 32],
        ..invite.clone()
    };
    b.rooms.join(&forged.link(), NOW).unwrap();
    let id = id_text(&invite.id);
    run(&mut [&mut a, &mut b], NOW, 800, |_| false);
    a.rooms.send(&id, "secret", NOW + 900).unwrap();
    run(&mut [&mut a, &mut b], NOW + 900, 200, |_| false);
    assert!(texts(&b, &id).is_empty());
    assert!(a.rooms.list(NOW + 1000)[0].members == 0);
}

#[test]
fn a_room_ends_and_is_forgotten_and_the_list_is_kept() {
    let mut a = side(1);
    let invite = a.rooms.create("Short", 1, NOW).unwrap();
    a.rooms.create("Other", 2, NOW).unwrap();
    let saved = Rooms::restore(&a.rooms.save(), NOW).unwrap();
    assert_eq!(saved.list(NOW).len(), 2);
    // After the first end only one is left on restore.
    let later = Rooms::restore(&a.rooms.save(), invite.end_ms + 120_000).unwrap();
    assert_eq!(later.list(0).len(), 1);
    run(&mut [&mut a], invite.end_ms + 120_000, 2, |_| false);
    assert_eq!(a.rooms.list(0).len(), 1);
    assert!(Rooms::restore(&[1, 9], NOW).is_err());
    let bytes = a.rooms.save();
    assert!(Rooms::restore(&bytes[..bytes.len() - 1], NOW).is_err());
    a.rooms.leave(&id_text(&a.rooms.list(0)[0].id)).unwrap();
    assert!(a.rooms.list(0).is_empty());
}

#[test]
fn texts_are_checked() {
    let mut rooms = Rooms::new();
    let id = id_text(&rooms.create("x", 1, NOW).unwrap().id);
    assert_eq!(rooms.send(&id, " ", NOW), Err(RoomError::Text));
    assert_eq!(
        rooms.send(&id, &"x".repeat(MAX_TEXT + 1), NOW),
        Err(RoomError::Text)
    );
    assert_eq!(
        rooms.send(&"0".repeat(32), "x", NOW),
        Err(RoomError::Unknown)
    );
    assert!(rooms.send(&id, "ok", NOW).is_ok());
}

fn run_fast(
    sides: &mut [&mut Side],
    rounds: u64,
    step_ms: u64,
    done: impl Fn(&[&mut Side]) -> bool,
) -> bool {
    for i in 0..rounds {
        for s in sides.iter_mut() {
            let events = s.node.poll(TICK);
            s.rooms.poll(&mut s.node, &events, NOW + i * step_ms);
        }
        if done(sides) {
            return true;
        }
    }
    false
}

#[test]
fn members_two_hops_apart_reach_each_other_through_a_relay_that_knows_nothing() {
    let (mut a, mut b, mut c) = (side(1), side(2), side(3));
    join(&mut a.node, &mut b.node);
    join(&mut b.node, &mut c.node);
    let invite = a.rooms.create("Far", 1, NOW).unwrap();
    let id = id_text(&invite.id);
    c.rooms.join(&invite.link(), NOW).unwrap();
    // B is no member: it only relays.
    assert!(run_fast(&mut [&mut a, &mut b, &mut c], 2500, 50, |s| {
        s[0].rooms
            .chans
            .values()
            .any(|c| c.joined.contains(&invite.id))
            && s[2]
                .rooms
                .chans
                .values()
                .any(|c| c.joined.contains(&invite.id))
    }));
    a.rooms.send(&id, "across", NOW + 200_000).unwrap();
    assert!(run_fast(&mut [&mut a, &mut b, &mut c], 400, 50, |s| texts(
        s[2], &id
    ) == [
        "across"
    ]));
    assert!(b.rooms.list(0).is_empty());
}

#[test]
fn members_not_heard_for_a_while_are_forgotten() {
    let (mut a, mut b) = (side(1), side(2));
    join(&mut a.node, &mut b.node);
    let invite = a.rooms.create("Picnic", 1, NOW).unwrap();
    b.rooms.join(&invite.link(), NOW).unwrap();
    run(&mut [&mut a, &mut b], NOW, 800, |_| false);
    assert!(!a.rooms.rooms[0].members.is_empty());
    let stop = NOW + 5 * MEMBER_TTL_MS;
    a.rooms.poll(&mut a.node, &[], stop);
    assert!(a.rooms.rooms[0].members.is_empty());
}
