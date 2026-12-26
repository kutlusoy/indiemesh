extern crate std;

use super::*;

fn image(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 7 + 3) as u8).collect()
}

const SECRET: [u8; 32] = [7; 32];

fn policy(auto: bool) -> Policy<'static> {
    Policy {
        auto_update: auto,
        version: 5,
        min_version: 0,
        target: ESP32C3,
        board: 9,
        slot_size: 2 << 20,
        secret: Some(&SECRET),
    }
}

fn signed(manifest: &Manifest) -> Vec<u8> {
    authorize(manifest, &SECRET)
}

#[test]
fn a_manifest_must_fit_the_board_and_be_newer() {
    let img = image(5_000);
    let ok = |version, target, board| {
        let (m, _) = Manifest::for_image(&img, version, target, board).unwrap();
        evaluate(&signed(&m), &policy(true))
    };
    assert!(ok(6, ESP32C3, 0).is_ok());
    assert!(ok(6, ESP32C3, 9).is_ok());
    assert_eq!(ok(6, ESP32C6, 0), Err(Error::Target));
    assert_eq!(ok(6, ESP32C3, 8), Err(Error::Board));
    assert_eq!(ok(5, ESP32C3, 0), Err(Error::Old), "same version");
    assert_eq!(ok(4, ESP32C3, 0), Err(Error::Old), "rollback");
    let (m, _) = Manifest::for_image(&img, 6, ESP32C3, 0).unwrap();
    let mut floor = policy(true);
    floor.min_version = 7;
    assert_eq!(evaluate(&signed(&m), &floor), Err(Error::Old));
    let mut small = policy(true);
    small.slot_size = 4_000;
    assert_eq!(evaluate(&signed(&m), &small), Err(Error::TooBig));
}

#[test]
fn a_board_without_auto_update_is_only_told() {
    let (m, _) = Manifest::for_image(&image(3_000), 6, ESP32C3, 0).unwrap();
    let bytes = signed(&m);
    assert_eq!(evaluate(&bytes, &policy(false)), Ok(Verdict::Notify(m)));
    assert_eq!(evaluate(&bytes, &policy(true)), Ok(Verdict::Install(m)));
    // A manifest with another tag is refused whatever the setting says.
    let mut bad = bytes.clone();
    bad[HEADER_LEN] ^= 1;
    assert_eq!(evaluate(&bad, &policy(false)), Err(Error::Tag));
    let mut none = policy(true);
    none.secret = None;
    assert_eq!(evaluate(&bytes, &none), Err(Error::NoSecret));
}

#[test]
fn the_manifest_decoder_is_strict() {
    let (m, _) = Manifest::for_image(&image(100), 6, ESP32C3, 0).unwrap();
    let bytes = signed(&m);
    assert_eq!(manifest_of(&bytes), Ok(m));
    for cut in 0..bytes.len() {
        assert!(manifest_of(&bytes[..cut]).is_err(), "cut {cut}");
    }
    let mut long = bytes.clone();
    long.push(0);
    assert!(manifest_of(&long).is_err());
    for at in [0, 4, 16] {
        let mut bad = bytes.clone();
        bad[at] ^= 1;
        assert!(manifest_of(&bad).is_err(), "octet {at}");
    }
    for size in [0u32, MAX_IMAGE + 1] {
        let mut bad = bytes.clone();
        bad[12..16].copy_from_slice(&size.to_be_bytes());
        assert!(manifest_of(&bad).is_err());
    }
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
        b"IMUP\x02\x01\x02\x03\x04\x04\x05\x06\x00\x07\x08\x09\x0c"
    );
    assert!(h[17..49].iter().all(|b| *b == 0xAA) && h[49..].iter().all(|b| *b == 0xBB));
}

mod fetch_tests {
    use super::*;
    use crate::fetch::*;

    fn held(len: usize, version: u32) -> (Held, Vec<u8>) {
        let img = image(len);
        let (m, list) = Manifest::for_image(&img, version, ESP32C3, 0).unwrap();
        let bytes = signed(&m);
        (Held::new(bytes, list, img.clone()).unwrap(), img)
    }

