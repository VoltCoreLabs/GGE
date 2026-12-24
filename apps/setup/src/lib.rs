#![deny(unsafe_code)]
//! Explicit current-user Manager-only setup. It cannot install a GTA modification.
#[cfg(windows)]
pub mod backend;
pub mod bundle;
#[cfg(all(windows, feature = "native-ui"))]
pub mod ui;
