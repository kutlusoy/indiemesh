use im_core::identity::PEER_ID_LEN;
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    slice,
};
use zeroize::Zeroizing;

const INVALID: i32 = -1;
const INTERNAL: i32 = -7;

/// # Safety
/// Both pointers must reference valid, disjoint buffers of the indicated lengths.
#[no_mangle]
pub unsafe extern "C" fn im_mobile_peer_id(
    seed: *const u8,
    seed_len: usize,
    output: *mut u8,
    output_len: usize,
) -> i32 {
    if seed.is_null() || output.is_null() || seed_len != 32 || output_len != PEER_ID_LEN {
        return INVALID;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let seed = Zeroizing::new(
            <[u8; 32]>::try_from(unsafe { slice::from_raw_parts(seed, seed_len) }).unwrap(),
        );
        let output = unsafe { slice::from_raw_parts_mut(output, output_len) };
        output.fill(0);
        match crate::peer_id(&seed) {
            Ok(id) => {
                output.copy_from_slice(&id);
                0
            }
            Err(_) => -2,
        }
    }))
    .unwrap_or(INTERNAL)
}

/// The key that seals the identity (32 octets, held by the host). Call it
/// before `im_simple_open` and `im_simple_restore`. Returns 0 or -1.
///
/// # Safety
/// `key` must reference 32 valid octets.
#[no_mangle]
pub unsafe extern "C" fn im_simple_set_key(key: *const u8, key_len: usize) -> i32 {
    if key.is_null() || key_len != 32 {
        return INVALID;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let key = Zeroizing::new(
            <[u8; 32]>::try_from(unsafe { slice::from_raw_parts(key, key_len) }).unwrap(),
        );
        crate::simple::set_key(*key);
        0
    }))
    .unwrap_or(INTERNAL)
}

/// The simple mode (IM-Clients: android step 2). Returns 0, or -1 for bad arguments,
/// -2 when the node is not open (or is already open for `open`), -3 when it
/// could not start.
///
/// # Safety
/// Both pointers must reference valid buffers of the indicated lengths.
#[no_mangle]
pub unsafe extern "C" fn im_simple_open(
    dir: *const u8,
    dir_len: usize,
    locale: *const u8,
    locale_len: usize,
) -> i32 {
    if dir.is_null() || locale.is_null() || dir_len == 0 || dir_len > 4096 || locale_len > 64 {
        return INVALID;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let dir = unsafe { slice::from_raw_parts(dir, dir_len) };
        let locale = unsafe { slice::from_raw_parts(locale, locale_len) };
        let (Ok(dir), Ok(locale)) = (std::str::from_utf8(dir), std::str::from_utf8(locale)) else {
            return INVALID;
        };
        match crate::simple::open(std::path::Path::new(dir), locale) {
            Ok(()) => 0,
            Err(crate::simple::Error::AlreadyOpen | crate::simple::Error::NotOpen) => -2,
            Err(_) => -3,
        }
    }))
    .unwrap_or(INTERNAL)
}

/// One request line (`command TAB argument ...`, no line end). On success
/// the answer is written to `output` and its length is returned; -1 bad
/// arguments, -2 not open, -3 refused, -4 the answer does not fit.
///
/// # Safety
/// Both pointers must reference valid, disjoint buffers of the indicated lengths.
#[no_mangle]
pub unsafe extern "C" fn im_simple_request(
    line: *const u8,
    line_len: usize,
    output: *mut u8,
    output_len: usize,
) -> i32 {
    if line.is_null() || output.is_null() || line_len == 0 || line_len > 8192 || output_len == 0 {
        return INVALID;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let line = unsafe { slice::from_raw_parts(line, line_len) };
        let output = unsafe { slice::from_raw_parts_mut(output, output_len) };
        output.fill(0);
        let Ok(line) = std::str::from_utf8(line) else {
            return INVALID;
        };
        match crate::simple::request(line) {
            Ok(answer) if answer.len() <= output.len() && answer.len() <= i32::MAX as usize => {
                output[..answer.len()].copy_from_slice(answer.as_bytes());
                answer.len() as i32
            }
            Ok(_) => -4,
            Err(crate::simple::Error::NotOpen) => -2,
            Err(_) => -3,
        }
    }))
    .unwrap_or(INTERNAL)
}

