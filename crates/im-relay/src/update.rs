//! What a relay does about updates (IM-Radio: updates over the air): it hears the announcements
//! of its kind of device, asks its neighbours in turn for the signed image, checks every answer
//! (`im_update::fetch::Client`) and hands the chunks to the board's flash slot (`Sink`). With
//! auto update off it stops after the signed manifest and only reports that a newer image
//! exists; the owner decides (`approve`).

use crate::PeerId;
use crate::{Radio, Relay};
use alloc::vec::Vec;
use im_update::announce::{topic, Announcement};
use im_update::fetch::{serve_stored, Client, Get, Hello, Progress, Reply};
use im_update::{Manifest, Policy};

/// The new image slot of the board.
pub trait Sink {
    /// Writes the next octets of the image at `offset`; false stops the update.
    fn write(&mut self, offset: u32, data: &[u8]) -> bool;

    /// Keeps the signed manifest of a finished image, so that the board can serve the image on
    /// once it runs. Boards that cannot keep it do not serve.
    fn keep(&mut self, _manifest: &[u8]) {}

    /// The manifest kept by `keep`.
    fn kept(&mut self) -> Option<Vec<u8>> {
        None
    }

    /// Keeps the signed manifest of the image that is being fetched, so that a restart in the
    /// middle goes on instead of starting over. An empty slice forgets it.
    fn keep_partial(&mut self, _manifest: &[u8]) {}

    /// The manifest kept by `keep_partial`.
    fn partial(&mut self) -> Option<Vec<u8>> {
        None
    }

    /// Reads the slot that is being written (what `write` stored).
    fn read_written(&mut self, _offset: u32, _out: &mut [u8]) -> bool {
        false
    }

    /// Reads the image that runs now (the slot that was written by an earlier update).
    fn read_running(&mut self, _offset: u32, _out: &mut [u8]) -> bool {
        false
    }
}

/// Parts asked for in a row: a link with delay does not wait for every part.
const WINDOW: usize = 6;
const ASK_MS: u64 = 3_000;
const RETRIES: u32 = 30;
const PAUSE_MS: u64 = 60_000;
/// The running image is announced this often, and again soon after a new neighbour appeared.
const ANNOUNCE_MS: u64 = 300_000;
const ANNOUNCE_SOON_MS: u64 = 8_000;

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
    /// The questions that are out, with the time each was sent.
    pending: Vec<(Get, u64)>,
    /// The neighbour that is asked; it stays until it fails or says it does not hold the image.
    holder: Option<PeerId>,
    /// Neighbours that answered that they do not hold the image.
    lacking: Vec<PeerId>,
    turn: usize,
    misses: u32,
    written: u32,
    status: Status,
    pause_until: u64,
    /// The signed manifest of the running image, when it came by an update: the board serves it.
    kept: Option<Vec<u8>>,
    /// The manifest of an image that was being fetched when the board stopped.
    partial: Option<Vec<u8>>,
    /// The client was made from `partial`: when its list is in, the slot is looked at.
    resuming: bool,
    announce_at: u64,
    neighbours: usize,
    /// Neighbours that were told this board's version (`Hello`).
    greeted: Vec<PeerId>,
}

