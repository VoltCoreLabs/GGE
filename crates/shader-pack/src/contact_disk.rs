//! Planned finite angular owned light disk, not a produced native geometry loan
//! or authority over game lighting. Existing directional 64B route is unchanged.
use crate::{
    ao::Refusal,
    contact::{Frame, Quality, TRACE_BYTES},
};

pub const CONSTANT_BYTES: usize = 80;
pub const MIN_TANGENT_RADIUS: f32 = 1. / 4096.;
pub const MAX_TANGENT_RADIUS: f32 = 0.125;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightDisk {
    /// Explicit owned unit tangent perpendicular to the known toward-light vector.
    pub tangent: [f32; 3],
    /// Tangent of the angular radius, not inferred weather or physical sun data.
    pub tangent_radius: f32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route {
    Original,
    /// Exact old directional wire; the owner still admits its usual actual route.
    Directional([u8; TRACE_BYTES]),
    /// Planned bytes for the new closed cold-only disk recipe, no native evidence.
    Disk([u8; CONSTANT_BYTES]),
}
fn raw_nonnegative(x: f32) -> bool {
    let b = x.to_bits();
    x.is_finite() && (b & 0x8000_0000 == 0 || b & 0x7fff_ffff == 0)
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}
/// Explicit opt-in; four equal disk samples, fixed sixteen coarse steps each.
/// Effective-zero angular radius retains the old exact hard directional route,
/// including its original quality. Active disk requires an explicit Low frame
/// (not a silent downgrade of Balanced/High). No previous shadow is consumed.
pub fn plan(enabled: bool, frame: Frame, disk: LightDisk) -> Result<Route, Refusal> {
    if !enabled {
        return Ok(Route::Original);
    }
    if !raw_nonnegative(frame.settings.strength) {
        return Err(Refusal::InvalidSettings);
    }
    frame.validate()?;
    if frame.settings.strength.to_bits() & 0x7fff_ffff < 0x0080_0000 {
        return Ok(Route::Original);
    }
    if !raw_nonnegative(disk.tangent_radius) {
        return Err(Refusal::InvalidSettings);
    }
    if disk.tangent_radius.to_bits() & 0x7fff_ffff < MIN_TANGENT_RADIUS.to_bits() {
        return Ok(Route::Directional(frame.trace_constants()?));
    }
    let light = frame.settings.to_light;
    if disk.tangent_radius > MAX_TANGENT_RADIUS
        || frame.settings.quality != Quality::Low
        || !disk.tangent.into_iter().all(|v| (-1. ..=1.).contains(&v))
        || (dot(light, light) - 1.).abs() > 5e-5
        || (dot(disk.tangent, disk.tangent) - 1.).abs() > 5e-5
        || dot(light, disk.tangent).abs() > 5e-5
    {
        return Err(Refusal::InvalidSettings);
    }
    let mut bytes = [0; CONSTANT_BYTES];
    bytes[..TRACE_BYTES].copy_from_slice(&frame.trace_constants()?);
    for (out, value) in bytes[TRACE_BYTES..].as_chunks_mut::<4>().0.iter_mut().zip([
        disk.tangent[0],
        disk.tangent[1],
        disk.tangent[2],
        disk.tangent_radius,
    ]) {
        *out = value.to_bits().to_le_bytes();
    }
    Ok(Route::Disk(bytes))
}