/// Reads a QR code from a grey camera image (one octet per pixel, row after
/// row). Writes the text to `output` and returns its length; 0 when there is
/// no readable code; -1 bad arguments, -4 the text does not fit.
///
/// # Safety
/// Both pointers must reference valid, disjoint buffers of the indicated sizes
/// (`luma`: `width * height` octets).
#[no_mangle]
pub unsafe extern "C" fn im_qr_decode(
    luma: *const u8,
    width: usize,
    height: usize,
    output: *mut u8,
    output_len: usize,
) -> i32 {
    let Some(pixels) = width.checked_mul(height) else {
        return INVALID;
    };
    if luma.is_null() || output.is_null() || pixels == 0 || pixels > 4_000_000 || output_len == 0 {
        return INVALID;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let luma = unsafe { slice::from_raw_parts(luma, pixels) };
        let output = unsafe { slice::from_raw_parts_mut(output, output_len) };
        match im_simple::qr::decode(width, height, luma) {
            None => 0,
            Some(text) if text.len() <= output.len() => {
                output[..text.len()].copy_from_slice(text.as_bytes());
                text.len() as i32
            }
            Some(_) => -4,
        }
    }))
    .unwrap_or(INTERNAL)
}

/// Restores an account from a recovery code into the data folder, before the
/// node is opened. Writes a note line (as for requests) and returns its
/// length; -1 bad arguments, -2 the node is open, -3 failed, -4 too small.
///
/// # Safety
/// All pointers must reference valid buffers of the indicated lengths;
/// `output` is disjoint from the others.
#[no_mangle]
pub unsafe extern "C" fn im_simple_restore(
    dir: *const u8,
    dir_len: usize,
    code: *const u8,
    code_len: usize,
    output: *mut u8,
    output_len: usize,
) -> i32 {
    if dir.is_null()
        || code.is_null()
        || output.is_null()
        || dir_len == 0
        || dir_len > 4096
        || code_len == 0
        || code_len > 8192
        || output_len == 0
    {
        return INVALID;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let dir = unsafe { slice::from_raw_parts(dir, dir_len) };
        let code = Zeroizing::new(unsafe { slice::from_raw_parts(code, code_len) }.to_vec());
        let output = unsafe { slice::from_raw_parts_mut(output, output_len) };
        output.fill(0);
        let (Ok(dir), Ok(code)) = (std::str::from_utf8(dir), std::str::from_utf8(&code)) else {
            return INVALID;
        };
        match crate::simple::restore(std::path::Path::new(dir), code) {
            Ok(answer) if answer.len() <= output.len() => {
                output[..answer.len()].copy_from_slice(answer.as_bytes());
                answer.len() as i32
            }
            Ok(_) => -4,
            Err(crate::simple::Error::AlreadyOpen) => -2,
            Err(_) => -3,
        }
    }))
    .unwrap_or(INTERNAL)
}

/// Lets the node work for `millis` (at most 1000). 0, or -2 when not open.
#[no_mangle]
pub extern "C" fn im_simple_tick(millis: u32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        match crate::simple::tick(std::time::Duration::from_millis(u64::from(
            millis.min(1000),
        ))) {
            Ok(()) => 0,
            Err(_) => -2,
        }
    }))
    .unwrap_or(INTERNAL)
}

/// A BLE GATT connection came up with `mtu` octets of payload. Its number (above 0), -2 when the
/// node is not open, -3 when too many connections are open.
#[no_mangle]
pub extern "C" fn im_ble_open(mtu: u32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        match crate::simple::ble_open(u16::try_from(mtu).unwrap_or(u16::MAX)) {
            Ok(id) => i32::try_from(id).unwrap_or(-3),
            Err(crate::simple::Error::NotOpen) => -2,
            Err(_) => -3,
        }
    }))
    .unwrap_or(INTERNAL)
}

/// A frame arrived on connection `id`: 0, or -5 when it was dropped.
///
/// # Safety
/// `frame` points to `len` readable octets.
#[no_mangle]
pub unsafe extern "C" fn im_ble_push(id: i32, frame: *const u8, len: usize) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if frame.is_null() || len == 0 || len > 512 || id < 1 {
            return INVALID;
        }
        let frame = unsafe { std::slice::from_raw_parts(frame, len) };
        if crate::simple::ble_push(id as u32, frame) {
            0
        } else {
            -5
        }
    }))
    .unwrap_or(INTERNAL)
}

/// The next frame to send on connection `id`: its length, 0 when none waits, -2 when the
/// connection is unknown.
///
/// # Safety
/// `output` points to `output_len` writable octets.
#[no_mangle]
pub unsafe extern "C" fn im_ble_pull(id: i32, output: *mut u8, output_len: usize) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if output.is_null() || output_len == 0 || id < 1 {
            return INVALID;
        }
        match crate::simple::ble_pull(id as u32) {
            None => -2,
            Some(frame) if frame.len() > output_len => -4,
            Some(frame) => {
                let output = unsafe { std::slice::from_raw_parts_mut(output, output_len) };
                output[..frame.len()].copy_from_slice(&frame);
                frame.len() as i32
            }
        }
    }))
    .unwrap_or(INTERNAL)
}

