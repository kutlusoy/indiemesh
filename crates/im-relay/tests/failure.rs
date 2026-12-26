//! Failure injection for the update of a standalone relay, on the host. `Board` follows what
//! `firmware/relay/src/main.rs` does with the real pieces (`im_update::evaluate`, `Download`,
//! `trial`): two slots, the state of the running one, the version floor and the identity in
//! storage of their own. What it cannot show is the bootloader and the flash of a chip; that stays
//! a test on every supported board (doc/todo.md, REV-U).

use im_relay::trial::{self, Slot, Start, CONFIRM_MS, FLOOR_LEN};
use im_update::{authorize, evaluate, Download, Error, Manifest, Policy, Verdict, CHUNK, ESP32C3};

const OWNER: [u8; 32] = [5; 32];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Behaviour {
    Good,
    /// Crashes, hangs or fails its self test before it was confirmed.
    Broken,
}

#[derive(Clone, PartialEq, Debug)]
struct Image {
    version: u32,
    behaviour: Behaviour,
    bytes: Vec<u8>,
}

struct Board {
    slots: [Option<Image>; 2],
    active: usize,
    state: Slot,
    /// The floor as the storage holds it (the record of `trial::floor_encode`).
    floor: Option<[u8; FLOOR_LEN]>,
    seed: [u8; 32],
    restarts: u32,
}

fn image(version: u32, behaviour: Behaviour) -> Image {
    let bytes = (0..3 * CHUNK as u32 + 100)
        .map(|i| (i.wrapping_mul(31) + version) as u8)
        .collect();
    Image {
        version,
        behaviour,
        bytes,
    }
}

impl Board {
    fn new(version: u32) -> Self {
        Self {
            slots: [Some(image(version, Behaviour::Good)), None],
            active: 0,
            state: Slot::Settled,
            floor: None,
            seed: [9; 32],
            restarts: 0,
        }
    }

    fn running(&self) -> &Image {
        self.slots[self.active].as_ref().unwrap()
    }

    fn floor(&self) -> u32 {
        self.floor
            .and_then(|record| trial::floor_decode(&record))
            .unwrap_or(0)
    }

    /// The start of the firmware: what `main` does before anything else.
    fn boot(&mut self) {
        match trial::start(self.state) {
            Start::Normal => {}
            Start::Trial => self.state = Slot::Pending,
            Start::RollBack => {
                self.floor = Some(trial::floor_encode(
                    self.running().version.saturating_add(1),
                ));
                self.active = 1 - self.active;
                self.state = Slot::Settled;
                self.restarts += 1;
                self.boot();
            }
        }
    }

    /// Runs the image for `ms`. A broken one never lives to be confirmed: the power goes, the
    /// watchdog bites, or the self test stops it, all of which leave the trial unconfirmed.
    fn run(&mut self, ms: u64) {
        if self.running().behaviour == Behaviour::Broken {
            self.restarts += 1;
            self.boot();
        } else if ms >= CONFIRM_MS && self.state == Slot::Pending {
            self.state = Slot::Settled;
        }
    }

    fn policy(&self, auto_update: bool) -> Policy<'static> {
        Policy {
            auto_update,
            version: self.running().version,
            min_version: self.floor(),
            target: ESP32C3,
            board: 0,
            slot_size: 1 << 20,
            secret: Some(&OWNER),
        }
    }

    /// An announcement arrives with the owner's manifest of `new`. Returns what the board did.
    /// `cut` ends the transfer after that many chunks (the power goes), `damage` flips a bit
    /// in one chunk on the way.
    fn offer(
        &mut self,
        new: &Image,
        auto_update: bool,
        cut: Option<usize>,
        damage: Option<usize>,
    ) -> Result<bool, Error> {
        let (manifest, list) = Manifest::for_image(&new.bytes, new.version, ESP32C3, 0).unwrap();
        let tagged = authorize(&manifest, &OWNER);
        let Verdict::Install(manifest) = evaluate(&tagged, &self.policy(auto_update))? else {
            return Ok(false);
        };
        let mut download = Download::new(manifest, &list)?;
        let other = 1 - self.active;
        // The slot being written is not the running one, whatever happens to it.
        self.slots[other] = None;
        let mut written = Vec::new();
        while let Some(index) = download.wanted() {
            if cut == Some(index) {
                return Ok(false);
            }
            let from = index * CHUNK;
            let mut chunk = new.bytes[from..from + download.chunk_len(index)].to_vec();
            if damage == Some(index) {
                chunk[0] ^= 1;
            }
            download.accept(&chunk)?;
            written.extend_from_slice(&chunk);
        }
        download.finish()?;
        self.slots[other] = Some(Image {
            bytes: written,
            ..new.clone()
        });
        self.active = other;
        self.state = Slot::New;
        self.restarts += 1;
        self.boot();
        Ok(true)
    }
}

