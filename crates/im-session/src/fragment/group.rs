//! Explicit group creation and membership confirmation on authenticated ordered paths.

use super::multipath::{GroupId, GROUP_LEN};
use crate::{EntropySource, MAX_PLAINTEXT};
use im_core::identity::PeerId;
use zeroize::Zeroize;

const MAGIC: [u8; 4] = *b"IMG1";
const SIZE: usize = 8 + 4 * GROUP_LEN;
const OFFER: u8 = 1;
const REPLY: u8 = 2;
const CONFIRM: u8 = 3;
const ACK: u8 = 4;
const CREATE: u8 = 1;
const JOIN: u8 = 2;
const ZERO: [u8; GROUP_LEN] = [0; GROUP_LEN];

/// The implementer must provide an exclusive, mutually authenticated ordered path.
/// Binding must report the actual authenticated local and remote identities.
pub trait ControlPath {
    type Error;

    fn binding(&self) -> (PeerId, PeerId);
    fn send_control(&mut self, data: &[u8]) -> Result<(), Self::Error>;
    fn receive_control(&mut self, output: &mut [u8]) -> Result<usize, Self::Error>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Group {
    binding: (PeerId, PeerId),
    outbound: GroupId,
    inbound: GroupId,
}

impl Group {
    pub fn binding(&self) -> (PeerId, PeerId) {
        self.binding
    }

    pub fn outbound(&self) -> GroupId {
        self.outbound
    }

