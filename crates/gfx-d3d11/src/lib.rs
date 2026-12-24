//! Native rendering helpers for a context that the caller legitimately owns.
//! No adapter discovery, game access or host state mutation occurs at startup.
#![forbid(unsafe_op_in_unsafe_fn)]

pub mod host_events;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod device_session;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod raster;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod color_target;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod post_state;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod transient_pool;
