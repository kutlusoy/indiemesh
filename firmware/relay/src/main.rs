//! Standalone relay for the ESP32-C3 and ESP32-C6 and their relatives: a node on its own, no
//! host needed. ESP-NOW broadcast is the radio, the identity lives in flash, the LED shows
//! what the relay does (IM-Radio: standalone relay).
#![no_std]
#![no_main]

extern crate alloc;

mod config;
#[cfg(feature = "lora")]
#[allow(dead_code)]
mod lora_board;

use alloc::vec::Vec;
use esp_bootloader_esp_idf::{
    ota::OtaImageState,
    ota_updater::OtaUpdater,
    partitions::{
        read_partition_table, DataPartitionSubType, PartitionType, PARTITION_TABLE_MAX_LEN,
    },
};
use esp_hal::{
    gpio::{AnyPin, Level, Output, OutputConfig},
    main,
    rng::Rng,
    time::Instant,
    timer::timg::TimerGroup,
};
use esp_radio::{
    esp_now::{BROADCAST_ADDRESS, ESP_NOW_MAX_DATA_LEN_V1},
    wifi::WifiController,
};
use im_core::identity::IdentityKey;
use im_relay::{
    kept,
    store::{self, Flash, SECTOR},
    trial::{self, Slot as TrialSlot, Start},
    update::{Sink, Status, Updater},
    Radio, Relay, State,
};
use im_session::EntropyError;
use im_update::Policy;

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    Rng::new().read(out);
    Ok(())
}

struct Now;

impl Now {
    fn ms() -> u64 {
        Instant::now().duration_since_epoch().as_millis()
    }
}

struct EspNow {
    sender: esp_radio::esp_now::EspNowSender,
    receiver: esp_radio::esp_now::EspNowReceiver,
}

impl Radio for EspNow {
    fn mtu(&self) -> usize {
        ESP_NOW_MAX_DATA_LEN_V1 as usize
    }
    fn cost(&self) -> u16 {
        100
    }
    fn send(&mut self, frame: &[u8]) -> bool {
        match self.sender.send(&BROADCAST_ADDRESS, frame) {
            Ok(waiter) => waiter.wait().is_ok(),
            Err(_) => false,
        }
    }
    fn receive(&mut self) -> Option<Vec<u8>> {
        let heard = self.receiver.receive()?;
        let data = heard.data();
        (!data.is_empty() && data.len() <= ESP_NOW_MAX_DATA_LEN_V1 as usize).then(|| data.to_vec())
    }
}

/// Two sectors at the start of the NVS partition; nothing else on the board uses them.
struct Nvs<'a, 'd> {
    region: esp_bootloader_esp_idf::partitions::FlashRegion<'a, 'd>,
}

impl Flash for Nvs<'_, '_> {
    fn read(&mut self, offset: u32, out: &mut [u8]) -> bool {
        self.region.read(offset, out).is_ok()
    }
    fn erase(&mut self, offset: u32) -> bool {
        self.region.erase(offset, offset + SECTOR).is_ok()
    }
    fn write(&mut self, offset: u32, data: &[u8]) -> bool {
        self.region.write(offset, data).is_ok()
    }
}

/// Runs `f` on the NVS partition (at least four sectors: identity, settings, the version floor).
fn with_nvs<T>(
    storage: &mut esp_bootloader_esp_idf::partitions::FlashStorage<'_>,
    f: impl FnOnce(&mut Nvs<'_, '_>) -> T,
) -> Option<T> {
    let mut table = [0u8; PARTITION_TABLE_MAX_LEN];
    let entry = read_partition_table(storage, &mut table)
        .ok()?
        .find_partition(PartitionType::Data(DataPartitionSubType::Nvs))
        .ok()??;
    if entry.len() < 4 * SECTOR {
        return None;
    }
    let region = entry.as_flash_region(storage).ok()?;
    Some(f(&mut Nvs { region }))
}

/// What the flash holds from before: the identity, the settings chosen at flashing time and the
/// lowest version that an update may bring.
struct Boot {
    saved: store::Saved,
    record: Option<im_relay::config::Record>,
    floor: u32,
}

/// The seed and boot counter; without a usable flash the identity lasts until the next reset.
fn saved(storage: &mut esp_bootloader_esp_idf::partitions::FlashStorage<'_>) -> Boot {
    let fresh = || {
        let mut seed = [0u8; 32];
        entropy(&mut seed).ok()?;
        Some(seed)
    };
    let found = with_nvs(storage, |nvs| {
        let mut raw = [0u8; im_relay::config::LEN];
        let record = nvs
            .read(2 * SECTOR, &mut raw)
            .then(|| im_relay::config::Record::decode(&raw))
            .flatten();
        let mut bytes = [0u8; trial::FLOOR_LEN];
        let floor = nvs
            .read(3 * SECTOR, &mut bytes)
            .then(|| trial::floor_decode(&bytes))
            .flatten()
            .unwrap_or(0);
        (store::start(nvs, 0, fresh), record, floor)
    });
    let (start, record, floor) = found.unwrap_or((None, None, 0));
    let saved = start.map_or_else(
        || store::Saved {
            seed: fresh().expect("random"),
            boots: 1,
        },
        |(saved, _kept)| saved,
    );
    Boot {
        saved,
        record,
        floor,
    }
}

