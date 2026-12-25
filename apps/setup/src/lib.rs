#![deny(unsafe_code)]
//! Explicit current-user Manager-only setup. It cannot install a GTA modification.
#[cfg(windows)]
pub mod backend;
#[cfg(all(windows, test))]
#[path = "../build_release.rs"]
mod build_release;
pub mod bundle;
#[cfg(windows)]
pub mod game_bundle;
#[cfg(all(windows, feature = "native-ui"))]
pub mod ui;
