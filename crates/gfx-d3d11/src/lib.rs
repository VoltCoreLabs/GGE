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
mod hazards;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod post_state;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod pass_state;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod resources;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod overlay_renderer;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod transient_pool;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod graph_executor;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod graph_scratch;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod graph_retained;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod graph_storage;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod owned_lifecycle;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod owned_color_bridge;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod shader_abi;
