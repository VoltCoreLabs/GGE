//! Existing AO interface checks use the shared exact SYSTEM32 reflection-only
//! implementation. Preserve the native HRESULT vs malformed ABI distinction.
use super::Error;
use gge_gfx_d3d11::shader_abi::{self, Error as NativeAbiError};

pub(super) fn qualify(pack: &gge_shader_pack::AoRuntimePack) -> Result<(), Error> {
    // Same established explicitly trusted development owner and exact
    // verified pack as the previous private native reflection path.
    unsafe { shader_abi::qualify_ao(pack) }.map_err(|error| match error {
        NativeAbiError::ShaderAbi => Error::ShaderAbi,
        NativeAbiError::Native(code) => Error::Native(code),
    })
}
