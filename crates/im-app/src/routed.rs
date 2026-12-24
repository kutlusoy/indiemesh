//! End-to-end sessions over routed datagrams (routing step 6).
//!
//! The open handshake of IM-Links: open handshake runs between two nodes that reach each other
//! only through relays. The relays see opaque frames. Afterwards the session
//! carries the reliable transport of IM-Links: reliable stream, so channels work as on a direct
//! link. The address is checked: the identity learned in the handshake must
//! hash to the destination the initiator dialled.

use im_core::identity::{IdentityKey, PeerId};
use im_link::udp::{
    stream::{RecordStream, MIN_CONSTRAINED_MTU, MIN_MTU},
    UdpError,
};
use im_route::wire::DestId;
use im_session::{
    datagram::{Flight, Session},
    open::{
        datagram::{self as open, AwaitInitiatorProof, AwaitProof, Initiator, Responder},
        FIRST_LEN, FIRST_PSK_LEN, PROOF_RECORD_LEN, SECOND_LEN, THIRD_LEN,
    },
    EntropyError, Psk,
};
use std::{collections::VecDeque, time::Instant};

pub(crate) const APP: u8 = 0;
const FIRST: u8 = 1;
const SECOND: u8 = 2;
const THIRD: u8 = 3;
const PROOF_INITIATOR: u8 = 4;
const PROOF_RESPONDER: u8 = 5;
pub(crate) const DATA: u8 = 6;

/// Size of one sealed datagram of a routed session. The routed payload is one
/// octet longer (the kind), so a path needs `MTU + 1 + 36` octets.
pub(crate) const MTU: usize = 1200;
/// Smallest routed payload a session still runs on: a radio hop (IM-Radio: radio).
pub(crate) const PATH_NEED: usize = MIN_CONSTRAINED_MTU + 1;

/// The sealed datagram size for a path that carries `room` octets of routed
/// payload: as large as `MTU` allows, one octet less than the room (the kind).
pub(crate) fn session_mtu(room: usize) -> usize {
    MTU.min(room.saturating_sub(1))
}
/// Handshakes that may be pending at once, as initiator or responder.
/// Timeouts in a row that make a session try its next candidate path.
pub(crate) const PATH_SWITCH_STALLS: u32 = 2;
pub(crate) const MAX_HANDSHAKES: usize = 16;
/// Pending responder handshakes one neighbour may hold. The source of a
/// routed frame is not authenticated, so the link it arrived on is the only
/// thing a flooder cannot choose freely.
pub(crate) const MAX_HANDSHAKES_PER_NEIGHBOUR: usize = 4;
const HANDSHAKE_TIMEOUT_MS: u64 = 20_000;
const INITIAL_RTO_MS: u64 = 400;
const MAX_RTO_MS: u64 = 3_000;
const MAX_TRANSMISSIONS: u32 = 8;
const MAX_PROOF_REPEATS: u32 = 4;
const INBOX_CAP: usize = 256;
/// Records waiting for room in the transport.
const BACKLOG_CAP: usize = 1 << 20;

const _: () = assert!(MTU >= MIN_MTU);
const _: () = assert!(MIN_CONSTRAINED_MTU < MIN_MTU);

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

pub(crate) fn packet(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + body.len());
    out.push(kind);
    out.extend_from_slice(body);
    out
}

pub(crate) fn app_packet(payload: &[u8]) -> Vec<u8> {
    packet(APP, payload)
}

enum Stage {
    Init1 {
        state: Initiator,
        first: Vec<u8>,
    },
    Init2 {
        state: AwaitProof,
        third: [u8; THIRD_LEN],
        proof: [u8; PROOF_RECORD_LEN],
    },
    Resp1 {
        state: Responder,
        second: [u8; SECOND_LEN],
    },
    Resp2 {
        state: AwaitInitiatorProof,
    },
}

pub(crate) struct Handshake {
    /// The neighbour a responder's first message arrived from.
    pub(crate) via: Option<im_route::NeighbourId>,
    stage: Option<Stage>,
    /// The first message a responder answered, to tell a repeat from a new one.
    answered: Option<Vec<u8>>,
    /// The secret an initiator dialled under.
    psk: Option<Psk>,
    initiated: bool,
    started: u64,
    last_tx: u64,
    rto: u64,
    transmissions: u32,
}

