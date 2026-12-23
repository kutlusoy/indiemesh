//! Ordered, reliable delivery of records over an unreliable datagram session
//! (IM-Links: reliable stream). The state machine does no I/O and reads no clock: the caller
//! passes the time in milliseconds and moves packets in and out.

use std::{
    collections::{BTreeMap, VecDeque},
    vec::Vec,
};

const DATA: u8 = 1;
const ACK: u8 = 2;
const PING: u8 = 3;
const CLOSE: u8 = 4;

/// Packet type and sequence number in front of a record.
pub const DATA_HEADER: usize = 5;
const SACK_SPAN: u32 = 256;
const SACK_LEN: usize = SACK_SPAN as usize / 8;
const ACK_LEN: usize = 1 + 4 + 2 + SACK_LEN;
const CLOSE_REPEATS: u32 = 3;
const DUPLICATE_THRESHOLD: usize = 3;

#[derive(Clone, Copy, Debug)]
pub struct Config {
    /// Largest record; a packet is `DATA_HEADER` octets longer.
    pub max_payload: usize,
    /// Records queued or in flight before `send` reports `WouldBlock`.
    pub send_queue: usize,
    /// Records the receiver accepts ahead of the next expected one, at most 256.
    pub window: usize,
    /// Delivered records the application has not yet taken.
    pub delivered_cap: usize,
    pub initial_cwnd: usize,
    pub initial_rto_ms: u64,
    pub min_rto_ms: u64,
    pub max_rto_ms: u64,
    /// Consecutive timeouts without progress before the link is dead.
    pub max_retries: u32,
    pub keepalive_ms: u64,
    /// Silence from the peer after which the link is dead.
    pub idle_ms: u64,
    /// Spread the packets of a window over the round trip time instead of
    /// sending them back to back.
    pub pacing: bool,
}

impl Config {
    pub fn new(max_payload: usize) -> Self {
        Self {
            max_payload,
            send_queue: 128,
            window: 64,
            delivered_cap: 128,
            initial_cwnd: 4,
            initial_rto_ms: 500,
            min_rto_ms: 100,
            max_rto_ms: 5_000,
            max_retries: 8,
            keepalive_ms: 5_000,
            idle_ms: 30_000,
            pacing: true,
        }
    }

    pub fn is_valid(&self) -> bool {
        self.max_payload >= 16
            && self.send_queue > 0
            && (1..=SACK_SPAN as usize).contains(&self.window)
            && self.delivered_cap > 0
            && self.initial_cwnd > 0
            && self.min_rto_ms > 0
            && self.min_rto_ms <= self.initial_rto_ms
            && self.initial_rto_ms <= self.max_rto_ms
            && self.keepalive_ms > 0
            && self.idle_ms > self.keepalive_ms
    }

