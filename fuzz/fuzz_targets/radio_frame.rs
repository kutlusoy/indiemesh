#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = im_radio::frame::Message::decode(data);
    let _ = im_radio::frame::cobs_decode(data);
    let _ = im_discovery::beacon::Beacon::decode(data);
});
