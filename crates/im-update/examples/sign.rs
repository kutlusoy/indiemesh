//! The release signing tool (IM-Radio: updates over the air).
//!
//!   cargo run -p im-update --example sign -- keygen
//!   cargo run -p im-update --example sign -- test-key N        (N = 1, 2 or 3: the public TEST keys)
//!   cargo run -p im-update --example sign -- sign IMAGE VERSION TARGET BOARD OUT INDEX:SEEDHEX [INDEX:SEEDHEX ...]
//!   cargo run -p im-update --example sign -- cosign MANIFEST INDEX:SEEDHEX
//!   cargo run -p im-update --example sign -- check MANIFEST KEYHEX[,KEYHEX...] THRESHOLD
//!
//! `sign` writes OUT (the manifest with one signature per seed; INDEX is the position of the holder's
//! key in update-keys.txt) and OUT.list (the chunk hashes). Holders who are not at one machine pass
//! the manifest on: each runs `cosign` with their own seed, which adds one signature (at most three). TARGET is the name of a
//! chip or system (esp32c3, esp32c6, linux-x86_64, android, ...). The seeds of real release keys
//! are kept offline, one per person; the test keys are public and sign nothing that matters.

use im_core::identity::IdentityKey;
use im_update::{decode, encode, Manifest};
use std::{env, fs, process::exit};

const TARGETS: [(&str, u8); 10] = [
    ("esp32c2", im_update::ESP32C2),
    ("esp32c3", im_update::ESP32C3),
    ("esp32c5", im_update::ESP32C5),
    ("esp32c6", im_update::ESP32C6),
    ("esp32c61", im_update::ESP32C61),
    ("linux-x86_64", im_update::LINUX_X86_64),
    ("linux-aarch64", im_update::LINUX_AARCH64),
    ("windows-x86_64", im_update::WINDOWS_X86_64),
    ("macos-aarch64", im_update::MACOS_AARCH64),
    ("android", im_update::ANDROID),
];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    let ok = text.len().is_multiple_of(2) && text.bytes().all(|b| b.is_ascii_hexdigit());
    if !ok {
        fail("not hexadecimal");
    }
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap_or(0))
        .collect()
}

fn fail(message: &str) -> ! {
    eprintln!("{message}");
    exit(1)
}

fn key(seed: &[u8]) -> IdentityKey {
    let seed: [u8; 32] = seed
        .try_into()
        .unwrap_or_else(|_| fail("a seed has 64 hexadecimal digits"));
    IdentityKey::from_seed(&seed).unwrap_or_else(|_| fail("bad seed"))
}

fn public(key: &IdentityKey) -> String {
    hex(&key
        .peer_id()
        .unwrap_or_else(|_| fail("bad key"))
        .public_key())
}

/// `INDEX:SEEDHEX`: the holder's position in update-keys.txt and their seed.
fn pair_of(pair: &str) -> (u8, IdentityKey) {
    let (index, seed) = pair
        .split_once(':')
        .unwrap_or_else(|| fail("INDEX:SEEDHEX"));
    let index: u8 = index.parse().unwrap_or_else(|_| fail("INDEX: 0 to 7"));
    if usize::from(index) >= im_update::MAX_KEYS {
        fail("INDEX: 0 to 7");
    }
    (index, key(&unhex(seed)))
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["keygen"] => {
            let mut seed = [0u8; 32];
            getrandom::fill(&mut seed).unwrap_or_else(|_| fail("no randomness"));
            println!("seed   {}  (keep it secret and offline)", hex(&seed));
            println!("public {}", public(&key(&seed)));
        }
        ["test-key", n] => {
            let n: u8 = n.parse().unwrap_or_else(|_| fail("1, 2 or 3"));
            if !(1..=3).contains(&n) {
                fail("1, 2 or 3");
            }
            // Public on purpose: these only serve tests and bring-up boards.
            let seed = [0x7E ^ n; 32];
            println!(
                "seed   {}  (TEST KEY, public, never for a release)",
                hex(&seed)
            );
            println!("public {}", public(&key(&seed)));
        }
        ["cosign", manifest, pair] => {
            let bytes = fs::read(manifest).unwrap_or_else(|e| fail(&format!("{manifest}: {e}")));
            let (m, mut signatures) = decode(&bytes).unwrap_or_else(|_| fail("not a manifest"));
            let (index, signer) = pair_of(pair);
            if signatures.iter().any(|(i, _)| *i == index)
                || signatures.len() >= im_update::MAX_SIGNATURES
            {
                fail("this index signed already, or the manifest has all its signatures");
            }
            signatures.push((index, signer.sign(&m.signed_bytes())));
            signatures.sort_by_key(|(i, _)| *i);
            fs::write(manifest, encode(&m, &signatures)).unwrap_or_else(|e| fail(&e.to_string()));
            println!("{manifest}: {} signatures", signatures.len());
        }
        ["sign", image, version, target, board, out, seeds @ ..] if !seeds.is_empty() => {
            let bytes = fs::read(image).unwrap_or_else(|e| fail(&format!("{image}: {e}")));
            let target = TARGETS
                .iter()
                .find(|(name, _)| name == target)
                .unwrap_or_else(|| fail("unknown target"))
                .1;
            let version: u32 = version
                .parse()
                .unwrap_or_else(|_| fail("version: a whole number"));
            let board: u16 = board.parse().unwrap_or_else(|_| fail("board: 0 to 65535"));
            let (manifest, list) = Manifest::for_image(&bytes, version, target, board)
                .unwrap_or_else(|| fail("the image is empty or larger than 64 MiB"));
            let mut signatures: Vec<_> = seeds
                .iter()
                .take(im_update::MAX_SIGNATURES)
                .map(|pair| {
                    let (index, signer) = pair_of(pair);
                    (index, signer.sign(&manifest.signed_bytes()))
                })
                .collect();
            signatures.sort_by_key(|(i, _)| *i);
            fs::write(out, encode(&manifest, &signatures)).unwrap_or_else(|e| fail(&e.to_string()));
            fs::write(format!("{out}.list"), list).unwrap_or_else(|e| fail(&e.to_string()));
            println!(
                "{out}: version {version}, {} chunks, {} signatures",
                manifest.chunks(),
                signatures.len()
            );
        }
        ["check", manifest, keys, threshold] => {
            let bytes = fs::read(manifest).unwrap_or_else(|e| fail(&format!("{manifest}: {e}")));
            let keys: Vec<[u8; 32]> = keys
                .split(',')
                .map(|k| {
                    unhex(k)
                        .try_into()
                        .unwrap_or_else(|_| fail("a key has 64 hexadecimal digits"))
                })
                .collect();
            let (m, _) = decode(&bytes).unwrap_or_else(|_| fail("not a manifest"));
            // Any device of the manifest's own kind, one version below, with auto update off.
            let policy = im_update::Policy {
                auto_update: false,
                version: m.version.saturating_sub(1),
                min_version: 0,
                target: m.target,
                board: m.board,
                slot_size: u32::MAX,
                keys: &keys,
                threshold: threshold
                    .parse()
                    .unwrap_or_else(|_| fail("threshold: a whole number")),
                secret: None,
            };
            match im_update::evaluate(&bytes, &policy) {
                Ok(_) => println!("valid: version {}, {} octets", m.version, m.size),
                Err(e) => fail(&format!("refused: {e:?}")),
            }
        }
        _ => fail("see the head of crates/im-update/examples/sign.rs"),
    }
}
