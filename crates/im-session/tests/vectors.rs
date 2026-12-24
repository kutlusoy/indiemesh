//! Conformance vectors for the open handshake (IM-Links: open handshake) with fixed entropy.
//! Another implementation that feeds the same ephemeral keys must produce
//! and accept exactly these octets. The entropy is a SHA-256 counter stream,
//! used in tests only.

use im_core::identity::IdentityKey;
use im_session::{fragment::MessageSession, open, EntropyError};
use sha2::{Digest, Sha256};
use std::cell::Cell;

thread_local! {
    static COUNTER: Cell<u64> = const { Cell::new(0) };
}

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    for chunk in out.chunks_mut(32) {
        let n = COUNTER.with(|c| {
            let n = c.get();
            c.set(n + 1);
            n
        });
        let block =
            Sha256::digest([b"im-session test entropy".as_slice(), &n.to_be_bytes()].concat());
        chunk.copy_from_slice(&block[..chunk.len()]);
    }
    Ok(())
}

fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn vectors() -> Vec<(&'static str, Vec<u8>)> {
    COUNTER.with(|c| c.set(0));
    let (a, b) = (key(1), key(2));
    let (initiator, first) = open::Initiator::start(&a, None, entropy).unwrap();
    let (responder, second) = open::Responder::accept(&b, entropy, &first).unwrap();
    let (await_proof, third, initiator_proof) = initiator.receive(&a, &second).unwrap();
    let pending = responder.receive(&b, &third, &initiator_proof).unwrap();
    let (mut responder_session, responder_proof) = pending.admit(&b).unwrap();
    let mut initiator_session = await_proof.finish(&responder_proof).unwrap();
    assert_eq!(initiator_session.peer(), b.peer_id().unwrap());
    assert_eq!(responder_session.peer(), a.peer_id().unwrap());
    let mut record = [0u8; 64];
    let n = initiator_session.seal(b"vector", &mut record).unwrap();
    let mut plain = [0u8; 64];
    let m = responder_session.open(&record[..n], &mut plain).unwrap();
    assert_eq!(&plain[..m], b"vector");
    vec![
        ("first", first.to_vec()),
        ("second", second.to_vec()),
        ("third", third.to_vec()),
        ("initiator_proof", initiator_proof.to_vec()),
        ("responder_proof", responder_proof.to_vec()),
        ("record", record[..n].to_vec()),
    ]
}

const PINNED: &[(&str, &str)] = &[
    ("first", "7494a68d2bd6c875d99598a7b92cc360a4074f683c0aff49cd77070d14803a51"),
    ("second", "7a39a727b09c2677db21fa2e59bb7e613b6898811245f3dd4bb6f15be6ae9000c56c0f9ad0c7f91bff0f956e198655876476648f63b7eac03bb04edae3ebeae2ead38b711fd5460d193605c0b12eb14bc947fc186ef57c245775e0cb2e298e4f"),
    ("third", "cbcda598cb5d5d760dd49e52e440ada21471eed8eecddb7d27dd9874afbe51a34b49ffdcb5e0332f8a21fca111a5551416cd49ff1730af6c5982a32aa02833e3"),
    ("initiator_proof", "4ea8987bd577d9eba18c6685759ebe3ee12133b8181cc366bd02320b39c05f3414f8b56b84d8024e72f0d8bcfbc6ecef5047c42671ec5608cc4545a782d13fe76e252a56319cd6cb19a5f458186855d2cde5af4cbe82b6f0e97b704a4ad8d66ae457d7794f029b9217ae3e737e260b2359943026bb3b"),
    ("responder_proof", "99f03977f57af6676233fca3e84e676e04b92ce4aead8989b34122abb54ddb20451234707d29d40fbf5140d9176dff1b0971fb104c247972684f53f5b2e9c99f55ea4a7f19ada14037c58b4a9b0d3e8419d3c8592022f9cb20559c825f2185fd2cdbed29c938383942004fa9d9e6763f010c4196addd"),
    ("record", "c74aa801119a0a33e0a983b630c33de126fd61c52c90"),
];