/// An image that failed its trial is not taken again: the floor goes above its version.
fn ban(storage: &mut esp_bootloader_esp_idf::partitions::FlashStorage<'_>, version: u32) {
    let record = trial::floor_encode(version.saturating_add(1));
    with_nvs(storage, |nvs| {
        nvs.erase(3 * SECTOR) && nvs.write(3 * SECTOR, &record)
    });
}

/// The two app partitions of the OTA layout. Each chunk of a new image is written to its place in
/// the other one after its sector was erased; `activate` selects it for the next start. The
/// running one is read to serve the image on, and the manifest that came with it is kept in the
/// fifth sector of the NVS partition (the manifest of a download in progress in the sixth).
struct Slot<'u, 'd> {
    storage: &'u mut esp_bootloader_esp_idf::partitions::FlashStorage<'d>,
    table: [u8; PARTITION_TABLE_MAX_LEN],
}

impl<'u, 'd> Slot<'u, 'd> {
    fn new(storage: &'u mut esp_bootloader_esp_idf::partitions::FlashStorage<'d>) -> Self {
        Self {
            storage,
            table: [0; PARTITION_TABLE_MAX_LEN],
        }
    }

    fn ota(&mut self) -> Option<OtaUpdater<'_, 'd>> {
        OtaUpdater::new(&mut *self.storage, &mut self.table).ok()
    }

    /// Selects the new slot as a trial: its first start has to be confirmed.
    fn activate(&mut self) -> bool {
        self.ota().is_some_and(|mut ota| {
            ota.activate_next_partition().is_ok()
                && ota.set_current_ota_state(OtaImageState::New).is_ok()
        })
    }

    /// The image that runs has proved itself; false when that could not be written, so that
    /// the trial is not reported as over.
    fn confirm(&mut self) -> bool {
        self.ota()
            .is_some_and(|mut ota| ota.set_current_ota_state(OtaImageState::Valid).is_ok())
    }
}

impl Sink for Slot<'_, '_> {
    fn write(&mut self, offset: u32, data: &[u8]) -> bool {
        let Some(mut ota) = self.ota() else {
            return false;
        };
        let Ok((mut region, _)) = ota.next_partition() else {
            return false;
        };
        let mut padded = data.to_vec();
        padded.resize(data.len().next_multiple_of(4), 0xFF);
        region.erase(offset, offset + SECTOR).is_ok() && region.write(offset, &padded).is_ok()
    }

    fn keep(&mut self, manifest: &[u8]) {
        if let Some(record) = kept::encode(manifest) {
            with_nvs(self.storage, |nvs| {
                nvs.erase(4 * SECTOR) && nvs.write(4 * SECTOR, &record)
            });
        }
    }

    fn kept(&mut self) -> Option<Vec<u8>> {
        with_nvs(self.storage, |nvs| {
            let mut raw = [0u8; kept::LEN];
            nvs.read(4 * SECTOR, &mut raw)
                .then(|| kept::decode(&raw))
                .flatten()
        })
        .flatten()
    }

    fn keep_partial(&mut self, manifest: &[u8]) {
        let record = kept::encode(manifest);
        if manifest.is_empty() || record.is_some() {
            with_nvs(self.storage, |nvs| {
                nvs.erase(5 * SECTOR) && record.is_none_or(|r| nvs.write(5 * SECTOR, &r))
            });
        }
    }

    fn partial(&mut self) -> Option<Vec<u8>> {
        with_nvs(self.storage, |nvs| {
            let mut raw = [0u8; kept::LEN];
            nvs.read(5 * SECTOR, &mut raw)
                .then(|| kept::decode(&raw))
                .flatten()
        })
        .flatten()
    }

    fn read_written(&mut self, offset: u32, out: &mut [u8]) -> bool {
        let Some(mut ota) = self.ota() else {
            return false;
        };
        let Ok((mut region, _)) = ota.next_partition() else {
            return false;
        };
        region.read(offset, out).is_ok()
    }

