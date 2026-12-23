//! The simple mode of IM-Clients: simple mode without any window or operating system glue,
//! shared by the desktop app (IM-Clients: desktop) and the Android app (IM-Clients: android): `text`
//! is the catalogue, `store` the files and the identity, `model` the screens
//! as a state machine over `im_app::easy::Easy`, `command` the one line
//! commands of IM-Clients: control channel.

pub mod command;
pub mod model;
pub mod qr;
pub mod store;
pub mod text;
pub mod vault;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