    /// Size of the buffer `poll_transmit` needs.
    pub fn packet_len(&self) -> usize {
        DATA_HEADER + self.max_payload
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The send queue is full; try again after packets were acknowledged.
    WouldBlock,
    TooLarge,
    /// Closed locally or dead.
    Closed,
    Malformed,
    InvalidConfig,
    Exhausted,
}

struct Out {
    data: Vec<u8>,
    sent: u64,
    transmissions: u32,
    sacked: bool,
    lost: bool,
    fast: bool,
}

pub struct Transport {
    config: Config,
    base: u32,
    inflight: VecDeque<Out>,
    queue: VecDeque<Vec<u8>>,
    peer_window: usize,
    cwnd: usize,
    ssthresh: usize,
    acked_in_round: usize,
    srtt: Option<u64>,
    rttvar: u64,
    rto: u64,
    retries: u32,
    recover: u32,
    probe_at: u64,
    next: u32,
    ahead: BTreeMap<u32, Vec<u8>>,
    delivered: VecDeque<Vec<u8>>,
    ack_due: bool,
    ping_due: bool,
    close_queued: bool,
    close_sent: u32,
    peer_closed: bool,
    dead: bool,
    last_rx: u64,
    last_tx: u64,
    next_send: u64,
    rate_start: u64,
    rate_bytes: u64,
    rate: Option<u64>,
}

impl Transport {
    pub fn new(config: Config, now: u64) -> Result<Self, Error> {
        if !config.is_valid() {
            return Err(Error::InvalidConfig);
        }
        Ok(Self {
            config,
            base: 0,
            inflight: VecDeque::new(),
            queue: VecDeque::new(),
            peer_window: config.window,
            cwnd: config.initial_cwnd,
            ssthresh: config.window,
            acked_in_round: 0,
            srtt: None,
            rttvar: 0,
            rto: config.initial_rto_ms,
            retries: 0,
            recover: 0,
            probe_at: 0,
            next: 0,
            ahead: BTreeMap::new(),
            delivered: VecDeque::new(),
            ack_due: false,
            ping_due: false,
            close_queued: false,
            close_sent: 0,
            peer_closed: false,
            dead: false,
            last_rx: now,
            last_tx: now,
            next_send: now,
            rate_start: now,
            rate_bytes: 0,
            rate: None,
        })
    }

    /// Consecutive retransmission timeouts without progress.
    pub fn stalled(&self) -> u32 {
        self.retries
    }

    pub fn is_dead(&self) -> bool {
        self.dead
    }

    /// Smoothed rate at which the peer acknowledged our data, in octets per
    /// second, once a measurement interval has passed. It is an estimate of
    /// what the path delivers, not a reservation.
    pub fn delivery_rate(&self) -> Option<u64> {
        self.rate
    }

    /// Smoothed round trip time in milliseconds.
    pub fn rtt(&self) -> Option<u64> {
        self.srtt
    }

    /// Time between two data packets: the round trip time spread over the
    /// window, twice as fast while the window still grows.
    fn pace_interval(&self) -> u64 {
        let Some(srtt) = self.srtt.filter(|_| self.config.pacing) else {
            return 0;
        };
        let gain = if self.cwnd < self.ssthresh { 2 } else { 1 };
        srtt / (self.cwnd.max(1) as u64 * gain)
    }

    fn account(&mut self, bytes: usize, now: u64) {
        self.rate_bytes += bytes as u64;
        let elapsed = now.saturating_sub(self.rate_start);
        if elapsed >= self.srtt.unwrap_or(100).max(50) {
            let sample = self.rate_bytes * 1000 / elapsed;
            self.rate = Some(self.rate.map_or(sample, |old| (3 * old + sample) / 4));
            self.rate_start = now;
            self.rate_bytes = 0;
        }
    }

    /// The peer announced the end; records already delivered can still be taken.
    pub fn peer_closed(&self) -> bool {
        self.peer_closed
    }

    /// Records `send` accepts before it reports `WouldBlock`.
    pub fn capacity(&self) -> usize {
        self.config.send_queue
    }

    /// Records queued or in flight.
    pub fn backlog(&self) -> usize {
        self.queue.len() + self.inflight.len()
    }

    /// Queues one record for ordered delivery.
    pub fn send(&mut self, record: &[u8]) -> Result<(), Error> {
        if self.dead || self.close_queued {
            return Err(Error::Closed);
        }
        if record.len() > self.config.max_payload {
            return Err(Error::TooLarge);
        }
        if self.backlog() >= self.config.send_queue {
            return Err(Error::WouldBlock);
        }
        let last = self.base as u64 + self.backlog() as u64 + 1;
        if last >= u64::from(u32::MAX) {
            return Err(Error::Exhausted);
        }
        self.queue.push_back(record.to_vec());
        Ok(())
    }

    /// Starts an orderly end after everything queued was delivered.
    pub fn close(&mut self) {
        self.close_queued = true;
    }