    fn read_running(&mut self, offset: u32, out: &mut [u8]) -> bool {
        let Some(running) = self.ota().and_then(|mut ota| ota.selected_partition().ok()) else {
            return false;
        };
        let Ok(table) = read_partition_table(&mut *self.storage, &mut self.table) else {
            return false;
        };
        let Ok(Some(entry)) = table.find_partition(PartitionType::App(running)) else {
            return false;
        };
        let Ok(mut region) = entry.as_flash_region(&mut *self.storage) else {
            return false;
        };
        region.read(offset, out).is_ok()
    }
}

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    esp_alloc::heap_allocator!(size: 72 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);
    let controller = WifiController::new(peripherals.WIFI, Default::default()).expect("wifi");
    let (_manager, sender, receiver) = controller.esp_now().split();

    // With the radio on, the random numbers are true random numbers.
    let mut storage =
        esp_hal::flash::Flash::new(peripherals.FLASH, Default::default()).expect("flash");
    let Boot {
        mut saved,
        record,
        floor,
    } = saved(&mut storage);
    // Settings written when the board was flashed win over the ones built in.
    let record = record.unwrap_or_else(config::record);

    // The first start of an image that an update brought is a trial; one that was never
    // confirmed goes back to the old slot and its version is not taken again.
    let mut table = [0u8; PARTITION_TABLE_MAX_LEN];
    let slot = OtaUpdater::new(&mut storage, &mut table)
        .ok()
        .and_then(|mut o| o.current_ota_state().ok())
        .map_or(TrialSlot::Settled, |state| match state {
            OtaImageState::New => TrialSlot::New,
            OtaImageState::PendingVerify => TrialSlot::Pending,
            _ => TrialSlot::Settled,
        });
    let start = trial::start(slot);
    if start == Start::RollBack {
        ban(&mut storage, config::update::VERSION);
        if let Ok(mut o) = OtaUpdater::new(&mut storage, &mut table) {
            if o.activate_next_partition().is_ok() {
                let _ = o.set_current_ota_state(OtaImageState::Valid);
            }
        }
        esp_hal::system::software_reset();
    }
    if start == Start::Trial {
        if let Ok(mut o) = OtaUpdater::new(&mut storage, &mut table) {
            let _ = o.set_current_ota_state(OtaImageState::PendingVerify);
        }
    }
    let mut trying = start == Start::Trial;

    // A hang resets the board, and the next start finds the trial unconfirmed.
    let mut rtc = esp_hal::rtc_cntl::Rtc::new(peripherals.RTC_TIMER);
    rtc.rwdt.set_timeout(
        esp_hal::rtc_cntl::RwdtStage::Stage0,
        esp_hal::time::Duration::from_secs(20),
    );
    rtc.rwdt.enable();
    if let Some(seed) = record.seed {
        saved.seed = seed;
    }
    let identity = IdentityKey::from_seed(&saved.seed).expect("identity");
    // Every start announces with a sequence above all earlier ones: about 260 000 per boot.
    let sequence = saved.boots.saturating_mul(1 << 18);
    let mut relay = Relay::new(
        identity,
        record.settings(),
        EspNow { sender, receiver },
        entropy,
        sequence,
    )
    .expect("relay");

    // Updates need the layout with two app partitions and the OTA data (tools/partitions.csv).
    let slot_size = OtaUpdater::new(&mut storage, &mut table)
        .ok()
        .and_then(|mut o| {
            o.next_partition()
                .ok()
                .map(|(r, _)| r.partition_size() as u32)
        });
    let policy = Policy {
        auto_update: record.auto_update,
        version: config::update::VERSION,
        min_version: floor,
        target: config::update::TARGET,
        board: config::update::BOARD,
        slot_size: slot_size.unwrap_or(0),
        secret: record.secret.as_ref(),
    };
    let mut updater = slot_size.map(|_| Updater::new(&mut relay, policy, Slot::new(&mut storage)));
    let mut activated = false;
    let mut confirm_retry = 0;

    // The pin is the board's; a wrong number panics here rather than driving something else.
    let mut led = (record.led_pin != config::NO_LED).then(|| {
        let pin = unsafe { AnyPin::steal(record.led_pin) };
        Output::new(pin, off(record.led_active_low), OutputConfig::default())
    });
    loop {
        let now = Now::ms();
        relay.poll(now);
        rtc.rwdt.feed();
        if let Some(updater) = updater.as_mut() {
            // A confirmation that cannot be written is tried again; the trial stays open and
            // nothing is fetched until it is over.
            if trying && now >= trial::CONFIRM_MS && now >= confirm_retry {
                if updater.sink_mut().confirm() {
                    trying = false;
                } else {
                    confirm_retry = now + 10_000;
                }
            }
            // Nothing is fetched while a new image is still on trial.
            if !trying {
                updater.step(&mut relay, now);
            }
            if matches!(updater.status(), Status::Ready(_)) && !activated {
                activated = true;
                if updater.sink_mut().activate() {
                    esp_hal::system::software_reset();
                }
            }
        }
        let on = match relay.state(now) {
            State::Alone => now % 2_000 < 100,
            State::Neighbour => now % 1_000 < 500,
            State::Relaying => now % 200 < 100,
        };
        if let Some(led) = led.as_mut() {
            led.set_level(if on != record.led_active_low {
                Level::High
            } else {
                Level::Low
            });
        }
        let until = Instant::now() + esp_hal::time::Duration::from_millis(1);
        while Instant::now() < until {}
    }
}

fn off(active_low: bool) -> Level {
    if active_low {
        Level::High
    } else {
        Level::Low
    }
}
