use super::*;
use getrandom::SysRng;
use openssl::{
    asn1::{Asn1Integer, Asn1Time},
    bn::BigNum,
    hash::MessageDigest,
    pkey::PKey,
    x509::{
        extension::{BasicConstraints, SubjectAlternativeName},
        X509NameBuilder, X509,
    },
};
use std::{net::TcpListener, thread};

const WAIT: Duration = Duration::from_secs(5);
const NAME: &str = "indiemesh.local";

fn certificate() -> (X509, PKey<Private>) {
    let key = PKey::generate_ed25519().unwrap();
    let mut name = X509NameBuilder::new().unwrap();
    name.append_entry_by_text("CN", NAME).unwrap();
    let name = name.build();
    let mut builder = X509::builder().unwrap();
    builder.set_version(2).unwrap();
    let serial = Asn1Integer::from_bn(&BigNum::from_u32(1).unwrap()).unwrap();
    builder.set_serial_number(&serial).unwrap();
    builder.set_subject_name(&name).unwrap();
    builder.set_issuer_name(&name).unwrap();
    builder.set_pubkey(&key).unwrap();
    builder
        .set_not_before(&Asn1Time::days_from_now(0).unwrap())
        .unwrap();
    builder
        .set_not_after(&Asn1Time::days_from_now(1).unwrap())
        .unwrap();
    builder
        .append_extension(BasicConstraints::new().critical().build().unwrap())
        .unwrap();
    let san = SubjectAlternativeName::new()
        .dns(NAME)
        .build(&builder.x509v3_context(None, None))
        .unwrap();
    builder.append_extension(san).unwrap();
    builder.sign(&key, MessageDigest::null()).unwrap();
    (builder.build(), key)
}

fn identities() -> (HybridIdentity, HybridIdentity) {
    (
        HybridIdentity::from_seeds(&[1; 32], &[2; 32]).unwrap(),
        HybridIdentity::from_seeds(&[3; 32], &[4; 32]).unwrap(),
    )
}

fn sockets() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let left = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let right = listener.accept().unwrap().0;
    (left, right)
}

fn sessions() -> (TlsSession, TlsSession) {
    let (a, b) = identities();
    let (cert, key) = certificate();
    sessions_with_pin(&a, &b, &cert, &key)
}

fn sessions_with_pin(
    a: &HybridIdentity,
    b: &HybridIdentity,
    cert: &X509Ref,
    key: &PKeyRef<Private>,
) -> (TlsSession, TlsSession) {
    let (left, right) = sockets();
    thread::scope(|scope| {
        let s = scope.spawn(|| {
            TlsSession::accept(
                &Admission::default(),
                right,
                cert,
                key,
                b,
                a.public_key().peer_id(),
                &mut SysRng,
                WAIT,
            )
            .unwrap()
        });
        let c = TlsSession::initiate(
            left,
            cert,
            NAME,
            a,
            b.public_key().peer_id(),
            &mut SysRng,
            WAIT,
        )
        .unwrap();
        (c, s.join().unwrap())
    })
}

#[test]
fn pinned_hybrid_tls_bidirectional_messages() {
    let (mut client, mut server) = sessions();
    let (a, b) = identities();
    assert_eq!(client.peer(), b.public_key().peer_id());
    assert_eq!(server.peer(), a.public_key().peer_id());
    // The configuration permits only the hybrid group; TLS 1.3 and ALPN were checked.
    let msg = [0x42; MAX_MESSAGE];
    client.send(&msg, WAIT).unwrap();
    let mut output = [0; MAX_MESSAGE];
    assert_eq!(server.receive(&mut output, WAIT), Ok(MAX_MESSAGE));
    assert_eq!(output, msg);
    server.send(b"reply", WAIT).unwrap();
    assert_eq!(client.receive(&mut output, WAIT), Ok(5));
    assert_eq!(&output[..5], b"reply");
}

#[test]
fn wrong_identity_never_returns_authenticated_session() {
    let (a, b) = identities();
    let other = HybridIdentity::from_seeds(&[5; 32], &[6; 32]).unwrap();
    let (cert, key) = certificate();
    let (left, right) = sockets();
    thread::scope(|scope| {
        let s = scope.spawn(|| {
            TlsSession::accept(
                &Admission::default(),
                right,
                &cert,
                &key,
                &b,
                a.public_key().peer_id(),
                &mut SysRng,
                WAIT,
            )
        });
        let client = TlsSession::initiate(
            left,
            &cert,
            NAME,
            &a,
            other.public_key().peer_id(),
            &mut SysRng,
            WAIT,
        );
        assert!(client.is_err());
        assert!(s.join().unwrap().is_err());
    });
}

