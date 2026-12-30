//! Finding a board and writing the images. No window code here.

use espflash::connection::{Connection, ResetAfterOperation, ResetBeforeOperation};
use espflash::flasher::{FlashSize, Flasher};
use espflash::image_format::Segment;
use espflash::target::ProgressCallbacks;
use serialport::{FlowControl, SerialPortType, UsbPortInfo};
use std::path::{Path, PathBuf};

/// The settings record sits in the third sector of the NVS partition of the default layout.
pub const CONFIG_OFFSET: u32 = 0xB000;
const SECTOR: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Board {
    pub port: String,
    pub chip: String,
    pub flash_mb: u32,
}

/// The USB serial ports that may hold a board.
pub fn ports() -> Vec<String> {
    let mut found: Vec<String> = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| matches!(p.port_type, SerialPortType::UsbPort(_)))
        .map(|p| p.port_name)
        .collect();
    found.sort();
    found
}

/// How fast and how a try talks to the board: the first is the quick one, the later ones are
/// slower and plainer for cables and ports that drop a talk.
#[derive(Clone, Copy)]
struct Way {
    baud: u32,
    stub: bool,
}

const QUICK: Way = Way {
    baud: 460_800,
    stub: true,
};
const WAYS: [Way; 3] = [
    QUICK,
    Way {
        baud: 115_200,
        stub: true,
    },
    Way {
        baud: 115_200,
        stub: false,
    },
];

fn open(port: &str) -> Result<Flasher, String> {
    open_with(port, QUICK)
}

fn open_with(port: &str, way: Way) -> Result<Flasher, String> {
    let serial = serialport::new(port, 115_200)
        .flow_control(FlowControl::None)
        .open_native()
        .map_err(|e| format!("{port}: {e}"))?;
    let info = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .find(|p| p.port_name == port)
        .and_then(|p| match p.port_type {
            SerialPortType::UsbPort(i) => Some(i),
            _ => None,
        })
        .unwrap_or(UsbPortInfo {
            vid: 0,
            pid: 0,
            serial_number: None,
            manufacturer: None,
            product: None,
        });
    let connection = Connection::new(
        serial,
        info,
        ResetAfterOperation::HardReset,
        ResetBeforeOperation::DefaultReset,
        115_200,
    );
    Flasher::connect(connection, way.stub, true, true, None, Some(way.baud))
        .map_err(|e| format!("{port}: {}", chain(&e)))
}

fn megabytes(size: FlashSize) -> u32 {
    size.size() / (1024 * 1024)
}

/// Asks the first port that answers which chip it carries.
pub fn find(candidates: &[String]) -> Result<Board, String> {
    let mut last = String::from("no board found");
    for port in candidates {
        match open(port).and_then(|mut f| {
            let info = f.device_info().map_err(|e| e.to_string())?;
            Ok(Board {
                port: port.clone(),
                chip: format!("{:?}", info.chip).to_lowercase(),
                flash_mb: megabytes(info.flash_size),
            })
        }) {
            Ok(board) => return Ok(board),
            Err(e) => last = e,
        }
    }
    Err(last)
}

pub struct Images {
    pub dir: PathBuf,
}

impl Images {
    /// `images/` beside the program, or the folder of the program itself.
    pub fn beside_program() -> Self {
        let here = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let dir = if here.join("images").is_dir() {
            here.join("images")
        } else {
            here
        };
        Self { dir }
    }

    pub fn path(&self, antenna: bool, chip: &str) -> PathBuf {
        let kind = if antenna { "dongle" } else { "relay" };
        self.dir.join(format!("{kind}-{chip}.bin"))
    }

    pub fn available(&self, antenna: bool) -> Vec<String> {
        let kind = if antenna { "dongle" } else { "relay" };
        let mut names: Vec<String> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let n = e.file_name().into_string().ok()?;
                let chip = n.strip_prefix(&format!("{kind}-"))?.strip_suffix(".bin")?;
                (!chip.ends_with(".app")).then(|| chip.to_string())
            })
            .collect();
        names.sort();
        names
    }
}

/// An error with the causes below it: espflash wraps the real reason ("timed out", a ROM code)
/// behind a short sentence, and the short sentence alone does not help anybody.
fn chain(e: &dyn std::error::Error) -> String {
    let mut text = e.to_string();
    let mut next = e.source();
    while let Some(cause) = next {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        next = cause.source();
    }
    text
}

