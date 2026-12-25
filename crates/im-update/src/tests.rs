extern crate std;

use super::*;
use im_core::identity::IdentityKey;

fn key(n: u8) -> IdentityKey {
    IdentityKey::from_seed(&[n; 32]).unwrap()
}

fn public(n: u8) -> [u8; 32] {
    key(n).peer_id().unwrap().public_key()
}

fn image(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 7 + 3) as u8).collect()
}

fn policy<'a>(keys: &'a [[u8; 32]], auto: bool) -> Policy<'a> {
    Policy {
        auto_update: auto,
        version: 5,
        min_version: 0,
        target: ESP32C3,
        board: 9,
        slot_size: 2 << 20,
        keys,
        threshold: 2,
    }
}

fn signed(manifest: &Manifest, signers: &[u8]) -> Vec<u8> {
    let sigs: Vec<Signature> = signers
        .iter()
        .map(|n| (*n - 1, key(*n).sign(&manifest.signed_bytes())))
        .collect();
    encode(manifest, &sigs)
}

#[test]
fn only_enough_valid_signatures_of_pinned_keys_count() {
    let keys = [public(1), public(2), public(3)];
    let (m, _) = Manifest::for_image(&image(10_000), 6, ESP32C3, 0).unwrap();
    // Two of three: accepted.
    assert!(matches!(
        evaluate(&signed(&m, &[1, 3]), &policy(&keys, true)),
        Ok(Verdict::Install(_))
    ));
    // One is not enough, and the same key twice does not count twice.
    assert_eq!(
        evaluate(&signed(&m, &[2]), &policy(&keys, true)),
        Err(Error::Signatures)
    );
    let one = key(1).sign(&m.signed_bytes());
    let twice = encode(&m, &[(0, one), (0, one)]);
    assert_eq!(
        evaluate(&twice, &policy(&keys, true)),
        Err(Error::Signatures)
    );
    // A key that is not pinned, a signature over other bytes, an index out of range.
    assert_eq!(
        evaluate(&signed(&m, &[1, 9]), &policy(&keys, true)),
        Err(Error::Signatures)
    );
    let mut other = m;
    other.version = 7;
    let wrong = encode(
        &m,
        &[
            (0, key(1).sign(&other.signed_bytes())),
            (1, key(2).sign(&other.signed_bytes())),
        ],
    );
    assert_eq!(
        evaluate(&wrong, &policy(&keys, true)),
        Err(Error::Signatures)
    );
    let far = encode(&m, &[(0, key(1).sign(&m.signed_bytes())), (200, [0; 64])]);
    assert_eq!(evaluate(&far, &policy(&keys, true)), Err(Error::Signatures));
    // No pinned key: nothing can be trusted.
    assert_eq!(
        evaluate(&signed(&m, &[1, 2]), &policy(&[], true)),
        Err(Error::NoKeys)
    );
}

#[test]
fn a_manifest_must_fit_the_board_and_be_newer() {
    let keys = [public(1), public(2), public(3)];
    let img = image(5_000);
    let ok = |version, target, board| {
        let (m, _) = Manifest::for_image(&img, version, target, board).unwrap();
        evaluate(&signed(&m, &[1, 2]), &policy(&keys, true))
    };
    assert!(ok(6, ESP32C3, 0).is_ok());
    assert!(ok(6, ESP32C3, 9).is_ok());
    assert_eq!(ok(6, ESP32C6, 0), Err(Error::Target));
    assert_eq!(ok(6, ESP32C3, 8), Err(Error::Board));
    assert_eq!(ok(5, ESP32C3, 0), Err(Error::Old), "same version");
    assert_eq!(ok(4, ESP32C3, 0), Err(Error::Old), "rollback");
    let (m, _) = Manifest::for_image(&img, 6, ESP32C3, 0).unwrap();
    let mut floor = policy(&keys, true);
    floor.min_version = 7;
    assert_eq!(evaluate(&signed(&m, &[1, 2]), &floor), Err(Error::Old));
    let mut small = policy(&keys, true);
    small.slot_size = 4_000;
    assert_eq!(evaluate(&signed(&m, &[1, 2]), &small), Err(Error::TooBig));
}

#[test]
fn a_board_without_auto_update_is_only_told() {
    let keys = [public(1), public(2)];
    let (m, _) = Manifest::for_image(&image(3_000), 6, ESP32C3, 0).unwrap();
    let bytes = signed(&m, &[1, 2]);
    assert_eq!(
        evaluate(&bytes, &policy(&keys, false)),
        Ok(Verdict::Notify(m))
    );
    assert_eq!(
        evaluate(&bytes, &policy(&keys, true)),
        Ok(Verdict::Install(m))
    );
    // An unsigned manifest is refused whatever the setting says.
    let bad = encode(&m, &[(0, [1; 64]), (1, [2; 64])]);
    assert_eq!(
        evaluate(&bad, &policy(&keys, false)),
        Err(Error::Signatures)
    );
}

