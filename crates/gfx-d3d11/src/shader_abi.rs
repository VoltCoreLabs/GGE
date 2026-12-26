//! Closed native reflection of explicitly trusted verified development bundles.
//! D3DReflect is not D3DCompile or publisher proof; no reflection object escapes
//! its SYSTEM32 module lifetime. The existing owned AO contract is unchanged.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    ShaderAbi,
    Native(i32),
}
fn native<T>(result: windows::core::Result<T>) -> Result<T, Error> {
    result.map_err(|e| Error::Native(e.code().0))
}
use std::{
    ffi::{OsString, c_void},
    os::windows::ffi::OsStringExt,
    path::Path,
};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE, S_OK},
        Globalization::{CSTR_EQUAL, CompareStringOrdinal},
        Graphics::{Direct3D::*, Direct3D11::*},
        System::{
            LibraryLoader::{
                GetModuleFileNameW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
            },
            SystemInformation::GetSystemDirectoryW,
        },
    },
    core::{GUID, HRESULT, Interface, PCSTR, PCWSTR, s},
};

// Exact Windows SDK d3dcompiler.h D3DReflect signature and x64 system ABI.
// No direct compiler DLL import in the ordinary harness binary.
type ReflectFn =
    unsafe extern "system" fn(*const c_void, usize, *const GUID, *mut *mut c_void) -> HRESULT;

struct Module(HMODULE);
impl Drop for Module {
    fn drop(&mut self) {
        // The module owns one LoadLibraryExW reference; all reflection objects
        // have been dropped (their lifetime borrows ReflectionLibrary).
        let _ = unsafe { FreeLibrary(self.0) };
    }
}
struct ReflectionLibrary {
    _module: Module,
    reflect: ReflectFn,
}
struct Reflected<'a> {
    object: ID3D11ShaderReflection,
    desc: D3D11_SHADER_DESC,
    _library: &'a ReflectionLibrary,
    _bytes: &'a [u8],
}
impl ReflectionLibrary {
    fn open() -> Result<Self, Error> {
        // Ask the OS for the native system directory, never PATH/CWD/bundle.
        // Fixed bounded UTF-16 buffers; unusual/truncated paths refuse.
        let mut path = [0u16; 512];
        let n = unsafe { GetSystemDirectoryW(Some(&mut path)) } as usize;
        let suffix: Vec<u16> = r"\d3dcompiler_47.dll".encode_utf16().collect();
        require(
            n > 0 && n < path.len() && !path[..n].contains(&0) && path[n - 1] != u16::from(b'\\'),
        )?;
        require(Path::new(&OsString::from_wide(&path[..n])).is_absolute())?;
        let end = n
            .checked_add(suffix.len())
            .filter(|&v| v < path.len())
            .ok_or(Error::ShaderAbi)?;
        path[n..end].copy_from_slice(&suffix);
        path[end] = 0;
        // SAFETY: this is the OS-returned system directory plus one fixed
        // literal DLL name. Use the explicit absolute path and SYSTEM32-only
        // dependency search; never call an unrestricted loader or compiler.
        let module = Module(native(unsafe {
            LoadLibraryExW(PCWSTR(path.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
        })?);
        let mut actual = [0u16; 512];
        let len = unsafe { GetModuleFileNameW(Some(module.0), &mut actual) } as usize;
        require(
            len > 0
                && len < actual.len()
                && unsafe { CompareStringOrdinal(&actual[..len], &path[..end], true) }
                    == CSTR_EQUAL,
        )?;
        let symbol =
            unsafe { GetProcAddress(module.0, s!("D3DReflect")) }.ok_or(Error::ShaderAbi)?;
        // SAFETY: the actual module path was checked against the OS system
        // directory. The single fixed export is the documented native ABI,
        // not an arbitrary symbol, and the module reference remains live.
        let reflect: ReflectFn = unsafe { std::mem::transmute(symbol) };
        Ok(Self {
            _module: module,
            reflect,
        })
    }
    fn reflect<'a>(&'a self, bytes: &'a [u8]) -> Result<Reflected<'a>, Error> {
        let mut raw = std::ptr::null_mut();
        let hr = unsafe {
            (self.reflect)(
                bytes.as_ptr().cast(),
                bytes.len(),
                &ID3D11ShaderReflection::IID,
                &mut raw,
            )
        };
        if hr.is_err() {
            return Err(Error::Native(hr.0));
        }
        require(hr == S_OK && !raw.is_null())?;
        // SAFETY: exact successful SDK interface. Reflected keeps a borrow of
        // the loaded DLL until this COM object and its children are released.
        let object = unsafe { ID3D11ShaderReflection::from_raw(raw) };
        let mut desc = D3D11_SHADER_DESC::default();
        native(unsafe { object.GetDesc(&mut desc) })?;
        Ok(Reflected {
            object,
            desc,
            _library: self,
            _bytes: bytes,
        })
    }
}

fn require(ok: bool) -> Result<(), Error> {
    if ok { Ok(()) } else { Err(Error::ShaderAbi) }
}
fn name(p: PCSTR, expected: &str) -> bool {
    // Reflection owns these NUL strings for the duration of the queried object.
    !p.is_null() && unsafe { p.to_string() }.is_ok_and(|s| s == expected)
}
struct Constants {
    name: &'static str,
    fields: &'static [(&'static str, D3D_SHADER_VARIABLE_TYPE)],
}
const GEOMETRY: Constants = Constants {
    name: "GeometryFrame",
    fields: &[("ExtentVariant", D3D_SVT_UINT)],
};
const GATHER: Constants = Constants {
    name: "AoFrame",
    fields: &[
        ("Projection", D3D_SVT_FLOAT),
        ("Metric", D3D_SVT_FLOAT),
        ("ExtentKernel", D3D_SVT_UINT),
    ],
};
const RESOLVE: Constants = Constants {
    name: "AoResolve",
    fields: &[
        ("PreviousProjection", D3D_SVT_FLOAT),
        ("CurrentOriginWeight", D3D_SVT_FLOAT),
        ("PreviousOrigin", D3D_SVT_FLOAT),
        ("ExtentHistory", D3D_SVT_UINT),
    ],
};