    /// Runs the client against `server` until it stops asking; returns the image written.
    fn run(client: &mut Client<'_>, server: &Held) -> (Result<Progress, Error>, Vec<u8>) {
        let mut written = Vec::new();
        let mut last = Ok(Progress::More);
        while let Some(get) = client.request() {
            // Every question and answer goes through the wire form.
            let get = Get::decode(&get.encode()).unwrap();
            let reply = Reply::decode(&server.serve(&get).encode()).unwrap();
            last = client.on_reply(&get, &reply);
            if let Some(chunk) = client.take_chunk() {
                written.extend_from_slice(&chunk);
            }
            match last {
                Ok(Progress::More) => {}
                _ => break,
            }
        }
        (last, written)
    }

    #[test]
    fn a_window_of_questions_fetches_the_image_despite_losses_and_disorder() {
        let (server, img) = held(CHUNK * 3 + 77, 6);
        let mut client = Client::new(policy(true), server.package());
        let mut written = Vec::new();
        let mut round = 0usize;
        let mut done = false;
        let mut widest = 0;
        while !done {
            round += 1;
            assert!(round < 5000, "no progress");
            let window = client.window(6);
            assert!(!window.is_empty());
            widest = widest.max(window.len());
            // The answers come back reversed and every third is lost.
            let mut replies: Vec<(Get, Reply)> =
                window.iter().map(|g| (*g, server.serve(g))).collect();
            replies.reverse();
            for (i, (get, reply)) in replies.iter().enumerate() {
                if (i + round).is_multiple_of(3) {
                    continue;
                }
                let progress = client.on_reply(get, reply).unwrap();
                if let Some(chunk) = client.take_chunk() {
                    written.extend_from_slice(&chunk);
                }
                if matches!(progress, Progress::Complete(_)) {
                    done = true;
                }
            }
        }
        assert!(widest > 1);
        assert_eq!(written, img);
    }

    #[test]
    fn an_image_arrives_whole_when_auto_update_is_on() {
        let (server, img) = held(CHUNK * 3 + 77, 6);
        let mut client = Client::new(policy(true), server.package());
        let (done, written) = run(&mut client, &server);
        assert!(matches!(done, Ok(Progress::Complete(m)) if m.version == 6));
        assert_eq!(written, img);
        assert!(client.request().is_none());
        assert!(!client.manifest_bytes().is_empty());
    }

    #[test]
    fn an_interrupted_download_goes_on_where_it_stopped() {
        let (server, img) = held(CHUNK * 4 + 77, 6);
        // The first run is cut off after two chunks; what a device keeps: manifest, list, chunks.
        let mut first = Client::new(policy(true), server.package());
        let mut kept = Vec::new();
        while kept.len() < CHUNK * 2 {
            let get = first.request().unwrap();
            let reply = server.serve(&get);
            first.on_reply(&get, &reply).unwrap();
            if let Some(chunk) = first.take_chunk() {
                kept.extend_from_slice(&chunk);
            }
        }
        let (manifest, list) = (first.manifest_bytes().to_vec(), first.list_bytes().to_vec());
        // A half chunk at the end is ignored.
        kept.extend_from_slice(&[9; 100]);
        let (mut second, taken) = Client::resume(policy(true), &manifest, &list, &kept).unwrap();
        assert_eq!(taken, CHUNK * 2);
        let (done, written) = run(&mut second, &server);
        assert!(matches!(done, Ok(Progress::Complete(m)) if m.version == 6));
        let mut whole = kept[..taken].to_vec();
        whole.extend_from_slice(&written);
        assert_eq!(whole, img);
        // Damaged, unsigned or no longer newer: no resume.
        let mut bad = kept.clone();
        bad[5] ^= 1;
        assert!(Client::resume(policy(true), &manifest, &list, &bad).is_none());
        let mut other = policy(true);
        other.secret = Some(&[9; 32]);
        assert!(Client::resume(other, &manifest, &list, &kept).is_none());
        let mut newer = policy(true);
        newer.version = 6;
        assert!(Client::resume(newer, &manifest, &list, &kept).is_none());
        // Everything in but the last chunk: the last one is asked for again.
        let all = &img[..CHUNK * 4];
        let (mut last, taken) = Client::resume(policy(true), &manifest, &list, all).unwrap();
        assert_eq!(taken, CHUNK * 4);
        assert!(last.request().is_some());
        let (done, _) = run(&mut last, &server);
        assert!(matches!(done, Ok(Progress::Complete(_))));
    }

