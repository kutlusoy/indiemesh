//! A toy chain that syncs over the mesh (applications/programs section 5 to 7): nodes in a
//! line, only neighbours linked, one node adds blocks. The others learn the
//! new tip from a signed message on a topic and fetch the missing blocks
//! from whoever announced it, over a routed session and a stream channel.
//! Nothing in this program knows the path between the nodes.
//!
//! ```text
//! cargo run -p im-app --example minichain
//! ```
//!
//! The pattern for a real program: announce a small tip on a topic, fetch
//! bulk data over a channel, validate everything you fetch.

use im_app::{
    ChannelId, Config, Error, Event, Mode, Node, RouterConfig, ServiceId, TopicId, TopicMessage,
};
use im_core::identity::{IdentityKey, PeerId};
use sha2::{Digest, Sha256};
use std::{
    net::{TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(2);
const MAX_PAYLOAD: usize = 200;
const HEADER: usize = 8 + 32;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Block {
    height: u64,
    prev: [u8; 32],
    payload: Vec<u8>,
}

impl Block {
    fn hash(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"minichain/block");
        hash.update(self.height.to_be_bytes());
        hash.update(self.prev);
        hash.update(&self.payload);
        hash.finalize().into()
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = ((HEADER + self.payload.len()) as u32)
            .to_be_bytes()
            .to_vec();
        out.extend_from_slice(&self.height.to_be_bytes());
        out.extend_from_slice(&self.prev);
        out.extend_from_slice(&self.payload);
        out
    }

    /// One block from the front of `buffer`: `Ok(None)` when it is not
    /// complete yet, an error when it can never be valid.
    fn decode(buffer: &[u8]) -> Result<Option<(Self, usize)>, ()> {
        let Some(len) = buffer.get(..4) else {
            return Ok(None);
        };
        let len = u32::from_be_bytes([len[0], len[1], len[2], len[3]]) as usize;
        if !(HEADER..=HEADER + MAX_PAYLOAD).contains(&len) {
            return Err(());
        }
        let Some(body) = buffer.get(4..4 + len) else {
            return Ok(None);
        };
        let mut prev = [0; 32];
        prev.copy_from_slice(&body[8..HEADER]);
        let block = Self {
            height: u64::from_be_bytes(body[..8].try_into().unwrap()),
            prev,
            payload: body[HEADER..].to_vec(),
        };
        Ok(Some((block, 4 + len)))
    }
}

/// The tip message: height and hash, 40 octets.
fn tip_message(block: &Block) -> Vec<u8> {
    let mut out = block.height.to_be_bytes().to_vec();
    out.extend_from_slice(&block.hash());
    out
}

struct Fetch {
    holder: PeerId,
    channel: Option<ChannelId>,
    asked: bool,
    buffer: Vec<u8>,
    started: Instant,
}

struct Serve {
    channel: ChannelId,
    request: Vec<u8>,
    out: Vec<u8>,
    ready: bool,
}

pub struct Chain {
    node: Node,
    blocks: Vec<Block>,
    topic: TopicId,
    service: ServiceId,
    want: Option<PeerId>,
    fetch: Option<Fetch>,
    serving: Vec<Serve>,
    last_dial: Option<Instant>,
}

impl Chain {
    fn new(mut node: Node) -> Self {
        let topic = TopicId::from_name("minichain/tip");
        let service = ServiceId::from_name("minichain/blocks");
        node.subscribe(&[topic]).unwrap();
        // Messages that are not a tip are dropped before anyone passes them on.
        node.set_topic_check(|m| m.payload.len() == 40).unwrap();
        node.listen(service).unwrap();
        node.accept_routed(|_| true);
        Self {
            node,
            blocks: Vec::new(),
            topic,
            service,
            want: None,
            fetch: None,
            serving: Vec::new(),
            last_dial: None,
        }
    }

    pub fn height(&self) -> u64 {
        self.blocks.len() as u64
    }

    fn tip_hash(&self) -> [u8; 32] {
        self.blocks.last().map_or([0; 32], Block::hash)
    }

    pub fn add_block(&mut self, payload: &[u8]) {
        let block = Block {
            height: self.height() + 1,
            prev: self.tip_hash(),
            payload: payload.to_vec(),
        };
        let tip = tip_message(&block);
        self.blocks.push(block);
        let _ = self.node.publish(self.topic, &tip);
    }

    fn step(&mut self) {
        let events = self.node.poll(Duration::from_millis(1));
        for event in events {
            match event {
                Event::Topic(message) => self.on_tip(&message),
                Event::Incoming {
                    channel, service, ..
                } if service == self.service && self.node.accept(channel).is_ok() => {
                    self.serving.push(Serve {
                        channel,
                        request: Vec::new(),
                        out: Vec::new(),
                        ready: false,
                    });
                }
                _ => {}
            }
        }
        self.serve();
        self.drive_fetch();
    }

    fn on_tip(&mut self, message: &TopicMessage) {
        let height = u64::from_be_bytes(message.payload[..8].try_into().unwrap());
        if height > self.height() && self.want.is_none() && self.fetch.is_none() {
            self.want = Some(message.publisher);
        }
    }

    fn serve(&mut self) {
        let mut buffer = [0u8; 64];
        let mut index = 0;
        while index < self.serving.len() {
            let serve = &mut self.serving[index];
            if !serve.ready {
                if let Ok(n) = self.node.receive(serve.channel, &mut buffer) {
                    serve.request.extend_from_slice(&buffer[..n]);
                }
                if serve.request.len() >= 8 {
                    let from = u64::from_be_bytes(serve.request[..8].try_into().unwrap());
                    for block in self.blocks.iter().skip(from as usize) {
                        serve.out.extend_from_slice(&block.encode());
                    }
                    serve.ready = true;
                }
            }
            if serve.ready && !serve.out.is_empty() {
                match self.node.send(serve.channel, &serve.out) {
                    Ok(n) => {
                        serve.out.drain(..n);
                    }
                    Err(Error::WouldBlock) => {}
                    Err(_) => serve.out.clear(),
                }
            }
            if serve.ready && serve.out.is_empty() {
                let _ = self.node.finish(serve.channel);
                self.serving.swap_remove(index);
            } else {
                index += 1;
            }
        }
    }

    fn drive_fetch(&mut self) {
        if self.fetch.is_none() {
            let Some(holder) = self.want else { return };
            if self.node.peers().any(|p| p == holder) {
                self.want = None;
                if let Ok(channel) = self.node.open(holder, self.service, Mode::Stream) {
                    self.fetch = Some(Fetch {
                        holder,
                        channel: Some(channel),
                        asked: false,
                        buffer: Vec::new(),
                        started: Instant::now(),
                    });
                }
            } else if self
                .last_dial
                .is_none_or(|at| at.elapsed() > Duration::from_secs(1))
            {
                // Not a direct neighbour: reach it over the mesh.
                self.last_dial = Some(Instant::now());
                let _ = self
                    .node
                    .connect_routed(Node::dest_of(&holder), Some(holder));
            }
            return;
        }
        let height = self.height();
        let mut done = false;
        let mut failed = false;
        if let Some(fetch) = &mut self.fetch {
            let channel = fetch.channel.unwrap();
            if !fetch.asked {
                match self.node.send(channel, &height.to_be_bytes()) {
                    Ok(_) => fetch.asked = true,
                    Err(Error::WrongState | Error::WouldBlock) => {}
                    Err(_) => failed = true,
                }
            }
            let mut chunk = [0u8; 2048];
            loop {
                match self.node.receive(channel, &mut chunk) {
                    Ok(0) => {
                        done = true;
                        break;
                    }
                    Ok(n) => fetch.buffer.extend_from_slice(&chunk[..n]),
                    Err(Error::WouldBlock | Error::WrongState) => break,
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            }
            if fetch.started.elapsed() > Duration::from_secs(20) {
                failed = true;
            }
        }
        let Some(fetch) = &mut self.fetch else { return };
        // Validate what arrived: height, link to the previous hash.
        loop {
            match Block::decode(&fetch.buffer) {
                Ok(Some((block, used))) => {
                    fetch.buffer.drain(..used);
                    if block.height == self.blocks.len() as u64 + 1
                        && block.prev == self.blocks.last().map_or([0; 32], Block::hash)
                    {
                        self.blocks.push(block);
                    } else {
                        failed = true;
                        break;
                    }
                }
                Ok(None) => break,
                Err(()) => {
                    failed = true;
                    break;
                }
            }
        }
        if done || failed {
            if let Some(channel) = fetch.channel {
                if failed {
                    let _ = self.node.reset(channel);
                }
            }
            let holder = fetch.holder;
            self.fetch = None;
            if !failed {
                // Tell the others what we have now.
                if let Some(last) = self.blocks.last() {
                    let _ = self.node.publish(self.topic, &tip_message(last));
                }
            } else {
                self.want = Some(holder);
            }
        }
    }
}

fn link(a: &mut Node, b: &mut Node) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let left = TcpStream::connect_timeout(&address, WAIT).unwrap();
    let (right, _) = listener.accept().unwrap();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_tcp(right, |_| true, WAIT));
        a.connect_tcp(left, None, WAIT).unwrap();
        accepted.join().unwrap().unwrap();
    });
}

