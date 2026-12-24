//! Read-only installation discovery and preflight evidence. Supplied-byte parsers
//! remain pure; Windows adapters inspect fixed local sources and selected paths.
//! No installation, repair, launch, file writes, or game/runtime authorization.
#![deny(unsafe_code)]
pub mod discovery;
#[cfg(windows)]
pub mod inspect;
#[cfg(windows)]
pub mod native;
pub mod package;
pub mod preflight;
