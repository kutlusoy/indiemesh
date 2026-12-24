//! Pinned octets of the application layer formats (IM-Applications: interface, IM-Applications: gateway,
//! IM-Releases: freeze). Another implementation must produce and accept them.

use crate::{
    chat, file,
    frame::Frame,
    gateway::{Status, Target},
    routed, Mode, Reason, ServiceId,
};
use im_core::identity::PeerId;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn frame(f: Frame<'_>) -> Vec<u8> {
    let mut out = [0u8; 128];
    let n = f.encode(&mut out).unwrap();
    out[..n].to_vec()
}

fn vectors() -> Vec<(&'static str, Vec<u8>)> {
    use crate::room::{self, Invite};
    use im_core::identity::IdentityKey;
    let service = ServiceId::from_name("chat/1");
    let a = IdentityKey::from_seed(&[1; 32]).unwrap().peer_id().unwrap();
    let b = IdentityKey::from_seed(&[2; 32]).unwrap().peer_id().unwrap();
    let invite = Invite {
        id: [3; 16],
        key: [4; 32],
        end_ms: (1_767_225_600 + 60 * 60) * 1000,
        name: "Hike".into(),
    };
    let tag = |label: &[u8], first: &PeerId, second: Option<&PeerId>| {
        let mut parts: Vec<&[u8]> = vec![label, &invite.id, first.as_bytes()];
        if let Some(second) = second {
            parts.push(second.as_bytes());
        }
        room::hmac(&invite.key, &parts).to_vec()
    };
    let mut join = vec![1, 1];
    join.extend_from_slice(&invite.id);
    join.extend(tag(room::JOIN_LABEL, &a, Some(&b)));
    let mut joined = vec![1, 3];
    joined.extend_from_slice(&invite.id);
    joined.extend(tag(room::JOINED_LABEL, &a, Some(&b)));
    vec![
        ("service_id_chat", chat::service().as_bytes().to_vec()),
        ("service_id_room", room::service().as_bytes().to_vec()),
        (
            "chat_text",
            chat::encode([7; 8], 1_800_000_000_000, "hello"),
        ),
        ("chat_ack", chat::ack([7; 8])),
        ("chat_ping", chat::encode_ping([7; 8], 1_800_000_000_000)),
        ("service_id_file", file::service().as_bytes().to_vec()),
        (
            "file_offer",
            file::encode_offer(&[5; 8], 1000, &[6; 32], "a.jpg"),
        ),
        ("file_accept", file::reply(file::ACCEPT, &[5; 8], 300)),
        ("file_done", file::reply(file::DONE, &[5; 8], 0)),
        ("room_invite", invite.link().into_bytes()),
        ("room_presence_tag", tag(room::PRESENCE, &a, None)),
        ("room_join", join),
        ("room_joined", joined),
        (
            "room_message",
            room::message_record(&invite.id, [9; 8], 1_800_000_000_000, "hi"),
        ),
        ("service_id_chat_1", service.as_bytes().to_vec()),
        (
            "frame_open",
            frame(Frame::Open {
                channel: 1,
                service,
                mode: Mode::Stream,
                window: 16384,
            }),
        ),
        (
            "frame_accept",
            frame(Frame::Accept {
                channel: 1,
                window: 16384,
            }),
        ),
        (
            "frame_reject",
            frame(Frame::Reject {
                channel: 1,
                reason: Reason::Busy,
            }),
        ),
        (
            "frame_data",
            frame(Frame::Data {
                channel: 1,
                data: b"hello",
            }),
        ),
        (
            "frame_credit",
            frame(Frame::Credit {
                channel: 1,
                amount: 4096,
            }),
        ),
        ("frame_fin", frame(Frame::Fin { channel: 1 })),
        ("frame_reset", frame(Frame::Reset { channel: 1 })),
        (
            "frame_datagram",
            frame(Frame::Datagram {
                service,
                data: b"ping",
            }),
        ),
        ("frame_route", frame(Frame::Route { data: b"route" })),
        (
            "gateway_connect_v4",
            Target::Addr("93.184.216.34:443".parse().unwrap())
                .encode()
                .unwrap(),
        ),
        (
            "gateway_connect_v6",
            Target::Addr("[2001:db8::1]:80".parse().unwrap())
                .encode()
                .unwrap(),
        ),
        (
            "gateway_connect_host",
            Target::Host("example.org".into(), 443).encode().unwrap(),
        ),
        ("gateway_status_ok", vec![Status::Ok.code()]),
        ("gateway_status_denied", vec![Status::Denied.code()]),
        ("gateway_status_timeout", vec![Status::Timeout.code()]),
        ("routed_app_packet", routed::app_packet(b"datagram")),
        (
            "routed_data_packet",
            routed::packet(routed::DATA, &[0, 0, 0, 0, 0, 0, 0, 1, 0xaa, 0xbb]),
        ),
    ]
}