    /// Takes the next record, in the order the peer sent them.
    pub fn pop(&mut self) -> Option<Vec<u8>> {
        let record = self.delivered.pop_front();
        if record.is_some() && self.delivered.len() + 1 == self.config.delivered_cap {
            // Space opened up: tell the sender.
            self.ack_due = true;
        }
        record
    }

    /// Everything queued was acknowledged and the end was announced.
    pub fn finished(&self) -> bool {
        self.close_queued && self.backlog() == 0 && self.close_sent > 0
    }

    pub fn has_delivered(&self) -> bool {
        !self.delivered.is_empty()
    }

    /// Milliseconds until `poll_transmit` has something to do on its own.
    pub fn next_timeout(&self, now: u64) -> u64 {
        let mut at = self.last_rx.saturating_add(self.config.idle_ms);
        at = at.min(self.last_tx.saturating_add(self.config.keepalive_ms));
        if let Some(out) = self.inflight.iter().find(|o| !o.sacked && !o.lost) {
            at = at.min(out.sent.saturating_add(self.rto));
        }
        let delay = self.loss_delay();
        let mut sacked_above = 0;
        for out in self.inflight.iter().rev() {
            if out.sacked {
                sacked_above += 1;
            } else if !out.lost && !out.fast && sacked_above >= DUPLICATE_THRESHOLD {
                at = at.min(out.sent.saturating_add(delay));
            }
        }
        if self.peer_window == 0 && self.inflight.is_empty() && !self.queue.is_empty() {
            at = at.min(self.probe_at);
        }
        let waiting = !self.queue.is_empty() || self.inflight.iter().any(|o| o.lost);
        if waiting && self.next_send > now && self.pipe() < self.cwnd {
            at = at.min(self.next_send);
        }
        at.saturating_sub(now)
    }

    fn pipe(&self) -> usize {
        self.inflight
            .iter()
            .filter(|o| !o.sacked && !o.lost)
            .count()
    }

    fn advertised(&self) -> usize {
        self.config.window.min(
            self.config
                .delivered_cap
                .saturating_sub(self.delivered.len()),
        )
    }

    /// Processes one packet that arrived and authenticated.
    pub fn receive(&mut self, packet: &[u8], now: u64) -> Result<(), Error> {
        if self.dead {
            return Err(Error::Closed);
        }
        match packet.first() {
            Some(&DATA) if packet.len() > DATA_HEADER => {
                let seq = u32::from_be_bytes([packet[1], packet[2], packet[3], packet[4]]);
                let payload = &packet[DATA_HEADER..];
                if payload.len() > self.config.max_payload {
                    return Err(Error::Malformed);
                }
                self.last_rx = now;
                self.on_data(seq, payload);
            }
            Some(&ACK) if packet.len() == ACK_LEN => {
                let cum = u32::from_be_bytes([packet[1], packet[2], packet[3], packet[4]]);
                let window = u16::from_be_bytes([packet[5], packet[6]]);
                let mut sack = [0; SACK_LEN];
                sack.copy_from_slice(&packet[7..]);
                if u64::from(cum) > self.base as u64 + self.inflight.len() as u64 {
                    return Err(Error::Malformed);
                }
                self.last_rx = now;
                self.on_ack(cum, usize::from(window), sack, now);
            }
            Some(&PING) if packet.len() == 1 => {
                self.last_rx = now;
                self.ack_due = true;
            }
            Some(&CLOSE) if packet.len() == 1 => {
                self.last_rx = now;
                self.peer_closed = true;
            }
            _ => return Err(Error::Malformed),
        }
        Ok(())
    }

    fn on_data(&mut self, seq: u32, payload: &[u8]) {
        self.ack_due = true;
        if seq < self.next {
            return;
        }
        let distance = (seq - self.next) as usize;
        if distance >= self.advertised() {
            return;
        }
        if seq == self.next {
            self.delivered.push_back(payload.to_vec());
            self.next += 1;
            while let Some(record) = self.ahead.remove(&self.next) {
                self.delivered.push_back(record);
                self.next += 1;
            }
        } else {
            self.ahead.entry(seq).or_insert_with(|| payload.to_vec());
        }
    }