pub(crate) enum Step {
    Pending,
    /// A session, and for a responder the proof record to repeat on request.
    Done(
        Box<Session>,
        Option<[u8; PROOF_RECORD_LEN]>,
        Option<(Psk, Psk)>,
    ),
    Failed,
}

impl Handshake {
    /// Rank of the path for the next retransmission: every second
    /// transmission moves on to the next candidate.
    pub(crate) fn path(&self) -> usize {
        (self.transmissions.saturating_sub(1) / 2) as usize
    }

    pub(crate) fn initiated(&self) -> bool {
        self.initiated
    }

    pub(crate) fn initiate(
        local: &IdentityKey,
        expected: Option<PeerId>,
        psk: Option<Psk>,
        now: u64,
    ) -> Result<(Self, Vec<Vec<u8>>), UdpError> {
        let (state, first) = match psk {
            Some(psk) => {
                let (state, first) =
                    Initiator::start_psk(local, expected, open::Mode::Datagram, psk, entropy)?;
                (state, first.to_vec())
            }
            None => {
                let (state, first) =
                    Initiator::start(local, expected, open::Mode::Datagram, entropy)?;
                (state, first.to_vec())
            }
        };
        Ok((
            Self {
                via: None,
                stage: Some(Stage::Init1 {
                    state,
                    first: first.clone(),
                }),
                answered: None,
                psk,
                initiated: true,
                started: now,
                last_tx: now,
                rto: INITIAL_RTO_MS,
                transmissions: 1,
            },
            vec![packet(FIRST, &first)],
        ))
    }

    pub(crate) fn respond(
        local: &IdentityKey,
        first: &[u8],
        secrets: &[Psk],
        now: u64,
    ) -> Option<(Self, Vec<Vec<u8>>)> {
        let (state, second) = accept_first(local, first, secrets)?;
        Some((
            Self {
                via: None,
                stage: Some(Stage::Resp1 { state, second }),
                answered: Some(first.to_vec()),
                psk: None,
                initiated: false,
                started: now,
                last_tx: now,
                rto: INITIAL_RTO_MS,
                transmissions: 1,
            },
            vec![packet(SECOND, &second)],
        ))
    }

    /// Retransmits what the initiator sent last. False once the handshake
    /// timed out or ran out of transmissions.
    pub(crate) fn tick(&mut self, now: u64, out: &mut Vec<Vec<u8>>) -> bool {
        if now.saturating_sub(self.started) >= HANDSHAKE_TIMEOUT_MS {
            return false;
        }
        if !self.initiated || now.saturating_sub(self.last_tx) < self.rto {
            return true;
        }
        if self.transmissions >= MAX_TRANSMISSIONS {
            return false;
        }
        match &self.stage {
            Some(Stage::Init1 { first, .. }) => out.push(packet(FIRST, first)),
            Some(Stage::Init2 { third, proof, .. }) => {
                out.push(packet(THIRD, third));
                out.push(packet(PROOF_INITIATOR, proof));
            }
            _ => return true,
        }
        self.transmissions += 1;
        self.last_tx = now;
        self.rto = (self.rto * 2).min(MAX_RTO_MS);
        true
    }