#[test]
fn print_vectors() {
    for (name, bytes) in vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn vectors_are_stable() {
    let produced = vectors();
    assert_eq!(produced.len(), PINNED.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}

/// The open handshake under a shared secret (`Noise_XXpsk2`): the secret is
/// `07 x 32`. The entropy blocks are used in the order they are asked for:
/// 0 initiator static, 1 hint nonce (first 4 octets), 2 initiator ephemeral,
/// 3 responder static of the probe read, 4 responder static, 5 responder ephemeral.
fn psk_vectors() -> Vec<(&'static str, Vec<u8>)> {
    COUNTER.with(|c| c.set(0));
    let (a, b) = (key(1), key(2));
    let psk = [7u8; 32];
    let (initiator, first) = open::Initiator::start_psk(&a, None, psk, entropy).unwrap();
    let (responder, second) = open::Responder::accept_psk(&b, entropy, &first, &[psk]).unwrap();
    let (await_proof, third, initiator_proof) = initiator.receive(&a, &second).unwrap();
    let next_initiator = await_proof.next_psk();
    let pending = responder.receive(&b, &third, &initiator_proof).unwrap();
    let next_responder = pending.next_psk();
    assert_eq!(next_initiator, next_responder);
    let (mut responder_session, responder_proof) = pending.admit(&b).unwrap();
    let mut initiator_session = await_proof.finish(&responder_proof).unwrap();
    let mut record = [0u8; 64];
    let n = initiator_session.seal(b"vector", &mut record).unwrap();
    let mut plain = [0u8; 64];
    let m = responder_session.open(&record[..n], &mut plain).unwrap();
    assert_eq!(&plain[..m], b"vector");
    vec![
        ("psk_first", first.to_vec()),
        ("psk_second", second.to_vec()),
        ("psk_third", third.to_vec()),
        ("psk_initiator_proof", initiator_proof.to_vec()),
        ("psk_responder_proof", responder_proof.to_vec()),
        ("psk_record", record[..n].to_vec()),
        ("psk_next", next_initiator.unwrap().to_vec()),
    ]
}

const PINNED_PSK: &[(&str, &str)] = &[
    ("psk_first", "e8f21f0e5e8255931aee2b5e688587f50c889c65684a92fe36ff00d40cb9232cc55283534c8ce2501ca04099baf3a2810c65a02c391c74af"),
    ("psk_second", "006d881887c877d532209b638548bcebd37a3e855c6fdfbff2eca4de64b3b5073384f18fcd80712e60a276e8231f5b75f5f5f0f6886332b4a4c7e1138a09a60bea62487a5edbe22af6284286e0adc72e95f825e589e9f61315c905165f319a5c"),
    ("psk_third", "319ef4bb630f2fe0eedda82cdaee205a0a0935c149b1092f9ef914583f8c6aa88c528ab3638fda78333f0a1ef0e25498d687746f9a7a993e4bfe85a4ab6f2591"),
    ("psk_initiator_proof", "0aecc2a0043868fa2b22170fd1cc55496ef3eb6cf64ee472689f8f4e56dd5ceb9bb80712e3e24efd388f146f62975a3481e2fa91eab34e5412363f0d84c643300c429b6477a51935613e13f41e82f58a99ab64d4a58be4a60e85ea4ea9cd9c6c567c10a0dc8f8771e2a9d93abb94eabb47bc6345bf28"),
    ("psk_responder_proof", "8f04e34888ffda5fcd8672df70035616f7f571bf7af0a57d8ca4316d8b118c942fadb82bfcafe502c6ec004d69a64de11e02a4c9e2767fec4e1c709f93ccba14dc279e943f79a6689f01559cdb45e60abf0d3ad95de7856d1c9b182cb14ea0c6e3312eda284cdf447abdf018b9109f71250571c898aa"),
    ("psk_record", "f7f645eb6a3c4b019f0ba44190522a2cb226c8561b60"),
    ("psk_next", "7a0c8c30280bf1ffbc0a749471b8c527322e66fbd00a624cff44dde22769a7d7"),
];

#[test]
#[ignore]
fn print_psk_vectors() {
    for (name, bytes) in psk_vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn psk_vectors_are_stable() {
    let produced = psk_vectors();
    assert_eq!(produced.len(), PINNED_PSK.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED_PSK) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}

/// The compact radio handshake (IM-Radio: compact profile) under a shared
/// secret `07 x 32`: `Noise_IKpsk2`, the static keys are the X25519 forms of
/// the identities. Entropy block 0 is the initiator ephemeral key, block 1
/// the responder ephemeral key.
fn compact_psk_vectors() -> Vec<(&'static str, Vec<u8>)> {
    use im_session::compact;
    COUNTER.with(|c| c.set(0));
    let (a, b) = (key(1), key(2));
    let psk = [7u8; 32];
    let (initiator, first) =
        compact::Initiator::start_psk(&a, b.peer_id().unwrap(), psk, entropy).unwrap();
    let known = a.peer_id().unwrap();
    let (mut responder_session, second, next_responder) = compact::accept_psk(
        &b,
        entropy,
        &first,
        |s| (s == &known.x25519_public()).then_some(known),
        |_| Some(psk),
    )
    .unwrap();
    let (mut initiator_session, next_initiator) = initiator.finish_next(&second).unwrap();
    assert_eq!(next_initiator, Some(next_responder));
    let mut record = [0u8; 64];
    let n = initiator_session.seal(b"vector", 64, &mut record).unwrap();
    let mut plain = [0u8; 64];
    let m = responder_session.open(&record[..n], &mut plain).unwrap();
    assert_eq!(&plain[..m], b"vector");
    vec![
        ("compact_psk_first", first.to_vec()),
        ("compact_psk_second", second.to_vec()),
        ("compact_psk_next", next_responder.to_vec()),
    ]
}

const PINNED_COMPACT_PSK: &[(&str, &str)] = &[
    ("compact_psk_first", "0146209134864fc8472924a25a584e302f3ed3f654c111a52fdd6dd98b0167444175990af7259066f63495c6b9970a59bc07c177ce3ef71976788744ffd7def38a5fc67ba8b105615fbd1081ac254a39f46429421224d2c066f413def714f7482d"),
    ("compact_psk_second", "7494a68d2bd6c875d99598a7b92cc360a4074f683c0aff49cd77070d14803a5187a0ad05275327eefcdc889b72ab6188"),
    ("compact_psk_next", "773e3902d26d7a2b55653124294573227c4e32e32b2948ef5bc3fc87dad5e0ed"),
];

#[test]
#[ignore]
fn print_compact_psk_vectors() {
    for (name, bytes) in compact_psk_vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn compact_psk_vectors_are_stable() {
    let produced = compact_psk_vectors();
    assert_eq!(produced.len(), PINNED_COMPACT_PSK.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED_COMPACT_PSK) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}

/// The datagram handshake under a shared secret `07 x 32`, with the Retry of
/// the plain datagram vectors. Entropy as in `psk_vectors`.
fn datagram_psk_vectors() -> Vec<(&'static str, Vec<u8>)> {
    use im_session::datagram::Flight;
    use im_session::open::{
        cookie::{parse_retry, CookieGate},
        datagram::{Initiator, Mode, Responder},
    };
    COUNTER.with(|c| c.set(0));
    let (a, b) = (key(1), key(2));
    let psk = [7u8; 32];
    let gate = CookieGate::new([0x11; 32]);
    let retry = gate.retry(b"192.0.2.1:4000", 1_000_000);
    let prefix = parse_retry(&retry).unwrap();
    let (initiator, first) = Initiator::start_psk(&a, None, Mode::Datagram, psk, entropy).unwrap();
    let with_cookie = initiator.with_cookie(&prefix);
    let (responder, second) =
        Responder::accept_psk(&b, Mode::Datagram, entropy, &first, &[psk]).unwrap();
    let Flight::Accepted((waiting, third, initiator_proof)) = initiator.receive_flight(&a, &second)
    else {
        panic!("second flight")
    };
    let next_initiator = waiting.next_psk();
    let Flight::Accepted(await_proof) = responder.receive_flight(&third) else {
        panic!("third flight")
    };
    let Flight::Accepted(pending) = await_proof.receive_flight(&initiator_proof) else {
        panic!("initiator proof")
    };
    assert_eq!(pending.next_psk(), next_initiator);
    let (_, responder_proof) = pending.admit(&b).unwrap();
    let Flight::Accepted(_) = waiting.finish_flight(&responder_proof) else {
        panic!("responder proof")
    };
    vec![
        ("datagram_psk_first_with_cookie", with_cookie),
        ("datagram_psk_second", second.to_vec()),
        ("datagram_psk_third", third.to_vec()),
        ("datagram_psk_initiator_proof", initiator_proof.to_vec()),
        ("datagram_psk_responder_proof", responder_proof.to_vec()),
        ("datagram_psk_next", next_initiator.unwrap().to_vec()),
    ]
}

const PINNED_DATAGRAM_PSK: &[(&str, &str)] = &[
    ("datagram_psk_first_with_cookie", "00000010ada283168a148c8505a385192c87c0cae8f21f0e5e8255931aee2b5e688587f50c889c65684a92fe36ff00d40cb9232cc55283534c8ce250d9f248becffcb1473009b7eb4423b860"),
    ("datagram_psk_second", "006d881887c877d532209b638548bcebd37a3e855c6fdfbff2eca4de64b3b5073384f18fcd80712e60a276e8231f5b75f5f5f0f6886332b4a4c7e1138a09a60b0c11f29a375d0287da59d13f1631167d162f725456be85a14cc697140df043f3"),
    ("datagram_psk_third", "319ef4bb630f2fe0eedda82cdaee205a0a0935c149b1092f9ef914583f8c6aa881aa63c70d410871a63a4c0bf4ec6a41f3a188a9470653eaa80c44a241cfce2b"),
    ("datagram_psk_initiator_proof", "0aecc2a0043868fa2b22170fd1cc55496ef3eb6cf64ee472689f8f4e56dd5ceb9bb80712e3e2bda5526ce3bc70837d2fa83c42dde480649c0f1f559c59f0a5864ebbdafa27119965cbaa78fe20204266b8a9c6321caa265418277cf22ef040b6ef626e25328702075b90f5841421c7421065da9424a5"),
    ("datagram_psk_responder_proof", "8f04e34888ffda5fcd8672df70035616f7f571bf7af0a57d8ca4316d8b118c942fadb82bfcaf952dc07901e1d8c2b29e14dfbf2f4cda21a4b9e6aa9f778ce46317b02411cdd6aa21d3e121fb8f4589090ccd55c2a25aad4736ceced8007ccfc1a322d207c34d63029049763e9b1b55779eaa0485fa9b"),
    ("datagram_psk_next", "cb94173f701b720f156ac7d2243d303f545d04217706d6294aa75b5c738f04f5"),
];

#[test]
#[ignore]
fn print_datagram_psk_vectors() {
    for (name, bytes) in datagram_psk_vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn datagram_psk_vectors_are_stable() {
    let produced = datagram_psk_vectors();
    assert_eq!(produced.len(), PINNED_DATAGRAM_PSK.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED_DATAGRAM_PSK) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}

/// The handshake of the fragmented and the in-session reliable profiles under
/// the secret `07 x 32`: the datagram handshake with their own prologue and
/// proof label. The first message is shown without a cookie.
fn mode_psk_vectors() -> Vec<(&'static str, Vec<u8>)> {
    use im_session::datagram::Flight;
    use im_session::open::datagram::{Initiator, Mode, Responder};
    let mut out = Vec::new();
    for (mode, names) in [
        (
            Mode::Fragmented,
            [
                "fragmented_psk_first",
                "fragmented_psk_second",
                "fragmented_psk_third",
                "fragmented_psk_initiator_proof",
                "fragmented_psk_responder_proof",
                "fragmented_psk_next",
            ],
        ),
        (
            Mode::Reliable,
            [
                "reliable_psk_first",
                "reliable_psk_second",
                "reliable_psk_third",
                "reliable_psk_initiator_proof",
                "reliable_psk_responder_proof",
                "reliable_psk_next",
            ],
        ),
    ] {
        COUNTER.with(|c| c.set(0));
        let (a, b) = (key(1), key(2));
        let psk = [7u8; 32];
        let (initiator, first) = Initiator::start_psk(&a, None, mode, psk, entropy).unwrap();
        let (responder, second) = Responder::accept_psk(&b, mode, entropy, &first, &[psk]).unwrap();
        let Flight::Accepted((waiting, third, initiator_proof)) =
            initiator.receive_flight(&a, &second)
        else {
            panic!("second flight")
        };
        let next = waiting.next_psk().unwrap();
        let Flight::Accepted(await_proof) = responder.receive_flight(&third) else {
            panic!("third flight")
        };
        let Flight::Accepted(pending) = await_proof.receive_flight(&initiator_proof) else {
            panic!("initiator proof")
        };
        let (_, responder_proof) = pending.admit(&b).unwrap();
        let values = [
            first.to_vec(),
            second.to_vec(),
            third.to_vec(),
            initiator_proof.to_vec(),
            responder_proof.to_vec(),
            next.to_vec(),
        ];
        out.extend(names.into_iter().zip(values));
    }
    out
}

const PINNED_MODE_PSK: &[(&str, &str)] = &[
    ("fragmented_psk_first", "e8f21f0e5e8255931aee2b5e688587f50c889c65684a92fe36ff00d40cb9232cc55283534c8ce25032e5b9dce5f9d189ae4537b78041f17a"),
    ("fragmented_psk_second", "006d881887c877d532209b638548bcebd37a3e855c6fdfbff2eca4de64b3b5073384f18fcd80712e60a276e8231f5b75f5f5f0f6886332b4a4c7e1138a09a60bbda3163663d1faeabdb130c1ff3d4f2b47c26de626c7698b41ac7fe8a66a8ed5"),
    ("fragmented_psk_third", "319ef4bb630f2fe0eedda82cdaee205a0a0935c149b1092f9ef914583f8c6aa8bb875baeb1ab2daef57fcc55d67e16a3a6e7f6d8d3dad436ed79009e5e2cb41d"),
    ("fragmented_psk_initiator_proof", "0aecc2a0043868fa2b22170fd1cc55496ef3eb6cf64ee472689f8f4e56dd5ceb9bb80712e3e295855c527aebb9d7eb2d4bc57ae5d3e77e358d8bd53775f75bc634609dc403c9cc63dd86616f77f9a5f53a323730142b794cec914237727e4fccafe76c36118f231b6b8a37912de571ccddd88aa3112c"),
    ("fragmented_psk_responder_proof", "8f04e34888ffda5fcd8672df70035616f7f571bf7af0a57d8ca4316d8b118c942fadb82bfcaffc95ef4d58b6fc3995bccfbc93e3230dabc22fa32cff4535b31cb98503e62de4d766fcd5b4f824900ffab8c8b65d37a9b7f9624e48c7f29c974ac575e7a98b4264a6ce9fbc4b1d3abe1f1396d7fa67d0"),
    ("fragmented_psk_next", "0a0f9ff5ad4adabd65947789ff3bc70c18d4f5666ecd0d2d661797ee6747e216"),
    ("reliable_psk_first", "e8f21f0e5e8255931aee2b5e688587f50c889c65684a92fe36ff00d40cb9232cc55283534c8ce250345a523318278a121f926162af1f6ff0"),
    ("reliable_psk_second", "006d881887c877d532209b638548bcebd37a3e855c6fdfbff2eca4de64b3b5073384f18fcd80712e60a276e8231f5b75f5f5f0f6886332b4a4c7e1138a09a60b57f2ac52d8a2db8cfac24a483bb71c878474023dd87718cdd555afff64d06ea1"),
    ("reliable_psk_third", "319ef4bb630f2fe0eedda82cdaee205a0a0935c149b1092f9ef914583f8c6aa86655adf2db7e24d097000b46aadee0adeddcdf0532e089878130dd39c4c7f9b5"),
    ("reliable_psk_initiator_proof", "0aecc2a0043868fa2b22170fd1cc55496ef3eb6cf64ee472689f8f4e56dd5ceb9bb80712e3e257fb6ddc58aade4edac9b953682d9bf9e4b1a715b9a21873d0ed9b078630868e2e48ec1e66c65ee99738c466d82a457b3ec45794a791eb6fa613048131794b8a543af10febc9cfd2227500a0c0767422"),
    ("reliable_psk_responder_proof", "8f04e34888ffda5fcd8672df70035616f7f571bf7af0a57d8ca4316d8b118c942fadb82bfcaf6910f85caee1dd0e767ab607cec5c2f51d40ad7e06c6b993282604c458b5e43a406d6f96e5c69c27331806c27b8ddb34be7cccbe8e6b567f4cbd02035002bc4280861b9f339cbc4ae780df160e2ee83a"),
    ("reliable_psk_next", "7601373fc3a78a176e2b7be5eeefb1ec2267f5af5b4e2e2de97448b47006dcf6"),
];

#[test]
#[ignore]
fn print_mode_psk_vectors() {
    for (name, bytes) in mode_psk_vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn mode_psk_vectors_are_stable() {
    let produced = mode_psk_vectors();
    assert_eq!(produced.len(), PINNED_MODE_PSK.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED_MODE_PSK) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}

/// Two sessions of `mode` from the open datagram handshake (IM-Links: open handshake), with the fixed entropy.
fn open_pair(
    mode: open::datagram::Mode,
) -> (im_session::datagram::Session, im_session::datagram::Session) {
    use im_session::datagram::Flight;
    use open::datagram::{Initiator, Responder};
    let (a, b) = (key(1), key(2));
    let (initiator, first) = Initiator::start(&a, None, mode, entropy).unwrap();
    let (responder, second) = Responder::accept(&b, mode, entropy, &first).unwrap();
    let Flight::Accepted((waiting, third, proof)) = initiator.receive_flight(&a, &second) else {
        panic!("second flight")
    };
    let Flight::Accepted(await_proof) = responder.receive_flight(&third) else {
        panic!("third flight")
    };
    let Flight::Accepted(pending) = await_proof.receive_flight(&proof) else {
        panic!("initiator proof")
    };
    let (right, record) = pending.admit(&b).unwrap();
    let Flight::Accepted(left) = waiting.finish_flight(&record) else {
        panic!("responder proof")
    };
    (left, right)
}

/// The fragmented datagram profile (IM-Links: datagram, IM-Links: fragmentation): handshake flights, the
/// confirmation and the sealed fragments of a ten octet message sent with a
/// payload budget that forces three fragments.
fn fragment_vectors() -> Vec<(&'static str, Vec<u8>)> {
    COUNTER.with(|c| c.set(0));
    let (left, right) = open_pair(open::datagram::Mode::Fragmented);
    let mut sender_buffer = [0u8; 64];
    let mut receiver_buffer = [0u8; 64];
    let mut sender = MessageSession::new(left, &mut sender_buffer, 1_000).unwrap();
    let mut receiver = MessageSession::new(right, &mut receiver_buffer, 1_000).unwrap();
    let message = b"0123456789";
    let mtu = 44;
    let mut outbound = sender.start(message, mtu).unwrap();
    let mut out = Vec::new();
    let mut records = Vec::new();
    for index in 0..outbound.count() {
        let mut scratch = [0u8; 128];
        let mut record = [0u8; 128];
        let n = outbound.seal(index, &mut scratch, &mut record).unwrap();
        records.push(record[..n].to_vec());
    }
    let mut delivered = None;
    for record in &records {
        let mut scratch = [0u8; 128];
        if let im_session::fragment::Progress::Complete { message: data, .. } =
            receiver.receive(record, &mut scratch, 0).unwrap()
        {
            delivered = Some(data.to_vec());
        }
    }
    assert_eq!(delivered.as_deref(), Some(&message[..]));
    for record in records {
        out.push(("fragment_record", record));
    }
    out
}

const PINNED_FRAGMENTS: &[(&str, &str)] = &[
    (
        "fragment_record",
        "0000000000000001f82ecb757ee8591a4f8d1336f200a7b5ac9786faef1216f67a3c578a461cb70d9bf4b339",
    ),
    (
        "fragment_record",
        "0000000000000002f63ebb4ec38f487c284b00a3c07064e883cbd57bef7b32b12b19197d38e75d93d4e0c9cf",
    ),
    (
        "fragment_record",
        "00000000000000034e8c308a7a22a7513cd7669ad252dcc0cdcea1b96597e00bc983a269ed751f80ca03",
    ),
];

#[test]
#[ignore]
fn print_fragment_vectors() {
    for (name, bytes) in fragment_vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn fragment_vectors_are_stable() {
    let produced = fragment_vectors();
    assert_eq!(produced.len(), PINNED_FRAGMENTS.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED_FRAGMENTS) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}

/// The open datagram handshake (IM-Links: open handshake section on UDP) in the plain datagram mode:
/// stateless Retry, the first message behind the cookie, the three flights,
/// both proofs and a sealed record.
fn datagram_vectors() -> Vec<(&'static str, Vec<u8>)> {
    use im_session::datagram::Flight;
    use im_session::open::{
        cookie::{parse_retry, CookieGate},
        datagram::{Initiator, Mode, Responder},
    };
    COUNTER.with(|c| c.set(0));
    let (a, b) = (key(1), key(2));
    let gate = CookieGate::new([0x11; 32]);
    let address = b"192.0.2.1:4000";
    let now = 1_000_000;
    let retry = gate.retry(address, now);
    let prefix = parse_retry(&retry).unwrap();
    assert!(gate.verify(address, now, &prefix));
    assert!(!gate.verify(b"192.0.2.2:4000", now, &prefix));
    let (initiator, first) = Initiator::start(&a, None, Mode::Datagram, entropy).unwrap();
    let with_cookie = initiator.with_cookie(&prefix);
    let (responder, second) = Responder::accept(&b, Mode::Datagram, entropy, &first).unwrap();
    let Flight::Accepted((waiting, third, initiator_proof)) = initiator.receive_flight(&a, &second)
    else {
        panic!("second flight")
    };
    let Flight::Accepted(await_proof) = responder.receive_flight(&third) else {
        panic!("third flight")
    };
    let Flight::Accepted(pending) = await_proof.receive_flight(&initiator_proof) else {
        panic!("initiator proof")
    };
    let (mut responder_session, responder_proof) = pending.admit(&b).unwrap();
    let Flight::Accepted(mut initiator_session) = waiting.finish_flight(&responder_proof) else {
        panic!("responder proof")
    };
    let mut record = [0u8; 64];
    let n = initiator_session
        .seal(b"vector", 1200, &mut record)
        .unwrap();
    let mut plain = [0u8; 64];
    let m = responder_session.open(&record[..n], &mut plain).unwrap();
    assert_eq!(&plain[..m], b"vector");
    vec![
        ("datagram_retry", retry.to_vec()),
        ("datagram_first_with_cookie", with_cookie.to_vec()),
        ("datagram_second", second.to_vec()),
        ("datagram_third", third.to_vec()),
        ("datagram_initiator_proof", initiator_proof.to_vec()),
        ("datagram_responder_proof", responder_proof.to_vec()),
        ("datagram_record", record[..n].to_vec()),
    ]
}

const PINNED_DATAGRAM: &[(&str, &str)] = &[
    ("datagram_retry", "0100000010ada283168a148c8505a385192c87c0ca"),
    ("datagram_first_with_cookie", "00000010ada283168a148c8505a385192c87c0ca7494a68d2bd6c875d99598a7b92cc360a4074f683c0aff49cd77070d14803a51"),
    ("datagram_second", "7a39a727b09c2677db21fa2e59bb7e613b6898811245f3dd4bb6f15be6ae9000c56c0f9ad0c7f91bff0f956e198655876476648f63b7eac03bb04edae3ebeae23ffc3c00566f1e6bb40ffc21d616c85e1721823f0ca882b7313e8d0003a80201"),
    ("datagram_third", "cbcda598cb5d5d760dd49e52e440ada21471eed8eecddb7d27dd9874afbe51a351136736380d80316334acf4179385255754f119f51b31fcb0f2d1e085b68484"),
    ("datagram_initiator_proof", "4ea8987bd577d9eba18c6685759ebe3ee12133b8181cc366bd02320b39c05f3414f8b56b84d877dc9de42f2d17f756b8891297faa5f4fa3d7d93be70997a191bc2ada4c23dd31a4ba6b1fd89756cb8ec8d0b45e5b226747e1c4b763e04c7b9231b3eac17ee04969baa9d90c483015c920f8407a37522"),
    ("datagram_responder_proof", "99f03977f57af6676233fca3e84e676e04b92ce4aead8989b34122abb54ddb20451234707d29e494ee884be734fa4bbbf7c88f38d129f2fa36117b12f444fd62e78b9997a1257549e3a86288fa6a7df8c0ed109242343168aea49231a80d582473f4d0abe7367eb0e40cdbb05293a4c965641a1af9f0"),
    ("datagram_record", "0000000000000001c74aa801119a74bcc17ce52eec3c1a2708c2fb7bb683"),
];

#[test]
#[ignore]
fn print_datagram_vectors() {
    for (name, bytes) in datagram_vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn datagram_vectors_are_stable() {
    let produced = datagram_vectors();
    assert_eq!(produced.len(), PINNED_DATAGRAM.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED_DATAGRAM) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}

/// The in-session reliable profile (IM-Links: reliable messages): handshake flights, then a
/// 60 octet message with MTU 64 (fragments of 24, 24 and 12 octets), the
/// sealed data records and the acknowledgments, in emission order.
fn reliable_vectors() -> Vec<(&'static str, Vec<u8>)> {
    use im_session::fragment::reliable::{Config, ReliableSession, SendStatus};
    COUNTER.with(|c| c.set(0));
    let (left, right) = open_pair(open::datagram::Mode::Reliable);
    let config = Config {
        mtu: 64,
        window: 3,
        min_interval_ms: 1,
        retry_ms: 10,
        send_timeout_ms: 100,
        receive_timeout_ms: 100,
        max_attempts: 3,
    };
    let (mut a_tx, mut a_rx, mut b_tx, mut b_rx) = ([0; 128], [0; 128], [0; 128], [0; 128]);
    let mut sender = ReliableSession::new(left, &mut a_tx, &mut a_rx, config).unwrap();
    let mut receiver = ReliableSession::new(right, &mut b_tx, &mut b_rx, config).unwrap();
    let message: Vec<u8> = (0..60u8).collect();
    sender.start(&message, 0).unwrap();
    let mut out = Vec::new();
    let mut scratch = [0u8; 64];
    let mut delivered = None;
    for now in 0..40u64 {
        let mut record = [0u8; 64];
        if let Some(n) = sender.poll(now, &mut scratch, &mut record).unwrap() {
            out.push(("reliable_data", record[..n].to_vec()));
            if let im_session::fragment::reliable::Event::Data(
                im_session::fragment::Progress::Complete { message, .. },
            ) = receiver.receive(&record[..n], &mut scratch, now).unwrap()
            {
                delivered = Some(message.to_vec());
            }
        }
        let mut record = [0u8; 64];
        if let Some(n) = receiver.poll(now, &mut scratch, &mut record).unwrap() {
            out.push(("reliable_ack", record[..n].to_vec()));
            sender.receive(&record[..n], &mut scratch, now).unwrap();
        }
        if matches!(sender.status(), SendStatus::Delivered(_)) {
            break;
        }
    }
    assert_eq!(delivered.as_deref(), Some(&message[..]));
    out
}

const PINNED_RELIABLE: &[(&str, &str)] = &[
    ("reliable_data", "0000000000000001f82ecb757ee8591a4f8d1300f21ca7b59ca7b6ca75670155f15993b1535003f9412b45c3e37231b36e8997444616221c8f5f463019bb9e60"),
    ("reliable_ack", "0000000000000001784eca08ae598539f81cdc55652261c014d8d47ba3af1dde8bd21dd6ca1c07fce741"),
    ("reliable_data", "0000000000000002f63ebb4ec38f487c284b0095c06c64e8afe7f957767f6f4ef0b21695face73bfacb0dfe171bef3fa2af393640cbfa7754c6a161e1475765d"),
    ("reliable_ack", "0000000000000002eb56de41b9167ea24f2442fd1265a0d1f583a4687d5d0d09d203252c4513f4030838"),
    ("reliable_data", "00000000000000034e8c308a7a22a7513cd766acd24edcc0c5c6a622c8ad8b9942199d32a6106725ceb42852773d540fca51faea"),
    ("reliable_ack", "0000000000000003ad121bbeccae1ca0ec4fdd53aa478b4f7b896f857ccb746097e047ddbd97d5d05148"),
];

#[test]
#[ignore]
fn print_reliable_vectors() {
    for (name, bytes) in reliable_vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn reliable_vectors_are_stable() {
    let produced = reliable_vectors();
    assert_eq!(produced.len(), PINNED_RELIABLE.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED_RELIABLE) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}
