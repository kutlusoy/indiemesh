#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = im_core::address::Address::decode(data);
    let _ = im_core::address::parse_host(data);
    let _ = im_core::identity::PeerId::decode(data);
});
