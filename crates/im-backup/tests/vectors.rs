//! Pinned octets of the identity backup formats (identity/backup, releases/freeze section 4).
//! The entropy is a SHA-256 counter stream used in tests only. The password
//! file uses the smallest accepted Argon2id parameters so that the test is
//! fast; the parameters are part of the file.

use im_backup::{code, file, shares, EntropyError};
use std::cell::Cell;

thread_local! {
    static COUNTER: Cell<u8> = const { Cell::new(0) };
}

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    for byte in out.iter_mut() {
        let n = COUNTER.with(|c| {
            let n = c.get();
            c.set(n.wrapping_add(1));
            n
        });
        *byte = n.wrapping_mul(7).wrapping_add(3);
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn vectors() -> Vec<(&'static str, String)> {
    COUNTER.with(|c| c.set(0));
    let seed = [0x42u8; 32];
    let text = String::from_utf8(code::encode(&seed).to_vec()).unwrap();
    let file = file::export(&seed, b"correct horse", file::Params::MIN, entropy).unwrap();
    let split = shares::split(&seed, 2, 3, entropy).unwrap();
    let mut out = vec![("recovery_code", text), ("password_file", hex(&file))];
    for (name, share) in ["share_1", "share_2", "share_3"].into_iter().zip(&split) {
        out.push((name, String::from_utf8(share.encode().to_vec()).unwrap()));
    }
    out
}

const PINNED: &[(&str, &str)] = &[
    ("recovery_code", "qeaueqscijbeeqscijbeeqscijbeeqscijbeeqscijbeeqscijbeeqsqficwuz4n"),
    ("password_file", "494d424b010100004c000000000201030a11181f262d343b424950575e656c737a81888f969da4abb2b9c04cfe51e339b3cf4f0d463222fc9f689eef5a8ca5c16102434b22910b924ec3b774acd584020285c3006e8642d118e688"),
    ("share_1", "qibadbmms6pkdkftxk6uit2wlfqgw4tvpqdq4eiyemvc2nb7y3e5bw7cqy5wrxcc"),
    ("share_2", "qibafv6f6pqz7dn3vgtu4wdkoqdbairmh3envzhwqcjjzlvykfhx22yz7k6vobje"),
    ("share_3", "qibagealey6xyz2kkfmeqvl6n4sdseq3acgznn5m4h5phwgf2xco74vzvpfjzefp"),
];

#[test]
#[ignore]
fn print_vectors() {
    for (name, text) in vectors() {
        println!("(\"{name}\", \"{text}\"),");
    }
}

#[test]
fn backup_vectors_are_stable_and_restore_the_seed() {
    let produced = vectors();
    assert_eq!(produced.len(), PINNED.len());
    for ((name, text), (pinned_name, pinned)) in produced.iter().zip(PINNED) {
        assert_eq!(name, pinned_name);
        assert_eq!(text, pinned, "{name}");
    }
    let seed = [0x42u8; 32];
    let get = |name: &str| PINNED.iter().find(|(n, _)| *n == name).unwrap().1;
    assert_eq!(
        *code::decode(get("recovery_code").as_bytes()).unwrap(),
        seed
    );
    let bytes: Vec<u8> = (0..get("password_file").len() / 2)
        .map(|i| u8::from_str_radix(&get("password_file")[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    assert_eq!(*file::import(&bytes, b"correct horse").unwrap(), seed);
    assert!(file::import(&bytes, b"wrong").is_err());
    let two = [
        shares::Share::decode(get("share_3").as_bytes()).unwrap(),
        shares::Share::decode(get("share_1").as_bytes()).unwrap(),
    ];
    assert_eq!(*shares::combine(&two).unwrap(), seed);
}
