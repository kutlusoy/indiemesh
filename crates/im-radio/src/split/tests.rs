use super::*;
use crate::{
    frame::Region,
    soft::{Medium, Soft},
    Dongle, LORA,
};

const SMALL: Info = Info {
    class: LORA,
    mtu: 51,
    budget: u32::MAX,
    cost: 900,
};
const WAIT: Duration = Duration::from_millis(100);

fn pair(air: &Medium) -> (Box<dyn RadioPort + Send>, Box<dyn RadioPort + Send>) {
    let open = |air: &Medium| -> Box<dyn RadioPort + Send> {
        let mut d = Dongle::open(Soft::new(air, SMALL)).unwrap();
        d.set_region(Region::Open).unwrap();
        wrap(Box::new(d))
    };
    (open(air), open(air))
}

#[test]
fn a_small_radio_shows_a_bigger_mtu_and_messages_arrive_whole() {
    let air = Medium::default();
    let (mut a, mut b) = pair(&air);
    assert!(a.info().mtu >= 97, "room for the handshake message");
    for len in [1usize, 49, 50, 51, 96, 97, 200, usize::from(a.info().mtu)] {
        let message: Vec<u8> = (0..len).map(|i| (i * 3 + len) as u8).collect();
        a.send(&message).unwrap();
        assert_eq!(b.receive(WAIT).unwrap().unwrap().data, message, "{len}");
    }
    let too_big = vec![0u8; usize::from(a.info().mtu) + 1];
    assert_eq!(a.send(&too_big), Err(Error::TooLarge));
}

#[test]
fn a_lost_piece_loses_the_message_and_nothing_else() {
    let air = Medium::default();
    let (mut a, _) = pair(&air);
    // A receiver that hears only some of the pieces of the first message.
    let mut hear = Split::new(Box::new({
        let mut d = Dongle::open(Soft::new(&air, SMALL)).unwrap();
        d.set_region(Region::Open).unwrap();
        d
    }));
    let first = vec![1u8; 120];
    let second = vec![2u8; 120];
    a.send(&first).unwrap();
    a.send(&second).unwrap();
    let mut heard = Vec::new();
    while let Ok(Some(frame)) = hear.inner.receive(WAIT) {
        heard.push(frame);
    }
    assert_eq!(heard.len(), 2 * 3);
    // The middle piece of the first message never came.
    heard.remove(1);
    let got: Vec<Vec<u8>> = heard
        .into_iter()
        .filter_map(|f| hear.pieces.take(&f.data, f.rssi, f.snr))
        .map(|r| r.0)
        .collect();
    assert_eq!(got, vec![second]);
}

#[test]
fn damaged_pieces_are_dropped_and_a_flood_stays_bounded() {
    let air = Medium::default();
    let (mut a, _) = pair(&air);
    let mut hear = Split::new(Box::new({
        let mut d = Dongle::open(Soft::new(&air, SMALL)).unwrap();
        d.set_region(Region::Open).unwrap();
        d
    }));
    let frame = |data: Vec<u8>| data;
    for bad in [
        vec![],
        vec![1],
        vec![1, 0x00],
        vec![1, 0x31, 9],
        vec![1, 0x0F, 9],
        vec![1, 0x02],
        vec![1, 0x92, 9],
    ] {
        assert!(hear.pieces.take(&frame(bad), 0, 0).is_none());
    }
    for id in 0..50u8 {
        assert!(hear.pieces.take(&frame(vec![id, 0x03, 7]), 0, 0).is_none());
    }
    assert!(hear.pieces.open() <= crate::pieces::OPEN);
    let _ = a.send(&[1, 2, 3]);
}

#[test]
fn pieces_that_were_not_cut_by_the_layer_are_dropped_and_stale_ones_expire() {
    let mut p = crate::pieces::Pieces::new(usize::from(SMALL.mtu));
    let room = usize::from(SMALL.mtu) - crate::pieces::HEADER;
    let piece = |id: u8, index: u8, count: u8, len: usize| {
        let mut f = vec![id, (index << 4) | count];
        f.extend(vec![9u8; len]);
        f
    };
    // Longer than a frame can carry, and a first piece that does not fill its frame.
    assert!(p.take(&piece(1, 1, 2, room + 1), 0, 0).is_none());
    assert!(p.take(&piece(1, 0, 2, room - 1), 0, 0).is_none());
    assert_eq!(p.open(), 0);
    // A repeated piece changes nothing; the right pieces finish the message.
    assert!(p.take(&piece(2, 0, 2, room), 0, 0).is_none());
    assert!(p.take(&piece(2, 0, 2, room), 0, 0).is_none());
    assert_eq!(p.open(), 1);
    // Frames of other messages age it out.
    for id in 10..40u8 {
        assert!(p.take(&piece(id, 0, 2, room), 0, 0).is_none());
    }
    assert!(p.open() <= crate::pieces::OPEN);
    assert!(
        p.take(&piece(2, 1, 2, 5), 0, 0).is_none(),
        "its first piece is gone"
    );
    // A message whole in one piece still passes.
    assert_eq!(p.take(&piece(3, 0, 1, 5), 0, 0).unwrap().0.len(), 5);
}

#[test]
fn a_big_enough_radio_is_not_wrapped() {
    let air = Medium::default();
    let info = Info { mtu: 200, ..SMALL };
    let mut d = Dongle::open(Soft::new(&air, info)).unwrap();
    d.set_region(Region::Open).unwrap();
    assert_eq!(wrap(Box::new(d)).info().mtu, 200);
}
