#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = im_app::book::Payload::decode(data);
    let _ = im_app::names::NameClaim::decode(data);
    let _ = im_app::file::decode_offer(data);
    let _ = im_app::file::decode_room_offer(data);
    let _ = im_app::file::decode_reply(data);
    let _ = im_app::file::parse_id(core::str::from_utf8(data).unwrap_or(""));
    if let Ok(text) = core::str::from_utf8(data) {
        let _ = im_app::room::Invite::parse(text);
        let _ = im_app::names::parse_short(text);
    }
});