#[test]
fn incorrect_certificate_pin_and_hostname_fail() {
    let (a, b) = identities();
    let (cert, key) = certificate();
    let (wrong_cert, _) = certificate();
    for (pin, name) in [(&wrong_cert, NAME), (&cert, "other.local")] {
        let (left, right) = sockets();
        thread::scope(|scope| {
            let s = scope.spawn(|| {
                TlsSession::accept(
                    &Admission::default(),
                    right,
                    &cert,
                    &key,
                    &b,
                    a.public_key().peer_id(),
                    &mut SysRng,
                    WAIT,
                )
            });
            assert!(TlsSession::initiate(
                left,
                pin,
                name,
                &a,
                b.public_key().peer_id(),
                &mut SysRng,
                WAIT
            )
            .is_err());
            assert!(s.join().unwrap().is_err());
        });
    }
}

#[test]
fn classical_only_peer_cannot_negotiate_session() {
    let (a, b) = identities();
    let (cert, key) = certificate();
    let (left, right) = sockets();
    thread::scope(|scope| {
        let s = scope.spawn(|| {
            TlsSession::accept(
                &Admission::default(),
                right,
                &cert,
                &key,
                &b,
                a.public_key().peer_id(),
                &mut SysRng,
                WAIT,
            )
        });
        let mut ctx = context(false).unwrap();
        ctx.set_groups_list("X25519").unwrap();
        ctx.cert_store_mut().add_cert(cert.clone()).unwrap();
        let ssl = Ssl::new(&ctx.build()).unwrap();
        assert!(ssl
            .connect(DeadlineStream::new(left, WAIT).unwrap())
            .is_err());
        assert!(s.join().unwrap().is_err());
    });
}

#[test]
fn receive_timeout_closes_session() {
    let (mut client, _server) = sessions();
    let mut out = [0xff; 64];
    assert_eq!(
        client.receive(&mut out, Duration::from_millis(50)),
        Err(Error::Timeout)
    );
    assert_eq!(out, [0; 64]);
    assert!(!client.is_open());
    out.fill(0xff);
    assert_eq!(client.receive(&mut out, WAIT), Err(Error::Closed));
    assert_eq!(out, [0; 64]);
    assert_eq!(client.send(b"late", WAIT), Err(Error::Closed));
}

#[test]
fn invalid_local_length_and_peer_frame_bound() {
    let (mut client, mut server) = sessions();
    assert_eq!(client.send(b"", WAIT), Err(Error::InvalidLength));
    assert!(client.is_open());
    client.send(b"long", WAIT).unwrap();
    let mut output = [0xff; 2];
    assert_eq!(server.receive(&mut output, WAIT), Err(Error::InvalidLength));
    assert_eq!(output, [0; 2]);
    assert!(!server.is_open());
}

fn raw_client(socket: TcpStream, cert: &X509Ref) -> Stream {
    let mut ctx = context(false).unwrap();
    ctx.cert_store_mut().add_cert(cert.to_owned()).unwrap();
    let mut ssl = Ssl::new(&ctx.build()).unwrap();
    ssl.set_hostname(NAME).unwrap();
    ssl.param_mut().set_host(NAME).unwrap();
    ssl.connect(DeadlineStream::new(socket, WAIT).unwrap())
        .map_err(|_| Error::Tls)
        .unwrap()
}