    #[test]
    fn without_auto_update_nothing_is_fetched_until_the_owner_confirms() {
        let (server, img) = held(5_000, 6);
        let mut client = Client::new(policy(false), server.package());
        let (stopped, written) = run(&mut client, &server);
        assert!(matches!(stopped, Ok(Progress::Available(m)) if m.version == 6));
        assert!(written.is_empty());
        assert!(
            client.request().is_none(),
            "no chunk is asked for before approval"
        );
        client.approve();
        let (done, written) = run(&mut client, &server);
        assert!(matches!(done, Ok(Progress::Complete(_))));
        assert_eq!(written, img);
    }

    #[test]
    fn a_neighbour_that_lies_is_noticed_and_another_one_finishes_the_job() {
        let (honest, img) = held(CHUNK + 500, 6);
        let mut client = Client::new(policy(true), honest.package());
        let mut written = Vec::new();
        let mut spoiled = false;
        while let Some(get) = client.request() {
            let mut reply = honest.serve(&get);
            // The first part of the second chunk comes back damaged once.
            if !spoiled && get.kind == Kind::Chunk && get.index == 1 && get.part == 0 {
                spoiled = true;
                if let Reply::Data { bytes, .. } = &mut reply {
                    bytes[3] ^= 1;
                }
            }
            match client.on_reply(&get, &reply) {
                Ok(Progress::Complete(_)) => {
                    written.extend(client.take_chunk().unwrap());
                    break;
                }
                Ok(_) => {
                    if let Some(c) = client.take_chunk() {
                        written.extend(c);
                    }
                }
                // The damaged chunk is dropped; the same one is asked for again.
                Err(Error::Hash) => assert!(spoiled && get.index == 1),
                Err(e) => panic!("{e:?}"),
            }
        }
        assert!(spoiled);
        assert_eq!(written, img);
    }

    #[test]
    fn answers_that_do_not_fit_the_question_are_refused() {
        let (server, _) = held(CHUNK + 10, 6);
        let mut client = Client::new(policy(true), server.package());
        let get = client.request().unwrap();
        let good = server.serve(&get);
        // Another part, another kind, a short part, a missing object.
        let Reply::Data {
            kind,
            image,
            index,
            total,
            bytes,
            ..
        } = good.clone()
        else {
            panic!()
        };
        let other_part = Reply::Data {
            kind,
            image,
            index,
            part: 5,
            total,
            bytes: bytes.clone(),
        };
        assert!(client.on_reply(&get, &other_part).is_err());
        let short = Reply::Data {
            kind,
            image,
            index,
            part: 0,
            total,
            bytes: bytes[..10].to_vec(),
        };
        assert!(client.on_reply(&get, &short).is_err());
        assert!(client.on_reply(&get, &Reply::Missing(get)).is_err());
        let mut other_ask = get;
        other_ask.part = 1;
        assert!(client.on_reply(&other_ask, &good).is_err());
        // The honest answer still works afterwards.
        assert!(client.on_reply(&get, &good).is_ok());
    }

