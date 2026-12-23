//! Pure discovery evidence. The caller supplies bytes and independently observed folder
//! metadata. This crate cannot enumerate folders, open executables or authorize writes.
#![forbid(unsafe_code)]
pub mod discovery;
