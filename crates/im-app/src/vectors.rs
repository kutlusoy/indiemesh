//! Pinned octets of the application layer formats (IM-Applications: interface, IM-Applications: gateway,
//! IM-Releases: freeze). Another implementation must produce and accept them.

use crate::{
    frame::Frame,
    gateway::{Status, Target},
    routed, Mode, Reason, ServiceId,
};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn frame(f: Frame<'_>) -> Vec<u8> {
    let mut out = [0u8; 128];
    let n = f.encode(&mut out).unwrap();
    out[..n].to_vec()
}

fn vectors() -> Vec<(&'static str, Vec<u8>)> {
    let service = ServiceId::from_name("chat/1");
    vec![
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
