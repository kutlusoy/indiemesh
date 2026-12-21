#![cfg(unix)]

use getrandom::SysRng;
use im_pq::{agreement, identity::*};
use rand_core::TryRng;
use std::{
    fs::{self, DirBuilder},
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    process::Command,
};

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let nonce = SysRng.try_next_u64().unwrap();
        let path = std::env::temp_dir().join(format!("im-pq-{}-{nonce:016x}", std::process::id()));
        DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, data: &[u8]) {
        fs::write(self.0.join(name), data).unwrap();
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).unwrap()
    }

    fn openssl(&self, args: &[&str]) {
        let output = Command::new("openssl")
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "OpenSSL failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const ED_SPKI: &[u8] = &[
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];
const X_SPKI: &[u8] = &[
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x6e, 0x03, 0x21, 0x00,
];
const DSA_SPKI: &[u8] = &[
    0x30, 0x82, 0x05, 0x32, 0x30, 0x0b, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03,
    0x11, 0x03, 0x82, 0x05, 0x21, 0x00,
];
const KEM_SPKI: &[u8] = &[
    0x30, 0x82, 0x04, 0xb2, 0x30, 0x0b, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x04,
    0x02, 0x03, 0x82, 0x04, 0xa1, 0x00,
];

fn spki(prefix: &[u8], key: &[u8]) -> Vec<u8> {
    [prefix, key].concat()
}

#[test]
#[ignore = "requires OpenSSL 3.5 or later"]
fn openssl_verifies_both_signatures() {
    let dir = Directory::new();
    let a = HybridIdentity::from_seeds(&[1; 32], &[2; 32]).unwrap();
    let b = HybridIdentity::from_seeds(&[3; 32], &[4; 32]).unwrap();
    let ctx = ProofContext::new(
        Role::Initiator,
        a.public_key().peer_id(),
        b.public_key().peer_id(),
        [5; 48],
    )
    .unwrap();
    let sig = a.sign(&ctx, &mut SysRng).unwrap();
    dir.write("message", &ctx.encode());
    dir.write("ed.der", &spki(ED_SPKI, &a.public_key().as_bytes()[..32]));
    dir.write("pq.der", &spki(DSA_SPKI, &a.public_key().as_bytes()[32..]));
    dir.write("ed.sig", &sig[..64]);
    dir.write("pq.sig", &sig[64..]);
    for (key, sig) in [("ed.der", "ed.sig"), ("pq.der", "pq.sig")] {
        dir.openssl(&[
            "pkeyutl", "-verify", "-pubin", "-keyform", "DER", "-inkey", key, "-rawin", "-in",
            "message", "-sigfile", sig,
        ]);
    }
    let seed_option = format!("hexseed:{}", "02".repeat(32));
    dir.openssl(&[
        "genpkey",
        "-algorithm",
        "ML-DSA-44",
        "-pkeyopt",
        &seed_option,
        "-out",
        "known.pem",
    ]);
    dir.openssl(&[
        "pkey",
        "-in",
        "known.pem",
        "-pubout",
        "-outform",
        "DER",
        "-out",
        "known.der",
    ]);
    assert_eq!(dir.read("known.der"), dir.read("pq.der"));
    dir.openssl(&[
        "pkeyutl",
        "-sign",
        "-inkey",
        "known.pem",
        "-rawin",
        "-in",
        "message",
        "-out",
        "openssl.sig",
    ]);
    let mut composite = sig;
    composite[64..].copy_from_slice(&dir.read("openssl.sig"));
    a.public_key().verify(&ctx, &composite).unwrap();
}