    fn on_ack(&mut self, cum: u32, window: usize, sack: [u8; SACK_LEN], now: u64) {
        self.peer_window = window.min(self.config.window);
        let mut progress = false;
        while self.base < cum {
            let Some(out) = self.inflight.pop_front() else {
                break;
            };
            self.base += 1;
            progress = true;
            if out.transmissions == 1 && !out.sacked {
                self.sample(now.saturating_sub(out.sent));
            }
            self.account(DATA_HEADER + out.data.len(), now);
            self.grow();
        }
        for bit in 0..SACK_SPAN {
            if sack[bit as usize / 8] >> (bit % 8) & 1 == 0 {
                continue;
            }
            let Some(seq) = cum.checked_add(1 + bit) else {
                break;
            };
            let Some(index) = seq.checked_sub(self.base).map(|i| i as usize) else {
                continue;
            };
            if let Some(out) = self.inflight.get_mut(index) {
                if !out.sacked {
                    out.sacked = true;
                    out.lost = false;
                    progress = true;
                    if out.transmissions == 1 {
                        let sample = now.saturating_sub(out.sent);
                        self.sample(sample);
                    }
                }
            }
        }
        if progress {
            self.retries = 0;
        }
        self.detect_loss(now);
    }

    fn sample(&mut self, rtt: u64) {
        match self.srtt {
            None => {
                self.srtt = Some(rtt);
                self.rttvar = rtt / 2;
            }
            Some(srtt) => {
                let delta = srtt.abs_diff(rtt);
                self.rttvar = (3 * self.rttvar + delta) / 4;
                self.srtt = Some((7 * srtt + rtt) / 8);
            }
        }
        let srtt = self.srtt.unwrap_or(rtt);
        // At least a quarter of the round trip time, so that jitter of that
        // size does not fire the timer for packets that are only late.
        self.rto = (srtt + (4 * self.rttvar).max(srtt / 4).max(10))
            .clamp(self.config.min_rto_ms, self.config.max_rto_ms);
    }

    fn grow(&mut self) {
        if self.cwnd < self.ssthresh {
            self.cwnd += 1;
        } else {
            self.acked_in_round += 1;
            if self.acked_in_round >= self.cwnd {
                self.acked_in_round = 0;
                self.cwnd += 1;
            }
        }
        self.cwnd = self.cwnd.min(self.config.window);
    }

    /// How long a packet must have been out before later acknowledgements
    /// may call it lost: the round trip time plus a quarter of it, so that
    /// reordering within that spread is not taken for loss (as in RACK).
    /// Without a round trip sample the count alone decides.
    fn loss_delay(&self) -> u64 {
        self.srtt.map_or(0, |srtt| srtt + (srtt / 4).max(1))
    }

    /// Selective acknowledgements show a hole once enough later packets
    /// arrived and the packet had time to be reordered.
    fn detect_loss(&mut self, now: u64) {
        let delay = self.loss_delay();
        let mut sacked_above = 0;
        let mut found = false;
        for out in self.inflight.iter_mut().rev() {
            if out.sacked {
                sacked_above += 1;
            } else if !out.lost
                && !out.fast
                && sacked_above >= DUPLICATE_THRESHOLD
                && now.saturating_sub(out.sent) >= delay
            {
                out.lost = true;
                out.fast = true;
                found = true;
            }
        }
        let next_seq = self.base + self.inflight.len() as u32;
        if found && self.base >= self.recover {
            self.ssthresh = (self.cwnd / 2).max(2);
            self.cwnd = self.ssthresh;
            self.recover = next_seq;
        }
    }

