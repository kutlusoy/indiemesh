use super::*;

fn service() -> ServiceId {
    ServiceId::from_name("chat/1")
}

fn round(frame: Frame<'_>) {
    let mut buffer = [0; 5000];
    let n = frame.encode(&mut buffer).unwrap();
    assert_eq!(decode(&buffer[..n]), Ok(frame));
}

#[test]
fn every_frame_round_trips() {
    round(Frame::Open {
        channel: 7,
        service: service(),
        mode: Mode::Stream,
        window: 1024,
    });
    round(Frame::Accept {
        channel: 7,
        window: 9,
    });
    round(Frame::Reject {
        channel: 7,
        reason: Reason::Busy,
    });
    round(Frame::Data {
        channel: 7,
        data: b"hello",
    });
    round(Frame::Data {
        channel: 7,
        data: b"",
    });
    round(Frame::Credit {
        channel: 7,
        amount: 5,
    });
    round(Frame::Fin { channel: 7 });
    round(Frame::Reset { channel: 7 });
    round(Frame::Datagram {
        service: service(),
        data: b"ping",
    });
    round(Frame::Route { data: b"route" });
    round(Frame::Peers { data: b"peers" });
    round(Frame::Update { data: b"update" });
}

#[test]
fn malformed_frames_are_rejected() {
    assert_eq!(decode(&[]), Err(FrameError::Truncated));
    assert_eq!(decode(&[4, 0, 0, 0]), Err(FrameError::Truncated));
    assert_eq!(decode(&[99, 0, 0, 0, 1]), Err(FrameError::UnknownKind));
    // Channel zero is reserved for datagrams.
    assert_eq!(decode(&[6, 0, 0, 0, 0]), Err(FrameError::InvalidChannel));
    assert_eq!(decode(&[4, 0, 0, 0, 0, 1]), Err(FrameError::InvalidChannel));
    // Credit of zero, wrong body sizes, trailing bytes.
    assert!(decode(&[5, 0, 0, 0, 1, 0, 0, 0, 0]).is_err());
    assert!(decode(&[5, 0, 0, 0, 1, 0, 0, 1]).is_err());
    assert!(decode(&[6, 0, 0, 0, 1, 0]).is_err());
    assert!(decode(&[7, 0, 0, 0, 1, 0]).is_err());
    assert!(decode(&[2, 0, 0, 0, 1, 0, 0]).is_err());
    assert!(decode(&[3, 0, 0, 0, 1]).is_err());
    assert_eq!(decode(&[3, 0, 0, 0, 1, 0]), Err(FrameError::InvalidReason));
    // A datagram needs a service identifier and channel zero.
    assert!(decode(&[8, 0, 0, 0, 0, 1, 2]).is_err());
    assert!(decode(&[8, 0, 0, 0, 1]).is_err());
    let mut open = [0; HEADER_LEN + SERVICE_LEN + 5];
    open[0] = 1;
    open[4] = 1;
    open[HEADER_LEN + SERVICE_LEN] = 9;
    assert_eq!(decode(&open), Err(FrameError::InvalidMode));
    assert!(decode(&open[..open.len() - 1]).is_err());
}

#[test]
fn encoding_is_bounded() {
    let big = [0; MAX_BODY + 1];
    let mut buffer = [0; 5000];
    assert_eq!(
        Frame::Data {
            channel: 1,
            data: &big
        }
        .encode(&mut buffer),
        Err(FrameError::BufferTooSmall)
    );
    let exact = [0; MAX_BODY];
    assert!(Frame::Data {
        channel: 1,
        data: &exact
    }
    .encode(&mut buffer)
    .is_ok());
    assert_eq!(
        Frame::Fin { channel: 1 }.encode(&mut buffer[..HEADER_LEN - 1]),
        Err(FrameError::BufferTooSmall)
    );
}

fn xorshift(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn decoding_survives_random_and_corrupted_input() {
    let mut rng = 0x1234_5678_9ABC_DEF1u64;
    for _ in 0..20_000 {
        let len = (xorshift(&mut rng) % 80) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| xorshift(&mut rng) as u8).collect();
        let _ = decode(&bytes);
        // Valid kinds with random bodies reach the length checks.
        for kind in 0..16u8 {
            let mut framed = vec![kind, 0, 0, 0, 1];
            framed.extend_from_slice(&bytes);
            let _ = decode(&framed);
        }
    }
}
