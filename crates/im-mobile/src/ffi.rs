use crate::host::{self, Endpoint, Error, MAX_MESSAGE};
use crate::policy::{Observation, Transport};
use crate::supervisor::{Command, Error as SupervisorError, Supervisor, TcpError};
use crate::tcp::{PathId, MAX_TCP_PATHS};
use im_core::identity::PEER_ID_LEN;
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    slice,
};
use zeroize::Zeroizing;

const INVALID: i32 = -1;
const INTERNAL: i32 = -7;
const QUALITY_FIELDS: usize = 10;

fn code(error: Error) -> i32 {
    match error {
        Error::InvalidInput => INVALID,
        Error::Identity => -2,
        Error::Network => -3,
        Error::Handshake => -4,
        Error::Delivery => -5,
        Error::Timeout => -6,
    }
}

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

/// # Safety
/// All non-null pointers must reference valid buffers of the indicated lengths.
/// The output buffer must not overlap any input. The addresses contain four octets each.
#[no_mangle]
pub unsafe extern "C" fn im_mobile_exchange(
    seed: *const u8,
    seed_len: usize,
    peer: *const u8,
    peer_len: usize,
    local_address: *const u8,
    remote_address: *const u8,
    local_port: u16,
    remote_port: u16,
    role: u32,
    message: *const u8,
    message_len: usize,
    output: *mut u8,
    output_len: usize,
) -> i32 {
    if seed.is_null()
        || peer.is_null()
        || local_address.is_null()
        || remote_address.is_null()
        || message.is_null()
        || output.is_null()
        || seed_len != 32
        || peer_len != PEER_ID_LEN
        || message_len > MAX_MESSAGE
        || output_len != MAX_MESSAGE
        || role > 1
        || (role == 0 && message_len == 0)
        || (role == 1 && message_len != 0)
    {
        return INVALID;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        let seed = Zeroizing::new(
            <[u8; 32]>::try_from(unsafe { slice::from_raw_parts(seed, seed_len) }).unwrap(),
        );
        let peer = <&[u8; PEER_ID_LEN]>::try_from(unsafe { slice::from_raw_parts(peer, peer_len) })
            .unwrap();
        let local = Endpoint {
            address: unsafe { slice::from_raw_parts(local_address, 4) }
                .try_into()
                .unwrap(),
            port: local_port,
        };
        let remote = Endpoint {
            address: unsafe { slice::from_raw_parts(remote_address, 4) }
                .try_into()
                .unwrap(),
            port: remote_port,
        };
        let output = unsafe { slice::from_raw_parts_mut(output, output_len) };
        output.fill(0);
        if role == 0 {
            let message = unsafe { slice::from_raw_parts(message, message_len) };
            host::send(&seed, peer, local, remote, message)
                .map(|_| 0)
                .unwrap_or_else(code)
        } else {
            host::receive(&seed, peer, local, remote, output)
                .map(|n| n as i32)
                .unwrap_or_else(code)
        }
    }))
    .unwrap_or(INTERNAL);
    if result < 0 {
        unsafe { slice::from_raw_parts_mut(output, output_len) }.fill(0);
    }
    result
}

static SERVICE: Supervisor = Supervisor::with_device_policy();
const UNAVAILABLE: i32 = -8;

#[no_mangle]
pub extern "C" fn im_mobile_service_state() -> i32 {
    SERVICE
        .state()
        .map(|state| state as i32)
        .unwrap_or(INTERNAL)
}

#[no_mangle]
pub extern "C" fn im_mobile_service_command(command: u32) -> i32 {
    let command = match command {
        0 => Command::Start,
        1 => Command::Pause,
        2 => Command::Resume,
        3 => Command::Stop,
        _ => return INVALID,
    };
    SERVICE
        .command(command)
        .map(|state| state as i32)
        .unwrap_or(UNAVAILABLE)
}

#[no_mangle]
pub extern "C" fn im_mobile_service_observe(
    battery: i32,
    thermal: i32,
    transport: u32,
    flags: u32,
) -> i32 {
    let transport = match transport {
        1 => Transport::Wifi,
        2 => Transport::Ethernet,
        3 => Transport::Cellular,
        4 => Transport::Other,
        _ => Transport::Unknown,
    };
    let observation = Observation {
        battery_percent: u8::try_from(battery).ok().filter(|value| *value <= 100),
        thermal: u8::try_from(thermal).ok().filter(|value| *value <= 6),
        transport: if flags & !63 == 0 {
            transport
        } else {
            Transport::Unknown
        },
        charging: flags & 1 != 0,
        foreground: flags & 2 != 0,
        metered: flags & 4 != 0,
        roaming: flags & 8 != 0,
        power_save: flags & 16 != 0,
        data_saver: flags & 32 != 0,
    };
    SERVICE
        .observe(observation)
        .map(|reason| reason as i32)
        .unwrap_or(INTERNAL)
}