struct Report<'a> {
    progress: &'a dyn Fn(usize, usize),
    stage: &'a dyn Fn(Stage),
}

impl ProgressCallbacks for Report<'_> {
    fn init(&mut self, _addr: u32, total: usize) {
        (self.progress)(0, total);
    }
    fn update(&mut self, current: usize) {
        (self.progress)(current, 0);
    }
    fn verifying(&mut self) {
        (self.stage)(Stage::Verifying);
    }
    fn finish(&mut self, _skipped: bool) {
        (self.stage)(Stage::Writing);
    }
}

/// The NVS partition of the default layout holds the identity, the settings and the version floor
/// of an update; the data partition after it says which program slot starts.
const NVS: std::ops::Range<usize> = 0x9000..0xF000;
const OTADATA: std::ops::Range<usize> = 0xF000..0x11000;

/// The parts of `image` to write when the board keeps its identity: everything except the NVS
/// partition and the slot choice, which is erased so that the new program starts.
pub fn keeping(len: usize) -> Vec<std::ops::Range<usize>> {
    [0..NVS.start, OTADATA.end..len]
        .into_iter()
        .map(|r| r.start.min(len)..r.end.min(len))
        .filter(|r| !r.is_empty())
        .collect()
}

/// The image with the settings record laid into its sector (the image is made longer, filled with
/// 0xFF, when it ends before it).
pub fn with_settings(image: &[u8], record: &[u8]) -> Vec<u8> {
    let mut out = image.to_vec();
    let end = CONFIG_OFFSET as usize + SECTOR;
    if out.len() < end {
        out.resize(end, 0xFF);
    }
    let at = CONFIG_OFFSET as usize;
    out[at..end].fill(0xFF);
    out[at..at + record.len()].copy_from_slice(record);
    out
}

/// Where a write is, so that the window can say what it waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Connecting,
    Slower,
    Erasing,
    Writing,
    Verifying,
    Restarting,
}

impl Stage {
    pub fn text(self) -> &'static str {
        match self {
            Self::Connecting => "Connecting to the board. Do not unplug it.",
            Self::Slower => "The first try failed. Trying again, more slowly ...",
            Self::Erasing => "Erasing the whole board. Do not unplug it.",
            Self::Writing => "Writing the firmware. Do not unplug the board.",
            Self::Verifying => {
                "Checking what was written. This can take a minute. Do not unplug the board."
            }
            Self::Restarting => "Written. Restarting the board ...",
        }
    }
}

