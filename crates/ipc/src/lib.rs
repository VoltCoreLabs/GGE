//! Owned-lab configuration protocol and bounded local transport. Not a game adapter,
//! remote command service, installer, loader or performance measurement.
#![deny(unsafe_code)]
pub mod diagnostics;
pub mod protocol;
pub mod runtime;
#[cfg(windows)]
pub mod transport;