    /// The same image, another owner or another version or board: another package, and a
    /// request names exactly one.
    #[test]
    fn a_request_names_one_package_and_no_other_is_taken_for_it() {
        let img = image(CHUNK + 40);
        let make = |secret: &[u8; 32], version: u32, board: u16| {
            let (m, list) = Manifest::for_image(&img, version, ESP32C3, board).unwrap();
            Held::new(crate::authorize(&m, secret), list, img.clone()).unwrap()
        };
        let mine = make(&[7; 32], 6, 0);
        let other_owner = make(&[8; 32], 6, 0);
        let other_version = make(&[7; 32], 7, 0);
        let other_board = make(&[7; 32], 6, 3);
        let ids = [
            mine.package(),
            other_owner.package(),
            other_version.package(),
            other_board.package(),
        ];
        for (i, a) in ids.iter().enumerate() {
            for b in &ids[i + 1..] {
                assert_ne!(a, b);
            }
        }
        let carrier = {
            let mut c = Carrier::default();
            c.add(other_owner);
            c
        };
        let mut client = Client::new(policy(true), mine.package());
        let get = client.request().unwrap();
        assert_eq!(get.image, mine.package());
        // A holder that has only another owner's package answers "missing", and a manifest of
        // another package is refused even when it is well formed and signed.
        assert!(matches!(carrier.serve(&get), Reply::Missing(_)));
        let other = make(&[7; 32], 7, 0);
        let mut asked_other = get;
        asked_other.image = other.package();
        let Reply::Data {
            kind,
            index,
            part,
            total,
            bytes,
            ..
        } = other.serve(&asked_other)
        else {
            panic!("served");
        };
        let forged = Reply::Data {
            kind,
            image: get.image,
            index,
            part,
            total,
            bytes,
        };
        assert_eq!(client.on_reply(&get, &forged), Err(Error::Malformed));
        // The package that was asked for goes through.
        let (done, written) = run(&mut client, &mine);
        assert!(matches!(done, Ok(Progress::Complete(m)) if m.version == 6));
        assert_eq!(written, img);
    }

    #[test]
    fn an_old_or_foreign_manifest_stops_the_fetch_at_once() {
        let (server, _) = held(1_000, 5);
        let mut client = Client::new(policy(true), server.package());
        let (stopped, written) = run(&mut client, &server);
        assert_eq!(stopped, Err(Error::Old));
        assert!(written.is_empty());
        let (server, _) = held(1_000, 6);
        let mut other = policy(true);
        other.secret = Some(&[9; 32]);
        let mut client = Client::new(other, server.package());
        assert_eq!(run(&mut client, &server).0, Err(Error::Tag));
    }

    #[test]
    fn the_wire_forms_are_strict() {
        let get = Get {
            kind: Kind::Chunk,
            image: [3; 32],
            index: 9,
            part: 31,
        };
        let bytes = get.encode();
        assert_eq!(Get::decode(&bytes), Some(get));
        for cut in 0..bytes.len() {
            assert!(Get::decode(&bytes[..cut]).is_none());
        }
        let mut bad = bytes.clone();
        bad[1] = 9;
        assert!(Get::decode(&bad).is_none());
        let reply = Reply::Data {
            kind: Kind::List,
            image: [1; 32],
            index: 0,
            part: 2,
            total: 640,
            bytes: alloc::vec![7; PART],
        };
        let bytes = reply.encode();
        assert_eq!(Reply::decode(&bytes), Some(reply));
        for cut in 0..bytes.len() {
            assert!(Reply::decode(&bytes[..cut]).is_none(), "cut {cut}");
        }
        let mut long = bytes.clone();
        long.push(0);
        assert!(Reply::decode(&long).is_none());
        assert_eq!(
            Reply::decode(&Reply::Missing(get).encode()),
            Some(Reply::Missing(get))
        );
    }
}

mod announce_tests {
    use crate::announce::{topic, Announcement, LEN};
    use crate::{Policy, ESP32C3, ESP32C6};

    fn policy(target: u8, board: u16, version: u32) -> Policy<'static> {
        Policy {
            auto_update: false,
            version,
            min_version: 2,
            target,
            board,
            slot_size: 1 << 20,
            secret: None,
        }
    }

    #[test]
    fn an_announcement_fits_a_topic_message_and_is_strict() {
        let a = Announcement {
            version: 7,
            target: ESP32C3,
            board: 0,
            image: [9; 32],
        };
        let bytes = a.encode();
        assert_eq!(bytes.len(), LEN);
        const { assert!(LEN <= 40) };
        assert_eq!(Announcement::decode(&bytes), Some(a));
        assert!(Announcement::decode(&bytes[..LEN - 1]).is_none());
        assert!(Announcement::decode(&[&bytes[..], &[0]].concat()).is_none());
    }

    #[test]
    fn only_a_newer_image_for_this_device_is_worth_asking_for() {
        let a = Announcement {
            version: 7,
            target: ESP32C3,
            board: 0,
            image: [9; 32],
        };
        assert!(a.worth_asking(&policy(ESP32C3, 5, 6)));
        assert!(!a.worth_asking(&policy(ESP32C3, 5, 7)));
        assert!(!a.worth_asking(&policy(ESP32C6, 5, 6)));
        let one_board = Announcement { board: 4, ..a };
        assert!(one_board.worth_asking(&policy(ESP32C3, 4, 6)));
        assert!(!one_board.worth_asking(&policy(ESP32C3, 5, 6)));
        let low = Announcement { version: 1, ..a };
        assert!(!low.worth_asking(&policy(ESP32C3, 5, 0)));
    }

    #[test]
    fn every_kind_of_device_has_its_own_topic() {
        assert_ne!(topic(ESP32C3), topic(ESP32C6));
        assert_eq!(topic(ESP32C3), topic(ESP32C3));
    }
}

