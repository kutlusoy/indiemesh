use super::*;
use crate::{
    gateway::tests::{join, key},
    Config as NodeConfig,
};
use im_session::{sealed, EntropyError};

const TICK: Duration = Duration::from_millis(2);

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

fn peer(seed: u8) -> PeerId {
    key(seed).peer_id().unwrap()
}

fn small() -> Config {
    Config {
        max_total_bytes: 1_000,
        max_per_recipient: 3,
        max_per_sender: 4,
        max_message: 300,
        max_lifetime: Duration::from_secs(3600),
        max_sessions: 2,
    }
}

#[test]
fn quotas_hold_and_each_refusal_says_why() {
    let mut mailbox = MailServer::new(small());
    let (a, b) = (peer(1), peer(2));
    let (r1, r2, r3) = (
        DestId::of(&peer(5)),
        DestId::of(&peer(6)),
        DestId::of(&peer(7)),
    );
    let blob = |n: u8| vec![n; 100];
    assert_eq!(mailbox.store(a, r1, 60, &blob(1)), Status::Stored);
    // The same sealed message twice is one message.
    assert_eq!(mailbox.store(a, r1, 60, &blob(1)), Status::Stored);
    assert_eq!(mailbox.messages(), 1);
    assert_eq!(mailbox.store(a, r1, 0, &blob(2)), Status::BadLifetime);
    assert_eq!(mailbox.store(a, r1, 7200, &blob(2)), Status::BadLifetime);
    assert_eq!(mailbox.store(a, r1, 60, &[]), Status::TooLarge);
    assert_eq!(mailbox.store(a, r1, 60, &[0; 301]), Status::TooLarge);
    assert_eq!(mailbox.store(a, r1, 60, &blob(2)), Status::Stored);
    assert_eq!(mailbox.store(a, r1, 60, &blob(3)), Status::Stored);
    assert_eq!(mailbox.store(b, r1, 60, &blob(4)), Status::RecipientFull);
    assert_eq!(mailbox.store(a, r2, 60, &blob(5)), Status::Stored);
    assert_eq!(mailbox.store(a, r3, 60, &blob(6)), Status::SenderFull);
    assert_eq!(mailbox.store(b, r3, 60, &blob(6)), Status::Stored);
    assert_eq!(mailbox.store(b, r3, 60, &blob(7)), Status::Stored);
    assert_eq!(mailbox.bytes(), 600);
    assert_eq!(mailbox.store(b, r3, 60, &[9; 300]), Status::Stored);
    assert_eq!(mailbox.store(b, r2, 60, &[8; 200]), Status::Full);
    assert!(mailbox.bytes() <= small().max_total_bytes);
}

#[test]
fn messages_expire_and_free_their_space() {
    let mut mailbox = MailServer::new(small());
    let blob = vec![1; 100];
    assert_eq!(
        mailbox.store(peer(1), DestId::of(&peer(5)), 1, &blob),
        Status::Stored
    );
    assert_eq!(mailbox.bytes(), 100);
    std::thread::sleep(Duration::from_millis(1_100));
    mailbox.expire();
    assert_eq!((mailbox.messages(), mailbox.bytes()), (0, 0));
    assert_eq!(mailbox.stats().expired, 1);
}

#[test]
fn a_sealed_message_waits_for_an_offline_receiver_and_only_that_receiver_gets_it() {
    let mut sender = Node::new(key(1), NodeConfig::default()).unwrap();
    let mut box_node = Node::new(key(2), NodeConfig::default()).unwrap();
    join(&mut sender, &mut box_node);
    let mut mailbox = MailServer::new(Config::default());
    mailbox.poll(&mut box_node, &[]);

    let receiver_key = key(3);
    let receiver = receiver_key.peer_id().unwrap();
    let sealed = sealed::seal(&key(1), &receiver, b"hello from yesterday", entropy).unwrap();
    let mut put = Put::start(&mut sender, box_node.peer_id(), &receiver, 600, &sealed).unwrap();
    let mut status = None;
    for _ in 0..2_000 {
        sender.poll(TICK);
        let events = box_node.poll(TICK);
        mailbox.poll(&mut box_node, &events);
        if let Some(done) = put.poll(&mut sender).unwrap() {
            status = Some(done);
            break;
        }
    }
    assert_eq!(status, Some(Status::Stored));
    assert_eq!(mailbox.messages(), 1);

    // Somebody else asks: nothing for them, and the message stays.
    let mut other = Node::new(key(4), NodeConfig::default()).unwrap();
    join(&mut other, &mut box_node);
    let mut fetch = Fetch::start(&mut other, box_node.peer_id()).unwrap();
    let mut got = None;
    for _ in 0..2_000 {
        other.poll(TICK);
        let events = box_node.poll(TICK);
        mailbox.poll(&mut box_node, &events);
        sender.poll(TICK);
        if let Some(list) = fetch.poll(&mut other).unwrap() {
            got = Some(list);
            break;
        }
    }
    assert_eq!(got, Some(Vec::new()));
    assert_eq!(mailbox.messages(), 1);

    // The receiver comes online later and collects it.
    let mut node = Node::new(receiver_key_clone(), NodeConfig::default()).unwrap();
    join(&mut node, &mut box_node);
    let mut fetch = Fetch::start(&mut node, box_node.peer_id()).unwrap();
    let mut got = None;
    for _ in 0..2_000 {
        node.poll(TICK);
        let events = box_node.poll(TICK);
        mailbox.poll(&mut box_node, &events);
        sender.poll(TICK);
        other.poll(TICK);
        if let Some(list) = fetch.poll(&mut node).unwrap() {
            got = Some(list);
            break;
        }
    }
    let list = got.unwrap();
    assert_eq!(list.len(), 1);
    let (from, text) = sealed::open(&receiver_key, &list[0], entropy).unwrap();
    assert_eq!(from, peer(1));
    assert_eq!(text, b"hello from yesterday");
    // The acknowledgement deletes it.
    for _ in 0..500 {
        node.poll(TICK);
        let events = box_node.poll(TICK);
        mailbox.poll(&mut box_node, &events);
        if mailbox.messages() == 0 {
            break;
        }
    }
    assert_eq!(mailbox.messages(), 0);
    assert_eq!(mailbox.stats().delivered, 1);
}

fn receiver_key_clone() -> im_core::identity::IdentityKey {
    key(3)
}

#[test]
fn garbage_ends_the_session_and_stores_nothing() {
    let mut a = Node::new(key(1), NodeConfig::default()).unwrap();
    let mut b = Node::new(key(2), NodeConfig::default()).unwrap();
    join(&mut a, &mut b);
    let mut mailbox = MailServer::new(small());
    mailbox.poll(&mut b, &[]);
    let channel = a.open(b.peer_id(), service(), Mode::Stream).unwrap();
    let mut sent = false;
    for _ in 0..500 {
        a.poll(TICK);
        let events = b.poll(TICK);
        mailbox.poll(&mut b, &events);
        if !sent && a.send(channel, &[0xEE, 1, 2, 3]).is_ok() {
            sent = true;
        }
    }
    assert!(sent);
    assert_eq!(mailbox.messages(), 0);
    assert!(mailbox.sessions.is_empty());
}
