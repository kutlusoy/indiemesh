#![no_main]
use im_core::identity::IdentityKey;
use im_session::EntropyError;
use libfuzzer_sys::fuzz_target;

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

fuzz_target!(|data: &[u8]| {
    let key = IdentityKey::from_seed(&[7; 32]).unwrap();
    let _ = im_session::sealed::open(&key, data, entropy);
    let _ = im_session::compact::accept(&key, entropy, data, |_| None);
    let _ = im_session::open::cookie::parse_retry(data);
});