#[no_mangle]
pub extern "C" fn im_mobile_service_policy_reason() -> i32 {
    SERVICE
        .policy_reason()
        .map(|reason| reason as i32)
        .unwrap_or(INTERNAL)
}

/// # Safety
/// The same buffer requirements as im_mobile_exchange apply.
#[no_mangle]
pub unsafe extern "C" fn im_mobile_service_exchange(
    seed: *const u8,
    seed_len: usize,
    peer: *const u8,
    peer_len: usize,
    local_address: *const u8,
    remote_address: *const u8,
    local_port: u16,
    remote_port: u16,
    role: u32,
    message: *const u8,
    message_len: usize,
    output: *mut u8,
    output_len: usize,
) -> i32 {
    let _operation = match SERVICE.begin() {
        Ok(operation) => operation,
        Err(error) => {
            if !output.is_null() && output_len == MAX_MESSAGE {
                unsafe { slice::from_raw_parts_mut(output, output_len) }.fill(0);
            }
            return match error {
                SupervisorError::PolicyBlocked(_) => -9,
                _ => UNAVAILABLE,
            };
        }
    };
    unsafe {
        im_mobile_exchange(
            seed,
            seed_len,
            peer,
            peer_len,
            local_address,
            remote_address,
            local_port,
            remote_port,
            role,
            message,
            message_len,
            output,
            output_len,
        )
    }
}

fn tcp_code(error: TcpError) -> i32 {
    match error {
        TcpError::Supervisor(SupervisorError::PolicyBlocked(_)) => -9,
        TcpError::Supervisor(_) => UNAVAILABLE,
        TcpError::Transport(error) => code(error),
        TcpError::Missing => -10,
        TcpError::Capacity => -11,
        TcpError::Binding => -12,
        TcpError::IdExhausted => -13,
    }
}

/// # Safety
/// fd must be an owned, connected TCP socket descriptor. Ownership transfers
/// even on rejection. Buffer inputs must be valid and disjoint.
#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn im_mobile_tcp_open_owned(
    fd: i32,
    seed: *const u8,
    seed_len: usize,
    peer: *const u8,
    peer_len: usize,
    responder: u32,
) -> i32 {
    let result = unsafe { tcp_open_owned(fd, seed, seed_len, peer, peer_len, responder, false) };
    i32::try_from(result).unwrap_or(INTERNAL)
}

/// # Safety
/// The same ownership and buffer requirements as im_mobile_tcp_open_owned apply.
#[cfg(unix)]
#[no_mangle]
pub unsafe extern "C" fn im_mobile_tcp_attach_owned(
    fd: i32,
    seed: *const u8,
    seed_len: usize,
    peer: *const u8,
    peer_len: usize,
    responder: u32,
) -> i64 {
    unsafe { tcp_open_owned(fd, seed, seed_len, peer, peer_len, responder, true) }
}

#[cfg(unix)]
unsafe fn tcp_open_owned(
    fd: i32,
    seed: *const u8,
    seed_len: usize,
    peer: *const u8,
    peer_len: usize,
    responder: u32,
    attach: bool,
) -> i64 {
    use std::{net::TcpStream, os::fd::FromRawFd};

    if fd < 0 {
        return i64::from(INVALID);
    }
    let stream = unsafe { TcpStream::from_raw_fd(fd) };
    if seed.is_null()
        || peer.is_null()
        || seed_len != 32
        || peer_len != PEER_ID_LEN
        || responder > 1
    {
        return i64::from(INVALID);
    }
    catch_unwind(AssertUnwindSafe(|| {
        let seed = Zeroizing::new(
            <[u8; 32]>::try_from(unsafe { slice::from_raw_parts(seed, seed_len) }).unwrap(),
        );
        let peer = <&[u8; PEER_ID_LEN]>::try_from(unsafe { slice::from_raw_parts(peer, peer_len) })
            .unwrap();
        if attach {
            SERVICE
                .attach_tcp(stream, &seed, peer, responder == 1)
                .map(|id| i64::try_from(id.0).unwrap_or(i64::from(INTERNAL)))
                .unwrap_or_else(|error| i64::from(tcp_code(error)))
        } else {
            SERVICE
                .open_tcp(stream, &seed, peer, responder == 1)
                .map(|()| 0)
                .unwrap_or_else(|error| i64::from(tcp_code(error)))
        }
    }))
    .unwrap_or(i64::from(INTERNAL))
}

