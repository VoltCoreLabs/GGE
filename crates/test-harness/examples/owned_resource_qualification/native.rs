//! Genuine native selected-device raw capability and resource/view creation
//! qualification. No draw/dispatch/readback/game/runtime authority.
use super::report::{
    self, Admission, Advertised, CONSTANT_BYTES, Case, CaseRow, Depth, Driver, ELEMENTS, EXTENT,
    Format, Metadata, Options, Probe, Report, Role, STRIDE, Stop, Structured,
};
use gge_gfx_d3d11::resources::{
    ArenaError, Configured, DepthFormat, NativeView, OwnedResources, ResourceDesc, ResourceView,
    StructuredRole, TextureFormat, TextureRole, Ticket,
};
use std::{
    io::{self, Write},
    num::NonZeroU64,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
    },
    core::{IUnknown, Interface},
};
const LIMIT: Duration = Duration::from_secs(30);
#[derive(Debug)]
enum Error {
    Native(i32),
    MissingInterface,
    DriverMismatch,
    Invariant(&'static str),
    Arena(ArenaError),
    Report(&'static str),
}
impl std::fmt::Display for Error {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Native(hr) => write!(out, "native HRESULT {hr:#010x}"),
            Self::Invariant(e) | Self::Report(e) => out.write_str(e),
            Self::Arena(e) => write!(out, "arena {e:?}"),
            e => write!(out, "{e:?}"),
        }
    }
}
impl From<windows::core::Error> for Error {
    fn from(v: windows::core::Error) -> Self {
        Self::Native(v.code().0)
    }
}
impl From<ArenaError> for Error {
    fn from(v: ArenaError) -> Self {
        Self::Arena(v)
    }
}
impl From<&'static str> for Error {
    fn from(v: &'static str) -> Self {
        Self::Report(v)
    }
}
type Result<T> = std::result::Result<T, Error>;
fn ensure(ok: bool, reason: &'static str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Error::Invariant(reason))
    }
}

