extern crate std;

use super::*;
use crate::{
    code,
    file::{self, Params},
    shares::{self, Share},
};
use im_core::{address::Address, identity::IdentityKey};
use std::vec::Vec;

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

const SEED: [u8; SEED_LEN] = [0x42; SEED_LEN];

fn seed_with(byte: u8) -> [u8; SEED_LEN] {
    core::array::from_fn(|i| byte.wrapping_add(i as u8))
}

#[test]
fn recovery_code_round_trips_and_restores_the_same_address() {
    let key = IdentityKey::from_seed(&SEED).unwrap();
    let before = Address::from_peer_id(&key.peer_id().unwrap());
    let text = code::encode(&SEED);
    let restored = code::decode(&text[..]).unwrap();
    let after = Address::from_peer_id(
        &IdentityKey::from_seed(&restored)
            .unwrap()
            .peer_id()
            .unwrap(),
    );
    assert_eq!(before, after);
}

#[test]
fn recovery_code_known_vector() {
    assert_eq!(
        core::str::from_utf8(&code::encode(&SEED)[..]).unwrap(),
        "qeaueqscijbeeqscijbeeqscijbeeqscijbeeqscijbeeqscijbeeqsqficwuz4n"
    );
}

#[test]
fn recovery_code_display_form_is_accepted_in_any_case() {
    let shown = code::display(&SEED);
    assert_eq!(shown.len(), code::DISPLAY_LEN);
    assert_eq!(shown.iter().filter(|c| **c == b'-').count(), 15);
    assert_eq!(*code::decode(&shown[..]).unwrap(), SEED);
    let mut upper = shown.to_vec();
    upper.make_ascii_uppercase();
    assert_eq!(*code::decode(&upper).unwrap(), SEED);
    let spaced: Vec<u8> = shown
        .iter()
        .map(|c| if *c == b'-' { b' ' } else { *c })
        .collect();
    assert_eq!(*code::decode(&spaced).unwrap(), SEED);
}

#[test]
fn recovery_code_detects_every_single_character_error() {
    let text = code::encode(&SEED);
    for index in 0..code::TEXT_LEN {
        let mut wrong = *text;
        wrong[index] = if wrong[index] == b'a' { b'b' } else { b'a' };
        assert!(code::decode(&wrong).is_err(), "position {index}");
    }
    assert_eq!(
        code::decode(&text[..code::TEXT_LEN - 1]),
        Err(Error::InvalidLength)
    );
    let mut long = text.to_vec();
    long.push(b'a');
    assert_eq!(code::decode(&long), Err(Error::InvalidLength));
    let mut bad = *text;
    bad[3] = b'1';
    assert_eq!(code::decode(&bad), Err(Error::InvalidCharacter));
}

#[test]
fn an_address_is_not_a_recovery_code() {
    let address = Address::from_peer_id(&IdentityKey::from_seed(&SEED).unwrap().peer_id().unwrap());
    assert!(code::decode(&address.encode()).is_err());
}

fn subsets(n: usize, k: usize) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    for mask in 0u32..(1 << n) {
        if mask.count_ones() as usize == k {
            out.push((0..n).filter(|i| mask >> i & 1 == 1).collect());
        }
    }
    out
}

#[test]
fn any_threshold_subset_restores_the_seed() {
    let seed = seed_with(9);
    let all = shares::split(&seed, 3, 5, entropy).unwrap();
    assert_eq!(all.len(), 5);
    for subset in subsets(5, 3) {
        let picked: Vec<Share> = subset.iter().map(|i| all[*i].clone()).collect();
        assert_eq!(*shares::combine(&picked).unwrap(), seed);
    }
    for subset in subsets(5, 4).into_iter().chain(subsets(5, 5)) {
        let picked: Vec<Share> = subset.iter().map(|i| all[*i].clone()).collect();
        assert_eq!(*shares::combine(&picked).unwrap(), seed);
    }
}

#[test]
fn fewer_than_the_threshold_do_not_restore_or_reveal() {
    let seed = seed_with(9);
    let all = shares::split(&seed, 3, 5, entropy).unwrap();
    assert_eq!(shares::combine(&all[..2]), Err(Error::Shares));
    assert_eq!(shares::combine(&[]), Err(Error::Shares));
}

#[test]
fn bad_share_sets_are_rejected() {
    let a = shares::split(&seed_with(1), 2, 3, entropy).unwrap();
    let b = shares::split(&seed_with(2), 3, 4, entropy).unwrap();
    // Mixed thresholds.
    assert_eq!(
        shares::combine(&[a[0].clone(), b[1].clone()]),
        Err(Error::Shares)
    );
    // Duplicate index.
    assert_eq!(
        shares::combine(&[a[0].clone(), a[0].clone()]),
        Err(Error::Shares)
    );
    // A share of another split among enough shares is detected.
    let c = shares::split(&seed_with(3), 2, 3, entropy).unwrap();
    assert_eq!(
        shares::combine(&[a[0].clone(), a[1].clone(), c[2].clone()]),
        Err(Error::Shares)
    );
}