/// Writes the image (and the settings of a standalone board). With `keep` the identity, the
/// settings and the version floor that are on the board stay; without it everything is erased
/// first (a factory reset).
pub fn write(
    board: &Board,
    image: &[u8],
    settings: Option<&[u8]>,
    keep: bool,
    progress: &dyn Fn(usize, usize),
    stage: &dyn Fn(Stage),
) -> Result<(), String> {
    let mut last = String::new();
    for (n, way) in WAYS.into_iter().enumerate() {
        if n > 0 {
            stage(Stage::Slower);
            std::thread::sleep(std::time::Duration::from_millis(2000));
        }
        match write_once(board, way, image, settings, keep, progress, stage) {
            Ok(()) => return Ok(()),
            // Writing the same bytes again is safe: a later try only repeats the work.
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn write_once(
    board: &Board,
    way: Way,
    image: &[u8],
    settings: Option<&[u8]>,
    keep: bool,
    progress: &dyn Fn(usize, usize),
    stage: &dyn Fn(Stage),
) -> Result<(), String> {
    stage(Stage::Connecting);
    let mut flasher = open_with(&board.port, way)?;
    // Everything goes in one call: a second call after the first one leaves the flash mode of the
    // boot loader, and on a board that talks over its own USB port that second talk is lost.
    let mut sector = settings.map(<[u8]>::to_vec);
    if let Some(s) = &mut sector {
        s.resize(SECTOR, 0xFF);
    }
    let mut parts: Vec<(u32, Vec<u8>)> = Vec::new();
    if keep {
        flasher
            .erase_region(OTADATA.start as u32, (OTADATA.end - OTADATA.start) as u32)
            .map_err(|e| format!("erasing: {}", chain(&e)))?;
        for part in keeping(image.len()) {
            parts.push((part.start as u32, image[part].to_vec()));
        }
        if let Some(s) = sector {
            parts.push((CONFIG_OFFSET, s));
        }
    } else {
        stage(Stage::Erasing);
        flasher
            .erase_flash()
            .map_err(|e| format!("erasing: {}", chain(&e)))?;
        // The settings lie inside the image: one segment.
        let whole = match sector {
            Some(s) => with_settings(image, &s),
            None => image.to_vec(),
        };
        parts.push((0, whole));
    }
    for (_, data) in &mut parts {
        while data.len() % 4 != 0 {
            data.push(0xFF);
        }
    }
    let segments: Vec<Segment<'_>> = parts.iter().map(|(a, d)| Segment::new(*a, d)).collect();
    stage(Stage::Writing);
    flasher
        .write_bins_to_flash(&segments, &mut Report { progress, stage })
        .map_err(|e| format!("writing: {}", chain(&e)))?;
    // Everything is on the board from here on; only the restart is left.
    stage(Stage::Restarting);
    let chip = flasher.chip();
    flasher
        .connection()
        .reset_after(true, chip)
        .map_err(|e| format!("restart: {}", chain(&e)))?;
    Ok(())
}

/// Reads the settings record of a board that was flashed before. `None`: the board holds none
/// (never flashed by this flasher, or erased). The board is restarted afterwards.
pub fn read_settings(board: &Board) -> Result<Option<im_relay::config::Record>, String> {
    let mut flasher = open(&board.port)?;
    let path =
        std::env::temp_dir().join(format!("indiemesh-flasher-read-{}.bin", std::process::id()));
    let len = im_relay::config::LEN as u32;
    let result = flasher
        .read_flash(CONFIG_OFFSET, len, 0x1000, 64, path.clone())
        .map_err(|e| format!("reading: {}", chain(&e)))
        .and_then(|()| std::fs::read(&path).map_err(|e| format!("reading: {e}")));
    let _ = std::fs::remove_file(&path);
    let chip = flasher.chip();
    let _ = flasher.connection().reset_after(true, chip);
    Ok(im_relay::config::Record::decode(&result?))
}

/// Erases everything on the board: the program, the address, the settings and the version floor.
/// The board stays empty until it is flashed again.
pub fn wipe(board: &Board, stage: &dyn Fn(Stage)) -> Result<(), String> {
    stage(Stage::Connecting);
    let mut flasher = open(&board.port)?;
    stage(Stage::Erasing);
    flasher
        .erase_flash()
        .map_err(|e| format!("erasing: {}", chain(&e)))?;
    stage(Stage::Restarting);
    let chip = flasher.chip();
    flasher
        .connection()
        .reset_after(true, chip)
        .map_err(|e| format!("restart: {}", chain(&e)))?;
    Ok(())
}

#[cfg(test)]
mod keep_tests {
    use super::*;

    #[test]
    fn the_settings_sit_in_their_sector_of_the_image() {
        let record = [0x49u8, 0x4D, 0x43, 0x31, 7];
        let long = with_settings(&vec![0u8; 0x20000], &record);
        assert_eq!(long.len(), 0x20000);
        assert_eq!(&long[0xB000..0xB005], &record);
        assert!(long[0xB005..0xC000].iter().all(|b| *b == 0xFF));
        assert!(long[..0xB000].iter().all(|b| *b == 0) && long[0xC000..].iter().all(|b| *b == 0));
        let short = with_settings(&[1, 2, 3], &record);
        assert_eq!(short.len(), 0xC000);
        assert_eq!(&short[..3], &[1, 2, 3]);
        assert_eq!(&short[0xB000..0xB005], &record);
    }

    #[test]
    fn keeping_skips_the_identity_and_the_slot_choice() {
        assert_eq!(keeping(0x40000), vec![0..0x9000, 0x11000..0x40000]);
        assert_eq!(keeping(0x9000), vec![0..0x9000]);
        assert_eq!(keeping(0x10000), vec![0..0x9000]);
        assert_eq!(keeping(0x11001), vec![0..0x9000, 0x11000..0x11001]);
        assert!(keeping(0).is_empty());
        // Nothing of the NVS partition is ever written.
        for len in [0x9001usize, 0xB000, 0xF000, 0x20000] {
            assert!(keeping(len)
                .iter()
                .all(|r| r.end <= 0x9000 || r.start >= 0x11000));
        }
    }
}