fn bindings(
    reflection: &ID3D11ShaderReflection,
    desc: &D3D11_SHADER_DESC,
    cb: Option<Constants>,
    reads: &[&str],
    writes: &[&str],
) -> Result<(), Error> {
    require(
        desc.ConstantBuffers == u32::from(cb.is_some())
            && desc.BoundResources as usize
                == reads.len() + writes.len() + usize::from(cb.is_some()),
    )?;
    if let Some(cb) = &cb {
        let buffer = unsafe { reflection.GetConstantBufferByIndex(0) }.ok_or(Error::ShaderAbi)?;
        let mut bd = D3D11_SHADER_BUFFER_DESC::default();
        native(unsafe { buffer.GetDesc(&mut bd) })?;
        require(
            name(bd.Name, cb.name)
                && bd.Type == D3D_CT_CBUFFER
                && bd.Size as usize == cb.fields.len() * 16
                && bd.Variables as usize == cb.fields.len(),
        )?;
        for (i, &(field, kind)) in cb.fields.iter().enumerate() {
            let v = unsafe { buffer.GetVariableByIndex(i as u32) }.ok_or(Error::ShaderAbi)?;
            let mut vd = D3D11_SHADER_VARIABLE_DESC::default();
            native(unsafe { v.GetDesc(&mut vd) })?;
            require(name(vd.Name, field) && vd.StartOffset as usize == i * 16 && vd.Size == 16)?;
            let ty = unsafe { v.GetType() }.ok_or(Error::ShaderAbi)?;
            let mut td = D3D11_SHADER_TYPE_DESC::default();
            native(unsafe { ty.GetDesc(&mut td) })?;
            require(
                (
                    td.Class,
                    td.Type,
                    td.Rows,
                    td.Columns,
                    td.Elements,
                    td.Members,
                ) == (D3D_SVC_VECTOR, kind, 1, 4, 0, 0),
            )?;
        }
    }
    let (mut seen_r, mut seen_w, mut seen_cb) = (0u32, 0u32, false);
    for i in 0..desc.BoundResources {
        let mut b = D3D11_SHADER_INPUT_BIND_DESC::default();
        native(unsafe { reflection.GetResourceBindingDesc(i, &mut b) })?;
        require(b.BindCount == 1)?;
        match b.Type {
            D3D_SIT_CBUFFER => {
                require(
                    !seen_cb
                        && b.BindPoint == 0
                        && cb.as_ref().is_some_and(|cb| name(b.Name, cb.name)),
                )?;
                seen_cb = true;
            }
            D3D_SIT_TEXTURE | D3D_SIT_UAV_RWTYPED => {
                let (slots, seen) = if b.Type == D3D_SIT_TEXTURE {
                    (reads, &mut seen_r)
                } else {
                    (writes, &mut seen_w)
                };
                let expected = slots.get(b.BindPoint as usize).ok_or(Error::ShaderAbi)?;
                require(
                    *seen & (1 << b.BindPoint) == 0
                        && name(b.Name, expected)
                        && b.Dimension == D3D_SRV_DIMENSION_TEXTURE2D
                        && b.ReturnType == D3D_RETURN_TYPE_FLOAT,
                )?;
                *seen |= 1 << b.BindPoint;
            }
            _ => return Err(Error::ShaderAbi),
        }
    }
    require(
        (seen_r, seen_w, seen_cb)
            == (
                (1 << reads.len()) - 1,
                (1 << writes.len()) - 1,
                cb.is_some(),
            ),
    )
}