#[test]
fn a_proof_from_one_tls_connection_cannot_authenticate_another() {
    let (a, b) = identities();
    let ap = a.public_key().peer_id();
    let bp = b.public_key().peer_id();
    let (cert, key) = certificate();
    let (left, right) = sockets();
    let previous = thread::scope(|scope| {
        let s = scope.spawn(|| {
            TlsSession::accept(
                &Admission::default(),
                right,
                &cert,
                &key,
                &b,
                ap,
                &mut SysRng,
                WAIT,
            )
            .unwrap()
        });
        let mut stream = raw_client(left, &cert);
        let hash = binding(&stream, ap, bp).unwrap();
        let initiator = ProofContext::new(Role::Initiator, ap, bp, hash).unwrap();
        let responder = ProofContext::new(Role::Responder, ap, bp, hash).unwrap();
        let sig = a.sign(&initiator, &mut SysRng).unwrap();
        stream.write_all(a.public_key().as_bytes()).unwrap();
        stream.write_all(&sig).unwrap();
        read_proof(&mut stream, &responder).unwrap();
        stream.write_all(CONFIRM_I).unwrap();
        expect(&mut stream, CONFIRM_R).unwrap();
        drop(s.join().unwrap());
        sig
    });
    let (left, right) = sockets();
    thread::scope(|scope| {
        let s = scope.spawn(|| {
            TlsSession::accept(
                &Admission::default(),
                right,
                &cert,
                &key,
                &b,
                ap,
                &mut SysRng,
                WAIT,
            )
        });
        let mut stream = raw_client(left, &cert);
        stream.write_all(a.public_key().as_bytes()).unwrap();
        stream.write_all(&previous).unwrap();
        assert!(matches!(s.join().unwrap(), Err(Error::Authentication)));
    });
}

fn forward(left: TcpStream, right: TcpStream) {
    use std::net::Shutdown;
    let mut left_read = left.try_clone().unwrap();
    let mut right_read = right.try_clone().unwrap();
    let mut left_write = left;
    let mut right_write = right;
    left_read.set_read_timeout(Some(WAIT)).unwrap();
    right_read.set_read_timeout(Some(WAIT)).unwrap();
    left_write.set_write_timeout(Some(WAIT)).unwrap();
    right_write.set_write_timeout(Some(WAIT)).unwrap();
    thread::scope(|scope| {
        let outbound = scope.spawn(|| {
            io::copy(&mut left_read, &mut right_write).unwrap();
            right_write.shutdown(Shutdown::Write).unwrap();
        });
        io::copy(&mut right_read, &mut left_write).unwrap();
        left_write.shutdown(Shutdown::Write).unwrap();
        outbound.join().unwrap();
    });
}

#[test]
fn encrypted_messages_cross_two_transparent_relays() {
    let (a, b) = identities();
    let (cert, key) = certificate();
    let (client, relay_one_in) = sockets();
    let (relay_one_out, relay_two_in) = sockets();
    let (relay_two_out, server) = sockets();
    thread::scope(|scope| {
        let first = scope.spawn(|| forward(relay_one_in, relay_one_out));
        let second = scope.spawn(|| forward(relay_two_in, relay_two_out));
        let responder = scope.spawn(|| {
            let mut session = TlsSession::accept(
                &Admission::default(),
                server,
                &cert,
                &key,
                &b,
                a.public_key().peer_id(),
                &mut SysRng,
                WAIT,
            )
            .unwrap();
            let mut message = [0; 32];
            assert_eq!(session.receive(&mut message, WAIT), Ok(5));
            assert_eq!(&message[..5], b"hello");
            session.send(b"reply", WAIT).unwrap();
        });
        let mut session = TlsSession::initiate(
            client,
            &cert,
            NAME,
            &a,
            b.public_key().peer_id(),
            &mut SysRng,
            WAIT,
        )
        .unwrap();
        session.send(b"hello", WAIT).unwrap();
        let mut message = [0; 32];
        assert_eq!(session.receive(&mut message, WAIT), Ok(5));
        assert_eq!(&message[..5], b"reply");
        drop(session);
        responder.join().unwrap();
        first.join().unwrap();
        second.join().unwrap();
    });
}

#[test]
fn shared_admission_rejects_tls_before_handshake() {
    let (a, b) = identities();
    let (cert, key) = certificate();
    let admission = Admission::new(im_link::admission::Config {
        concurrent: 1,
        ..im_link::admission::Config::default()
    })
    .unwrap();
    let (_left, right) = sockets();
    let _permit = admission
        .acquire(right.peer_addr().unwrap().ip(), WAIT)
        .unwrap();
    assert!(matches!(
        TlsSession::accept(
            &admission,
            right,
            &cert,
            &key,
            &b,
            a.public_key().peer_id(),
            &mut SysRng,
            WAIT
        ),
        Err(Error::Admission(AdmissionError::Concurrent))
    ));
}