    fn on_time(&mut self, now: u64) {
        if now.saturating_sub(self.last_rx) >= self.config.idle_ms {
            self.dead = true;
            return;
        }
        if let Some(index) = self.inflight.iter().position(|o| !o.sacked && !o.lost) {
            if now >= self.inflight[index].sent.saturating_add(self.rto) {
                self.ssthresh = (self.inflight.len() / 2).max(2);
                self.cwnd = 1;
                self.acked_in_round = 0;
                self.recover = self.base + self.inflight.len() as u32;
                for out in self.inflight.iter_mut().filter(|o| !o.sacked) {
                    out.lost = true;
                }
                self.rto = (self.rto * 2).min(self.config.max_rto_ms);
                self.retries += 1;
                if self.retries > self.config.max_retries {
                    self.dead = true;
                }
            }
        }
        if now.saturating_sub(self.last_tx) >= self.config.keepalive_ms {
            self.ping_due = true;
        }
        if self.peer_window == 0
            && self.inflight.is_empty()
            && !self.queue.is_empty()
            && now >= self.probe_at
        {
            self.ping_due = true;
            self.probe_at = now + self.rto;
        }
    }

    /// Writes the next packet to send into `out` (`Config::packet_len`
    /// octets) and returns its length.
    pub fn poll_transmit(&mut self, now: u64, out: &mut [u8]) -> Option<usize> {
        if self.dead || out.len() < self.config.packet_len() {
            return None;
        }
        self.on_time(now);
        self.detect_loss(now);
        if self.dead {
            return None;
        }
        if self.ack_due {
            self.ack_due = false;
            self.last_tx = now;
            return Some(self.write_ack(out));
        }
        let pipe = self.pipe();
        if pipe < self.cwnd && now >= self.next_send {
            if let Some(index) = self.inflight.iter().position(|o| o.lost) {
                return Some(self.write_data(index, now, out));
            }
            let limit = self.peer_window.min(self.config.window);
            if self.inflight.len() < limit {
                if let Some(data) = self.queue.pop_front() {
                    self.inflight.push_back(Out {
                        data,
                        sent: now,
                        transmissions: 0,
                        sacked: false,
                        lost: false,
                        fast: false,
                    });
                    return Some(self.write_data(self.inflight.len() - 1, now, out));
                }
            }
        }
        if self.ping_due {
            self.ping_due = false;
            self.last_tx = now;
            out[0] = PING;
            return Some(1);
        }
        if self.close_queued
            && self.queue.is_empty()
            && self.inflight.is_empty()
            && self.close_sent < CLOSE_REPEATS
        {
            self.close_sent += 1;
            self.last_tx = now;
            out[0] = CLOSE;
            return Some(1);
        }
        None
    }

    fn write_data(&mut self, index: usize, now: u64, out: &mut [u8]) -> usize {
        self.next_send = now + self.pace_interval();
        let seq = self.base + index as u32;
        let entry = &mut self.inflight[index];
        entry.sent = now;
        entry.transmissions += 1;
        entry.lost = false;
        out[0] = DATA;
        out[1..DATA_HEADER].copy_from_slice(&seq.to_be_bytes());
        out[DATA_HEADER..DATA_HEADER + entry.data.len()].copy_from_slice(&entry.data);
        self.last_tx = now;
        DATA_HEADER + entry.data.len()
    }

    fn write_ack(&self, out: &mut [u8]) -> usize {
        let mut sack = [0u8; SACK_LEN];
        for seq in self.ahead.keys() {
            let bit = seq - self.next - 1;
            if bit < SACK_SPAN {
                sack[bit as usize / 8] |= 1 << (bit % 8);
            }
        }
        out[0] = ACK;
        out[1..5].copy_from_slice(&self.next.to_be_bytes());
        out[5..7].copy_from_slice(&(self.advertised() as u16).to_be_bytes());
        out[7..ACK_LEN].copy_from_slice(&sack);
        ACK_LEN
    }
}

#[cfg(test)]
mod tests;