#[no_mangle]
pub extern "C" fn im_mobile_tcp_connected() -> i32 {
    SERVICE.tcp_connected().map(i32::from).unwrap_or(INTERNAL)
}

#[no_mangle]
pub extern "C" fn im_mobile_tcp_close() -> i32 {
    SERVICE.close_tcp().map(|()| 0).unwrap_or(INTERNAL)
}

/// # Safety
/// data must reference a readable buffer of len bytes.
#[no_mangle]
pub unsafe extern "C" fn im_mobile_tcp_send(data: *const u8, len: usize) -> i32 {
    if data.is_null() || len == 0 || len > crate::tcp::MAX_TCP_MESSAGE {
        return INVALID;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let data = unsafe { slice::from_raw_parts(data, len) };
        SERVICE.send_tcp(data).map(|()| 0).unwrap_or_else(tcp_code)
    }))
    .unwrap_or(INTERNAL)
}

/// # Safety
/// output must reference an exclusive writable buffer of len bytes.
#[no_mangle]
pub unsafe extern "C" fn im_mobile_tcp_receive(output: *mut u8, len: usize) -> i32 {
    if output.is_null() || len != MAX_MESSAGE {
        return INVALID;
    }
    let output = unsafe { slice::from_raw_parts_mut(output, len) };
    let result = catch_unwind(AssertUnwindSafe(|| {
        SERVICE
            .receive_tcp(output)
            .map(|n| n as i32)
            .unwrap_or_else(tcp_code)
    }))
    .unwrap_or(INTERNAL);
    if result < 0 {
        output.fill(0);
    }
    result
}

/// # Safety
/// paths must reference an exclusive writable array of MAX_TCP_PATHS i64 values.
#[no_mangle]
pub unsafe extern "C" fn im_mobile_tcp_paths(paths: *mut i64, len: usize) -> i32 {
    if paths.is_null() || len != MAX_TCP_PATHS {
        return INVALID;
    }
    let paths = unsafe { slice::from_raw_parts_mut(paths, len) };
    paths.fill(-1);
    let Ok(ids) = SERVICE.tcp_paths() else {
        return INTERNAL;
    };
    let mut count = 0;
    for (slot, id) in paths.iter_mut().zip(ids) {
        if let Some(id) = id {
            *slot = i64::try_from(id.0).unwrap_or(-1);
            count += 1;
        }
    }
    count
}

fn signed_counter(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn quality_row(path: crate::tcp::PathQuality) -> [i64; QUALITY_FIELDS] {
    let q = path.quality;
    [
        signed_counter(path.id.0),
        signed_counter(q.handshake_us),
        signed_counter(q.sent_records),
        signed_counter(q.received_records),
        signed_counter(q.sent_bytes),
        signed_counter(q.received_bytes),
        signed_counter(q.send_errors),
        signed_counter(q.receive_errors),
        signed_counter(q.idle_timeouts),
        q.recent_write_us_per_kib.map(signed_counter).unwrap_or(-1),
    ]
}

/// # Safety
/// output must reference MAX_TCP_PATHS * QUALITY_FIELDS exclusive writable i64 values.
#[no_mangle]
pub unsafe extern "C" fn im_mobile_tcp_quality(output: *mut i64, len: usize) -> i32 {
    if output.is_null() || len != MAX_TCP_PATHS * QUALITY_FIELDS {
        return INVALID;
    }
    let output = unsafe { slice::from_raw_parts_mut(output, len) };
    output.fill(-1);
    let result = catch_unwind(AssertUnwindSafe(|| {
        let Ok(paths) = SERVICE.tcp_quality() else {
            return INTERNAL;
        };
        let mut count = 0;
        let (rows, _) = output.as_chunks_mut::<QUALITY_FIELDS>();
        for (row, path) in rows.iter_mut().zip(paths) {
            if let Some(path) = path {
                if i64::try_from(path.id.0).is_err() {
                    return INTERNAL;
                }
                row.copy_from_slice(&quality_row(path));
                count += 1;
            }
        }
        count
    }))
    .unwrap_or(INTERNAL);
    if result < 0 {
        output.fill(-1);
    }
    result
}

#[no_mangle]
pub extern "C" fn im_mobile_tcp_close_path(id: i64) -> i32 {
    let Ok(id) = u64::try_from(id) else {
        return INVALID;
    };
    match SERVICE.close_tcp_path(PathId(id)) {
        Ok(true) => 0,
        Ok(false) => -10,
        Err(error) => tcp_code(TcpError::Supervisor(error)),
    }
}

/// # Safety
/// data must reference a readable buffer of len bytes.
#[no_mangle]
pub unsafe extern "C" fn im_mobile_tcp_send_on(id: i64, data: *const u8, len: usize) -> i32 {
    let Ok(id) = u64::try_from(id) else {
        return INVALID;
    };
    if data.is_null() || len == 0 || len > crate::tcp::MAX_TCP_MESSAGE {
        return INVALID;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let data = unsafe { slice::from_raw_parts(data, len) };
        SERVICE
            .send_tcp_on(PathId(id), data)
            .map(|()| 0)
            .unwrap_or_else(tcp_code)
    }))
    .unwrap_or(INTERNAL)
}

