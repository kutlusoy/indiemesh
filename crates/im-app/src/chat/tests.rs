use super::*;
use crate::{
    gateway::tests::{join, key},
    Config,
};
use std::time::Duration;

const TICK: Duration = Duration::from_millis(2);

struct Side {
    node: Node,
    chat: Chat,
    trust: TrustStore<8>,
}

fn side(seed: u8) -> Side {
    let node = Node::new(key(seed), Config::default()).unwrap();
    let trust = TrustStore::new(node.peer_id());
    Side {
        node,
        chat: Chat::new(),
        trust,
    }
}

fn add(side: &mut Side, other: PeerId) {
    side.trust.trust_verified(other, Caps::MESSAGE).unwrap();
}

/// The service listens from the first poll on, long before a contact connects.
fn listening(a: &mut Side, b: &mut Side) {
    step(a, b, 0);
}

fn step(a: &mut Side, b: &mut Side, now: u64) {
    for s in [&mut *a, &mut *b] {
        let events = s.node.poll(TICK);
        s.chat.poll(&mut s.node, &s.trust, &events, now);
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

fn texts(chat: &Chat, peer: &PeerId) -> Vec<String> {
    chat.log(peer, 0).iter().map(|e| e.text.clone()).collect()
}

#[test]
fn a_text_reaches_a_contact_and_is_acknowledged() {
    let (mut a, mut b) = (side(1), side(2));
    let (pa, pb) = (a.node.peer_id(), b.node.peer_id());
    add(&mut a, pb);
    add(&mut b, pa);
    listening(&mut a, &mut b);
    join(&mut a.node, &mut b.node);
    a.chat.send(pb, "hello\nworld", 10).unwrap();
    assert!(run(&mut a, &mut b, 10, 200, |a, _| a.chat.waiting(&pb) == 0));
    assert_eq!(texts(&b.chat, &pa), ["hello\nworld"]);
    assert!(!b.chat.log(&pa, 0)[0].outgoing);
    assert!(a.chat.log(&pb, 0)[0].delivered);
    // And back, over the same session.
    b.chat.send(pa, "hi", 300).unwrap();
    assert!(run(&mut a, &mut b, 300, 200, |_, b| b.chat.waiting(&pa) == 0));
    assert_eq!(texts(&a.chat, &pb), ["hello\nworld", "hi"]);
}

#[test]
fn a_stranger_is_refused_and_leaves_no_trace() {
    let (mut a, mut b) = (side(1), side(2));
    let (pa, pb) = (a.node.peer_id(), b.node.peer_id());
    add(&mut a, pb);
    listening(&mut a, &mut b);
    join(&mut a.node, &mut b.node);
    a.chat.send(pb, "psst", 10).unwrap();
    run(&mut a, &mut b, 10, 100, |_, _| false);
    assert!(b.chat.log(&pa, 0).is_empty());
    assert_eq!(a.chat.waiting(&pb), 1);
    assert!(!a.chat.log(&pb, 0)[0].delivered);
    // Once added, the same text goes through after the retry wait.
    add(&mut b, pa);
    assert!(run(&mut a, &mut b, 20_000, 300, |a, _| a.chat.waiting(&pb) == 0));
    assert_eq!(texts(&b.chat, &pa), ["psst"]);
}

#[test]
fn a_text_waits_for_the_contact_and_is_never_shown_twice() {
    let (mut a, mut b) = (side(1), side(2));
    let (pa, pb) = (a.node.peer_id(), b.node.peer_id());
    add(&mut a, pb);
    add(&mut b, pa);
    a.chat.send(pb, "later", 10).unwrap();
    run(&mut a, &mut b, 10, 20, |_, _| false);
    assert_eq!(a.chat.waiting(&pb), 1);
    listening(&mut a, &mut b);
    join(&mut a.node, &mut b.node);
    assert!(run(&mut a, &mut b, 100, 200, |a, _| a.chat.waiting(&pb) == 0));
    assert_eq!(texts(&b.chat, &pa), ["later"]);
    // A resend after a lost acknowledgement carries the same id and is dropped.
    let id = a.chat.log(&pb, 0)[0].id;
    assert!(b.chat.seen.get(&pa).unwrap().contains(&id));
}

#[test]
fn texts_are_checked_and_bounded() {
    let mut chat = Chat::new();
    let p = key(2).peer_id().unwrap();
    assert_eq!(chat.send(p, "  ", 0), Err(ChatError::InvalidText));
    assert_eq!(chat.send(p, "bell\u{7}", 0), Err(ChatError::InvalidText));
    assert_eq!(
        chat.send(p, &"x".repeat(MAX_TEXT + 1), 0),
        Err(ChatError::InvalidText)
    );
    assert!(chat.send(p, &"x".repeat(MAX_TEXT), 0).is_ok());
    for _ in 1..MAX_OUTBOX {
        chat.send(p, "a", 0).unwrap();
    }
    assert_eq!(chat.send(p, "a", 0), Err(ChatError::OutboxFull));
    for _ in 0..MAX_HISTORY {
        chat.record(p, [0; 8], 0, false, "h", false);
    }
    assert_eq!(chat.log(&p, 0).len(), MAX_HISTORY);
}

#[test]
fn conversations_and_waiting_texts_survive_a_restart() {
    let mut chat = Chat::new();
    let (p, q) = (key(2).peer_id().unwrap(), key(3).peer_id().unwrap());
    chat.send(p, "one", 5).unwrap();
    chat.record(q, [4; 8], 7, false, "two", false);
    let again = Chat::restore(&chat.save()).unwrap();
    assert_eq!(texts(&again, &p), ["one"]);
    assert_eq!(texts(&again, &q), ["two"]);
    assert_eq!(again.waiting(&p), 1);
    assert_eq!(again.chats().len(), 2);
    let bytes = chat.save();
    for cut in [0, 3, 10, bytes.len() - 1] {
        assert_eq!(Chat::restore(&bytes[..cut]).err(), Some(ChatError::Damaged));
    }
    let mut more = bytes.clone();
    more.push(0);
    assert_eq!(Chat::restore(&more).err(), Some(ChatError::Damaged));
}

#[test]
fn clearing_forgets_the_conversation() {
    let mut chat = Chat::new();
    let p = key(2).peer_id().unwrap();
    chat.send(p, "x", 0).unwrap();
    chat.clear(&p);
    assert!(chat.log(&p, 0).is_empty());
    assert_eq!(chat.waiting(&p), 0);
}

#[test]
fn records_are_strict() {
    let good = encode([1; 8], 5, "hi");
    assert!(decode(&good).is_some());
    let mut long = good.clone();
    long.push(b'x');
    assert!(decode(&long).is_none());
    assert!(decode(&good[..good.len() - 1]).is_none());
    let mut other = good.clone();
    other[0] = 2;
    assert!(decode(&other).is_none());
    assert!(decode(&encode([1; 8], 5, "")).is_none());
    assert_eq!(decode_ack(&ack([3; 8])), Some([3; 8]));
    assert!(decode_ack(&[1, 2, 3]).is_none());
}

#[test]
fn incoming_texts_are_unread_until_a_client_shows_them() {
    let mut chat = Chat::new();
    let (p, q) = (key(2).peer_id().unwrap(), key(3).peer_id().unwrap());
    chat.send(p, "mine", 1).unwrap();
    chat.record(p, [1; 8], 2, false, "one", false);
    chat.record(p, [2; 8], 3, false, "two", false);
    chat.record(q, [3; 8], 4, false, "other", false);
    let count = |chat: &Chat, who: &PeerId| {
        chat.unread()
            .iter()
            .find(|(p, _)| p == who)
            .map_or(0, |(_, n)| *n)
    };
    assert_eq!((count(&chat, &p), count(&chat, &q)), (2, 1));
    let saved = Chat::restore(&chat.save()).unwrap();
    assert_eq!(count(&saved, &p), 2);
    chat.mark_read(&p);
    assert_eq!((count(&chat, &p), count(&chat, &q)), (0, 1));
    assert!(chat.take_changed());
    assert_eq!(count(&Chat::restore(&chat.save()).unwrap(), &p), 0);
}

#[test]
fn a_ping_arrives_once_in_a_while_and_survives_a_restart() {
    let (mut a, mut b) = (side(1), side(2));
    let (pa, pb) = (a.node.peer_id(), b.node.peer_id());
    add(&mut a, pb);
    add(&mut b, pa);
    listening(&mut a, &mut b);
    join(&mut a.node, &mut b.node);
    a.chat.ping(pb, 10).unwrap();
    assert_eq!(a.chat.ping(pb, 5_000), Err(ChatError::TooSoon));
    assert!(run(&mut a, &mut b, 10, 200, |a, _| a.chat.waiting(&pb) == 0));
    let log = b.chat.log(&pa, 0);
    assert_eq!(log.len(), 1);
    assert!(log[0].ping && !log[0].outgoing && log[0].text.is_empty());
    assert!(a.chat.log(&pb, 0)[0].delivered);
    assert_eq!(b.chat.unread(), vec![(pa, 1)]);
    a.chat.ping(pb, 20_000).unwrap();
    let again = Chat::restore(&b.chat.save()).unwrap();
    assert!(again.log(&pa, 0)[0].ping);
    assert_eq!(decode(&encode_ping([1; 8], 5)).map(|d| d.3), Some(true));
    assert!(decode(&encode_ping([1; 8], 5)[..17]).is_none());
}