#[cfg(feature = "conservative")]
fn conservative_id(offset: u8) -> crate::conservative::ConservativeIdentity {
    crate::conservative::ConservativeIdentity::from_seeds(&core::array::from_fn(|i| {
        offset.wrapping_add(i as u8)
    }))
    .unwrap()
}

#[cfg(feature = "conservative")]
#[test]
fn conservative_tls_mutual_authentication() {
    let a = conservative_id(1);
    let b = conservative_id(2);
    let (cert, key) = certificate();
    let (left, right) = sockets();
    let timeout = Duration::from_secs(120);
    let admission = Admission::new(im_link::admission::Config {
        max_handshake: timeout,
        ..im_link::admission::Config::default()
    })
    .unwrap();
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            ConservativeTlsSession::accept_conservative(
                &admission,
                right,
                &cert,
                &key,
                &b,
                a.public_key().peer_id(),
                &mut SysRng,
                timeout,
            )
            .unwrap()
        });
        let mut client = ConservativeTlsSession::initiate_conservative(
            left,
            &cert,
            NAME,
            &a,
            b.public_key().peer_id(),
            &mut SysRng,
            timeout,
        )
        .unwrap();
        let mut server = server.join().unwrap();
        assert_eq!(client.peer(), b.public_key().peer_id());
        assert_eq!(server.peer(), a.public_key().peer_id());
        client.send(b"hello", WAIT).unwrap();
        let mut out = [0; 32];
        assert_eq!(server.receive(&mut out, WAIT), Ok(5));
        assert_eq!(&out[..5], b"hello");
        server.send(b"reply", WAIT).unwrap();
        assert_eq!(client.receive(&mut out, WAIT), Ok(5));
        assert_eq!(&out[..5], b"reply");
    });
}

#[cfg(feature = "conservative")]
#[test]
fn conservative_tls_rejects_corrupt_slh_and_replayed_proofs() {
    let a = conservative_id(1);
    let b = conservative_id(2);
    let ap = a.public_key().peer_id();
    let bp = b.public_key().peer_id();
    let (cert, key) = certificate();
    let timeout = Duration::from_secs(120);
    let admission = Admission::new(im_link::admission::Config {
        max_handshake: timeout,
        ..im_link::admission::Config::default()
    })
    .unwrap();
    let (left, right) = sockets();
    let previous = thread::scope(|scope| {
        let server = scope.spawn(|| {
            ConservativeTlsSession::accept_conservative(
                &admission,
                right,
                &cert,
                &key,
                &b,
                ap,
                &mut SysRng,
                timeout,
            )
        });
        let mut stream = connect_tls(left, &cert, NAME, timeout, b"\x07im-pq/2").unwrap();
        let hash = binding_for(
            &stream,
            ap.as_bytes(),
            bp.as_bytes(),
            b"\x07im-pq/2",
            "EXPORTER-IndieMesh-IM-0016-v1",
            b"IndieMesh/IM-0016/v1/tls-binding:",
        )
        .unwrap();
        let context =
            crate::conservative::ProofContext::new(Role::Initiator, ap, bp, hash).unwrap();
        let signature = a.sign(&context, &mut SysRng).unwrap();
        a.public_key().verify(&context, &signature).unwrap();
        let mut corrupt = signature;
        corrupt[signature.len() - 1] ^= 1;
        stream.write_all(a.public_key().as_bytes()).unwrap();
        stream.write_all(&corrupt).unwrap();
        stream.flush().unwrap();
        assert!(matches!(server.join().unwrap(), Err(Error::Authentication)));
        signature
    });
    let (left, right) = sockets();
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            ConservativeTlsSession::accept_conservative(
                &admission,
                right,
                &cert,
                &key,
                &b,
                ap,
                &mut SysRng,
                timeout,
            )
        });
        let mut stream = connect_tls(left, &cert, NAME, timeout, b"\x07im-pq/2").unwrap();
        stream.write_all(a.public_key().as_bytes()).unwrap();
        stream.write_all(&previous).unwrap();
        stream.flush().unwrap();
        assert!(matches!(server.join().unwrap(), Err(Error::Authentication)));
    });
}