const PINNED: &[(&str, &str)] = &[
    ("service_id_chat", "859d5f7ffcfe87fda3c18347be18a98c"),
    ("service_id_room", "52eeebc6f1aec44efc15d795efb7e469"),
    ("chat_text", "01010707070707070707000001a3185c5000000568656c6c6f"),
    ("chat_ack", "01020707070707070707"),
    ("chat_ping", "01030707070707070707000001a3185c5000"),
    ("service_id_file", "0f1384cabaa6bedcb11db0f16e661973"),
    ("file_offer", "01010505050505050505000003e8060606060606060606060606060606060606060606060606060606060606060605612e6a7067"),
    ("file_accept", "010205050505050505050000012c"),
    ("file_done", "0104050505050505050500000000"),
    ("room_invite", "696e6469656d6573682d726f6f6d3a6165627167617964616d627167617964616d627167617964616d62716962616561716361696261656171636169626165617163616962616561716361696261656171636169626165617163616962616161616164796263696e6676776b"),
    ("room_presence_tag", "de1c2c22b297c8a3a60fec234f5343ca"),
    ("room_join", "010103030303030303030303030303030303d89e2c05a2b3a2b0dc4ca8bab3315906"),
    ("room_joined", "010303030303030303030303030303030303216bb76c8fb89266e9244d83c0922bf1"),
    ("room_message", "0102030303030303030303030303030303030909090909090909000001a3185c500000026869"),
    ("service_id_chat_1", "fbe6265ea27a7db86fd4aee381216cbc"),
    (
        "frame_open",
        "0100000001fbe6265ea27a7db86fd4aee381216cbc0200004000",
    ),
    ("frame_accept", "020000000100004000"),
    ("frame_reject", "030000000102"),
    ("frame_data", "040000000168656c6c6f"),
    ("frame_credit", "050000000100001000"),
    ("frame_fin", "0600000001"),
    ("frame_reset", "0700000001"),
    (
        "frame_datagram",
        "0800000000fbe6265ea27a7db86fd4aee381216cbc70696e67",
    ),
    ("frame_route", "0900000000726f757465"),
    ("gateway_connect_v4", "0101015db8d82201bb"),
    (
        "gateway_connect_v6",
        "01010220010db80000000000000000000000010050",
    ),
    ("gateway_connect_host", "0101030b6578616d706c652e6f726701bb"),
    ("gateway_status_ok", "00"),
    ("gateway_status_denied", "01"),
    ("gateway_status_timeout", "05"),
    ("routed_app_packet", "00646174616772616d"),
    ("routed_data_packet", "060000000000000001aabb"),
];

#[test]
#[ignore]
fn print_vectors() {
    for (name, bytes) in vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn application_vectors_are_stable() {
    let produced = vectors();
    assert_eq!(produced.len(), PINNED.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}

#[test]
fn pinned_octets_decode_to_what_they_encode() {
    let unhex = |s: &str| -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    };
    let get = |name: &str| unhex(PINNED.iter().find(|(n, _)| *n == name).unwrap().1);
    let service = ServiceId::from_name("chat/1");
    assert_eq!(
        crate::frame::decode(&get("frame_open")).unwrap(),
        Frame::Open {
            channel: 1,
            service,
            mode: Mode::Stream,
            window: 16384
        }
    );
    assert_eq!(
        crate::frame::decode(&get("frame_data")).unwrap(),
        Frame::Data {
            channel: 1,
            data: b"hello"
        }
    );
    assert_eq!(
        crate::frame::decode(&get("frame_datagram")).unwrap(),
        Frame::Datagram {
            service,
            data: b"ping"
        }
    );
    let request = get("gateway_connect_host");
    let parsed = crate::gateway::parse_request(&request).unwrap().unwrap();
    assert_eq!(parsed.0, Target::Host("example.org".into(), 443));
    assert_eq!(parsed.1, request.len());
    for (name, status) in [
        ("gateway_status_ok", Status::Ok),
        ("gateway_status_denied", Status::Denied),
        ("gateway_status_timeout", Status::Timeout),
    ] {
        assert_eq!(Status::from_code(get(name)[0]), Some(status));
    }
}
