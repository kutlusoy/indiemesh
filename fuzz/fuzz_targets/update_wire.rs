#![no_main]
use im_update::{
    announce::Announcement,
    manifest_of,
    fetch::{serve_stored, Client, Get, Reply},
    Policy, ESP32C3,
};
use libfuzzer_sys::fuzz_target;

// What a neighbour can send to a device that updates: manifests, announcements, questions and
// answers of the transport, and the records a board keeps in its flash.
fuzz_target!(|data: &[u8]| {
    let _ = manifest_of(data);
    let _ = Announcement::decode(data);
    let _ = im_relay::kept::decode(data);
    let _ = im_relay::config::Record::decode(data);
    if let Some(get) = Get::decode(data) {
        let mut read = |_: u32, out: &mut [u8]| {
            out.fill(7);
            true
        };
        let _ = serve_stored(data, &get, &mut read);
    }
    // Answers that do not belong to the question are refused, never trusted.
    let secret = [1u8; 32];
    let policy = Policy {
        auto_update: true,
        version: 1,
        min_version: 0,
        target: ESP32C3,
        board: 0,
        slot_size: 1 << 20,
        secret: Some(&secret),
    };
    let mut client = Client::new(policy, [1u8; 32]);
    if let Some(reply) = Reply::decode(data) {
        if let Some(get) = client.request() {
            let _ = client.on_reply(&get, &reply);
        }
        for get in client.window(6) {
            let _ = client.on_reply(&get, &reply);
        }
    }
    let _ = Client::resume_list(policy, data);
});