#[test]
fn an_image_in_flash_is_served_like_one_in_memory() {
    use crate::fetch::{serve_stored, Get, Held, Kind, PART};
    let image: Vec<u8> = (0..20_000u32).map(|i| (i * 13 + 5) as u8).collect();
    let (m, list) = Manifest::for_image(&image, 7, ESP32C3, 0).unwrap();
    let bytes = signed(&m);
    let held = Held::new(bytes.clone(), list.clone(), image.clone()).unwrap();
    let mut read = |offset: u32, out: &mut [u8]| {
        let from = offset as usize;
        match image.get(from..from + out.len()) {
            Some(src) => {
                out.copy_from_slice(src);
                true
            }
            None => false,
        }
    };
    let mut asked = 0;
    let mut check = |kind: Kind, image_field: [u8; 32], index: u16, parts: usize| {
        for part in 0..parts as u16 {
            let get = Get {
                kind,
                image: image_field,
                index,
                part,
            };
            assert_eq!(
                serve_stored(&bytes, &get, &mut read),
                held.serve(&get),
                "{kind:?} {index} {part}"
            );
            asked += 1;
        }
    };
    check(Kind::Manifest, [0; 32], 0, 3);
    check(Kind::List, m.image_hash, 0, list.len().div_ceil(PART) + 1);
    // The last chunk is short; one past the end and a wrong image are missing.
    for index in 0..6 {
        check(Kind::Chunk, m.image_hash, index, 33);
    }
    check(Kind::Chunk, [9; 32], 0, 1);
    assert!(asked > 150);
}

#[test]
fn a_board_goes_on_from_the_chunks_in_its_slot() {
    use crate::fetch::{Client, Held, Progress};
    let image: Vec<u8> = (0..20_000u32).map(|i| (i * 23 + 1) as u8).collect();
    let (m, list) = Manifest::for_image(&image, 7, ESP32C3, 0).unwrap();
    let bytes = signed(&m);
    let policy = Policy {
        auto_update: false,
        version: 1,
        min_version: 0,
        target: ESP32C3,
        board: 0,
        slot_size: 1 << 20,
        secret: Some(&SECRET),
    };
    let held = Held::new(bytes.clone(), list, image.clone()).unwrap();
    // The slot holds two good chunks, then a damaged one.
    let mut slot = image.clone();
    slot[2 * crate::CHUNK + 5] ^= 1;
    let mut read = |offset: u32, out: &mut [u8]| {
        let from = offset as usize;
        out.copy_from_slice(&slot[from..from + out.len()]);
        true
    };
    let mut client = Client::resume_list(policy, &bytes).unwrap();
    assert!(!client.in_chunks());
    let mut written = 0usize;
    while let Some(get) = client.request() {
        let progress = client.on_reply(&get, &held.serve(&get)).unwrap();
        if client.in_chunks() && written == 0 {
            written = client.skip_stored(&mut read);
            assert_eq!(written, 2 * crate::CHUNK);
        }
        if let Some(chunk) = client.take_chunk() {
            assert_eq!(chunk, image[written..written + chunk.len()]);
            written += chunk.len();
        }
        if matches!(progress, Progress::Complete(_)) {
            break;
        }
    }
    assert_eq!(written, image.len());
    // A manifest that is not newer any more is not resumed.
    let newer = Policy {
        version: 7,
        ..policy
    };
    assert!(Client::resume_list(newer, &bytes).is_none());
}

mod owner {
    use super::*;
    use sha2::{Digest, Sha256};

    const SECRET: [u8; 32] = {
        let mut k = [0u8; 32];
        let mut i = 0;
        while i < 32 {
            k[i] = i as u8;
            i += 1;
        }
        k
    };

