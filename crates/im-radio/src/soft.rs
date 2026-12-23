//! A software dongle: the firmware side of the serial protocol on the host,
//! joined to others by a shared `Medium`. It is what the tests talk to and
//! what a firmware port is checked against.

use crate::{
    frame::{Message, Region},
    Info, Wire, MAX_FRAME,
};
use std::{
    collections::VecDeque,
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// The air: every frame sent by one dongle is heard by all the others.
#[derive(Clone, Default)]
pub struct Medium(Arc<Mutex<Vec<VecDeque<Vec<u8>>>>>);

impl Medium {
    fn join(&self) -> usize {
        let mut m = self.0.lock().unwrap();
        m.push(VecDeque::new());
        m.len() - 1
    }
}

pub struct Soft {
    medium: Medium,
    id: usize,
    info: Info,
    region: Option<Region>,
    spent: u32,
    inbox: Vec<u8>,
    outbox: VecDeque<u8>,
}

impl Soft {
    pub fn new(medium: &Medium, info: Info) -> Self {
        Self {
            medium: medium.clone(),
            id: medium.join(),
            info,
            region: None,
            spent: 0,
            inbox: Vec::new(),
            outbox: VecDeque::new(),
        }
    }

    fn reply(&mut self, m: Message) {
        self.outbox.extend(m.encode());
    }

    fn handle(&mut self, m: Message) {
        match m {
            Message::Ask => self.reply(Message::Info(self.info)),
            Message::SetRegion(r) => self.region = Some(r),
            Message::Send(d) => {
                if d.len() > usize::from(self.info.mtu) {
                    self.reply(Message::Refused(3));
                } else if self.region.is_none() {
                    self.reply(Message::Refused(1));
                } else if self.spent + d.len() as u32 > self.info.budget {
                    self.reply(Message::Refused(2));
                } else {
                    self.spent += d.len() as u32;
                    let mut air = self.medium.0.lock().unwrap();
                    for (i, q) in air.iter_mut().enumerate() {
                        if i != self.id {
                            q.push_back(d.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn hear(&mut self) {
        let heard: Vec<Vec<u8>> = {
            let mut air = self.medium.0.lock().unwrap();
            air[self.id].drain(..).collect()
        };
        for data in heard {
            self.reply(Message::Recv {
                rssi: -90,
                snr: 7,
                data,
            });
        }
    }
}

impl Wire for Soft {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.inbox.extend_from_slice(bytes);
        while let Some(end) = self.inbox.iter().position(|b| *b == 0) {
            let raw: Vec<u8> = self.inbox.drain(..=end).collect();
            if let Some(m) = Message::decode(&raw[..end]) {
                self.handle(m);
            }
        }
        if self.inbox.len() > 4 * MAX_FRAME {
            self.inbox.clear();
        }
        Ok(())
    }

    fn read(&mut self, buf: &mut [u8], wait: Duration) -> io::Result<usize> {
        let deadline = Instant::now() + wait;
        loop {
            self.hear();
            if !self.outbox.is_empty() {
                let n = buf.len().min(self.outbox.len());
                for slot in buf.iter_mut().take(n) {
                    *slot = self.outbox.pop_front().unwrap_or(0);
                }
                return Ok(n);
            }
            if Instant::now() >= deadline {
                return Ok(0);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
