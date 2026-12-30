//! A log file beside the program (`indiemesh-flasher.log`): what the flashing library does, with
//! the time, so that a stop at some step can be found afterwards. It holds no secrets: the
//! library logs commands and sizes, never the data written.

use log::{LevelFilter, Log, Metadata, Record};
use std::io::Write;
use std::sync::Mutex;
use std::time::Instant;

struct File {
    out: Mutex<std::fs::File>,
    start: Instant,
}

impl Log for File {
    fn enabled(&self, _: &Metadata) -> bool {
        true
    }
    fn log(&self, r: &Record) {
        if let Ok(mut out) = self.out.lock() {
            let t = self.start.elapsed();
            let _ = writeln!(
                out,
                "{:8.3} {:5} {}: {}",
                t.as_secs_f64(),
                r.level(),
                r.target(),
                r.args()
            );
        }
    }
    fn flush(&self) {
        if let Ok(mut out) = self.out.lock() {
            let _ = out.flush();
        }
    }
}

pub fn path() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("indiemesh-flasher.log")))
        .unwrap_or_else(|| std::path::PathBuf::from("indiemesh-flasher.log"))
}

/// Starts the log; a folder that cannot be written to just means no log.
pub fn start() {
    let Ok(file) = std::fs::File::create(path()) else {
        return;
    };
    let log = Box::leak(Box::new(File {
        out: Mutex::new(file),
        start: Instant::now(),
    }));
    if log::set_logger(log).is_ok() {
        log::set_max_level(LevelFilter::Debug);
    }
}
