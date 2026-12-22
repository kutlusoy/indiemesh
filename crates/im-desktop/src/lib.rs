//! The desktop apps for Windows and Linux (IM-0047): the part that has no
//! window. `text` is the catalogue, `store` the files, `model` the screens of
//! IM-0044 as a state machine over `im_app::easy::Easy`.

pub mod cli;
pub mod control;
pub mod daemon;
pub mod model;
pub mod nearby;
pub mod net;
#[cfg(not(windows))]
pub mod service;
pub mod store;
pub mod text;
pub mod vault;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
#[cfg(windows)]
pub mod winservice;