#[test]
fn the_manifest_decoder_is_strict() {
    let (m, _) = Manifest::for_image(&image(100), 6, ESP32C3, 0).unwrap();
    let bytes = signed(&m, &[1, 2]);
    assert_eq!(decode(&bytes).unwrap().0, m);
    for cut in 0..bytes.len() {
        assert!(decode(&bytes[..cut]).is_err(), "cut {cut}");
    }
    let mut long = bytes.clone();
    long.push(0);
    assert!(decode(&long).is_err());
    for at in [0, 4, 16] {
        let mut bad = bytes.clone();
        bad[at] ^= 1;
        assert!(decode(&bad).is_err(), "octet {at}");
    }
    // Size zero or beyond the limit, no or too many signatures.
    for size in [0u32, MAX_IMAGE + 1] {
        let mut bad = bytes.clone();
        bad[12..16].copy_from_slice(&size.to_be_bytes());
        assert!(decode(&bad).is_err());
    }
    let mut none = bytes[..HEADER_LEN].to_vec();
    none.push(0);
    assert!(decode(&none).is_err());
    let four = encode(&m, &[(0, [0; 64]); 4]);
    assert_eq!(decode(&four).unwrap().1.len(), MAX_SIGNATURES);
}

#[test]
fn chunks_are_checked_one_by_one_and_the_whole_image_at_the_end() {
    let img = image(CHUNK * 2 + 123);
    let (m, list) = Manifest::for_image(&img, 6, ESP32C3, 0).unwrap();
    assert_eq!(m.chunks(), 3);
    // A wrong list is refused before any chunk.
    let mut forged = list.clone();
    forged[0] ^= 1;
    assert!(Download::new(m, &forged).is_err());
    assert!(Download::new(m, &list[..32]).is_err());
    let mut d = Download::new(m, &list).unwrap();
    let chunks: Vec<&[u8]> = img.chunks(CHUNK).collect();
    assert_eq!(d.wanted(), Some(0));
    // A damaged or short chunk changes nothing; the right one then goes in.
    let mut bad = chunks[0].to_vec();
    bad[10] ^= 1;
    assert_eq!(d.accept(&bad), Err(Error::Hash));
    assert_eq!(d.accept(&chunks[0][..100]), Err(Error::Malformed));
    assert_eq!(d.wanted(), Some(0));
    d.accept(chunks[0]).unwrap();
    d.accept(chunks[1]).unwrap();
    assert_eq!(d.wanted(), Some(2));
    // The last chunk has its own length.
    assert_eq!(d.accept(&[0; CHUNK]), Err(Error::Malformed));
    d.accept(chunks[2]).unwrap();
    assert_eq!(d.wanted(), None);
    assert!(d.accept(chunks[2]).is_err());
    assert_eq!(d.finish(), Ok(()));
    // Finishing early is refused, and a list that matches its own hash but not the image fails
    // at the end.
    let early = Download::new(m, &list).unwrap();
    assert_eq!(early.finish(), Err(Error::Malformed));
    let mut other = img.clone();
    other[5] ^= 1;
    let (_, other_list) = Manifest::for_image(&other, 6, ESP32C3, 0).unwrap();
    let mut swapped = m;
    swapped.list_hash = Sha256::digest(&other_list).into();
    let mut d = Download::new(swapped, &other_list).unwrap();
    for c in other.chunks(CHUNK) {
        d.accept(c).unwrap();
    }
    assert_eq!(d.finish(), Err(Error::Hash));
}

#[test]
fn a_pinned_manifest_has_a_fixed_form() {
    // The format of the signed part is part of the wire: this guards it.
    let m = Manifest {
        version: 0x0102_0304,
        target: ESP32C6,
        board: 0x0506,
        size: 0x0007_0809,
        list_hash: [0xAA; 32],
        image_hash: [0xBB; 32],
    };
    let h = m.header();
    assert_eq!(h.len(), HEADER_LEN);
    assert_eq!(
        &h[..17],
        b"IMUP\x01\x01\x02\x03\x04\x04\x05\x06\x00\x07\x08\x09\x0c"
    );
    assert!(h[17..49].iter().all(|b| *b == 0xAA) && h[49..].iter().all(|b| *b == 0xBB));
}