/// `count` nodes in a line, each linked only to its neighbours.
pub fn line(count: usize) -> Vec<Chain> {
    let mut nodes: Vec<Node> = (1..=count as u8)
        .map(|seed| {
            let key = IdentityKey::from_seed(&[seed; 32]).unwrap();
            Node::new(key, Config::default()).unwrap()
        })
        .collect();
    for i in 1..count {
        let (left, right) = nodes.split_at_mut(i);
        link(&mut left[i - 1], &mut right[0]);
    }
    nodes
        .into_iter()
        .map(|mut node| {
            node.enable_routing(RouterConfig {
                announce_interval_ms: 500,
                lifetime_s: 10,
                forward_jitter_ms: 20,
                ..RouterConfig::host()
            })
            .unwrap();
            Chain::new(node)
        })
        .collect()
}

/// Runs the nodes until `done` or `rounds` ran out.
pub fn run(chains: &mut [Chain], rounds: usize, done: impl Fn(&[Chain]) -> bool) -> bool {
    for _ in 0..rounds {
        for chain in chains.iter_mut() {
            chain.step();
        }
        if done(chains) {
            return true;
        }
    }
    false
}

fn main() {
    let mut chains = line(4);
    run(&mut chains, 300, |_| false);
    for n in 1..=5u8 {
        chains[0].add_block(format!("block {n}").as_bytes());
        run(&mut chains, 100, |_| false);
    }
    let all = run(&mut chains, 3_000, |c| c.iter().all(|x| x.height() == 5));
    for (i, chain) in chains.iter().enumerate() {
        println!("node {i}: height {}", chain.height());
    }
    println!(
        "{}",
        if all {
            "all nodes agree on the chain"
        } else {
            "not synced"
        }
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_block_reaches_nodes_that_only_know_their_neighbours() {
        let mut chains = line(4);
        run(&mut chains, 300, |_| false);
        for n in 1..=3u8 {
            chains[0].add_block(&[n; 20]);
            run(&mut chains, 100, |_| false);
        }
        assert!(run(&mut chains, 3_000, |c| c
            .iter()
            .all(|x| x.height() == 3)));
        let tips: Vec<[u8; 32]> = chains.iter().map(Chain::tip_hash).collect();
        assert!(tips.iter().all(|t| *t == tips[0]));
        // A later block from the other end follows the same way.
        chains[3].add_block(b"from the far end");
        assert!(run(&mut chains, 3_000, |c| c
            .iter()
            .all(|x| x.height() == 4)));
    }

    #[test]
    fn blocks_are_validated_when_decoded() {
        let block = Block {
            height: 1,
            prev: [0; 32],
            payload: b"x".to_vec(),
        };
        let bytes = block.encode();
        assert_eq!(Block::decode(&bytes[..bytes.len() - 1]), Ok(None));
        assert_eq!(Block::decode(&bytes), Ok(Some((block, bytes.len()))));
        assert!(Block::decode(&[0, 0, 0, 1, 9]).is_err());
        assert!(Block::decode(&[0, 0, 9, 9, 9]).is_err());
    }
}