fn compute(
    library: &ReflectionLibrary,
    bytes: &[u8],
    cb: Option<Constants>,
    reads: &[&str],
    writes: &[&str],
) -> Result<(), Error> {
    let actual = library.reflect(bytes)?;
    let (r, desc) = (&actual.object, &actual.desc);
    require(
        desc.Version == 0x0005_0050 && desc.InputParameters == 0 && desc.OutputParameters == 0,
    )?;
    let (mut x, mut y, mut z) = (0, 0, 0);
    require(
        unsafe { r.GetThreadGroupSize(Some(&mut x), Some(&mut y), Some(&mut z)) } == 64
            && (x, y, z) == (8, 8, 1),
    )?;
    bindings(r, desc, cb, reads, writes)
}
fn geometry(library: &ReflectionLibrary, bytes: &[u8]) -> Result<(), Error> {
    let actual = library.reflect(bytes)?;
    let (r, desc) = (&actual.object, &actual.desc);
    require((desc.Version, desc.InputParameters, desc.OutputParameters) == (0x50, 1, 3))?;
    bindings(r, desc, Some(GEOMETRY), &[], &[])?;
    let mut input = D3D11_SIGNATURE_PARAMETER_DESC::default();
    native(unsafe { r.GetInputParameterDesc(0, &mut input) })?;
    require(
        input.SystemValueType == D3D_NAME_POSITION
            && input.SemanticIndex == 0
            && input.Mask & 3 == 3
            && input.ComponentType == D3D_REGISTER_COMPONENT_FLOAT32,
    )?;
    let (mut mask, mut depth) = (0u8, false);
    for i in 0..desc.OutputParameters {
        let mut o = D3D11_SIGNATURE_PARAMETER_DESC::default();
        native(unsafe { r.GetOutputParameterDesc(i, &mut o) })?;
        require(o.ComponentType == D3D_REGISTER_COMPONENT_FLOAT32)?;
        match o.SystemValueType {
            D3D_NAME_TARGET => {
                require(
                    o.SemanticIndex < 2
                        && o.Register == o.SemanticIndex
                        && o.Mask == 15
                        && mask & (1 << o.SemanticIndex) == 0,
                )?;
                mask |= 1 << o.SemanticIndex;
            }
            D3D_NAME_DEPTH => {
                require(!depth && o.SemanticIndex == 0 && o.Mask == 1)?;
                depth = true;
            }
            _ => return Err(Error::ShaderAbi),
        }
    }
    require(mask == 3 && depth)
}
/// Exact existing owned AO native-interface qualification.
/// # Safety
/// The selected bundle is explicitly trusted first-party development output.
/// Native reflection and its hash/layout checks are not a publisher or shader
/// algorithm safety verification; do not admit arbitrary external bytecode.
pub unsafe fn qualify_ao(pack: &gge_shader_pack::AoRuntimePack) -> Result<(), Error> {
    let library = ReflectionLibrary::open()?;
    geometry(&library, &pack.geometry)?;
    compute(
        &library,
        &pack.reconstruct,
        Some(GATHER),
        &["DeviceDepth", "WorldNormal"],
        &["FreshAo", "ViewPosition"],
    )?;
    compute(
        &library,
        &pack.temporal,
        Some(RESOLVE),
        &[
            "FreshAo",
            "CurrentPosition",
            "CurrentNormal",
            "MotionStatus",
            "PreviousAo",
            "PreviousDepth",
            "PreviousNormal",
        ],
        &["ResolvedAo", "Diagnostic"],
    )?;
    compute(
        &library,
        &pack.composite,
        None,
        &["OriginalColor", "OwnedAmbient", "ResolvedAo"],
        &["Composite"],
    )
}

/// Qualify only the exact fixed final-LDR gain program. This verifies the
/// compiled interface, not the algorithm/publisher of a self-supplied bundle.
pub(crate) fn qualify_ldr_gain(
    pack: &gge_shader_pack::VerifiedLdrGainProgram,
) -> Result<(), Error> {
    let library = ReflectionLibrary::open()?;
    let actual = library.reflect(pack.pixel())?;
    let (r, desc) = (&actual.object, &actual.desc);
    require((desc.Version, desc.InputParameters, desc.OutputParameters) == (0x50, 1, 1))?;
    bindings(
        r,
        desc,
        Some(Constants {
            name: "OwnedLdrGain",
            fields: &[("GainReserved", D3D_SVT_FLOAT)],
        }),
        &["FinalEncoded"],
        &[],
    )?;
    let mut input = D3D11_SIGNATURE_PARAMETER_DESC::default();
    native(unsafe { r.GetInputParameterDesc(0, &mut input) })?;
    require(
        input.SystemValueType == D3D_NAME_POSITION
            && input.SemanticIndex == 0
            && input.Mask & 3 == 3
            && input.ComponentType == D3D_REGISTER_COMPONENT_FLOAT32,
    )?;
    let mut output = D3D11_SIGNATURE_PARAMETER_DESC::default();
    native(unsafe { r.GetOutputParameterDesc(0, &mut output) })?;
    require(
        output.SystemValueType == D3D_NAME_TARGET
            && output.SemanticIndex == 0
            && output.Register == 0
            && output.Mask == 15
            && output.ComponentType == D3D_REGISTER_COMPONENT_FLOAT32,
    )
}
