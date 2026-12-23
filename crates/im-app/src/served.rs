//! A session that the node's UDP server keeps on a shared socket (IM-Links: reliable stream).
//! The server moves the records; this link only queues them for the node.

use im_core::identity::PeerId;
use im_link::udp::UdpError;
use std::collections::VecDeque;

/// Records received and not yet read, and bytes waiting to be sent.
const INBOX_CAP: usize = 64;
const OUTBOX_CAP: usize = 256 * 1024;

pub(crate) struct ServedLink {
    peer: PeerId,
    inbox: VecDeque<Vec<u8>>,
    outbox: VecDeque<Vec<u8>>,
    outbox_bytes: usize,
    closed: bool,
}

impl ServedLink {
    pub(crate) fn new(peer: PeerId) -> Self {
        Self {
            peer,
            inbox: VecDeque::new(),
            outbox: VecDeque::new(),
            outbox_bytes: 0,
            closed: false,
        }
    }

    pub(crate) fn peer(&self) -> PeerId {
        self.peer
    }

    /// False when the inbox is full: the server holds the record back.
    pub(crate) fn push(&mut self, record: Vec<u8>) -> bool {
        if self.inbox.len() >= INBOX_CAP {
            return false;
        }
        self.inbox.push_back(record);
        true
    }

    pub(crate) fn pending(&self) -> Option<&Vec<u8>> {
        self.outbox.front()
    }

    pub(crate) fn sent(&mut self) {
        if let Some(record) = self.outbox.pop_front() {
            self.outbox_bytes -= record.len();
        }
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed
    }

    pub(crate) fn wait_readable(&mut self) -> Result<bool, UdpError> {
        if self.inbox.is_empty() && self.closed {
            return Err(UdpError::Closed);
        }
        Ok(!self.inbox.is_empty())
    }

    pub(crate) fn receive(&mut self, out: &mut [u8]) -> Result<usize, UdpError> {
        let record = self.inbox.pop_front().ok_or(UdpError::Timeout)?;
        let target = out.get_mut(..record.len()).ok_or(UdpError::InvalidLength)?;
        target.copy_from_slice(&record);
        Ok(record.len())
    }

    /// Queues a record. Overflowing the bounded outbox ends the link, so
    /// nothing is lost silently.
    pub(crate) fn send(&mut self, record: &[u8]) -> Result<(), UdpError> {
        if self.closed {
            return Err(UdpError::Closed);
        }
        if self.outbox_bytes + record.len() > OUTBOX_CAP {
            return Err(UdpError::Closed);
        }
        self.outbox_bytes += record.len();
        self.outbox.push_back(record.to_vec());
        Ok(())
    }

    pub(crate) fn close(&mut self) {
        self.closed = true;
    }

    pub(crate) fn end(&mut self) {
        self.closed = true;
    }
}
