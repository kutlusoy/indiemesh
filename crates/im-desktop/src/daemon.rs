//! The node's main loop, shared by `indiemesh run` and the Windows service.

use crate::{control::Control, model::App, store::Store, text::Lang, VERSION};
use std::{
    io,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

/// Runs until `stop` is set or a `quit` request arrives.
pub fn run(dir: &Path, lang: Lang, stop: &AtomicBool, announce: bool) -> io::Result<()> {
    let mut app = App::open(Store::open(dir)?, lang)?;
    let mut control = Control::bind(dir)?;
    if announce {
        println!(
            "indiemesh {VERSION} running, address {}",
            app.home().my_address
        );
    }
    while !control.quit_requested() && !stop.load(Ordering::Relaxed) {
        app.tick(Duration::from_millis(20));
        if !control.serve_once(&mut app)? {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    Ok(())
}
