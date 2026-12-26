//! The pieces layer in front of the radio of a relay (IM-Radio: small MTUs): a radio with frames
//! below 128 octets cannot carry the 96 octet handshake message, so every message is cut into
//! pieces and put together again (`im_radio::pieces`). The relay sees a radio with a bigger MTU. A
//! message with a lost piece is lost as a whole. Both ends of a link need it, which they have
//! when their radios have the same small MTU.

use crate::Radio;
use alloc::{collections::VecDeque, vec::Vec};
use im_radio::pieces::{needed, Pieces};

/// Messages kept for the relay between two looks; a flood pushes the oldest out.
/// Frames taken from the radio per `receive`.
const MAX_FRAMES: usize = 16;
const MAX_WHOLE: usize = 8;

pub struct Split<R: Radio> {
    radio: R,
    pieces: Pieces,
    whole: VecDeque<Vec<u8>>,
}

impl<R: Radio> Split<R> {
    /// Wraps `radio`; one with big enough frames passes everything through (`Pieces` is then not
    /// used and the MTU is the radio's own).
    pub fn new(radio: R) -> Self {
        let pieces = Pieces::new(radio.mtu());
        Self {
            radio,
            pieces,
            whole: VecDeque::new(),
        }
    }

    fn active(&self) -> bool {
        needed(self.radio.mtu())
    }
}

impl<R: Radio> Radio for Split<R> {
    fn mtu(&self) -> usize {
        if self.active() {
            self.pieces.mtu()
        } else {
            self.radio.mtu()
        }
    }

    fn cost(&self) -> u16 {
        self.radio.cost()
    }

    fn send(&mut self, frame: &[u8]) -> bool {
        if !self.active() {
            return self.radio.send(frame);
        }
        let Some(cut) = self.pieces.cut(frame) else {
            return false;
        };
        cut.iter().all(|piece| self.radio.send(piece))
    }

    fn receive(&mut self) -> Option<Vec<u8>> {
        if !self.active() {
            return self.radio.receive();
        }
        // A flood of frames costs at most this much work per call; the rest waits for the next.
        for _ in 0..MAX_FRAMES {
            let Some(frame) = self.radio.receive() else {
                break;
            };
            if let Some((data, _, _)) = self.pieces.take(&frame, 0, 0) {
                if self.whole.len() >= MAX_WHOLE {
                    self.whole.pop_front();
                }
                self.whole.push_back(data);
            }
        }
        self.whole.pop_front()
    }
}