impl<'a, S: Sink> Updater<'a, S> {
    pub fn new<R: Radio>(relay: &mut Relay<R>, policy: Policy<'a>, mut sink: S) -> Self {
        relay.subscribe(&[topic(policy.target)]);
        // Only the manifest of the image that runs is of use: after a rollback an older image
        // runs and the kept manifest is of another one.
        let kept = sink.kept().filter(|bytes| {
            im_update::manifest_of(bytes)
                .is_ok_and(|m| m.version == policy.version && m.target == policy.target)
        });
        let partial = sink
            .partial()
            .filter(|bytes| im_update::manifest_of(bytes).is_ok_and(|m| m.target == policy.target));
        Self {
            kept,
            partial,
            resuming: false,
            announce_at: ANNOUNCE_SOON_MS,
            neighbours: 0,
            greeted: Vec::new(),
            policy,
            sink,
            client: None,
            pending: Vec::new(),
            holder: None,
            lacking: Vec::new(),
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
                let package = Announcement::decode(&payload).map_or([0; 32], |a| a.image);
                // An interrupted download of this very image goes on where the slot stopped.
                let resumed = Announcement::decode(&payload)
                    .zip(self.partial.as_deref())
                    .filter(|(a, bytes)| im_update::fetch::package_id(bytes) == a.image)
                    .and_then(|(_, bytes)| Client::resume_list(self.policy, bytes));
                self.resuming = resumed.is_some();
                if !self.resuming && self.partial.take().is_some() {
                    self.sink.keep_partial(&[]);
                }
                self.client = Some(resumed.unwrap_or_else(|| Client::new(self.policy, package)));
                self.pending.clear();
                self.holder = None;
                self.lacking.clear();
                self.misses = 0;
                self.written = 0;
                self.status = Status::Fetching;
            }
        }
        self.offer(relay, now_ms);
        self.greet(relay);
        while let Some((peer, data)) = relay.take_update() {
            if let Some(get) = Get::decode(&data) {
                // A neighbour that does not hold the image says so, so that it is not waited for.
                let reply = match &self.kept {
                    Some(manifest) => {
                        let sink = &mut self.sink;
                        serve_stored(manifest, &get, &mut |at, out| sink.read_running(at, out))
                    }
                    None => Reply::Missing(get),
                };
                relay.send_update(peer, &reply.encode());
            } else if let Some(reply) = Reply::decode(&data) {
                if self.holder == Some(peer) {
                    self.heard(&reply, now_ms);
                }
            }
        }
        if self.status != Status::Fetching {
            return;
        }
        let peers = relay.peers();
        self.lacking.retain(|p| peers.contains(p));
        if self
            .pending
            .first()
            .is_some_and(|(_, at)| now_ms.saturating_sub(*at) >= ASK_MS)
        {
            self.pending.clear();
            self.holder = None;
            self.turn += 1;
            self.misses += 1;
            if self.misses > RETRIES {
                return self.fail(now_ms);
            }
        }
        if self.holder.is_some_and(|h| !peers.contains(&h)) {
            self.holder = None;
            self.pending.clear();
        }
        if self.holder.is_none() {
            if peers.is_empty() {
                return;
            }
            // The next neighbour in turn that has not said it lacks the image.
            let found = (0..peers.len())
                .map(|k| peers[(self.turn + k) % peers.len()])
                .find(|p| !self.lacking.contains(p));
            match found {
                Some(peer) => self.holder = Some(peer),
                // Every neighbour lacks it: wait a minute, a later announcement starts again.
                None => return self.fail(now_ms),
            }
        }
        let (Some(holder), Some(client)) = (self.holder, self.client.as_ref()) else {
            return;
        };
        for get in client.window(WINDOW) {
            if self.pending.iter().any(|(g, _)| *g == get) {
                continue;
            }
            if !relay.send_update(holder, &get.encode()) {
                break;
            }
            self.pending.push((get, now_ms));
        }
    }

    /// An answer of the neighbour that is asked.
    fn heard(&mut self, reply: &Reply, now_ms: u64) {
        if let Reply::Missing(asked) = reply {
            // Only an answer to a question that is out counts; any other one is noise.
            if self.pending.iter().any(|(g, _)| g == asked) {
                if let Some(holder) = self.holder.take() {
                    self.lacking.push(holder);
                }
                self.pending.clear();
            }
            return;
        }
        let Reply::Data {
            kind, index, part, ..
        } = reply
        else {
            return;
        };
        let Some(at) = self
            .pending
            .iter()
            .position(|(g, _)| g.kind == *kind && g.index == *index && g.part == *part)
        else {
            return;
        };
        let (get, _) = self.pending.remove(at);
        self.answer(&get, reply, now_ms);
    }

    /// Every new neighbour is told the version and kind of this board, so that the programs and
    /// the owner near it can see who runs what.
    fn greet<R: Radio>(&mut self, relay: &mut Relay<R>) {
        let peers = relay.peers();
        self.greeted.retain(|p| peers.contains(p));
        let hello = Hello {
            version: self.policy.version,
            target: self.policy.target,
        }
        .encode();
        for peer in peers {
            if !self.greeted.contains(&peer) && relay.send_update(peer, &hello) {
                self.greeted.push(peer);
            }
        }
    }

    /// The running image is announced so that boards and programs near it hear that it exists.
    fn offer<R: Radio>(&mut self, relay: &mut Relay<R>, now_ms: u64) {
        let Some((m, package)) = self.kept.as_deref().and_then(|b| {
            Some((
                im_update::manifest_of(b).ok()?,
                im_update::fetch::package_id(b),
            ))
        }) else {
            return;
        };
        let near = relay.neighbours();
        if near > self.neighbours {
            self.announce_at = self.announce_at.min(now_ms + ANNOUNCE_SOON_MS);
        }
        self.neighbours = near;
        if now_ms >= self.announce_at {
            let a = Announcement {
                version: m.version,
                target: m.target,
                board: m.board,
                image: package,
            };
            self.announce_at = now_ms
                + if relay.publish(topic(m.target), &a.encode()) {
                    ANNOUNCE_MS
                } else {
                    ANNOUNCE_SOON_MS
                };
        }
    }

    fn answer(&mut self, get: &Get, reply: &Reply, now_ms: u64) {
        let Some(client) = self.client.as_mut() else {
            return;
        };
        match client.on_reply(get, reply) {
            Ok(progress) => {
                self.misses = 0;
                if self.resuming && client.in_chunks() {
                    self.resuming = false;
                    let sink = &mut self.sink;
                    self.written =
                        client.skip_stored(&mut |at, out| sink.read_written(at, out)) as u32;
                }
                // From here the download is wanted: a restart goes on instead of starting over.
                if matches!(progress, Progress::More)
                    && self.partial.is_none()
                    && !client.manifest_bytes().is_empty()
                {
                    self.sink.keep_partial(client.manifest_bytes());
                    self.partial = Some(client.manifest_bytes().to_vec());
                }
                if let Some(chunk) = client.take_chunk() {
                    if !self.sink.write(self.written, &chunk) {
                        return self.fail(now_ms);
                    }
                    self.written += chunk.len() as u32;
                }
                match progress {
                    Progress::More => {}
                    Progress::Available(m) => self.status = Status::Available(m),
                    Progress::Complete(m) => {
                        self.sink.keep(client.manifest_bytes());
                        self.sink.keep_partial(&[]);
                        self.partial = None;
                        self.status = Status::Ready(m);
                    }
                }
            }
            // A neighbour that answers wrongly is not asked again straight away.
            Err(_) => {
                self.pending.clear();
                self.holder = None;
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
        self.pending.clear();
        self.holder = None;
        self.lacking.clear();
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