    fn owner_policy(secret: &[u8; 32]) -> Policy<'_> {
        Policy {
            auto_update: true,
            version: 5,
            min_version: 0,
            target: ESP32C3,
            board: 9,
            slot_size: 2 << 20,
            secret: Some(secret),
        }
    }

    fn manifest(version: u32) -> Manifest {
        Manifest::for_image(&image(9000), version, ESP32C3, 9)
            .unwrap()
            .0
    }

    #[test]
    fn matches_the_independent_vector() {
        let img = b"IndieMesh test image (not firmware)\n";
        let (m, _) = Manifest::for_image(img, 2000, ESP32C6, 0).unwrap();
        let wire = authorize(&m, &SECRET);
        assert_eq!(wire.len(), MANIFEST_LEN);
        assert_eq!(wire.len(), 113);
        assert_eq!(
            hex(&wire[HEADER_LEN..]),
            "d26dbe7c9b85923f46b4b2135a0dd2857c327b4cceb8dddbb5c56b0fd8ae7d8e"
        );
        assert_eq!(
            hex(&Sha256::digest(&wire)),
            "398c637f8b3761c8bac0af99187f8a0ddd1bbc6f4d85a58fd6e6e7027b5ec430"
        );
    }

    fn hex(bytes: &[u8]) -> alloc::string::String {
        use core::fmt::Write;
        let mut s = alloc::string::String::new();
        for b in bytes {
            write!(s, "{b:02x}").unwrap();
        }
        s
    }

    #[test]
    fn the_owner_secret_authorizes_and_installs() {
        let wire = authorize(&manifest(6), &SECRET);
        assert_eq!(
            evaluate(&wire, &owner_policy(&SECRET)),
            Ok(Verdict::Install(manifest(6)))
        );
        let mut off = owner_policy(&SECRET);
        off.auto_update = false;
        assert_eq!(evaluate(&wire, &off), Ok(Verdict::Notify(manifest(6))));
        assert_eq!(manifest_of(&wire), Ok(manifest(6)));
    }

    #[test]
    fn another_secret_or_a_changed_octet_is_refused() {
        let wire = authorize(&manifest(6), &SECRET);
        assert_eq!(evaluate(&wire, &owner_policy(&[7; 32])), Err(Error::Tag));
        for i in 0..wire.len() {
            let mut bad = wire.clone();
            bad[i] ^= 1;
            assert!(evaluate(&bad, &owner_policy(&SECRET)).is_err(), "octet {i}");
        }
        assert_eq!(
            evaluate(&wire[..112], &owner_policy(&SECRET)),
            Err(Error::Malformed)
        );
        let mut longer = wire.clone();
        longer.push(0);
        assert_eq!(
            evaluate(&longer, &owner_policy(&SECRET)),
            Err(Error::Malformed)
        );
    }

    #[test]
    fn the_same_image_of_two_owners_has_two_ids() {
        let a = authorize(&manifest(6), &SECRET);
        let b = authorize(&manifest(6), &[9; 32]);
        assert_ne!(Sha256::digest(&a), Sha256::digest(&b));
    }

    #[test]
    fn old_wrong_target_and_too_big_are_refused_as_before() {
        let p = owner_policy(&SECRET);
        assert_eq!(
            evaluate(&authorize(&manifest(5), &SECRET), &p),
            Err(Error::Old)
        );
        let other = Manifest::for_image(&image(9000), 6, ESP32C6, 9).unwrap().0;
        assert_eq!(
            evaluate(&authorize(&other, &SECRET), &p),
            Err(Error::Target)
        );
        let mut small = owner_policy(&SECRET);
        small.slot_size = 100;
        assert_eq!(
            evaluate(&authorize(&manifest(6), &SECRET), &small),
            Err(Error::TooBig)
        );
    }
}