    pub fn inbound(&self) -> GroupId {
        self.inbound
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    Path(E),
    InvalidRecord,
    Binding,
    GroupMismatch,
    Entropy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Exchange {
    mode: u8,
    initiator: [u8; GROUP_LEN],
    responder: [u8; GROUP_LEN],
    challenge: [u8; GROUP_LEN],
    response: [u8; GROUP_LEN],
}

impl Exchange {
    fn encode(self, kind: u8) -> [u8; SIZE] {
        let mut record = [0; SIZE];
        record[..4].copy_from_slice(&MAGIC);
        record[4] = kind;
        record[5] = self.mode;
        record[8..24].copy_from_slice(&self.initiator);
        record[24..40].copy_from_slice(&self.responder);
        record[40..56].copy_from_slice(&self.challenge);
        record[56..72].copy_from_slice(&self.response);
        record
    }

    fn decode<E>(record: &[u8], kind: u8, mode: u8) -> Result<Self, Error<E>> {
        if record.len() != SIZE
            || record[..4] != MAGIC
            || record[4] != kind
            || record[5] != mode
            || record[6..8] != [0, 0]
        {
            return Err(Error::InvalidRecord);
        }
        let value = Self {
            mode,
            initiator: record[8..24].try_into().unwrap(),
            responder: record[24..40].try_into().unwrap(),
            challenge: record[40..56].try_into().unwrap(),
            response: record[56..72].try_into().unwrap(),
        };
        if value.initiator == ZERO || value.challenge == ZERO {
            return Err(Error::InvalidRecord);
        }
        if kind == OFFER {
            if value.response != ZERO
                || (mode == CREATE && value.responder != ZERO)
                || (mode == JOIN && value.responder == ZERO)
            {
                return Err(Error::InvalidRecord);
            }
        } else if value.responder == ZERO || value.response == ZERO {
            return Err(Error::InvalidRecord);
        }
        if value.initiator == value.responder || value.challenge == value.response {
            return Err(Error::InvalidRecord);
        }
        Ok(value)
    }

    fn group<E>(self, binding: (PeerId, PeerId), responder: bool) -> Result<Group, Error<E>> {
        let i = GroupId::new(self.initiator).map_err(|_| Error::InvalidRecord)?;
        let r = GroupId::new(self.responder).map_err(|_| Error::InvalidRecord)?;
        let (outbound, inbound) = if responder { (r, i) } else { (i, r) };
        Ok(Group {
            binding,
            outbound,
            inbound,
        })
    }
}

fn random<E>(entropy: EntropySource) -> Result<[u8; GROUP_LEN], Error<E>> {
    GroupId::generate(entropy)
        .map(|id| *id.as_bytes())
        .map_err(|_| Error::Entropy)
}

fn send<P: ControlPath>(path: &mut P, data: Exchange, kind: u8) -> Result<(), Error<P::Error>> {
    path.send_control(&data.encode(kind)).map_err(Error::Path)
}

fn receive<P: ControlPath>(path: &mut P, kind: u8, mode: u8) -> Result<Exchange, Error<P::Error>> {
    let mut buffer = [0; MAX_PLAINTEXT];
    let result = path.receive_control(&mut buffer).map_err(Error::Path);
    let result = result.and_then(|n| {
        if n > buffer.len() {
            Err(Error::InvalidRecord)
        } else {
            Exchange::decode(&buffer[..n], kind, mode)
        }
    });
    buffer.zeroize();
    result
}

/// Both endpoints must explicitly choose creation or joining before calling.
/// Any error requires retirement of this path, not fallback to raw application data.
pub fn negotiate<P: ControlPath>(
    path: &mut P,
    responder: bool,
    existing: Option<Group>,
    entropy: EntropySource,
) -> Result<Group, Error<P::Error>> {
    let binding = path.binding();
    if binding.0 == binding.1 || existing.is_some_and(|group| group.binding != binding) {
        return Err(Error::Binding);
    }
    let mode = if existing.is_some() { JOIN } else { CREATE };
    let exchange = if responder {
        let offer = receive(path, OFFER, mode)?;
        if let Some(group) = existing {
            if offer.initiator != *group.inbound.as_bytes()
                || offer.responder != *group.outbound.as_bytes()
            {
                return Err(Error::GroupMismatch);
            }
        }
        let mut reply = offer;
        if existing.is_none() {
            reply.responder = random(entropy)?;
        }
        reply.response = random(entropy)?;
        Exchange::decode::<P::Error>(&reply.encode(REPLY), REPLY, mode)?;
        send(path, reply, REPLY)?;
        if receive(path, CONFIRM, mode)? != reply {
            return Err(Error::GroupMismatch);
        }
        send(path, reply, ACK)?;
        reply
    } else {
        let (initiator, remote) = match existing {
            Some(group) => (*group.outbound.as_bytes(), *group.inbound.as_bytes()),
            None => (random(entropy)?, ZERO),
        };
        let offer = Exchange {
            mode,
            initiator,
            responder: remote,
            challenge: random(entropy)?,
            response: ZERO,
        };
        send(path, offer, OFFER)?;
        let reply = receive(path, REPLY, mode)?;
        if reply.initiator != offer.initiator
            || reply.challenge != offer.challenge
            || (mode == JOIN && reply.responder != offer.responder)
        {
            return Err(Error::GroupMismatch);
        }
        send(path, reply, CONFIRM)?;
        if receive(path, ACK, mode)? != reply {
            return Err(Error::GroupMismatch);
        }
        reply
    };
    if path.binding() != binding {
        return Err(Error::Binding);
    }
    let group = exchange.group(binding, responder)?;
    if existing.is_some_and(|expected| group != expected) {
        return Err(Error::GroupMismatch);
    }
    Ok(group)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_record_and_transcript_roles() {
        let offer = Exchange {
            mode: CREATE,
            initiator: [1; GROUP_LEN],
            responder: ZERO,
            challenge: [2; GROUP_LEN],
            response: ZERO,
        };
        let record = offer.encode(OFFER);
        assert_eq!(Exchange::decode::<()>(&record, OFFER, CREATE), Ok(offer));
        assert_eq!(
            Exchange::decode::<()>(&record, OFFER, JOIN),
            Err(Error::InvalidRecord)
        );
        assert_eq!(
            Exchange::decode::<()>(&record, REPLY, CREATE),
            Err(Error::InvalidRecord)
        );
        let mut reply = offer;
        reply.responder = [3; GROUP_LEN];
        reply.response = [4; GROUP_LEN];
        assert_eq!(
            Exchange::decode::<()>(&reply.encode(ACK), ACK, CREATE),
            Ok(reply)
        );
        reply.response = reply.challenge;
        assert_eq!(
            Exchange::decode::<()>(&reply.encode(REPLY), REPLY, CREATE),
            Err(Error::InvalidRecord)
        );
    }

    extern crate std;
    use std::{
        sync::{
            atomic::{AtomicU64, Ordering},
            mpsc::{channel, Receiver as Rx, Sender as Tx},
        },
        thread,
        time::Duration,
        vec::Vec,
    };

    struct Duplex {
        binding: (PeerId, PeerId),
        tx: Tx<Vec<u8>>,
        rx: Rx<Vec<u8>>,
    }

    impl ControlPath for Duplex {
        type Error = ();

        fn binding(&self) -> (PeerId, PeerId) {
            self.binding
        }

        fn send_control(&mut self, data: &[u8]) -> Result<(), ()> {
            self.tx.send(data.to_vec()).map_err(|_| ())
        }

        fn receive_control(&mut self, output: &mut [u8]) -> Result<usize, ()> {
            let data = self
                .rx
                .recv_timeout(Duration::from_secs(2))
                .map_err(|_| ())?;
            output[..data.len()].copy_from_slice(&data);
            Ok(data.len())
        }
    }

    fn peer(seed: u8) -> PeerId {
        im_core::identity::IdentityKey::from_seed(&[seed; 32])
            .unwrap()
            .peer_id()
            .unwrap()
    }

    fn unique_entropy(output: &mut [u8]) -> Result<(), crate::EntropyError> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        output.fill(0xa5);
        output[..8].copy_from_slice(&NEXT.fetch_add(1, Ordering::Relaxed).to_be_bytes());
        Ok(())
    }

    fn duplex(a: PeerId, b: PeerId) -> (Duplex, Duplex) {
        let (to_b, from_a) = channel();
        let (to_a, from_b) = channel();
        (
            Duplex {
                binding: (a, b),
                tx: to_b,
                rx: from_b,
            },
            Duplex {
                binding: (b, a),
                tx: to_a,
                rx: from_a,
            },
        )
    }

    type Outcome = (Result<Group, Error<()>>, Result<Group, Error<()>>);

    fn run(
        a: PeerId,
        b: PeerId,
        initiator_group: Option<Group>,
        responder_group: Option<Group>,
    ) -> Outcome {
        let (mut left, mut right) = duplex(a, b);
        let responder =
            thread::spawn(move || negotiate(&mut right, true, responder_group, unique_entropy));
        let initiator = negotiate(&mut left, false, initiator_group, unique_entropy);
        (initiator, responder.join().unwrap())
    }

    #[test]
    fn create_then_join_yields_mirrored_groups() {
        let (a, b) = (peer(1), peer(2));
        let (initiator, responder) = run(a, b, None, None);
        let (ga, gb) = (initiator.unwrap(), responder.unwrap());
        assert_eq!(ga.outbound(), gb.inbound());
        assert_eq!(ga.inbound(), gb.outbound());
        assert_ne!(ga.outbound(), ga.inbound());
        assert_eq!(ga.binding(), (a, b));
        assert_eq!(gb.binding(), (b, a));

        let (initiator, responder) = run(a, b, Some(ga), Some(gb));
        assert_eq!(initiator, Ok(ga));
        assert_eq!(responder, Ok(gb));
    }

    #[test]
    fn join_with_a_different_group_is_rejected() {
        let (a, b) = (peer(1), peer(2));
        let (initiator, _) = run(a, b, None, None);
        let (_, other) = run(a, b, None, None);
        let (initiator, responder) = run(a, b, initiator.ok(), other.ok());
        assert!(initiator.is_err());
        assert_eq!(responder, Err(Error::GroupMismatch));
    }

    #[test]
    fn mismatched_modes_fail_on_both_sides() {
        let (a, b) = (peer(1), peer(2));
        let (_, responder) = run(a, b, None, None);
        let (initiator, responder) = run(a, b, None, responder.ok());
        assert!(initiator.is_err());
        assert_eq!(responder, Err(Error::InvalidRecord));
    }

    #[test]
    fn existing_group_must_match_the_path_binding() {
        let (a, b, c) = (peer(1), peer(2), peer(3));
        let (initiator, _) = run(a, b, None, None);
        let group = initiator.unwrap();
        let (mut left, _right) = duplex(a, c);
        assert_eq!(
            negotiate(&mut left, false, Some(group), unique_entropy),
            Err(Error::Binding)
        );
    }

    #[test]
    fn corrupted_final_confirmation_is_rejected() {
        use im_core::identity::IdentityKey;

        struct Mock {
            binding: (PeerId, PeerId),
            offer: Option<Exchange>,
            sends: usize,
        }

        impl ControlPath for Mock {
            type Error = ();

            fn binding(&self) -> (PeerId, PeerId) {
                self.binding
            }

            fn send_control(&mut self, data: &[u8]) -> Result<(), ()> {
                self.sends += 1;
                if self.sends == 1 {
                    self.offer = Some(Exchange::decode::<()>(data, OFFER, CREATE).unwrap());
                }
                Ok(())
            }

            fn receive_control(&mut self, output: &mut [u8]) -> Result<usize, ()> {
                let mut reply = self.offer.unwrap();
                reply.responder = [5; GROUP_LEN];
                reply.response = [4; GROUP_LEN];
                let kind = if self.sends == 1 {
                    REPLY
                } else {
                    reply.challenge = [6; GROUP_LEN];
                    ACK
                };
                output[..SIZE].copy_from_slice(&reply.encode(kind));
                Ok(SIZE)
            }
        }

        fn entropy(output: &mut [u8]) -> Result<(), crate::EntropyError> {
            output.fill(3);
            Ok(())
        }
        let peer = |seed| {
            IdentityKey::from_seed(&[seed; 32])
                .unwrap()
                .peer_id()
                .unwrap()
        };
        let mut path = Mock {
            binding: (peer(1), peer(2)),
            offer: None,
            sends: 0,
        };
        assert_eq!(
            negotiate(&mut path, false, None, entropy),
            Err(Error::GroupMismatch)
        );
        assert_eq!(path.sends, 2);
    }
}