/// # Safety
/// data must reference a readable buffer of len bytes.
#[no_mangle]
pub unsafe extern "C" fn im_mobile_tcp_send_next(data: *const u8, len: usize) -> i64 {
    if data.is_null() || len == 0 || len > crate::tcp::MAX_TCP_MESSAGE {
        return i64::from(INVALID);
    }
    catch_unwind(AssertUnwindSafe(|| {
        let data = unsafe { slice::from_raw_parts(data, len) };
        SERVICE
            .send_tcp_next(data)
            .map(|id| i64::try_from(id.0).unwrap_or(i64::from(INTERNAL)))
            .unwrap_or_else(|error| i64::from(tcp_code(error)))
    }))
    .unwrap_or(i64::from(INTERNAL))
}

/// # Safety
/// data must reference a readable buffer of len bytes.
#[no_mangle]
pub unsafe extern "C" fn im_mobile_tcp_send_preferred(data: *const u8, len: usize) -> i64 {
    if data.is_null() || len == 0 || len > crate::tcp::MAX_TCP_MESSAGE {
        return i64::from(INVALID);
    }
    catch_unwind(AssertUnwindSafe(|| {
        let data = unsafe { slice::from_raw_parts(data, len) };
        SERVICE
            .send_tcp_preferred(data)
            .map(|id| i64::try_from(id.0).unwrap_or(i64::from(INTERNAL)))
            .unwrap_or_else(|error| i64::from(tcp_code(error)))
    }))
    .unwrap_or(i64::from(INTERNAL))
}

/// # Safety
/// output must reference an exclusive writable buffer of len bytes.
#[no_mangle]
pub unsafe extern "C" fn im_mobile_tcp_receive_on(id: i64, output: *mut u8, len: usize) -> i32 {
    if output.is_null() || len != MAX_MESSAGE {
        return INVALID;
    }
    let output = unsafe { slice::from_raw_parts_mut(output, len) };
    output.fill(0);
    let Ok(id) = u64::try_from(id) else {
        return INVALID;
    };
    let result = catch_unwind(AssertUnwindSafe(|| {
        SERVICE
            .receive_tcp_on(PathId(id), output)
            .map(|n| n as i32)
            .unwrap_or_else(tcp_code)
    }))
    .unwrap_or(INTERNAL);
    if result < 0 {
        output.fill(0);
    }
    result
}

/// The simple mode (IM-0049 step 2). Returns 0, or -1 for bad arguments,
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
    use crate::{quality::Quality, tcp::PathQuality};

    #[test]
    fn quality_row_preserves_fields_and_saturates_signed_counters() {
        let path = PathQuality {
            id: PathId(7),
            quality: Quality {
                handshake_us: 1,
                sent_records: 2,
                received_records: 3,
                sent_bytes: u64::MAX,
                received_bytes: 5,
                send_errors: 6,
                receive_errors: 7,
                idle_timeouts: 8,
                recent_write_us_per_kib: None,
            },
        };
        let expected = [7, 1, 2, 3, i64::MAX, 5, 6, 7, 8, -1];
        assert_eq!(quality_row(path), expected);
        let mut path = path;
        path.quality.recent_write_us_per_kib = Some(42);
        assert_eq!(quality_row(path)[9], 42);
    }

    #[test]
    fn the_simple_functions_check_their_arguments_and_answer() {
        let _turn = crate::simple::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        unsafe {
            let mut out = [0u8; 256];
            assert_eq!(
                im_simple_open(std::ptr::null(), 1, b"en".as_ptr(), 2),
                INVALID
            );
            assert_eq!(
                im_simple_request(b"version".as_ptr(), 7, out.as_mut_ptr(), out.len()),
                -2
            );
            assert_eq!(im_simple_tick(1), -2);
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