#[test]
fn a_hello_carries_the_version_and_kind_and_nothing_else() {
    use crate::fetch::{Get, Hello, Reply};
    let hello = Hello {
        version: 20_100,
        target: ESP32C6,
    };
    let bytes = hello.encode();
    assert_eq!(bytes.len(), 6);
    assert_eq!(Hello::decode(&bytes), Some(hello));
    assert!(Hello::decode(&bytes[..5]).is_none());
    assert!(Hello::decode(&[bytes.as_slice(), &[0]].concat()).is_none());
    // It is not mistaken for a question or an answer, nor they for it.
    assert!(Get::decode(&bytes).is_none() && Reply::decode(&bytes).is_none());
    assert!(Hello::decode(&[1, 0, 0, 0, 0, 0]).is_none());
}

/// The telegrams of the update transport, pinned (doc/IM-Vectors.md, "Updates over the air").
/// `tools/conformance/check.py` rebuilds every one of them from the specification alone.
mod vectors {
    use super::*;
    use crate::announce::{topic, Announcement};
    use crate::fetch::{Get, Hello, Kind, Reply};
    use alloc::{string::String, vec};
    use core::fmt::Write;

    fn hex(bytes: &[u8]) -> String {
        let mut s = String::new();
        for b in bytes {
            write!(s, "{b:02x}").unwrap();
        }
        s
    }

    fn all() -> Vec<(&'static str, Vec<u8>)> {
        let secret: [u8; 32] = core::array::from_fn(|i| i as u8);
        let img = b"IndieMesh test image (not firmware)\n";
        let (m, list) = Manifest::for_image(img, 2000, ESP32C6, 0).unwrap();
        let manifest = authorize(&m, &secret);
        let package = crate::fetch::package_id(&manifest);
        let get = |kind, image, index| Get {
            kind,
            image,
            index,
            part: 0,
        };
        let data = |kind, image, total, bytes: &[u8]| Reply::Data {
            kind,
            image,
            index: 0,
            part: 0,
            total,
            bytes: bytes.to_vec(),
        };
        vec![
            ("update_manifest", manifest.clone()),
            ("update_list", list.clone()),
            (
                "update_announcement",
                Announcement {
                    version: 2000,
                    target: ESP32C6,
                    board: 0,
                    image: package,
                }
                .encode(),
            ),
            ("update_topic_esp32c6", topic(ESP32C6).to_vec()),
            (
                "update_hello",
                Hello {
                    version: 2000,
                    target: ESP32C6,
                }
                .encode(),
            ),
            (
                "update_get_manifest",
                get(Kind::Manifest, package, 0).encode(),
            ),
            ("update_get_list", get(Kind::List, package, 0).encode()),
            ("update_get_chunk", get(Kind::Chunk, package, 0).encode()),
            (
                "update_reply_manifest",
                data(Kind::Manifest, package, 113, &manifest).encode(),
            ),
            (
                "update_reply_chunk",
                data(Kind::Chunk, package, 36, img).encode(),
            ),
            (
                "update_missing",
                Reply::Missing(get(Kind::Chunk, package, 1)).encode(),
            ),
        ]
    }

    #[test]
    fn the_telegrams_are_the_pinned_octets() {
        let doc = include_str!("../../../doc/IM-Vectors.md");
        let pinned = |name: &str| -> String {
            let row = doc
                .lines()
                .find(|l| l.starts_with(&alloc::format!("| {name} | `")))
                .unwrap_or_else(|| panic!("no vector {name}"));
            row.split('`').nth(1).unwrap().into()
        };
        let made = all();
        assert_eq!(made.len(), 11);
        for (name, bytes) in made {
            assert_eq!(hex(&bytes), pinned(name), "{name}");
        }
        // And the decoders accept them.
        assert!(manifest_of(&hex_bytes(&pinned("update_manifest"))).is_ok());
        assert!(Announcement::decode(&hex_bytes(&pinned("update_announcement"))).is_some());
        assert!(Hello::decode(&hex_bytes(&pinned("update_hello"))).is_some());
        for name in ["update_get_manifest", "update_get_list", "update_get_chunk"] {
            assert!(Get::decode(&hex_bytes(&pinned(name))).is_some(), "{name}");
        }
        for name in [
            "update_reply_manifest",
            "update_reply_chunk",
            "update_missing",
        ] {
            assert!(Reply::decode(&hex_bytes(&pinned(name))).is_some(), "{name}");
        }
    }

    fn hex_bytes(text: &str) -> Vec<u8> {
        (0..text.len() / 2)
            .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }
}