    /// `accept` decides on the authenticated initiator before this node signs.
    pub(crate) fn receive(
        &mut self,
        frame: (u8, &[u8]),
        who: (&IdentityKey, &DestId),
        accept: &dyn Fn(PeerId, bool) -> bool,
        secrets: &[Psk],
        now: u64,
        out: &mut Vec<Vec<u8>>,
    ) -> Step {
        let (kind, body) = frame;
        let (local, dest) = who;
        let Some(stage) = self.stage.take() else {
            return Step::Failed;
        };
        match (stage, kind) {
            (Stage::Init1 { state, first }, SECOND) if body.len() == SECOND_LEN => {
                match state.receive_flight(local, body) {
                    Flight::Accepted((waiting, third, proof)) => {
                        out.push(packet(THIRD, &third));
                        out.push(packet(PROOF_INITIATOR, &proof));
                        self.last_tx = now;
                        self.rto = INITIAL_RTO_MS;
                        self.transmissions = 1;
                        self.stage = Some(Stage::Init2 {
                            state: waiting,
                            third,
                            proof,
                        });
                        Step::Pending
                    }
                    Flight::Discard(state, _) => {
                        self.stage = Some(Stage::Init1 { state, first });
                        Step::Pending
                    }
                    Flight::Fatal(_) => Step::Failed,
                }
            }
            (
                Stage::Init2 {
                    state,
                    third,
                    proof,
                },
                PROOF_RESPONDER,
            ) if body.len() == PROOF_RECORD_LEN => {
                let renewal = self.psk.zip(state.next_psk());
                match state.finish_flight(body) {
                    Flight::Accepted(session) => {
                        if DestId::of(&session.peer()) == *dest {
                            Step::Done(Box::new(session), None, renewal)
                        } else {
                            Step::Failed
                        }
                    }
                    Flight::Discard(state, _) => {
                        self.stage = Some(Stage::Init2 {
                            state,
                            third,
                            proof,
                        });
                        Step::Pending
                    }
                    Flight::Fatal(_) => Step::Failed,
                }
            }
            (stage @ (Stage::Resp1 { .. } | Stage::Resp2 { .. }), FIRST) => {
                if self.answered.as_deref() == Some(body) {
                    // The initiator repeated its first message: the second was lost.
                    if let Stage::Resp1 { second, .. } = &stage {
                        out.push(packet(SECOND, second));
                    }
                    self.stage = Some(stage);
                } else if let Some((state, second)) = accept_first(local, body, secrets) {
                    // A different first message: the earlier one was altered on
                    // the way. Start over with this one.
                    out.push(packet(SECOND, &second));
                    self.answered = Some(body.to_vec());
                    self.stage = Some(Stage::Resp1 { state, second });
                } else {
                    self.stage = Some(stage);
                }
                Step::Pending
            }
            (Stage::Resp1 { state, second }, THIRD) if body.len() == THIRD_LEN => {
                match state.receive_flight(body) {
                    Flight::Accepted(waiting) => {
                        self.stage = Some(Stage::Resp2 { state: waiting });
                        Step::Pending
                    }
                    Flight::Discard(state, _) => {
                        self.stage = Some(Stage::Resp1 { state, second });
                        Step::Pending
                    }
                    Flight::Fatal(_) => Step::Failed,
                }
            }
            (Stage::Resp2 { state }, PROOF_INITIATOR) if body.len() == PROOF_RECORD_LEN => {
                match state.receive_flight(body) {
                    Flight::Accepted(pending) => {
                        let peer = pending.peer();
                        let used = pending.used_psk();
                        if DestId::of(&peer) != *dest || !accept(peer, used.is_some()) {
                            return Step::Failed;
                        }
                        let renewal = used.zip(pending.next_psk());
                        match pending.admit(local) {
                            Ok((session, proof)) => {
                                out.push(packet(PROOF_RESPONDER, &proof));
                                Step::Done(Box::new(session), Some(proof), renewal)
                            }
                            Err(_) => Step::Failed,
                        }
                    }
                    Flight::Discard(state, _) => {
                        self.stage = Some(Stage::Resp2 { state });
                        Step::Pending
                    }
                    Flight::Fatal(_) => Step::Failed,
                }
            }
            // Anything else is a duplicate or out of order: keep waiting.
            (stage, _) => {
                self.stage = Some(stage);
                Step::Pending
            }
        }
    }
}

/// Answers a first message of either suite; the secret suite only with a secret that it names.
fn accept_first(
    local: &IdentityKey,
    first: &[u8],
    secrets: &[Psk],
) -> Option<(Responder, [u8; SECOND_LEN])> {
    match first.len() {
        FIRST_LEN => Responder::accept(local, open::Mode::Datagram, entropy, first).ok(),
        FIRST_PSK_LEN => {
            Responder::accept_psk(local, open::Mode::Datagram, entropy, first, secrets).ok()
        }
        _ => None,
    }
}

/// An established end-to-end session to one destination. It owns no socket:
/// the node moves its datagrams through the router.
pub(crate) struct RoutedLink {
    dest: DestId,
    stream: RecordStream,
    clock: Instant,
    /// Added to the clock, so tests can move time without waiting.
    skew: u64,
    inbox: VecDeque<Vec<u8>>,
    outbox: Vec<Vec<u8>>,
    backlog: VecDeque<Vec<u8>>,
    backlog_bytes: usize,
    proof: Option<([u8; PROOF_RECORD_LEN], u32)>,
    path: usize,
    path_stall: u32,
}

