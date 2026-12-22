//! The simple mode of IM-0044 without any window or operating system glue,
//! shared by the desktop app (IM-0047) and the Android app (IM-0049): `text`
//! is the catalogue, `store` the files and the identity, `model` the screens
//! as a state machine over `im_app::easy::Easy`, `command` the one line
//! commands of IM-0048.

pub mod command;
pub mod model;
pub mod store;
pub mod text;
pub mod vault;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
