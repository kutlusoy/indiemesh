//! Dongle firmware for the ESP32-C3 and ESP32-C6: the serial side of `im-radio` over the
//! USB port, ESP-NOW broadcast as the radio (IM-Radio: radio port).
#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
#[cfg(feature = "esp32c2")]
use esp_hal::uart::{Config as UartConfig, Uart};
#[cfg(not(feature = "esp32c2"))]
use esp_hal::usb::usb_serial_jtag::{Config as UsbConfig, UsbSerialJtag};
use esp_hal::{
    main,
    time::{Duration, Instant},
    timer::timg::TimerGroup,
};
use esp_radio::{
    esp_now::{BROADCAST_ADDRESS, ESP_NOW_MAX_DATA_LEN_V1},
    wifi::WifiController,
};
use im_radio::{frame::Message, Info, ESP_NOW, MAX_FRAME};

esp_bootloader_esp_idf::esp_app_desc!();

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

/// ESP-NOW has no duty cycle; the budget is not a limit here.
const INFO: Info = Info {
    class: ESP_NOW,
    mtu: ESP_NOW_MAX_DATA_LEN_V1 as u16,
    budget: u32::MAX,
    cost: 100,
};

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default());
    esp_alloc::heap_allocator!(size: 72 * 1024);
    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

    // The chips with a USB controller of their own use it; the others
    // (ESP32-C2) talk through the USB serial bridge chip of the board on UART0.
    #[cfg(feature = "esp32c3")]
    let (dp, dm) = (peripherals.GPIO19, peripherals.GPIO18);
    #[cfg(feature = "esp32c6")]
    let (dp, dm) = (peripherals.GPIO13, peripherals.GPIO12);
    #[cfg(feature = "esp32c5")]
    let (dp, dm) = (peripherals.GPIO14, peripherals.GPIO13);
    #[cfg(feature = "esp32c61")]
    let (dp, dm) = (peripherals.GPIO13, peripherals.GPIO12);
    #[cfg(not(feature = "esp32c2"))]
    let mut usb =
        UsbSerialJtag::new(peripherals.USB_DEVICE, dp, dm, UsbConfig::default()).expect("usb");
    #[cfg(feature = "esp32c2")]
    let mut usb = Uart::new(
        peripherals.UART0,
        UartConfig::default().with_baudrate(115_200),
    )
    .expect("uart")
    .with_rx(peripherals.GPIO19)
    .with_tx(peripherals.GPIO20);
    let controller = WifiController::new(peripherals.WIFI, Default::default()).expect("wifi");
    let (_manager, mut sender, receiver) = controller.esp_now().split();

    let mut inbox: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 64];
    let mut region_set = false;
    loop {
        if let Ok(n) = usb.read_buffered(&mut chunk) {
            inbox.extend_from_slice(&chunk[..n]);
        }
        while let Some(end) = inbox.iter().position(|b| *b == 0) {
            let raw: Vec<u8> = inbox.drain(..=end).collect();
            match Message::decode(&raw[..end]) {
                Some(Message::Ask) => write(&mut usb, &Message::Info(INFO)),
                Some(Message::SetRegion(_)) => region_set = true,
                Some(Message::Send(data)) => {
                    if data.len() > usize::from(INFO.mtu) {
                        write(&mut usb, &Message::Refused(3));
                    } else if !region_set {
                        write(&mut usb, &Message::Refused(1));
                    } else if let Ok(waiter) = sender.send(&BROADCAST_ADDRESS, &data) {
                        let _ = waiter.wait();
                    }
                }
                _ => {}
            }
        }
        // A garbage stream without a delimiter must not grow without bound.
        if inbox.len() > 4 * MAX_FRAME {
            inbox.clear();
        }
        while let Some(heard) = receiver.receive() {
            let data = heard.data();
            if !data.is_empty() && data.len() <= MAX_FRAME {
                let rssi = heard.info.rx_control.rssi.clamp(-128, 127) as i8;
                write(
                    &mut usb,
                    &Message::Recv {
                        rssi,
                        snr: 0,
                        data: data.to_vec(),
                    },
                );
            }
        }
        let until = Instant::now() + Duration::from_millis(1);
        while Instant::now() < until {}
    }
}

#[cfg(not(feature = "esp32c2"))]
type Port<'d> = UsbSerialJtag<'d, esp_hal::Blocking>;
#[cfg(feature = "esp32c2")]
type Port<'d> = Uart<'d, esp_hal::Blocking>;

fn write(usb: &mut Port<'_>, message: &Message) {
    let bytes = message.encode();
    let mut sent = 0;
    while sent < bytes.len() {
        match usb.write(&bytes[sent..]) {
            Ok(n) => sent += n,
            Err(_) => return,
        }
    }
    let _ = usb.flush();
}
