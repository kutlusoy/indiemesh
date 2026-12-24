#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = im_core::trust::Invitation::decode(data);
    let _ = im_core::trust::Introduction::decode(data);
    let _ = im_core::trust::Revocation::decode(data);
});
