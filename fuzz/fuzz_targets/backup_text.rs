#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = im_backup::code::decode(data);
    let _ = im_backup::shares::Share::decode(data);
});
