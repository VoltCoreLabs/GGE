//! Read-only installation discovery and preflight evidence. Supplied-byte parsers
//! remain pure; Windows adapters inspect fixed local sources and selected paths.
//! Transactional generation engine is gated by reviewed authority; production
//! commercial build and trusted signing key are not yet available. No game launch.
#![deny(unsafe_code)]
pub mod discovery;
pub mod embedded;
#[cfg(windows)]
pub mod inspect;
#[cfg(windows)]
pub mod native;
pub mod package;
pub mod preflight;
#[cfg(any(windows, test))]
mod release_manifest;
#[cfg(windows)]
pub mod transaction;
