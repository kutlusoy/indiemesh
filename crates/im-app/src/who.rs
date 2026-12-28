//! Who is behind a neighbour (IM-Routing: populations). Every node tells each direct neighbour
//! which other nodes it has a direct link to, with the name they suggested, so that the people
//! behind a bridge can be offered in the Add screen and on the contact of the bridge. One hop
//! only: what a neighbour tells is never passed on. The list is a hint that proves nothing; a
//! person who was listed is a stranger until the owner adds them.

use crate::{names::Suggestions, LinkKind, Node, ServiceId, SERVICE_LEN};
use im_core::identity::{PeerId, PEER_ID_LEN};
use std::time::{Duration, Instant};

pub const SERVICE_NAME: &str = "indiemesh/who/1";
const VERSION: u8 = 1;
/// People named in one datagram.
const PER_DATAGRAM: usize = 8;
/// Datagrams to one neighbour in one round; a larger population is sent in turns.
const DATAGRAMS: usize = 4;
/// People kept for one neighbour.
pub const MAX_BEHIND: usize = 64;
/// Neighbours whose lists are kept.
const MAX_VIA: usize = 32;
const EVERY: Duration = Duration::from_secs(60);
const KEEP: Duration = Duration::from_secs(300);
const MAX_NICK: usize = 32;

pub fn service() -> ServiceId {
    ServiceId::from_name(SERVICE_NAME)
}

struct Behind {
    via: PeerId,
    at: Instant,
    people: Vec<(PeerId, Option<String>)>,
}

#[derive(Default)]
pub struct Who {
    behind: Vec<Behind>,
    last: Option<Instant>,
    turn: usize,
    /// The neighbours the last round went to: a new one is told at once.
    told: Vec<PeerId>,
}

fn encode(people: &[(PeerId, Option<&str>)]) -> Vec<u8> {
    let mut out = vec![VERSION, people.len() as u8];
    for (peer, nick) in people {
        out.extend_from_slice(peer.as_bytes());
        let nick = nick.unwrap_or("").as_bytes();
        out.push(nick.len() as u8);
        out.extend_from_slice(nick);
    }
    out
}

fn decode(bytes: &[u8]) -> Option<Vec<(PeerId, Option<String>)>> {
    let (version, count) = (*bytes.first()?, usize::from(*bytes.get(1)?));
    let mut rest = &bytes[2..];
    if version != VERSION || count > PER_DATAGRAM {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let id = rest.get(..PEER_ID_LEN)?;
        let len = usize::from(*rest.get(PEER_ID_LEN)?);
        let nick = rest.get(PEER_ID_LEN + 1..PEER_ID_LEN + 1 + len)?;
        rest = &rest[PEER_ID_LEN + 1 + len..];
        if len > MAX_NICK {
            return None;
        }
        let peer = PeerId::decode(id).ok()?;
        let nick = std::str::from_utf8(nick)
            .ok()
            .filter(|n| !n.is_empty() && !n.chars().any(char::is_control))
            .map(str::to_owned);
        out.push((peer, nick));
    }
    rest.is_empty().then_some(out)
}

impl Who {
    pub fn new() -> Self {
        Self::default()
    }

    /// Call it after every `Node::poll` with that poll's events. `hidden` tells the people who
    /// are not listed to others (the blocked).
    pub fn poll(
        &mut self,
        node: &mut Node,
        events: &[crate::Event],
        names: &Suggestions,
        hidden: impl Fn(PeerId) -> bool,
    ) {
        let _ = node.listen(service());
        let now = Instant::now();
        let direct: Vec<PeerId> = node
            .peers()
            .filter(|p| node.link_kind(*p) != Some(LinkKind::Routed))
            .collect();
        for event in events {
            let crate::Event::Datagram {
                peer,
                service: id,
                data,
            } = event
            else {
                continue;
            };
            // Only a direct neighbour tells who is behind it, and never what it was told.
            if *id != service() || !direct.contains(peer) {
                continue;
            }
            let Some(people) = decode(data) else {
                continue;
            };
            let me = node.peer_id();
            let slot = match self.behind.iter().position(|b| b.via == *peer) {
                Some(i) => i,
                None if self.behind.len() < MAX_VIA => {
                    self.behind.push(Behind {
                        via: *peer,
                        at: now,
                        people: Vec::new(),
                    });
                    self.behind.len() - 1
                }
                None => continue,
            };
            let behind = &mut self.behind[slot];
            behind.at = now;
            for (person, nick) in people {
                if person == me || person == *peer {
                    continue;
                }
                if let Some(entry) = behind.people.iter_mut().find(|(p, _)| *p == person) {
                    entry.1 = nick;
                } else if behind.people.len() < MAX_BEHIND {
                    behind.people.push((person, nick));
                }
            }
        }
        self.behind
            .retain(|b| direct.contains(&b.via) && now.duration_since(b.at) < KEEP);
        let fresh = direct.iter().any(|p| !self.told.contains(p));
        if !fresh && self.last.is_some_and(|t| now.duration_since(t) < EVERY) {
            return;
        }
        self.last = Some(now);
        self.told = direct.clone();
        self.turn = self.turn.wrapping_add(1);
        let mut known: Vec<PeerId> = direct.iter().copied().filter(|p| !hidden(*p)).collect();
        known.sort_by_key(|p| *p.as_bytes());
        for to in &direct {
            let list: Vec<(PeerId, Option<&str>)> = known
                .iter()
                .filter(|p| *p != to)
                .map(|p| (*p, names.name_of(p)))
                .collect();
            if list.is_empty() {
                continue;
            }
            let room = node
                .peers_limit(*to)
                .unwrap_or(1000)
                .saturating_sub(SERVICE_LEN);
            // A population larger than one round is sent in turns.
            let start = (self.turn * PER_DATAGRAM * DATAGRAMS) % list.len();
            for chunk in 0..DATAGRAMS {
                let at = (start + chunk * PER_DATAGRAM) % list.len();
                let mut part: Vec<(PeerId, Option<&str>)> = list
                    .iter()
                    .cycle()
                    .skip(at)
                    .take(PER_DATAGRAM.min(list.len()))
                    .map(|(p, n)| (*p, n.filter(|n| n.len() <= MAX_NICK)))
                    .collect();
                while !part.is_empty() && encode(&part).len() > room {
                    part.pop();
                }
                if part.is_empty() {
                    break;
                }
                let _ = node.send_datagram(*to, service(), &encode(&part));
                if list.len() <= PER_DATAGRAM {
                    break;
                }
            }
        }
    }

    /// The people a neighbour told about, with the nick they suggested.
    pub fn behind(&self, via: PeerId) -> Vec<(PeerId, Option<String>)> {
        self.behind
            .iter()
            .find(|b| b.via == via)
            .map(|b| b.people.clone())
            .unwrap_or_default()
    }

    /// Everybody listed by any neighbour, once, with the first neighbour that listed them.
    pub fn everybody(&self) -> Vec<(PeerId, Option<String>, PeerId)> {
        let mut out: Vec<(PeerId, Option<String>, PeerId)> = Vec::new();
        for b in &self.behind {
            for (person, nick) in &b.people {
                if !out.iter().any(|(p, ..)| p == person) {
                    out.push((*person, nick.clone(), b.via));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