impl RoutedLink {
    pub(crate) fn new(
        dest: DestId,
        session: Session,
        proof: Option<[u8; PROOF_RECORD_LEN]>,
        mtu: usize,
    ) -> Result<Self, UdpError> {
        let stream = if mtu >= MIN_MTU {
            RecordStream::new(session, mtu, 0)?
        } else {
            RecordStream::constrained(session, mtu, 0)?
        };
        Ok(Self {
            dest,
            stream,
            clock: Instant::now(),
            skew: 0,
            inbox: VecDeque::new(),
            outbox: Vec::new(),
            backlog: VecDeque::new(),
            backlog_bytes: 0,
            proof: proof.map(|proof| (proof, 0)),
            path: 0,
            path_stall: 0,
        })
    }

    pub(crate) fn dest(&self) -> DestId {
        self.dest
    }

    /// The rank of the next hop this session sends on. After
    /// `PATH_SWITCH_STALLS` consecutive timeouts without progress it moves on
    /// to the next candidate and stays there until that one stalls too.
    pub(crate) fn path(&mut self) -> usize {
        let stalled = self.stream.stalled();
        if stalled == 0 {
            self.path_stall = 0;
        } else if stalled >= self.path_stall + PATH_SWITCH_STALLS {
            self.path = self.path.wrapping_add(1);
            self.path_stall = stalled;
        }
        self.path
    }

    pub(crate) fn peer(&self) -> PeerId {
        self.stream.peer()
    }

    pub(crate) fn max_record(&self) -> usize {
        self.stream.max_record()
    }

    fn now(&self) -> u64 {
        (self.clock.elapsed().as_millis().min(u64::MAX as u128) as u64).saturating_add(self.skew)
    }

    #[cfg(test)]
    pub(crate) fn advance(&mut self, ms: u64) {
        self.skew += ms;
    }

    /// A packet from the mesh for this session.
    pub(crate) fn deliver(&mut self, kind: u8, body: &[u8]) {
        match kind {
            DATA => {
                if self.inbox.len() < INBOX_CAP {
                    self.inbox.push_back(body.to_vec());
                }
            }
            // The initiator keeps sending its flights: the proof was lost.
            THIRD | PROOF_INITIATOR | FIRST => {
                if let Some((proof, repeats)) = &mut self.proof {
                    if *repeats < MAX_PROOF_REPEATS {
                        *repeats += 1;
                        self.outbox.push(packet(PROOF_RESPONDER, proof));
                    }
                }
            }
            _ => {}
        }
    }

    /// Moves packets between the mesh and the transport.
    pub(crate) fn step(&mut self) -> Result<(), UdpError> {
        let now = self.now();
        while let Some(datagram) = self.inbox.pop_front() {
            if self.stream.receive_packet(&datagram, now) {
                self.proof = None;
            }
        }
        while let Some(record) = self.backlog.front() {
            match self.stream.queue(record) {
                Ok(()) => {
                    self.backlog_bytes -= record.len();
                    self.backlog.pop_front();
                }
                Err(UdpError::Timeout) => break,
                Err(error) => return Err(error),
            }
        }
        let outbox = &mut self.outbox;
        self.stream.transmit(now, |datagram| {
            outbox.push(packet(DATA, datagram));
            Ok(())
        })
    }

    pub(crate) fn take_outbox(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.outbox)
    }

    pub(crate) fn wait_readable(&mut self) -> Result<bool, UdpError> {
        self.step()?;
        self.stream.readable()
    }

    pub(crate) fn receive(&mut self, out: &mut [u8]) -> Result<usize, UdpError> {
        self.step()?;
        match self.stream.pop_record()? {
            Some(record) => {
                let target = out.get_mut(..record.len()).ok_or(UdpError::InvalidLength)?;
                target.copy_from_slice(&record);
                Ok(record.len())
            }
            None => Err(UdpError::Timeout),
        }
    }

    /// Queues a record. It waits in a bounded backlog when the transport is
    /// full; overflowing the backlog ends the link, so nothing is lost silently.
    pub(crate) fn send(&mut self, record: &[u8]) -> Result<(), UdpError> {
        if record.len() > self.max_record() {
            return Err(UdpError::InvalidLength);
        }
        if self.backlog_bytes + record.len() > BACKLOG_CAP {
            return Err(UdpError::Closed);
        }
        self.backlog_bytes += record.len();
        self.backlog.push_back(record.to_vec());
        self.step()
    }

    pub(crate) fn close(&mut self) {
        let _ = self.step();
        self.stream.close();
        let _ = self.step();
    }
}

#[cfg(test)]
mod tests;