#[test]
fn split_validates_its_parameters() {
    let seed = seed_with(1);
    assert_eq!(shares::split(&seed, 1, 3, entropy), Err(Error::Parameters));
    assert_eq!(shares::split(&seed, 4, 3, entropy), Err(Error::Parameters));
    assert!(shares::split(&seed, 2, 255, entropy).is_ok());
    fn failing(_: &mut [u8]) -> Result<(), EntropyError> {
        Err(EntropyError)
    }
    assert_eq!(shares::split(&seed, 2, 3, failing), Err(Error::Entropy));
}

#[test]
fn share_text_round_trips_and_detects_errors() {
    let all = shares::split(&seed_with(5), 2, 3, entropy).unwrap();
    for share in &all {
        let text = share.encode();
        assert_eq!(shares::Share::decode(&text[..]).unwrap(), *share);
        let shown = share.display();
        assert_eq!(shown.len(), shares::DISPLAY_LEN);
        assert_eq!(shares::Share::decode(&shown[..]).unwrap(), *share);
        for index in 0..shares::TEXT_LEN {
            let mut wrong = *text;
            wrong[index] = if wrong[index] == b'a' { b'b' } else { b'a' };
            assert!(shares::Share::decode(&wrong).is_err(), "position {index}");
        }
    }
    // A recovery code is not a share and the reverse.
    let code_text = code::encode(&SEED);
    assert!(shares::Share::decode(&code_text[..]).is_err());
    assert!(code::decode(&all[0].encode()[..]).is_err());
}

#[test]
fn shares_from_text_combine_to_the_original_seed() {
    let seed = seed_with(77);
    let texts: Vec<_> = shares::split(&seed, 2, 3, entropy)
        .unwrap()
        .iter()
        .map(|s| s.display().to_vec())
        .collect();
    let picked: Vec<Share> = [2usize, 0]
        .iter()
        .map(|i| shares::Share::decode(&texts[*i]).unwrap())
        .collect();
    assert_eq!(*shares::combine(&picked).unwrap(), seed);
}

const FAST: Params = Params::MIN;

#[test]
fn file_round_trips_with_the_right_password_only() {
    let blob = file::export(&SEED, b"correct horse battery", FAST, entropy).unwrap();
    assert_eq!(blob.len(), file::FILE_LEN);
    assert_eq!(
        *file::import(&blob, b"correct horse battery").unwrap(),
        SEED
    );
    assert_eq!(
        file::import(&blob, b"correct horse batterY"),
        Err(Error::Authentication)
    );
    assert_eq!(file::import(&blob, b""), Err(Error::Authentication));
}

#[test]
fn file_contains_neither_seed_nor_password() {
    let blob = file::export(&SEED, "pässword".as_bytes(), FAST, entropy).unwrap();
    assert!(!blob.windows(SEED_LEN).any(|w| w == SEED));
    assert!(!blob.windows(9).any(|w| w == "pässword".as_bytes()));
}

#[test]
fn every_modified_octet_is_detected() {
    let blob = file::export(&SEED, b"correct horse battery", FAST, entropy).unwrap();
    for index in 0..file::FILE_LEN {
        let mut bad = blob;
        bad[index] ^= 1;
        assert!(
            file::import(&bad, b"correct horse battery").is_err(),
            "octet {index}"
        );
    }
    assert_eq!(
        file::import(&blob[..file::FILE_LEN - 1], b"x"),
        Err(Error::InvalidLength)
    );
}

#[test]
fn same_input_gives_different_files() {
    let a = file::export(&SEED, b"pw-pw-pw", FAST, entropy).unwrap();
    let b = file::export(&SEED, b"pw-pw-pw", FAST, entropy).unwrap();
    assert_ne!(a, b);
}

#[test]
fn hostile_parameters_are_refused_before_any_work() {
    let mut blob = file::export(&SEED, b"correct horse battery", FAST, entropy).unwrap();
    blob[6..10].copy_from_slice(&u32::MAX.to_be_bytes());
    let started = std::time::Instant::now();
    assert_eq!(
        file::import(&blob, b"correct horse battery"),
        Err(Error::Parameters)
    );
    assert!(started.elapsed() < std::time::Duration::from_millis(200));
    // Just above what a phone should be asked to spend: memory, passes, lanes.
    for (at, over) in [
        (6..10, (Params::MAX.memory_kib + 1).to_be_bytes().to_vec()),
        (10..14, (Params::MAX.passes + 1).to_be_bytes().to_vec()),
        (14..15, [Params::MAX.lanes + 1].to_vec()),
    ] {
        let mut blob = file::export(&SEED, b"correct horse battery", FAST, entropy).unwrap();
        blob[at].copy_from_slice(&over);
        assert_eq!(
            file::import(&blob, b"correct horse battery"),
            Err(Error::Parameters)
        );
    }
    let weak = Params {
        memory_kib: 8,
        passes: 1,
        lanes: 1,
    };
    assert_eq!(
        file::export(&SEED, b"pw", weak, entropy),
        Err(Error::Parameters)
    );
    assert_eq!(
        file::export(&SEED, b"", FAST, entropy),
        Err(Error::Parameters)
    );
}

#[test]
fn default_parameters_work_and_are_stored_in_the_file() {
    let blob = file::export(&SEED, b"a longer pass phrase", Params::DEFAULT, entropy).unwrap();
    assert_eq!(&blob[6..10], &Params::DEFAULT.memory_kib.to_be_bytes());
    assert_eq!(*file::import(&blob, b"a longer pass phrase").unwrap(), SEED);
}
