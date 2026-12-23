//! Pure discovery and preflight evidence. The caller supplies bytes and independently
//! observed metadata. This crate cannot enumerate folders, open executables or write.
#![forbid(unsafe_code)]
pub mod discovery;
pub mod preflight;