#[cfg(feature = "conservative")]
#[test]
fn conservative_tls_rejects_old_alpn() {
    let a = conservative_id(1);
    let b = conservative_id(2);
    let (cert, key) = certificate();
    let (left, right) = sockets();
    let admission = Admission::default();
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            ConservativeTlsSession::accept_conservative(
                &admission,
                right,
                &cert,
                &key,
                &b,
                a.public_key().peer_id(),
                &mut SysRng,
                WAIT,
            )
        });
        assert!(connect_tls(left, &cert, NAME, WAIT, ALPN).is_err());
        assert!(server.join().unwrap().is_err());
    });
}

#[test]
fn managed_hybrid_tls_renews_and_preserves_certificate_pin() {
    use im_link::lifecycle::{Managed, Policy, ReconnectError, Status};
    let (a, b) = identities();
    let (cert, key) = certificate();
    let (client, mut old_server) = sessions_with_pin(&a, &b, &cert, &key);
    let mut managed = Managed::new(
        client,
        Policy {
            renew_records: 1,
            expire_records: 4,
            ..Policy::default()
        },
    )
    .unwrap();
    let mut out = [0; 32];
    managed.send(b"before", WAIT).unwrap();
    assert_eq!(old_server.receive(&mut out, WAIT), Ok(6));
    let mut new_server = None;
    assert_eq!(
        managed
            .maintain(true, |_| {
                let (client, server) = sessions_with_pin(&a, &b, &cert, &key);
                new_server = Some(server);
                Ok(client)
            })
            .unwrap(),
        Status::Replaced
    );
    assert!(old_server.receive(&mut out, WAIT).is_err());
    managed.send(b"after", WAIT).unwrap();
    assert_eq!(new_server.as_mut().unwrap().receive(&mut out, WAIT), Ok(5));
    let (other_cert, other_key) = certificate();
    assert_eq!(
        managed.maintain(true, |_| {
            let (client, _server) = sessions_with_pin(&a, &b, &other_cert, &other_key);
            Ok(client)
        }),
        Err(ReconnectError::Binding)
    );
    assert!(managed.is_open());
    managed.send(b"still valid", WAIT).unwrap();
    assert_eq!(new_server.as_mut().unwrap().receive(&mut out, WAIT), Ok(11));
}

#[cfg(feature = "conservative")]
#[test]
fn managed_conservative_tls_replaces_with_same_profile() {
    use im_link::lifecycle::{Managed, Policy, Status};
    let a = conservative_id(1);
    let b = conservative_id(2);
    let (cert, key) = certificate();
    let timeout = Duration::from_secs(120);
    let admission = Admission::new(im_link::admission::Config {
        max_handshake: timeout,
        ..im_link::admission::Config::default()
    })
    .unwrap();
    let connect = || {
        let (left, right) = sockets();
        thread::scope(|scope| {
            let server = scope.spawn(|| {
                ConservativeTlsSession::accept_conservative(
                    &admission,
                    right,
                    &cert,
                    &key,
                    &b,
                    a.public_key().peer_id(),
                    &mut SysRng,
                    timeout,
                )
                .unwrap()
            });
            let client = ConservativeTlsSession::initiate_conservative(
                left,
                &cert,
                NAME,
                &a,
                b.public_key().peer_id(),
                &mut SysRng,
                timeout,
            )
            .unwrap();
            (client, server.join().unwrap())
        })
    };
    let (client, mut old_server) = connect();
    let mut managed = Managed::new(
        client,
        Policy {
            renew_records: 1,
            expire_records: 3,
            connect_timeout: timeout,
            ..Policy::default()
        },
    )
    .unwrap();
    let mut out = [0; 32];
    managed.send(b"before", WAIT).unwrap();
    assert_eq!(old_server.receive(&mut out, WAIT), Ok(6));
    let mut new_server = None;
    assert_eq!(
        managed
            .maintain(true, |_| {
                let (client, server) = connect();
                new_server = Some(server);
                Ok(client)
            })
            .unwrap(),
        Status::Replaced
    );
    assert!(old_server.receive(&mut out, WAIT).is_err());
    managed.send(b"after", WAIT).unwrap();
    assert_eq!(new_server.as_mut().unwrap().receive(&mut out, WAIT), Ok(5));
    assert_eq!(&out[..5], b"after");
}

#[test]
fn required_openssl_hybrid_group_is_available() {
    assert!(
        context(false).is_ok() && context(true).is_ok(),
        "OpenSSL 3.5+ with X25519MLKEM768 support required; linked library: {}",
        openssl::version::version()
    );
}