#[test]
#[ignore = "requires OpenSSL 3.5 or later"]
fn openssl_and_rust_agree_in_both_roles() {
    let dir = Directory::new();
    let (a, offer) = agreement::Initiator::start(&mut SysRng).unwrap();
    dir.write(
        "kem.der",
        &spki(KEM_SPKI, &offer[..agreement::KEM_PUBLIC_LEN]),
    );
    dir.write(
        "peerx.der",
        &spki(X_SPKI, &offer[agreement::KEM_PUBLIC_LEN..]),
    );
    dir.openssl(&[
        "pkeyutl",
        "-encap",
        "-pubin",
        "-keyform",
        "DER",
        "-inkey",
        "kem.der",
        "-out",
        "ct",
        "-secret",
        "kemsecret",
    ]);
    dir.openssl(&["genpkey", "-algorithm", "X25519", "-out", "x.pem"]);
    dir.openssl(&[
        "pkey", "-in", "x.pem", "-pubout", "-outform", "DER", "-out", "x.der",
    ]);
    dir.openssl(&[
        "pkeyutl",
        "-derive",
        "-inkey",
        "x.pem",
        "-peerkey",
        "peerx.der",
        "-peerform",
        "DER",
        "-out",
        "xsecret",
    ]);
    let x = dir.read("x.der");
    let response = [dir.read("ct").as_slice(), &x[X_SPKI.len()..]].concat();
    let expected = [dir.read("kemsecret"), dir.read("xsecret")].concat();
    assert_eq!(a.finish(&response).unwrap().as_bytes().as_slice(), expected);

    dir.openssl(&["genpkey", "-algorithm", "ML-KEM-768", "-out", "kem.pem"]);
    dir.openssl(&[
        "pkey", "-in", "kem.pem", "-pubout", "-outform", "DER", "-out", "kem2.der",
    ]);
    let kem = dir.read("kem2.der");
    let offer = [&kem[KEM_SPKI.len()..], &x[X_SPKI.len()..]].concat();
    let (response, secret) = agreement::respond(&offer, &mut SysRng).unwrap();
    dir.write("ct2", &response[..agreement::KEM_CIPHERTEXT_LEN]);
    dir.write(
        "peerx2.der",
        &spki(X_SPKI, &response[agreement::KEM_CIPHERTEXT_LEN..]),
    );
    dir.openssl(&[
        "pkeyutl",
        "-decap",
        "-inkey",
        "kem.pem",
        "-in",
        "ct2",
        "-secret",
        "kemsecret2",
    ]);
    dir.openssl(&[
        "pkeyutl",
        "-derive",
        "-inkey",
        "x.pem",
        "-peerkey",
        "peerx2.der",
        "-peerform",
        "DER",
        "-out",
        "xsecret2",
    ]);
    let expected = [dir.read("kemsecret2"), dir.read("xsecret2")].concat();
    assert_eq!(secret.as_bytes().as_slice(), expected);
}

#[cfg(feature = "conservative")]
#[test]
#[ignore = "requires OpenSSL 3.5 or later"]
fn openssl_cross_verifies_conservative_proof() {
    use im_pq::conservative as c;
    let dir = Directory::new();
    let seeds: [u8; c::SEEDS_LEN] = core::array::from_fn(|i| i as u8 + 1);
    let a = c::ConservativeIdentity::from_seeds(&seeds).unwrap();
    let b = c::ConservativeIdentity::from_seeds(&core::array::from_fn(|i| i as u8 + 2)).unwrap();
    let ctx = c::ProofContext::new(
        Role::Initiator,
        a.public_key().peer_id(),
        b.public_key().peer_id(),
        [5; 48],
    )
    .unwrap();
    let mut sig = a.sign(&ctx, &mut SysRng).unwrap();
    let slh_spki = [
        0x30, 0x30, 0x30, 0x0b, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x03, 0x14,
        0x03, 0x21, 0x00,
    ];
    dir.write("message", &ctx.encode());
    dir.write("ed.der", &spki(ED_SPKI, &a.public_key().as_bytes()[..32]));
    dir.write(
        "pq.der",
        &spki(DSA_SPKI, &a.public_key().as_bytes()[32..PUBLIC_LEN]),
    );
    dir.write(
        "slh.der",
        &spki(&slh_spki, &a.public_key().as_bytes()[PUBLIC_LEN..]),
    );
    dir.write("ed.sig", &sig[..64]);
    dir.write("pq.sig", &sig[64..SIGNATURE_LEN]);
    dir.write("slh.sig", &sig[SIGNATURE_LEN..]);
    for (key, signature) in [
        ("ed.der", "ed.sig"),
        ("pq.der", "pq.sig"),
        ("slh.der", "slh.sig"),
    ] {
        dir.openssl(&[
            "pkeyutl", "-verify", "-pubin", "-keyform", "DER", "-inkey", key, "-rawin", "-in",
            "message", "-sigfile", signature,
        ]);
    }
    let seed_option = format!(
        "hexseed:{}",
        seeds[64..]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    dir.openssl(&[
        "genpkey",
        "-algorithm",
        "SLH-DSA-SHA2-128s",
        "-pkeyopt",
        &seed_option,
        "-out",
        "known.pem",
    ]);
    dir.openssl(&[
        "pkey",
        "-in",
        "known.pem",
        "-pubout",
        "-outform",
        "DER",
        "-out",
        "known.der",
    ]);
    assert_eq!(dir.read("known.der"), dir.read("slh.der"));
    dir.openssl(&[
        "pkeyutl",
        "-sign",
        "-inkey",
        "known.pem",
        "-rawin",
        "-in",
        "message",
        "-out",
        "openssl.sig",
    ]);
    sig[SIGNATURE_LEN..].copy_from_slice(&dir.read("openssl.sig"));
    a.public_key().verify(&ctx, &sig).unwrap();
}
