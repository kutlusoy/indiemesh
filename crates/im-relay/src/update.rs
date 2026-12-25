//! What a relay does about updates (IM-Radio: updates over the air): it hears the announcements
//! of its kind of device, asks its neighbours in turn for the signed image, checks every answer
//! (`im_update::fetch::Client`) and hands the chunks to the board's flash slot (`Sink`). With
//! auto update off it stops after the signed manifest and only reports that a newer image
//! exists; the owner decides (`approve`).

use crate::{Radio, Relay};
use im_update::announce::{topic, Announcement};
use im_update::fetch::{Client, Get, Progress, Reply};
use im_update::{Manifest, Policy};

/// The new image slot of the board.
pub trait Sink {
    /// Writes the next octets of the image at `offset`; false stops the update.
    fn write(&mut self, offset: u32, data: &[u8]) -> bool;
}

const ASK_MS: u64 = 3_000;
const RETRIES: u32 = 30;
const PAUSE_MS: u64 = 60_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    /// Nothing newer is known.
    Idle,
    /// An announcement was heard and the image is being fetched.
    Fetching,
    /// A newer signed image exists; auto update is off and nothing was downloaded.
    Available(Manifest),
    /// The whole image is in the slot and matches the signatures: mark it bootable and restart.
    Ready(Manifest),
    /// The last try failed; the relay waits a minute before it listens again.
    Failed,
}

pub struct Updater<'a, S: Sink> {
    policy: Policy<'a>,
    sink: S,
    client: Option<Client<'a>>,
    pending: Option<(Get, u64)>,
    turn: usize,
    misses: u32,
    written: u32,
    status: Status,
    pause_until: u64,
}

impl<'a, S: Sink> Updater<'a, S> {
    pub fn new<R: Radio>(relay: &mut Relay<R>, policy: Policy<'a>, sink: S) -> Self {
        relay.subscribe(&[topic(policy.target)]);
        Self {
            policy,
            sink,
            client: None,
            pending: None,
            turn: 0,
            misses: 0,
            written: 0,
            status: Status::Idle,
            pause_until: 0,
        }
    }

    pub fn status(&self) -> Status {
        self.status
    }

    pub fn sink_mut(&mut self) -> &mut S {
        &mut self.sink
    }

    pub fn into_sink(self) -> S {
        self.sink
    }

    /// The owner confirmed the image that `Status::Available` reported.
    pub fn approve(&mut self) {
        if let (Status::Available(_), Some(client)) = (self.status, self.client.as_mut()) {
            client.approve();
            self.status = Status::Fetching;
        }
    }

    /// Call it after every `Relay::poll`.
    pub fn step<R: Radio>(&mut self, relay: &mut Relay<R>, now_ms: u64) {
        self.rest(now_ms);
        while let Some(payload) = relay.take_topic() {
            let heard =
                Announcement::decode(&payload).is_some_and(|a| a.worth_asking(&self.policy));
            if heard && self.status == Status::Idle && now_ms >= self.pause_until {
                self.client = Some(Client::new(self.policy));
                self.pending = None;
                self.misses = 0;
                self.written = 0;
                self.status = Status::Fetching;
            }
        }
        while let Some((_, data)) = relay.take_update() {
            if let (Some((get, _)), Some(reply)) = (self.pending, Reply::decode(&data)) {
                self.pending = None;
                self.answer(&get, &reply, now_ms);
            }
        }
        if self.status != Status::Fetching {
            return;
        }
        if let Some((_, at)) = self.pending {
            if now_ms.saturating_sub(at) < ASK_MS {
                return;
            }
            self.pending = None;
            self.turn += 1;
            self.misses += 1;
            if self.misses > RETRIES {
                return self.fail(now_ms);
            }
        }
        let Some(get) = self.client.as_ref().and_then(Client::request) else {
            return;
        };
        let peers = relay.peers();
        if peers.is_empty() {
            return;
        }
        if relay.send_update(peers[self.turn % peers.len()], &get.encode()) {
            self.pending = Some((get, now_ms));
        }
    }

    fn answer(&mut self, get: &Get, reply: &Reply, now_ms: u64) {
        let Some(client) = self.client.as_mut() else {
            return;
        };
        match client.on_reply(get, reply) {
            Ok(progress) => {
                self.misses = 0;
                if let Some(chunk) = client.take_chunk() {
                    if !self.sink.write(self.written, &chunk) {
                        return self.fail(now_ms);
                    }
                    self.written += chunk.len() as u32;
                }
                match progress {
                    Progress::More => {}
                    Progress::Available(m) => self.status = Status::Available(m),
                    Progress::Complete(m) => self.status = Status::Ready(m),
                }
            }
            // A neighbour that answers wrongly is not asked again straight away.
            Err(_) => {
                self.turn += 1;
                self.misses += 1;
                if self.misses > RETRIES {
                    self.fail(now_ms);
                }
            }
        }
    }

    fn fail(&mut self, now_ms: u64) {
        self.client = None;
        self.pending = None;
        self.status = Status::Failed;
        self.pause_until = now_ms + PAUSE_MS;
    }

    /// After a failed try the relay listens again once the pause is over.
    fn rest(&mut self, now_ms: u64) {
        if self.status == Status::Failed && now_ms >= self.pause_until {
            self.status = Status::Idle;
        }
    }
}