#[no_mangle]
pub extern "C" fn im_ble_close(id: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if id >= 1 {
            crate::simple::ble_close(id as u32);
        }
        0
    }))
    .unwrap_or(INTERNAL)
}

/// A stream of a direct IP carrier. The node owns `fd` from here on. 0, -2 when the node is not
/// open, -3 when the handshake failed.
#[no_mangle]
pub extern "C" fn im_direct_attach(fd: i32, initiator: u8) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        #[cfg(unix)]
        {
            match crate::simple::direct_attach(fd, initiator != 0) {
                Ok(()) => 0,
                Err(crate::simple::Error::NotOpen) => -2,
                Err(_) => -3,
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (fd, initiator);
            -3
        }
    }))
    .unwrap_or(INTERNAL)
}

#[no_mangle]
pub extern "C" fn im_simple_close() -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        crate::simple::close();
        0
    }))
    .unwrap_or(INTERNAL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_simple_functions_check_their_arguments_and_answer() {
        let _turn = crate::simple::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        unsafe {
            let mut out = [0u8; 256];
            assert_eq!(
                im_qr_decode(std::ptr::null(), 30, 30, out.as_mut_ptr(), 256),
                INVALID
            );
            assert_eq!(
                im_qr_decode(out.as_ptr(), 0, 30, out.as_mut_ptr(), 256),
                INVALID
            );
            assert_eq!(
                im_qr_decode(out.as_ptr(), usize::MAX, 2, out.as_mut_ptr(), 256),
                INVALID
            );
            let blank = [255u8; 900];
            assert_eq!(
                im_qr_decode(blank.as_ptr(), 30, 30, out.as_mut_ptr(), 256),
                0
            );
            assert_eq!(im_simple_set_key(std::ptr::null(), 32), INVALID);
            assert_eq!(im_simple_set_key(out.as_ptr(), 31), INVALID);
            assert_eq!(
                im_simple_open(std::ptr::null(), 1, b"en".as_ptr(), 2),
                INVALID
            );
            assert_eq!(
                im_simple_request(b"version".as_ptr(), 7, out.as_mut_ptr(), out.len()),
                -2
            );
            assert_eq!(im_simple_tick(1), -2);
            assert_eq!(im_ble_open(20), -2);
            assert_eq!(im_ble_push(0, out.as_ptr(), 1), INVALID);
            assert_eq!(im_ble_pull(9, out.as_mut_ptr(), 8), -2);
            assert_eq!(im_direct_attach(-1, 1), -3);
            let dir = std::env::temp_dir().join(format!("im-ffi-simple-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let d = dir.to_str().unwrap().as_bytes();
            assert_eq!(im_simple_open(d.as_ptr(), d.len(), b"de".as_ptr(), 2), 0);
            assert_eq!(im_simple_open(d.as_ptr(), d.len(), b"de".as_ptr(), 2), -2);
            let n = im_simple_request(b"version".as_ptr(), 7, out.as_mut_ptr(), out.len());
            assert!(n > 3 && out.starts_with(b"ok\t"));
            assert_eq!(
                im_simple_request(b"home".as_ptr(), 4, out.as_mut_ptr(), 4),
                -4
            );
            assert_eq!(
                im_simple_request([0xffu8, 0xfe].as_ptr(), 2, out.as_mut_ptr(), out.len()),
                INVALID
            );
            assert_eq!(im_simple_tick(2), 0);
            let id = im_ble_open(23);
            assert!(id > 0);
            assert_eq!(im_ble_push(id, b"x".as_ptr(), 1), 0);
            assert_eq!(im_ble_push(id, [0u8; 40].as_ptr(), 40), -5);
            // The node sends its first beacon on the next turns.
            let mut frame = [0u8; 64];
            let mut got = 0;
            for _ in 0..40 {
                assert_eq!(im_simple_tick(10), 0);
                got = im_ble_pull(id, frame.as_mut_ptr(), frame.len());
                if got > 0 {
                    break;
                }
            }
            assert!((1..=23).contains(&got), "{got}");
            assert_eq!(im_ble_close(id), 0);
            assert_eq!(im_ble_pull(id, frame.as_mut_ptr(), 8), -2);
            assert_eq!(im_direct_attach(-1, 1), -3);
            let bad = b"not a code";
            assert_eq!(
                im_simple_restore(
                    d.as_ptr(),
                    d.len(),
                    bad.as_ptr(),
                    bad.len(),
                    out.as_mut_ptr(),
                    out.len()
                ),
                -2
            );
            assert_eq!(im_simple_close(), 0);
            assert_eq!(im_simple_tick(1), -2);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
