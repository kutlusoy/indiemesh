//! The simple mode of clients/simple-mode without any window or operating system glue,
//! shared by the desktop app (clients/desktop) and the Android app (clients/android): `text`
//! is the catalogue, `store` the files and the identity, `model` the screens
//! as a state machine over `im_app::easy::Easy`, `command` the one line
//! commands of clients/control-channel.

pub mod command;
pub mod model;
pub mod store;
pub mod text;
pub mod vault;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
