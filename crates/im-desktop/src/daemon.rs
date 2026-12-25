//! The node's main loop, shared by `indiemesh run` and the Windows service.

use crate::{
    control::Control,
    model::App,
    net::{Net, DEFAULT_PORT},
    store::Store,
    text::Lang,
    VERSION,
};
use std::{
    io,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

/// Runs until `stop` is set or a `quit` request arrives.
pub fn run(dir: &Path, lang: Lang, stop: &AtomicBool, announce: bool) -> io::Result<()> {
    let mut app = App::open(Store::for_user(dir)?, lang)?;
    let mut control = Control::bind(dir)?;
    let mut net = Net::start(
        dir,
        &mut app,
        std::net::Ipv4Addr::UNSPECIFIED.into(),
        Some(DEFAULT_PORT),
    )?;
    // A program that an update put in place and that did not run well gives way to the old one.
    if net.trial_at_start() && announce {
        crate::update::restart();
    }
    if announce {
        let (tcp, udp) = net.ports();
        println!(
            "indiemesh {VERSION} running, address {}, TCP {tcp}, UDP {udp}",
            app.home().my_address
        );
    }
    while !control.quit_requested() && !stop.load(Ordering::Relaxed) {
        let events = app.tick(Duration::from_millis(20));
        net.step(&mut app);
        net.bridge(&mut app, &events);
        if !control.serve_once(&mut app, &mut net)? {
            std::thread::sleep(Duration::from_millis(20));
        }
        if net.take_restart() && announce {
            // Where nobody is at hand the new program takes over by itself.
            crate::update::restart();
        }
    }
    Ok(())
}
