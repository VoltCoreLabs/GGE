//! Reusable support for GGE's explicitly owned standalone rendering lab.
//! No game discovery, attachment, runtime capability or effect application API.

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub mod owned_effect_intent;

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub mod owned_cloud_intent;

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub mod owned_surface_intent;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod owned_ao;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod owned_exposure;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod owned_fog;

#[cfg(all(windows, target_arch = "x86_64"))]
pub mod owned_timing_projection;
