//! The LoRa chip of a board (IM-Radio: LoRa). Dormant: built only with the feature `lora`, which no
//! release enables, and not called by `main` yet. The pins are those of the Heltec WiFi LoRa 32
//! V3 and the boards that copy it (seller's pin chart), not confirmed on a board. Nothing here
//! sends: the radio is opened with `Closed`, which allows no transmission.

use esp_hal::{
    gpio::{AnyPin, Input, InputConfig, Level, Output, OutputConfig},
    peripherals::SPI2,
    spi::{
        master::{Config, Spi},
        Mode,
    },
    time::{Instant, Rate},
    Blocking,
};
use im_radio::sx126x::{Bandwidth, Bus, Params, Tcxo};
use im_relay::lora::{Closed, LoraRadio};

/// SX1262 chip select, SCK, MOSI, MISO, RESET, BUSY, DIO1.
pub const PINS: [u8; 7] = [8, 9, 10, 11, 12, 13, 14];

pub struct Wire {
    spi: Spi<'static, Blocking>,
    cs: Output<'static>,
    reset: Output<'static>,
    busy: Input<'static>,
    dio1: Input<'static>,
}

impl Bus for Wire {
    fn transfer(&mut self, buffer: &mut [u8]) -> bool {
        self.cs.set_low();
        let ok = self.spi.transfer(buffer).is_ok();
        self.cs.set_high();
        ok
    }

    fn busy(&mut self) -> bool {
        self.busy.is_high()
    }

    fn dio1(&mut self) -> bool {
        self.dio1.is_high()
    }

    fn reset(&mut self) {
        self.reset.set_low();
        self.pause_us(500);
        self.reset.set_high();
    }

    fn pause_us(&mut self, us: u32) {
        let until = Instant::now() + esp_hal::time::Duration::from_micros(u64::from(us));
        while Instant::now() < until {}
    }
}

/// The chip of the board: 868.1 MHz, SF7, 125 kHz, 14 dBm, the TCXO on DIO3 at 1.8 V and the
/// antenna switch on DIO2, as on the Heltec V3. The frequency is a placeholder of the build:
/// what a country allows is the gate's business and is not decided here.
pub fn open(spi: SPI2<'static>) -> Option<LoraRadio<Wire, Closed>> {
    // The pins are the board's; a wrong number panics here rather than driving something else.
    let pin = |n: u8| unsafe { AnyPin::steal(n) };
    let spi = Spi::new(
        spi,
        Config::default()
            .with_frequency(Rate::from_mhz(8))
            .with_mode(Mode::_0),
    )
    .ok()?
    .with_sck(pin(PINS[1]))
    .with_mosi(pin(PINS[2]))
    .with_miso(pin(PINS[3]));
    let wire = Wire {
        spi,
        cs: Output::new(pin(PINS[0]), Level::High, OutputConfig::default()),
        reset: Output::new(pin(PINS[4]), Level::High, OutputConfig::default()),
        busy: Input::new(pin(PINS[5]), InputConfig::default()),
        dio1: Input::new(pin(PINS[6]), InputConfig::default()),
    };
    let params = Params {
        frequency_hz: 868_100_000,
        sf: 7,
        bandwidth: Bandwidth::Khz125,
        cr: 1,
        preamble: 8,
        power_dbm: 14,
        tcxo: Some(Tcxo { voltage_code: 2 }),
        dio2_rf_switch: true,
    };
    LoraRadio::open(wire, params, Closed).ok()
}
