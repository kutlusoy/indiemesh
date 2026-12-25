//! The desktop apps for Windows and Linux (IM-Clients: desktop): the part that has no
//! window. The catalogue, the files and the screens as a state machine come
//! from `im-simple`, which the Android app uses as well.

pub mod cli;
pub mod control;
pub mod daemon;
pub mod net;
pub mod radio;
#[cfg(not(windows))]
pub mod service;
pub mod services;
pub mod update;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
#[cfg(windows)]
pub mod winservice;

pub use im_simple::{model, store, text, vault};