fn create(driver: Driver) -> Result<(ID3D11Device, Metadata)> {
    let mut device = None;
    // Real private native device. No adapter enumeration/implicit WARP fallback,
    // no runtime context commands, no game access.
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            match driver {
                Driver::Warp => D3D_DRIVER_TYPE_WARP,
                Driver::Hardware => D3D_DRIVER_TYPE_HARDWARE,
            },
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    let device = device.ok_or(Error::MissingInterface)?;
    let adapter = unsafe {
        device
            .cast::<IDXGIDevice>()?
            .GetAdapter()?
            .cast::<IDXGIAdapter1>()?
            .GetDesc1()?
    };
    let software = adapter.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
    if software != (driver == Driver::Warp) || DXGI_ADAPTER_FLAG_SOFTWARE.0 != 2 {
        return Err(Error::DriverMismatch);
    }
    let level = match unsafe { device.GetFeatureLevel() } {
        D3D_FEATURE_LEVEL_11_0 => "11_0",
        D3D_FEATURE_LEVEL_11_1 => "11_1",
        _ => return Err(Error::DriverMismatch),
    };
    let mut options = D3D11_FEATURE_DATA_D3D11_OPTIONS::default();
    // SAFETY: correct typed output structure and exact size. Preserve raw HRESULT;
    // do not convert a positive unexpected status into a reported capability.
    let hr = unsafe {
        (device.vtable().CheckFeatureSupport)(
            device.as_raw(),
            D3D11_FEATURE_D3D11_OPTIONS,
            (&mut options as *mut D3D11_FEATURE_DATA_D3D11_OPTIONS).cast(),
            size_of_val(&options) as u32,
        )
    };
    let options = Options::from_raw(
        hr.0,
        options.ConstantBufferOffsetting.as_bool(),
        options.ConstantBufferPartialUpdate.as_bool(),
        options.ClearView.as_bool(),
    );
    Ok((
        device,
        Metadata {
            driver,
            adapter_flags: adapter.Flags,
            software,
            feature_level: level,
            vendor: adapter.VendorId,
            device: adapter.DeviceId,
            options,
        },
    ))
}
fn format(f: Format) -> TextureFormat {
    match f {
        Format::Rgba8 => TextureFormat::Rgba8Unorm,
        Format::Rgba16 => TextureFormat::Rgba16Float,
        Format::Rgba32 => TextureFormat::Rgba32Float,
        Format::R32Float => TextureFormat::R32Float,
        Format::R32Uint => TextureFormat::R32Uint,
        Format::R16 => TextureFormat::R16Float,
        Format::Rg16 => TextureFormat::Rg16Float,
    }
}
fn depth_formats(d: Depth) -> [DXGI_FORMAT; 3] {
    match d {
        Depth::D32 => [
            DXGI_FORMAT_R32_TYPELESS,
            DXGI_FORMAT_D32_FLOAT,
            DXGI_FORMAT_R32_FLOAT,
        ],
        Depth::D24S8 => [
            DXGI_FORMAT_R24G8_TYPELESS,
            DXGI_FORMAT_D24_UNORM_S8_UINT,
            DXGI_FORMAT_R24_UNORM_X8_TYPELESS,
        ],
    }
}
fn descriptor(case: Case) -> ResourceDesc {
    match case {
        Case::Texture(f, r) => ResourceDesc::Texture {
            width: EXTENT[0],
            height: EXTENT[1],
            format: format(f),
            role: match r {
                Role::Color => TextureRole::Color,
                Role::Storage => TextureRole::Storage,
                Role::ColorStorage => TextureRole::ColorStorage,
            },
        },
        Case::Depth(d) => ResourceDesc::Depth {
            width: EXTENT[0],
            height: EXTENT[1],
            format: match d {
                Depth::D32 => DepthFormat::D32Float,
                Depth::D24S8 => DepthFormat::D24UnormS8Uint,
            },
        },
        Case::Constants => ResourceDesc::Constants {
            bytes: CONSTANT_BYTES,
        },
        Case::Structured(r) => ResourceDesc::Structured {
            elements: ELEMENTS,
            stride: STRIDE,
            role: match r {
                Structured::ReadOnly => StructuredRole::ReadOnly,
                Structured::ReadWrite => StructuredRole::ReadWrite,
                Structured::Append => StructuredRole::Append,
                Structured::Counter => StructuredRole::Counter,
            },
        },
    }
}
fn format_probe(
    device: &ID3D11Device,
    name: &'static str,
    format: DXGI_FORMAT,
    required: u32,
) -> Probe {
    let mut flags = 0u32;
    // Correct live native device and writable UINT. Flags accepted only on exact S_OK.
    let hr = unsafe { (device.vtable().CheckFormatSupport)(device.as_raw(), format, &mut flags) };
    Probe::from_raw(name, required, hr.0, flags)
}
fn probes(device: &ID3D11Device, case: Case) -> [Option<Probe>; 3] {
    match case {
        Case::Texture(f, r) => {
            let mut required =
                (D3D11_FORMAT_SUPPORT_TEXTURE2D.0 | D3D11_FORMAT_SUPPORT_SHADER_LOAD.0) as u32;
            if r.rtv() {
                required |= D3D11_FORMAT_SUPPORT_RENDER_TARGET.0 as u32;
            }
            if r.uav() {
                required |= D3D11_FORMAT_SUPPORT_TYPED_UNORDERED_ACCESS_VIEW.0 as u32;
            }
            [
                Some(format_probe(device, f.token(), format(f).dxgi(), required)),
                None,
                None,
            ]
        }
        Case::Depth(d) => {
            let names = d.names();
            let formats = depth_formats(d);
            let required = [
                D3D11_FORMAT_SUPPORT_TEXTURE2D.0 as u32,
                D3D11_FORMAT_SUPPORT_DEPTH_STENCIL.0 as u32,
                D3D11_FORMAT_SUPPORT_SHADER_LOAD.0 as u32,
            ];
            std::array::from_fn(|i| Some(format_probe(device, names[i], formats[i], required[i])))
        }
        Case::Constants | Case::Structured(_) => [None; 3],
    }
}
fn identity<T: Interface>(v: &T) -> Result<IUnknown> {
    Ok(v.cast()?)
}
fn same_device<T: Interface>(v: &T, id: &IUnknown) -> Result<()> {
    let child = v.cast::<ID3D11DeviceChild>()?;
    let native = unsafe { child.GetDevice()? };
    ensure(&identity(&native)? == id, "native device identity mismatch")
}
fn same_view<T: Interface>(v: &T, backing: &IUnknown, device: &IUnknown) -> Result<()> {
    same_device(v, device)?;
    let view = v.cast::<ID3D11View>()?;
    let actual = unsafe { view.GetResource()? };
    ensure(
        &identity(&actual)? == backing,
        "native resource/view backing mismatch",
    )
}
fn texture_desc(texture: &ID3D11Texture2D, format: DXGI_FORMAT, bind: u32) -> Result<()> {
    let mut d = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        texture.GetDesc(&mut d);
    }
    ensure(
        [d.Width, d.Height] == EXTENT
            && d.Format == format
            && d.MipLevels == 1
            && d.ArraySize == 1
            && d.SampleDesc.Count == 1
            && d.SampleDesc.Quality == 0
            && d.Usage == D3D11_USAGE_DEFAULT
            && d.BindFlags == bind
            && d.CPUAccessFlags == 0
            && d.MiscFlags == 0,
        "native texture descriptor mismatch",
    )
}
fn texture_srv(v: &ID3D11ShaderResourceView, fmt: DXGI_FORMAT) -> Result<()> {
    let mut d = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
    unsafe {
        v.GetDesc(&mut d);
    }
    ensure(
        d.Format == fmt && d.ViewDimension == D3D_SRV_DIMENSION_TEXTURE2D,
        "native typed SRV mismatch",
    )?;
    let m = unsafe { d.Anonymous.Texture2D };
    ensure(
        m.MostDetailedMip == 0 && m.MipLevels == 1,
        "native SRV mip range mismatch",
    )
}
fn buffer_desc(buffer: &ID3D11Buffer, bytes: u32, bind: u32, misc: u32, stride: u32) -> Result<()> {
    let mut d = D3D11_BUFFER_DESC::default();
    unsafe {
        buffer.GetDesc(&mut d);
    }
    ensure(
        d.ByteWidth == bytes
            && d.Usage == D3D11_USAGE_DEFAULT
            && d.BindFlags == bind
            && d.CPUAccessFlags == 0
            && d.MiscFlags == misc
            && d.StructureByteStride == stride,
        "native buffer descriptor mismatch",
    )
}
fn verify(case: Case, view: ResourceView<'_>, device: &IUnknown) -> Result<()> {
    ensure(
        view.desc == descriptor(case),
        "arena descriptor identity mismatch",
    )?;
    let srv_bind = D3D11_BIND_SHADER_RESOURCE.0 as u32;
    let rtv_bind = D3D11_BIND_RENDER_TARGET.0 as u32;
    let uav_bind = D3D11_BIND_UNORDERED_ACCESS.0 as u32;
    match (case, view.native) {
        (
            Case::Texture(f, r),
            NativeView::Texture {
                texture,
                srv,
                rtv,
                uav,
            },
        ) => {
            let fmt = format(f).dxgi();
            same_device(texture, device)?;
            let id = identity(texture)?;
            let bind =
                srv_bind | if r.rtv() { rtv_bind } else { 0 } | if r.uav() { uav_bind } else { 0 };
            texture_desc(texture, fmt, bind)?;
            same_view(srv, &id, device)?;
            texture_srv(srv, fmt)?;
            ensure(
                rtv.is_some() == r.rtv() && uav.is_some() == r.uav(),
                "native typed view presence mismatch",
            )?;
            if let Some(v) = rtv {
                same_view(v, &id, device)?;
                let mut d = D3D11_RENDER_TARGET_VIEW_DESC::default();
                unsafe {
                    v.GetDesc(&mut d);
                }
                ensure(
                    d.Format == fmt && d.ViewDimension == D3D11_RTV_DIMENSION_TEXTURE2D,
                    "native RTV type mismatch",
                )?;
                ensure(
                    unsafe { d.Anonymous.Texture2D.MipSlice } == 0,
                    "native RTV mip mismatch",
                )?;
            }
            if let Some(v) = uav {
                same_view(v, &id, device)?;
                let mut d = D3D11_UNORDERED_ACCESS_VIEW_DESC::default();
                unsafe {
                    v.GetDesc(&mut d);
                }
                ensure(
                    d.Format == fmt && d.ViewDimension == D3D11_UAV_DIMENSION_TEXTURE2D,
                    "native UAV type mismatch",
                )?;
                ensure(
                    unsafe { d.Anonymous.Texture2D.MipSlice } == 0,
                    "native UAV mip mismatch",
                )?;
            }
            Ok(())
        }
        (Case::Depth(depth), NativeView::Depth { texture, srv, dsv }) => {
            let [backing, dsv_format, srv_format] = depth_formats(depth);
            same_device(texture, device)?;
            let id = identity(texture)?;
            texture_desc(
                texture,
                backing,
                srv_bind | D3D11_BIND_DEPTH_STENCIL.0 as u32,
            )?;
            same_view(srv, &id, device)?;
            texture_srv(srv, srv_format)?;
            same_view(dsv, &id, device)?;
            let mut d = D3D11_DEPTH_STENCIL_VIEW_DESC::default();
            unsafe {
                dsv.GetDesc(&mut d);
            }
            ensure(
                d.Format == dsv_format
                    && d.ViewDimension == D3D11_DSV_DIMENSION_TEXTURE2D
                    && d.Flags == 0,
                "native writable DSV mismatch",
            )?;
            ensure(
                unsafe { d.Anonymous.Texture2D.MipSlice } == 0,
                "native DSV mip mismatch",
            )
        }
        (Case::Constants, NativeView::Constants { buffer }) => {
            same_device(buffer, device)?;
            buffer_desc(
                buffer,
                CONSTANT_BYTES,
                D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                0,
                0,
            )
        }
        (Case::Structured(r), NativeView::Structured { buffer, srv, uav }) => {
            same_device(buffer, device)?;
            let id = identity(buffer)?;
            buffer_desc(
                buffer,
                ELEMENTS * STRIDE,
                srv_bind | if r.uav() { uav_bind } else { 0 },
                D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
                STRIDE,
            )?;
            same_view(srv, &id, device)?;
            let mut d = D3D11_SHADER_RESOURCE_VIEW_DESC::default();
            unsafe {
                srv.GetDesc(&mut d);
            }
            ensure(
                d.Format == DXGI_FORMAT_UNKNOWN && d.ViewDimension == D3D_SRV_DIMENSION_BUFFER,
                "native structured SRV type mismatch",
            )?;
            let b = unsafe { d.Anonymous.Buffer };
            ensure(
                unsafe { b.Anonymous1.FirstElement == 0 && b.Anonymous2.NumElements == ELEMENTS },
                "native structured SRV element range mismatch",
            )?;
            ensure(
                uav.is_some() == r.uav(),
                "native structured UAV presence mismatch",
            )?;
            if let Some(v) = uav {
                same_view(v, &id, device)?;
                let mut d = D3D11_UNORDERED_ACCESS_VIEW_DESC::default();
                unsafe {
                    v.GetDesc(&mut d);
                }
                ensure(
                    d.Format == DXGI_FORMAT_UNKNOWN
                        && d.ViewDimension == D3D11_UAV_DIMENSION_BUFFER,
                    "native structured UAV type mismatch",
                )?;
                let b = unsafe { d.Anonymous.Buffer };
                let expected = match r {
                    Structured::Append => D3D11_BUFFER_UAV_FLAG_APPEND.0 as u32,
                    Structured::Counter => D3D11_BUFFER_UAV_FLAG_COUNTER.0 as u32,
                    _ => 0,
                };
                ensure(
                    b.FirstElement == 0 && b.NumElements == ELEMENTS && b.Flags == expected,
                    "native structured UAV range/flags mismatch",
                )?;
            }
            Ok(())
        }
        // A later arena vocabulary addition is not silently interpreted as this fixed v1 matrix.
        _ => Err(Error::Invariant("unexpected native view variant")),
    }
}
fn retired(arena: &OwnedResources) -> bool {
    let stats = arena.stats();
    arena.current().is_none()
        && !stats.active
        && stats.allocations == 0
        && stats.native_refs == 0
        && stats.logical_bytes == 0
}
fn classify(error: ArenaError) -> Admission {
    match error {
        ArenaError::UnsupportedFormat => Admission::UnsupportedFormat,
        ArenaError::Native(hr) if hr < 0 => Admission::NativeFailure(hr),
        ArenaError::DeviceRemoved(hr) if hr < 0 => Admission::DeviceRemoved(hr),
        _ => Admission::InvariantFailure,
    }
}
fn qualify(
    device: &ID3D11Device,
    arena: &mut OwnedResources,
    case: Case,
    previous: &mut Option<Ticket>,
) -> CaseRow {
    let checks = probes(device, case);
    let mut row = CaseRow {
        case,
        probes: checks,
        admission: Admission::InvariantFailure,
        retired: None,
    };
    let mut current_ticket = None;
    if row.advertised() == Advertised::Unreported {
        row.admission = Admission::ProbeUnreported;
    } else {
        // Production arena still independently checks the native advertised bits
        // and creates exact real objects. Missing advertised bits may cause a
        // typed arena preflight refusal; do not claim a native Create call then.
        match arena.configure(&[descriptor(case)]) {
            Ok(Configured::Allocated(set)) => {
                let witness = (|| -> Result<(u64, usize)> {
                    let ticket = arena.ticket(set, 0)?;
                    current_ticket = Some(ticket);
                    if let Some(old) = *previous {
                        ensure(
                            matches!(arena.view(old), Err(ArenaError::StaleTicket)),
                            "old generation readmitted",
                        )?;
                    }
                    let id = identity(device)?;
                    let view = arena.view(ticket)?;
                    verify(case, view, &id)?;
                    let stats = arena.stats();
                    ensure(
                        stats.active
                            && stats.generation == set.generation()
                            && stats.allocations == 1
                            && stats.native_refs == case.native_refs()
                            && stats.logical_bytes == case.logical_bytes(),
                        "native arena count/size mismatch",
                    )?;
                    Ok((stats.logical_bytes, stats.native_refs))
                })();
                match witness {
                    Ok((logical_bytes, native_refs)) => {
                        row.admission = Admission::Created {
                            logical_bytes,
                            native_refs,
                        }
                    }
                    Err(error) => eprintln!("native view qualification {:?}: {error}", case),
                }
            }
            Ok(_) => eprintln!("unexpected native arena configuration {case:?}"),
            Err(error) => {
                row.admission = classify(error);
                eprintln!("native arena {case:?}: {error:?}");
            }
        }
    }
    // Actual session health (no induced reset), then release exact owner resources.
    if let Err(error) = arena.check_health() {
        if let ArenaError::DeviceRemoved(hr) = error {
            row.admission = Admission::DeviceRemoved(hr);
        } else if !matches!(row.admission, Admission::DeviceRemoved(_)) {
            row.admission = Admission::InvariantFailure;
        }
    }
    arena.suspend();
    let mut real_retired = retired(arena);
    if let Some(ticket) = current_ticket {
        // Current device was deliberately retained unless actual removal.
        real_retired &= matches!(
            arena.view(ticket),
            Err(ArenaError::StaleTicket | ArenaError::NoDevice)
        );
        *previous = Some(ticket);
    }
    row.retired = Some(real_retired);
    if !real_retired && !matches!(row.admission, Admission::DeviceRemoved(_)) {
        row.admission = Admission::InvariantFailure;
    }
    row
}
fn collect(driver: Driver) -> Result<Report> {
    let (device, meta) = create(driver)?;
    let mut report = Report::new(meta)?;
    let mut arena = unsafe {
        OwnedResources::new(
            &device,
            NonZeroU64::new(1024 * 1024).expect("fixed setup budget"),
        )
    }?;
    let start = Instant::now();
    let mut previous = None;
    while let Some(case) = report.next_case() {
        if start.elapsed() > LIMIT {
            report.stop(Stop::Deadline);
            break;
        }
        let row = qualify(&device, &mut arena, case, &mut previous);
        report.append(row)?;
    }
    if start.elapsed() > LIMIT {
        report.stop(Stop::Deadline);
    }
    report.finish()?;
    Ok(report)
}
pub(super) fn run_cli(driver: Driver) -> std::result::Result<(), &'static str> {
    let report = collect(driver).map_err(|error| {
        eprintln!("native qualification setup/integrity: {error}");
        "no completed native qualification receipt"
    })?;
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    report
        .write_csv(&mut stdout)
        .and_then(|_| stdout.flush())
        .map_err(|_| "failed to emit raw qualification CSV")?;
    eprintln!(
        "Actual verified created resources: {}/{} fixed cases; required baseline verified {}; not game/effect capability or physical VRAM",
        report.created_count(),
        report::CASE_COUNT,
        report.baseline_verified()
    );
    if report.successful() {
        Ok(())
    } else {
        Err(
            "incomplete/unsupported required or inconsistent native capability qualification; retain raw rows",
        )
    }
}
#[cfg(test)]
#[path = "native_tests.rs"]
mod tests;
