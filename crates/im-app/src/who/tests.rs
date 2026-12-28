use super::*;
use crate::{
    gateway::tests::{join, key},
    names::NameClaim,
    Config,
};

fn peer(seed: u8) -> PeerId {
    key(seed).peer_id().unwrap()
}

#[test]
fn a_list_round_trips_and_every_cut_or_oversize_is_refused() {
    let people = vec![(peer(1), Some("Tom")), (peer(2), None)];
    let bytes = encode(&people);
    assert_eq!(
        decode(&bytes),
        Some(vec![(peer(1), Some("Tom".to_owned())), (peer(2), None)])
    );
    for cut in 0..bytes.len() {
        assert!(decode(&bytes[..cut]).is_none(), "cut {cut}");
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(decode(&longer).is_none());
    // Too many people, a wrong version, a nick with control characters.
    let many: Vec<(PeerId, Option<&str>)> = (0..=PER_DATAGRAM as u8)
        .map(|i| (peer(i + 1), None))
        .collect();
    assert!(decode(&encode(&many)).is_none());
    let mut wrong = bytes.clone();
    wrong[0] = 9;
    assert!(decode(&wrong).is_none());
    let bell = encode(&[(peer(1), Some("a\u{7}b"))]);
    assert_eq!(decode(&bell), Some(vec![(peer(1), None)]));
}

fn run(nodes: &mut [Node; 3], who: &mut [Who; 3], names: &Suggestions, rounds: usize) {
    for _ in 0..rounds {
        for (node, who) in nodes.iter_mut().zip(who.iter_mut()) {
            let events = node.poll(Duration::from_millis(2));
            who.poll(node, &events, names, |_| false);
        }
    }
}

#[test]
fn a_neighbour_tells_who_is_behind_it_and_nobody_passes_it_on() {
    let mut nodes = [
        Node::new(key(1), Config::default()).unwrap(),
        Node::new(key(2), Config::default()).unwrap(),
        Node::new(key(3), Config::default()).unwrap(),
    ];
    let [a, b, c] = &mut nodes;
    join(a, b);
    join(b, c);
    let ids: Vec<PeerId> = nodes.iter().map(Node::peer_id).collect();
    let mut names = Suggestions::new(8);
    assert!(names.add(&NameClaim::sign(&key(3), "Cora").unwrap()));
    for node in &mut nodes {
        node.listen(service()).unwrap();
    }
    let mut who = [Who::new(), Who::new(), Who::new()];
    run(&mut nodes, &mut who, &names, 50);
    // A hears about C from B, with the nick B knows; B hears of each from the other side.
    assert_eq!(
        who[0].behind(ids[1]),
        vec![(ids[2], Some("Cora".to_owned()))]
    );
    assert_eq!(who[2].behind(ids[1]), vec![(ids[0], None)]);
    assert_eq!(who[1].behind(ids[0]), Vec::new());
    // A neighbour is not listed behind itself, and the list names the neighbour that told it.
    assert_eq!(
        who[0].everybody(),
        vec![(ids[2], Some("Cora".to_owned()), ids[1])]
    );
}

#[test]
fn the_hidden_are_not_listed_and_a_stranger_cannot_fill_the_list() {
    let mut nodes = [
        Node::new(key(1), Config::default()).unwrap(),
        Node::new(key(2), Config::default()).unwrap(),
        Node::new(key(3), Config::default()).unwrap(),
    ];
    let [a, b, c] = &mut nodes;
    join(a, b);
    join(b, c);
    let ids: Vec<PeerId> = nodes.iter().map(Node::peer_id).collect();
    let names = Suggestions::new(8);
    for node in &mut nodes {
        node.listen(service()).unwrap();
    }
    let mut who = [Who::new(), Who::new(), Who::new()];
    let hide = ids[2];
    for _ in 0..50 {
        for (i, (node, who)) in nodes.iter_mut().zip(who.iter_mut()).enumerate() {
            let events = node.poll(Duration::from_millis(2));
            who.poll(node, &events, &names, |p| i == 1 && p == hide);
        }
    }
    assert!(who[0].behind(ids[1]).is_empty());
    assert_eq!(who[2].behind(ids[1]), vec![(ids[0], None)]);
}