#[test]
fn a_good_update_is_taken_confirmed_and_kept() {
    let mut board = Board::new(1);
    assert_eq!(
        board.offer(&image(2, Behaviour::Good), true, None, None),
        Ok(true)
    );
    assert_eq!(board.running().version, 2);
    assert_eq!(board.state, Slot::Pending, "the first start is a trial");
    board.run(CONFIRM_MS - 1);
    assert_eq!(board.state, Slot::Pending, "not yet confirmed");
    board.run(CONFIRM_MS);
    board.boot();
    assert_eq!((board.running().version, board.floor()), (2, 0));
    assert_eq!(board.seed, [9; 32]);
}

#[test]
fn an_image_that_fails_before_it_is_confirmed_goes_back_and_is_not_taken_again() {
    let mut board = Board::new(1);
    let bad = image(2, Behaviour::Broken);
    assert_eq!(board.offer(&bad, true, None, None), Ok(true));
    board.run(10_000);
    assert_eq!(board.running().version, 1, "back on the old image");
    assert_eq!(board.floor(), 3, "one above the failed version");
    assert_eq!(board.seed, [9; 32], "the identity survives");
    // Restarts after the rollback stay on the old image.
    for _ in 0..5 {
        board.boot();
        board.run(CONFIRM_MS);
    }
    assert_eq!(board.running().version, 1);
    // The same image is not offered a second time, a better one is taken.
    assert_eq!(board.offer(&bad, true, None, None), Err(Error::Old));
    assert_eq!(
        board.offer(&image(3, Behaviour::Good), true, None, None),
        Ok(true)
    );
    assert_eq!(board.running().version, 3);
}

#[test]
fn a_cut_transfer_leaves_the_running_image_alone() {
    let mut board = Board::new(1);
    let new = image(2, Behaviour::Good);
    assert_eq!(board.offer(&new, true, Some(2), None), Ok(false));
    assert_eq!(
        (board.running().version, board.state, board.restarts),
        (1, Slot::Settled, 0)
    );
    board.boot();
    assert_eq!(board.running().version, 1);
    assert_eq!(
        board.offer(&new, true, None, None),
        Ok(true),
        "the next announcement finishes it"
    );
}

#[test]
fn a_damaged_chunk_never_reaches_the_boot_choice() {
    let mut board = Board::new(1);
    let new = image(2, Behaviour::Good);
    assert_eq!(board.offer(&new, true, None, Some(1)), Err(Error::Hash));
    assert_eq!(
        (board.running().version, board.state, board.restarts),
        (1, Slot::Settled, 0)
    );
}

#[test]
fn a_manifest_that_is_not_the_owners_or_not_for_the_board_is_refused() {
    let board = Board::new(1);
    let (manifest, _) =
        Manifest::for_image(&image(2, Behaviour::Good).bytes, 2, ESP32C3, 0).unwrap();
    let policy = board.policy(true);
    assert!(matches!(
        evaluate(&authorize(&manifest, &[6; 32]), &policy),
        Err(Error::Tag)
    ));
    let (other, _) = Manifest::for_image(&image(2, Behaviour::Good).bytes, 2, 4, 0).unwrap();
    assert!(matches!(
        evaluate(&authorize(&other, &OWNER), &policy),
        Err(Error::Target)
    ));
    let (old, _) = Manifest::for_image(&image(1, Behaviour::Good).bytes, 1, ESP32C3, 0).unwrap();
    assert!(matches!(
        evaluate(&authorize(&old, &OWNER), &policy),
        Err(Error::Old)
    ));
}

#[test]
fn with_auto_update_off_nothing_is_written_and_nothing_restarts() {
    let mut board = Board::new(1);
    assert_eq!(
        board.offer(&image(2, Behaviour::Good), false, None, None),
        Ok(false)
    );
    assert!(board.slots[1].is_none());
    assert_eq!((board.running().version, board.restarts), (1, 0));
}

#[test]
fn a_damaged_floor_record_counts_as_no_floor() {
    let mut board = Board::new(1);
    board.floor = Some(trial::floor_encode(7));
    assert_eq!(board.floor(), 7);
    board.floor.as_mut().unwrap()[5] ^= 1;
    assert_eq!(board.floor(), 0);
}
