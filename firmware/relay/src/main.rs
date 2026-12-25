//! Standalone relay for the ESP32-C3 and ESP32-C6 and their relatives: a node on its own, no
//! host needed. ESP-NOW broadcast is the radio, the identity lives in flash, the LED shows
//! what the relay does (IM-Radio: standalone relay).
#![no_std]
#![no_main]

extern crate alloc;

mod config;

use alloc::vec::Vec;
use esp_bootloader_esp_idf::{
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
    store::{self, Flash, SECTOR},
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

/// The seed and boot counter; without a usable flash the identity lasts until the next reset.
fn saved(
    storage: &mut esp_bootloader_esp_idf::partitions::FlashStorage<'_>,
) -> (store::Saved, bool, Option<im_relay::config::Record>) {
    let fresh = || {
        let mut seed = [0u8; 32];
        entropy(&mut seed).ok()?;
        Some(seed)
    };
    let mut table = [0u8; PARTITION_TABLE_MAX_LEN];
    let found = read_partition_table(storage, &mut table)
        .ok()
        .and_then(|t| {
            t.find_partition(PartitionType::Data(DataPartitionSubType::Nvs))
                .ok()
                .flatten()
        })
        .filter(|p| p.len() >= 2 * SECTOR);
    if let Some(entry) = found {
        if let Ok(region) = entry.as_flash_region(storage) {
            let mut nvs = Nvs { region };
            // The settings chosen at flashing time, in the third sector.
            let mut raw = [0u8; im_relay::config::LEN];
            let record = nvs
                .read(2 * SECTOR, &mut raw)
                .then(|| im_relay::config::Record::decode(&raw))
                .flatten();
            if let Some((saved, kept)) = store::start(&mut nvs, 0, fresh) {
                return (saved, kept, record);
            }
        }
    }
    (
        store::Saved {
            seed: fresh().expect("random"),
            boots: 1,
        },
        false,
        None,
    )
}

/// The other app partition of the OTA layout: each chunk is written to its place after its
/// sector was erased; `activate` selects it for the next start.
struct Slot<'u, 'a, 'd> {
    ota: &'u mut OtaUpdater<'a, 'd>,
}

impl Sink for Slot<'_, '_, '_> {
    fn write(&mut self, offset: u32, data: &[u8]) -> bool {
        let Ok((mut region, _)) = self.ota.next_partition() else {
            return false;
        };
        let mut padded = data.to_vec();
        padded.resize(data.len().next_multiple_of(4), 0xFF);
        region.erase(offset, offset + SECTOR).is_ok() && region.write(offset, &padded).is_ok()
    }
}

impl Slot<'_, '_, '_> {
    fn activate(&mut self) -> bool {
        self.ota.activate_next_partition().is_ok()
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
    let (mut saved, _kept, flashed) = saved(&mut storage);
    // Settings written when the board was flashed win over the ones built in.
    let record = flashed.unwrap_or_else(config::record);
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
    let mut table = [0u8; PARTITION_TABLE_MAX_LEN];
    let mut ota = OtaUpdater::new(&mut storage, &mut table).ok();
    let slot_size = ota
        .as_mut()
        .and_then(|o| o.next_partition().ok())
        .map_or(0, |(region, _)| region.partition_size() as u32);
    let policy = Policy {
        auto_update: record.auto_update,
        version: config::update::VERSION,
        min_version: 0,
        target: config::update::TARGET,
        board: config::update::BOARD,
        slot_size,
        keys: &record.keys,
        threshold: usize::from(record.threshold),
    };
    let mut updater = ota
        .as_mut()
        .map(|ota| Updater::new(&mut relay, policy, Slot { ota }));
    let mut activated = false;

    // The pin is the board's; a wrong number panics here rather than driving something else.
    let pin = unsafe { AnyPin::steal(record.led_pin) };
    let mut led = Output::new(pin, off(record.led_active_low), OutputConfig::default());
    loop {
        let now = Now::ms();
        relay.poll(now);
        if let Some(updater) = updater.as_mut() {
            updater.step(&mut relay, now);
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
        led.set_level(if on != record.led_active_low {
            Level::High
        } else {
            Level::Low
        });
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
